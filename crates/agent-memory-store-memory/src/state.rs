//! The state of one store and the row setters that keep its indexes; every setter returns the
//! undo entry that restores the previous row.

use std::collections::{BTreeMap, HashMap};

use agent_memory_core::ports::Uuid;
use agent_memory_core::storage::*;

/// A `kv` key and its new value (`None` deletes).
pub type KvWrite = (String, Option<String>);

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
    /// Stored with the lease (`set_job_payload`); dropped on claim and finish.
    pub payload: Option<String>,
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
    pub space: i64,
    pub vector: u64,
    pub episode: u64,
    pub watch: u64,
}

/// Everything one agent store holds.
#[derive(Debug, Clone, Default)]
pub struct State {
    pub counters: Counters,
    pub(crate) knowledge_cutover: Revision,
    pub(crate) knowledge_latest: Revision,
    pub(crate) assertion_revisions: BTreeMap<MemRid, Revision>,
    pub(crate) assertion_births: BTreeMap<Revision, MemRid>,
    pub(crate) assertion_versions: BTreeMap<MemRid, Vec<crate::history::ClosedVersion>>,
    pub(crate) node_name_versions: BTreeMap<(NodeRid, Revision), String>,
    pub(crate) episode_revisions: BTreeMap<EpisodeRid, Revision>,
    pub(crate) episode_message_revisions: BTreeMap<(EpisodeRid, u32), Revision>,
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
    pub link_hints: HashMap<MemRid, LinkHints>,
    pub links: BTreeMap<(MemRid, LinkType, MemRid), Link>,
    pub spans: BTreeMap<(SpanTarget, u64), Spans>,
    pub spaces: Vec<EmbeddingSpace>,
    pub vectors: BTreeMap<VecRid, VectorEntry>,
    pub vector_of: HashMap<(SpaceId, MemRid), VecRid>,
    pub episodes: BTreeMap<EpisodeRid, (Episode, Vec<EpisodeMessage>)>,
    pub episode_ids: HashMap<Uuid, EpisodeRid>,
    pub evidence: Vec<Evidence>,
    pub(crate) evidence_revisions: BTreeMap<Evidence, Revision>,
    /// P1a A9: committed note rows by `(scope rid, section)`, 0 = agent-wide.
    pub notes: BTreeMap<(u64, String), NoteRow>,
    pub note_deltas: Vec<NoteDelta>,
    pub watchpoints: BTreeMap<WatchRid, Watchpoint>,
    /// P1b B6: core memories, the identity log and its lineage, entity stats.
    pub identity: crate::identity::IdentityState,
    /// P1b B7: the forget log (row `seq` is the position plus one).
    pub forget_log: Vec<ForgetLogEntry>,
    /// P1b: small keyed values (calibration statistics, activation, exposures, `store_meta`), the
    /// memory backend's stand-in for tables a feature adds without a type of its own.
    pub kv: BTreeMap<String, String>,
    /// The lexical index of this state version, built on the first search; any change drops it.
    pub lex: std::sync::OnceLock<std::sync::Arc<crate::lexical::LexCache>>,
}

/// The spans of one text: `(node, start, len)`.
pub type Spans = Vec<(NodeRid, u32, u32)>;

/// A stored vector with its code.
#[derive(Debug, Clone, PartialEq)]
pub struct VectorEntry {
    pub space: SpaceId,
    pub memory: MemRid,
    pub vec: Vec<f32>,
    pub code: Vec<u8>,
}

