//! Part 4: S-PG. Postgres `schema_per_agent` at 100 / 1,000 / 5,000 agents and `shared` with RLS
//! at 5,000 agents (storage §8). One database per scale, so each scale can be measured at any time.
//!
//!   pgspike setup    --db D [--layout per_agent|shared]          extensions, registry, roles, shared tables
//!   pgspike create   --db D --from A --to B                       create agents (DDL in one transaction each)
//!   pgspike catalog  --db D                                       catalog rows and bytes
//!   pgspike populate --db D --agents S --memories M [--layout ..] data in the first S agents
//!   pgspike query    --db D --agents N --populated S [--layout ..] hot-query latency: first touch and warm
//!   pgspike backend  --db D --agents N [--layout ..]              backend memory against schemas touched
//!   pgspike migrate  --db D --agents N                            a trivial migration of every agent schema
//!
//! Connection: Unix socket in data/pg, port 5499 (scripts/pg.sh).

use fleet_durability_spike::*;
use postgres::{Client, NoTls};
use std::time::{Duration, Instant};

const PER_AGENT_DDL: &str = include_str!("../../sql/pg_schema_per_agent.sql");
const SHARED_DDL: &str = include_str!("../../sql/pg_shared.sql");

fn connect(db: &str, user: &str) -> Client {
    let host = std::env::var("PGHOST").unwrap_or_else(|_| format!("{}/data/pg", env!("CARGO_MANIFEST_DIR")));
    Client::connect(&format!("host={host} port=5499 user={user} dbname={db}"), NoTls).unwrap()
}

fn schema(i: usize) -> String {
    format!("am_a_{:012x}", fnv(agent_id(i).as_bytes()) & 0xffff_ffff_ffff)
}

fn backend_rss(c: &mut Client) -> (u64, u64) {
    let pid: i32 = c.query_one("SELECT pg_backend_pid()", &[]).unwrap().get(0);
    let s = std::fs::read_to_string(format!("/proc/{pid}/status")).unwrap_or_default();
    let get = |k: &str| s.lines().find(|l| l.starts_with(k)).and_then(|l| l.split_whitespace().nth(1)).and_then(|x| x.parse().ok()).unwrap_or(0u64);
    (get("VmRSS:"), get("RssAnon:"))
}

fn mem_contexts(c: &mut Client) -> serde_json::Value {
    let r = c
        .query_one(
            "SELECT sum(total_bytes)::bigint, sum(total_bytes) FILTER (WHERE name = 'CacheMemoryContext')::bigint,
                    count(*) FILTER (WHERE name = 'index info')::bigint, sum(total_bytes) FILTER (WHERE name = 'index info')::bigint,
                    count(*) FILTER (WHERE name = 'CachedPlan' OR name = 'CachedPlanSource')::bigint
             FROM pg_backend_memory_contexts",
            &[],
        )
        .unwrap();
    let (rss, anon) = backend_rss(c);
    let g = |i: usize| r.get::<_, Option<i64>>(i).unwrap_or(0);
    serde_json::json!({"contexts_total_kib": g(0) / 1024, "cache_memory_context_kib": g(1) / 1024, "index_info_contexts": g(2),
        "index_info_kib": g(3) / 1024, "plan_contexts": g(4), "backend_rss_kib": rss, "backend_rss_anon_kib": anon})
}

