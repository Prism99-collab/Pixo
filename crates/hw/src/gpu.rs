//! Every graphics card: load, memory and temperature, read from the graphics kernel the way Task Manager does
//! (no vendor software needed), and each process's share of the GPU from Windows' "GPU Engine" counters.

use crate::pdh::{Counter, Query};
use std::collections::HashMap;
use std::time::Instant;
use windows::Wdk::Graphics::Direct3D::*;
use windows::Win32::Foundation::LUID;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Gpu {
    /// "NVIDIA GeForce RTX 4060 Laptop GPU"
    pub name: String,
    /// "RTX 4060 Laptop"
    pub short_name: String,
    /// Windows' id for the adapter (the `luid_0x…` in counter names).
    pub luid: u64,
    /// The dedicated card of a laptop with two (the integrated one has `false`); `false` on a PC with one card.
    pub discrete: bool,
    /// 0–100: its busiest engine (3D, video decode, compute…), like Task Manager's GPU figure. `None`: this PC
    /// has no GPU counters (a very old or basic display driver).
    pub load: Option<f32>,
    /// °C from the driver. `None`: the driver doesn't report it.
    pub temp_c: Option<f32>,
    /// Bytes. Task Manager's "Dedicated GPU memory" and "Shared GPU memory", used and total.
    pub dedicated_used: u64,
    pub dedicated_total: u64,
    pub shared_used: u64,
    pub shared_total: u64,
}

struct Adapter {
    handle: u32,
    luid: LUID,
    segments: u32,
    nvidia: bool,
    gpu: Gpu,
}

pub(crate) struct GpuReader {
    adapters: Vec<Adapter>,
    listed: Option<Instant>,
    nvapi: Option<Option<nvapi::Nvapi>>,
}

fn luid64(l: LUID) -> u64 {
    (l.HighPart as u32 as u64) << 32 | l.LowPart as u64
}

unsafe fn adapter_info<T>(handle: u32, kind: KMTQUERYADAPTERINFOTYPE, out: &mut T) -> bool {
    let mut q = D3DKMT_QUERYADAPTERINFO { hAdapter: handle, Type: kind, pPrivateDriverData: out as *mut T as _, PrivateDriverDataSize: size_of::<T>() as u32 };
    unsafe { D3DKMTQueryAdapterInfo(&mut q) }.is_ok()
}

/// (Windows fills the structure through this pointer although its signature says `const`: always from a `&mut`.)
unsafe fn statistics(q: &mut D3DKMT_QUERYSTATISTICS) -> bool {
    unsafe { D3DKMTQueryStatistics(q as *mut D3DKMT_QUERYSTATISTICS as *const _) }.is_ok()
}

fn close(handles: impl Iterator<Item = u32>) {
    for h in handles {
        unsafe { _ = D3DKMTCloseAdapter(&D3DKMT_CLOSEADAPTER { hAdapter: h }) };
    }
}

impl GpuReader {
    pub fn new() -> Self {
        GpuReader { adapters: Vec::new(), listed: None, nvapi: None }
    }

    /// The real graphics cards' ids (not the software renderer, not virtual displays).
    pub fn luids(&self) -> Vec<u64> {
        self.adapters.iter().map(|a| a.gpu.luid).collect()
    }

