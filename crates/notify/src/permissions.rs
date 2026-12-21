//! Only explicit Windows opt-outs are evidence of a block. A missing key
//! says nothing about in-app notification settings or browser site grants.
use std::{
    cell::RefCell,
    time::{Duration, Instant},
};
use windows::{
    core::PCWSTR,
    Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD},
};

const SENDERS: &[(&str, &str)] = &[
    ("com.squirrel.Discord.Discord", "Discord"),
    ("5319275A.WhatsAppDesktop_cv1g1gvanyjgm!App", "WhatsApp"),
    ("Chrome", "Chrome"),
    ("Brave", "Brave"),
    ("MSEdge", "Edge"),
];

fn read(path: &str, name: &str) -> Option<u32> {
    let key: Vec<u16> = path.encode_utf16().chain([0]).collect();
    let field: Vec<u16> = name.encode_utf16().chain([0]).collect();
    let mut value = 0u32;
    let mut size = 4;
    unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            PCWSTR(key.as_ptr()),
            PCWSTR(field.as_ptr()),
            RRF_RT_REG_DWORD,
            None,
            Some((&mut value as *mut u32).cast()),
            Some(&mut size),
        )
    }
    .is_ok()
    .then_some(value)
}

fn diagnosis(get: impl Fn(&str, &str) -> Option<u32>) -> Option<String> {
    if get(
        r"Software\Microsoft\Windows\CurrentVersion\PushNotifications",
        "ToastEnabled",
    ) == Some(0)
    {
        return Some("Windows notifications are turned off.".into());
    }
    let blocked: Vec<_> = SENDERS
        .iter()
        .filter_map(|(id, name)| {
            let key =
                format!(r"Software\Microsoft\Windows\CurrentVersion\Notifications\Settings\{id}");
            (get(&key, "Enabled") == Some(0)).then_some(*name)
        })
        .collect();
    (!blocked.is_empty()).then(|| format!("Windows alerts are off for {}.", blocked.join(", ")))
}

/// Called only in notification help and preferences. No background polling.
pub fn blocked_senders() -> Option<String> {
    thread_local! {
        static CACHE: RefCell<Option<(Instant,Option<String>)>> = const {RefCell::new(None)};
    }
    CACHE.with(|cache| {
        let mut slot = cache.borrow_mut();
        if let Some((at, text)) = slot.as_ref() {
            if at.elapsed() < Duration::from_secs(5) {
                return text.clone();
            }
        }
        let result = diagnosis(read);
        *slot = Some((Instant::now(), result.clone()));
        result
    })
}

#[test]
fn only_explicit_opt_out_is_reported() {
    assert_eq!(diagnosis(|_, _| None), None);
    assert_eq!(diagnosis(|_, _| Some(1)), None);
    assert_eq!(
        diagnosis(|key, _| key.ends_with(r"\Chrome").then_some(0)).as_deref(),
        Some("Windows alerts are off for Chrome.")
    );
    assert_eq!(
        diagnosis(|_, _| Some(0)).as_deref(),
        Some("Windows notifications are turned off.")
    );
}
