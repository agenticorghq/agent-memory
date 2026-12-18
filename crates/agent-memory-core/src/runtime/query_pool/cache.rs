use std::collections::{HashMap, VecDeque};
use std::mem::{size_of, size_of_val};
use std::sync::{Arc, Weak};
use std::time::{Duration, Instant};

/// Query vectors kept per store.
pub const MAX_CACHED: usize = 1_000;
const MAX_CACHE_BYTES: usize = 16 * 1024 * 1024;
const MAX_AGE: Duration = Duration::from_secs(5 * 60);
pub(crate) const SWEEP_INTERVAL: Duration = Duration::from_secs(30);

type Digest = blake3::Hash;

/// A weak reference keeps the allocation unique without keeping the cache generation alive.
#[derive(Clone)]
pub(crate) struct QueryCacheTicket(Weak<()>);

/// The per-store query-embedding cache (storage §11). Entries expire from insertion time,
/// with least recently used eviction at the per-agent count and shared byte limits.
#[derive(Default)]
pub struct QueryCache {
    agents: HashMap<Digest, AgentCache>,
    generation: Arc<()>,
    bytes: usize,
    next_sweep: Option<Instant>,
}

#[derive(Default)]
struct AgentCache {
    vectors: HashMap<Digest, Entry>,
    /// Keys, least recently used first.
    order: VecDeque<Digest>,
}

struct Entry {
    vector: Box<[f32]>,
    expires: Instant,
    last_used: Instant,
}

impl Entry {
    /// Charge for the vector and its two index entries. Container allocation overhead is additional.
    fn bytes(vector: &[f32]) -> usize {
        size_of_val(vector) + 2 * size_of::<Digest>() + size_of::<Self>()
    }
}

impl QueryCache {
    /// Capture before opening the recall snapshot, so no work from a preceding generation can
    /// hit or repopulate the cache after a forget.
    pub(crate) fn ticket(&self) -> QueryCacheTicket {
        QueryCacheTicket(Arc::downgrade(&self.generation))
    }

    fn accepts(&self, ticket: &QueryCacheTicket) -> bool {
        ticket.0.as_ptr() == Arc::as_ptr(&self.generation)
    }

    pub(crate) fn get_current(&mut self, ticket: &QueryCacheTicket, agent: &str, key: Digest) -> Option<Vec<f32>> {
        if !self.accepts(ticket) {
            return None;
        }
        self.get_at(agent, key, Instant::now())
    }

    pub(crate) fn insert_current(&mut self, ticket: &QueryCacheTicket, agent: &str, key: Digest, vector: &[f32]) {
        if self.accepts(ticket) {
            self.insert_at(agent, key, vector, Instant::now());
        }
    }

    /// The vector for `key`, marking it recently used.
    pub fn get(&mut self, agent: &str, key: &str) -> Option<Vec<f32>> {
        self.get_at(agent, blake3::hash(key.as_bytes()), Instant::now())
    }

    pub fn insert(&mut self, agent: &str, key: String, vector: Vec<f32>) {
        self.insert_at(agent, blake3::hash(key.as_bytes()), &vector, Instant::now());
    }

    fn get_at(&mut self, agent: &str, key: Digest, now: Instant) -> Option<Vec<f32>> {
        self.sweep(now);
        let agent = blake3::hash(agent.as_bytes());
        let cache = self.agents.get_mut(&agent)?;
        let entry = cache.vectors.get_mut(&key)?;
        if entry.expires <= now {
            self.remove(agent, key);
            return None;
        }
        entry.last_used = now;
        if let Some(position) = cache.order.iter().position(|stored| *stored == key) {
            cache.order.remove(position);
            cache.order.push_back(key);
        }
        Some(entry.vector.to_vec())
    }

