//! Stable loopback bridge between the app's Clash API clients and mihomo.
//!
//! macOS keeps a recently accepted TCP connection's local port reserved for
//! about 30 seconds after the server process exits while the peer is still
//! connected.  The WebView keeps several keep-alive and WebSocket connections
//! to the controller port, so binding a restarted mihomo straight to that
//! port failed with `EADDRINUSE` right after every restart.  The WebView now
//! talks to this bridge on its own ephemeral port instead.  Before the core is
//! stopped the bridge drops every upstream connection, so mihomo's controller
//! port is released immediately.

use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicU16, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

static ACTIVE_PORT: AtomicU16 = AtomicU16::new(0);

/// Port the backend itself should use to reach the Clash API.  It is the
/// bridge port once the app is running; the configured port is the fallback
/// for tests and non-app hosts.
pub fn api_port(configured: u16) -> u16 {
    let port = ACTIVE_PORT.load(Ordering::SeqCst);
    if port == 0 {
        configured
    } else {
        port
    }
}

struct BridgeState {
    upstream: u16,
    next_id: u64,
    connections: HashMap<u64, [TcpStream; 2]>,
}

pub struct ControllerBridge {
    port: u16,
    state: Arc<Mutex<BridgeState>>,
    stop: Arc<AtomicBool>,
}

impl ControllerBridge {
    pub fn start() -> Result<Self, String> {
        let listener = TcpListener::bind("127.0.0.1:0")
            .map_err(|error| format!("无法启动本地控制桥：{error}"))?;
        let port = listener
            .local_addr()
            .map_err(|error| format!("无法读取本地控制桥端口：{error}"))?
            .port();
        listener
            .set_nonblocking(true)
            .map_err(|error| format!("无法设置本地控制桥：{error}"))?;
        let state = Arc::new(Mutex::new(BridgeState {
            upstream: 0,
            next_id: 1,
            connections: HashMap::new(),
        }));
        let stop = Arc::new(AtomicBool::new(false));
        {
            let state = Arc::clone(&state);
            let stop = Arc::clone(&stop);
            thread::Builder::new()
                .name("mp-controller-bridge".into())
                .spawn(move || {
                    while !stop.load(Ordering::SeqCst) {
                        match listener.accept() {
                            Ok((client, _)) => {
                                let upstream = match state.lock() {
                                    Ok(guard) => guard.upstream,
                                    Err(_) => 0,
                                };
                                if upstream == 0 {
                                    drop(client);
                                    continue;
                                }
                                let state = Arc::clone(&state);
                                let _ = thread::Builder::new()
                                    .name("mp-controller-bridge-conn".into())
                                    .spawn(move || serve_client(client, upstream, &state));
                            }
                            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                                thread::sleep(Duration::from_millis(5));
                            }
                            Err(_) => thread::sleep(Duration::from_millis(10)),
                        }
                    }
                })
                .map_err(|error| format!("无法启动本地控制桥线程：{error}"))?;
        }
        Ok(Self { port, state, stop })
    }

    pub fn port(&self) -> u16 {
        self.port
    }

    pub fn activate(&self) {
        ACTIVE_PORT.store(self.port, Ordering::SeqCst);
    }

    /// Point new connections at the current mihomo controller port.
    pub fn set_upstream(&self, port: u16) {
        if let Ok(mut guard) = self.state.lock() {
            guard.upstream = port;
        }
    }

    /// Stop forwarding and close every upstream connection *before* the core
    /// is stopped, so mihomo's controller port can be bound again at once.
    pub fn clear_upstream(&self) {
        if let Ok(mut guard) = self.state.lock() {
            guard.upstream = 0;
            for streams in guard.connections.values() {
                let _ = streams[0].shutdown(Shutdown::Both);
                let _ = streams[1].shutdown(Shutdown::Both);
            }
        }
    }
}

impl Drop for ControllerBridge {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        self.clear_upstream();
        if ACTIVE_PORT.load(Ordering::SeqCst) == self.port {
            ACTIVE_PORT.store(0, Ordering::SeqCst);
        }
    }
}

