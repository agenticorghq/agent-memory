//! `forget --person`: the request (ingestion §14.1 steps 1-3). One store, or the admin's fan-out
//! by identity through the registry's `identity_index`; each store answers `queued` with its
//! placeholder, or the counts of a `dry_run`.

use std::collections::HashSet;

use agent_memory_proto::v1::{ForgetOutput, ForgetPerson, PersonForgotten};
use prost::Message;

use super::job::said;
use super::{forget_job, label_of, mark_message_memories, redact_forms, scan_forms, Checkpoint, Counts, PersonGroup, Step, BATCH};
use crate::dispatch::idempotency::{self, Done};
use crate::dispatch::{check_id_grammar, check_len, Ctx, Output};
use crate::error::ApiError;
use crate::model::enums::Trust;
use crate::model::forget::{next_privacy_epoch, PRIVACY_EPOCH_KEY};
use crate::model::{short_ref, RefKind};
use crate::ports::Uuid;
use crate::read::entities::{ambiguous, resolve, Resolved};
use crate::runtime::lanes::Priority;
use crate::storage::*;
use crate::text::{is_identity, name_key};
use crate::write::authors::{by_name, person_name};

/// Every stored text matching a form, once: `(kind, rid)` with the row.
pub(super) fn scan_all(txn: &dyn ReadTxn, forms: &[String], mut f: impl FnMut(&TextRow) -> Result<(), ApiError>) -> Result<(), ApiError> {
    TextKind::ALL.into_iter().try_for_each(|kind| scan(txn, forms, kind, &mut f))
}

/// Those of one kind.
fn scan(txn: &dyn ReadTxn, forms: &[String], kind: TextKind, mut f: impl FnMut(&TextRow) -> Result<(), ApiError>) -> Result<(), ApiError> {
    let scan = scan_forms(forms);
    let mut after = 0;
    loop {
        let limit = if kind == TextKind::Note { u32::MAX } else { BATCH };
        let rows = txn.texts_containing(&scan, kind, after, limit)?;
        for r in &rows {
            f(r)?;
        }
        match rows.last() {
            Some(last) if kind != TextKind::Note && rows.len() as u32 == BATCH => after = last.rid,
            _ => return Ok(()),
        }
    }
}

/// Whether a message came with this name. Somebody who never said anything worth keeping is no entity yet.
fn told(txn: &dyn ReadTxn, name: &str) -> Result<bool, ApiError> {
    let mut found = false;
    if let Some(name) = person_name(name) {
        let key = name_key(&name);
        scan(txn, &[name], TextKind::Message, |r| {
            found |= r.extra.as_deref().is_some_and(|x| name_key(x) == key);
            Ok(())
        })?;
    }
    Ok(found)
}

/// What forgetting the person would change (a dry run, and the first counts of the job).
fn count(txn: &dyn ReadTxn, root: NodeRid, group: &PersonGroup, now: Millis) -> Result<(Counts, Vec<u64>), ApiError> {
    let forms = group.forms.as_slice();
    let spans = txn.spans_of(root)?;
    let mut by: [HashSet<u64>; 3] = Default::default();
    for s in &spans {
        by[s.target as usize - 1].insert(s.target_rid);
    }
    let mut c = Counts {
        memories: by[0].len() as u32,
        details: by[1].len() as u32,
        messages: by[2].len() as u32,
        spans: spans.len() as u32,
        identities: group.identities.len() as u32,
        aliases: group.aliases,
        ..Default::default()
    };
    let mut rewritten: HashSet<u64> = by[0].iter().chain(by[1].iter()).copied().collect();
    let mut matched_messages = Vec::new();
    scan_all(txn, forms, |r| {
        let seen = match r.kind {
            TextKind::Gist => by[0].contains(&r.rid),
            TextKind::Detail => by[1].contains(&r.rid),
            TextKind::Message => by[2].contains(&r.rid),
            _ => false,
        };
        let hit = redact_forms(&r.text, forms, "x").is_some() || r.extra.as_deref().is_some_and(|x| redact_forms(x, forms, "x").is_some());
        if hit && r.kind == TextKind::Message {
            matched_messages.push(r.rid);
        }
        if hit && !seen {
            c.residual += 1;
            if matches!(r.kind, TextKind::Gist | TextKind::Detail) {
                rewritten.insert(r.rid);
            }
        }
        Ok(())
    })?;
    // Vectors of what they said hold the name even where the words do not.
    for rid in &group.rids {
        rewritten.extend(said(txn, *rid, now)?.iter().map(|m| m.0));
    }
    c.reembedded = rewritten.len() as u32;
    Ok((c, matched_messages))
}

fn wire(agent: &str, label: &str, placeholder: &str, state: &str, c: Counts) -> PersonForgotten {
    PersonForgotten {
        agent_id: agent.to_string(),
        placeholder: placeholder.to_string(),
        label: label.to_string(),
        state: state.to_string(),
        memories: c.memories,
        details: c.details,
        episode_messages: c.messages,
        spans: c.spans,
        residual: c.residual,
        identities: c.identities,
        aliases: c.aliases,
        reembedded: c.reembedded,
        error: None,
    }
}

