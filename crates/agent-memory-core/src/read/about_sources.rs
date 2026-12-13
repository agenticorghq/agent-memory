//! The sources section of `about` (recall §5.1 step 8, C4a): for a document or file, the agent's
//! projection of it grouped by anchor, stale anchors flagged ("what do I know from X"); for any
//! other entity, the documents its memories came from.

use std::collections::BTreeMap;

use agent_memory_proto::time::ms_timestamp;
use agent_memory_proto::v1::{self as wire, AboutItem, AboutSources, SourceProjection};

use crate::model::source::{Source, SourceAuthority};
use crate::read::privacy::Privacy;
use crate::read::recall::pack;
use crate::sanitize::for_render;
use crate::storage::*;

/// The section's lines and typed items, before paging.
pub struct Sources {
    pub lines: Vec<String>,
    /// One entry per line: the source it belongs to and the memory on it (`None` for the header).
    pub rows: Vec<(usize, Option<Memory>)>,
    pub sources: Vec<Source>,
    /// Sources owned by the document even when their projection metadata is unavailable.
    pub own: Vec<SourceRid>,
}

/// Whether `node` is a document or a file: its anchored memories show only in this section.
pub fn is_document(node: &Node) -> bool {
    node.kind == "document" || node.kind == "file"
}

pub fn source_to_wire(s: &Source, node: &Node, stale: u32) -> wire::Source {
    wire::Source {
        id: s.id.hyphenated(),
        r#ref: s.r#ref.clone(),
        node: node.r#ref.clone(),
        uri: s.uri.clone(),
        kind: s.kind.word().into(),
        version: s.version.clone(),
        content_hash: s.content_hash.clone(),
        authority: match s.authority {
            SourceAuthority::None => wire::SourceAuthority::None as i32,
            SourceAuthority::System => wire::SourceAuthority::System as i32,
            SourceAuthority::Admin => wire::SourceAuthority::Admin as i32,
        },
        rule_policy: i32::from(s.rule_policy) + 1,
        stale_chunks: stale,
        last_read_at: Some(ms_timestamp(s.last_read_at)),
    }
}

fn mem_line(m: &Memory) -> String {
    let anchor = m.source.as_ref().map_or("#", |s| s.anchor.as_str());
    format!(
        "- {} {} {}{}",
        for_render(anchor),
        m.r#ref,
        for_render(&pack::cut_gist(&m.text, &m.r#ref)),
        if m.stale { " STALE: re-read this section" } else { "" }
    )
}

/// The section for `node`, from the memories that mention it (`mems`, already filtered).
pub fn build(txn: &dyn ReadTxn, node: &Node, mems: &[Memory], at: Millis, privacy: &Privacy) -> Result<Sources, StoreError> {
    // For a document: its own sources and every memory anchored to them; otherwise the sources of
    // the entity's memories.
    let (sources, anchored, own) = if is_document(node) {
        let sources = txn.sources_of_node(node.rid)?;
        let own: Vec<SourceRid> = sources.iter().map(|s| s.rid).collect();
        let anchored: Vec<Memory> = mems
            .iter()
            .filter(|m| m.source.as_ref().is_some_and(|s| own.contains(&s.source)))
            .cloned()
            .collect();
        (sources, anchored, own)
    } else {
        let anchored: Vec<Memory> = mems.iter().filter(|m| m.source.is_some()).cloned().collect();
        let mut rids: Vec<SourceRid> = anchored.iter().filter_map(|m| m.source.as_ref().map(|s| s.source)).collect();
        rids.sort();
        rids.dedup();
        (txn.sources(&rids)?, anchored, vec![])
    };
    let mut by_source: BTreeMap<SourceRid, Vec<Memory>> = BTreeMap::new();
    for m in anchored {
        if let Some(s) = m.source.as_ref().map(|s| s.source) {
            by_source.entry(s).or_default().push(m);
        }
    }
    let mut out = Sources {
        lines: vec![],
        rows: vec![],
        sources: vec![],
        own,
    };
    for s in sources {
        // The source row describes its latest read. Older versions of that metadata are
        // unavailable, so a historical read cannot publish the latest version or its counts.
        if s.first_read_at > at || s.last_read_at > at || s.state == 2 || privacy.hides_node(s.node) || privacy.hides_text(&s.uri) {
            continue;
        }
        let mut ms = by_source.remove(&s.rid).unwrap_or_default();
        // By anchor (the whole-document memory `#` first), newest first within one.
        ms.sort_by(|a, b| {
            let (x, y) = (
                a.source.as_ref().map(|s| s.anchor.as_str()),
                b.source.as_ref().map(|s| s.anchor.as_str()),
            );
            x.cmp(&y).then(b.valid_from.cmp(&a.valid_from)).then(b.rid.cmp(&a.rid))
        });
        let stale = ms.iter().filter(|m| m.stale).count();
        let i = out.sources.len();
        out.lines.push(format!(
            "{} {} read {}x, {} memories{}",
            s.r#ref,
            for_render(&s.uri),
            s.reads,
            ms.len(),
            if stale > 0 { format!(", {stale} stale") } else { String::new() }
        ));
        out.rows.push((i, None));
        for m in ms {
            out.lines.push(mem_line(&m));
            out.rows.push((i, Some(m)));
        }
        out.sources.push(s);
    }
    Ok(out)
}

/// The typed section for the shown lines `[start, start + n)`.
pub fn typed(
    txn: &dyn ReadTxn,
    s: &Sources,
    start: usize,
    n: usize,
    next: Option<String>,
    item: &dyn Fn(&Memory) -> AboutItem,
) -> Result<AboutSources, StoreError> {
    let mut items: Vec<SourceProjection> = Vec::new();
    let mut at: Vec<usize> = Vec::new();
    for (src, m) in &s.rows[start..start + n] {
        let k = match at.iter().position(|x| x == src) {
            Some(k) => k,
            None => {
                let source = &s.sources[*src];
                let node = txn.nodes(&[source.node])?.pop();
                let stale = s
                    .rows
                    .iter()
                    .filter(|(x, m)| x == src && m.as_ref().is_some_and(|m| m.stale))
                    .count() as u32;
                items.push(SourceProjection {
                    source: node.map(|nd| source_to_wire(source, &nd, stale)),
                    memories: vec![],
                });
                at.push(*src);
                items.len() - 1
            }
        };
        if let Some(m) = m {
            items[k].memories.push(item(m));
        }
    }
    Ok(AboutSources {
        items,
        total: s.sources.len() as u32,
        next_cursor: next,
    })
}
