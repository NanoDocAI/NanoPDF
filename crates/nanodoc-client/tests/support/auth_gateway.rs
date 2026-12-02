//! Synthetic product-auth gateway shared by native GUI and public-tool integration tests.
use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, AtomicI64, AtomicU16, AtomicUsize, Ordering},
};
use std::time::{Duration, Instant};

pub const ACCESS_TOKEN: &str = "oat_mock_0";
#[allow(dead_code)]
pub struct AuthGateway {
    pub base: String,
    pub region_country: Arc<Mutex<String>>,
    pub region_status: Arc<AtomicU16>,
    pub region_queries: Arc<AtomicUsize>,
    pub region_blocked: Arc<AtomicBool>,
    pub requests: Arc<Mutex<Vec<String>>>,
    pub oauth_status: Arc<AtomicU16>,
    pub oauth_expires_in: Arc<AtomicI64>,
    pub oauth_refreshes: Arc<AtomicUsize>,
    pub account_subject: Arc<Mutex<String>>,
    stop: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
}
impl AuthGateway {
    pub fn new(archive: Vec<u8>) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let base = format!("http://{}/nanodoc", listener.local_addr().unwrap());
        let region_country = Arc::new(Mutex::new("CN".to_owned()));
        let country = region_country.clone();
        let region_status = Arc::new(AtomicU16::new(200));
        let region_http = region_status.clone();
        let region_queries = Arc::new(AtomicUsize::new(0));
        let queries = region_queries.clone();
        let region_blocked = Arc::new(AtomicBool::new(false));
        let blocked = region_blocked.clone();
        let requests = Arc::new(Mutex::new(Vec::new()));
        let captured = requests.clone();
        let oauth_status = Arc::new(AtomicU16::new(200));
        let token_status = oauth_status.clone();
        let oauth_expires_in = Arc::new(AtomicI64::new(3600));
        let expires_in = oauth_expires_in.clone();
        let oauth_refreshes = Arc::new(AtomicUsize::new(0));
        let refreshes = oauth_refreshes.clone();
        let account_subject = Arc::new(Mutex::new("synthetic-account-1".to_owned()));
        let subject = account_subject.clone();
        let stop = Arc::new(AtomicBool::new(false));
        let stopped = stop.clone();
        let thread = std::thread::spawn(move || {
            let end = Instant::now() + Duration::from_secs(40);
            while !stopped.load(Ordering::Relaxed) && Instant::now() < end {
                let (mut socket, _) = match listener.accept() {
                    Ok(accepted) => accepted,
                    Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                        std::thread::sleep(Duration::from_millis(5));
                        continue;
                    }
                    Err(_) => return,
                };
                // Accepted sockets can inherit the listener's nonblocking mode.
                // Request headers and bodies may arrive after accept or in separate packets.
                socket.set_nonblocking(false).unwrap();
                socket.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
                let mut bytes = Vec::new();
                loop {
                    let mut buf = [0; 8192];
                    let Ok(n) = socket.read(&mut buf) else {
                        break;
                    };
                    if n == 0 {
                        break;
                    }
                    bytes.extend_from_slice(&buf[..n]);
                    if bytes.len() > 1024 * 1024 {
                        break;
                    }
                    if let Some(i) = bytes.windows(4).position(|w| w == b"\r\n\r\n") {
                        let head = String::from_utf8_lossy(&bytes[..i]).to_ascii_lowercase();
                        let size = head.lines().find_map(|l| l.strip_prefix("content-length: ").and_then(|v| v.parse::<usize>().ok())).unwrap_or(0);
                        if bytes.len() >= i + 4 + size {
                            break;
                        }
                    }
                }
                let req = String::from_utf8_lossy(&bytes).to_string();
                if req.trim().is_empty() {
                    continue;
                }
                let path = req.split_whitespace().nth(1).unwrap_or("").to_owned();
                let lower = req.to_ascii_lowercase();
                captured.lock().unwrap().push(req.clone());
                let mut status = 200;
                let mut headers = "Content-Type: application/json\r\n";
                let body = match path.as_str() {
                    "/nanodoc/region" => {
                        status = region_http.load(Ordering::Relaxed);
                        let body = serde_json::json!({"country":*country.lock().unwrap()}).to_string().into_bytes();
                        queries.fetch_add(1, Ordering::Release);
                        while blocked.load(Ordering::Acquire) && !stopped.load(Ordering::Relaxed) && Instant::now() < end {
                            std::thread::sleep(Duration::from_millis(5));
                        }
                        body
                    }
                    "/nanodoc/oauth/token" => {
                        status = token_status.load(Ordering::Relaxed);
                        if status != 200 {
                            if status == 401 {
                                br#"{"error":"invalid_grant","error_description":"secret-must-not-leak"}"#.to_vec()
                            } else {
                                br#"{"error":"server_error"}"#.to_vec()
                            }
                        } else {
                            let version = if req.contains("grant_type=refresh_token") { refreshes.fetch_add(1, Ordering::Relaxed) + 1 } else { 0 };
                            serde_json::json!({"access_token":if version == 0 { ACCESS_TOKEN.to_owned() } else { format!("oat_mock_{version}") },"refresh_token":format!("ort_mock_{version}"),
                                "token_type":"Bearer","expires_in":expires_in.load(Ordering::Relaxed),"scope":"offline_access"})
                            .to_string()
                            .into_bytes()
                        }
                    }
                    "/nanodoc/oauth/revoke" => {
                        status = 200;
                        Vec::new()
                    }
                    "/nanodoc/web/me" => {
                        if !lower.contains("authorization: bearer oat_mock_") {
                            status = 401;
                            b"{}".to_vec()
                        } else {
                            serde_json::json!({"subject":*subject.lock().unwrap(),"name":"Synthetic NanoDoc account"}).to_string().into_bytes()
                        }
                    }
                    "/nanodoc/web/parse" => {
                        if !lower.contains("authorization: bearer oat_mock_") {
                            status = 401;
                            b"{}".to_vec()
                        } else {
                            br#"{"job_id":7,"status":"completed"}"#.to_vec()
                        }
                    }
                    "/nanodoc/web/parse/7" | "/nanodoc/web/parse/7?wait_seconds=1" => br#"{"job_id":7,"status":"completed"}"#.to_vec(),
                    "/nanodoc/web/parse/7/result" => {
                        headers = "Content-Type: application/zip\r\n";
                        archive.clone()
                    }
                    _ => {
                        status = 404;
                        b"{}".to_vec()
                    }
                };
                let _ = write!(socket, "HTTP/1.1 {status} Test\r\n{headers}Content-Length: {}\r\nConnection: close\r\n\r\n", body.len());
                let _ = socket.write_all(&body);
            }
        });
        Self {
            base,
            region_country,
            region_status,
            region_queries,
            region_blocked,
            requests,
            oauth_status,
            oauth_expires_in,
            oauth_refreshes,
            account_subject,
            stop,
            thread: Some(thread),
        }
    }
}
impl Drop for AuthGateway {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(thread) = self.thread.take() {
            // The test's request assertions report failures; never panic again during cleanup.
            let _ = thread.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cleanup_does_not_panic_when_the_gateway_worker_failed() {
        let gateway = AuthGateway {
            account_subject: Arc::new(Mutex::new("synthetic-account-1".into())),
            base: String::new(),
            region_country: Arc::new(Mutex::new("CN".into())),
            region_status: Arc::new(AtomicU16::new(200)),
            region_queries: Arc::new(AtomicUsize::new(0)),
            region_blocked: Arc::new(AtomicBool::new(false)),
            requests: Arc::new(Mutex::new(Vec::new())),
            oauth_status: Arc::new(AtomicU16::new(200)),
            oauth_expires_in: Arc::new(AtomicI64::new(3600)),
            oauth_refreshes: Arc::new(AtomicUsize::new(0)),
            stop: Arc::new(AtomicBool::new(false)),
            thread: Some(std::thread::spawn(|| panic!("synthetic gateway worker failure"))),
        };
        drop(gateway);
    }
}