fn failed(agent: &str, e: ApiError) -> PersonForgotten {
    PersonForgotten {
        agent_id: agent.to_string(),
        error: Some(e.to_wire()),
        ..Default::default()
    }
}

/// The request's transaction in one store.
struct Begin {
    person: String,
    reason: String,
    attribution: Option<String>,
    credential: String,
    now: Millis,
    /// Of the placeholder, and of the person if they are no entity yet.
    node_id: Uuid,
    person_id: Uuid,
    agent: String,
}

struct Plan {
    node: NodeRid,
    group: PersonGroup,
    counts: Counts,
    messages: Vec<u64>,
    seq: u64,
    label: String,
    queued: bool,
}

fn forgotten_so_far(txn: &dyn ReadTxn) -> Result<u64, ApiError> {
    Ok(txn.meta_value("forgotten_seq")?.and_then(|v| v.parse().ok()).unwrap_or(0))
}

fn plan(txn: &dyn ReadTxn, b: &Begin) -> Result<Plan, ApiError> {
    let node = match resolve(txn, &b.person)? {
        Resolved::One(n, _) => *n,
        Resolved::Ambiguous(ns) => return Err(ambiguous(txn, &b.person, &ns, "person", b.now)?),
        Resolved::NotFound => return Err(ApiError::not_found("no entity matches this person").field("person")),
    };
    if node.is_self {
        return Err(ApiError::invalid("person", "the agent itself is not forgotten as a person"));
    }
    let group = PersonGroup::load(txn, node.rid)?;
    // A person already being forgotten answers with the running job.
    for l in txn.forget_logs()? {
        if let (ForgetState::Running, Some(cp)) = (l.state, l.checkpoint.as_deref().and_then(Checkpoint::parse)) {
            if cp.node == node.rid.0 {
                return Ok(Plan {
                    node: node.rid,
                    group,
                    counts: Counts::from_json(&l.counts),
                    messages: vec![],
                    seq: l.seq,
                    label: l.label.unwrap_or_default(),
                    queued: true,
                });
            }
        }
    }
    let (counts, messages) = count(txn, node.rid, &group, b.now)?;
    let seq = forgotten_so_far(txn)?;
    Ok(Plan {
        node: node.rid,
        group,
        counts,
        messages,
        seq,
        label: label_of(seq),
        queued: false,
    })
}

fn preview(txn: &dyn ReadTxn, b: &Begin) -> Result<PersonForgotten, ApiError> {
    if matches!(resolve(txn, &b.person)?, Resolved::NotFound) && told(txn, &b.person)? {
        let group = PersonGroup {
            rids: vec![],
            forms: vec![b.person.clone()],
            identities: vec![],
            aliases: 0,
        };
        let (counts, _) = count(txn, NodeRid(0), &group, b.now)?;
        return Ok(wire(&b.agent, &label_of(forgotten_so_far(txn)?), "", "queued", counts));
    }
    let p = plan(txn, b)?;
    Ok(wire(&b.agent, &p.label, "", "queued", p.counts))
}

