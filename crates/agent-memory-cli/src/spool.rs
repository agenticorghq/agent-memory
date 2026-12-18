//! The offline spool (server and CLI §7): writes that could not reach the server are kept on the
//! client's disk and replayed with the client's own credential. Maildir discipline: a record is
//! written to `tmp/`, fsynced, renamed into `new/`, and the directories are fsynced; the record
//! fsync is load-bearing (spike S-7). Records hold no credential. A record the server refuses
//! moves to `rejected/` with the reason and is deleted after seven days.

use std::fs;
use std::io::Write;
use std::path::PathBuf;
use std::time::Duration;

use agent_memory_platform::fs as pfs;
use agent_memory_platform::lock::InstanceLock;
use agent_memory_proto::time::{ms_timestamp, timestamp_ms, MAX_MS, MIN_MS};
use agent_memory_proto::v1;
use prost::Message;
use ring::digest::{self, Context, SHA256};

use crate::env::Env;
use crate::session::{Cred, Session};

pub const MAX_RECORD: usize = 256 * 1024;
pub const MAX_RECORDS: usize = 1000;
pub const MAX_TOTAL: u64 = 64 * 1024 * 1024;
const REJECTED_DAYS_MS: i64 = 7 * 24 * 3600 * 1000;
const REPLAY_WINDOW_MS: i64 = 24 * 3600 * 1000;
pub(crate) const VERSION: u32 = 2;
const SUFFIX: &str = ".amp2";
const LEGACY_SUFFIX: &str = ".amp";

pub(crate) fn supports(method: &str) -> bool {
    let name = method.strip_prefix("agentmemory.v1.AgentMemory/").unwrap_or(method);
    matches!(name, "Remember" | "Reflect" | "Forget")
}

/// Device and admin proofs keep their identity when access tokens are renewed. Injected tokens
/// are bound to their exact bytes since the client has no separate stable credential ID for them.
pub(crate) fn credential_digest(cred: &Cred) -> Option<digest::Digest> {
    let (kind, value): (&[u8], &str) = match cred {
        Cred::Device { device_id, .. } => (b"device\0", device_id),
        Cred::Admin { credential_id, .. } => (b"admin\0", credential_id),
        Cred::Host(token) => (b"host-token\0", token),
        Cred::Anonymous => return None,
    };
    if value.trim().is_empty() {
        return None;
    }
    let mut hash = Context::new(&SHA256);
    hash.update(b"agent-memory spool credential v2\0");
    hash.update(kind);
    hash.update(value.as_bytes());
    Some(hash.finish())
}

/// Read the request metadata while preserving the original encoded input for replay.
#[derive(Message)]
struct Envelope {
    #[prost(message, optional, tag = "1")]
    meta: Option<v1::RequestMeta>,
}

fn request_meta(call: &v1::SpooledCall) -> Option<v1::RequestMeta> {
    Envelope::decode(call.request.as_slice()).ok()?.meta
}

fn receipt_id(call: &v1::SpooledCall) -> String {
    let mut hash = Context::new(&SHA256);
    hash.update(b"agent-memory spool receipt v2\0");
    for part in [
        call.server_id.as_bytes(),
        call.agent.as_bytes(),
        &call.credential_digest,
        call.idempotency_key.as_bytes(),
    ] {
        hash.update(&(part.len() as u64).to_be_bytes());
        hash.update(part);
    }
    hash.finish().as_ref().iter().map(|b| format!("{b:02x}")).collect()
}

#[derive(Debug)]
pub enum SpoolError {
    /// Over a limit: "memory server offline and spool full".
    Full,
    Io(String),
}

pub struct Spool {
    root: PathBuf,
}

/// A record read back from `new/`.
pub struct Record {
    pub id: String,
    pub path: PathBuf,
    pub call: v1::SpooledCall,
}

impl Record {
    pub(crate) fn created_ms(&self) -> Option<i64> {
        let at = self.call.created_at.as_ref()?;
        (MIN_MS / 1000..MAX_MS / 1000).contains(&at.seconds).then_some(())?;
        (0..1_000_000_000).contains(&at.nanos).then_some(())?;
        Some(timestamp_ms(at))
    }

