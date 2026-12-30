//! `agent upload` and `agent import` (P1a A11, interfaces §8.16, storage §14).
//!
//! An upload is a file `<root>/uploads/<id>.part`, written in chunks at an offset (a retry of a
//! chunk is harmless, a gap is a `conflict` that says how much arrived) and renamed to
//! `<id>.export` by the last chunk. An import first reads the whole stream and checks it (the
//! header, every line, the footer's hash and counts) before anything is committed, then applies it
//! in batches of 1,000 records through the agent's lane at pipeline priority. Before each batch
//! the checkpoint (`<root>/imports/…json`) says which batch is being applied and after it which
//! was, so a process killed anywhere resumes: a batch that may have committed is applied again
//! (every record is idempotent by id; `fail` becomes `skip` for that one batch).

mod privacy;

use std::collections::{BTreeMap, HashSet};
use std::fs::File;
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use agent_memory_core::model::export::*;
use agent_memory_core::runtime::lanes::Priority;
use agent_memory_core::storage::{AgentState, NewStore, Node, NodeRid, ReadTxn, SpaceState, StoreError, StoreErrorKind, WriteTxn};
use agent_memory_core::write::import::{finish, NodeMap};
use agent_memory_core::ApiError;
use agent_memory_proto::v1::*;
use serde_json::{json, Value};
use std::result::Result;

use crate::admin_export::check_agent;
use crate::export_json::decode as decode_line;
use crate::gateway::{Gateway, Who};
use crate::ops::{decode, done, engine_admin, Done};

/// The largest chunk of an upload.
pub const UPLOAD_CHUNK: usize = 1 << 20;
/// The largest upload.
const MAX_UPLOAD: u64 = 8 << 30;
/// The longest line of a stream (a detail is 64 KiB, a vector under 100 KiB).
const MAX_LINE: usize = 8 << 20;

/// What an import does between batches (tests set it; the defaults are the spec's).
#[derive(Debug, Clone, Copy)]
pub struct ImportTuning {
    /// Records per batch (storage §14: 1,000).
    pub batch: usize,
    /// Test support: stop with `unavailable`, as a kill would, after this many batches.
    pub fault: Option<ImportFault>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ImportFault {
    pub after_batches: u32,
    /// Stop after the batch committed but before the checkpoint says so (the worst kill).
    pub before_checkpoint: bool,
}

impl Default for ImportTuning {
    fn default() -> Self {
        ImportTuning { batch: 1_000, fault: None }
    }
}

/// Imports running now, by name (one at a time per stream and agent).
#[derive(Default)]
pub struct Running(Mutex<HashSet<String>>);

/// Held while an import runs.
pub struct RunGuard<'a> {
    set: &'a Mutex<HashSet<String>>,
    name: String,
}

impl Running {
    pub fn guard(&self, name: &str) -> Result<RunGuard<'_>, ApiError> {
        let mut g = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if !g.insert(name.to_string()) {
            return Err(ApiError::conflict("this stream is being imported into this agent right now"));
        }
        Ok(RunGuard {
            set: &self.0,
            name: name.to_string(),
        })
    }
}

impl Drop for RunGuard<'_> {
    fn drop(&mut self) {
        self.set.lock().unwrap_or_else(|e| e.into_inner()).remove(&self.name);
    }
}

fn io_err(what: &str, e: std::io::Error) -> ApiError {
    match e.kind() {
        std::io::ErrorKind::NotFound => ApiError::not_found(format!("{what}: no such file")),
        _ => ApiError::internal(format!("{what}: {}", e.kind())),
    }
}

fn root(gw: &Gateway) -> Result<PathBuf, ApiError> {
    gw.admin_dir()
        .map(Path::to_path_buf)
        .ok_or_else(|| ApiError::unsupported("this server keeps no data directory for uploads and imports"))
}

fn private_dir(gw: &Gateway, name: &str) -> Result<PathBuf, ApiError> {
    let dir = root(gw)?.join(name);
    agent_memory_platform::fs::ensure_private_dir(&dir).map_err(|e| ApiError::internal(format!("{name}: {e}")))?;
    Ok(dir)
}

