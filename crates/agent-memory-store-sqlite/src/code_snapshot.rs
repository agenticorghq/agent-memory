//! Code snapshots (storage §10.3, round 45): a contiguous copy of a space's `memory_codes` beside
//! the store file, so a cold open reads one sequential file instead of the table's pages, which
//! lie scattered through the store among the rows written with them (1M codes: 0.98 s cold from
//! the table, 0.09 s from one contiguous file).
//!
//! The file is a cache: the table stays the authority. Each file holds the codes as of a
//! `memory_codes_log` sequence number `S`, recorded with the file's hash in `store_meta`
//! (`codes_snapshot:<space>` = `S:<hash>`) by the same transaction that prunes the log up to `S`.
//! A reader uses the file only when its `S` and hash are the ones its own snapshot of `store_meta`
//! holds and its content matches the hash; it then applies what changed since: the rows logged
//! after `S` (flag updates and deletions, read again from the table) and the rows above the file's
//! highest `rid` (new codes: a `rid` is never reused below the highest one unless that one was
//! deleted, which the log shows). Anything else (no file, another `S` or hash, a damaged file, a
//! long log, a deleted top row) is a full scan of the table.
//!
//! Files are written when the store closes or checkpoints, for spaces of at least
//! [`SNAPSHOT_MIN`] codes, once a code they hold was deleted or the changes pass [`refresh_after`], and removed with the content they copy (`secure_cleanup`, purge). Only
//! spaces with a file log their changes.

use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};

use agent_memory_core::storage::*;
use rusqlite::{params, Connection, OptionalExtension};

use crate::rows::err;

/// Spaces with fewer codes are read from the table (a small table reads fast cold).
pub const SNAPSHOT_MIN: u64 = 50_000;

const MAGIC: &[u8; 8] = b"AMCODES\x01";
/// magic, space, log sequence, rows, code length.
const HEADER: usize = 8 + 8 + 8 + 8 + 4;

fn meta_key(space: SpaceId) -> String {
    format!("codes_snapshot:{space}")
}

/// The snapshot file of `space` beside the store file at `db`.
pub fn path_of(db: &Path, space: SpaceId) -> PathBuf {
    db.with_file_name(format!("codes-{space}.snap"))
}

fn db_path(c: &Connection) -> Option<PathBuf> {
    c.path().filter(|p| !p.is_empty()).map(PathBuf::from)
}

/// Removes every snapshot file beside the store (their content goes with the store's).
pub fn remove_all(c: &Connection) {
    let Some(db) = db_path(c) else { return };
    let Some(dir) = db.parent() else { return };
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let name = e.file_name().to_string_lossy().to_string();
        if name.starts_with("codes-") && (name.ends_with(".snap") || name.ends_with(".snap.tmp")) {
            let _ = std::fs::remove_file(e.path());
        }
    }
}

/// Removes one space's file and what is noted about it.
pub fn remove(c: &Connection, space: SpaceId) -> Result<(), StoreError> {
    let e = |x| err("code snapshot", x);
    if let Some(db) = db_path(c) {
        let _ = std::fs::remove_file(path_of(&db, space));
    }
    c.execute("DELETE FROM store_meta WHERE key = ?", [meta_key(space)]).map_err(e)?;
    c.execute("DELETE FROM memory_codes_log WHERE space_id = ?", [space]).map_err(e)?;
    Ok(())
}