    /// Validate the stored receipt before the current session is allowed to send it.
    pub(crate) fn replay_time(&self, now: i64) -> Result<Duration, &'static str> {
        let call = &self.call;
        if call.version == 1 {
            return Err("legacy spool record has no verified credential binding");
        }
        if call.version != VERSION {
            return Err("spool record format is unsupported");
        }
        if call.agent.trim().is_empty() || call.server_id.trim().is_empty() || call.credential_digest.len() != SHA256.output_len() {
            return Err("spool record has incomplete server, agent or credential binding");
        }
        if call.created_at.is_some_and(|at| at.nanos % 1_000_000 != 0) {
            return Err("spool record has an invalid creation time");
        }
        let age = self
            .created_ms()
            .and_then(|at| now.checked_sub(at))
            .ok_or("spool record has an invalid creation time")?;
        if age < 0 {
            return Err("spool record creation time is in the future");
        }
        if age >= REPLAY_WINDOW_MS {
            return Err("spool record is outside the 24-hour idempotency window");
        }
        if !supports(&call.method) {
            return Err("operation is ineligible for offline replay");
        }
        let meta = request_meta(call).ok_or("spool record has no valid request metadata")?;
        if meta.dry_run || meta.agent != call.agent || meta.idempotency_key != call.idempotency_key || !valid_key(&meta.idempotency_key) {
            return Err("spool request does not match the stored agent or idempotency key");
        }
        Ok(Duration::from_millis((REPLAY_WINDOW_MS - age) as u64))
    }

    pub(crate) fn check_scope(&self, s: &Session, digest: Option<&digest::Digest>) -> Result<(), &'static str> {
        if self.call.server_id != s.server_id {
            return Err("queued server differs from the selected server");
        }
        if self.call.agent != s.agent_id {
            return Err("queued agent differs from the selected agent");
        }
        if !digest.is_some_and(|d| d.as_ref() == self.call.credential_digest.as_slice()) {
            return Err("queued credential differs from the selected credential");
        }
        Ok(())
    }
}

pub(crate) fn valid_key(key: &str) -> bool {
    !key.trim().is_empty() && key.len() <= 128
}

fn record_id(name: &str) -> Option<&str> {
    name.strip_suffix(SUFFIX).or_else(|| name.strip_suffix(LEGACY_SUFFIX))
}

impl Spool {
    pub fn open(env: &Env) -> Spool {
        Spool {
            root: env.state_dir.join("spool"),
        }
    }

    fn dir(&self, name: &str) -> PathBuf {
        self.root.join(name)
    }

    fn ensure(&self) -> Result<(), SpoolError> {
        for d in ["", "tmp", "new", "rejected"] {
            pfs::ensure_private_dir(&self.root.join(d)).map_err(|e| SpoolError::Io(format!("{}: {e}", self.root.join(d).display())))?;
        }
        Ok(())
    }

    /// The number of records waiting and their bytes.
    pub fn usage(&self) -> (usize, u64) {
        let Ok(entries) = fs::read_dir(self.dir("new")) else {
            return (0, 0);
        };
        entries
            .flatten()
            .filter(|e| !e.file_name().to_string_lossy().starts_with('.'))
            .fold((0, 0u64), |(n, b), e| {
                (n + 1, b.saturating_add(e.metadata().map(|m| m.len()).unwrap_or(0)))
            })
    }

