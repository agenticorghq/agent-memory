//! The conformance suite (storage §15): one suite, every backend. Each case takes a fresh backend
//! of the given kind and checks the storage port's contract: isolation, snapshots and rollback,
//! the read filter and time selections, graph edges and links, entity lookups, mention spans,
//! link hints, vectors and codes, lexical search and an entity's mentions, the job queue, deletion under the foreign-key actions, writer
//! lanes under concurrency, and reopening a durable backend. The SQLite plan tests live with the
//! SQLite crate.

use std::sync::Arc;

use agent_memory_core::model::enums::*;
use agent_memory_core::model::memory::Origin;
use agent_memory_core::ports::{IdSource, SeqIds};
use agent_memory_core::storage::*;

use crate::backends::{BackendKind, Instance};

/// A conformance case.
pub type Case = fn(BackendKind) -> Result<(), String>;

/// Every case, by name.
pub const CASES: &[(&str, Case)] = &[
    ("isolation_and_registry", isolation_and_registry),
    ("snapshots_and_rollback", snapshots_and_rollback),
    ("savepoints_restore_rows_and_indexes", savepoints_restore_rows_and_indexes),
    ("filters_windows_and_groups", filters_windows_and_groups),
    ("time_supersede_and_retract", time_supersede_and_retract),
    (
        "bitemporal_history_survives_restart_and_erasure",
        history_cases::bitemporal_history_survives_restart_and_erasure,
    ),
    (
        "knowledge_revision_follows_commits_and_savepoints",
        history_cases::knowledge_revision_follows_commits_and_savepoints,
    ),
    (
        "knowledge_cutover_backfills_current_rows",
        history_cases::knowledge_cutover_backfills_current_rows,
    ),
    (
        "historical_episode_rewrite_preserves_unaffected_messages",
        history_cases::historical_episode_rewrite_preserves_unaffected_messages,
    ),
    (
        "historical_claim_labels_follow_the_knowledge_revision",
        history_cases::historical_claim_labels_follow_the_knowledge_revision,
    ),
    ("staged_visible_to_own_trajectory", staged_visible_to_own_trajectory),
    ("graph_edges_and_links", graph_edges_and_links),
    ("entities_exact_alias_identity_ambiguity", entities_exact_alias_identity_ambiguity),
    ("link_hints_and_spans", link_hints_and_spans),
    ("vectors_and_codes", vectors_and_codes),
    ("queue_leases_and_coalescing", queue_leases_and_coalescing),
    ("deletion_cascades", deletion_cascades),
    ("idempotency_and_events", idempotency_and_events),
    ("lanes_concurrent_writers", lanes_concurrent_writers),
    ("reopen_sees_every_write", reopen_sees_every_write),
    ("lexical_stats_docs_and_shapes", lexical_stats_docs_and_shapes),
    ("lexical_oversampling_retries", lexical_oversampling_retries),
    ("mentions_recent_salient_and_filtered", mentions_recent_salient_and_filtered),
    ("mentions_indexed_shape_matches_exact", mentions_indexed_shape_matches_exact),
    ("recent_and_salient", recent_and_salient),
    // P1a-A2
    ("release_leases_returns_jobs_to_ready", release_leases_returns_jobs_to_ready),
    // P1a-A9
    ("notes_deltas_commit_per_session", notes_deltas_commit_per_session),
    ("notes_roll_back_with_the_savepoint", notes_roll_back_with_the_savepoint),
    ("watchpoints_add_list_finish", watchpoints_add_list_finish),
    // P1a-A10
    ("events_since_pages_in_order", events_since_pages_in_order),
    (
        "purge_expired_drops_old_rows_and_frees_keys",
        purge_expired_drops_old_rows_and_frees_keys,
    ),
    ("requeue_dead_runs_jobs_again", requeue_dead_runs_jobs_again),
    ("purge_all_content_leaves_the_store_empty", purge_all_content_leaves_the_store_empty),
    ("maintenance_calls_on_the_store", maintenance_calls_on_the_store),
    ("purging_a_memory_drops_its_episode_ties", purging_a_memory_drops_its_episode_ties),
    ("what_was_heard_with_a_message", what_was_heard_with_a_message),
    (
        "a3_migrate_and_tune_leave_a_current_store_alone",
        a3_cases::migrate_and_tune_leave_a_current_store_alone,
    ),
    // P1a-A11
    (
        "export_pages_round_trip_through_import",
        a11_cases::export_pages_round_trip_through_import,
    ),
    (
        "import_policies_tombstones_and_remaps",
        a11_cases::import_policies_tombstones_and_remaps,
    ),
    (
        "detach_and_attach_move_store_directories",
        a11_cases::detach_and_attach_move_store_directories,
    ),
    // P1b-B5
    (
        "registry_indexes_rules_and_identities",
        b5_cases::registry_indexes_rules_and_identities,
    ),
    (
        "entity_links_aliases_identities_names",
        b5_cases::entity_links_aliases_identities_names,
    ),
    // P1b-B7
    (
        "forgetting_a_person_texts_nodes_and_log",
        b7_cases::forgetting_a_person_texts_nodes_and_log,
    ),
    // P1b-B6
    ("core_memories_and_the_identity_log", b6_cases::core_memories_and_the_identity_log),
    ("entity_stats_fold_deltas", b6_cases::entity_stats_fold_deltas),
    // P1b-B2
    ("p1b_appraisal_port", p1b_cases::appraisal_port),
    // P1b-B3
    ("p1b_activation_port", p1b_cases::activation_port),
    // P1b-B11
    ("p1b_episode_search", p1b_cases::episode_search),
    ("p1b_episode_search_among_many", p1b_cases::episode_search_among_many),
    // P1b-gaps
    ("p1b_gaps_support_counts", gaps_cases::support_counts),
    // F1
    ("f1_feedback_marks", gaps_cases::feedback_marks),
    (
        "standing_reads_the_column_and_the_links",
        inspect_cases::standing_reads_the_column_and_the_links,
    ),
    ("a_pinned_tag_pins", inspect_cases::a_pinned_tag_pins),
    // P1a-A1
    ("credential_records", credential_records),
    ("credential_import_is_idempotent", credential_import_is_idempotent),
    ("credentials_survive_reopen", credentials_survive_reopen),
];

