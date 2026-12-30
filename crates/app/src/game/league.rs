//! Opt-in League Game Client API. No player IDs or response bodies leave the worker.
//! https://developer.riotgames.com/docs/lol#game-client-api
use pixo_page_gaming::history::Score;
use std::{ffi::c_void, sync::mpsc, time::Duration};
use windows::{
    core::{w, PCWSTR},
    Win32::{Networking::WinHttp::*, Security::Cryptography::*},
};

pub(super) fn eligible(path: &str) -> bool {
    std::path::Path::new(path)
        .file_name()
        .is_some_and(|name| name.eq_ignore_ascii_case("League of Legends.exe"))
}

pub(super) struct Reader {
    _cancel: mpsc::Sender<()>,
    result: mpsc::Receiver<Score>,
}
impl Reader {
    pub(super) fn start() -> Option<Self> {
        let (cancel, stop) = mpsc::channel();
        let (tx, result) = mpsc::channel();
        std::thread::Builder::new()
            .name("league-recap".into())
            .spawn(move || {
                let mut delay = Duration::ZERO;
                while matches!(
                    stop.recv_timeout(delay),
                    Err(mpsc::RecvTimeoutError::Timeout)
                ) {
                    if let Some(data) = request() {
                        if let Some(score) = final_score(&data) {
                            let _ = tx.send(score);
                            break;
                        }
                        delay = Duration::from_secs(1);
                    } else {
                        // During launch the endpoint can take a few seconds to appear.
                        // Back off on failures, recover quickly once a response arrives.
                        delay =
                            (delay * 2).clamp(Duration::from_millis(500), Duration::from_secs(8))
                    }
                }
            })
            .ok()?;
        Some(Self {
            _cancel: cancel,
            result,
        })
    }
    pub(super) fn score(&self) -> Option<Score> {
        self.result.try_recv().ok()
    }
}

fn final_score(data: &[u8]) -> Option<Score> {
    // During play, avoid building a full JSON tree just to discard it.
    if !data.windows(9).any(|s| s == br#""GameEnd""#) {
        return None;
    }
    let json: serde_json::Value = serde_json::from_slice(data).ok()?;
    if json["gameData"]["gameMode"]
        .as_str()
        .is_some_and(|mode| mode.eq_ignore_ascii_case("TFT"))
    {
        return None;
    }
    let riot = json["activePlayer"]["riotId"].as_str()?.trim();
    if riot.is_empty() {
        return None;
    }
    let mut ends = json["events"]["Events"]
        .as_array()?
        .iter()
        .filter(|e| e["EventName"] == "GameEnd");
    let end = ends.next()?;
    if ends.next().is_some() {
        return None;
    }
    let won = match end["Result"].as_str() {
        Some("Win") => Some(true),
        Some("Lose" | "Loss") => Some(false),
        _ => None,
    };
    let mut matches = json["allPlayers"]
        .as_array()?
        .iter()
        .filter(|p| p["riotId"].as_str() == Some(riot));
    let player = matches.next()?;
    let scores = &player["scores"];
    let champion = player["championName"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty() && s.len() <= 96 && !s.chars().any(char::is_control))
        .map(str::to_owned);
    if matches.next().is_some() {
        return None;
    }
    let read = |k: &str| u32::try_from(scores[k].as_u64()?).ok();
    Some(Score {
        champion,
        won,
        creeps: read("creepScore"),
        kills: read("kills")?,
        deaths: read("deaths")?,
        assists: read("assists")?,
    })
}

struct Handle(*mut c_void);
impl Handle {
    fn new(p: *mut c_void) -> Option<Self> {
        (!p.is_null()).then(|| Self(p))
    }
}
impl Drop for Handle {
    fn drop(&mut self) {
        unsafe {
            let _ = WinHttpCloseHandle(self.0);
        }
    }
}
struct Certificate(*const CERT_CONTEXT);
impl Drop for Certificate {
    fn drop(&mut self) {
        unsafe {
            let _ = CertFreeCertificateContext(Some(self.0));
        }
    }
}
impl Certificate {
    // DER form of https://static.developer.riotgames.com/docs/lol/riotgames.pem
    fn riot() -> Option<Self> {
        let ptr = unsafe {
            CertCreateCertificateContext(X509_ASN_ENCODING, include_bytes!("riotgames.der"))
        };
        (!ptr.is_null()).then(|| Self(ptr))
    }
    fn verifies(&self, peer: &Certificate) -> bool {
        // Both contexts are owned until the synchronous verification returns.
        unsafe {
            CertVerifyTimeValidity(None, (*self.0).pCertInfo) == 0
                && CertVerifyTimeValidity(None, (*peer.0).pCertInfo) == 0
                && CryptVerifyCertificateSignatureEx(
                    None,
                    X509_ASN_ENCODING,
                    CRYPT_VERIFY_CERT_SIGN_SUBJECT_CERT,
                    peer.0.cast(),
                    CRYPT_VERIFY_CERT_SIGN_ISSUER_CERT,
                    Some(self.0.cast()),
                    CRYPT_VERIFY_CERT_FLAGS(0),
                    None,
                )
                .is_ok()
        }
    }
}