// ---- upload -------------------------------------------------------------------------------------

fn upload_id_ok(id: &str) -> bool {
    id.strip_prefix("up_")
        .is_some_and(|h| h.len() == 32 && h.bytes().all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase()))
}

/// `agent upload`: appends `data` at `offset` (or probes with no data) and answers how much of the
/// upload the server holds.
pub fn upload(gw: &Gateway, who: &Who, input: &[u8]) -> Result<Option<Done>, ApiError> {
    let inp: AgentUploadInput = decode(input)?;
    if inp.data.len() > UPLOAD_CHUNK {
        return Err(ApiError::too_large("a chunk is at most 1 MiB").field("data"));
    }
    let dir = private_dir(gw, "uploads")?;
    let (id, fresh) = match &inp.upload {
        Some(id) if upload_id_ok(id) => (id.clone(), false),
        Some(_) => return Err(ApiError::invalid("upload", "not an upload id")),
        None => (
            format!("up_{}", agent_memory_core::ports::hex(&gw.engine.ids().uuid_v7(gw.engine.now()).0)),
            true,
        ),
    };
    if fresh && inp.offset != 0 {
        return Err(ApiError::invalid("offset", "a new upload starts at offset 0"));
    }
    let (part, whole) = (dir.join(format!("{id}.part")), dir.join(format!("{id}.export")));
    if whole.is_file() {
        let size = std::fs::metadata(&whole).map_err(|e| io_err("upload", e))?.len();
        if !inp.data.is_empty() || inp.last && inp.offset != size {
            return Err(ApiError::conflict("the upload is complete").hint(format!("received={size}")));
        }
        return upload_done(&id, size, true);
    }
    let mut opts = std::fs::OpenOptions::new();
    opts.read(true).write(true);
    if fresh {
        opts.create_new(true);
    }
    std::os::unix::fs::OpenOptionsExt::mode(&mut opts, 0o600);
    let mut f = opts.open(&part).map_err(|e| match e.kind() {
        std::io::ErrorKind::NotFound => ApiError::not_found("no such upload").field("upload"),
        _ => io_err("upload", e),
    })?;
    let received = f.metadata().map_err(|e| io_err("upload", e))?.len();
    let conflict = |why: &str| {
        ApiError::conflict(why)
            .field("offset")
            .hint(format!("received={received}: continue at that offset"))
    };
    if inp.offset > received {
        return Err(conflict("the chunk starts after the end of what arrived"));
    }
    // A chunk sent again: what overlaps must be what is there.
    let overlap = ((received - inp.offset) as usize).min(inp.data.len());
    if overlap > 0 {
        let mut have = vec![0u8; overlap];
        f.seek(SeekFrom::Start(inp.offset))
            .and_then(|_| f.read_exact(&mut have))
            .map_err(|e| io_err("upload", e))?;
        if have != inp.data[..overlap] {
            return Err(conflict("the chunk differs from what arrived at that offset"));
        }
    }
    let tail = &inp.data[overlap..];
    if received + tail.len() as u64 > MAX_UPLOAD {
        return Err(ApiError::too_large("an upload is at most 8 GiB"));
    }
    if !tail.is_empty() {
        f.seek(SeekFrom::Start(received))
            .and_then(|_| f.write_all(tail))
            .and_then(|_| f.sync_data())
            .map_err(|e| io_err("upload", e))?;
    }
    let size = received + tail.len() as u64;
    if inp.last {
        std::fs::rename(&part, &whole).map_err(|e| io_err("upload", e))?;
        gw.auth.audit("agent_uploaded", &who.caller.credential, &id);
    }
    upload_done(&id, size, inp.last)
}

fn upload_done(id: &str, received: u64, complete: bool) -> Result<Option<Done>, ApiError> {
    done(
        &AgentUploadOutput {
            upload: id.to_string(),
            received,
        },
        format!("ok {id} received {received}{}\n", if complete { " (complete)" } else { "" }),
    )
}

