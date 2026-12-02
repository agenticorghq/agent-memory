//! The state of one store and the row setters that keep its indexes; every setter returns the
//! undo entry that restores the previous row.

use std::collections::{BTreeMap, HashMap};

use agent_memory_core::ports::Uuid;
use agent_memory_core::storage::*;

/// A pipeline job row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Job {
    pub rid: JobRid,
    pub kind: JobKind,
    pub target: String,
    pub priority: i64,
    pub state: JobState,
    pub attempts: u32,
    pub next_attempt_at: Millis,
    pub lease_token: Option<String>,
    pub lease_owner: Option<String>,
    pub lease_expires_at: Option<Millis>,
    pub last_error: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JobState {
    Ready,
    Leased,
    Dead,
}

/// Sequence counters, restored as a whole on rollback.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Counters {
    pub revision: u64,
    pub mem: u64,
    pub node: u64,
    pub job: u64,
    pub event: u64,
    pub session: u64,
    pub lease: u64,
}

/// Everything one agent store holds.
#[derive(Debug, Clone, Default)]
pub struct State {
    pub counters: Counters,
    pub memories: BTreeMap<MemRid, Memory>,
    pub refs: HashMap<String, Vec<MemRid>>,
    pub ids: HashMap<Uuid, MemRid>,
    pub details: HashMap<MemRid, String>,
    pub nodes: BTreeMap<NodeRid, Node>,
    pub node_keys: HashMap<String, Vec<NodeRid>>,
    pub node_refs: HashMap<String, Vec<NodeRid>>,
    pub mentions: HashMap<MemRid, Vec<Mention>>,
    pub sessions: BTreeMap<String, (SessionRid, SessionWrite)>,
    pub jobs: BTreeMap<JobRid, Job>,
    pub events: Vec<(EventSeq, NewEvent)>,
    pub ops: Vec<(Revision, OpsEntry)>,
    pub idem: HashMap<(String, String), StoredResponse>,
    pub tombstones: Vec<(String, Tombstone)>,
    pub signals: Vec<SignalWrite>,
}

/// One undo entry: the previous value of a row (None = it did not exist) or a log length.
#[derive(Debug, Clone)]
pub enum Undo {
    Mem(MemRid, Option<Box<Memory>>),
    Detail(MemRid, Option<String>),
    Node(NodeRid, Option<Box<Node>>),
    Mentions(MemRid, Option<Vec<Mention>>),
    Session(String, Option<(SessionRid, SessionWrite)>),
    Job(JobRid, Option<Box<Job>>),
    Idem((String, String), Option<StoredResponse>),
    Counters(Counters),
    Events(usize),
    Ops(usize),
    Tombstones(usize),
    Signals(usize),
}

fn remove_from<R: PartialEq + Copy>(index: &mut HashMap<String, Vec<R>>, key: &str, rid: R) {
    if let Some(v) = index.get_mut(key) {
        v.retain(|r| *r != rid);
        if v.is_empty() {
            index.remove(key);
        }
    }
}

impl State {
    pub fn set_mem(&mut self, rid: MemRid, value: Option<Memory>) -> Undo {
        let old = self.memories.remove(&rid);
        if let Some(o) = &old {
            remove_from(&mut self.refs, &o.r#ref, rid);
            self.ids.remove(&o.id);
        }
        if let Some(n) = value {
            self.refs.entry(n.r#ref.clone()).or_default().push(rid);
            self.ids.insert(n.id, rid);
            self.memories.insert(rid, n);
        }
        Undo::Mem(rid, old.map(Box::new))
    }

    pub fn set_detail(&mut self, rid: MemRid, value: Option<String>) -> Undo {
        let old = match value {
            Some(v) => self.details.insert(rid, v),
            None => self.details.remove(&rid),
        };
        Undo::Detail(rid, old)
    }

    pub fn set_node(&mut self, rid: NodeRid, value: Option<Node>) -> Undo {
        let old = self.nodes.remove(&rid);
        if let Some(o) = &old {
            remove_from(&mut self.node_keys, &o.name_key, rid);
            for alias in &o.aliases {
                remove_from(&mut self.node_keys, &agent_memory_core::text::name_key(alias), rid);
            }
            remove_from(&mut self.node_refs, &o.r#ref, rid);
        }
        if let Some(n) = value {
            self.node_keys.entry(n.name_key.clone()).or_default().push(rid);
            for alias in &n.aliases {
                let key = agent_memory_core::text::name_key(alias);
                if key != n.name_key {
                    self.node_keys.entry(key).or_default().push(rid);
                }
            }
            self.node_refs.entry(n.r#ref.clone()).or_default().push(rid);
            self.nodes.insert(rid, n);
        }
        Undo::Node(rid, old.map(Box::new))
    }

    pub fn set_mentions(&mut self, rid: MemRid, value: Option<Vec<Mention>>) -> Undo {
        let old = match value {
            Some(v) => self.mentions.insert(rid, v),
            None => self.mentions.remove(&rid),
        };
        Undo::Mentions(rid, old)
    }

    pub fn set_session(&mut self, id: String, value: Option<(SessionRid, SessionWrite)>) -> Undo {
        let old = match value {
            Some(v) => self.sessions.insert(id.clone(), v),
            None => self.sessions.remove(&id),
        };
        Undo::Session(id, old)
    }

    pub fn set_job(&mut self, rid: JobRid, value: Option<Job>) -> Undo {
        let old = match value {
            Some(v) => self.jobs.insert(rid, v),
            None => self.jobs.remove(&rid),
        };
        Undo::Job(rid, old.map(Box::new))
    }

    pub fn set_idem(&mut self, key: (String, String), value: Option<StoredResponse>) -> Undo {
        let old = match value {
            Some(v) => self.idem.insert(key.clone(), v),
            None => self.idem.remove(&key),
        };
        Undo::Idem(key, old)
    }

    /// Applies an undo entry (restores the previous row or log length).
    pub fn undo(&mut self, u: Undo) {
        match u {
            Undo::Mem(rid, v) => {
                self.set_mem(rid, v.map(|b| *b));
            }
            Undo::Detail(rid, v) => {
                self.set_detail(rid, v);
            }
            Undo::Node(rid, v) => {
                self.set_node(rid, v.map(|b| *b));
            }
            Undo::Mentions(rid, v) => {
                self.set_mentions(rid, v);
            }
            Undo::Session(id, v) => {
                self.set_session(id, v);
            }
            Undo::Job(rid, v) => {
                self.set_job(rid, v.map(|b| *b));
            }
            Undo::Idem(k, v) => {
                self.set_idem(k, v);
            }
            Undo::Counters(c) => self.counters = c,
            Undo::Events(n) => self.events.truncate(n),
            Undo::Ops(n) => self.ops.truncate(n),
            Undo::Tombstones(n) => self.tombstones.truncate(n),
            Undo::Signals(n) => self.signals.truncate(n),
        }
    }
}
