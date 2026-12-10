//! C4 on the memory backend: sources as `kv` entries (`src:<rid>` holds the row, `srcuri:<uri>`
//! its rid, `srcseq` the last rid), the stand-in for the embedded schema's `sources` table.

use agent_memory_core::ports::Uuid;
use agent_memory_core::storage::*;

use crate::state::State;
use crate::txn::Txn;

fn key(rid: SourceRid) -> String {
    format!("src:{:020}", rid.0)
}

fn opt(s: &Option<String>) -> String {
    s.as_ref().map_or_else(|| "\u{1}".to_string(), Clone::clone)
}

fn unopt(s: &str) -> Option<String> {
    (s != "\u{1}").then(|| s.to_string())
}

fn encode(s: &Source) -> String {
    [
        s.id.hyphenated(),
        s.r#ref.clone(),
        s.node.0.to_string(),
        s.uri.clone(),
        s.kind.word().to_string(),
        opt(&s.version),
        s.content_hash.clone(),
        (s.authority as u8).to_string(),
        s.rule_policy.to_string(),
        opt(&s.asserted_by),
        s.state.to_string(),
        s.reads.to_string(),
        s.first_read_at.to_string(),
        s.last_read_at.to_string(),
    ]
    .join("\t")
}

fn decode(rid: SourceRid, v: &str) -> Option<Source> {
    let p: Vec<&str> = v.split('\t').collect();
    if p.len() != 14 {
        return None;
    }
    Some(Source {
        rid,
        id: Uuid::parse(p[0])?,
        r#ref: p[1].to_string(),
        node: NodeRid(p[2].parse().ok()?),
        uri: p[3].to_string(),
        kind: SourceKind::from_word(p[4])?,
        version: unopt(p[5]),
        content_hash: p[6].to_string(),
        authority: match p[7] {
            "2" => SourceAuthority::Admin,
            "1" => SourceAuthority::System,
            _ => SourceAuthority::None,
        },
        rule_policy: p[8].parse().ok()?,
        asserted_by: unopt(p[9]),
        state: p[10].parse().ok()?,
        reads: p[11].parse().ok()?,
        first_read_at: p[12].parse().ok()?,
        last_read_at: p[13].parse().ok()?,
    })
}

pub fn by_rids(st: &State, rids: &[SourceRid]) -> Vec<Source> {
    let mut sorted = rids.to_vec();
    sorted.sort();
    sorted.dedup();
    sorted
        .into_iter()
        .filter_map(|r| st.kv.get(&key(r)).and_then(|v| decode(r, v)))
        .collect()
}

pub fn by_uri(st: &State, uri: &str) -> Option<Source> {
    let rid = SourceRid(st.kv.get(&format!("srcuri:{uri}"))?.parse().ok()?);
    by_rids(st, &[rid]).pop()
}

pub fn by_ref(st: &State, short: &str) -> Vec<Source> {
    st.kv
        .range("src:".to_string().."src;".to_string())
        .filter_map(|(k, v)| decode(SourceRid(k[4..].parse().ok()?), v))
        .filter(|s| s.r#ref == short)
        .collect()
}

pub fn by_node(st: &State, node: NodeRid) -> Vec<Source> {
    st.kv
        .range("src:".to_string().."src;".to_string())
        .filter_map(|(k, v)| decode(SourceRid(k[4..].parse().ok()?), v))
        .filter(|s| s.node == node)
        .collect()
}

fn chunk_key(source: SourceRid, anchor: &str) -> String {
    format!("srcch:{:020}:{anchor}", source.0)
}

/// A source's chunks (`srcch:<rid>:<anchor>` → hash, version, state, tab-separated).
pub fn chunks(st: &State, source: SourceRid) -> Vec<SourceChunk> {
    let lo = format!("srcch:{:020}:", source.0);
    let hi = format!("srcch:{:020};", source.0);
    st.kv
        .range(lo.clone()..hi)
        .filter_map(|(k, v)| {
            let p: Vec<&str> = v.split('\t').collect();
            (p.len() == 3).then(|| SourceChunk {
                anchor: k[lo.len()..].to_string(),
                hash: p[0].to_string(),
                seen_version: unopt(p[1]),
                state: p[2].parse().unwrap_or(0),
            })
        })
        .collect()
}

impl Txn<'_> {
    pub(crate) fn put_source_chunks_impl(&mut self, source: SourceRid, chunks: &[SourceChunk]) -> Result<(), StoreError> {
        for c in chunks {
            let k = chunk_key(source, &c.anchor);
            let v = format!("{}\t{}\t{}", c.hash, opt(&c.seen_version), c.state);
            self.log(|st| st.set_kv(k, Some(v)));
        }
        Ok(())
    }

    pub(crate) fn put_source_impl(&mut self, s: &Source) -> Result<SourceRid, StoreError> {
        let mut row = s.clone();
        if let Some(old) = by_uri(self.st(), &s.uri) {
            row.rid = old.rid;
            row.id = old.id;
            row.r#ref = old.r#ref;
            row.node = old.node;
            row.kind = old.kind;
            row.first_read_at = old.first_read_at;
        } else {
            let next = self.st().kv.get("srcseq").and_then(|v| v.parse::<u64>().ok()).unwrap_or(0) + 1;
            row.rid = SourceRid(next);
            self.log(|st| st.set_kv("srcseq".into(), Some(next.to_string())));
            let uri_key = format!("srcuri:{}", s.uri);
            self.log(|st| st.set_kv(uri_key, Some(next.to_string())));
        }
        let rid = row.rid;
        let v = encode(&row);
        self.log(|st| st.set_kv(key(rid), Some(v)));
        Ok(rid)
    }
}