// ---- reading a stream ---------------------------------------------------------------------------

/// Reads the next line (with its newline) into `buf`; false at the end of the file.
fn next_line(r: &mut impl BufRead, buf: &mut Vec<u8>) -> Result<bool, ApiError> {
    buf.clear();
    let n = (&mut *r)
        .take(MAX_LINE as u64 + 1)
        .read_until(b'\n', buf)
        .map_err(|e| io_err("the stream", e))?;
    if n > MAX_LINE {
        return Err(ApiError::invalid("upload", "a line of the stream is longer than 8 MiB"));
    }
    Ok(n > 0)
}

fn line_text(buf: &[u8], n: u64) -> Result<&str, ApiError> {
    std::str::from_utf8(buf)
        .map(|s| s.trim_end_matches(['\n', '\r']))
        .map_err(|_| ApiError::invalid("upload", format!("line {n} is not UTF-8")))
}

/// What reading a whole stream found.
struct Verified {
    ledger: privacy::Ledger,
    header: Header,
    footer: Footer,
    /// Where the first record after the header starts, and where the footer line starts.
    first: u64,
    end: u64,
}

fn bad(msg: impl Into<String>) -> ApiError {
    ApiError::invalid("upload", msg.into())
}

/// Checks the stream before anything is committed: the header first, every line a record, the
/// footer last, its hash over every byte before it and its counts equal to the lines read.
fn verify(path: &Path) -> Result<Verified, ApiError> {
    let file = File::open(path).map_err(|e| io_err("the stream", e))?;
    let mut r = BufReader::with_capacity(1 << 20, file);
    let mut buf = Vec::new();
    let (mut at, mut n) = (0u64, 0u64);
    let mut hasher = blake3::Hasher::new();
    let mut counts: BTreeMap<String, u64> = BTreeMap::new();
    let mut ledger = privacy::Ledger::default();
    let (mut header, mut footer, mut first) = (None::<Header>, None::<(Footer, u64)>, 0);
    while next_line(&mut r, &mut buf)? {
        n += 1;
        let len = buf.len() as u64;
        let text = line_text(&buf, n)?;
        if footer.is_some() {
            if !text.trim().is_empty() {
                return Err(bad("there are records after the footer"));
            }
        } else if text.trim().is_empty() {
            hasher.update(&buf);
        } else {
            match decode_line(text).map_err(|e| bad(format!("line {n}: {e}")))? {
                ExportRecord::Header(h) if header.is_none() && n == 1 => {
                    header = Some(h);
                    first = len;
                    hasher.update(&buf);
                }
                ExportRecord::Header(_) => return Err(bad(format!("line {n}: a second header"))),
                _ if header.is_none() => return Err(bad("the stream does not start with a header")),
                ExportRecord::Footer(f) => footer = Some((f, at)),
                other => {
                    ledger.observe(&other)?;
                    *counts.entry(other.type_name().to_string()).or_default() += 1;
                    hasher.update(&buf);
                }
            }
        }
        at += len;
    }
    let header = header.ok_or_else(|| bad("the stream is empty"))?;
    let (footer, end) = footer.ok_or_else(|| bad("the stream has no footer: it is cut short"))?;
    if hasher.finalize().to_hex().to_string() != footer.blake3 {
        return Err(bad("the footer's hash does not match the stream's bytes"));
    }
    if footer.counts != counts {
        return Err(bad("the footer's counts do not match the stream's records"));
    }
    Ok(Verified {
        ledger,
        header,
        footer,
        first,
        end,
    })
}

// ---- the checkpoint -----------------------------------------------------------------------------

#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Checkpoint {
    /// Where the next batch starts, and the records before it.
    offset: u64,
    records: u64,
    /// While a batch is being applied: where it ends and the records then.
    applying_offset: u64,
    applying_records: u64,
    applied: u64,
    skipped: u64,
    created: bool,
    map: NodeMap,
}

