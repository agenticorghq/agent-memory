//! Plan tests (storage §10, §15) of the hot queries the E1a engine runs: `EXPLAIN QUERY PLAN` of
//! each query shape, as the backend emits it, on the store schema must use the named index and
//! never scan `memories`, `mentions` or `nodes` in full.
#![forbid(unsafe_code)]

use agent_memory_core::storage::{Backend, JobKind, MigrationPlan, NewStore, StoreId, WriteOpts};
use agent_memory_store_sqlite::{SqliteBackend, SqliteConfig, Step, STORE_STEPS, VECTOR_PAGE};
use rusqlite::Connection;

fn store(tag: &str) -> (std::path::PathBuf, Connection) {
    let (root, c, _) = create_store(tag, STORE_STEPS);
    (root, c)
}

fn create_store(tag: &str, steps: &'static [Step]) -> (std::path::PathBuf, Connection, StoreId) {
    let root = std::env::temp_dir().join(format!("am-plans-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let mut config = SqliteConfig::new(&root);
    config.steps = steps;
    let b = SqliteBackend::open(config).unwrap();
    let id = b
        .create(&NewStore {
            store_id: "st-plan".into(),
            agent: "agt_plan".into(),
            display_name: "Plan".into(),
            settings: vec![],
            created_at: 0,
        })
        .unwrap();
    let dir = std::fs::read_dir(root.join("agents")).unwrap().flatten().next().unwrap().path();
    let c = Connection::open(dir.join("memory.db")).unwrap();
    (root, c, id)
}

fn plan(c: &Connection, sql: &str) -> String {
    let mut st = c.prepare(&format!("EXPLAIN QUERY PLAN {sql}")).unwrap();
    let n = st.parameter_count();
    let params: Vec<i64> = vec![1; n];
    let rows: Vec<String> = st
        .query_map(rusqlite::params_from_iter(params), |r| r.get::<_, String>(3))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    rows.join(" | ")
}

fn assert_plan(c: &Connection, id: &str, sql: &str, index: &str) {
    let p = plan(c, sql);
    assert!(p.contains(index), "{id}: expected {index}, got {p}");
    for t in ["memories", "mentions", "nodes"] {
        let full = format!("SCAN {t}");
        let ok = p.split(" | ").all(|step| !(step.starts_with(&full) && !step.contains("USING")));
        assert!(ok, "{id}: full scan of {t}: {p}");
    }
}

fn claim_sql(kinds: &str) -> String {
    format!(
        "SELECT rid, kind, target, attempts FROM pipeline_jobs
         WHERE state IN (0,1) AND kind IN ({kinds}) AND next_attempt_at <= ?1
           AND (state = 0 OR lease_expires_at <= ?1)
         ORDER BY priority DESC, rid ASC LIMIT ?2"
    )
}

const CLAIM_SEEK: &str = "jobs_ready_by_kind (kind=? AND state=? AND next_attempt_at<?)";

#[test]
fn hot_queries_use_their_indexes() {
    let (root, c) = store("hot");
    // Each of the store's connections makes its own.
    c.execute_batch("CREATE VIRTUAL TABLE temp.memory_fts_places USING fts5vocab(main, memory_fts, instance)")
        .unwrap();
    let h22 = claim_sql("1,2,3,15");
    let cases = [
        (
            // C7b: rules for every recall; with `ORDER BY m.rid` this walked all of `memories`.
            "rules",
            "SELECT rid FROM memories m WHERE m.authority = 4",
            "mem_rules",
        ),
        (
            "H1",
            "SELECT rid FROM nodes WHERE name_key IN (?) AND merged_into IS NULL",
            "nodes_key",
        ),
        (
            "H1 merged (C6b)",
            "SELECT merged_into FROM nodes WHERE name_key IN (?) AND merged_into IS NOT NULL",
            "nodes_merged_key",
        ),
        (
            "merge group (C6b)",
            "SELECT rid FROM nodes WHERE merged_into = ? ORDER BY rid",
            "nodes_merged",
        ),
        ("H2", "SELECT node_rid FROM node_aliases WHERE alias_key IN (?)", "PRIMARY KEY"),
        (
            "H3",
            "SELECT node_rid FROM node_identities WHERE namespace = ? AND external_id = ?",
            "PRIMARY KEY",
        ),
        (
            "H5",
            "SELECT m.rid, m.subject_rid, m.predicate, m.object_rid, m.valid_from, m.valid_to, m.recorded_at, m.trust, m.status
             FROM memories m INDEXED BY mem_edges_out WHERE m.subject_rid = ? AND m.subject_rid IS NOT NULL AND m.status IN (2,3,4)
             AND m.status IN (2,3,4) AND m.valid_from <= ? AND (m.valid_to IS NULL OR m.valid_to > ?) AND m.predicate IN (?)
             ORDER BY m.predicate, m.valid_from DESC, m.rid DESC",
            "mem_edges_out",
        ),
        (
            "H6",
            "SELECT m.rid FROM memories m INDEXED BY mem_edges_in WHERE m.object_rid = ? AND m.object_rid IS NOT NULL
             AND m.status IN (2,3,4) ORDER BY m.predicate, m.valid_from DESC, m.rid DESC",
            "mem_edges_in",
        ),
        (
            "H18",
            "SELECT rid FROM memories m WHERE m.authority = 4 AND m.rule_scope = ? ORDER BY m.rid",
            "mem_rules",
        ),
        (
            "H19",
            "SELECT rid FROM memories m WHERE m.rule_key = ? AND m.status IN (0,2) AND m.valid_to IS NULL",
            "mem_rule_key",
        ),
        ("H22", h22.as_str(), CLAIM_SEEK),
        ("H22 pending", "SELECT count(*) FROM memories WHERE stage < 4", "mem_pending"),
        (
            "H23",
            "SELECT rid FROM memories WHERE text_hash = ? AND status IN (1,2,3,4) ORDER BY rid",
            "mem_dedupe",
        ),
        ("H24", "SELECT rid FROM memories WHERE ref = ? ORDER BY rid", "mem_ref"),
        ("H24 nodes", "SELECT rid FROM nodes WHERE ref = ? ORDER BY rid", "nodes_ref"),
        (
            "H31",
            "SELECT input_hash FROM ops_log WHERE caller = ? AND idempotency_key = ?",
            "ops_idem",
        ),
        (
            "mentions_in",
            "SELECT node_rid, role, at FROM mentions WHERE memory_rid = ? ORDER BY role, node_rid",
            "mentions_memory",
        ),
        ("H30 out", "SELECT from_rid FROM links WHERE from_rid = ?1", "PRIMARY KEY"),
        ("H30 in", "SELECT from_rid FROM links WHERE to_rid = ?1", "links_in"),
        (
            "codes",
            "SELECT rid, code, flags FROM memory_codes WHERE space_id = ? ORDER BY rid",
            "PRIMARY KEY",
        ),
        (
            "H17 rerank",
            "SELECT memory_rid, vec FROM memory_vectors WHERE rid = ? AND space_id = ?",
            "INTEGER PRIMARY KEY",
        ),
        (
            "spans",
            "SELECT target FROM mention_spans WHERE node_rid = ? ORDER BY target, target_rid, start",
            "PRIMARY KEY",
        ),
        (
            "link hints",
            "SELECT about FROM memory_link_hints WHERE memory_rid IN (?)",
            "INTEGER PRIMARY KEY",
        ),
        (
            "H8 exact",
            "SELECT x.node_rid, x.memory_rid, x.role, x.at FROM mentions x JOIN memories m ON m.rid = x.memory_rid
             WHERE x.node_rid = ? AND m.status IN (2,3,4) AND m.valid_from <= ? AND (m.valid_to IS NULL OR m.valid_to > ?)
             ORDER BY x.at DESC, x.memory_rid DESC, x.role LIMIT ?",
            "SEARCH x USING",
        ),
        (
            "H8 fan exact",
            "SELECT count(*) FROM mentions x JOIN memories m ON m.rid = x.memory_rid WHERE x.node_rid = ? AND m.status IN (2,3,4)",
            "SEARCH x USING",
        ),
        (
            "H8 fan (C7b)",
            "SELECT count(*) FROM mentions WHERE node_rid = ? AND current = 1",
            "(node_rid=? AND current=?)",
        ),
        (
            "H8 fan without personal rows (C7b)",
            "SELECT count(*) FROM mentions WHERE node_rid = ? AND current = 1 AND sensitive = 0",
            "SEARCH mentions USING",
        ),
        (
            "H8/H9 ending later (C7b)",
            "SELECT x.memory_rid, x.role, x.at, x.salience FROM memories m INDEXED BY mem_valid_to
               JOIN mentions x ON x.memory_rid = m.rid
             WHERE m.valid_to > ? AND m.status IN (2,3,4) AND x.current = 0 AND x.node_rid IN (?)",
            "mem_valid_to",
        ),
        (
            "H8/H9 staged (C7b)",
            "SELECT x.memory_rid, x.role, x.at, x.salience FROM memories m INDEXED BY mem_staged
               JOIN mentions x ON x.memory_rid = m.rid
             WHERE m.status = 1 AND m.trajectory_id = ? AND x.node_rid IN (?)",
            "mem_staged",
        ),
        (
            "H16 ranked",
            "SELECT doc, col FROM temp.memory_fts_places WHERE term = ?",
            "VIRTUAL TABLE INDEX",
        ),
        (
            "H16 lengths",
            "SELECT sz FROM memory_fts_docsize WHERE id = ?",
            "INTEGER PRIMARY KEY",
        ),
        (
            "H16 window",
            "SELECT rowid, 0.0 FROM memory_fts WHERE memory_fts MATCH ?1 ORDER BY rowid DESC LIMIT ?2",
            "VIRTUAL TABLE INDEX",
        ),
        (
            "H11",
            "SELECT m.rid FROM memories m WHERE m.recorded_at >= ? AND m.status IN (1,2,3,4) AND m.status IN (2,3,4)
             ORDER BY m.recorded_at DESC, m.rid DESC LIMIT ?",
            "mem_recent",
        ),
        (
            "H13",
            "SELECT m.rid FROM memories m WHERE m.salience >= ? AND m.salience >= 0.3 AND m.status IN (2,3,4) AND m.status IN (2,3,4)
             ORDER BY m.salience DESC, m.recorded_at DESC, m.rid DESC LIMIT ?",
            "mem_salient",
        ),
        (
            "standing wishes",
            "SELECT m.rid FROM memories m WHERE m.status IN (3) AND m.valid_from <= ? AND (m.valid_to IS NULL OR m.valid_to > ?)
             AND instr(m.tags, '\"standing-wish\"') > 0 ORDER BY m.valid_from DESC, m.recorded_at DESC, m.ref DESC",
            "mem_standing_wishes",
        ),
        (
            "H16 rows",
            "SELECT rid FROM memories m WHERE m.rid IN (?, ?)",
            "INTEGER PRIMARY KEY",
        ),
    ];
    for (id, sql, index) in cases {
        assert_plan(&c, id, sql, index);
    }
    // A page of a space's vectors must not read and sort the whole space: export and the move to one space read
    // thousands of pages.
    let page = plan(&c, VECTOR_PAGE);
    assert!(page.contains("(space_id=? AND rid>?)") && !page.contains("ORDER BY"), "{page}");
    drop(c);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn upgraded_job_queue_seeks_due_kinds_and_preserves_claim_order() {
    let (root, c, id) = create_store("jobs", &STORE_STEPS[..11]);
    // A model-off archive can have a large set of due Reembed jobs that other workers cannot run.
    c.execute_batch(
        "WITH RECURSIVE n(i) AS (VALUES(1) UNION ALL SELECT i+1 FROM n WHERE i < 2048)
         INSERT INTO pipeline_jobs(kind, target, priority, state, next_attempt_at, created_at)
         SELECT 11, 'm:' || i, 1000, 0, 0, 0 FROM n;
         INSERT INTO pipeline_jobs(rid, kind, target, priority, state, attempts, next_attempt_at,
                                   lease_token, lease_owner, lease_expires_at, created_at)
         VALUES
           (3001,  3, 'm:3001',  90, 0, 0, 100, NULL, NULL, NULL, 0),
           (3002, 14,    'f:1',  90, 1, 2,  99, 'previous', 'old', 100, 0),
           (3003,  2, 'm:3003', 100, 0, 0, 100, NULL, NULL, NULL, 0),
           (3004, 14,    'f:2', 900, 1, 1,  99, 'previous', 'old', 101, 0),
           (3005, 14,    'f:3', 900, 3, 3,  99, NULL, NULL, NULL, 0),
           (3006,  3, 'm:3006', 950, 0, 1, 101, NULL, NULL, NULL, 0),
           (3007,  1, 'm:3007', 975, 1, 1, 101, 'previous', 'old', 99, 0),
           (3008, 14,    'f:4',  10, 0, 0,   0, NULL, NULL, NULL, 0);",
    )
    .unwrap();
    assert_plan(&c, "H22 before migration", &claim_sql("14"), "jobs_ready (state=?)");

    let backend = SqliteBackend::open(SqliteConfig::new(&root)).unwrap();
    let s = backend.open(&id).unwrap();
    assert_eq!(s.schema_version().unwrap(), 11, "the old queue remains servable");
    let migrated = s.migrate(&MigrationPlan { max_steps: 1 }).unwrap();
    assert_eq!((migrated.from, migrated.to), (11, 12));
    assert_eq!(migrated.applied, ["0012_jobs_ready_by_kind"]);

    // EXPLAIN need not refresh another connection's cached pre-migration schema.
    let path = c.path().unwrap().to_owned();
    drop(c);
    let c = Connection::open(path).unwrap();
    for kinds in ["14", "1,2,3,15,5", "1,2,3,15,5,11", "14,3,2,1"] {
        assert_plan(&c, &format!("H22 after migration ({kinds})"), &claim_sql(kinds), CLAIM_SEEK);
    }

    let kinds = [JobKind::ForgetPerson, JobKind::Link, JobKind::Appraise, JobKind::Encode];
    let mut txn = s.write(WriteOpts::default()).unwrap();
    let first = txn.claim("worker", &kinds, 100, 60, 3).unwrap();
    assert_eq!(
        first.iter().map(|lease| (lease.job.0, lease.attempts)).collect::<Vec<_>>(),
        [(3003, 0), (3001, 0), (3002, 2)],
    );
    assert_ne!(first[2].token, "previous");
    txn.commit().unwrap();

    let mut txn = s.write(WriteOpts::default()).unwrap();
    let next = txn.claim("worker", &kinds, 101, 60, 8).unwrap();
    assert_eq!(next.iter().map(|lease| lease.job.0).collect::<Vec<_>>(), [3007, 3006, 3004, 3008]);
    txn.commit().unwrap();
    drop(s);
    drop(backend);
    drop(c);
    let _ = std::fs::remove_dir_all(root);
}

/// C7b: the indexed H8 and H9 shapes read the index in their own order and stop at `LIMIT`: no
/// sort of the node's mentions.
#[test]
fn mention_reads_follow_their_index() {
    let (root, c) = store("mentions");
    for (index, order) in [
        ("mentions_recent", "x.at DESC, x.memory_rid DESC, x.role"),
        ("mentions_salient", "x.salience DESC, x.at DESC, x.memory_rid DESC, x.role"),
    ] {
        let sql = format!(
            "SELECT x.memory_rid, x.role, x.at, x.salience FROM mentions x INDEXED BY {index}
               JOIN memories m ON m.rid = x.memory_rid
             WHERE x.node_rid = ? AND x.current = 1 AND m.status IN (2,3,4) AND m.valid_from <= ?
               AND (m.valid_to IS NULL OR m.valid_to > ?) ORDER BY {order} LIMIT ?"
        );
        let p = plan(&c, &sql);
        assert!(p.contains(index) && p.contains("node_rid=? AND current=?"), "{index}: {p}");
        assert!(!p.contains("TEMP B-TREE"), "{index} sorts: {p}");
    }
    drop(c);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn pending_watch_reads_use_the_deadline_index() {
    let (root, c) = store("watch-schedules");
    let p = plan(
        &c,
        "SELECT w.rid FROM watch_schedules s INDEXED BY watch_schedules_pending
         JOIN watchpoints w ON w.rid = s.watch_rid
         WHERE s.finished = 0 AND s.cancelled = 0 AND s.acknowledged_at IS NULL
           AND s.due_at BETWEEN ?1 AND ?2 AND w.done_at IS NULL
         ORDER BY s.due_at, w.ref, w.rid LIMIT ?3 OFFSET ?4",
    );
    assert!(p.contains("watch_schedules_pending (due_at>? AND due_at<?)"), "{p}");
    assert!(p.contains("SEARCH w USING INTEGER PRIMARY KEY"), "{p}");
    drop(c);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn store_schema_shape() {
    let (root, c) = store("shape");
    let count = |t: &str| -> i64 {
        c.query_row(&format!("SELECT count(*) FROM sqlite_schema WHERE type = '{t}'"), [], |r| r.get(0))
            .unwrap()
    };
    let v: i64 = c.query_row("PRAGMA user_version", [], |r| r.get(0)).unwrap();
    let app: i64 = c.query_row("PRAGMA application_id", [], |r| r.get(0)).unwrap();
    assert_eq!(
        (v, app),
        (13, agent_memory_store_sqlite::APPLICATION_ID),
        "migration 0013 adds the index of the standing wishes"
    );
    for table in [
        "knowledge_clock",
        "memory_knowledge",
        "episode_knowledge",
        "episode_message_knowledge",
        "node_name_versions",
        "evidence_knowledge",
        "assertion_versions",
        "watch_schedules",
    ] {
        let exists: bool = c
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type='table' AND name=?1)",
                [table],
                |r| r.get(0),
            )
            .unwrap();
        assert!(exists, "missing {table}");
    }
    assert!(count("table") >= 40, "tables: {}", count("table"));
    assert!(count("trigger") >= 12, "triggers: {}", count("trigger"));
    let preds: i64 = c
        .query_row("SELECT count(*) FROM predicates WHERE builtin = 1", [], |r| r.get(0))
        .unwrap();
    assert_eq!(preds, agent_memory_core::model::predicates::BUILTIN.len() as i64);
    let mode: String = c.query_row("PRAGMA journal_mode", [], |r| r.get(0)).unwrap();
    assert_eq!(mode, "wal");
    drop(c);
    let _ = std::fs::remove_dir_all(root);
}
