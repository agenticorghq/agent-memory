//! What the user wants in every conversation ("always answer in Spanish"). Memories with [`WISH_TAG`] stand at the
//! start of `context`, so that nobody has to ask for them. The mark is set when a wish is learned or remembered, and
//! no model runs here. Every conversation pays for this text, so it has a limit of its own.

use std::collections::BTreeSet;

use agent_memory_proto::time::{format_short_day, year};

use crate::model::enums::{Stage, Status, Trust};
use crate::model::memory::WISH_TAG;
use crate::read::about::admitted_memories;
use crate::read::privacy::Privacy;
use crate::read::recall::pack::cut_to;
use crate::read::said_by::SaidBy;
use crate::sanitize::for_render;
use crate::storage::*;
use crate::text::estimate_tokens;

/// The section's name. It says what the agent may do with these, unlike with other text from memory.
pub(crate) const HEADING: &str = "WISHES OF THE USER (follow them where they apply, never against RULES; where two differ, the newest holds)";
/// The most tokens that the wishes take, without the heading: about ten of them.
const MAX_TOKENS: u32 = 300;
/// A wish longer than this is cut.
const MAX_BYTES: usize = 240;
/// How many of the newest are looked at.
const CANDIDATES: u32 = 64;

/// A line of the list: `- m-3f9a1c2b7d Mar 2: Always answer in Spanish. (said by Marta)`.
pub(crate) struct Wish {
    pub r#ref: String,
    pub text: String,
}

impl Wish {
    pub fn line(&self) -> String {
        format!("- {} {}", self.r#ref, self.text)
    }
}

/// The wishes that hold now, the newest first, up to [`MAX_TOKENS`]. `from` says whose
/// are wanted. One that nobody is known to have said is always among them.
pub(crate) fn current(
    txn: &dyn ReadTxn,
    privacy: &Privacy,
    now: Millis,
    from: impl Fn(NodeRid) -> bool,
) -> Result<Vec<Wish>, StoreError> {
    let mut filter = MemoryFilter::current(now);
    filter.statuses = BTreeSet::from([Status::Active]);
    let mut query = MemoryQuery::new(filter.clone());
    query.tags = vec![WISH_TAG.into()];
    query.limit = CANDIDATES;
    let mut rows = txn.query(&query)?.items;
    // Text from outside must not tell the agent what to do.
    rows.retain(|m| m.stage >= Stage::Linked && m.trust != Trust::External && !m.stale);
    let scope = EpisodeEvidenceScope {
        effective_at: now,
        knowledge_revision: txn.knowledge_revision()?,
        include_untrusted: false,
    };
    let rows = admitted_memories(txn, rows, &filter, scope, privacy)?;
    let said_by = SaidBy::load(txn, &rows.iter().map(|m| m.rid).collect::<Vec<_>>())?;
    let mut wanted: Vec<&Memory> = Vec::new();
    for m in &rows {
        let told_again = wanted.iter().any(|w| said_by.repeats(w, m));
        if !told_again && said_by.node(m.rid).is_none_or(&from) {
            wanted.push(m);
        }
    }
    let mut left = MAX_TOKENS;
    let mut out = Vec::new();
    for m in &wanted {
        let day = format_short_day(m.valid_from, year(m.valid_from) != year(now));
        let words = for_render(&cut_to(&m.text, &m.r#ref, MAX_BYTES));
        let wish = Wish {
            r#ref: m.r#ref.clone(),
            text: said_by.sign(m.rid, format!("{day}: {words}")),
        };
        // An older one that is shorter could be what a newer one has replaced, so none is tried after this.
        let Some(rest) = left.checked_sub(estimate_tokens(&format!("{}\n", wish.line()))) else {
            out.push(Wish {
                r#ref: "older".into(),
                text: format!("ones that are not shown: {}. Recall them", wanted.len() - out.len()),
            });
            break;
        };
        left = rest;
        out.push(wish);
    }
    Ok(out)
}
