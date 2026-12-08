//! `agent export` (P1a A11, interfaces §8.16, storage §14): the stream `agent-memory-export/1` as
//! `ExportChunk` events, in the record order of the core's page writer, with the footer hash. The
//! store is read page by page (a new read snapshot per page), so a large agent never holds one long
//! read transaction and its writes go on meanwhile.

use std::collections::BTreeMap;

use agent_memory_core::model::export::*;
use agent_memory_core::storage::{RecordSink, StoreError, StoreErrorKind};
use agent_memory_core::ApiError;
use agent_memory_proto::v1::*;
use prost::Message;
use std::result::Result;

use crate::export_json::encode;
use crate::gateway::{Gateway, Who};
use crate::ops::{decode, Done};

/// Bytes per `ExportChunk` event.
const CHUNK: usize = 256 * 1024;
/// Records per read page.
const PAGE: u32 = 2_000;

/// The agent ids the CLI takes: `[A-Za-z0-9_-]`, 1 to 128 bytes (the server also takes any other
/// id `agent create` accepted, so this only refuses the empty and the oversized).
pub(crate) fn check_agent(id: &str) -> Result<(), ApiError> {
    if id.is_empty() || id.len() > 128 {
        return Err(ApiError::invalid("agent_id", "an agent id is 1 to 128 bytes"));
    }
    if id.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err(ApiError::invalid("agent_id", "an agent id has no whitespace or control characters"));
    }
    Ok(())
}

/// Lines out: hashed, counted and cut into chunks.
struct Lines<'a> {
    buf: Vec<u8>,
    hasher: blake3::Hasher,
    counts: BTreeMap<String, u64>,
    emit: &'a mut dyn FnMut(Vec<u8>) -> bool,
    open: bool,
}

impl Lines<'_> {
    fn flush(&mut self, last: bool) {
        if !self.open {
            return;
        }
        let chunk = ExportChunk {
            data: std::mem::take(&mut self.buf),
            last,
        };
        self.open = (self.emit)(chunk.encode_to_vec());
    }

    fn line(&mut self, r: &ExportRecord) -> Result<(), StoreError> {
        let mut s = encode(r);
        s.push('\n');
        if !matches!(r, ExportRecord::Footer(_)) {
            self.hasher.update(s.as_bytes());
            if !matches!(r, ExportRecord::Header(_)) {
                *self.counts.entry(r.type_name().to_string()).or_default() += 1;
            }
        }
        self.buf.extend_from_slice(s.as_bytes());
        if self.buf.len() >= CHUNK {
            self.flush(false);
        }
        if self.open {
            Ok(())
        } else {
            Err(StoreError::new(StoreErrorKind::Io, "the export was cancelled"))
        }
    }
}

impl RecordSink for Lines<'_> {
    fn record(&mut self, r: ExportRecord) -> Result<(), StoreError> {
        self.line(&r)
    }
}

/// Streams the agent's export through `emit` (which answers whether to go on) and returns the
/// call's own result. An archived or detached agent answers `not_found`.
pub fn export(gw: &Gateway, who: &Who, input: &[u8], emit: &mut dyn FnMut(Vec<u8>) -> bool) -> Result<Done, ApiError> {
    let inp: AgentExportInput = decode(input)?;
    check_agent(&inp.agent_id)?;
    if inp.since.is_some() {
        return Err(ApiError::unsupported("incremental export (since) is not available yet").field("since"));
    }
    let (rec, store) = gw
        .engine
        .store_manager()
        .active(&inp.agent_id)?
        .ok_or_else(|| ApiError::not_found("no such agent").field("agent_id"))?;
    let backend = gw.engine.store_manager().backend().capabilities().name;
    let header = Header {
        exported_at: gw.engine.now(),
        engine: gw.info.name.clone(),
        backend,
        schema_version: store.schema_version()?,
        store_id: rec.id.clone(),
        agent_id: rec.agent.clone(),
        display_name: rec.display_name.clone(),
        includes: Includes {
            episodes: inp.episodes,
            vectors: inp.vectors,
            events: false,
        },
    };
    let mut lines = Lines {
        buf: Vec::new(),
        hasher: blake3::Hasher::new(),
        counts: BTreeMap::new(),
        emit,
        open: true,
    };
    let cancelled = || ApiError::new(ErrorCode::Cancelled, "the export was cancelled");
    lines.line(&ExportRecord::Header(header)).map_err(|_| cancelled())?;
    let mut cursor = ExportCursor::default();
    loop {
        // One short snapshot per page.
        let txn = store.read()?;
        let opts = ExportOpts {
            episodes: inp.episodes,
            vectors: inp.vectors,
            cursor,
            max_records: PAGE,
        };
        let stats = match txn.export(&opts, &mut lines) {
            Ok(s) => s,
            Err(_) if !lines.open => return Err(cancelled()),
            Err(e) => return Err(e.into()),
        };
        drop(txn);
        match stats.next {
            Some(c) => cursor = c,
            None => break,
        }
    }
    let footer = Footer {
        counts: std::mem::take(&mut lines.counts),
        blake3: lines.hasher.finalize().to_hex().to_string(),
    };
    let total: u64 = footer.counts.values().sum();
    lines.line(&ExportRecord::Footer(footer)).map_err(|_| cancelled())?;
    lines.flush(true);
    gw.auth.audit("agent_exported", &who.caller.credential, &inp.agent_id);
    Ok(Done {
        data: Vec::new(),
        text: format!("ok exported {} ({total} records)\n", inp.agent_id),
    })
}
