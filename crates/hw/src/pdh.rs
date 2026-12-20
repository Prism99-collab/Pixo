//! Windows' performance counters (PDH), by their English names so they work on a Windows in any language.

use crate::wide;
use windows::core::{PCWSTR, PWSTR};
use windows::Win32::System::Performance::*;

pub(crate) struct Query(PDH_HQUERY);
pub(crate) struct Counter(PDH_HCOUNTER);

// PDH handles are plain tokens; each query is only ever used by the one sampler thread that owns it.
unsafe impl Send for Query {}
unsafe impl Send for Counter {}

fn valid(status: u32, v: f64) -> bool {
    (status == PDH_CSTATUS_VALID_DATA || status == PDH_CSTATUS_NEW_DATA) && v.is_finite()
}

impl Query {
    pub fn open() -> Option<Self> {
        let mut q = PDH_HQUERY::default();
        (unsafe { PdhOpenQueryW(PCWSTR::null(), 0, &mut q) } == 0).then_some(Query(q))
    }

    /// `None`: this PC has no such counter (an old Windows, a VM, a driver without it).
    pub fn add(&self, path: &str) -> Option<Counter> {
        let w = wide(path);
        let mut c = PDH_HCOUNTER::default();
        (unsafe { PdhAddEnglishCounterW(self.0, PCWSTR(w.as_ptr()), 0, &mut c) } == 0).then_some(Counter(c))
    }

    /// Rates are measured between two collects: the first one only starts the count.
    pub fn collect(&self) -> bool {
        unsafe { PdhCollectQueryData(self.0) == 0 }
    }
}

impl Drop for Query {
    fn drop(&mut self) {
        unsafe { PdhCloseQuery(self.0) };
    }
}

impl Counter {
    pub fn value(&self) -> Option<f64> {
        let mut v = PDH_FMT_COUNTERVALUE::default();
        let r = unsafe { PdhGetFormattedCounterValue(self.0, PDH_FMT_DOUBLE, None, &mut v) };
        let d = unsafe { v.Anonymous.doubleValue };
        (r == 0 && valid(v.CStatus, d)).then_some(d)
    }

    /// Every instance of a `(*)` counter with a usable value: its name (ASCII) and the value. `buf` is kept by the
    /// caller between calls so nothing is allocated per reading. False: nothing could be read.
    pub fn each(&self, buf: &mut Vec<u64>, mut f: impl FnMut(&str, f64)) -> bool {
        let (mut size, mut count) = ((buf.len() * 8) as u32, 0u32);
        let ptr = |b: &mut Vec<u64>| (!b.is_empty()).then(|| b.as_mut_ptr() as *mut PDH_FMT_COUNTERVALUE_ITEM_W);
        let mut r = unsafe { PdhGetFormattedCounterArrayW(self.0, PDH_FMT_DOUBLE, &mut size, &mut count, ptr(buf)) };
        if r == PDH_MORE_DATA {
            buf.resize(size as usize / 8 + 256, 0); // (room for a few more instances next time)
            size = (buf.len() * 8) as u32;
            r = unsafe { PdhGetFormattedCounterArrayW(self.0, PDH_FMT_DOUBLE, &mut size, &mut count, ptr(buf)) };
        }
        if r != 0 || buf.is_empty() {
            return false;
        }
        let items = unsafe { std::slice::from_raw_parts(buf.as_ptr() as *const PDH_FMT_COUNTERVALUE_ITEM_W, count as usize) };
        let mut name = [0u8; 160];
        for it in items {
            let v = unsafe { it.FmtValue.Anonymous.doubleValue };
            if valid(it.FmtValue.CStatus, v) {
                f(ascii(it.szName, &mut name), v);
            }
        }
        true
    }
}

fn ascii(p: PWSTR, out: &mut [u8; 160]) -> &str {
    let mut n = 0;
    if !p.is_null() {
        unsafe {
            while n < out.len() {
                let c = *p.0.add(n);
                if c == 0 {
                    break;
                }
                out[n] = if c < 128 { c as u8 } else { b'?' };
                n += 1;
            }
        }
    }
    std::str::from_utf8(&out[..n]).unwrap_or("")
}