    /// Stores a record durably and returns its local receipt ID.
    pub fn add(&self, mut call: v1::SpooledCall, env: &Env) -> Result<String, SpoolError> {
        self.ensure()?;
        let _guard = InstanceLock::acquire(&self.dir("add.lock"))
            .map_err(|_| SpoolError::Io("the spool is busy; retry with the same idempotency key".into()))?;
        let now = env.now_ms();
        let id = if call.idempotency_key.is_empty() {
            // Use the original wire key when present. A local file ID never supplies a wire key.
            if let Some(meta) = request_meta(&call) {
                call.idempotency_key = meta.idempotency_key;
            }
            crate::util::ulid(now)
        } else {
            receipt_id(&call)
        };
        call.version = VERSION;
        call.created_at.get_or_insert_with(|| ms_timestamp(now));
        let bytes = call.encode_to_vec();
        if bytes.len() > MAX_RECORD {
            return Err(SpoolError::Full);
        }
        let new = self.dir("new").join(format!("{id}{SUFFIX}"));
        let io = |e: std::io::Error| SpoolError::Io(e.to_string());
        match fs::symlink_metadata(&new) {
            Ok(_) => {
                let old = pfs::read_private(&new, MAX_RECORD as u64)
                    .ok()
                    .and_then(|bytes| v1::SpooledCall::decode(bytes.as_slice()).ok());
                if old.is_some_and(|old| {
                    v1::SpooledCall {
                        created_at: call.created_at,
                        ..old
                    } == call
                }) {
                    pfs::fsync_dir(&self.dir("new")).map_err(io)?;
                    pfs::fsync_dir(&self.dir("tmp")).map_err(io)?;
                    return Ok(id);
                }
                return Err(SpoolError::Io(
                    "a different write is already pending with this idempotency key".into(),
                ));
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(io(e)),
        }
        let (n, total) = self.usage();
        if n >= MAX_RECORDS || total.saturating_add(bytes.len() as u64) > MAX_TOTAL {
            return Err(SpoolError::Full);
        }
        let tmp = self.dir("tmp").join(format!("{}{SUFFIX}", crate::util::ulid(now)));
        let mut f = pfs::create_new_private(&tmp).map_err(io)?;
        let result = (|| {
            f.write_all(&bytes)?;
            f.sync_all()?;
            drop(f);
            fs::rename(&tmp, &new)?;
            pfs::fsync_dir(&self.dir("new"))?;
            pfs::fsync_dir(&self.dir("tmp"))
        })();
        if result.is_err() {
            let _ = fs::remove_file(&tmp);
        }
        result.map_err(io)?;
        Ok(id)
    }

    pub(crate) fn lock_replay(&self) -> Option<InstanceLock> {
        pfs::check_private_dir(&self.root).ok()?;
        InstanceLock::acquire(&self.dir("replay.lock")).ok()
    }

    /// The records, oldest first. A file that is not a regular `0600` file of ours (a symlink, a
    /// foreign owner, a wide mode) or that does not decode is moved to `rejected/`, never read.
    pub fn list(&self) -> Vec<Record> {
        if pfs::check_private_dir(&self.root).is_err() || pfs::check_private_dir(&self.dir("new")).is_err() {
            return vec![];
        }
        let Ok(entries) = fs::read_dir(self.dir("new")) else {
            return vec![];
        };
        let mut names: Vec<String> = entries
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| !n.starts_with('.') && record_id(n).is_some())
            .collect();
        names.sort();
        let mut out = Vec::new();
        for name in names {
            let path = self.dir("new").join(&name);
            let id = record_id(&name).unwrap_or_default().to_string();
            match pfs::read_private(&path, (MAX_RECORD + 4096) as u64) {
                Ok(bytes) => match v1::SpooledCall::decode(bytes.as_slice()) {
                    Ok(call) => out.push(Record { id, path, call }),
                    _ => {
                        self.reject_path(&path, &name, "the record does not decode");
                    }
                },
                Err(pfs::FsError::Io(e)) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => {
                    self.reject_path(&path, &name, &format!("unsafe record: {e}"));
                }
            }
        }
        out.sort_unstable_by(|a, b| a.created_ms().cmp(&b.created_ms()).then_with(|| a.id.cmp(&b.id)));
        out
    }

    fn reject_path(&self, path: &std::path::Path, name: &str, reason: &str) -> bool {
        if self.ensure().is_err() {
            return false;
        }
        let dest = self.dir("rejected").join(name);
        // A symlink moves as a link (renaming never follows it); nothing reads through it.
        if fs::rename(path, &dest).is_err() {
            return false;
        }
        let _ = pfs::write_private_atomic(
            &self.dir("rejected").join(format!("{name}.reason")),
            format!("{reason}\n").as_bytes(),
            true,
        );
        let _ = pfs::fsync_dir(&self.dir("rejected"));
        let _ = pfs::fsync_dir(&self.dir("new"));
        true
    }

    /// The server applied the record (or answered with its stored response): delete it.
    pub fn remove(&self, r: &Record) -> bool {
        fs::remove_file(&r.path).is_ok() && pfs::fsync_dir(&self.dir("new")).is_ok()
    }

    /// The server refused the record for good: keep it in `rejected/` with the reason.
    pub fn reject(&self, r: &Record, reason: &str) -> bool {
        r.path
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|name| self.reject_path(&r.path, name, reason))
    }

    /// Deletes rejected records older than seven days.
    pub fn sweep_rejected(&self, now_ms: i64) {
        if pfs::check_private_dir(&self.root).is_err() || pfs::check_private_dir(&self.dir("rejected")).is_err() {
            return;
        }
        let Ok(entries) = fs::read_dir(self.dir("rejected")) else { return };
        for e in entries.flatten() {
            let old = e
                .metadata()
                .and_then(|m| m.modified())
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .is_some_and(|d| now_ms.saturating_sub(d.as_millis() as i64) > REJECTED_DAYS_MS);
            if old {
                let _ = fs::remove_file(e.path());
            }
        }
    }

    pub fn rejected_count(&self) -> usize {
        fs::read_dir(self.dir("rejected"))
            .map(|d| {
                d.flatten()
                    .filter(|e| record_id(&e.file_name().to_string_lossy()).is_some())
                    .count()
            })
            .unwrap_or(0)
    }
}