    /// The list of cards is read again once a minute (a dock with a card, a driver update).
    fn list(&mut self) {
        if self.listed.is_some_and(|t| t.elapsed().as_secs() < 60) {
            return;
        }
        self.listed = Some(Instant::now());
        self.nvapi = None; // a dock or driver change can invalidate the physical GPU handle
        let mut infos = [D3DKMT_ADAPTERINFO::default(); 34];
        let mut e = D3DKMT_ENUMADAPTERS2 { NumAdapters: infos.len() as u32, pAdapters: infos.as_mut_ptr() };
        if unsafe { D3DKMTEnumAdapters2(&mut e) }.is_err() {
            return;
        }
        let infos = &infos[..(e.NumAdapters as usize).min(infos.len())];
        let mut found = Vec::new();
        for info in infos {
            unsafe {
                let mut kind = D3DKMT_ADAPTERTYPE::default();
                let mut reg = D3DKMT_ADAPTERREGISTRYINFO::default();
                // bit 2: a software renderer; bit 6: a virtual display that mirrors the card it draws on
                if !adapter_info(info.hAdapter, KMTQAITYPE_ADAPTERTYPE, &mut kind) || kind.Anonymous.Value & (1 << 2 | 1 << 6) != 0 {
                    continue;
                }
                if !adapter_info(info.hAdapter, KMTQAITYPE_ADAPTERREGISTRYINFO, &mut reg) {
                    continue;
                }
                let name = crate::from_wide(&reg.AdapterString).trim().to_string();
                if name.is_empty() || name.contains("Microsoft Basic") {
                    continue;
                }
                let mut size = D3DKMT_SEGMENTSIZEINFO::default();
                adapter_info(info.hAdapter, KMTQAITYPE_GETSEGMENTSIZE, &mut size);
                let mut stats = D3DKMT_QUERYSTATISTICS { Type: D3DKMT_QUERYSTATISTICS_ADAPTER, AdapterLuid: info.AdapterLuid, ..Default::default() };
                let counted = statistics(&mut stats);
                let about = stats.QueryResult.AdapterInformation;
                // (the union is zeroed first, so an adapter that refused reads as no segments)
                let segments = if counted { about.NbSegments.min(64) } else { 0 };
                found.push(Adapter {
                    handle: info.hAdapter,
                    luid: info.AdapterLuid,
                    segments,
                    nvidia: name.to_ascii_lowercase().contains("nvidia"),
                    gpu: Gpu {
                        short_name: crate::hwinfo::short_gpu(&name),
                        name,
                        luid: luid64(info.AdapterLuid),
                        discrete: kind.Anonymous.Value & (1 << 4) != 0, // HybridDiscrete
                        dedicated_total: size.DedicatedVideoMemorySize,
                        shared_total: size.SharedSystemMemorySize,
                        ..Default::default()
                    },
                });
            }
        }
        let kept: Vec<u32> = found.iter().map(|a| a.handle).collect();
        close(infos.iter().map(|i| i.hAdapter).filter(|h| !kept.contains(h)));
        if found.iter().map(|a| a.gpu.luid).eq(self.adapters.iter().map(|a| a.gpu.luid)) {
            close(kept.into_iter()); // the same cards: nothing changes
        } else {
            close(self.adapters.iter().map(|a| a.handle));
            self.adapters = found;
        }
    }

    /// One reading of every card: memory and temperature. (The load comes from `GpuEngines`: asking the graphics
    /// kernel for each engine's running time costs ten times more.)
    pub fn read(&mut self) -> Vec<Gpu> {
        self.list();
        let mut cold = false;
        for a in &mut self.adapters {
            unsafe {
                // memory: what's resident in each of the card's segments
                let (mut dedicated, mut shared) = (0u64, 0u64);
                let mut stats = D3DKMT_QUERYSTATISTICS { Type: D3DKMT_QUERYSTATISTICS_SEGMENT, AdapterLuid: a.luid, ..Default::default() };
                for segment in 0..a.segments {
                    stats.Anonymous.QuerySegment.SegmentId = segment;
                    if statistics(&mut stats) {
                        let s = stats.QueryResult.SegmentInformation;
                        // an aperture segment is system memory lent to the card: "shared"
                        if s.Aperture != 0 { shared += s.BytesResident } else { dedicated += s.BytesResident }
                    }
                }
                (a.gpu.dedicated_used, a.gpu.shared_used) = (dedicated, shared);

                // temperature: the driver's performance data (WDDM 2.4+), in tenths of a degree; 0 = not reported
                let mut perf = D3DKMT_ADAPTER_PERFDATA::default();
                let c = if adapter_info(a.handle, KMTQAITYPE_ADAPTERPERFDATA, &mut perf) { perf.Temperature as f32 / 10.0 } else { 0.0 };
                a.gpu.temp_c = (c > 0.0 && c < 125.0).then_some(c);
                cold |= a.nvidia && a.gpu.temp_c.is_none();
            }
        }
        if cold && self.adapters.iter().filter(|a| a.nvidia).count() == 1 {
            // an NVIDIA driver that doesn't fill Windows' performance data: NVIDIA's own library, if it's installed
            let api = self.nvapi.get_or_insert_with(nvapi::Nvapi::load);
            if let Some(t) = api.as_ref().and_then(|n| n.temperature()) {
                // Never attribute a reading from another card to this adapter.
                self.adapters.iter_mut().filter(|a| a.nvidia && a.gpu.temp_c.is_none()).for_each(|a| a.gpu.temp_c = Some(t));
            }
        }
        self.adapters.iter().map(|a| a.gpu.clone()).collect()
    }
}

