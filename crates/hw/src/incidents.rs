//! Local, read-only Windows incident history. Only allowlisted system fields
//! leave this worker. Never persist the XML, paths, user names or message bodies.
use crate::strain::{StrainEvent, StrainLog, StrainSample};
use pixo_core::{paths, time};
use std::{
    collections::VecDeque,
    io::{Seek, SeekFrom, Write},
    sync::{mpsc, Arc, Mutex},
    time::{Duration, Instant},
};
use windows::{
    core::PCWSTR,
    Win32::{
        Foundation::{CloseHandle, ERROR_NO_MORE_ITEMS, HANDLE, WAIT_OBJECT_0},
        System::{
            EventLog::*,
            Threading::{CreateEventW, WaitForSingleObject},
        },
    },
};

const SOURCES: [(&str, &str); 3] = [
    ("System", "EventID=41 or EventID=1001 or EventID=4101 or EventID=18 or EventID=2004 or EventID=7 or EventID=51"),
    ("Application", "EventID=1000 or EventID=1002"),
    ("Microsoft-Windows-Windows Defender/Operational", "EventID=1116 or EventID=1117 or EventID=1118 or EventID=1119"),
];

struct Event(EVT_HANDLE);
impl Drop for Event {
    fn drop(&mut self) {
        unsafe {
            let _ = EvtClose(self.0);
        }
    }
}
struct Signal(HANDLE);
impl Drop for Signal {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}
struct Channel {
    // Close subscription before the signal it references.
    stream: Event,
    signal: Signal,
    index: usize,
}

impl Channel {
    fn connect(index: usize, history: &mut Vec<StrainEvent>) -> windows::core::Result<Self> {
        let (name, ids) = SOURCES[index];
        let path = crate::wide(name);
        let query = crate::wide(&format!("*[System[({ids})]]"));
        unsafe {
            let signal = Signal(CreateEventW(None, false, false, PCWSTR::null())?);
            let stream = Event(EvtSubscribe(
                None,
                Some(signal.0),
                PCWSTR(path.as_ptr()),
                PCWSTR(query.as_ptr()),
                None,
                None,
                None,
                EvtSubscribeToFutureEvents.0,
            )?);
            // Subscribe before backfill so a record cannot fall between them.
            let recent = crate::wide(&format!(
                "*[System[({ids}) and TimeCreated[timediff(@SystemTime) <= 86400000]]]"
            ));
            let past = Event(EvtQuery(
                None,
                PCWSTR(path.as_ptr()),
                PCWSTR(recent.as_ptr()),
                EvtQueryChannelPath.0 | EvtQueryReverseDirection.0,
            )?);
            read_events(index, &past, history)?;
            Ok(Self {
                stream,
                signal,
                index,
            })
        }
    }

    fn poll(&self, out: &mut Vec<StrainEvent>) -> windows::core::Result<()> {
        if unsafe { WaitForSingleObject(self.signal.0, 0) } == WAIT_OBJECT_0 {
            read_events(self.index, &self.stream, out)?;
        }
        Ok(())
    }
}

fn read_events(
    index: usize,
    stream: &Event,
    out: &mut Vec<StrainEvent>,
) -> windows::core::Result<()> {
    let mut xml = vec![0u16; 4096];
    for _ in 0..128 {
        let mut next = [0isize];
        let mut count = 0;
        unsafe {
            if let Err(e) = EvtNext(stream.0, &mut next, 0, 0, &mut count) {
                if e.code() == ERROR_NO_MORE_ITEMS.to_hresult()
                    || e.code() == windows::Win32::Foundation::ERROR_TIMEOUT.to_hresult()
                {
                    break;
                }
                return Err(e);
            }
            if count != 1 {
                break;
            }
            let event = Event(EVT_HANDLE(next[0]));
            let mut used = 0;
            let mut fields = 0;
            for _ in 0..2 {
                let bytes = (xml.len() * 2) as u32;
                if EvtRender(
                    None,
                    event.0,
                    EvtRenderEventXml.0,
                    bytes,
                    Some(xml.as_mut_ptr().cast()),
                    &mut used,
                    &mut fields,
                )
                .is_ok()
                {
                    if let Some(record) =
                        classify(index, &crate::from_wide(&xml[..used as usize / 2]))
                    {
                        out.push(record);
                    }
                    break;
                }
                if used <= bytes || used > 262144 {
                    break;
                }
                xml.resize(used as usize / 2, 0);
            }
        }
    }
    Ok(())
}

