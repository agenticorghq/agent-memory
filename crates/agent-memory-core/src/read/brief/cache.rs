//! Cache only the stable self and committed-note candidates of an unchanged store.
//! Rules, bindings, reminders and staged content are evaluated in each read snapshot.
use std::collections::VecDeque;
use std::sync::{Arc, Mutex, Weak};

use agent_memory_proto::v1::{BriefEntry, ContextInput};

use crate::dispatch::Ctx;
use crate::error::ApiError;
use crate::model::enums::Status;
use crate::model::identity::{CoreStatus, Facet, LineageRole};
use crate::read::{about, context, privacy::Privacy, walk};
use crate::storage::*;

const MAX_STORES: usize = 16;
const MAX_ENTRY_BYTES: usize = 64 * 1024;

#[derive(Default)]
pub(crate) struct Cache(Mutex<VecDeque<Line>>);

struct Line {
    agent: String,
    store: Weak<dyn Store>,
    generation: Revision,
    access: blake3::Hash,
    admin: bool,
    notes: bool,
    built: Millis,
    until: Option<Millis>,
    rows: Arc<Vec<BriefEntry>>,
}

impl Cache {
    pub(crate) fn forget(&self, agent: &str) {
        if let Ok(mut lines) = self.0.lock() {
            lines.retain(|line| line.agent != agent && line.store.strong_count() > 0);
        }
    }

    pub(super) fn project(
        &self,
        ctx: &Ctx,
        input: &ContextInput,
        txn: &dyn ReadTxn,
        privacy: &Privacy,
        scope: EpisodeEvidenceScope,
        rules: &[walk::RuleNodes],
    ) -> Result<(Arc<Vec<BriefEntry>>, bool), ApiError> {
        let agent = ctx.agent()?;
        let store = Arc::downgrade(ctx.store()?);
        let mut h = blake3::Hasher::new();
        h.update(blake3::hash(ctx.caller.credential.as_bytes()).as_bytes());
        h.update(blake3::hash(input.bound_user.as_deref().unwrap_or_default().as_bytes()).as_bytes());
        let access = h.finalize();
        let notes = input.include_notes.unwrap_or(true);
        let generation = scope.knowledge_revision;
        let now = scope.effective_at;
        let admin = ctx.is_admin();
        if let Ok(lines) = self.0.lock() {
            if let Some(line) = lines.iter().find(|line| {
                line.agent == *agent
                    && line.store.ptr_eq(&store)
                    && line.generation == generation
                    && line.access == access
                    && line.admin == admin
                    && line.notes == notes
                    && line.built <= now
                    && line.until.is_none_or(|end| now < end)
            }) {
                return Ok((line.rows.clone(), false));
            }
        }

        // Approval, eligibility and counterparty separation precede budgeting. The ordinary
        // self-model can contain relationship facets and probationary entries.
        let mut cores = txn.core_memories(&[CoreStatus::Active])?;
        cores.retain(|c| c.facet != Facet::Relationship && c.counterpart.is_none());
        let count = cores.len();
        let cores = about::admitted_cores(txn, cores, &MemoryFilter::current(now), scope, privacy)?;
        let mut cacheable = cores.len() == count;
        let mut suppressed = false;
        let mut rows = Vec::new();
        let mut until = None;
        let memories = txn.memories(&cores.iter().map(|c| c.memory).collect::<Vec<_>>())?;
        for core in cores {
            let Some(m) = memories.iter().find(|m| m.rid == core.memory) else {
                cacheable = false;
                continue;
            };
            // A linked claim can gain a blocking path as an edge becomes effective without a
            // write. Revalidate it on every request. Derived support has its own time window.
            // A direct edit records the edited statement itself as one lineage item.
            // It introduces no other source with a separate validity window.
            let independent = match core.last_change {
                Some(seq) => txn
                    .identity_lineage(seq)?
                    .iter()
                    .all(|l| l.role == LineageRole::Edit && l.memory_id == m.id),
                None => core.evidence_count == 0,
            };
            cacheable &= m.triple.is_none() && independent && m.source.is_none() && matches!(m.origin, Origin::Admin | Origin::Manifest);
            if m.status != Status::Active || !m.valid_at(now) || m.stale {
                cacheable = false;
                continue;
            }
            if crate::identity::self_model::blocking_rule(txn, m, rules, now, privacy)?.is_some() {
                suppressed = true;
                cacheable = false;
                continue;
            }
            until = until.into_iter().chain(m.valid_to).min();
            rows.push(BriefEntry {
                section: "self".into(),
                r#ref: core.r#ref,
                text: format!("{} · {}", core.facet.word(), m.text),
                version: format!("{}-{}", core.last_change.unwrap_or_default(), m.row_version),
                support: "approved".into(),
                sources: vec![m.r#ref.clone()],
                pinned: true,
                ..Default::default()
            });
        }
        if notes {
            for n in txn.notes(NoteScope::Agent, SessionRid(0))? {
                if n.committed.is_empty() || privacy.hides_text(&n.section) || privacy.hides_text(&n.committed) {
                    continue;
                }
                rows.push(BriefEntry {
                    section: "note".into(),
                    r#ref: format!("note-{}", context::etag(&n.section)),
                    text: format!("{} · {}", n.section, n.committed),
                    version: n.etag,
                    support: "committed".into(),
                    pinned: true,
                    ..Default::default()
                });
            }
        }
        let rows = Arc::new(rows);
        if cacheable && rows.iter().map(prost::Message::encoded_len).sum::<usize>() <= MAX_ENTRY_BYTES {
            if let Ok(mut lines) = self.0.lock() {
                lines.retain(|line| line.agent != *agent && line.store.strong_count() > 0);
                if lines.len() >= MAX_STORES {
                    lines.pop_front();
                }
                lines.push_back(Line {
                    agent: agent.clone(),
                    store,
                    generation,
                    access,
                    admin,
                    notes,
                    built: now,
                    until,
                    rows: rows.clone(),
                });
            }
        }
        Ok((rows, suppressed))
    }
}