fn cmd_setup(a: &[String]) {
    let db: String = arg(a, "--db", "s100".into());
    let layout: String = arg(a, "--layout", "per_agent".into());
    let mut c = connect("postgres", "postgres");
    let _ = c.simple_query(&format!("CREATE DATABASE {db}"));
    let mut c = connect(&db, "postgres");
    c.batch_execute(
        "CREATE SCHEMA IF NOT EXISTS am_shared; CREATE EXTENSION IF NOT EXISTS vector SCHEMA am_shared;
         CREATE EXTENSION IF NOT EXISTS pg_trgm SCHEMA am_shared; CREATE EXTENSION IF NOT EXISTS btree_gin SCHEMA am_shared;
         CREATE SCHEMA IF NOT EXISTS am_registry;
         CREATE TABLE IF NOT EXISTS am_registry.stores (rid bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY, agent_id text NOT NULL UNIQUE,
           location text NOT NULL UNIQUE, layout text NOT NULL, schema_version int NOT NULL, created_at bigint NOT NULL);",
    )
    .unwrap();
    if layout == "shared" {
        c.batch_execute(&format!("CREATE SCHEMA IF NOT EXISTS am_s; SET search_path TO am_s, am_shared; {SHARED_DDL}")).unwrap();
        let _ = c.batch_execute("CREATE ROLE am_app LOGIN");
        c.batch_execute(
            "GRANT USAGE ON SCHEMA am_s, am_shared, am_registry TO am_app;
             GRANT SELECT, INSERT, UPDATE, DELETE ON ALL TABLES IN SCHEMA am_s TO am_app;
             GRANT SELECT ON ALL TABLES IN SCHEMA am_registry TO am_app;
             GRANT USAGE ON ALL SEQUENCES IN SCHEMA am_s TO am_app;",
        )
        .unwrap();
    }
    println!("setup {db} ({layout}) done");
}

fn cmd_create(a: &[String]) {
    let db: String = arg(a, "--db", "s100".into());
    let from: usize = arg(a, "--from", 0);
    let to: usize = arg(a, "--to", 100);
    let layout: String = arg(a, "--layout", "per_agent".into());
    let mut c = connect(&db, "postgres");
    let mut lat = vec![];
    let t0 = Instant::now();
    let load0 = loadavg().0;
    for i in from..to {
        let s = schema(i);
        let t = Instant::now();
        if layout == "shared" {
            c.execute(
                "INSERT INTO am_registry.stores (agent_id, location, layout, schema_version, created_at) VALUES ($1, $2, 'shared', 1, 0)",
                &[&agent_id(i), &s],
            )
            .unwrap();
        } else {
            let sql = format!(
                "BEGIN; CREATE SCHEMA {s}; SET LOCAL search_path TO {s}, am_shared;\n{PER_AGENT_DDL}\nINSERT INTO am_registry.stores (agent_id, location, layout, schema_version, created_at) VALUES ('{}', '{s}', 'schema_per_agent', 1, 0); COMMIT;",
                agent_id(i)
            );
            c.batch_execute(&sql).unwrap();
        }
        lat.push(t.elapsed());
        if (i + 1) % 500 == 0 {
            eprintln!("{db}: created {} agents, {:.0} s, load {:.1}", i + 1, t0.elapsed().as_secs_f64(), loadavg().0);
        }
    }
    let wall = t0.elapsed();
    let st = stats(&mut lat);
    println!(
        "{}",
        serde_json::json!({"db": db, "layout": layout, "from": from, "to": to, "create_agent": st.json(), "wall_s": wall.as_secs_f64(), "load1_start": load0, "load1_end": loadavg().0})
    );
}