fn attribute<'a>(xml: &'a str, key: &str) -> Option<&'a str> {
    let tail = xml.split_once(key)?.1;
    let quote = tail.chars().next()?;
    if !matches!(quote, '\'' | '"') {
        return None;
    }
    tail[1..].split_once(quote).map(|s| s.0)
}

fn classify(channel: usize, xml: &str) -> Option<StrainEvent> {
    let sys = xml.split_once("<System>")?.1.split_once("</System>")?.0;
    let provider = attribute(sys, "<Provider Name=")?;
    let id: u32 = sys
        .split_once("<EventID")?
        .1
        .split_once('>')?
        .1
        .split_once('<')?
        .0
        .parse()
        .ok()?;
    let record: u64 = sys
        .split_once("<EventRecordID>")?
        .1
        .split_once('<')?
        .0
        .parse()
        .ok()?;
    let at = time::parse_iso(attribute(sys, "SystemTime=")?)?;
    let (key, name, note) = match (channel, provider, id) {
        (0, "Microsoft-Windows-Kernel-Power", 41) => ("restart", "Unexpected restart", "Windows started after an unclean shutdown. This does not identify the cause."),
        (0, "Microsoft-Windows-WER-SystemErrorReporting", 1001) => ("bugcheck", "Windows stop error", "Windows recorded a system crash after restarting. Check the stop code in Event Viewer."),
        (0, "Display", 4101) => ("display", "Display driver recovered", "Windows reset an unresponsive display driver. Check for repeated resets."),
        (0, "Microsoft-Windows-WHEA-Logger", 18) => ("hardware", "Fatal hardware error", "Review the hardware error record in Event Viewer for the component."),
        (0, "Microsoft-Windows-Resource-Exhaustion-Detector", 2004) => ("memory", "Low virtual memory", "Windows reported memory pressure. Check committed memory and open apps."),
        (0, "disk", 7 | 51) => ("disk", "Disk I/O error", "Windows reported a disk error. Back up important files and check drive health."),
        (1, "Application Error", 1000) => ("crash", "App crash", "An app stopped unexpectedly. Event Viewer lists the faulting application and module."),
        (1, "Application Hang", 1002) => ("hang", "App stopped responding", "Windows reported a hang. The event time can be later than the start of the freeze."),
        (2, "Microsoft-Windows-Windows Defender", 1116) => ("defender", "Threat detected", "Defender detected a threat. Check Windows Security protection history for the current status."),
        (2, "Microsoft-Windows-Windows Defender", 1117) => ("defender", "Defender took action", "Check protection history to see what action Defender took."),
        (2, "Microsoft-Windows-Windows Defender", 1118 | 1119) => ("defender", "Threat action failed", "Defender reported an error during remediation. Review Windows Security."),
        _ => return None,
    };
    let mut causes = vec![
        format!("{provider} · ID {id} · record {record}"),
        note.into(),
    ];
    if key == "restart" {
        let code = xml
            .split("BugcheckCode")
            .nth(1)
            .and_then(|s| s.split_once('>'))
            .and_then(|(_, s)| s.split_once('<'))
            .and_then(|(v, _)| v.parse::<u32>().ok());
        if let Some(n) = code.filter(|&n| n != 0) {
            causes.push(format!("Stop code 0x{n:08X}"));
        }
    }
    Some(StrainEvent {
        at: time::iso_utc(at),
        key: format!("win:{key}"),
        name: name.into(),
        causes,
        ..Default::default()
    })
}