fn serve_client(client: TcpStream, upstream_port: u16, state: &Arc<Mutex<BridgeState>>) {
    let _ = client.set_nodelay(true);
    let upstream = match TcpStream::connect(("127.0.0.1", upstream_port)) {
        Ok(stream) => stream,
        Err(_) => return,
    };
    let _ = upstream.set_nodelay(true);
    let Ok(first_client) = client.try_clone() else {
        return;
    };
    let Ok(first_upstream) = upstream.try_clone() else {
        return;
    };
    let Ok(second_client) = client.try_clone() else {
        return;
    };
    let Ok(second_upstream) = upstream.try_clone() else {
        return;
    };
    let id = {
        let Ok(mut guard) = state.lock() else {
            return;
        };
        // The bridge may have been drained or retargeted while connecting.
        if guard.upstream != upstream_port {
            return;
        }
        let id = guard.next_id;
        guard.next_id = guard.next_id.wrapping_add(1);
        guard
            .connections
            .insert(id, [first_client, first_upstream]);
        id
    };

    let forward = thread::Builder::new()
        .name("mp-controller-bridge-up".into())
        .spawn(move || {
            let mut reader = second_client;
            let mut writer = second_upstream;
            copy_and_shutdown(&mut reader, &mut writer);
        });

    let mut upstream_reader = upstream;
    let mut client_writer = client;
    copy_and_shutdown(&mut upstream_reader, &mut client_writer);
    let _ = client_writer.shutdown(Shutdown::Both);
    let _ = upstream_reader.shutdown(Shutdown::Both);
    if let Ok(handle) = forward {
        let _ = handle.join();
    }
    if let Ok(mut guard) = state.lock() {
        guard.connections.remove(&id);
    }
}

fn copy_and_shutdown(reader: &mut TcpStream, writer: &mut TcpStream) {
    let mut buffer = [0u8; 16 * 1024];
    loop {
        match reader.read(&mut buffer) {
            Ok(0) => break,
            Ok(count) => {
                if writer.write_all(&buffer[..count]).is_err() {
                    break;
                }
            }
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => break,
        }
    }
    let _ = writer.shutdown(Shutdown::Write);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spawn_server(prefix: &'static [u8]) -> u16 {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                thread::spawn(move || {
                    let mut stream = stream;
                    let mut buffer = [0u8; 1024];
                    loop {
                        match stream.read(&mut buffer) {
                            Ok(0) | Err(_) => break,
                            Ok(count) => {
                                if stream.write_all(prefix).is_err()
                                    || stream.write_all(&buffer[..count]).is_err()
                                {
                                    break;
                                }
                            }
                        }
                    }
                });
            }
        });
        port
    }

    fn echo_through(port: u16, payload: &[u8]) -> String {
        let mut client = TcpStream::connect(("127.0.0.1", port)).unwrap();
        client.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
        client.write_all(payload).unwrap();
        // The test server sends its prefix and the echo as two writes. Windows
        // loopback delivers them separately, so read the whole reply instead of
        // assuming both arrive in one segment.
        let mut buffer = vec![0u8; 2 + payload.len()];
        client.read_exact(&mut buffer).unwrap();
        String::from_utf8_lossy(&buffer).to_string()
    }

    #[test]
    fn forwards_bytes_and_survives_upstream_switch() {
        let first = spawn_server(b"A:");
        let second = spawn_server(b"B:");
        let bridge = ControllerBridge::start().unwrap();

        bridge.set_upstream(first);
        assert_eq!(echo_through(bridge.port(), b"ping"), "A:ping");

        bridge.set_upstream(second);
        assert_eq!(echo_through(bridge.port(), b"pong"), "B:pong");

        bridge.clear_upstream();
        let mut client = TcpStream::connect(("127.0.0.1", bridge.port())).unwrap();
        client.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
        let _ = client.write_all(b"late");
        let mut buffer = [0u8; 16];
        assert_eq!(client.read(&mut buffer).unwrap_or(0), 0);
    }

    #[test]
    fn clear_upstream_closes_existing_connections() {
        let upstream = spawn_server(b"A:");
        let bridge = ControllerBridge::start().unwrap();
        bridge.set_upstream(upstream);

        let mut client = TcpStream::connect(("127.0.0.1", bridge.port())).unwrap();
        client.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
        client.write_all(b"hold").unwrap();
        let mut buffer = [0u8; 16];
        client.read_exact(&mut buffer[..b"A:hold".len()]).unwrap();
        assert_eq!(&buffer[..b"A:hold".len()], b"A:hold");

        bridge.clear_upstream();
        let mut closed = false;
        for _ in 0..40 {
            match client.read(&mut buffer) {
                Ok(0) | Err(_) => {
                    closed = true;
                    break;
                }
                Ok(_) => thread::sleep(Duration::from_millis(25)),
            }
        }
        assert!(closed, "bridge did not close the client connection");
    }
}