/// Writes the snapshot of every large space whose file is missing, foreign or out of date (on the
/// writer connection, between batches: the store is quiet), then prunes the log. A file is out of
/// date once a code it holds was deleted (a forgotten memory's code leaves the file at the next
/// close) or the changes since it pass [`refresh_after`]; small spaces keep no file and no log.
pub fn write_all(c: &Connection) -> Result<(), StoreError> {
    let e = |x| err("code snapshot", x);
    let Some(db) = db_path(c) else { return Ok(()) };
    let spaces: Vec<i64> = {
        let mut st = c.prepare("SELECT id FROM embedding_spaces WHERE state <> 'retiring'").map_err(e)?;
        let it = st.query_map([], |r| r.get(0)).map_err(e)?;
        it.collect::<rusqlite::Result<_>>().map_err(e)?
    };
    for space in spaces {
        let file = path_of(&db, space);
        let recorded = recorded(c, space)?;
        let current = match (&recorded, peek(&file, space)) {
            (Some((seq, hash)), Some(h)) if h.seq == *seq && h.hash == *hash => Some(h),
            _ => None,
        };
        if let Some(h) = current {
            let logged: i64 = c
                .query_row("SELECT count(*) FROM memory_codes_log WHERE space_id = ?", [space], |r| r.get(0))
                .map_err(e)?;
            let gone: i64 = c
                .query_row(
                    "SELECT count(*) FROM memory_codes_log l WHERE l.space_id = ?1
                     AND NOT EXISTS (SELECT 1 FROM memory_codes m WHERE m.space_id = ?1 AND m.rid = l.rid)",
                    [space],
                    |r| r.get(0),
                )
                .map_err(e)?;
            let limit = refresh_after(h.rows);
            let above: i64 = c
                .query_row(
                    "SELECT count(*) FROM (SELECT 1 FROM memory_codes WHERE space_id = ?1 AND rid > ?2 LIMIT ?3)",
                    params![space, h.top, limit as i64],
                    |r| r.get(0),
                )
                .map_err(e)?;
            if gone == 0 && ((logged + above) as u64) < limit {
                continue;
            }
        }
        // Bounded count: a large space reads at most SNAPSHOT_MIN index entries here.
        let some: i64 = c
            .query_row(
                "SELECT count(*) FROM (SELECT 1 FROM memory_codes WHERE space_id = ?1 LIMIT ?2)",
                params![space, SNAPSHOT_MIN as i64],
                |r| r.get(0),
            )
            .map_err(e)?;
        if (some as u64) < SNAPSHOT_MIN {
            if recorded.is_some() || file.exists() {
                remove(c, space)?;
            }
            continue;
        }
        let seq: i64 = c
            .query_row("SELECT coalesce(max(seq), 0) FROM memory_codes_log", [], |r| r.get(0))
            .map_err(e)?;
        let hash = write_file(c, &file, space, seq)?;
        c.execute_batch("BEGIN IMMEDIATE").map_err(e)?;
        let done = c
            .execute(
                "INSERT INTO store_meta(key, value) VALUES (?1, ?2)
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                params![meta_key(space), format!("{seq}:{hash}")],
            )
            .and_then(|_| c.execute("DELETE FROM memory_codes_log WHERE space_id = ? AND seq <= ?", params![space, seq]));
        match done {
            Ok(_) => c.execute_batch("COMMIT").map_err(e)?,
            Err(x) => {
                let _ = c.execute_batch("ROLLBACK");
                return Err(e(x));
            }
        }
    }
    Ok(())
}

/// Changes since a file of `rows` codes (logged rows plus rows above its top) after which a close
/// rewrites it: 2 % of the rows, at least 1,000. One flag change does not rewrite 60 MB.
pub fn refresh_after(rows: u64) -> u64 {
    (rows / 50).max(1_000)
}

/// Changes after which a load reads the table instead of the file: a quarter of the rows, at
/// least [`SNAPSHOT_MIN`].
fn load_limit(rows: u64) -> u64 {
    (rows / 4).max(SNAPSHOT_MIN)
}

/// A snapshot file's header, top `rid` and hash, read without reading the rows.
struct Head {
    seq: i64,
    rows: u64,
    top: i64,
    hash: String,
}

fn peek(file: &Path, space: SpaceId) -> Option<Head> {
    use std::io::{Read, Seek, SeekFrom};
    let mut f = std::fs::File::open(file).ok()?;
    let len = f.metadata().ok()?.len();
    let mut h = [0u8; HEADER];
    f.read_exact(&mut h).ok()?;
    let i64_at = |o: usize| h[o..o + 8].try_into().ok().map(i64::from_le_bytes);
    if &h[..8] != MAGIC || i64_at(8)? != space {
        return None;
    }
    let rows = u64::from_le_bytes(h[24..32].try_into().ok()?);
    let stride = 9 + u32::from_le_bytes(h[32..36].try_into().ok()?) as u64;
    if HEADER as u64 + rows.checked_mul(stride)? + 32 != len {
        return None;
    }
    let top = if rows == 0 {
        i64::MIN
    } else {
        f.seek(SeekFrom::Start(HEADER as u64 + (rows - 1) * stride)).ok()?;
        let mut r = [0u8; 8];
        f.read_exact(&mut r).ok()?;
        i64::from_le_bytes(r)
    };
    f.seek(SeekFrom::Start(len - 32)).ok()?;
    let mut hash = [0u8; 32];
    f.read_exact(&mut hash).ok()?;
    Some(Head {
        seq: i64_at(16)?,
        rows,
        top,
        hash: blake3::Hash::from_bytes(hash).to_hex().to_string(),
    })
}

