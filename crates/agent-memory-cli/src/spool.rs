//! The offline spool (server and CLI §7): writes that could not reach the server are kept on the
//! client's disk and replayed with the client's own credential. Maildir discipline: a record is
//! written to `tmp/`, fsynced, renamed into `new/`, and the directories are fsynced; the record
//! fsync is load-bearing (spike S-7). Records hold no credential. A record the server refuses
//! moves to `rejected/` with the reason and is deleted after seven days.

use std::fs;
use std::io::Write;
use std::path::PathBuf;

use agent_memory_platform::fs as pfs;
use agent_memory_proto::time::ms_timestamp;
use agent_memory_proto::v1;
use prost::Message;

use crate::env::Env;

pub const MAX_RECORD: usize = 256 * 1024;
pub const MAX_RECORDS: usize = 1000;
pub const MAX_TOTAL: u64 = 64 * 1024 * 1024;
const REJECTED_DAYS_MS: i64 = 7 * 24 * 3600 * 1000;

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
            .fold((0, 0), |(n, b), e| (n + 1, b + e.metadata().map(|m| m.len()).unwrap_or(0)))
    }

    /// Stores a record durably; returns its id (also its idempotency key).
    pub fn add(&self, mut call: v1::SpooledCall, env: &Env) -> Result<String, SpoolError> {
        self.ensure()?;
        let id = if call.idempotency_key.is_empty() {
            crate::util::ulid(env.now_ms())
        } else {
            call.idempotency_key.clone()
        };
        call.idempotency_key = id.clone();
        call.version = 1;
        call.created_at = Some(ms_timestamp(env.now_ms()));
        let bytes = call.encode_to_vec();
        let (n, total) = self.usage();
        if bytes.len() > MAX_RECORD || n >= MAX_RECORDS || total + bytes.len() as u64 > MAX_TOTAL {
            return Err(SpoolError::Full);
        }
        let name = format!("{id}.amp");
        let (tmp, new) = (self.dir("tmp").join(&name), self.dir("new").join(&name));
        let io = |e: std::io::Error| SpoolError::Io(e.to_string());
        let mut f = pfs::create_new_private(&tmp).map_err(io)?;
        f.write_all(&bytes).map_err(io)?;
        f.sync_all().map_err(io)?;
        drop(f);
        fs::rename(&tmp, &new).map_err(io)?;
        pfs::fsync_dir(&self.dir("new")).map_err(io)?;
        pfs::fsync_dir(&self.dir("tmp")).map_err(io)?;
        Ok(id)
    }

    /// The records, oldest first. A file that is not a regular `0600` file of ours (a symlink, a
    /// foreign owner, a wide mode) or that does not decode is moved to `rejected/`, never read.
    pub fn list(&self) -> Vec<Record> {
        let Ok(entries) = fs::read_dir(self.dir("new")) else {
            return vec![];
        };
        let mut names: Vec<String> = entries
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| !n.starts_with('.') && n.ends_with(".amp"))
            .collect();
        names.sort();
        let mut out = Vec::new();
        for name in names {
            let path = self.dir("new").join(&name);
            let id = name.trim_end_matches(".amp").to_string();
            match pfs::read_private(&path, (MAX_RECORD + 4096) as u64) {
                Ok(bytes) => match v1::SpooledCall::decode(bytes.as_slice()) {
                    Ok(call) if call.version == 1 => out.push(Record { id, path, call }),
                    _ => self.reject_path(&path, &name, "the record does not decode"),
                },
                Err(e) => self.reject_path(&path, &name, &format!("unsafe record: {e}")),
            }
        }
        out
    }

    fn reject_path(&self, path: &std::path::Path, name: &str, reason: &str) {
        if self.ensure().is_err() {
            return;
        }
        let dest = self.dir("rejected").join(name);
        // A symlink moves as a link (renaming never follows it); nothing reads through it.
        if fs::rename(path, &dest).is_ok() {
            let _ = fs::write(self.dir("rejected").join(format!("{name}.reason")), format!("{reason}\n"));
        }
    }

    /// The server applied the record (or answered with its stored response): delete it.
    pub fn remove(&self, r: &Record) {
        let _ = fs::remove_file(&r.path);
        let _ = pfs::fsync_dir(&self.dir("new"));
    }

    /// The server refused the record for good: keep it in `rejected/` with the reason.
    pub fn reject(&self, r: &Record, reason: &str) {
        let name = format!("{}.amp", r.id);
        self.reject_path(&r.path, &name, reason);
    }

    /// Deletes rejected records older than seven days.
    pub fn sweep_rejected(&self, now_ms: i64) {
        let Ok(entries) = fs::read_dir(self.dir("rejected")) else { return };
        for e in entries.flatten() {
            let old = e
                .metadata()
                .and_then(|m| m.modified())
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .is_some_and(|d| now_ms - (d.as_millis() as i64) > REJECTED_DAYS_MS);
            if old {
                let _ = fs::remove_file(e.path());
            }
        }
    }

    pub fn rejected_count(&self) -> usize {
        fs::read_dir(self.dir("rejected"))
            .map(|d| d.flatten().filter(|e| e.file_name().to_string_lossy().ends_with(".amp")).count())
            .unwrap_or(0)
    }
}