impl Drop for GpuReader {
    fn drop(&mut self) {
        close(self.adapters.iter().map(|a| a.handle));
    }
}

/// `luid_0x00000000_0x00013A61` in a counter instance name.
fn instance_luid(name: &str) -> Option<u64> {
    let at = name.find("luid_0x")? + 7;
    let (high, low) = (name.get(at..at + 8)?, name.get(at + 11..at + 19)?);
    Some((u32::from_str_radix(high, 16).ok()? as u64) << 32 | u32::from_str_radix(low, 16).ok()? as u64)
}

/// `…_phys_0_eng_3_engtype_3D`: which engine of its card.
fn instance_engine(name: &str) -> Option<u32> {
    let number = |tag: &str| {
        let rest = &name[name.find(tag)? + tag.len()..];
        rest[..rest.find('_')?].parse::<u32>().ok()
    };
    Some(number("_phys_")? << 16 | number("_eng_")?)
}

/// `pid_1234_luid_…`
fn instance_pid(name: &str) -> Option<u32> {
    let rest = name.strip_prefix("pid_")?;
    rest[..rest.find('_')?].parse().ok()
}

/// GPU load, from `\GPU Engine(*)\Utilization Percentage`: one instance per process and engine. A process's figure
/// is its busiest engine, as in Task Manager's GPU column; a card's is its busiest engine with all its processes
/// added up (engines of one type are separate engines: never added together), as in Task Manager's GPU page.
pub(crate) struct GpuEngines {
    query: Option<Query>,
    counter: Option<Counter>,
    buf: Vec<u64>,
}

/// Per-process engine readings. The same engine number on different cards
/// names different resources and must stay separate when grouping applications.
pub(crate) type ProcessEngines = HashMap<u32, Vec<((u64, u32), f32)>>;

impl GpuEngines {
    pub fn new() -> Self {
        let query = Query::open();
        let counter = query.as_ref().and_then(|q| q.add(r"\GPU Engine(*)\Utilization Percentage"));
        if let Some(q) = &query {
            q.collect(); // the first reading only starts the count
        }
        GpuEngines { query, counter, buf: Vec::new() }
    }

    /// Fills `out` (process id → engine loads) and `cards` (card → 0–100), counting only the real cards in `luids`.
    /// False: unreadable on this PC.
    pub fn read(&mut self, luids: &[u64], out: &mut ProcessEngines, cards: &mut HashMap<u64, f32>) -> bool {
        out.clear();
        cards.clear();
        let mut engines: HashMap<(u64, u32), f64> = HashMap::new();
        let (Some(q), Some(c)) = (&self.query, &self.counter) else { return false };
        if !q.collect() {
            return false;
        }
        let read = c.each(&mut self.buf, |name, v| {
            // Record a measured zero once per adapter. Merely opening a PDH
            // counter is no proof that every adapter returned data.
            if !v.is_finite() || v < 0.0 || (v == 0.0 && cards.len() == luids.len()) { return; }
            let Some(luid) = instance_luid(name).filter(|l| luids.contains(l)) else { return };
            if v == 0.0 {
                cards.entry(luid).or_insert(0.0);
                return;
            }
            if let Some(engine) = instance_engine(name) {
                if let Some(pid) = instance_pid(name) {
                    out.entry(pid).or_default().push(((luid, engine), v.min(100.) as f32));
                }
                *engines.entry((luid, engine)).or_insert(0.0) += v;
            }
        });
        for ((luid, _), v) in engines {
            let slot = cards.entry(luid).or_insert(0.0);
            *slot = slot.max(v.min(100.0) as f32);
        }
        read && !cards.is_empty()
    }
}

/// NVIDIA's own library, only as a fallback for the temperature (asking it can wake a sleeping laptop card, so
/// Windows' reading always comes first).
mod nvapi {
    #[cfg(target_arch = "x86_64")]
    mod imp {
        use windows::core::{s, w};
        use windows::Win32::Foundation::HMODULE;
        use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryExW, LOAD_LIBRARY_SEARCH_SYSTEM32};

        #[repr(C)]
        struct Thermal {
            version: u32,
            count: u32,
            sensor: [[i32; 5]; 3], // controller, default min, default max, current °C, target
        }

        pub struct Nvapi {
            gpu: usize,
            thermal: unsafe extern "C" fn(usize, u32, *mut Thermal) -> i32,
        }