fn cmd_catalog(a: &[String]) {
    let db: String = arg(a, "--db", "s100".into());
    let mut c = connect(&db, "postgres");
    let q = |c: &mut Client, sql: &str| -> i64 { c.query_one(sql, &[]).unwrap().get::<_, i64>(0) };
    let j = serde_json::json!({
        "db": db,
        "agent_schemas": q(&mut c, "SELECT count(*) FROM pg_namespace WHERE nspname LIKE 'am_a_%'"),
        "pg_class_rows": q(&mut c, "SELECT count(*) FROM pg_class"),
        "pg_class_by_kind": c.query("SELECT relkind::text, count(*) FROM pg_class GROUP BY 1 ORDER BY 1", &[]).unwrap().iter().map(|r| format!("{}={}", r.get::<_, String>(0), r.get::<_, i64>(1))).collect::<Vec<_>>(),
        "pg_attribute_rows": q(&mut c, "SELECT count(*) FROM pg_attribute"),
        "pg_depend_rows": q(&mut c, "SELECT count(*) FROM pg_depend"),
        "pg_constraint_rows": q(&mut c, "SELECT count(*) FROM pg_constraint"),
        "pg_index_rows": q(&mut c, "SELECT count(*) FROM pg_index"),
        "pg_type_rows": q(&mut c, "SELECT count(*) FROM pg_type"),
        "catalog_bytes": q(&mut c, "SELECT sum(pg_total_relation_size(c.oid))::bigint FROM pg_class c WHERE c.relnamespace = 'pg_catalog'::regnamespace AND c.relkind = 'r'"),
        "pg_class_bytes": q(&mut c, "SELECT pg_total_relation_size('pg_class')::bigint"),
        "pg_attribute_bytes": q(&mut c, "SELECT pg_total_relation_size('pg_attribute')::bigint"),
        "pg_depend_bytes": q(&mut c, "SELECT pg_total_relation_size('pg_depend')::bigint"),
        "database_bytes": q(&mut c, "SELECT pg_database_size(current_database())::bigint"),
    });
    println!("{}", serde_json::to_string_pretty(&j).unwrap());
}

fn copy(c: &mut Client, sql: &str, data: &str) {
    use std::io::Write;
    let mut w = c.copy_in(sql).unwrap();
    w.write_all(data.as_bytes()).unwrap();
    w.finish().unwrap();
}

fn agent_rows(i: usize, m: usize, shared: Option<i64>) -> (String, String, String) {
    let g = TextGen::new();
    let mut r = Rng::new(500 + i as u64);
    let pre = shared.map(|x| format!("{x}\t")).unwrap_or_default();
    let n_nodes = (m / 10).max(10);
    let (mut nodes, mut mems, mut ments) = (String::new(), String::new(), String::new());
    let t0 = 1_700_000_000_000i64;
    for n in 1..=n_nodes {
        let a = word(500 + (n * 7) % 20_000);
        let b = word(1000 + (n * 13) % 25_000);
        nodes.push_str(&format!("{pre}{n}\t{}\tn-{n:010}\t{a}_{b}_{n}\t{a} {b} {n}\tconcept\t2\t{t0}\t{t0}\n", uuid_like(i as u64, n as u64)));
    }
    let z = Zipf::new(n_nodes, 0.9);
    for k in 1..=m {
        let text = g.gist(&mut r);
        let status = if r.chance(0.08) { 5 } else { 2 };
        let retired = if status == 5 { format!("{}", t0 + k as i64 * 60_000 + 10) } else { "\\N".into() };
        let reason = if status == 5 { "rewritten" } else { "\\N" };
        let nd = 1 + z.sample(&mut r);
        let (s, p, o) = if r.chance(0.3) { (nd.to_string(), PREDICATES[r.below(24) as usize].to_string(), (1 + z.sample(&mut r)).to_string()) } else { ("\\N".into(), "\\N".into(), "\\N".into()) };
        let at = t0 + k as i64 * 60_000;
        mems.push_str(&format!(
            "{pre}{k}\t{}\tm-{k:010}\t3\t2\t1\t3\t{status}\t{reason}\t4\t0\t{text}\t{}\t\t{s}\t{p}\t{o}\t{at}\t{at}\t{retired}\t{:.3}\tdev_x\n",
            uuid_like(i as u64 ^ 0x77, k as u64),
            (fnv(text.as_bytes()) >> 1) as i64,
            r.unit()
        ));
        ments.push_str(&format!("{pre}{nd}\t{k}\t3\t{at}\t0.5\t2\t{}\n", (status != 5) as i32));
    }
    (nodes, mems, ments)
}

