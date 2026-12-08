//! Token-bucket rate limits (ingestion §3.5): per agent, per session and for host capture. They
//! protect against runaway agents and are configuration; the engine-capacity bench raises them.
//!
//! Buckets refill from the engine's clock, so tests drive them on the virtual clock. A call that
//! finds a bucket empty answers `busy` with `retry_after_ms` (the time until the missing tokens
//! exist). A write is charged to its agent's bucket and, when it names a session, to the
//! session's; both are checked before either is charged, so a refused call costs nothing.

use std::collections::HashMap;
use std::sync::Mutex;

/// Rates (tokens per second) and bursts (bucket capacity).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RateConfig {
    pub agent_rate: f64,
    pub agent_burst: f64,
    pub session_rate: f64,
    pub session_burst: f64,
    /// Host capture, in events (a capture call costs one token per event).
    pub host_rate: f64,
    pub host_burst: f64,
}

impl Default for RateConfig {
    /// Agent writes 20/s (burst 200), per session 10/s (burst 100), host capture 200 events/s
    /// (burst 2,000).
    fn default() -> Self {
        Self {
            agent_rate: 20.0,
            agent_burst: 200.0,
            session_rate: 10.0,
            session_burst: 100.0,
            host_rate: 200.0,
            host_burst: 2000.0,
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct Bucket {
    tokens: f64,
    at: i64,
}

impl Bucket {
    fn full(burst: f64, at: i64) -> Self {
        Self { tokens: burst, at }
    }

    fn refill(&mut self, rate: f64, burst: f64, now: i64) {
        if now > self.at {
            self.tokens = (self.tokens + rate * (now - self.at) as f64 / 1000.0).min(burst);
            self.at = now;
        }
    }

    /// Milliseconds until `cost` tokens exist (0: now).
    fn wait_ms(&self, rate: f64, cost: f64) -> u64 {
        if self.tokens >= cost {
            0
        } else {
            (((cost - self.tokens) / rate) * 1000.0).ceil().max(1.0) as u64
        }
    }
}

#[derive(Default)]
struct Buckets {
    agents: HashMap<String, Bucket>,
    sessions: HashMap<(String, String), Bucket>,
    hosts: HashMap<String, Bucket>,
    last_prune: i64,
}

/// The engine's rate limits.
pub struct RateLimits {
    cfg: RateConfig,
    buckets: Mutex<Buckets>,
}

/// Buckets idle this long are full again and dropped (keeps the maps bounded).
const PRUNE_AFTER_MS: i64 = 10 * 60 * 1000;

impl RateLimits {
    pub fn new(cfg: RateConfig) -> Self {
        Self {
            cfg,
            buckets: Mutex::new(Buckets::default()),
        }
    }

    pub fn config(&self) -> RateConfig {
        self.cfg
    }

    /// Admits one agent write: charges the agent and, with a session, the session. `Err` is the
    /// `retry_after_ms` of the emptier bucket.
    pub fn admit_write(&self, agent: &str, session: Option<&str>, now: i64) -> Result<(), u32> {
        let c = self.cfg;
        let mut b = self.buckets.lock().unwrap_or_else(|e| e.into_inner());
        prune(&mut b, now);
        let mut agent_b = *b
            .agents
            .entry(agent.to_string())
            .or_insert_with(|| Bucket::full(c.agent_burst, now));
        agent_b.refill(c.agent_rate, c.agent_burst, now);
        let mut wait = agent_b.wait_ms(c.agent_rate, 1.0);
        let key = session.map(|s| (agent.to_string(), s.to_string()));
        let mut session_b = None;
        if let Some(k) = &key {
            let mut sb = *b.sessions.entry(k.clone()).or_insert_with(|| Bucket::full(c.session_burst, now));
            sb.refill(c.session_rate, c.session_burst, now);
            wait = wait.max(sb.wait_ms(c.session_rate, 1.0));
            session_b = Some(sb);
        }
        if wait > 0 {
            // Keep the refilled state, charge nothing.
            b.agents.insert(agent.to_string(), agent_b);
            if let (Some(k), Some(sb)) = (key, session_b) {
                b.sessions.insert(k, sb);
            }
            return Err(wait.min(u64::from(u32::MAX)) as u32);
        }
        agent_b.tokens -= 1.0;
        b.agents.insert(agent.to_string(), agent_b);
        if let (Some(k), Some(mut sb)) = (key, session_b) {
            sb.tokens -= 1.0;
            b.sessions.insert(k, sb);
        }
        Ok(())
    }

    /// Admits `events` host-capture events from one credential.
    pub fn admit_capture(&self, host: &str, events: u32, now: i64) -> Result<(), u32> {
        let c = self.cfg;
        let cost = f64::from(events.max(1)).min(c.host_burst);
        let mut b = self.buckets.lock().unwrap_or_else(|e| e.into_inner());
        let hb = b.hosts.entry(host.to_string()).or_insert_with(|| Bucket::full(c.host_burst, now));
        hb.refill(c.host_rate, c.host_burst, now);
        let wait = hb.wait_ms(c.host_rate, cost);
        if wait > 0 {
            return Err(wait.min(u64::from(u32::MAX)) as u32);
        }
        hb.tokens -= cost;
        Ok(())
    }
}

fn prune(b: &mut Buckets, now: i64) {
    if now - b.last_prune < PRUNE_AFTER_MS {
        return;
    }
    b.last_prune = now;
    b.agents.retain(|_, v| now - v.at < PRUNE_AFTER_MS);
    b.sessions.retain(|_, v| now - v.at < PRUNE_AFTER_MS);
    b.hosts.retain(|_, v| now - v.at < PRUNE_AFTER_MS);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn agent_bucket_bursts_then_refills_on_the_clock() {
        let r = RateLimits::new(RateConfig::default());
        for _ in 0..200 {
            r.admit_write("a", None, 1_000).unwrap();
        }
        let wait = r.admit_write("a", None, 1_000).unwrap_err();
        assert_eq!(wait, 50, "one token at 20/s");
        assert!(r.admit_write("a", None, 1_049).is_err());
        r.admit_write("a", None, 1_050).unwrap();
        // 1 s later, 20 more.
        for _ in 0..20 {
            r.admit_write("a", None, 2_050).unwrap();
        }
        assert!(r.admit_write("a", None, 2_050).is_err());
        // Another agent has its own bucket.
        r.admit_write("b", None, 2_050).unwrap();
    }

    #[test]
    fn a_session_runs_out_before_its_agent_and_a_refusal_costs_nothing() {
        let r = RateLimits::new(RateConfig::default());
        for _ in 0..100 {
            r.admit_write("a", Some("s1"), 0).unwrap();
        }
        assert_eq!(r.admit_write("a", Some("s1"), 0).unwrap_err(), 100, "one token at 10/s");
        // A sibling session still has its burst: the runaway one cannot starve it.
        for _ in 0..100 {
            r.admit_write("a", Some("s2"), 0).unwrap();
        }
        // The agent has spent 200; the refused s1 call did not charge it further.
        assert!(r.admit_write("a", Some("s3"), 0).is_err());
        r.admit_write("a", Some("s3"), 50).unwrap();
    }

    #[test]
    fn host_capture_is_charged_per_event() {
        let r = RateLimits::new(RateConfig::default());
        r.admit_capture("h", 2000, 0).unwrap();
        assert_eq!(r.admit_capture("h", 50, 0).unwrap_err(), 250);
        r.admit_capture("h", 50, 250).unwrap();
        r.admit_capture("other", 50, 250).unwrap();
    }
}
