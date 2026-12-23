//! A fake chat-completions server on raw sockets, so tests control every byte.
#![allow(dead_code)] // Each test file uses a different part.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::thread::{self, sleep};
use std::time::{Duration, Instant};

use serde_json::Value;

pub struct Received {
    pub path: String,
    pub headers: String,
    pub body: String,
    pub at: Instant,
}

pub struct FakeServer {
    pub url: String,
    pub received: Arc<Mutex<Vec<Received>>>,
}

impl FakeServer {
    /// Calls `reply` with each request body. The connection closes when it returns.
    pub fn start(reply: impl Fn(&Value, &mut TcpStream) + Send + Sync + 'static) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let received = Arc::new(Mutex::new(Vec::new()));
        let log = received.clone();
        let reply = Arc::new(reply);
        thread::spawn(move || {
            for stream in listener.incoming() {
                let (mut stream, log, reply) = (stream.unwrap(), log.clone(), reply.clone());
                thread::spawn(move || {
                    let Some(request) = read_request(&stream) else {
                        return;
                    };
                    let body = serde_json::from_str(&request.body).unwrap();
                    log.lock().unwrap().push(request);
                    reply(&body, &mut stream);
                });
            }
        });
        Self { url, received }
    }
}

fn read_request(stream: &TcpStream) -> Option<Received> {
    let mut reader = BufReader::new(stream);
    let mut first = String::new();
    reader.read_line(&mut first).ok()?;
    let path = first.split(' ').nth(1)?.to_string();
    let (mut headers, mut length) = (String::new(), 0);
    loop {
        let mut line = String::new();
        reader.read_line(&mut line).ok()?;
        if line == "\r\n" {
            break;
        }
        if let Some(value) = line.to_lowercase().strip_prefix("content-length:") {
            length = value.trim().parse().unwrap();
        }
        headers += &line;
    }
    let mut body = vec![0; length];
    reader.read_exact(&mut body).ok()?;
    Some(Received {
        path,
        headers,
        body: String::from_utf8(body).unwrap(),
        at: Instant::now(),
    })
}

/// Sends a complete reply. `extra` is raw header lines, each ending in `\r\n`.
pub fn respond(stream: &mut TcpStream, status: u16, extra: &str, body: &str) {
    let _ = write!(
        stream,
        "HTTP/1.1 {status} X\r\nconnection: close\r\n{extra}content-length: {}\r\n\r\n{body}",
        body.len()
    );
}

/// Streams `body` in pieces of `size` bytes, ignoring character and event boundaries.
pub fn stream_split(stream: &mut TcpStream, body: &str, size: usize) {
    let _ = stream.set_nodelay(true);
    let _ = write!(
        stream,
        "HTTP/1.1 200 OK\r\nconnection: close\r\ncontent-type: text/event-stream\r\n\r\n"
    );
    for piece in body.as_bytes().chunks(size) {
        let _ = stream.write_all(piece);
        sleep(Duration::from_millis(1));
    }
}