fn cmd_populate(a: &[String]) {
    let db: String = arg(a, "--db", "s100".into());
    let n: usize = arg(a, "--agents", 100);
    let m: usize = arg(a, "--memories", 2000);
    let small: usize = arg(a, "--small", 0); // shared: memories for every other agent
    let total_agents: usize = arg(a, "--total", n);
    let layout: String = arg(a, "--layout", "per_agent".into());
    let mut c = connect(&db, "postgres");
    let t0 = Instant::now();
    let cols_n = "rid, id, ref, name, name_key, kind, trust, created_at, updated_at";
    let cols_m = "rid, id, ref, authority, kind, origin, trust, status, retired_reason, stage, tier, text, text_hash, search_extra, subject_rid, predicate, object_rid, valid_from, recorded_at, retired_at, salience, created_by";
    let cols_x = "node_rid, memory_rid, role, at, salience, class, current";
    for i in 0..total_agents {
        let mm = if i < n { m } else { small };
        if mm == 0 {
            continue;
        }
        if layout == "shared" {
            let arid = i as i64 + 1;
            let (nodes, mems, ments) = agent_rows(i, mm, Some(arid));
            copy(&mut c, &format!("COPY am_s.nodes (agent_rid, {cols_n}) FROM STDIN"), &nodes);
            copy(&mut c, &format!("COPY am_s.memories (agent_rid, {cols_m}) FROM STDIN"), &mems);
            copy(&mut c, &format!("COPY am_s.mentions (agent_rid, {cols_x}) FROM STDIN"), &ments);
        } else {
            let s = schema(i);
            let (nodes, mems, ments) = agent_rows(i, mm, None);
            copy(&mut c, &format!("COPY {s}.nodes ({cols_n}) FROM STDIN"), &nodes);
            copy(&mut c, &format!("COPY {s}.memories ({cols_m}) FROM STDIN"), &mems);
            copy(&mut c, &format!("COPY {s}.mentions ({cols_x}) FROM STDIN"), &ments);
            c.batch_execute(&format!("ANALYZE {s}.nodes; ANALYZE {s}.memories; ANALYZE {s}.mentions;")).unwrap();
        }
    }
    if layout == "shared" {
        c.batch_execute("ANALYZE am_s.nodes; ANALYZE am_s.memories; ANALYZE am_s.mentions;").unwrap();
    }
    println!("{}", serde_json::json!({"db": db, "layout": layout, "populated_agents": n, "memories_each": m, "small_each": small, "wall_s": t0.elapsed().as_secs_f64()}));
}

struct Hot {
    per_agent: bool,
}

