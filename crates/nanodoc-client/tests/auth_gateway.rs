#![cfg(not(target_arch = "wasm32"))]

#[path = "support/auth_gateway.rs"]
mod gateway;

use gateway::{ACCESS_TOKEN, AuthGateway};
use std::io::{Read, Write};
use std::time::Duration;

#[test]
fn shared_gateway_waits_for_the_complete_request_body() {
    let gateway = AuthGateway::new(Vec::new());
    let url = reqwest::Url::parse(&gateway.base).unwrap();
    let mut socket = std::net::TcpStream::connect((url.host_str().unwrap(), url.port().unwrap())).unwrap();
    socket.set_read_timeout(Some(Duration::from_millis(100))).unwrap();
    write!(socket, "POST /nanodoc/web/parse HTTP/1.1\r\nHost: localhost\r\nAuthorization: Bearer {ACCESS_TOKEN}\r\nContent-Length: 4\r\n\r\n")
        .unwrap();
    let mut byte = [0];
    assert!(matches!(socket.read(&mut byte), Err(error) if matches!(error.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut)));
    assert!(gateway.requests.lock().unwrap().is_empty(), "an incomplete upload must not be recorded or answered");
    socket.set_read_timeout(Some(Duration::from_secs(4))).unwrap();
    socket.write_all(b"body").unwrap();
    let mut response = Vec::new();
    socket.read_to_end(&mut response).unwrap();
    assert!(response.starts_with(b"HTTP/1.1 200"));
    let requests = gateway.requests.lock().unwrap();
    assert_eq!(requests.len(), 1);
    assert!(requests[0].ends_with("\r\n\r\nbody"));
}