impl Checkpoint {
    fn to_json(&self, source: &str, agent: &str, policy: &str) -> Value {
        json!({
            "format": "agent-memory-import-checkpoint/1", "source": source, "agent": agent, "policy": policy,
            "offset": self.offset, "records": self.records,
            "applying_offset": self.applying_offset, "applying_records": self.applying_records,
            "applied": self.applied, "skipped": self.skipped, "created": self.created,
            "node_map": self.map.0.iter().map(|(a, b)| json!([a.hyphenated(), b.hyphenated()])).collect::<Vec<_>>(),
        })
    }

    fn from_json(v: &Value, source: &str, agent: &str) -> Option<Checkpoint> {
        if v.get("source")?.as_str()? != source || v.get("agent")?.as_str()? != agent {
            return None;
        }
        let n = |k: &str| v.get(k).and_then(Value::as_u64);
        let mut map = NodeMap::default();
        for pair in v.get("node_map")?.as_array()? {
            let (a, b) = (pair.get(0)?.as_str()?, pair.get(1)?.as_str()?);
            map.0
                .insert(agent_memory_core::ports::Uuid::parse(a)?, agent_memory_core::ports::Uuid::parse(b)?);
        }
        Some(Checkpoint {
            offset: n("offset")?,
            records: n("records")?,
            applying_offset: n("applying_offset")?,
            applying_records: n("applying_records")?,
            applied: n("applied")?,
            skipped: n("skipped")?,
            created: v.get("created")?.as_bool()?,
            map,
        })
    }
}

fn save(path: &Path, c: &Checkpoint, source: &str, agent: &str, policy: &str) -> Result<(), ApiError> {
    let text = serde_json::to_vec(&c.to_json(source, agent, policy)).unwrap_or_default();
    agent_memory_platform::fs::write_private_atomic(path, &text, true).map_err(|e| ApiError::internal(format!("checkpoint: {e}")))
}

// ---- import -------------------------------------------------------------------------------------

fn import_error(e: StoreError) -> ApiError {
    match e.kind {
        // Our messages name ids and kinds, never content.
        StoreErrorKind::Integrity => ApiError::invalid("upload", e.message),
        _ => e.into(),
    }
}

/// The self node an agent store without one gets (a stream from a tool may carry none).
fn self_node(display: &str, id: agent_memory_core::ports::Uuid, now: i64) -> Node {
    Node {
        rid: NodeRid(0),
        id,
        r#ref: agent_memory_core::model::short_ref(agent_memory_core::model::RefKind::Node, &id),
        name: "self".into(),
        name_key: agent_memory_core::text::name_key("self"),
        disambig: String::new(),
        kind: "agent".into(),
        is_self: true,
        aliases: if display.is_empty() { vec![] } else { vec![display.to_string()] },
        identities: vec![],
        summary: None,
        trust: agent_memory_core::model::enums::Trust::Admin,
        created_at: now,
        updated_at: now,
    }
}

/// Whether the target already holds the record's id (the `fail` policy's pre-check).
fn holds(txn: &dyn ReadTxn, r: &ExportRecord) -> Result<Option<String>, StoreError> {
    Ok(match r {
        ExportRecord::Node(n) if txn.node_by_id(&n.id)?.is_some() => Some(format!("node {}", n.id.hyphenated())),
        ExportRecord::Memory(m) if txn.by_id(&m.id)?.is_some() => Some(format!("memory {}", m.id.hyphenated())),
        ExportRecord::Episode(e) if txn.episode_by_id(&e.id)?.is_some() => Some(format!("episode {}", e.id.hyphenated())),
        _ => None,
    })
}

/// A batch of records read from the stream, and where it ends.
fn read_batch(r: &mut BufReader<File>, mut at: u64, end: u64, max: usize) -> Result<(Vec<ExportRecord>, u64), ApiError> {
    let mut out = Vec::new();
    let mut buf = Vec::new();
    while out.len() < max && at < end && next_line(r, &mut buf)? {
        at += buf.len() as u64;
        let text = line_text(&buf, 0)?;
        if text.trim().is_empty() {
            continue;
        }
        out.push(decode_line(text).map_err(bad)?);
    }
    Ok((out, at))
}