    fn insert_at(&mut self, agent: &str, key: Digest, vector: &[f32], now: Instant) {
        let bytes = Entry::bytes(vector);
        if bytes > MAX_CACHE_BYTES {
            return;
        }
        self.sweep(now);
        let agent = blake3::hash(agent.as_bytes());
        self.remove(agent, key);
        if let Some(cache) = self.agents.get(&agent).filter(|cache| cache.vectors.len() == MAX_CACHED) {
            self.remove(agent, *cache.order.front().expect("full cache has an oldest key"));
        }
        while self.bytes > MAX_CACHE_BYTES - bytes {
            let (agent, key) = self
                .agents
                .iter()
                .filter_map(|(&agent, cache)| {
                    let &key = cache.order.front()?;
                    Some((agent, key, cache.vectors[&key].last_used))
                })
                .min_by_key(|(_, _, last_used)| *last_used)
                .map(|(agent, key, _)| (agent, key))
                .expect("cache with entries has an oldest key");
            self.remove(agent, key);
        }

        let cache = self.agents.entry(agent).or_default();
        cache.vectors.insert(
            key,
            Entry {
                vector: vector.into(),
                expires: now + MAX_AGE,
                last_used: now,
            },
        );
        cache.order.push_back(key);
        self.bytes += bytes;
    }

    fn remove(&mut self, agent: Digest, key: Digest) {
        if let Some(cache) = self.agents.get_mut(&agent) {
            if let Some(entry) = cache.vectors.remove(&key) {
                cache.order.retain(|stored| *stored != key);
                self.bytes -= Entry::bytes(&entry.vector);
                if cache.vectors.is_empty() {
                    self.agents.remove(&agent);
                }
            }
        }
    }

    pub(crate) fn sweep(&mut self, now: Instant) {
        if self.next_sweep.is_some_and(|then| now < then) {
            return;
        }
        self.next_sweep = Some(now + SWEEP_INTERVAL);
        let bytes = &mut self.bytes;
        self.agents.retain(|_, cache| {
            cache.vectors.retain(|_, entry| {
                if entry.expires <= now {
                    *bytes -= Entry::bytes(&entry.vector);
                    return false;
                }
                true
            });
            cache.order.retain(|key| cache.vectors.contains_key(key));
            !cache.vectors.is_empty()
        });
    }

    /// Drops an agent's vectors and invalidates tickets already held by recall attempts. Other
    /// agents' existing vectors stay cached. Their in-flight jobs can still return a result.
    pub fn forget(&mut self, agent: &str) {
        self.generation = Arc::new(());
        if let Some(cache) = self.agents.remove(&blake3::hash(agent.as_bytes())) {
            self.bytes -= cache.vectors.into_values().map(|entry| Entry::bytes(&entry.vector)).sum::<usize>();
        }
    }

    pub fn len(&self, agent: &str) -> usize {
        let now = Instant::now();
        self.agents
            .get(&blake3::hash(agent.as_bytes()))
            .map_or(0, |cache| cache.vectors.values().filter(|entry| entry.expires > now).count())
    }