fn begin(txn: &mut dyn WriteTxn, b: Begin) -> Result<Done, ApiError> {
    let Plan {
        node,
        group,
        counts,
        messages,
        seq: n,
        label,
        queued,
    } = {
        // The job finds what it has to clean through the person's node.
        if matches!(resolve(txn, &b.person)?, Resolved::NotFound) && told(txn, &b.person)? {
            by_name(txn, &b.person, b.person_id, b.now)?;
        }
        plan(txn, &b)?
    };
    if queued {
        let out = wire(&b.agent, &label, "", "queued", counts);
        return Ok(Done {
            data: out.encode_to_vec(),
            affected: vec![],
        });
    }
    let epoch = next_privacy_epoch(txn)?;
    let ph = Node {
        rid: NodeRid(0),
        id: b.node_id,
        r#ref: short_ref(RefKind::Node, &b.node_id),
        name: label.clone(),
        name_key: name_key(&label),
        disambig: String::new(),
        kind: "person".into(),
        is_self: false,
        aliases: vec![],
        identities: vec![],
        summary: None,
        trust: Trust::Admin,
        created_at: b.now,
        updated_at: b.now,
    };
    let ph_rid = txn.put_nodes(std::slice::from_ref(&ph))?[0];
    mark_message_memories(txn, ph_rid, &group.rids, &messages, b.now)?;
    txn.set_meta_value("forgotten_seq", &(n + 1).to_string())?;
    txn.set_meta_value(PRIVACY_EPOCH_KEY, &epoch.to_string())?;
    // The audit row never holds a name: the reason and the attribution are scanned like any text.
    let clean = |t: &str| redact_forms(t, &group.forms, &label).unwrap_or_else(|| t.to_string());
    let seq = txn.log_forget(&ForgetLogEntry {
        seq: 0,
        at: b.now,
        placeholder: Some(ph_rid.0),
        label: Some(label.clone()),
        requested_by: b.credential.clone(),
        attribution: b.attribution.as_deref().map(clean),
        reason: clean(&b.reason),
        counts: Counts {
            identities: counts.identities,
            aliases: counts.aliases,
            ..Default::default()
        }
        .to_json(),
        state: ForgetState::Running,
        start_revision: txn.revision()?.0,
        checkpoint: Some(
            Checkpoint {
                step: Step::Repoint,
                node: node.0,
                placeholder: ph_rid.0,
                kind: 1,
                cursor: 0,
            }
            .render(),
        ),
    })?;
    txn.enqueue(&[forget_job(seq, b.now)])?;
    let out = wire(&b.agent, &label, &ph.r#ref, "queued", counts);
    Ok(Done {
        data: out.encode_to_vec(),
        affected: vec![ph.id.hyphenated()],
    })
}

pub fn request(ctx: &mut Ctx, p: ForgetPerson, reason: &str) -> Result<Output, ApiError> {
    check_len("person.person", p.person.trim(), 1, 256)?;
    let fan_out = !p.agents.is_empty() || p.all_agents;
    let targets: Vec<String> = if fan_out {
        if !ctx.is_admin() {
            return Err(ApiError::forbidden("only the admin forgets a person across agents").field("agents"));
        }
        if !is_identity(p.person.trim()) {
            return Err(ApiError::invalid(
                "person",
                "a fan-out names the person by an identity (namespace:id), not a name",
            ));
        }
        if p.all_agents && !p.agents.is_empty() {
            return Err(ApiError::invalid("agents", "give agents or all_agents, not both"));
        }
        if p.all_agents {
            ctx.engine.stores.backend().registry().stores_knowing(p.person.trim())?
        } else {
            let mut v: Vec<String> = Vec::new();
            for (i, a) in p.agents.iter().enumerate() {
                check_id_grammar(&format!("agents[{i}]"), a)?;
                if !v.contains(a) {
                    v.push(a.clone());
                }
            }
            v
        }
    } else {
        vec![ctx.agent()?.clone()]
    };
    let attribution = ctx.meta.attribution.as_ref().map(|a| {
        let who = a.author.as_ref().map(|x| x.name.clone()).unwrap_or_default();
        format!("{who} via {}", a.via).trim().to_string()
    });
    let dry = ctx.meta.dry_run;
    let mut people = Vec::new();
    let mut revision = 0;
    for agent in &targets {
        let store = match ctx.engine.stores.active(agent) {
            Ok(Some((_, s))) => s,
            Ok(None) => {
                people.push(failed(agent, ApiError::not_found("no such agent").field("agents")));
                continue;
            }
            Err(e) => {
                people.push(failed(agent, e));
                continue;
            }
        };
        let b = Begin {
            person: p.person.trim().to_string(),
            reason: reason.to_string(),
            attribution: attribution.clone(),
            credential: ctx.caller.credential.clone(),
            now: ctx.now,
            node_id: if dry { Uuid([0; 16]) } else { ctx.engine.ids.uuid_v7(ctx.now) },
            person_id: if dry { Uuid([0; 16]) } else { ctx.engine.ids.uuid_v7(ctx.now) },
            agent: agent.clone(),
        };
        // A rolled-back savepoint still commits a writer batch and advances the
        // store knowledge clock. A preview is a pure snapshot read.
        if dry {
            match store.read().map_err(ApiError::from).and_then(|txn| preview(txn.as_ref(), &b)) {
                Ok(person) => people.push(person),
                Err(e) if fan_out => people.push(failed(agent, e)),
                Err(e) => return Err(e),
            }
            continue;
        }
        match idempotency::write_in(ctx, agent, store, Priority::Foreground, move |txn| begin(txn, b)) {
            Ok((applied, rev)) => {
                ctx.engine.brief_cache.forget(agent);
                ctx.engine.sketch_cache.forget(agent);
                ctx.engine.forget_query_vectors(agent);
                ctx.engine.codes.forget(agent);
                revision = rev.0;
                people.push(PersonForgotten::decode(applied.data()).unwrap_or_default());
            }
            // One agent's refusal is its own answer in a fan-out, the call's in a single store.
            Err(e) if !fan_out => return Err(e),
            Err(e) => people.push(failed(agent, e)),
        }
    }
    let text = people
        .iter()
        .map(|x| match &x.error {
            Some(e) => format!("{} error {}\n", x.agent_id, e.message),
            None => format!("{} {} {}\n", x.agent_id, x.state, x.label),
        })
        .collect::<String>();
    let mut out = Output::new(&ForgetOutput {
        people,
        ..Default::default()
    });
    out.text = Some(text);
    if dry {
        out.status = Some(agent_memory_proto::v1::ResponseStatus::DryRun);
    } else if targets.len() == 1 && revision > 0 {
        out.revision = Some(revision);
    }
    Ok(out)
}
