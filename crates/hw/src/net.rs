//! The network: the adapter the internet really goes through (the one holding the default route), its speed down
//! and up, this PC's address on it, and the round trip to the internet.

use crate::from_wide;
use std::collections::VecDeque;
use std::net::{SocketAddr, TcpStream, UdpSocket};
use std::sync::mpsc::{sync_channel, Receiver, SyncSender, TryRecvError};
use std::time::{Duration, Instant};
use windows::core::PCWSTR;
use windows::Win32::Foundation::{CloseHandle, GetLastError, ERROR_IO_PENDING, HANDLE, WAIT_OBJECT_0};
use windows::Win32::NetworkManagement::IpHelper::*;
use windows::Win32::Networking::WinSock::{AF_INET6, SOCKADDR, SOCKADDR_IN6};
use windows::Win32::System::Threading::{CreateEventW, WaitForSingleObject};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Adapter {
    /// Windows' name for the connection: "Wi-Fi", "Ethernet".
    pub name: String,
    /// The hardware: "Intel(R) Wi-Fi 6 AX201 160MHz".
    pub description: String,
    pub wifi: bool,
    /// The link's speed as Windows reports it (megabits per second).
    pub link_mbps: Option<u32>,
    pub rx_mbps: Option<u32>,
    pub tx_mbps: Option<u32>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Net {
    /// Offline has been confirmed, or two counters from the same interface are available.
    pub ready: bool,
    /// A route to the internet exists (not yet proof the internet answers: see `Ping::ms`).
    pub online: bool,
    pub adapter: Option<Adapter>,
    /// Bytes per second through that one adapter since the last reading, unsmoothed.
    pub down_bps: f64,
    pub up_bps: f64,
    /// This PC's address on that adapter. For copying, not for showing (it would end up in a stream).
    pub local_ip: Option<String>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Ping {
    /// The latest round trip in ms. `None`: nothing answered (or offline).
    pub ms: Option<u32>,
    /// The median of the last few: what a call or a game will feel.
    pub typical_ms: Option<u32>,
    /// How much the round trip wobbles.
    pub jitter_ms: Option<u32>,
}

/// Speeds from the adapter's byte counters. A changed adapter, a counter that went back or a long gap (sleep) starts
/// the count again instead of showing a burst.
#[derive(Default)]
pub(crate) struct Traffic {
    ready: bool,
    rx: u64,
    tx: u64,
    at: Option<u64>,
    last: (f64, f64),
}

impl Traffic {
    pub fn step(&mut self, rx: u64, tx: u64, now_ms: u64, valid: bool) -> (f64, f64) {
        let elapsed = self.at.filter(|_| valid).map(|at| now_ms.saturating_sub(at));
        match elapsed {
            Some(e) if e > 0 && e <= 5000 && rx >= self.rx && tx >= self.tx => {
                if e < 150 {
                    return self.last; // too close to the last reading to divide by
                }
                self.last = ((rx - self.rx) as f64 * 1000.0 / e as f64, (tx - self.tx) as f64 * 1000.0 / e as f64);
                self.ready = true;
            }
            _ => {
                self.last = (0.0, 0.0);
                self.ready = false;
            }
        }
        (self.rx, self.tx, self.at) = (rx, tx, valid.then_some(now_ms));
        self.last
    }
}

/// The typical round trip and the jitter, from the last five on the same network.
#[derive(Default)]
pub(crate) struct PingTrack {
    network: String,
    at: u64,
    pings: VecDeque<u32>,
}

impl PingTrack {
    pub fn note(&mut self, network: &str, ms: Option<u32>, now_ms: u64) -> Ping {
        if self.network != network || now_ms.saturating_sub(self.at) > 15000 || ms.is_none() {
            self.pings.clear();
        }
        if self.network != network {
            self.network = network.to_string();
        }
        self.at = now_ms;
        let Some(m) = ms else { return Ping::default() };
        self.pings.push_back(m);
        while self.pings.len() > 5 {
            self.pings.pop_front();
        }
        if self.pings.len() == 1 {
            return Ping { ms, typical_ms: ms, jitter_ms: None };
        }
        let mut sorted: Vec<u32> = self.pings.iter().copied().collect();
        sorted.sort_unstable();
        let median = (sorted[sorted.len() / 2] + sorted[(sorted.len() - 1) / 2] + 1) / 2;
        let wobble: u32 = self.pings.iter().zip(self.pings.iter().skip(1)).map(|(a, b)| a.abs_diff(*b)).sum();
        let jitter = (wobble as f64 / (self.pings.len() - 1) as f64).round() as u32;
        Ping { ms, typical_ms: Some(median), jitter_ms: Some(jitter) }
    }
}

/// The adapter Windows would send a packet to the internet through (IPv4, else IPv6). `None`: no route, offline.
fn default_interface() -> Option<u32> {
    let mut index = 0u32;
    unsafe {
        if GetBestInterface(u32::from_ne_bytes([1, 1, 1, 1]), &mut index) == 0 && index != 0 {
            return Some(index);
        }
        let mut to = SOCKADDR_IN6 { sin6_family: AF_INET6, ..Default::default() };
        to.sin6_addr.u.Byte = [0x26, 0x06, 0x47, 0, 0x47, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0x11, 0x11]; // 2606:4700:4700::1111
        (GetBestInterfaceEx(&to as *const SOCKADDR_IN6 as *const SOCKADDR, &mut index) == 0 && index != 0).then_some(index)
    }
}

/// The address Windows would use as the source toward the internet. Nothing is sent: a UDP "connection" only
/// picks the route.
fn local_ip() -> Option<String> {
    let pick = |bind: &str, to: &str| {
        let s = UdpSocket::bind(bind).ok()?;
        s.connect(to).ok()?;
        Some(s.local_addr().ok()?.ip().to_string())
    };
    pick("0.0.0.0:0", "1.1.1.1:53").or_else(|| pick("[::]:0", "[2606:4700:4700::1111]:53"))
}

pub(crate) struct NetReader {
    index: Option<u32>,
    luid: Option<u64>,
    index_at: Option<Instant>,
    adapter: Option<Adapter>,
    traffic: Traffic,
    ip: Option<String>,
    ip_at: Option<Instant>,
    started: Instant,
}

impl NetReader {
    pub fn new() -> Self {
        NetReader { index: None, luid: None, index_at: None, adapter: None, traffic: Traffic::default(), ip: None, ip_at: None, started: Instant::now() }
    }

    /// Passive reads need only Windows interface counters. Resolve the copyable
    /// address on demand, and check the route immediately when the page returns.
    pub fn read(&mut self, details: bool) -> Net {
        if !details {
            self.ip = None;
            self.ip_at = None;
        }
        // which adapter carries the default route: looked up again every 5 s (Wi-Fi to cable, a VPN on)
        let refresh = (details && self.ip_at.is_none()) || self.index_at.is_none_or(|t| t.elapsed().as_secs() >= 5);
        if refresh {
            let index = default_interface();
            if index != self.index {
                (self.index, self.adapter, self.ip_at) = (index, None, None);
                self.traffic = Traffic::default(); // counted again from here: no jump from the change
            }
            self.index_at = Some(Instant::now());
        }
        let now_ms = self.started.elapsed().as_millis() as u64;
        let mut row = MIB_IF_ROW2 { InterfaceIndex: self.index.unwrap_or(0), ..Default::default() };
        let live = self.index.is_some() && unsafe { GetIfEntry2(&mut row) }.is_ok() && row.Type != IF_TYPE_SOFTWARE_LOOPBACK
            && row.OperStatus == windows::Win32::NetworkManagement::Ndis::IfOperStatusUp;
        if !live {
            self.traffic.step(0, 0, now_ms, false);
            (self.adapter, self.ip, self.index_at, self.ip_at) = (None, None, None, None); // (look for a route again at the next reading)
            return Net { ready: true, ..Net::default() };
        }
        // Windows can reuse an interface index after an adapter reconnects.
        let luid = unsafe { row.InterfaceLuid.Value };
        if self.luid.replace(luid) != Some(luid) {
            self.traffic = Traffic::default();
            (self.adapter, self.ip, self.ip_at) = (None, None, None);
        }
        // A Wi-Fi link renegotiates without changing its interface index.
        let mbps = |bps: u64| {
            let speed = bps / 1_000_000;
            (1..1_000_000).contains(&speed).then_some(speed as u32)
        };
        let rx = mbps(row.ReceiveLinkSpeed);
        let tx = mbps(row.TransmitLinkSpeed);
        let link = rx.zip(tx).map(|(r,t)| r.min(t)).or(rx).or(tx);
        if refresh { self.adapter = None; }
        if let Some(adapter) = &mut self.adapter {
            adapter.link_mbps = link;
            adapter.rx_mbps = rx;
            adapter.tx_mbps = tx;
        } else {
            self.adapter = Some(Adapter {
                name: from_wide(&row.Alias),
                description: from_wide(&row.Description),
                wifi: row.Type == IF_TYPE_IEEE80211,
                link_mbps: link, rx_mbps: rx, tx_mbps: tx,
            });
        }
        if details && self.ip_at.is_none_or(|t| t.elapsed().as_secs() >= 20) {
            self.ip = local_ip();
            self.ip_at = Some(Instant::now());
        }
        let (down, up) = self.traffic.step(row.InOctets, row.OutOctets, now_ms, true);
        Net { ready: self.traffic.ready, online: true, adapter: self.adapter.clone(), down_bps: down, up_bps: up, local_ip: self.ip.clone() }
    }
}

const HOSTS: [[u8; 4]; 3] = [[1, 1, 1, 1], [8, 8, 8, 8], [9, 9, 9, 9]];
const PAYLOAD: &[u8; 32] = b"abcdefghijklmnopqrstuvwabcdefghi";

/// Created only on networks that block ICMP. Keep at most one handshake
/// outstanding so a timeout never holds up the next byte-counter reading.
struct TcpProbe {
    start: SyncSender<()>,
    answer: Receiver<Option<u32>>,
    pending: Option<Instant>,
}

impl TcpProbe {
    fn new(mut measure: impl FnMut() -> Option<u32> + Send + 'static) -> Option<Self> {
        let (start, requests) = sync_channel(1);
        let (results, answer) = sync_channel(1);
        std::thread::Builder::new().name("pixo-tcp-ping".into()).spawn(move || {
            while requests.recv().is_ok() {
                if results.send(measure()).is_err() { break; }
            }
        }).ok()?;
        Some(Self { start, answer, pending: None })
    }

    fn begin(&mut self) -> bool {
        if self.pending.is_some() || self.start.try_send(()).is_err() { return false; }
        self.pending = Some(Instant::now());
        true
    }

    fn poll(&mut self) -> Option<Option<u32>> {
        let started = self.pending?;
        let answer = match self.answer.try_recv() {
            Ok(value) if started.elapsed() <= Duration::from_secs(3) => value,
            Err(TryRecvError::Empty) => return None,
            _ => None,
        };
        self.pending = None;
        Some(answer)
    }
}

/// The round trip, without ever making the sampler wait for a reply: an echo is sent, and its answer (timed by
/// Windows' network stack, to the millisecond) is picked up at a later reading. Three public servers are tried in
/// turn; when none answers a ping (offices and some providers filter it), a TCP handshake is timed instead.
pub(crate) struct Pinger {
    icmp: HANDLE,
    event: HANDLE,
    reply: Box<[u64; 32]>,
    pending: Option<(usize, Instant)>,
    round_at: Option<Instant>,
    tcp_until: Option<Instant>,
    tcp: Option<TcpProbe>,
    track: PingTrack,
    shown: Ping,
    started: Instant,
}

// the handles are only used by the sampler thread that owns the Pinger
unsafe impl Send for Pinger {}

impl Pinger {
    pub fn new() -> Self {
        let icmp = unsafe { IcmpCreateFile() }.unwrap_or_default();
        let event = unsafe { CreateEventW(None, false, false, PCWSTR::null()) }.unwrap_or_default();
        Pinger { icmp, event, reply: Box::new([0; 32]), pending: None, round_at: None, tcp_until: None, tcp: None, track: PingTrack::default(), shown: Ping::default(), started: Instant::now() }
    }

    fn start_tcp(&mut self, network: &str, now_ms: u64) {
        self.round_at = Some(Instant::now());
        if self.tcp.is_none() {
            self.tcp = TcpProbe::new(tcp_round_trip);
        }
        if !self.tcp.as_mut().is_some_and(TcpProbe::begin) {
            self.tcp = None;
            self.shown = self.track.note(network, None, now_ms);
        }
    }

    fn send(&mut self, host: usize, network: &str, now_ms: u64) {
        let to = u32::from_ne_bytes(HOSTS[host]);
        let size = size_of_val(&*self.reply) as u32;
        let sent = unsafe { IcmpSendEcho2(self.icmp, Some(self.event), None, None, to, PAYLOAD.as_ptr() as _, PAYLOAD.len() as u16, None, self.reply.as_mut_ptr() as _, size, 1200) };
        // with an event the call returns at once: "pending" is the normal answer
        let waiting = sent != 0 || unsafe { GetLastError() } == ERROR_IO_PENDING;
        self.pending = waiting.then(|| (host, Instant::now()));
        if !waiting {
            // Synchronous errors never signal the event. Don't leave the
            // previous round trip on screen indefinitely.
            self.start_tcp(network, now_ms);
        }
    }

    /// The answer to the echo in flight: `Some(Some(ms))` it came, `Some(None)` it failed, `None` still waiting.
    fn answer(&mut self) -> Option<Option<u32>> {
        let (_, sent) = self.pending?;
        if unsafe { WaitForSingleObject(self.event, 0) } != WAIT_OBJECT_0 {
            if sent.elapsed() <= Duration::from_secs(3) { return None; }
            // No signal is not proof of completion. Close the pending echo
            // before reusing its reply storage or event for a new request.
            let network = std::mem::take(&mut self.track.network);
            *self = Self::new();
            self.track.network = network;
            return Some(None);
        }
        if sent.elapsed() > Duration::from_secs(3) { return Some(None); }
        let got = unsafe { IcmpParseReplies(self.reply.as_mut_ptr() as _, size_of_val(&*self.reply) as u32) };
        let reply = unsafe { &*(self.reply.as_ptr() as *const ICMP_ECHO_REPLY) };
        Some((got > 0 && reply.Status == 0).then_some(reply.RoundTripTime))
    }

    /// Call at every reading; a new round starts every 3 s. `network`: the adapter's name (a change forgets the
    /// history).
    pub fn step(&mut self, online: bool, network: &str) -> Ping {
        let now_ms = self.started.elapsed().as_millis() as u64;
        // Finish the old probe with its own handles and reply buffer. Its result
        // and TCP fallback policy belong only to the previous route.
        if self.track.network != network {
            if self.round_at.is_some() { *self = Self::new(); }
            self.track.network = network.to_owned();
        }
        if !online || self.icmp.is_invalid() || self.event.is_invalid() {
            self.shown = self.track.note(network, None, now_ms);
            return self.shown;
        }
        if let Some(probe) = self.tcp.as_mut().filter(|p| p.pending.is_some()) {
            let Some(ms) = probe.poll() else { return self.shown };
            if ms.is_some() && self.tcp_until.is_none() {
                self.tcp_until = Some(Instant::now() + Duration::from_secs(120));
            }
            if ms.is_none() {
                self.tcp = None;
                self.tcp_until = None;
            }
            self.shown = self.track.note(network, ms, now_ms);
        }
        if let Some(answer) = self.answer() {
            let host = self.pending.take().map(|p| p.0).unwrap_or(HOSTS.len());
            match answer {
                Some(ms) => self.shown = self.track.note(network, Some(ms), now_ms),
                None if host + 1 < HOSTS.len() => self.send(host + 1, network, now_ms),
                None => self.start_tcp(network, now_ms),
            }
        }
        if self.pending.is_none() && self.round_at.is_none_or(|t| t.elapsed() >= Duration::from_millis(2900)) {
            self.round_at = Some(Instant::now());
            if self.tcp_until.is_some_and(|t| Instant::now() < t) {
                self.start_tcp(network, now_ms);
            } else {
                self.tcp = None;
                self.tcp_until = None;
                self.send(0, network, now_ms);
            }
        }
        self.shown
    }
}

impl Drop for Pinger {
    fn drop(&mut self) {
        unsafe {
            if !self.icmp.is_invalid() {
                let _ = IcmpCloseHandle(self.icmp); // (also cancels an echo still in flight, before its buffer goes)
            }
            if !self.event.is_invalid() {
                let _ = CloseHandle(self.event);
            }
        }
    }
}

/// A single background reading for smart alerts when the Hardware page is closed.
/// No sampler is kept active. A blocked probe is unknown, not evidence of poor Wi-Fi.
pub fn connection_sample() -> Option<(String, u32)> {
    let net = NetReader::new().read(false);
    if !net.online { return None; }
    Some((net.adapter?.name, tcp_round_trip()?))
}

fn tcp_round_trip() -> Option<u32> {
    [[1, 1, 1, 1], [8, 8, 8, 8]].iter().find_map(|ip| {
        let at = Instant::now();
        TcpStream::connect_timeout(&SocketAddr::from((*ip, 443)), Duration::from_millis(700)).ok()?;
        Some((at.elapsed().as_millis() as u32).max(1))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blocked_ping_cannot_block_or_queue_network_samples() {
        let (release, gate) = sync_channel(1);
        let mut probe = TcpProbe::new(move || gate.recv().ok()).unwrap();
        assert!(probe.begin());
        assert_eq!(probe.poll(), None);
        assert!(!probe.begin());
        release.send(42).unwrap();
        let limit = Instant::now() + Duration::from_secs(2);
        loop {
            if let Some(ms) = probe.poll() {
                assert_eq!(ms, Some(42));
                break;
            }
            assert!(Instant::now() < limit);
            std::thread::yield_now();
        }
        assert!(probe.begin());
        probe.pending = Some(Instant::now() - Duration::from_secs(5));
        release.send(80).unwrap();
        while probe.pending.is_some() {
            assert_ne!(probe.poll(), Some(Some(80)));
            assert!(Instant::now() < limit);
            std::thread::yield_now();
        }
    }

    #[test]
    fn speed_is_bytes_over_time() {
        let mut t = Traffic::default();
        assert_eq!(t.step(1000, 500, 10_000, true), (0.0, 0.0)); // the first reading only starts the count
        assert!(!t.ready);
        assert_eq!(t.step(3000, 1500, 11_000, true), (2000.0, 1000.0));
        assert!(t.ready);
        assert_eq!(t.step(3500, 1500, 11_500, true), (1000.0, 0.0));
        assert_eq!(t.step(3600, 1500, 11_550, true), (1000.0, 0.0)); // 50 ms later: too soon, the last value
        assert_eq!(t.step(4500, 2500, 12_500, true), (1000.0, 1000.0)); // (counted from 11.5 s: nothing lost)
    }

    #[test]
    fn no_burst_after_a_gap_a_reset_or_a_new_adapter() {
        let mut t = Traffic::default();
        t.step(1000, 1000, 1000, true);
        assert_eq!(t.step(9_000_000, 1000, 60_000, true), (0.0, 0.0)); // the PC slept
        assert!(!t.ready);
        assert_eq!(t.step(9_001_000, 2000, 61_000, true), (1000.0, 1000.0));
        assert_eq!(t.step(500, 100, 62_000, true), (0.0, 0.0)); // counters went back (driver restart)
        assert_eq!(t.step(1500, 100, 63_000, true), (1000.0, 0.0));
        assert_eq!(t.step(0, 0, 64_000, false), (0.0, 0.0)); // offline
        assert_eq!(t.step(5_000_000, 0, 65_000, true), (0.0, 0.0)); // back on another adapter: starts again
    }

    #[test]
    fn typical_ping_and_jitter() {
        let mut p = PingTrack::default();
        assert_eq!(p.note("Wi-Fi", Some(20), 0), Ping { ms: Some(20), typical_ms: Some(20), jitter_ms: None });
        assert_eq!(p.note("Wi-Fi", Some(30), 3000), Ping { ms: Some(30), typical_ms: Some(25), jitter_ms: Some(10) });
        // one slow reply doesn't move the typical value
        assert_eq!(p.note("Wi-Fi", Some(200), 6000), Ping { ms: Some(200), typical_ms: Some(30), jitter_ms: Some(90) });
        for (i, ms) in [22, 24, 21, 23].into_iter().enumerate() {
            p.note("Wi-Fi", Some(ms), 9000 + i as u64 * 3000);
        }
        let last = p.note("Wi-Fi", Some(22), 21_000);
        assert_eq!((last.typical_ms, last.jitter_ms), (Some(22), Some(2))); // only the last five count
        assert_eq!(p.note("Wi-Fi", None, 24_000), Ping::default()); // a failure forgets the history
        assert_eq!(p.note("Wi-Fi", Some(40), 27_000).jitter_ms, None);
        assert_eq!(p.note("Ethernet", Some(5), 30_000).typical_ms, Some(5)); // another network too
    }
}