/// Whether a record of the stream is kept: everything but a space (and the vectors in it) that the
/// target does not use. A space matches when the server's embedder is that very space, when the
/// store already holds it, or when the server has no embedder at all (nothing else could ever read
/// or write vectors, so the stream's space is adopted). The memories left without a vector get a
/// `reembed` job at the end of the import.
fn base_space(s: &str) -> &str {
    s.strip_suffix(agent_memory_core::model::vectors::ASIDE_SUFFIX).unwrap_or(s)
}

fn strip_centre(s: &str) -> Option<&str> {
    base_space(s).rsplit_once("/c").map(|(prefix, _)| prefix)
}

fn same_space_model(name: &str, embedder: &str) -> bool {
    name == embedder || matches!((strip_centre(name), strip_centre(embedder)), (Some(a), Some(b)) if a == b)
}

pub(crate) fn keep_space(r: &ExportRecord, embedder: Option<&str>, have: &[String]) -> bool {
    let ok = |name: &str| match embedder {
        None => true,
        Some(e) => {
            if same_space_model(name, e) {
                // If the target already holds a space for this embedder's model, only accept
                // records for that same base space (including its `#aside`) so we never create
                // two active spaces for one model. Dropped vectors trigger `Reembed` on finish.
                if have.iter().any(|h| same_space_model(h, e)) {
                    let base = base_space(name);
                    have.iter().any(|h| base_space(h) == base)
                } else {
                    true
                }
            } else {
                have.iter().any(|h| h == name)
            }
        }
    };
    match r {
        ExportRecord::Space(s) => ok(&s.name),
        ExportRecord::Vector(v) => ok(&v.space),
        _ => true,
    }
}

/// The names of the spaces that take vectors: one that is being emptied takes no more.
fn in_use(spaces: impl IntoIterator<Item = (String, SpaceState)>) -> Vec<String> {
    let active = spaces.into_iter().filter(|(_, state)| *state == SpaceState::Active);
    active.map(|(name, _)| name).collect()
}

/// What the stream was applied as.
pub struct Imported {
    pub agent: String,
    pub records: u64,
    pub skipped: u64,
}

