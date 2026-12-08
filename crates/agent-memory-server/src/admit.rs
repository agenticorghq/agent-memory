//! Connection admission: a global cap on live connections and a cap per peer IP (TLS), checked in
//! the accept loop before a thread is spawned, so an over-cap connection costs one `close`.

use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::{Arc, Mutex, MutexGuard};

#[derive(Default)]
struct State {
    total: usize,
    per_ip: HashMap<IpAddr, usize>,
}

/// Counts the connections that were admitted and are not yet closed.
pub struct Admission {
    max_total: usize,
    max_per_ip: usize,
    state: Mutex<State>,
}

fn lock(m: &Mutex<State>) -> MutexGuard<'_, State> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

/// A held place; dropping it frees the place.
pub struct Permit {
    admission: Arc<Admission>,
    ip: Option<IpAddr>,
}

impl Admission {
    /// `0` means no cap.
    pub fn new(max_total: usize, max_per_ip: usize) -> Arc<Admission> {
        Arc::new(Admission {
            max_total,
            max_per_ip,
            state: Mutex::new(State::default()),
        })
    }

    /// A place for a new connection, or `None` when a cap is reached. `ip` is the TCP peer
    /// (`None` for the Unix socket, which the per-IP cap does not apply to).
    pub fn admit(self: &Arc<Self>, ip: Option<IpAddr>) -> Option<Permit> {
        let mut s = lock(&self.state);
        if self.max_total > 0 && s.total >= self.max_total {
            return None;
        }
        if let Some(ip) = ip {
            let n = s.per_ip.get(&ip).copied().unwrap_or(0);
            if self.max_per_ip > 0 && n >= self.max_per_ip {
                return None;
            }
            s.per_ip.insert(ip, n + 1);
        }
        s.total += 1;
        Some(Permit {
            admission: self.clone(),
            ip,
        })
    }

    /// Connections admitted and still open.
    pub fn live(&self) -> usize {
        lock(&self.state).total
    }
}

impl Drop for Permit {
    fn drop(&mut self) {
        let mut s = lock(&self.admission.state);
        s.total = s.total.saturating_sub(1);
        if let Some(ip) = self.ip {
            if let Some(n) = s.per_ip.get_mut(&ip) {
                *n -= 1;
                if *n == 0 {
                    s.per_ip.remove(&ip);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn caps_apply_globally_and_per_ip_and_places_come_back() {
        let a = Admission::new(3, 2);
        let (x, y): (IpAddr, IpAddr) = ("10.0.0.1".parse().unwrap(), "10.0.0.2".parse().unwrap());
        let p1 = a.admit(Some(x)).unwrap();
        let _p2 = a.admit(Some(x)).unwrap();
        assert!(a.admit(Some(x)).is_none(), "a third connection of one IP is refused");
        let _p3 = a.admit(Some(y)).unwrap();
        assert!(a.admit(Some(y)).is_none(), "the global cap of 3");
        assert!(a.admit(None).is_none(), "the global cap covers the Unix socket too");
        drop(p1);
        assert_eq!(a.live(), 2);
        let _p4 = a.admit(Some(y)).expect("a closed connection frees its place");
        assert!(a.admit(Some(x)).is_none(), "the global cap again");
    }

    #[test]
    fn zero_means_no_cap() {
        let a = Admission::new(0, 0);
        let ip: IpAddr = "10.0.0.1".parse().unwrap();
        let held: Vec<_> = (0..500).map(|_| a.admit(Some(ip)).unwrap()).collect();
        assert_eq!(a.live(), held.len());
    }
}