    pub fn is_empty(&self) -> bool {
        let now = Instant::now();
        self.agents
            .values()
            .all(|cache| cache.vectors.values().all(|entry| entry.expires <= now))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::query_pool::QueryPool;
    use std::sync::{mpsc, Mutex};

    #[test]
    fn evicts_the_least_recently_used_not_everything() {
        let mut c = QueryCache::default();
        for i in 0..MAX_CACHED {
            c.insert("a", format!("k{i}"), vec![i as f32]);
        }
        assert!(c.get("a", "k0").is_some(), "touch the oldest");
        c.insert("a", "new".into(), vec![0.0]);
        assert_eq!(c.len("a"), MAX_CACHED);
        assert!(c.get("a", "k0").is_some(), "the touched one stays");
        assert!(c.get("a", "k1").is_none(), "the least recently used left");
        assert!(c.get("a", "k2").is_some(), "the rest stay");
        c.insert("b", "x".into(), vec![1.0]);
        c.forget("a");
        assert_eq!(c.len("a"), 0);
        assert_eq!(c.len("b"), 1);
    }

    #[test]
    fn forget_rejects_late_work_even_when_the_agent_cache_has_been_recreated() {
        let cache = Arc::new(Mutex::new(QueryCache::default()));
        let pool = QueryPool::new(1);
        let key = blake3::hash(b"same cut");
        let (release, gate) = mpsc::channel();
        let stale = cache.lock().unwrap().ticket();
        let job_ticket = stale.clone();
        let job_cache = cache.clone();
        let job = pool.submit(move || {
            gate.recv().unwrap();
            let vector = vec![1.0];
            job_cache.lock().unwrap().insert_current(&job_ticket, "a", key, &vector);
            Ok(vector)
        });
        let fresh = {
            let mut cache = cache.lock().unwrap();
            cache.insert_current(&stale, "a", key, &[1.0]);
            cache.insert_current(&stale, "b", key, &[3.0]);
            assert_eq!(cache.get_current(&stale, "a", key), Some(vec![1.0]));
            assert_eq!(cache.get_current(&stale, "b", key), Some(vec![3.0]));
            cache.forget("a");
            let fresh = cache.ticket();
            assert_eq!(cache.get_current(&fresh, "a", key), None);
            cache.insert_current(&fresh, "a", key, &[2.0]);
            assert_eq!(cache.get_current(&stale, "a", key), None);
            fresh
        };
        release.send(()).unwrap();
        assert_eq!(job.wait(Duration::from_secs(2)).unwrap().unwrap(), vec![1.0]);
        let mut cache = cache.lock().unwrap();
        assert_eq!(cache.get_current(&fresh, "a", key), Some(vec![2.0]));
        assert_eq!(cache.get_current(&fresh, "b", key), Some(vec![3.0]));
        assert_eq!(cache.get_current(&fresh, "other agent", key), None);
        cache.forget("a");
        cache.insert_current(&fresh, "a", key, &[4.0]);
        assert!(cache.get("a", "same cut").is_none());
    }

    #[test]
    fn touching_an_entry_does_not_extend_its_age() {
        let mut cache = QueryCache::default();
        let key = blake3::hash(b"query");
        let start = Instant::now();
        cache.insert_at("a", key, &[1.0], start);
        assert_eq!(cache.get_at("a", key, start + MAX_AGE - Duration::from_millis(1)), Some(vec![1.0]));
        assert_eq!(cache.get_at("a", key, start + MAX_AGE), None);
        assert_eq!(cache.bytes, 0);
        assert!(cache.is_empty());
    }

    #[test]
    fn scheduled_maintenance_expires_vectors_without_another_query() {
        use crate::ports::VirtualClock;
        use crate::runtime::scheduler::Scheduler;

        let clock = Arc::new(VirtualClock::new(1_772_355_600_000));
        let scheduler = Scheduler::new(clock.clone());
        let query_vectors = Arc::new(Mutex::new(QueryCache::default()));
        crate::write::maintain::start_query_cache_maintenance(&scheduler, &query_vectors);

        let agent = blake3::hash(b"agent");
        let key = blake3::hash(b"query");
        {
            let mut cache = query_vectors.lock().unwrap();
            cache.insert_at("agent", key, &[1.0], Instant::now());
            cache.agents.get_mut(&agent).unwrap().vectors.get_mut(&key).unwrap().expires = Instant::now();
            cache.next_sweep = None;
            assert!(cache.bytes > 0);
        }

        clock.advance(SWEEP_INTERVAL.as_millis() as i64).unwrap();
        let ran = scheduler.run_due();
        assert!(ran.iter().any(|task| task.name == "query-cache-expiry" && task.error.is_none()));
        let cache = query_vectors.lock().unwrap();
        assert_eq!(cache.bytes, 0);
        assert!(!cache.agents.contains_key(&agent));
    }

    #[test]
    fn bytes_are_bounded_across_stores() {
        let mut cache = QueryCache::default();
        let key = blake3::hash(b"query");
        let now = Instant::now();
        let vector = vec![1.0; MAX_CACHE_BYTES / (2 * size_of::<f32>())];
        cache.insert_at("a", key, &vector, now);
        assert!(cache.bytes <= MAX_CACHE_BYTES);
        cache.insert_at("b", key, &vector, now);
        assert!(cache.bytes <= MAX_CACHE_BYTES);
        assert_eq!(cache.len("a"), 0);
        assert_eq!(cache.len("b"), 1);
        cache.forget("b");
        assert_eq!(cache.bytes, 0);
    }
}