        unsafe fn query(lib: HMODULE, id: u32) -> Option<usize> {
            unsafe {
                let q: unsafe extern "C" fn(u32) -> usize = std::mem::transmute(GetProcAddress(lib, s!("nvapi_QueryInterface"))?);
                Some(q(id)).filter(|&p| p != 0)
            }
        }

        impl Nvapi {
            pub fn load() -> Option<Self> {
                // One module reference and one initialization per process, even
                // when the page repeatedly stops and recreates its sampler.
                type Enumerate = unsafe extern "C" fn(*mut [usize; 64], *mut u32) -> i32;
                type ThermalFn = unsafe extern "C" fn(usize, u32, *mut Thermal) -> i32;
                static API: std::sync::OnceLock<Option<(Enumerate, ThermalFn)>> = std::sync::OnceLock::new();
                let (enumerate, thermal) = (*API.get_or_init(|| unsafe {
                    let lib = LoadLibraryExW(w!("nvapi64.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32).ok()?;
                    let init: unsafe extern "C" fn() -> i32 = std::mem::transmute(query(lib, 0x0150_E828)?);
                    let enumerate: Enumerate = std::mem::transmute(query(lib, 0xE5AC_921F)?);
                    let thermal: ThermalFn = std::mem::transmute(query(lib, 0xE364_0A56)?);
                    (init() == 0).then_some((enumerate, thermal))
                }))?;
                unsafe {
                    let (mut gpus, mut n) = ([0usize; 64], 0u32);
                    (enumerate(&mut gpus, &mut n) == 0 && n == 1).then_some(Nvapi { gpu: gpus[0], thermal })
                }
            }

            pub fn temperature(&self) -> Option<f32> {
                let mut t = Thermal { version: size_of::<Thermal>() as u32 | 2 << 16, count: 0, sensor: [[0; 5]; 3] };
                let ok = unsafe { (self.thermal)(self.gpu, 15 /* every sensor */, &mut t) } == 0;
                let c = t.sensor[0][3] as f32;
                (ok && t.count > 0 && c > 0.0 && c < 125.0).then_some(c)
            }
        }
    }

    #[cfg(not(target_arch = "x86_64"))]
    mod imp {
        pub struct Nvapi;
        impl Nvapi {
            pub fn load() -> Option<Self> {
                None
            }
            pub fn temperature(&self) -> Option<f32> {
                None
            }
        }
    }

    pub use imp::Nvapi;
}

/// The NVIDIA library's own reading, for checking the Windows one against (the probe uses it).
#[doc(hidden)]
pub fn nvapi_temperature() -> Option<f32> {
    nvapi::Nvapi::load()?.temperature()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counter_names() {
        let name = "pid_32220_luid_0x00000000_0x00013A61_phys_0_eng_4_engtype_Copy";
        assert_eq!(instance_pid(name), Some(32220));
        assert_eq!(instance_luid(name), Some(0x13A61));
        assert_eq!(instance_luid("pid_4_luid_0x00000001_0x0000beef_phys_0_eng_0_engtype_3D"), Some(0x1_0000_BEEF));
        assert_eq!(instance_pid("luid_0x00000000_0x00013A61_phys_0"), None);
        assert_eq!(instance_luid("nonsense"), None);
        assert_eq!((instance_engine(name), instance_engine("pid_4_luid_0x0_0x1_phys_1_eng_12_engtype_3D")), (Some(4), Some(1 << 16 | 12)));
        assert_eq!(instance_engine("pid_4_luid_0x0_0x1_phys_0"), None);
    }

    #[test]
    fn reads_without_panicking() {
        // (a build machine may have no card at all: only that nothing breaks, and that numbers stay in range)
        let mut r = GpuReader::new();
        r.read();
        std::thread::sleep(std::time::Duration::from_millis(120));
        let (mut e, mut pids, mut cards) = (GpuEngines::new(), HashMap::new(), HashMap::new());
        e.read(&r.luids(), &mut pids, &mut cards);
        assert!(pids.values().flatten().map(|(_, load)| load).chain(cards.values()).all(|v| (0.0..=100.0).contains(v)) && cards.keys().all(|l| r.luids().contains(l)));
        for g in r.read() {
            assert!(g.load.is_none_or(|l| (0.0..=100.0).contains(&l)), "{g:?}");
            assert!(g.temp_c.is_none_or(|t| t > 0.0 && t < 125.0), "{g:?}");
        }
    }
}