impl Hot {
    /// One request in the design's transaction shape: BEGIN; SET LOCAL search_path (or am.agent);
    /// H1 + H16 + H8; COMMIT. Returns (request time, H16 time).
    fn request(&self, c: &mut Client, i: usize, r: &mut Rng, g: &TextGen) -> (Duration, Duration) {
        let n = 1 + r.below(200) as i64;
        let key = format!("{} {} {n}", word(500 + (n as usize * 7) % 20_000), word(1000 + (n as usize * 13) % 25_000));
        let mut terms = vec![];
        while terms.len() < 2 {
            let t = g.term(r);
            if t.len() > 3 {
                terms.push(t);
            }
        }
        let q = format!("{} OR {}", terms[0], terms[1]);
        let now = 1_700_000_000_000i64 + 400 * 86_400_000;
        let t = Instant::now();
        let mut tx = c.transaction().unwrap();
        let h16;
        if self.per_agent {
            tx.batch_execute(&format!("SET LOCAL search_path TO {}, am_shared", schema(i))).unwrap();
            tx.query("SELECT rid FROM nodes WHERE name_key = $1 AND disambig = '' AND merged_into IS NULL", &[&key]).unwrap();
            let t1 = Instant::now();
            tx.query(
                "SELECT m.rid, m.ref, m.text, ts_rank_cd(m.search, q) AS score FROM memories m, websearch_to_tsquery('english'::regconfig, $1) q
                 WHERE m.search @@ q AND m.status <> 5 AND (m.valid_to IS NULL OR m.valid_to > $2) ORDER BY score DESC LIMIT 10",
                &[&q, &now],
            )
            .unwrap();
            h16 = t1.elapsed();
            tx.query("SELECT memory_rid, at FROM mentions WHERE node_rid = $1 AND current = 1 ORDER BY at DESC LIMIT 20", &[&n]).unwrap();
        } else {
            let arid = i as i64 + 1;
            tx.batch_execute(&format!("SET LOCAL am.agent = '{arid}'")).unwrap();
            tx.query("SELECT rid FROM am_s.nodes WHERE agent_rid = $1 AND name_key = $2 AND disambig = '' AND merged_into IS NULL", &[&arid, &key]).unwrap();
            let t1 = Instant::now();
            tx.query(
                "SELECT m.rid, m.ref, m.text, ts_rank_cd(m.search, q) AS score FROM am_s.memories m, websearch_to_tsquery('english'::regconfig, $2) q
                 WHERE m.agent_rid = $1 AND m.search @@ q AND m.status <> 5 AND (m.valid_to IS NULL OR m.valid_to > $3) ORDER BY score DESC LIMIT 10",
                &[&arid, &q, &now],
            )
            .unwrap();
            h16 = t1.elapsed();
            tx.query("SELECT memory_rid, at FROM am_s.mentions WHERE agent_rid = $1 AND node_rid = $2 AND current = 1 ORDER BY at DESC LIMIT 20", &[&arid, &n]).unwrap();
        }
        tx.commit().unwrap();
        (t.elapsed(), h16)
    }
}

fn cmd_query(a: &[String]) {
    let db: String = arg(a, "--db", "s100".into());
    let n: usize = arg(a, "--agents", 100);
    let populated: usize = arg(a, "--populated", 100);
    let reqs: usize = arg(a, "--n", 3000);
    let layout: String = arg(a, "--layout", "per_agent".into());
    let first_n: usize = arg(a, "--first", 500);
    let user = if layout == "shared" { "am_app" } else { "postgres" };
    let hot = Hot { per_agent: layout != "shared" };
    let g = TextGen::new();
    let mut r = Rng::new(31);
    let load = wait_for_quiet(1.5, &format!("pg query {db}"));
    // 1. First touch: a fresh backend, each request to an agent it has not served yet.
    let mut c = connect(&db, user);
    let mem0 = mem_contexts(&mut c);
    let (mut ft, mut ft16) = (vec![], vec![]);
    let mut order: Vec<usize> = (0..n).collect();
    for k in (1..n).rev() {
        let j = r.below(k as u64 + 1) as usize;
        order.swap(k, j);
    }
    for &i in order.iter().take(first_n.min(n)) {
        let (t, h) = hot.request(&mut c, i, &mut r, &g);
        ft.push(t);
        ft16.push(h);
    }
    let mem_ft = mem_contexts(&mut c);
    drop(c);
    // 2. Warm: a fresh backend serving the populated agents (agent affinity: a backend serves a
    //    subset), every agent touched once before measuring.
    let mut c = connect(&db, user);
    for i in 0..populated {
        hot.request(&mut c, i, &mut r, &g);
    }
    let (mut w, mut w16) = (vec![], vec![]);
    for _ in 0..reqs {
        let i = r.below(populated as u64) as usize;
        let (t, h) = hot.request(&mut c, i, &mut r, &g);
        w.push(t);
        w16.push(h);
    }
    let mem_w = mem_contexts(&mut c);
    let j = serde_json::json!({
        "db": db, "layout": layout, "agents": n, "populated": populated, "load1": load, "load1_end": loadavg().0,
        "first_touch_request": stats(&mut ft).json(), "first_touch_h16": stats(&mut ft16).json(), "first_touch_agents": first_n.min(n),
        "warm_request": stats(&mut w).json(), "warm_h16": stats(&mut w16).json(),
        "backend_fresh": mem0, "backend_after_first_touch": mem_ft, "backend_after_warm": mem_w,
    });
    println!("{}", serde_json::to_string_pretty(&j).unwrap());
}