/// One undo entry: the previous value of a row (None = it did not exist) or a log length.
#[derive(Debug, Clone)]
pub enum Undo {
    Mem(MemRid, Option<Box<Memory>>),
    AssertionRevision(MemRid, Option<Revision>),
    AssertionBirth(Revision, Option<MemRid>),
    AssertionVersions(MemRid, Option<Vec<crate::history::ClosedVersion>>),
    AssertionTail(MemRid, usize),
    NodeNameVersion((NodeRid, Revision), Option<String>),
    EpisodeRevision(EpisodeRid, Option<Revision>),
    MessageRevision((EpisodeRid, u32), Option<Revision>),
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
    Hints(MemRid, Option<LinkHints>),
    Link((MemRid, LinkType, MemRid), Option<Link>),
    Spans((SpanTarget, u64), Option<Spans>),
    Spaces(Vec<EmbeddingSpace>),
    Vector(VecRid, Option<Box<VectorEntry>>),
    Episode(EpisodeRid, Option<Box<(Episode, Vec<EpisodeMessage>)>>),
    Evidence(usize),
    EvidenceAll(Vec<Evidence>),
    NoteRow((u64, String), Option<NoteRow>),
    NoteDeltas(Vec<NoteDelta>),
    Watch(WatchRid, Option<Box<Watchpoint>>),
    Identity(Box<crate::identity::IdentityState>),
    ForgetLog(Vec<ForgetLogEntry>),
    Kv(String, Option<String>),
    /// The whole state before a rare bulk change (purge, expiry).
    State(Box<State>),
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
    /// C6b: the node `rid` was merged into, if any (`kv` `node_merged:<rid>`).
    pub fn merged(&self, rid: NodeRid) -> Option<NodeRid> {
        self.kv
            .get(&format!("node_merged:{}", rid.0))
            .and_then(|v| v.parse().ok())
            .map(NodeRid)
    }

    /// C6b: the surviving node of `rid`, or itself.
    pub fn canon(&self, rid: NodeRid) -> NodeRid {
        self.merged(rid).unwrap_or(rid)
    }

    /// C6b: the `kv` writes of merging `from` into `into` (the nodes merged into `from` follow),
    /// with those nodes; `None` when `from` is unknown or merged.
    pub fn merge_writes(&self, from: NodeRid, into: NodeRid) -> Option<(Vec<NodeRid>, Vec<KvWrite>)> {
        if !self.nodes.contains_key(&from) || self.merged(from).is_some() {
            return None;
        }
        let moved: Vec<NodeRid> = self.group(from).into_iter().skip(1).collect();
        let writes = moved
            .iter()
            .chain(std::iter::once(&from))
            .map(|m| (format!("node_merged:{}", m.0), Some(into.0.to_string())))
            .collect();
        Some((moved, writes))
    }

    /// C6b: the `kv` writes undoing a merge of `from`; `None` when `from` is not merged.
    pub fn unmerge_writes(&self, from: NodeRid, moved: &[NodeRid]) -> Option<Vec<KvWrite>> {
        self.merged(from)?;
        Some(
            std::iter::once((format!("node_merged:{}", from.0), None))
                .chain(moved.iter().map(|m| (format!("node_merged:{}", m.0), Some(from.0.to_string()))))
                .collect(),
        )
    }

    /// C6b: the node and the nodes merged into it.
    pub fn group(&self, rid: NodeRid) -> Vec<NodeRid> {
        let want = rid.0.to_string();
        std::iter::once(rid)
            .chain(
                self.kv
                    .range("node_merged:".to_string()..)
                    .take_while(|(k, _)| k.starts_with("node_merged:"))
                    .filter(|(_, v)| **v == want)
                    .filter_map(|(k, _)| k["node_merged:".len()..].parse().ok().map(NodeRid)),
            )
            .collect()
    }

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

    pub fn set_hints(&mut self, rid: MemRid, value: Option<LinkHints>) -> Undo {
        let old = match value {
            Some(v) => self.link_hints.insert(rid, v),
            None => self.link_hints.remove(&rid),
        };
        Undo::Hints(rid, old)
    }

    pub fn set_link(&mut self, key: (MemRid, LinkType, MemRid), value: Option<Link>) -> Undo {
        let old = match value {
            Some(v) => self.links.insert(key, v),
            None => self.links.remove(&key),
        };
        Undo::Link(key, old)
    }