fn request() -> Option<Vec<u8>> {
    // Riot uses its own private CA. Trust only that CA on this one loopback
    // request, keep hostname/date checks, never follow a redirect or use a proxy.
    // No changes to the Windows trust store or Pixo's normal HTTPS client.
    unsafe {
        let session = Handle::new(WinHttpOpen(
            w!("Pixo Gaming"),
            WINHTTP_ACCESS_TYPE_NO_PROXY,
            PCWSTR::null(),
            PCWSTR::null(),
            0,
        ))?;
        let conn = Handle::new(WinHttpConnect(session.0, w!("127.0.0.1"), 2999, 0))?;
        let h = Handle::new(WinHttpOpenRequest(
            conn.0,
            w!("GET"),
            w!("/liveclientdata/allgamedata"),
            PCWSTR::null(),
            PCWSTR::null(),
            std::ptr::null(),
            WINHTTP_FLAG_SECURE,
        ))?;
        WinHttpSetTimeouts(h.0, 600, 600, 600, 800).ok()?;
        let disabled =
            WINHTTP_DISABLE_REDIRECTS | WINHTTP_DISABLE_COOKIES | WINHTTP_DISABLE_AUTHENTICATION;
        WinHttpSetOption(
            Some(h.0),
            WINHTTP_OPTION_DISABLE_FEATURE,
            Some(&disabled.to_ne_bytes()),
        )
        .ok()?;
        WinHttpSetOption(
            Some(h.0),
            WINHTTP_OPTION_SECURITY_FLAGS,
            Some(&SECURITY_FLAG_IGNORE_UNKNOWN_CA.to_ne_bytes()),
        )
        .ok()?;
        WinHttpSendRequest(h.0, None, None, 0, 0, 0).ok()?;
        WinHttpReceiveResponse(h.0, std::ptr::null_mut()).ok()?;
        let mut peer: *const CERT_CONTEXT = std::ptr::null();
        let mut size = std::mem::size_of_val(&peer) as u32;
        WinHttpQueryOption(
            h.0,
            WINHTTP_OPTION_SERVER_CERT_CONTEXT,
            Some((&mut peer as *mut *const CERT_CONTEXT).cast()),
            &mut size,
        )
        .ok()?;
        if peer.is_null() {
            return None;
        }
        let peer = Certificate(peer);
        if !Certificate::riot()?.verifies(&peer) {
            return None;
        }
        let mut status = 0u32;
        let mut len = 4;
        WinHttpQueryHeaders(
            h.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            PCWSTR::null(),
            Some((&mut status as *mut u32).cast()),
            &mut len,
            std::ptr::null_mut(),
        )
        .ok()?;
        if status != 200 {
            return None;
        }
        let mut result = Vec::new();
        let mut chunk = [0u8; 16384];
        loop {
            let mut n = 0;
            WinHttpReadData(h.0, chunk.as_mut_ptr().cast(), chunk.len() as u32, &mut n).ok()?;
            if n == 0 {
                return Some(result);
            }
            if result.len() + n as usize > 1024 * 1024 {
                return None;
            }
            result.extend_from_slice(&chunk[..n as usize]);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn final_only_and_the_local_player_only() {
        let mut data = serde_json::json!({"activePlayer":{"riotId":"User#1"},"allPlayers":[
            {"riotId":"User#2","scores":{"kills":32,"deaths":1,"assists":2}},
            {"riotId":"User#1","scores":{"kills":0,"deaths":4,"assists":9}}],
            "events":{"Events":[{"EventName":"GameStart"}]}});
        assert_eq!(final_score(data.to_string().as_bytes()), None);
        data["events"]["Events"][0]["EventName"] = "GameEnd".into();
        assert_eq!(
            final_score(data.to_string().as_bytes()),
            Some(Score {
                kills: 0,
                deaths: 4,
                assists: 9,
                ..Default::default()
            })
        );
        data["allPlayers"][1]["championName"] = "Annie".into();
        data["allPlayers"][1]["scores"]["creepScore"] = 145.into();
        for (result, expected) in [("Win", Some(true)), ("Lose", Some(false)), ("Remake", None)] {
            data["events"]["Events"][0]["Result"] = result.into();
            let score = final_score(data.to_string().as_bytes()).unwrap();
            assert_eq!(score.won, expected);
            assert_eq!(score.creeps, Some(145));
            assert_eq!(score.champion.as_deref(), Some("Annie"));
        }
        data["gameData"]["gameMode"] = "TFT".into();
        assert_eq!(final_score(data.to_string().as_bytes()), None);
        data["gameData"]["gameMode"] = "CLASSIC".into();
        data["allPlayers"][0]["riotId"] = "User#1".into();
        assert_eq!(final_score(data.to_string().as_bytes()), None);
        data["allPlayers"][0]["riotId"] = "User#2".into();
        data["allPlayers"][1]["scores"]["kills"] = (-1).into();
        assert_eq!(final_score(data.to_string().as_bytes()), None);
    }
    #[test]
    fn bundled_authority_is_valid_and_process_name_is_exact() {
        let ca = Certificate::riot().unwrap();
        assert!(ca.verifies(&ca));
        assert!(eligible(r"C:\Test\Game\League of Legends.exe"));
        assert!(!eligible(r"C:\Test\LeagueClient.exe"));
    }
}
