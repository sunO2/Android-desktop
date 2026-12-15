//! Loopback control channel for on-demand UI snapshots.
//!
//! The Tauri control plane allocates a loopback port and passes it to the
//! player. Clients send one line (`snapshot <package>` or `ping`) and receive
//! a `u32` big-endian length followed by the payload: a PNG on success or
//! UTF-8 error text on failure.

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;
use std::time::Duration;

pub enum RpcRequest {
    Snapshot {
        package: String,
        reply: Sender<Result<Vec<u8>, String>>,
    },
}

/// Start the loopback listener on `port` and return the receiver for UI-thread
/// snapshot requests.
pub fn spawn(port: u16) -> std::io::Result<Receiver<RpcRequest>> {
    let listener = TcpListener::bind(("127.0.0.1", port))?;
    let (tx, rx) = mpsc::channel();
    thread::Builder::new()
        .name("player-rpc".to_string())
        .spawn(move || {
            for stream in listener.incoming() {
                let Ok(stream) = stream else {
                    continue;
                };
                let tx = tx.clone();
                thread::spawn(move || handle_client(stream, tx));
            }
        })?;
    Ok(rx)
}

fn handle_client(mut stream: TcpStream, tx: Sender<RpcRequest>) {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(3)));
    let mut line = Vec::new();
    let mut byte = [0u8; 1];
    while let Ok(1) = stream.read(&mut byte) {
        if byte[0] == b'\n' {
            break;
        }
        if byte[0] != b'\r' {
            line.push(byte[0]);
            if line.len() > 256 {
                break;
            }
        }
    }

    let command = String::from_utf8_lossy(&line).trim().to_string();
    let mut parts = command.split_whitespace();
    match parts.next() {
        Some("ping") => {
            let _ = write_reply(&mut stream, b"OK");
        }
        Some("snapshot") => {
            let package = parts.next().unwrap_or_default().to_string();
            if package.is_empty()
                || package.len() > 128
                || !package
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_'))
            {
                let _ = write_reply(&mut stream, b"invalid package");
                return;
            }
            let (reply_tx, reply_rx) = mpsc::channel();
            if tx
                .send(RpcRequest::Snapshot {
                    package,
                    reply: reply_tx,
                })
                .is_err()
            {
                let _ = write_reply(&mut stream, b"player is shutting down");
                return;
            }
            match reply_rx.recv_timeout(Duration::from_secs(3)) {
                Ok(Ok(png)) => {
                    let _ = write_reply(&mut stream, &png);
                }
                Ok(Err(error)) => {
                    let _ = write_reply(&mut stream, error.as_bytes());
                }
                Err(_) => {
                    let _ = write_reply(&mut stream, b"snapshot timed out");
                }
            }
        }
        _ => {
            let _ = write_reply(&mut stream, b"unknown command");
        }
    }
}

fn write_reply(stream: &mut TcpStream, payload: &[u8]) -> std::io::Result<()> {
    stream.write_all(&(payload.len() as u32).to_be_bytes())?;
    stream.write_all(payload)?;
    stream.flush()
}