// A fixed-size ring of aggregate measurements. No app names, no window titles.
// Write one slot every five seconds instead of rewriting the log on each tick.
const SLOT: usize = 256;
const SLOTS: usize = 40;
fn restore(path: &std::path::Path, now: i64) -> VecDeque<StrainSample> {
    let mut history = Vec::new();
    if let Ok(bytes) = std::fs::read(path) {
        for block in bytes.chunks_exact(SLOT).take(SLOTS) {
            if let Ok(sample) = serde_json::from_slice::<StrainSample>(block) {
                if time::parse_iso(&sample.at).is_some_and(|t| (now - 1800..=now).contains(&t)) {
                    history.push(sample);
                }
            }
        }
    }
    history.sort_by(|a, b| a.at.cmp(&b.at));
    history.dedup_by(|a, b| a.at == b.at);
    history.into()
}

fn checkpoint(path: &std::path::Path, at: i64, sample: &StrainSample) -> std::io::Result<()> {
    let mut bytes = [b' '; SLOT];
    serde_json::to_writer(&mut bytes[..], sample)?;
    let mut f = std::fs::OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(false)
        .open(path)?;
    f.seek(SeekFrom::Start(
        ((at as u64 / 5) % SLOTS as u64) * SLOT as u64,
    ))?;
    f.write_all(&bytes)
}

fn attach(event: &mut StrainEvent, history: &VecDeque<StrainSample>, boot: i64) {
    let Some(mut end) = time::parse_iso(&event.at) else {
        return;
    };
    if matches!(event.key.as_str(), "win:restart" | "win:bugcheck") {
        // Event 41 and WER 1001 are written after reboot. Never present the
        // new session's measurements as the condition of the failed one.
        let previous = history
            .iter()
            .rev()
            .filter_map(|s| time::parse_iso(&s.at))
            .find(|&t| t < boot && t >= boot - 900);
        let Some(last) = previous.filter(|_| (boot..=boot + 300).contains(&end)) else {
            return;
        };
        event.causes.push(format!("Windows logged this at {}. Timeline ends at the last saved reading before boot. Exact crash time unknown.", event.at));
        event.at = time::iso_utc(last);
        event.key = "win:reboot".into();
        end = last;
    }
    for s in history {
        let Some(t) = time::parse_iso(&s.at) else {
            continue;
        };
        if t == end {
            event.now = s.clone();
        } else if (end - 60..end).contains(&t) {
            event.before.push(s.clone());
        }
    }
}

pub struct Recorder(mpsc::SyncSender<StrainSample>);
impl Recorder {
    pub fn start(log: Arc<Mutex<StrainLog>>) -> Option<Self> {
        let (tx, rx) = mpsc::sync_channel(32);
        std::thread::Builder::new()
            .name("pixo-incidents".into())
            .spawn(move || run(rx, log))
            .ok()?;
        Some(Self(tx))
    }

    pub fn push(&self, sample: StrainSample) {
        let _ = self.0.try_send(sample);
    }
}

