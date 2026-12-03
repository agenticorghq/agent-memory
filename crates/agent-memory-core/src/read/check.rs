//! `check` (interfaces §8.7, recall §7): rule conflicts for candidate entities and hypothetical
//! edges, by the conflict walk. Names resolve exactly (ref, identity, name or alias); a name with
//! no node that is the subject of a proposed edge becomes a virtual node whose edges are the
//! proposed ones; any other unknown name, proposed objects included, is `unresolved`, and the
//! verdict is then never `clear`.

use std::collections::HashMap;

use agent_memory_proto::v1::{CheckInput, CheckOutput, Severity, Verdict};

use crate::dispatch::{decode_input, Ctx, Output};
use crate::error::ApiError;
use crate::read::entities::{resolve, Resolved};
use crate::read::walk::{self, Key, Proposed};
use crate::render::Text;
use crate::storage::*;
use crate::text::name_key;
use crate::write::intake::valid_predicate;

pub const MAX_ENTITIES: usize = 32;
pub const MAX_PROPOSED: usize = 32;

/// What a name resolves to for the walk: its keys (several for an ambiguous name) and display
/// names, or nothing.
fn keys_of(txn: &dyn ReadTxn, name: &str) -> Result<Vec<(Key, String)>, StoreError> {
    Ok(match resolve(txn, name)? {
        Resolved::One(n, _) => vec![(Key::Node(n.rid), n.name.clone())],
        // SPEC: recall §7 resolves names but does not say what an ambiguous one means for `check`;
        // E1b walks from every matching node (a conflict through any of them is reported).
        Resolved::Ambiguous(ns) => ns.into_iter().map(|n| (Key::Node(n.rid), n.name)).collect(),
        Resolved::NotFound => vec![],
    })
}

pub fn handle(ctx: &mut Ctx, input: &[u8]) -> Result<Output, ApiError> {
    let input: CheckInput = decode_input(input)?;
    if input.entities.is_empty() || input.entities.len() > MAX_ENTITIES {
        return Err(ApiError::invalid("entities", "check takes 1 to 32 entities"));
    }
    if input.proposed.len() > MAX_PROPOSED {
        return Err(ApiError::invalid("proposed", "check takes at most 32 proposed edges"));
    }
    let depth = input.max_depth.unwrap_or(3);
    if !(1..=3).contains(&depth) {
        return Err(ApiError::invalid("max_depth", "max_depth is 1 to 3"));
    }
    for (i, e) in input.entities.iter().enumerate() {
        if e.trim().is_empty() || e.len() > 256 {
            return Err(ApiError::invalid(format!("entities[{i}]"), "an entity is 1 to 256 bytes"));
        }
    }
    for (i, p) in input.proposed.iter().enumerate() {
        if p.subject.trim().is_empty() || p.object.trim().is_empty() {
            return Err(ApiError::invalid(
                format!("proposed[{i}]"),
                "a proposed edge needs a subject and an object",
            ));
        }
        if !valid_predicate(&p.predicate) {
            return Err(ApiError::invalid(
                format!("proposed[{i}].predicate"),
                "a predicate is upper snake case, 2 to 48 characters",
            ));
        }
    }
    let txn = ctx.store()?.read()?;
    let txn = txn.as_ref();
    // Names that are the subject of a proposed edge, by name key: they count as resolved.
    let subjects: Vec<String> = input.proposed.iter().map(|p| name_key(&p.subject)).collect();
    let mut virtuals: HashMap<String, Key> = HashMap::new();
    let mut key_of = |name: &str| -> Result<Vec<(Key, String)>, StoreError> {
        let found = keys_of(txn, name)?;
        if !found.is_empty() {
            return Ok(found);
        }
        let k = virtuals
            .entry(name_key(name))
            .or_insert_with(|| Key::Virtual(name.trim().to_string()))
            .clone();
        Ok(vec![(k, name.trim().to_string())])
    };
    let mut unresolved: Vec<String> = Vec::new();
    let mut starts: Vec<(Key, String)> = Vec::new();
    for e in &input.entities {
        let found = keys_of(txn, e)?;
        if found.is_empty() {
            if subjects.contains(&name_key(e)) {
                starts.extend(key_of(e)?);
            } else if !unresolved.contains(e) {
                unresolved.push(e.clone());
            }
        } else {
            starts.extend(found);
        }
    }
    let mut proposed = Vec::new();
    for p in &input.proposed {
        let s = key_of(&p.subject)?;
        let o = key_of(&p.object)?;
        if matches!(o.first(), Some((Key::Virtual(_), _))) && !subjects.contains(&name_key(&p.object)) && !unresolved.contains(&p.object) {
            unresolved.push(p.object.clone());
        }
        for (sk, _) in &s {
            for (ok, _) in &o {
                proposed.push(Proposed {
                    subject: sk.clone(),
                    predicate: p.predicate.clone(),
                    object: ok.clone(),
                });
            }
        }
    }
    let filter = MemoryFilter::current(ctx.now);
    let w = walk::walk(txn, &filter, &starts, &proposed, depth)?;
    let rules = walk::rules_at(txn, ctx.now)?;
    let conflicts = walk::conflicts(&rules, &w);
    let verdict = if conflicts.iter().any(|c| c.severity == Severity::Block as i32) {
        Verdict::Block
    } else if !conflicts.is_empty() {
        Verdict::Warn
    } else if w.truncated || !unresolved.is_empty() {
        Verdict::Unknown
    } else {
        Verdict::Clear
    };
    let mut text = Text::new();
    for c in &conflicts {
        text.line("CONFLICTS", format!("- {}", walk::conflict_line(c)));
    }
    let word = verdict.as_str_name().trim_start_matches("VERDICT_").to_ascii_lowercase();
    let mut summary = format!("verdict {word}");
    if !unresolved.is_empty() {
        let names: Vec<String> = unresolved.iter().map(|u| crate::sanitize::for_render(u)).collect();
        summary.push_str(&format!("; unresolved {}", names.join(", ")));
    }
    if w.truncated {
        summary.push_str("; walk truncated at its visit cap");
    }
    text.line("_CHECK", summary);
    let rendered = text.render();
    let out = CheckOutput {
        verdict: verdict as i32,
        conflicts,
        unresolved,
        truncated: w.truncated,
        text: if ctx.render_text() { rendered.clone() } else { String::new() },
    };
    let mut o = Output::new(&out);
    o.text = Some(rendered);
    o.truncated = w.truncated;
    if w.truncated {
        o.warnings.push("check_truncated".into());
    }
    Ok(o)
}
