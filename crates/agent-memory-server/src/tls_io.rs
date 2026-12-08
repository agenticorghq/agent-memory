//! TLS 1.3 over a blocking socket, split into a read half and a write half that two threads use
//! at once (the connection's reader and its writer). `rustls` keeps one connection object, so the
//! halves share it behind a mutex and never hold it while waiting on the socket: the read half
//! blocks in `read` on its own socket handle, then takes the lock to feed and drain the TLS state.

use std::io::{self, Read, Write};
use std::net::TcpStream;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use agent_memory_proto::proof;
use rustls::{ServerConfig, ServerConnection};

use crate::identity::ALPN_AMP;

struct Shared {
    conn: Mutex<ServerConnection>,
    /// The socket TLS records are written to (a clone of the read half's socket).
    sock: Mutex<TcpStream>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

/// Writes every pending TLS record to the socket. Called with the connection lock held.
fn flush_records(conn: &mut ServerConnection, sock: &Mutex<TcpStream>) -> io::Result<()> {
    while conn.wants_write() {
        conn.write_tls(&mut *lock(sock))?;
    }
    Ok(())
}

pub struct TlsRead {
    shared: Arc<Shared>,
    sock: TcpStream,
    buf: Vec<u8>,
}

pub struct TlsWrite {
    shared: Arc<Shared>,
}

impl Read for TlsRead {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        if out.is_empty() {
            return Ok(0);
        }
        loop {
            {
                let mut c = lock(&self.shared.conn);
                match c.reader().read(out) {
                    Ok(n) => return Ok(n),
                    Err(e) if e.kind() == io::ErrorKind::WouldBlock => {}
                    // The peer closed the TCP connection without a close_notify.
                    Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => return Ok(0),
                    Err(e) => return Err(e),
                }
            }
            let n = self.sock.read(&mut self.buf)?;
            if n == 0 {
                return Ok(0);
            }
            let mut c = lock(&self.shared.conn);
            let mut cursor = &self.buf[..n];
            while !cursor.is_empty() {
                c.read_tls(&mut cursor)?;
                if let Err(e) = c.process_new_packets() {
                    // Tell the peer why (an alert), then fail the read.
                    let _ = flush_records(&mut c, &self.shared.sock);
                    return Err(io::Error::new(io::ErrorKind::InvalidData, e));
                }
            }
            flush_records(&mut c, &self.shared.sock)?;
        }
    }
}

impl Write for TlsWrite {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let mut c = lock(&self.shared.conn);
        let n = c.writer().write(buf)?;
        flush_records(&mut c, &self.shared.sock)?;
        Ok(n)
    }

    fn flush(&mut self) -> io::Result<()> {
        let mut c = lock(&self.shared.conn);
        c.writer().flush()?;
        flush_records(&mut c, &self.shared.sock)
    }
}

/// An accepted connection after its handshake: the two halves and the channel binding.
pub struct Accepted {
    pub read: TlsRead,
    pub write: TlsWrite,
    /// `TLS-Exporter("EXPORTER-agent-memory-auth", 32 bytes)` (access §6.4).
    pub exporter: [u8; 32],
}

/// [`accept_by`] with the deadline `timeout` from now.
pub fn accept(tcp: TcpStream, config: Arc<ServerConfig>, timeout: Duration) -> io::Result<Accepted> {
    accept_by(tcp, config, Instant::now() + timeout)
}

/// Runs the TLS 1.3 handshake on `tcp` (the whole of it must end by `deadline`: every read and
/// write is bounded by what is left, so a peer that trickles bytes cannot hold it open), insists
/// on ALPN `amp/1`, and derives the exporter value.
pub fn accept_by(mut tcp: TcpStream, config: Arc<ServerConfig>, deadline: Instant) -> io::Result<Accepted> {
    tcp.set_nodelay(true)?;
    let mut conn = ServerConnection::new(config).map_err(io::Error::other)?;
    while conn.is_handshaking() {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(io::Error::new(io::ErrorKind::TimedOut, "the TLS handshake took too long"));
        }
        tcp.set_read_timeout(Some(left))?;
        tcp.set_write_timeout(Some(left))?;
        conn.complete_io(&mut tcp)?;
    }
    tcp.set_write_timeout(Some(Duration::from_secs(30)))?;
    if conn.alpn_protocol() != Some(ALPN_AMP) {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "ALPN amp/1 is required"));
    }
    let mut exporter = [0u8; 32];
    conn.export_keying_material(&mut exporter[..], proof::EXPORTER_LABEL, None)
        .map_err(io::Error::other)?;
    let write_sock = tcp.try_clone()?;
    let shared = Arc::new(Shared {
        conn: Mutex::new(conn),
        sock: Mutex::new(write_sock),
    });
    Ok(Accepted {
        read: TlsRead {
            shared: shared.clone(),
            sock: tcp,
            buf: vec![0u8; 18 * 1024],
        },
        write: TlsWrite { shared },
        exporter,
    })
}