fn run(rx: mpsc::Receiver<StrainSample>, log: Arc<Mutex<StrainLog>>) {
    let path = paths::data("incident-history.bin");
    let now = time::now_unix();
    let boot = now - (time::tick_ms() / 1000) as i64;
    let mut history = restore(&path, now);
    let mut saved = 0;
    let mut channels: [Option<Channel>; 3] = [None, None, None];
    let mut retry = Instant::now();
    let mut check = retry;
    loop {
        match rx.recv_timeout(check.saturating_duration_since(Instant::now())) {
            Ok(sample) => {
                let Some(at) = time::parse_iso(&sample.at) else {
                    continue;
                };
                if history.back().is_some_and(|s| s.at == sample.at) {
                    history.pop_back();
                }
                if at / 5 != saved {
                    saved = at / 5;
                    let _ = checkpoint(&path, at, &sample);
                }
                history.push_back(sample);
                while history.len() > 180 {
                    history.pop_front();
                }
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => return,
            Err(mpsc::RecvTimeoutError::Timeout) => {}
        }
        if Instant::now() < check {
            continue;
        }
        let mut events = Vec::new();
        for (i, slot) in channels.iter_mut().enumerate() {
            if slot.is_none() && Instant::now() >= retry {
                *slot = Channel::connect(i, &mut events).ok();
            }
            if slot.as_ref().is_some_and(|c| c.poll(&mut events).is_err()) {
                *slot = None;
            }
        }
        if Instant::now() >= retry {
            retry = Instant::now() + Duration::from_secs(300);
        }
        for e in &mut events {
            attach(e, &history, boot);
        }
        let mut state = log.lock().unwrap_or_else(|e| e.into_inner());
        state.status(match channels.iter().filter(|s| s.is_some()).count() {
            0 => "Windows logs unavailable",
            3 => "Windows logs connected",
            _ if channels[2].is_none() => "Defender log unavailable",
            _ => "Some Windows logs unavailable",
        });
        state.import(events);
        check = Instant::now() + Duration::from_secs(4);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn xml(provider: &str, id: u32) -> String {
        format!("<Event><System><Provider Name='{provider}'/><EventID Qualifiers='0'>{id}</EventID><TimeCreated SystemTime='2026-12-21T14:00:17.800Z'/><EventRecordID>531</EventRecordID></System><EventData><Data Name='Path'>private-path</Data><Data Name='BugcheckCode'>159</Data></EventData></Event>")
    }
    fn sample(at: i64) -> StrainSample {
        StrainSample {
            at: time::iso_utc(at),
            cpu: 83.,
            ram: 72.,
            ..Default::default()
        }
    }
    #[test]
    fn exact_provider_no_private_payload() {
        assert!(classify(1, &xml("Wrong", 1000)).is_none());
        assert!(classify(0, &xml("Application Error", 1000)).is_none());
        for (index, provider, id) in [
            (2, "Microsoft-Windows-Windows Defender", 1116),
            (1, "Application Error", 1000),
            (0, "Microsoft-Windows-Kernel-Power", 41),
        ] {
            let event = classify(index, &xml(provider, id)).unwrap();
            assert_eq!(event.at, "2026-12-21T14:00:17Z");
            assert!(!serde_json::to_string(&event)
                .unwrap()
                .contains("private-path"));
            if id == 41 {
                assert!(event.causes.iter().any(|s| s.contains("0x0000009F")));
            }
        }
    }

    #[test]
    fn no_future_or_invented_reading() {
        let mut e = classify(1, &xml("Application Error", 1000)).unwrap();
        let t = time::parse_iso(&e.at).unwrap();
        let h = [-61, -60, -3, 1]
            .into_iter()
            .map(|i| sample(t + i))
            .collect();
        attach(&mut e, &h, t - 200);
        assert_eq!(e.before, [sample(t - 60), sample(t - 3)]);
        assert!(e.now.at.is_empty());
        let mut reboot = classify(0, &xml("Microsoft-Windows-Kernel-Power", 41)).unwrap();
        attach(&mut reboot, &h, t - 2);
        assert_eq!(reboot.now.at, sample(t - 3).at);
        assert_eq!(reboot.key, "win:reboot");
        assert!(reboot.causes.last().unwrap().contains("unknown"));
    }

    #[test]
    fn history_survives_restart_and_is_bounded() {
        let path = std::env::temp_dir().join(format!(
            "pixo-incident-{}-{}.test",
            std::process::id(),
            time::tick_ms()
        ));
        for t in (1000..1250).step_by(5) {
            checkpoint(&path, t, &sample(t)).unwrap();
        }
        let saved = restore(&path, 1250);
        let size = std::fs::metadata(&path).unwrap().len();
        std::fs::remove_file(path).unwrap();
        assert_eq!(saved.len(), SLOTS);
        assert_eq!(saved.back(), Some(&sample(1245)));
        assert_eq!(size, (SLOT * SLOTS) as u64);
    }

    #[test]
    #[ignore = "read-only Windows channel integration check"]
    fn local_channels() {
        for (i, (name, _)) in SOURCES.iter().enumerate() {
            let mut events = Vec::new();
            let stream = Channel::connect(i, &mut events).unwrap();
            stream.poll(&mut events).unwrap();
            eprintln!("{name}: {} recognized records", events.len());
        }
    }
}
