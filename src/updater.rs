//! Opt-in GitHub release checker using built-in `winhttp.dll` (zero external crates).
//! Never runs automatically on startup — only executes when triggered from the `F8` menu.

use std::ffi::c_void;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

pub const CURRENT_VERSION: &str = "3.1.0";
pub static STATUS: Mutex<String> = Mutex::new(String::new());
static CHECKING: AtomicBool = AtomicBool::new(false);

#[link(name = "winhttp")]
unsafe extern "system" {
    fn WinHttpOpen(agent: *const u16, access: u32, proxy: *const u16, bypass: *const u16, flags: u32) -> *mut c_void;
    fn WinHttpConnect(session: *mut c_void, server: *const u16, port: u16, reserved: u32) -> *mut c_void;
    fn WinHttpOpenRequest(
        conn: *mut c_void,
        verb: *const u16,
        obj: *const u16,
        version: *const u16,
        referrer: *const u16,
        accept: *const *const u16,
        flags: u32,
    ) -> *mut c_void;
    fn WinHttpSendRequest(
        req: *mut c_void,
        headers: *const u16,
        headers_len: u32,
        opt: *const c_void,
        opt_len: u32,
        total_len: u32,
        ctx: usize,
    ) -> i32;
    fn WinHttpReceiveResponse(req: *mut c_void, reserved: *mut c_void) -> i32;
    fn WinHttpReadData(req: *mut c_void, buf: *mut c_void, to_read: u32, read: *mut u32) -> i32;
    fn WinHttpCloseHandle(h: *mut c_void) -> i32;
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn extract_tag(json: &str) -> Option<String> {
    let idx = json.find("\"tag_name\"")?;
    let rest = &json[idx + 10..];
    let colon = rest.find(':')?;
    let after = rest[colon + 1..].trim_start();
    let inner = after.strip_prefix('"')?;
    let end = inner.find('"')?;
    Some(inner[..end].to_owned())
}

fn fetch_latest_tag() -> Option<String> {
    const WINHTTP_FLAG_SECURE: u32 = 0x0080_0000;
    const INTERNET_DEFAULT_HTTPS_PORT: u16 = 443;
    let ua = wide("WheelFFB/3.1.0");
    let host = wide("api.github.com");
    let verb = wide("GET");
    let path = wide("/repos/gorys4121/Larp-FFB-mod/releases/latest");
    let hdr = wide("Accept: application/vnd.github+json\r\n");

    unsafe {
        let ses = WinHttpOpen(ua.as_ptr(), 0, std::ptr::null(), std::ptr::null(), 0);
        if ses.is_null() {
            return None;
        }
        let conn = WinHttpConnect(ses, host.as_ptr(), INTERNET_DEFAULT_HTTPS_PORT, 0);
        let mut body = Vec::new();
        if !conn.is_null() {
            let req = WinHttpOpenRequest(
                conn,
                verb.as_ptr(),
                path.as_ptr(),
                std::ptr::null(),
                std::ptr::null(),
                std::ptr::null(),
                WINHTTP_FLAG_SECURE,
            );
            if !req.is_null() {
                let ok = WinHttpSendRequest(req, hdr.as_ptr(), u32::MAX, std::ptr::null(), 0, 0, 0) != 0
                    && WinHttpReceiveResponse(req, std::ptr::null_mut()) != 0;
                if ok {
                    let mut buf = [0u8; 4096];
                    loop {
                        let mut n = 0u32;
                        if WinHttpReadData(req, buf.as_mut_ptr().cast(), buf.len() as u32, &mut n) == 0 || n == 0 {
                            break;
                        }
                        body.extend_from_slice(&buf[..n as usize]);
                        if body.len() > 65_536 {
                            break;
                        }
                    }
                }
                let _ = WinHttpCloseHandle(req);
            }
            let _ = WinHttpCloseHandle(conn);
        }
        let _ = WinHttpCloseHandle(ses);
        let text = String::from_utf8_lossy(&body);
        extract_tag(&text)
    }
}

pub fn check_async() {
    if CHECKING.swap(true, Relaxed) {
        return;
    }
    if let Ok(mut g) = STATUS.lock() {
        *g = "Checking...".to_owned();
    }
    std::thread::spawn(|| {
        let res = match fetch_latest_tag() {
            Some(tag) => {
                let clean = tag.trim_start_matches(['v', 'V']);
                if clean == CURRENT_VERSION {
                    format!("Up to date (v{CURRENT_VERSION})")
                } else {
                    format!("Update available: {tag}")
                }
            }
            None => "Update check failed".to_owned(),
        };
        if let Ok(mut g) = STATUS.lock() {
            *g = res;
        }
        CHECKING.store(false, Relaxed);
    });
}