/// Runs an import to its end (or resumes it). `source` is a server-local file.
pub fn import_file(gw: &Gateway, who: &Who, path: &Path, as_agent: Option<&str>, policy: ConflictPolicy) -> Result<Imported, ApiError> {
    let v = verify(path)?;
    let target = as_agent.map_or_else(|| v.header.agent_id.clone(), str::to_string);
    check_agent(&target)?;
    let policy_word = match policy {
        ConflictPolicy::Skip => "skip",
        ConflictPolicy::Overwrite => "overwrite",
        ConflictPolicy::Fail => "fail",
    };
    let stem = format!(
        "{}-{}",
        &v.footer.blake3[..24.min(v.footer.blake3.len())],
        &blake3::hash(target.as_bytes()).to_hex()[..12]
    );
    let guard = gw.running_guard(&stem)?;
    let ckpt_path = private_dir(gw, "imports")?.join(format!("{stem}.json"));
    let manager = gw.engine.store_manager();
    let backend = manager.backend().clone();
    let mut ck = std::fs::read(&ckpt_path)
        .ok()
        .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
        .and_then(|j| Checkpoint::from_json(&j, &v.footer.blake3, &target))
        .unwrap_or_default();
    // A stale checkpoint of another stream under this name cannot exist (the name is its hash).
    let resuming = ck.records > 0 || ck.applying_offset > ck.offset;
    if !resuming {
        ck.offset = v.first;
    }
    let created = match backend.registry().store_by_agent(&target).map_err(ApiError::from)? {
        None => {
            let now = gw.engine.now();
            backend
                .create(&NewStore {
                    store_id: gw.engine.ids().uuid_v7(now).hyphenated(),
                    agent: target.clone(),
                    display_name: if v.header.display_name.is_empty() {
                        target.clone()
                    } else {
                        v.header.display_name.clone()
                    },
                    settings: vec![],
                    created_at: now,
                })
                .map_err(ApiError::from)?;
            true
        }
        Some(rec) if rec.state == AgentState::Active => false,
        Some(rec) if rec.state == AgentState::Archived => return Err(ApiError::not_found("no such agent").field("agent_id")),
        Some(_) => return Err(ApiError::conflict("the agent is detached").field("agent_id")),
    };
    ck.created |= created;
    let (_, store) = manager
        .active(&target)?
        .ok_or_else(|| ApiError::not_found("no such agent").field("agent_id"))?;
    let tuning = gw.import_tuning();
    let mut epoch = v.ledger.check(store.read()?.as_ref())?;
    // `fail`: nothing is committed when the target holds any record of the stream.
    if policy == ConflictPolicy::Fail && !resuming && !ck.created {
        let mut r = BufReader::new(File::open(path).map_err(|e| io_err("the stream", e))?);
        r.seek(SeekFrom::Start(v.first)).map_err(|e| io_err("the stream", e))?;
        let mut at = v.first;
        while at < v.end {
            let (batch, next) = read_batch(&mut r, at, v.end, tuning.batch)?;
            at = next;
            let txn = store.read()?;
            for rec in &batch {
                if let Some(what) = holds(&*txn, rec).map_err(import_error)? {
                    return Err(ApiError::conflict(format!("the agent already holds {what}")).hint("use --policy skip or overwrite"));
                }
            }
        }
    }
    let embedder_space: Option<String> = gw.engine.embedder().map(|e| e.space().space_name());
    let mut file = BufReader::with_capacity(1 << 20, File::open(path).map_err(|e| io_err("the stream", e))?);
    let mut batches = 0u32;
    // A batch that was being applied when the last run ended may have committed.
    let mut replay = ck.applying_offset > ck.offset;
    loop {
        let from = ck.offset;
        file.seek(SeekFrom::Start(from)).map_err(|e| io_err("the stream", e))?;
        // A replayed batch ends where the interrupted one did.
        let (stop, max) = if replay {
            (ck.applying_offset, usize::MAX)
        } else {
            (v.end, tuning.batch)
        };
        let (batch, to) = read_batch(&mut file, from, stop, max)?;
        if batch.is_empty() && to >= v.end {
            break;
        }
        let in_batch = batch.len() as u64;
        // Intent first: the batch being applied.
        ck.applying_offset = to;
        ck.applying_records = ck.records + in_batch;
        save(&ckpt_path, &ck, &v.footer.blake3, &target, policy_word)?;
        let policy_now = if replay && policy == ConflictPolicy::Fail {
            ConflictPolicy::Skip
        } else {
            policy
        };
        let (map, embedder) = (ck.map.clone(), embedder_space.clone());
        let ((applied, skipped, map, next_epoch), _) =
            gw.engine
                .lanes()
                .submit(&target, store.clone(), Priority::Pipeline, move |txn: &mut dyn WriteTxn| {
                    privacy::check_batch(txn, epoch.as_deref())?;
                    // Vectors only of a space the target uses (the embedder's, or one it already has). Asked here, since
                    // the server may be moving the bank to another space of the same model.
                    let spaces = txn.spaces().map_err(import_error)?;
                    let have = in_use(spaces.into_iter().map(|s| (s.name, s.state)));
                    let (mut applied, mut skipped, mut map) = (0u64, 0u64, map);
                    for mut r in batch {
                        if !keep_space(&r, embedder.as_deref(), &have) {
                            skipped += 1;
                            continue;
                        }
                        map.rewrite(&mut r);
                        let e = txn.import(&r, policy_now).map_err(import_error)?;
                        map.learn(e);
                        match e {
                            ImportEffect::Skipped | ImportEffect::Remapped { .. } => skipped += 1,
                            _ => applied += 1,
                        }
                    }
                    Ok((applied, skipped, map, txn.meta_value("privacy_epoch")?))
                })?;
        epoch = next_epoch;
        batches += 1;
        if tuning.fault.is_some_and(|f| f.before_checkpoint && f.after_batches == batches) {
            return Err(ApiError::new(ErrorCode::Unavailable, "import interrupted (test fault)"));
        }
        ck.offset = to;
        ck.records = ck.applying_records;
        ck.applied += applied;
        ck.skipped += skipped;
        ck.map = map;
        save(&ckpt_path, &ck, &v.footer.blake3, &target, policy_word)?;
        replay = false;
        gw.kick(&target);
        if tuning.fault.is_some_and(|f| !f.before_checkpoint && f.after_batches == batches) {
            return Err(ApiError::new(ErrorCode::Unavailable, "import interrupted (test fault)"));
        }
        if to >= v.end {
            break;
        }
    }
    // The last step: derived indexes, the stage jobs a memory still needs, a self node if the
    // stream had none.
    let display = v.header.display_name.clone();
    let node_id = gw.engine.ids().uuid_v7(gw.engine.now());
    let now = gw.engine.now();
    gw.engine
        .lanes()
        .submit(&target, store.clone(), Priority::Pipeline, move |txn: &mut dyn WriteTxn| {
            privacy::check_batch(txn, epoch.as_deref())?;
            if txn.self_node().map_err(import_error)?.is_none() {
                txn.put_nodes(&[self_node(&display, node_id, now)]).map_err(import_error)?;
            }
            finish(txn, now).map_err(import_error)?;
            Ok(())
        })?;
    gw.kick(&target);
    let out = Imported {
        agent: target.clone(),
        records: ck.applied,
        skipped: ck.skipped,
    };
    let _ = std::fs::remove_file(&ckpt_path);
    drop(guard);
    gw.auth.audit("agent_imported", &who.caller.credential, &target);
    Ok(out)
}