fn cmd_backend(a: &[String]) {
    let db: String = arg(a, "--db", "s100".into());
    let n: usize = arg(a, "--agents", 100);
    let mode: String = arg(a, "--mode", "hot".into());
    let g = TextGen::new();
    let mut r = Rng::new(41);
    let mut c = connect(&db, "postgres");
    let hot = Hot { per_agent: true };
    let tables: Vec<String> = c
        .query("SELECT c.relname::text FROM pg_class c WHERE c.relnamespace = $1::text::regnamespace AND c.relkind = 'r' ORDER BY 1", &[&schema(0)])
        .unwrap()
        .iter()
        .map(|x| x.get(0))
        .collect();
    let mut points = vec![serde_json::json!({"touched": 0, "mem": mem_contexts(&mut c)})];
    let marks = [10usize, 100, 250, 500, 1000, 2000, 5000];
    let t0 = Instant::now();
    for i in 0..n {
        if mode == "hot" {
            hot.request(&mut c, i, &mut r, &g);
        } else {
            // Plan a query over every table of the schema: opens each table and all its indexes,
            // as a migration, a dump or an admin sweep on one backend would.
            let mut tx = c.transaction().unwrap();
            tx.batch_execute(&format!("SET LOCAL search_path TO {}, am_shared", schema(i))).unwrap();
            for t in &tables {
                tx.batch_execute(&format!("EXPLAIN SELECT * FROM {t}")).unwrap();
            }
            tx.commit().unwrap();
        }
        if marks.contains(&(i + 1)) || i + 1 == n {
            points.push(serde_json::json!({"touched": i + 1, "elapsed_s": t0.elapsed().as_secs_f64(), "mem": mem_contexts(&mut c)}));
        }
    }
    println!("{}", serde_json::to_string_pretty(&serde_json::json!({"db": db, "mode": mode, "points": points})).unwrap());
}

fn cmd_migrate(a: &[String]) {
    let db: String = arg(a, "--db", "s100".into());
    let n: usize = arg(a, "--agents", 100);
    let mut c = connect(&db, "postgres");
    let load = wait_for_quiet(1.5, &format!("pg migrate {db}"));
    let mut lat = vec![];
    let t0 = Instant::now();
    for i in 0..n {
        let s = schema(i);
        let t = Instant::now();
        let h = (fnv(agent_id(i).as_bytes()) >> 1) as i64;
        c.batch_execute(&format!(
            "BEGIN; SELECT pg_advisory_xact_lock({h}); SET LOCAL search_path TO {s}, am_shared;
             ALTER TABLE memories ADD COLUMN spike_v2 integer;
             UPDATE am_registry.stores SET schema_version = 2 WHERE location = '{s}'; COMMIT;"
        ))
        .unwrap();
        lat.push(t.elapsed());
    }
    let wall = t0.elapsed();
    println!("{}", serde_json::json!({"db": db, "agents": n, "load1": load, "load1_end": loadavg().0, "migrate_schema": stats(&mut lat).json(), "wall_s": wall.as_secs_f64()}));
}

fn main() {
    let a: Vec<String> = std::env::args().collect();
    match a.get(1).map(|s| s.as_str()) {
        Some("setup") => cmd_setup(&a),
        Some("create") => cmd_create(&a),
        Some("catalog") => cmd_catalog(&a),
        Some("populate") => cmd_populate(&a),
        Some("query") => cmd_query(&a),
        Some("backend") => cmd_backend(&a),
        Some("migrate") => cmd_migrate(&a),
        _ => eprintln!("usage: see the header of src/bin/pgspike.rs"),
    }
}
