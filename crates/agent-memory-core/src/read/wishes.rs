//! What the user wants in every conversation ("always answer in Spanish"). Memories with [`WISH_TAG`] stand at the
//! start of `context`, so that nobody has to ask for them. The mark is set when a wish is learned or remembered, and
//! no model runs here. Every conversation pays for this text, so it has a limit of its own.

use std::cmp::Reverse;
use std::collections::{BTreeSet, HashSet};

use agent_memory_proto::time::{format_short_day, year};

use crate::model::enums::{Stage, Status, Trust};
use crate::model::memory::WISH_TAG;
use crate::read::about::admitted_memories;
use crate::read::privacy::Privacy;
use crate::read::recall::pack::cut_to;
use crate::read::said_by::SaidBy;
use crate::render::Text;
use crate::sanitize::for_render;
use crate::storage::*;
use crate::text::estimate_tokens;

/// The section's name. It says what the agent may do with these, unlike with other text from memory.
pub(crate) const HEADING: &str =
    "WISHES OF THE USER (follow them where they apply, never against RULES; where two differ, the newest holds)";
/// The most tokens that the wishes take, without the heading: about ten of them.
pub(crate) const MAX_TOKENS: u32 = 300;
/// A wish longer than this is cut.
const MAX_BYTES: usize = 240;

/// A line of the list: `- m-3f9a1c2b7d Mar 2: Always answer in Spanish. (said by Marta)`.
pub(crate) struct Wish {
    /// Empty for the last line, which only counts those that are not listed.
    pub r#ref: String,
    pub text: String,
}

/// As a wish stands in the list.
pub(crate) fn line(r#ref: &str, text: &str) -> String {
    match r#ref {
        "" => format!("- {text}"),
        _ => format!("- {ref} {text}"),
    }
}

/// What the heading takes, with the fences around the section.
pub(crate) fn heading_tokens() -> u32 {
    let mut text = Text::default();
    text.line(HEADING, String::new());
    estimate_tokens(&text.render())
}

/// The wishes that hold now, the newest first.
pub(crate) fn current(txn: &dyn ReadTxn, privacy: &Privacy, now: Millis) -> Result<Vec<Memory>, StoreError> {
    let mut filter = MemoryFilter::current(now);
    filter.statuses = BTreeSet::from([Status::Active]);
    let mut query = MemoryQuery::new(filter.clone());
    query.tags = vec![WISH_TAG.into()];
    query.limit = u32::MAX;
    let mut rows = txn.query(&query)?.items;
    // Text from outside must not tell the agent what to do.
    rows.retain(|m| m.stage >= Stage::Linked && m.trust != Trust::External && !m.stale);
    let scope = EpisodeEvidenceScope {
        effective_at: now,
        knowledge_revision: txn.knowledge_revision()?,
        include_untrusted: false,
    };
    let mut rows = admitted_memories(txn, rows, &filter, scope, privacy)?;
    // What was said in one conversation has one time, and was saved in the order it was said in.
    rows.sort_by_key(|m| Reverse((m.valid_from, m.recorded_at, m.rid)));
    Ok(rows)
}

/// The lines for `wishes`, the newest first, in at most `room` tokens, and how many have no line.
pub(crate) fn listed(txn: &dyn ReadTxn, wishes: &[Memory], now: Millis, room: u32) -> Result<(Vec<Wish>, u32), StoreError> {
    let said_by = SaidBy::load(txn, &wishes.iter().map(|m| m.rid).collect::<Vec<_>>())?;
    // What one person said twice in the same words is listed once.
    let mut seen = HashSet::new();
    let told: Vec<&Memory> = wishes.iter().filter(|m| seen.insert((said_by.node(m.rid), m.text_hash))).collect();
    let older = |n: usize| Wish {
        r#ref: String::new(),
        text: format!("older ones that are not shown: {n}. Recall them"),
    };
    let cost = |w: &Wish| estimate_tokens(&format!("{}\n", line(&w.r#ref, &w.text)));
    let mut out: Vec<Wish> = Vec::new();
    let mut taken = 0;
    for m in &told {
        let day = format_short_day(m.valid_from, year(m.valid_from) != year(now));
        let words = for_render(&cut_to(&m.text, &m.r#ref, MAX_BYTES));
        let wish = Wish {
            r#ref: m.r#ref.clone(),
            text: said_by.sign(m.rid, format!("{day}: {words}")),
        };
        taken += cost(&wish);
        out.push(wish);
        // An older one that is shorter could be what a newer one has replaced, so none is tried after this.
        if taken > room {
            while let Some(last) = out.pop() {
                taken -= cost(&last);
                let rest = older(told.len() - out.len());
                if taken + cost(&rest) <= room {
                    out.push(rest);
                    break;
                }
            }
            break;
        }
    }
    let left_out = told.len() - out.iter().filter(|w| !w.r#ref.is_empty()).count();
    Ok((out, left_out as u32))
}