/// Runs every case on `kind`; returns the failures.
pub fn run(kind: BackendKind) -> Vec<(&'static str, String)> {
    CASES
        .iter()
        .filter_map(|(name, case)| case(kind).err().map(|e| (*name, e)))
        .collect()
}

macro_rules! ensure {
    ($c:expr, $($msg:tt)+) => {
        if !$c {
            return Err(format!("{}:{}: {}", file!(), line!(), format!($($msg)+)));
        }
    };
}

mod a10_cases;
mod a11_cases;
mod a2_cases;
mod a3_cases;
mod a9_cases;
mod b5_cases;
mod b6_cases;
mod b7_cases;
mod credential_cases;
mod gaps_cases;
mod graph_cases;
mod history_cases;
mod inspect_cases;
mod lexical_cases;
mod p1b_cases;
mod store_cases;

use a10_cases::*;
pub use a11_cases::{dump, fill_rich, load};
use a2_cases::*;
use a9_cases::*;
use credential_cases::*;
use graph_cases::*;
use lexical_cases::*;
use store_cases::*;

fn s<T, E: std::fmt::Display>(r: Result<T, E>) -> Result<T, String> {
    r.map_err(|e| e.to_string())
}

const DAY: i64 = 86_400_000;

struct Fixture {
    inst: Instance,
    store: Arc<dyn Store>,
    ids: SeqIds,
}

fn fixture(kind: BackendKind, agent: &str) -> Result<Fixture, String> {
    let inst = kind.make()?;
    let id = s(inst.backend.create(&NewStore {
        store_id: format!("st-{agent}"),
        agent: agent.into(),
        display_name: agent.into(),
        settings: vec![],
        created_at: 0,
    }))?;
    let store = s(inst.backend.open(&id))?;
    Ok(Fixture {
        inst,
        store,
        ids: SeqIds::new(agent.len() as u64 + 11),
    })
}

/// A plain memory to insert.
pub fn mem(ids: &SeqIds, text: &str, kind: Kind, valid_from: i64) -> NewMemory {
    let id = ids.uuid_v7(valid_from);
    let (authority, stored_kind) = kind.authority_and_stored();
    NewMemory {
        memory: Memory {
            rid: MemRid(0),
            id,
            r#ref: format!("m-{}", id.tail10()),
            authority,
            stored_kind,
            origin: Origin::Remember,
            trust: Trust::Agent,
            status: Status::Active,
            retired_reason: None,
            stage: Stage::Received,
            tier: Tier::Hot,
            sensitivity: Sensitivity::Normal,
            polarity: None,
            rule_scope: None,
            rule_key: None,
            text: text.into(),
            text_hash: agent_memory_core::text::text_hash(text),
            search_extra: String::new(),
            triple: None,
            subject_rid: None,
            object_rid: None,
            confidence: 1.0,
            stack: None,
            epoch: 1,
            session: None,
            trajectory: None,
            supersedes: None,
            valid_from,
            valid_to: None,
            recorded_at: valid_from,
            retired_at: None,
            appraisal: Appraisal::default(),
            tags: vec![],
            created_by: "dev".into(),
            has_detail: false,
            source: None,
            stale: false,
            row_version: 0,
        },
        link_hints: LinkHints::default(),
    }
}

fn node(ids: &SeqIds, name: &str, kind: &str) -> NewNode {
    let id = ids.uuid_v7(0);
    Node {
        rid: NodeRid(0),
        id,
        r#ref: format!("n-{}", id.tail10()),
        name: name.into(),
        name_key: agent_memory_core::text::name_key(name),
        disambig: String::new(),
        kind: kind.into(),
        is_self: false,
        aliases: vec![],
        identities: vec![],
        summary: None,
        trust: Trust::Agent,
        created_at: 0,
        updated_at: 0,
    }
}

fn current(now: i64) -> MemoryQuery {
    MemoryQuery::new(MemoryFilter::current(now))
}

fn ops(at: i64, key: Option<&str>) -> OpsEntry {
    OpsEntry {
        at,
        op: "remember".into(),
        caller: "dev_1".into(),
        session: None,
        affected: vec!["x".into()],
        idempotency_key: key.map(str::to_string),
        input_hash: key.map(|_| "h1".to_string()),
        result: "ok".into(),
        response: key.map(|_| vec![1, 2, 3, 0, 255]),
    }
}