/// `agent import`.
pub fn import(gw: &Gateway, who: &Who, input: &[u8]) -> Result<Option<Done>, ApiError> {
    let inp: AgentImportInput = decode(input)?;
    let policy = ConflictPolicy::parse(&inp.policy).ok_or_else(|| ApiError::invalid("policy", "policy is skip, overwrite or fail"))?;
    let (path, upload) = match inp.source {
        Some(agent_import_input::Source::Path(p)) => (PathBuf::from(p), None),
        Some(agent_import_input::Source::Upload(id)) => {
            if !upload_id_ok(&id) {
                return Err(ApiError::invalid("upload", "not an upload id"));
            }
            let file = private_dir(gw, "uploads")?.join(format!("{id}.export"));
            if !file.is_file() {
                return Err(ApiError::not_found("no such complete upload").field("upload"));
            }
            (file.clone(), Some(file))
        }
        None => return Err(ApiError::invalid("path", "name a server-local path or an upload")),
    };
    let out = import_file(gw, who, &path, inp.as_agent.as_deref(), policy)?;
    if let Some(f) = upload {
        let _ = std::fs::remove_file(f);
    }
    let agent = engine_admin(
        gw,
        "AgentShow",
        RequestMeta::default(),
        &AgentShowInput {
            agent_id: out.agent.clone(),
        },
    )
    .ok()
    .and_then(|d| decode::<AgentShowOutput>(&d).ok())
    .and_then(|o| o.agent);
    let text = format!("ok imported {} ({} records, {} skipped)\n", out.agent, out.records, out.skipped);
    done(
        &AgentImportOutput {
            records: out.records,
            skipped: out.skipped,
            agent,
        },
        text,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn space(name: &str) -> ExportRecord {
        ExportRecord::Space(SpaceRec {
            name: name.into(),
            model: "m".into(),
            weights_hash: "h".into(),
            dims: 2,
            pooling: "cls".into(),
            query_prefix: String::new(),
            doc_prefix: String::new(),
            max_tokens: 8,
            code_center: vec![0.0, 0.0],
            center_hash: "c".into(),
            state: SpaceState::Active,
            created_at: 0,
        })
    }

    #[test]
    fn a_space_that_is_being_emptied_takes_no_vectors() {
        let (old, own) = ("model-a@h/2/c1", "model-a@h/2/c2");
        let have = in_use([(own.into(), SpaceState::Retiring), (old.into(), SpaceState::Active)]);
        assert!(!keep_space(&vector(own), Some(own), &have) && keep_space(&vector(old), Some(own), &have));
    }

    fn vector(space: &str) -> ExportRecord {
        ExportRecord::Vector(VectorRec {
            memory: agent_memory_core::ports::Uuid([1; 16]),
            space: space.into(),
            vec: vec![1.0, 0.0],
        })
    }

    #[test]
    fn vectors_come_only_for_a_matching_space() {
        let have = vec!["held@h/2/c1".to_string()];
        // Fresh target for `model-a` (only holds an unrelated space): the stream's space for
        // `model-a` with any centre (and its `#aside`) is adopted, while other models are dropped.
        for (name, kept) in [
            ("model-a@h/2/c1", true),
            ("model-a@h/2/c2", true),
            ("model-a@h/2/c2#aside", true),
            ("model-b@h/2/c1", false),
            ("held@h/2/c1", true),
        ] {
            assert_eq!(keep_space(&space(name), Some("model-a@h/2/c1"), &have), kept, "fresh space {name}");
            assert_eq!(
                keep_space(&vector(name), Some("model-a@h/2/c1"), &have),
                kept,
                "fresh vector {name}"
            );
        }
        // Existing target already has `model-a@h/2/c1` (upgraded bank) while embedder uses `c2`:
        // keep `c1` and `c1#aside`, drop `c2` and `c2#aside` so `import::finish` reembeds into `c1`.
        let have_c1 = vec!["model-a@h/2/c1".to_string()];
        for (name, kept) in [
            ("model-a@h/2/c1", true),
            ("model-a@h/2/c1#aside", true),
            ("model-a@h/2/c2", false),
            ("model-a@h/2/c2#aside", false),
            ("model-b@h/2/c1", false),
        ] {
            assert_eq!(
                keep_space(&space(name), Some("model-a@h/2/c2"), &have_c1),
                kept,
                "have c1 space {name}"
            );
            assert_eq!(
                keep_space(&vector(name), Some("model-a@h/2/c2"), &have_c1),
                kept,
                "have c1 vector {name}"
            );
        }
        // Existing target already has `model-a@h/2/c2` (new bank) while importing an older `c1`
        // stream: keep `c2` and `c2#aside`, drop `c1` and `c1#aside` so `import::finish` reembeds.
        let have_c2 = vec!["model-a@h/2/c2".to_string()];
        for (name, kept) in [
            ("model-a@h/2/c2", true),
            ("model-a@h/2/c2#aside", true),
            ("model-a@h/2/c1", false),
            ("model-a@h/2/c1#aside", false),
            ("model-b@h/2/c2", false),
        ] {
            assert_eq!(
                keep_space(&space(name), Some("model-a@h/2/c2"), &have_c2),
                kept,
                "have c2 space {name}"
            );
            assert_eq!(
                keep_space(&vector(name), Some("model-a@h/2/c2"), &have_c2),
                kept,
                "have c2 vector {name}"
            );
        }
        // No embedder: nothing reads vectors but the stream's own space, which is adopted.
        assert!(keep_space(&space("any@h/2/c1"), None, &[]));
        assert!(keep_space(&vector("any@h/2/c1"), None, &[]));
        // Everything else always goes through.
        assert!(keep_space(
            &ExportRecord::Session(SessionRec {
                id: "s".into(),
                parent: None,
                label: None,
                model: None,
                thread: Default::default(),
                started_at: 0
            }),
            Some("x"),
            &[]
        ));
    }
}