/// Whether `space`'s snapshot file serves a read of the store file at `db` now (a connection of
/// its own): for benches and tests.
pub fn serves(db: &Path, space: SpaceId) -> Result<bool, StoreError> {
    let e = |x| err("code snapshot", x);
    let c = Connection::open_with_flags(db, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY).map_err(e)?;
    c.execute_batch("BEGIN").map_err(e)?;
    load(&c, space, &mut |_, _, _| {})
}

/// The sequence number and file hash (hex) recorded for `space`'s snapshot: the hash ties the
/// record to one file, so a file left beside another store's file is never taken for its own.
fn recorded(c: &Connection, space: SpaceId) -> Result<Option<(i64, String)>, StoreError> {
    let v: Option<String> = c
        .query_row("SELECT value FROM store_meta WHERE key = ?", [meta_key(space)], |r| r.get(0))
        .optional()
        .map_err(|x| err("code snapshot", x))?;
    Ok(v.and_then(|s| {
        let (seq, hash) = s.split_once(':')?;
        Some((seq.parse().ok()?, hash.to_string()))
    }))
}

/// Writes `space`'s codes as of log sequence `seq` to `file` (a temporary file, synced, renamed);
/// returns the file's hash (hex).
fn write_file(c: &Connection, file: &Path, space: SpaceId, seq: i64) -> Result<String, StoreError> {
    let e = |x| err("code snapshot", x);
    let mut body: Vec<u8> = Vec::new();
    let mut rows = 0u64;
    let mut code_len: Option<usize> = None;
    {
        let mut st = c
            .prepare("SELECT rid, code, flags FROM memory_codes WHERE space_id = ? ORDER BY rid")
            .map_err(e)?;
        let mut it = st.query([space]).map_err(e)?;
        while let Some(r) = it.next().map_err(e)? {
            let rid: i64 = r.get(0).map_err(e)?;
            let code = r.get_ref(1).map_err(e)?.as_blob().map_err(|x| e(x.into()))?;
            let flags: i64 = r.get(2).map_err(e)?;
            if *code_len.get_or_insert(code.len()) != code.len() {
                return Err(StoreError::new(StoreErrorKind::Integrity, "codes of unequal length"));
            }
            body.extend_from_slice(&rid.to_le_bytes());
            body.push(flags as u8);
            body.extend_from_slice(code);
            rows += 1;
        }
    }
    let mut out = Vec::with_capacity(HEADER + body.len() + 32);
    out.extend_from_slice(MAGIC);
    out.extend_from_slice(&space.to_le_bytes());
    out.extend_from_slice(&seq.to_le_bytes());
    out.extend_from_slice(&rows.to_le_bytes());
    out.extend_from_slice(&(code_len.unwrap_or(0) as u32).to_le_bytes());
    out.extend_from_slice(&body);
    let hash = blake3::hash(&out);
    out.extend_from_slice(hash.as_bytes());
    let tmp = file.with_extension("snap.tmp");
    let io = |x: std::io::Error| StoreError::new(StoreErrorKind::Io, format!("code snapshot: {x}"));
    let mut f = std::fs::File::create(&tmp).map_err(io)?;
    f.write_all(&out).map_err(io)?;
    f.sync_all().map_err(io)?;
    std::fs::rename(&tmp, file).map_err(io)?;
    Ok(hash.to_hex().to_string())
}

/// A parsed snapshot file: its sequence number, code length, and rows (`rid`, flags, code offset).
struct Parsed {
    seq: i64,
    hash: String,
    code_len: usize,
    bytes: Vec<u8>,
    rows: usize,
}

fn parse(bytes: Vec<u8>, space: SpaceId) -> Option<Parsed> {
    if bytes.len() < HEADER + 32 || &bytes[..8] != MAGIC {
        return None;
    }
    let (body, hash) = bytes.split_at(bytes.len() - 32);
    if blake3::hash(body).as_bytes() != hash {
        return None;
    }
    let i64_at = |o: usize| i64::from_le_bytes(bytes[o..o + 8].try_into().unwrap_or_default());
    if i64_at(8) != space {
        return None;
    }
    let seq = i64_at(16);
    let hash = blake3::Hash::from_bytes(hash.try_into().ok()?).to_hex().to_string();
    let rows = u64::from_le_bytes(bytes[24..32].try_into().ok()?) as usize;
    let code_len = u32::from_le_bytes(bytes[32..36].try_into().ok()?) as usize;
    if HEADER + rows.checked_mul(9 + code_len)? + 32 != bytes.len() {
        return None;
    }
    Some(Parsed {
        seq,
        hash,
        code_len,
        bytes,
        rows,
    })
}