    pub fn set_spans(&mut self, key: (SpanTarget, u64), value: Option<Spans>) -> Undo {
        let old = match value {
            Some(v) => self.spans.insert(key, v),
            None => self.spans.remove(&key),
        };
        Undo::Spans(key, old)
    }

    pub fn set_vector(&mut self, rid: VecRid, value: Option<VectorEntry>) -> Undo {
        let old = self.vectors.remove(&rid);
        if let Some(o) = &old {
            self.vector_of.remove(&(o.space, o.memory));
        }
        if let Some(v) = value {
            self.vector_of.insert((v.space, v.memory), rid);
            self.vectors.insert(rid, v);
        }
        Undo::Vector(rid, old.map(Box::new))
    }

    pub fn set_episode(&mut self, rid: EpisodeRid, value: Option<(Episode, Vec<EpisodeMessage>)>) -> Undo {
        let old = self.episodes.remove(&rid);
        if let Some((o, _)) = &old {
            self.episode_ids.remove(&o.id);
        }
        if let Some(v) = value {
            self.episode_ids.insert(v.0.id, rid);
            self.episodes.insert(rid, v);
        }
        Undo::Episode(rid, old.map(Box::new))
    }

    /// Sets or removes a keyed value (P1b); returns the undo entry.
    pub fn set_kv(&mut self, key: String, value: Option<String>) -> Undo {
        let old = match value {
            Some(v) => self.kv.insert(key.clone(), v),
            None => self.kv.remove(&key),
        };
        Undo::Kv(key, old)
    }

    /// Applies an undo entry (restores the previous row or log length).
    pub fn undo(&mut self, u: Undo) {
        match u {
            Undo::Mem(rid, v) => {
                self.set_mem(rid, v.map(|b| *b));
            }
            Undo::AssertionRevision(rid, revision) => {
                self.set_assertion_revision(rid, revision);
            }
            Undo::AssertionBirth(revision, rid) => {
                self.set_assertion_birth(revision, rid);
            }
            Undo::AssertionVersions(rid, versions) => {
                self.set_assertion_versions(rid, versions);
            }
            Undo::AssertionTail(rid, len) => {
                if len == 0 {
                    self.assertion_versions.remove(&rid);
                } else if let Some(versions) = self.assertion_versions.get_mut(&rid) {
                    versions.truncate(len);
                }
            }
            Undo::NodeNameVersion(key, name) => {
                self.set_node_name_version(key, name);
            }
            Undo::EpisodeRevision(rid, revision) => {
                self.set_episode_revision(rid, revision);
            }
            Undo::MessageRevision(key, revision) => {
                self.set_message_revision(key, revision);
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
            Undo::Hints(rid, v) => {
                self.set_hints(rid, v);
            }
            Undo::Link(k, v) => {
                self.set_link(k, v);
            }
            Undo::Spans(k, v) => {
                self.set_spans(k, v);
            }
            Undo::Spaces(before) => self.spaces = before,
            Undo::Vector(rid, v) => {
                self.set_vector(rid, v.map(|b| *b));
            }
            Undo::Episode(rid, v) => {
                self.set_episode(rid, v.map(|b| *b));
            }
            Undo::Evidence(n) => {
                for evidence in self.evidence.drain(n..) {
                    self.evidence_revisions.remove(&evidence);
                }
            }
            Undo::EvidenceAll(v) => self.evidence = v,
            Undo::NoteRow(k, v) => {
                match v {
                    Some(r) => self.notes.insert(k, r),
                    None => self.notes.remove(&k),
                };
            }
            Undo::NoteDeltas(v) => self.note_deltas = v,
            Undo::State(s) => *self = *s,
            Undo::Identity(s) => self.identity = *s,
            Undo::ForgetLog(v) => self.forget_log = v,
            Undo::Kv(k, v) => {
                self.set_kv(k, v);
            }
            Undo::Watch(rid, v) => {
                match v {
                    Some(w) => self.watchpoints.insert(rid, *w),
                    None => self.watchpoints.remove(&rid),
                };
            }
        }
    }
}
