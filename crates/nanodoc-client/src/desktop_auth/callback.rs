//! Bounded loopback HTTP transport; it never exchanges codes or owns account tokens.
use crate::Error;
use reqwest::Url;
use std::io::{Read as _, Write as _};
use std::net::{TcpListener, TcpStream};
use std::sync::mpsc;
use std::time::{Duration, Instant};

const COMPLETION_GRACE: Duration = Duration::from_secs(30);
pub(super) const RECEIVED: &str = "NanoDoc sign-in response received. Return to NanoPDF to check the sign-in result.";
const COMPLETE: &str = "NanoDoc sign-in complete. You can return to NanoPDF.";
const FAILED: &str = "NanoDoc sign-in could not be completed. Return to NanoPDF to retry.";

/// Keep retries available during the exchange and briefly after its owner is dropped.
/// Only the already accepted state/code receives a receipt; no retry redeems a code.
pub(super) fn keep_available(
    listener: TcpListener,
    redirect_uri: String,
    state: String,
    code: String,
    mut deadline: Instant,
) -> Result<mpsc::Sender<bool>, Error> {
    let (completion, outcome) = mpsc::channel();
    std::thread::Builder::new()
        .name("nanodoc-callback".into())
        .spawn(move || {
            let mut result = None;
            while Instant::now() < deadline {
                let request = match listener.accept() {
                    Ok((mut socket, peer)) => {
                        if !peer.ip().is_loopback() {
                            continue;
                        }
                        let valid = read_callback(&mut socket, &redirect_uri, &state).ok().flatten().as_deref() == Some(code.as_str());
                        Some((socket, valid))
                    }
                    Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => None,
                    Err(_) => break,
                };
                // Read the latest outcome after the request, so a connection opened
                // during token exchange can receive the final result. Desktop success
                // cleanup drops the login and sets its cancel flag; this receipt-only
                // listener must outlive both.
                match outcome.try_recv() {
                    Ok(success) => {
                        result = Some(success);
                        deadline = Instant::now() + COMPLETION_GRACE;
                    }
                    Err(mpsc::TryRecvError::Disconnected) if result.is_none() => break,
                    _ => {}
                }
                match request {
                    Some((mut socket, valid)) => {
                        let (status, message) = if !valid {
                            (400, "Invalid sign-in callback.")
                        } else {
                            match result {
                                Some(true) => (200, COMPLETE),
                                Some(false) => (502, FAILED),
                                None => (200, RECEIVED),
                            }
                        };
                        respond(&mut socket, status, message);
                    }
                    None => std::thread::sleep(Duration::from_millis(20)),
                }
            }
        })
        .map_err(|_| Error::Login("could not keep the local sign-in callback available"))?;
    Ok(completion)
}

pub(super) fn read_callback(socket: &mut TcpStream, redirect_uri: &str, state: &str) -> Result<Option<String>, Error> {
    socket.set_nonblocking(false)?;
    socket.set_read_timeout(Some(Duration::from_millis(100)))?;
    socket.set_write_timeout(Some(Duration::from_secs(1)))?;
    let deadline = Instant::now() + Duration::from_millis(400);
    let mut bytes = Vec::new();
    while bytes.len() < 8192 && Instant::now() < deadline {
        let mut buf = [0; 1024];
        let count = match socket.read(&mut buf) {
            Ok(count) => count,
            Err(error) if matches!(error.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut | std::io::ErrorKind::Interrupted) => {
                continue;
            }
            Err(error) => return Err(error.into()),
        };
        if count == 0 {
            break;
        }
        bytes.extend_from_slice(buf.get(..count).ok_or(Error::Login("invalid callback"))?);
        if bytes.windows(4).any(|window| window == b"\r\n\r\n") {
            return parse_callback(&bytes, redirect_uri, state);
        }
    }
    Err(Error::Login("invalid callback"))
}

pub(super) fn parse_callback(bytes: &[u8], redirect_uri: &str, state: &str) -> Result<Option<String>, Error> {
    let text = std::str::from_utf8(bytes).map_err(|_| Error::Login("invalid callback"))?;
    let mut lines = text.split("\r\n");
    let mut request = lines.next().unwrap_or_default().split_whitespace();
    if request.next() != Some("GET") {
        return Ok(None);
    }
    let target = request.next().unwrap_or_default();
    if !target.starts_with('/') || target.starts_with("//") || request.next() != Some("HTTP/1.1") || request.next().is_some() {
        return Ok(None);
    }
    let redirect = Url::parse(redirect_uri).map_err(|_| Error::Login("invalid callback"))?;
    let expected_host = format!("127.0.0.1:{}", redirect.port().ok_or(Error::Login("invalid callback"))?);
    let hosts: Vec<_> = lines
        .take_while(|line| !line.is_empty())
        .filter_map(|line| line.split_once(':'))
        .filter(|(key, _)| key.eq_ignore_ascii_case("host"))
        .map(|(_, value)| value.trim())
        .collect();
    if hosts != [expected_host.as_str()] {
        return Ok(None);
    }
    let url = Url::parse(&format!("http://{expected_host}{target}")).map_err(|_| Error::Login("invalid callback"))?;
    if url.path() != redirect.path() || url.fragment().is_some() {
        return Ok(None);
    }
    let pairs: Vec<_> = url.query_pairs().collect();
    let one = |name: &str| {
        let mut values = pairs.iter().filter(|(key, _)| key == name).map(|(_, value)| value.as_ref());
        let first = values.next();
        if values.next().is_some() { None } else { first }
    };
    if one("state") != Some(state) {
        return Ok(None);
    }
    if one("error").is_some() && !pairs.iter().any(|(key, _)| key == "code") {
        return Err(Error::OAuthDenied);
    }
    match one("code") {
        Some(code)
            if (code.len() <= 2048 && !code.is_empty() && code.bytes().all(|b| b.is_ascii_graphic()))
                && !pairs.iter().any(|(key, _)| key == "error") =>
        {
            Ok(Some(code.to_owned()))
        }
        _ => Ok(None),
    }
}

pub(super) fn respond(socket: &mut TcpStream, status: u16, message: &str) {
    let reason = if status == 200 {
        "OK"
    } else if status == 404 {
        "Not Found"
    } else if status == 502 {
        "Bad Gateway"
    } else {
        "Bad Request"
    };
    let body = format!("<!doctype html><meta charset=\"utf-8\"><title>NanoDoc</title><p>{}</p>", html_escape(message));
    let response = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: text/html; charset=utf-8\r\nCache-Control: no-store\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    let _ = socket.write_all(response.as_bytes());
}

fn html_escape(value: &str) -> String {
    value.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;").replace('\'', "&#39;")
}