/// Serves `space`'s codes to `f` in `rid` order from its snapshot file and the changes since, in
/// the reader's snapshot `c`; `false` (nothing served) when the file cannot be used.
pub fn load(c: &Connection, space: SpaceId, f: &mut dyn FnMut(VecRid, &[u8], u8)) -> Result<bool, StoreError> {
    let e = |x| err("code snapshot", x);
    let Some(db) = db_path(c) else { return Ok(false) };
    let Some((seq, hash)) = recorded(c, space)? else {
        return Ok(false);
    };
    let Ok(bytes) = std::fs::read(path_of(&db, space)) else {
        return Ok(false);
    };
    let Some(p) = parse(bytes, space) else { return Ok(false) };
    if p.seq != seq || p.hash != hash {
        return Ok(false);
    }
    let stride = 9 + p.code_len;
    let row = |i: usize| {
        let o = HEADER + i * stride;
        let rid = i64::from_le_bytes(p.bytes[o..o + 8].try_into().unwrap_or_default());
        (rid, p.bytes[o + 8], &p.bytes[o + 9..o + stride])
    };
    let top = if p.rows == 0 { i64::MIN } else { row(p.rows - 1).0 };
    // What changed since: logged rows (read again: present or gone) and rows above the file's top.
    let mut changed: BTreeMap<i64, Option<(u8, Vec<u8>)>> = BTreeMap::new();
    {
        let mut st = c
            .prepare_cached("SELECT DISTINCT rid FROM memory_codes_log WHERE space_id = ? AND seq > ?")
            .map_err(e)?;
        let logged: Vec<i64> = st
            .query_map(params![space, p.seq], |r| r.get(0))
            .map_err(e)?
            .collect::<rusqlite::Result<_>>()
            .map_err(e)?;
        // A logged top row may have been deleted and its rid reused below the top: scan the table.
        let limit = load_limit(p.rows as u64);
        if logged.len() as u64 > limit || logged.contains(&top) {
            return Ok(false);
        }
        let mut one = c
            .prepare_cached("SELECT flags, code FROM memory_codes WHERE space_id = ? AND rid = ?")
            .map_err(e)?;
        for rid in logged {
            let now = one
                .query_row(params![space, rid], |r| Ok((r.get::<_, i64>(0)? as u8, r.get::<_, Vec<u8>>(1)?)))
                .optional()
                .map_err(e)?;
            changed.insert(rid, now);
        }
        let mut above = c
            .prepare_cached("SELECT rid, flags, code FROM memory_codes WHERE space_id = ? AND rid > ? ORDER BY rid LIMIT ?")
            .map_err(e)?;
        let it = above
            .query_map(params![space, top, (limit + 1) as i64], |r| {
                Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)? as u8, r.get::<_, Vec<u8>>(2)?))
            })
            .map_err(e)?;
        for x in it {
            let (rid, flags, code) = x.map_err(e)?;
            changed.insert(rid, Some((flags, code)));
        }
        if changed.len() as u64 > limit {
            return Ok(false);
        }
    }
    // Merge in `rid` order.
    let mut pending = changed.into_iter().peekable();
    for i in 0..p.rows {
        let (rid, flags, code) = row(i);
        while let Some((r, _)) = pending.peek() {
            if *r >= rid {
                break;
            }
            if let Some((r, Some((fl, cd)))) = pending.next() {
                f(VecRid(r as u64), &cd, fl);
            }
        }
        match pending.peek() {
            Some((r, _)) if *r == rid => {
                if let Some((_, Some((fl, cd)))) = pending.next() {
                    f(VecRid(rid as u64), &cd, fl);
                }
            }
            _ => f(VecRid(rid as u64), code, flags),
        }
    }
    for (r, now) in pending {
        if let Some((fl, cd)) = now {
            f(VecRid(r as u64), &cd, fl);
        }
    }
    Ok(true)
}
