//! A11: the admin management API through the server (interfaces §8.16, storage §12, §14, access
//! §7): `agent export` (the stream and its footer), `agent upload` (chunks, resumable by offset),
//! `agent import` (verified, batched, resumable, policies), `agent detach` and `agent attach`, and
//! the client-side `agent move` between two servers on one machine. Acceptance A1a-5.
#![forbid(unsafe_code)]

mod support;

use agent_memory_core::storage::AgentState;
use agent_memory_proto::v1::{ErrorCode, RecallInput, RememberInput, RequestMeta};
use agent_memory_server::admin_import::{ImportFault, ImportTuning};
use agent_memory_server::gateway::{ConnInfo, Credential, Payload};
use agent_memory_server::BackendChoice;
use prost::Message;
use support::*;

#[path = "a11_admin/erasure.rs"]
mod erasure;

fn world(backend: BackendChoice) -> World {
    World::start(Opts {
        backend,
        tls: true,
        ..Opts::default()
    })
}

fn agent_id(w: &World) -> String {
    agent_memory_cli::identity::find_all(&w.repo).remove(0).1.unwrap().agent_id
}

/// An agent with a few memories, a rule-free mix, and an episode.
fn seed(w: &World, handle: &str) -> String {
    w.init_agent(handle);
    for text in [
        "Ana Ruiz reviews the billing service",
        "Billing rounding is half-even",
        "The deploy script lives in tools/deploy.sh",
        "Ana prefers small pull requests",
    ] {
        assert_eq!(w.cli(&["remember", text, "--about", "Ana Ruiz"]).code, 0, "remember {text}");
    }
    let long = "x ".repeat(1500);
    assert_eq!(w.cli(&["remember", &long]).code, 0);
    let id = agent_id(w);
    settle(w, &id);
    id
}

/// Waits for the background pipeline to finish the agent's memories, so what is exported next is
/// what stays (a stage that moves between two exports is not a difference of the import).
fn settle(w: &World, agent: &str) {
    let t = std::time::Instant::now();
    loop {
        let (_, store) = w
            .running()
            .gateway
            .engine
            .store_manager()
            .active(&agent.to_string())
            .unwrap()
            .unwrap();
        let depth = store.read().unwrap().pipeline_depth().unwrap();
        if depth.pending_memories == 0 && depth.leased_jobs == 0 {
            return;
        }
        assert!(
            t.elapsed() < std::time::Duration::from_secs(20),
            "the pipeline did not settle: {depth:?}"
        );
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
}

fn export_to(w: &World, id: &str, name: &str) -> (std::path::PathBuf, Vec<String>) {
    let path = w.root.join(name);
    let out = w.cli(&["agent", "export", id, "--out", path.to_str().unwrap(), "--episodes", "--vectors"]);
    assert_eq!(out.code, 0, "{}", out.all());
    let text = std::fs::read_to_string(&path).unwrap();
    (path, text.lines().map(str::to_string).collect())
}

fn type_of(line: &str) -> String {
    serde_json::from_str::<serde_json::Value>(line).unwrap()["type"]
        .as_str()
        .unwrap()
        .to_string()
}

#[test]
fn export_streams_the_records_in_order_with_a_footer_hash() {
    let w = world(BackendChoice::Sqlite);
    let id = seed(&w, "coder");
    let (path, lines) = export_to(&w, &id, "e.export");
    assert_eq!(type_of(&lines[0]), "header");
    assert_eq!(type_of(lines.last().unwrap()), "footer");
    // The sections come in the order of storage §14.
    let order = [
        "header",
        "session",
        "node",
        "memory",
        "supersede",
        "link",
        "signal",
        "activation",
        "episode",
        "note",
        "note_delta",
        "watchpoint",
        "core",
        "identity_log",
        "identity_lineage",
        "entity_stats",
        "forget_log",
        "meta",
        "space",
        "vector",
        "tombstone",
        "footer",
    ];
    let mut last = 0;
    for l in &lines {
        let at = order
            .iter()
            .position(|t| *t == type_of(l))
            .unwrap_or_else(|| panic!("unexpected record {l}"));
        assert!(at >= last, "{} after {}", order[at], order[last]);
        last = at;
    }
    // The footer's hash is blake3 of every byte before its line, and its counts are the records'.
    let bytes = std::fs::read(&path).unwrap();
    let footer = lines.last().unwrap();
    let before = bytes.len() - footer.len() - 1;
    let v: serde_json::Value = serde_json::from_str(footer).unwrap();
    assert_eq!(v["blake3"].as_str().unwrap(), blake3::hash(&bytes[..before]).to_hex().as_str());
    assert_eq!(v["counts"]["memory"].as_u64().unwrap(), 5);
    assert!(v["counts"]["node"].as_u64().unwrap() >= 2, "{v}");
    // The header names the agent and what it includes.
    let h: serde_json::Value = serde_json::from_str(&lines[0]).unwrap();
    assert_eq!(h["agent"]["agent_id"].as_str().unwrap(), id);
    assert_eq!(h["includes"]["episodes"], true);
    // To standard output: the stream is the same, the status goes to standard error.
    let again = w.cli(&["agent", "export", &id]);
    assert_eq!(again.code, 0, "{}", again.all());
    assert!(again.out.starts_with("{\"type\":\"header\""), "{}", again.out);
    assert!(again.err.contains("exported"), "{}", again.err);
}

/// The records after the header, compared line by line with the first difference shown.
fn same_records(a: &[String], b: &[String], what: &str) {
    // The footer's hash covers the header, which names the agent and the time: its counts are compared.
    let counts = |l: &String| serde_json::from_str::<serde_json::Value>(l).unwrap()["counts"].clone();
    assert_eq!(counts(a.last().unwrap()), counts(b.last().unwrap()), "{what}: the footer counts");
    let (a, b) = (&a[1..a.len() - 1], &b[1..b.len() - 1]);
    for (i, (x, y)) in a.iter().zip(b).enumerate() {
        if x != y {
            let at = x.bytes().zip(y.bytes()).position(|(p, q)| p != q).unwrap_or(x.len().min(y.len()));
            let ctx = |t: &str| t.get(at.saturating_sub(40)..(at + 60).min(t.len())).unwrap_or("?").to_string();
            panic!("{what}: record {i} differs at byte {at}:\n  {}\n  {}", ctx(x), ctx(y));
        }
    }
    assert_eq!(a.len(), b.len(), "{what}: {} records against {}", a.len(), b.len());
}

#[test]
fn import_creates_a_clone_identical_by_the_deterministic_order_and_policies_work() {
    let w = world(BackendChoice::Sqlite);
    let id = seed(&w, "coder");
    let (path, lines) = export_to(&w, &id, "e.export");
    let p = path.to_str().unwrap();
    let out = w.cli(&["agent", "import", "--path", p, "--as-agent", "clone"]);
    assert_eq!(out.code, 0, "{}", out.all());
    assert!(out.out.contains("imported clone"), "{}", out.out);
    let (_, clone_lines) = export_to(&w, "clone", "c.export");
    same_records(&lines, &clone_lines, "the clone exports the same records");
    // The footer hash differs only if the records differ: the header names the agent.
    // Again: skip changes nothing; fail refuses; overwrite is accepted.
    let again = w.cli(&["agent", "import", "--path", p, "--as-agent", "clone"]);
    assert_eq!(again.code, 0, "{}", again.all());
    assert!(again.out.contains("0 records"), "{}", again.out);
    let refused = w.cli(&["agent", "import", "--path", p, "--as-agent", "clone", "--policy", "fail"]);
    assert_eq!(refused.code, 1, "{}", refused.all());
    assert!(refused.err.contains("conflict"), "{}", refused.err);
    let over = w.cli(&["agent", "import", "--path", p, "--as-agent", "clone", "--policy", "overwrite"]);
    assert_eq!(over.code, 0, "{}", over.all());
    let (_, after) = export_to(&w, "clone", "c2.export");
    same_records(&lines, &after, "after overwrite");
    // A policy that is none of the three.
    let bad = w.cli(&["agent", "import", "--path", p, "--as-agent", "clone", "--policy", "maybe"]);
    assert_eq!(bad.code, 1, "{}", bad.all());
    assert!(bad.err.contains("invalid_input"), "{}", bad.err);
    // The audit says who exported and imported.
    let audit = w.audit();
    assert!(audit.contains("agent_exported") && audit.contains("agent_imported"), "{audit}");
}

#[test]
fn import_refuses_a_bad_footer_a_cut_stream_and_commits_nothing() {
    let w = world(BackendChoice::Sqlite);
    let id = seed(&w, "coder");
    let (_, lines) = export_to(&w, &id, "e.export");
    let write = |name: &str, ls: &[String]| {
        let p = w.root.join(name);
        std::fs::write(&p, ls.join("\n") + "\n").unwrap();
        p
    };
    // A byte changed in a memory's text: the hash no longer matches.
    let mut tampered = lines.clone();
    let at = tampered.iter().position(|l| type_of(l) == "memory").unwrap();
    tampered[at] = tampered[at].replace("billing", "bi11ing");
    // A cut stream: no footer.
    let cut = lines[..lines.len() - 1].to_vec();
    // A wrong count.
    let mut counts = lines.clone();
    let last = counts.len() - 1;
    counts[last] = counts[last].replace("\"memory\":5", "\"memory\":6");
    // A record after the footer; a stream that does not start with a header.
    let mut after = lines.clone();
    after.push(lines[1].clone());
    let headless = lines[1..].to_vec();
    for (name, ls, needle) in [
        ("t.export", &tampered, "hash"),
        ("c.export", &cut, "footer"),
        ("n.export", &counts, "counts"),
        ("a.export", &after, "after the footer"),
        ("h.export", &headless, "header"),
    ] {
        let p = write(name, ls);
        let out = w.cli(&["agent", "import", "--path", p.to_str().unwrap(), "--as-agent", "never"]);
        assert_eq!(out.code, 1, "{name}: {}", out.all());
        assert!(out.err.contains("invalid_input") && out.err.contains(needle), "{name}: {}", out.err);
    }
    // Nothing was committed: the agent was never created.
    let shown = w.cli(&["agent", "show", "never"]);
    assert_eq!(shown.code, 1, "{}", shown.all());
    assert!(shown.err.contains("not_found"), "{}", shown.err);
}

#[test]
fn import_resumes_after_a_kill_at_a_checkpoint_even_with_policy_fail() {
    for (before_checkpoint, policy) in [(false, "skip"), (true, "skip"), (true, "fail")] {
        let mut w = world(BackendChoice::Sqlite);
        let id = seed(&w, "coder");
        let (path, lines) = export_to(&w, &id, "e.export");
        let p = path.to_str().unwrap();
        // Batches of 3 records, killed after the second: a checkpoint is on disk.
        w.running().gateway.set_import_tuning(ImportTuning {
            batch: 3,
            fault: Some(ImportFault {
                after_batches: 2,
                before_checkpoint,
            }),
        });
        let out = w.cli(&["agent", "import", "--path", p, "--as-agent", "resumed", "--policy", policy]);
        assert_eq!(out.code, 1, "{}", out.all());
        assert!(out.err.contains("interrupted"), "{}", out.err);
        let dir = w.layout.root.join("imports");
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1, "one checkpoint");
        // The server dies and comes back; the same import goes on from the checkpoint.
        w.restart();
        let out = w.cli(&["agent", "import", "--path", p, "--as-agent", "resumed", "--policy", policy]);
        assert_eq!(out.code, 0, "{}", out.all());
        assert_eq!(
            std::fs::read_dir(&dir).unwrap().count(),
            0,
            "the checkpoint is gone when it is done"
        );
        let (_, got) = export_to(&w, "resumed", "r.export");
        same_records(&lines, &got, &format!("before_checkpoint={before_checkpoint} policy={policy}"));
    }
}

#[test]
fn upload_is_chunked_and_resumable_by_offset() {
    use agent_memory_core::{ApiError, Caller};
    use agent_memory_proto::v1::{AgentUploadInput, AgentUploadOutput};

    let w = world(BackendChoice::Sqlite);
    let id = seed(&w, "coder");
    let (path, lines) = export_to(&w, &id, "e.export");
    // A file of three chunks: the export repeated its comment-free body is not valid, so pad the
    // upload with a copy of the stream; the server only stores bytes until it is imported.
    let bytes = std::fs::read(&path).unwrap();
    let big: Vec<u8> = bytes.iter().copied().cycle().take(2 * (1 << 20) + 12_345).collect();
    let file = w.root.join("big.bin");
    std::fs::write(&file, &big).unwrap();
    let gw = &w.running().gateway;
    let call = |upload: Option<&str>, offset: u64, data: &[u8], last: bool| -> std::result::Result<AgentUploadOutput, ApiError> {
        let input = AgentUploadInput {
            upload: upload.map(str::to_string),
            offset,
            data: data.to_vec(),
            last,
        };
        let req = request(RequestMeta::default(), &input);
        let reply = gw.call(
            &ConnInfo::in_process(),
            &Credential::Trusted(Caller::admin("adm_test")),
            &method("AgentUpload"),
            Payload::Binary(&req),
        );
        let raw = reply.raw();
        match raw.error {
            Some(e) => Err(ApiError::new(
                ErrorCode::try_from(e.code).unwrap(),
                format!("{} {}", e.message, e.hint),
            )),
            None => Ok(AgentUploadOutput::decode(raw.data.unwrap().as_slice()).unwrap()),
        }
    };
    // The first chunk makes the upload; a gap and a changed retry are conflicts that say what arrived.
    let first = call(None, 0, &big[..(1 << 20)], false).unwrap();
    assert_eq!(first.received, 1 << 20);
    let up = first.upload;
    let gap = call(Some(&up), 2 << 20, &big[..10], false).unwrap_err();
    assert_eq!(gap.code, ErrorCode::Conflict);
    assert!(
        gap.hint.contains("received=1048576") || gap.message.contains("received=1048576"),
        "{gap}"
    );
    let changed = call(Some(&up), 0, &[1, 2, 3], false).unwrap_err();
    assert_eq!(changed.code, ErrorCode::Conflict, "{changed}");
    // The same chunk again is harmless; so is a probe.
    assert_eq!(call(Some(&up), 0, &big[..(1 << 20)], false).unwrap().received, 1 << 20);
    assert_eq!(call(Some(&up), 0, &[], false).unwrap().received, 1 << 20);
    assert_eq!(call(None, 5, &[1], false).unwrap_err().code, ErrorCode::InvalidInput);
    assert_eq!(call(Some("up_zz"), 0, &[], false).unwrap_err().code, ErrorCode::InvalidInput);
    assert_eq!(
        call(Some(&format!("up_{}", "0".repeat(32))), 0, &[], false).unwrap_err().code,
        ErrorCode::NotFound
    );
    // The CLI picks the upload up where it stopped and finishes it.
    let out = w.cli(&["agent", "upload", file.to_str().unwrap(), "--upload", &up]);
    assert_eq!(out.code, 0, "{}", out.all());
    assert!(
        out.out.contains(&up) && out.out.contains(&format!("received {}", big.len())),
        "{}",
        out.out
    );
    let stored = std::fs::read(w.layout.root.join("uploads").join(format!("{up}.export"))).unwrap();
    assert_eq!(stored, big, "the server holds the file");
    // A finished upload takes no more data.
    assert_eq!(call(Some(&up), 0, &[1], false).unwrap_err().code, ErrorCode::Conflict);
    // A whole upload of the stream, then the import by upload id.
    let out = w.cli(&["agent", "upload", path.to_str().unwrap()]);
    assert_eq!(out.code, 0, "{}", out.all());
    let id2 = out.out.split_whitespace().nth(1).unwrap().to_string();
    let out = w.cli(&["agent", "import", "--upload", &id2, "--as-agent", "uploaded"]);
    assert_eq!(out.code, 0, "{}", out.all());
    let (_, got) = export_to(&w, "uploaded", "u.export");
    same_records(&lines, &got, "uploaded");
    assert!(
        !w.layout.root.join("uploads").join(format!("{id2}.export")).exists(),
        "an imported upload is consumed"
    );
}

#[test]
fn detach_then_attach_round_trips_and_archive_restores_from_trash() {
    let w = world(BackendChoice::Sqlite);
    let id = seed(&w, "coder");
    let (_, before) = export_to(&w, &id, "before.export");
    let out = w.cli(&["agent", "detach", &id]);
    assert_eq!(out.code, 0, "{}", out.all());
    let dir = out.out.split_whitespace().last().unwrap().to_string();
    assert!(std::path::Path::new(&dir).join("memory.db").is_file(), "{dir}");
    let shown = w.cli(&["agent", "show", &id]);
    assert!(shown.out.contains("detached"), "{}", shown.all());
    // A detached agent is not served: its own calls and export answer not_found / unavailable.
    let out = w.cli(&["agent", "export", &id]);
    assert_eq!(out.code, 1, "{}", out.all());
    assert!(out.err.contains("not_found"), "{}", out.err);
    assert_eq!(w.cli(&["agent", "detach", &id]).code, 1, "detached twice");
    let out = w.cli(&["agent", "attach", &dir]);
    assert_eq!(out.code, 0, "{}", out.all());
    let (_, after) = export_to(&w, &id, "after.export");
    same_records(&before, &after, "the store is as it was");
    // The agent works again for its own device.
    assert_eq!(w.cli(&["remember", "after the round trip"]).code, 0);
    assert_eq!(w.cli(&["recall", "round trip"]).code, 0);
    // Archive moves it to trash/; attach of that directory restores it (credentials stay revoked).
    assert_eq!(w.cli(&["agent", "delete", &id]).code, 0);
    let trashed = std::fs::read_dir(w.layout.root.join("trash"))
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    let out = w.cli(&["agent", "attach", trashed.to_str().unwrap(), "--agent-id", &id]);
    assert_eq!(out.code, 0, "{}", out.all());
    assert!(w.cli(&["agent", "show", &id]).out.contains("active"));
    let denied = w.cli(&["recall", "round trip"]);
    assert_eq!(denied.code, 1, "{}", denied.all());
    assert!(denied.err.contains("unauthenticated"), "its machines enroll again: {}", denied.err);
    // The memory backend has no files to detach.
    let m = world(BackendChoice::Memory);
    let mid = seed(&m, "coder");
    let out = m.cli(&["agent", "detach", &mid]);
    assert_eq!(out.code, 1, "{}", out.all());
    assert!(out.err.contains("unsupported"), "{}", out.err);
}

#[test]
fn admin_calls_naming_an_archived_agent_answer_not_found() {
    let w = world(BackendChoice::Sqlite);
    let id = seed(&w, "coder");
    let (path, _) = export_to(&w, &id, "e.export");
    assert_eq!(w.cli(&["agent", "delete", &id]).code, 0);
    for args in [
        vec!["agent", "export", id.as_str()],
        vec!["agent", "detach", id.as_str()],
        vec!["agent", "import", "--path", path.to_str().unwrap(), "--as-agent", id.as_str()],
    ] {
        let out = w.cli(&args);
        assert_eq!(out.code, 1, "{args:?}: {}", out.all());
        assert!(out.err.contains("not_found"), "{args:?}: {}", out.err);
    }
    // Agent-scoped calls from an admin credential that name it: `not_found` too.
    for (name, input) in [
        (
            "Recall",
            RecallInput {
                query: Some("billing".into()),
                ..Default::default()
            }
            .encode_to_vec(),
        ),
        (
            "Remember",
            RememberInput {
                text: "x".into(),
                ..Default::default()
            }
            .encode_to_vec(),
        ),
    ] {
        let meta = RequestMeta {
            agent: id.clone(),
            ..Default::default()
        };
        let req = agent_memory_core::dispatch::reply::RawRequest {
            meta: Some(meta),
            input: Some(input),
        }
        .encode_to_vec();
        let admin = Credential::Trusted(agent_memory_core::Caller::admin("adm_test"));
        let reply = w
            .running()
            .gateway
            .call(&ConnInfo::in_process(), &admin, &method(name), Payload::Binary(&req));
        assert_eq!(reply.code, Some(ErrorCode::NotFound), "{name}: {:?}", reply.raw().error);
    }
    // `agent show` and `agent list` still report it, as archived.
    assert!(w.cli(&["agent", "show", &id]).out.contains("archived"));
    assert_eq!(
        w.running().gateway.engine.store_manager().record(&id).unwrap().unwrap().state,
        AgentState::Archived
    );
}

/// Moves `handle`'s agent from `from` to `to` and checks what A1a-5 asks.
fn move_between(from: BackendChoice, to: BackendChoice) {
    let a = world(from);
    let b = world(to);
    let id = seed(&a, "coder");
    let (_, source_lines) = export_to(&a, &id, "source.export");
    // This machine holds the target server's admin key as well (the owner of both).
    let src_keys = b.env.config_dir.join("keys").join(&b.server_id);
    let dst_keys = a.env.config_dir.join("keys").join(&b.server_id);
    std::fs::create_dir_all(&dst_keys).unwrap();
    std::fs::set_permissions(&dst_keys, std::os::unix::fs::PermissionsExt::from_mode(0o700)).unwrap();
    for f in std::fs::read_dir(&src_keys).unwrap().flatten() {
        if f.file_name().to_string_lossy().starts_with("adm_") {
            std::fs::copy(f.path(), dst_keys.join(f.file_name())).unwrap();
        }
    }
    let to_url = format!("tls://{}", b.tls_addr());
    let out = a.cli(&["agent", "move", &id, "--to", &to_url, "--to-pin", &b.pins().join(",")]);
    assert_eq!(out.code, 0, "{}", out.all());
    let block = out
        .out
        .lines()
        .find_map(|l| l.strip_prefix("server: "))
        .expect("the server block")
        .to_string();
    let block: serde_json::Value = serde_json::from_str(&block).unwrap();
    assert_eq!(block["id"].as_str().unwrap(), b.server_id);
    // The agent is archived here, and lives on the target under the same id, record for record.
    assert!(a.cli(&["agent", "show", &id]).out.contains("archived"));
    let mut admin_b = a.env.clone();
    admin_b.set("AGENT_MEMORY_SERVER", &to_url);
    admin_b.set("AGENT_MEMORY_SERVER_PIN", &b.pins().join(","));
    admin_b.set("AGENT_MEMORY_SERVER_ID", &b.server_id);
    let shown = run_cli(&admin_b, &["agent", "show", &id]);
    assert_eq!(shown.code, 0, "{}", shown.all());
    assert!(shown.out.contains(&id) && shown.out.contains("active"), "{}", shown.out);
    let moved = w_export(&admin_b, &id, &a.root.join("moved.export"));
    same_records(&source_lines, &moved, "the same records after the move");
    // The identity file gets the new `server` block, and works against the new server.
    let (file, ident) = {
        let mut all = agent_memory_cli::identity::find_all(&a.repo);
        let (handle, parsed) = all.remove(0);
        (agent_memory_cli::identity::identity_path(&a.repo, &handle), parsed.unwrap())
    };
    let mut ident = ident;
    ident.server_id = block["id"].as_str().unwrap().to_string();
    ident.urls = block["urls"]
        .as_array()
        .unwrap()
        .iter()
        .map(|u| u.as_str().unwrap().to_string())
        .collect();
    ident.pins = block["tls_pins"]
        .as_array()
        .unwrap()
        .iter()
        .map(|u| u.as_str().unwrap().to_string())
        .collect();
    std::fs::write(&file, agent_memory_cli::identity::to_text(&ident)).unwrap();
    assert_eq!(ident.agent_id, id, "the agent id is the same");
    let login = a.cli(&["login"]);
    assert_eq!(login.code, 0, "{}", login.all());
    let recalled = a.cli(&["recall", "billing rounding"]);
    assert_eq!(recalled.code, 0, "{}", recalled.all());
    assert!(recalled.out.contains("half-even"), "{}", recalled.out);
    assert_eq!(a.cli(&["remember", "written on the new server"]).code, 0);
    let audit = a.audit();
    assert!(audit.contains("agent_archived") && audit.contains("agent_exported"), "{audit}");
    assert!(
        b.audit().contains("agent_imported") && b.audit().contains("agent_uploaded"),
        "{}",
        b.audit()
    );
}

fn w_export(env: &agent_memory_cli::Env, id: &str, path: &std::path::Path) -> Vec<String> {
    let out = run_cli(
        env,
        &["agent", "export", id, "--out", path.to_str().unwrap(), "--episodes", "--vectors"],
    );
    assert_eq!(out.code, 0, "{}", out.all());
    std::fs::read_to_string(path).unwrap().lines().map(str::to_string).collect()
}

#[test]
fn agent_move_between_two_sqlite_servers_keeps_the_agent_id() {
    move_between(BackendChoice::Sqlite, BackendChoice::Sqlite);
}

#[test]
fn a_memory_server_to_a_sqlite_server_and_back_gives_identical_records() {
    move_between(BackendChoice::Memory, BackendChoice::Sqlite);
    move_between(BackendChoice::Sqlite, BackendChoice::Memory);
}

// ---- round 22: P1b's tables travel with the agent -------------------------------------------------

fn engine_call<I: Message>(w: &World, agent: &str, method: &str, input: I) -> agent_memory_core::Reply {
    let meta = RequestMeta {
        agent: agent.into(),
        ..Default::default()
    };
    let mut req = Vec::new();
    prost::encoding::message::encode(1, &meta, &mut req);
    prost::encoding::message::encode(2, &input, &mut req);
    let r = w
        .running()
        .gateway
        .engine
        .handle(&agent_memory_core::Caller::admin("adm_test"), method, &req);
    assert!(r.ok(), "{method}: {:?}", r.raw().error);
    r
}

fn out<O: Message + Default>(r: &agent_memory_core::Reply) -> O {
    O::decode(r.raw().data.unwrap_or_default().as_slice()).unwrap()
}

/// The identity admin's edits and a revert (B6), a person forgotten (B7), on top of `seed`.
fn seed_identity(w: &World, id: &str) {
    use agent_memory_proto::v1::*;
    engine_call(
        w,
        id,
        "EntityLink",
        EntityLinkInput {
            identity: Some("github:anaruiz".into()),
            name: Some("Ana Ruiz".into()),
            kind: Some("person".into()),
            ..Default::default()
        },
    );
    let edit = |input: IdentityEditInput| out::<IdentityEditOutput>(&engine_call(w, id, "IdentityEdit", input));
    let value = edit(IdentityEditInput {
        facet: Facet::Value as i32,
        text: Some("Correctness over speed where production data is involved.".into()),
        ..Default::default()
    });
    edit(IdentityEditInput {
        facet: Facet::Lesson as i32,
        text: Some("Back up before migrations.".into()),
        ..Default::default()
    });
    edit(IdentityEditInput {
        facet: Facet::Relationship as i32,
        counterpart: Some("github:anaruiz".into()),
        text: Some("Ana Ruiz prefers small PRs.".into()),
        ..Default::default()
    });
    edit(IdentityEditInput {
        r#ref: Some(value.core.unwrap().r#ref),
        text: Some("Correctness over speed, always.".into()),
        reason: "sharper".into(),
        ..Default::default()
    });
    engine_call(
        w,
        id,
        "IdentityRevert",
        IdentityRevertInput {
            change: 4,
            reason: "no".into(),
        },
    );
    engine_call(
        w,
        id,
        "Forget",
        ForgetInput {
            target: Some(forget_input::Target::Person(ForgetPerson {
                person: "github:anaruiz".into(),
                ..Default::default()
            })),
            reason: "asked by Ana Ruiz".into(),
            ..Default::default()
        },
    );
    // `pipeline_depth` counts memory stages, not the forget job: wait for the job's own final commit
    // (its log row `Completed`), or a read here can see the row `Running` (flaky before round 23).
    let t = std::time::Instant::now();
    loop {
        let (_, store) = w.running().gateway.engine.store_manager().active(&id.to_string()).unwrap().unwrap();
        let logs = store.read().unwrap().forget_logs().unwrap();
        if !logs.is_empty() && logs.iter().all(|l| l.state == agent_memory_core::storage::ForgetState::Completed) {
            break;
        }
        assert!(
            t.elapsed() < std::time::Duration::from_secs(20),
            "the forget job did not complete: {logs:?}"
        );
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    settle(w, id);
}

type IdentityView = (String, String, Vec<(u64, String, String)>);

fn identity_view(w: &World, id: &str) -> IdentityView {
    let r = engine_call(w, id, "IdentityShow", agent_memory_proto::v1::IdentityShowInput::default());
    let show: agent_memory_proto::v1::IdentityShowOutput = out(&r);
    let r = engine_call(w, id, "IdentityChanges", agent_memory_proto::v1::IdentityChangesInput::default());
    let feed: agent_memory_proto::v1::IdentityChangesOutput = out(&r);
    let lineage = feed
        .changes
        .iter()
        .map(|c| (c.change, c.etag_after.clone(), format!("{:?}", c.lineage)))
        .collect();
    (show.self_model, show.etag, lineage)
}

fn forget_rows(w: &World, id: &str) -> Vec<String> {
    let (_, store) = w.running().gateway.engine.store_manager().active(&id.to_string()).unwrap().unwrap();
    let r = store.read().unwrap();
    let mut rows: Vec<String> = r
        .forget_logs()
        .unwrap()
        .into_iter()
        .map(|f| format!("{} {:?} {:?} {} {} {}", f.seq, f.label, f.state, f.counts, f.reason, f.requested_by))
        .collect();
    rows.push(format!(
        "{:?} {:?}",
        r.meta_value("forgotten_seq").unwrap(),
        r.meta_value("privacy_epoch").unwrap()
    ));
    rows
}

fn move_identity_between(from: BackendChoice, to: BackendChoice) {
    let a = world(from);
    let b = world(to);
    let id = seed(&a, "coder");
    seed_identity(&a, &id);
    let before = identity_view(&a, &id);
    assert!(!before.0.is_empty() && before.2.len() >= 5, "{before:?}");
    let forgotten = forget_rows(&a, &id);
    assert!(forgotten[0].contains("Person A (forgotten)"), "{forgotten:?}");
    let (_, source_lines) = export_to(&a, &id, "source.export");
    let types: std::collections::BTreeSet<String> = source_lines.iter().map(|l| type_of(l)).collect();
    for t in ["core", "identity_log", "identity_lineage", "entity_stats", "forget_log", "meta"] {
        assert!(types.contains(t), "the stream has {t} records: {types:?}");
    }
    // This machine holds the target server's admin key as well (the owner of both).
    let src_keys = b.env.config_dir.join("keys").join(&b.server_id);
    let dst_keys = a.env.config_dir.join("keys").join(&b.server_id);
    std::fs::create_dir_all(&dst_keys).unwrap();
    std::fs::set_permissions(&dst_keys, std::os::unix::fs::PermissionsExt::from_mode(0o700)).unwrap();
    for f in std::fs::read_dir(&src_keys).unwrap().flatten() {
        if f.file_name().to_string_lossy().starts_with("adm_") {
            std::fs::copy(f.path(), dst_keys.join(f.file_name())).unwrap();
        }
    }
    let to_url = format!("tls://{}", b.tls_addr());
    let moved = a.cli(&["agent", "move", &id, "--to", &to_url, "--to-pin", &b.pins().join(",")]);
    assert_eq!(moved.code, 0, "{}", moved.all());
    // The self-model (text and etag), the change feed with its lineage, and the forget log are the
    // same on the target server.
    settle(&b, &id);
    assert_eq!(identity_view(&b, &id), before, "identity show, changes and lineage after the move");
    assert_eq!(forget_rows(&b, &id), forgotten, "the forget log and its meta keys");
    // The revert ability survives: change 3 (the relationship edit) can still be reverted, from
    // the self-model the source ended with.
    let r = engine_call(
        &b,
        &id,
        "IdentityRevert",
        agent_memory_proto::v1::IdentityRevertInput {
            change: 3,
            reason: "after the move".into(),
        },
    );
    let reverted: agent_memory_proto::v1::IdentityRevertOutput = out(&r);
    assert_eq!(reverted.change.unwrap().etag_before, before.1);
}

#[test]
fn agent_move_keeps_the_self_model_lineage_revert_and_forget_log() {
    move_identity_between(BackendChoice::Sqlite, BackendChoice::Sqlite);
}

#[test]
fn agent_move_keeps_the_self_model_between_a_memory_and_a_sqlite_server() {
    move_identity_between(BackendChoice::Memory, BackendChoice::Sqlite);
    move_identity_between(BackendChoice::Sqlite, BackendChoice::Memory);
}

fn event_lines(lines: &[String]) -> Vec<String> {
    lines.iter().filter(|l| type_of(l) == "event").cloned().collect()
}

/// F10: `agent export --events` carries the event outbox and says so in the header; without it the
/// stream has none; `agent move` carries the events to the target server.
#[test]
fn an_events_flag_exports_the_outbox_and_agent_move_carries_it() {
    let a = world(BackendChoice::Sqlite);
    let b = world(BackendChoice::Sqlite);
    let id = seed(&a, "coder");
    let (_, plain) = export_to(&a, &id, "plain.export");
    let h: serde_json::Value = serde_json::from_str(&plain[0]).unwrap();
    assert_eq!(h["includes"]["events"], false);
    assert!(event_lines(&plain).is_empty(), "no events without the flag");
    let path = a.root.join("events.export");
    let out = a.cli(&["agent", "export", &id, "--out", path.to_str().unwrap(), "--events"]);
    assert_eq!(out.code, 0, "{}", out.all());
    let with: Vec<String> = std::fs::read_to_string(&path).unwrap().lines().map(str::to_string).collect();
    let h: serde_json::Value = serde_json::from_str(&with[0]).unwrap();
    assert_eq!(h["includes"]["events"], true, "the header says so");
    let source_events = event_lines(&with);
    assert!(!source_events.is_empty(), "the outbox of a seeded agent is not empty");
    // The move exports with events and the target holds the same outbox.
    let src_keys = b.env.config_dir.join("keys").join(&b.server_id);
    let dst_keys = a.env.config_dir.join("keys").join(&b.server_id);
    std::fs::create_dir_all(&dst_keys).unwrap();
    std::fs::set_permissions(&dst_keys, std::os::unix::fs::PermissionsExt::from_mode(0o700)).unwrap();
    for f in std::fs::read_dir(&src_keys).unwrap().flatten() {
        if f.file_name().to_string_lossy().starts_with("adm_") {
            std::fs::copy(f.path(), dst_keys.join(f.file_name())).unwrap();
        }
    }
    let to_url = format!("tls://{}", b.tls_addr());
    let moved = a.cli(&["agent", "move", &id, "--to", &to_url, "--to-pin", &b.pins().join(",")]);
    assert_eq!(moved.code, 0, "{}", moved.all());
    let mut admin_b = a.env.clone();
    admin_b.set("AGENT_MEMORY_SERVER", &to_url);
    admin_b.set("AGENT_MEMORY_SERVER_PIN", &b.pins().join(","));
    admin_b.set("AGENT_MEMORY_SERVER_ID", &b.server_id);
    let target = a.root.join("target.export");
    let out = run_cli(&admin_b, &["agent", "export", &id, "--out", target.to_str().unwrap(), "--events"]);
    assert_eq!(out.code, 0, "{}", out.all());
    let target: Vec<String> = std::fs::read_to_string(&target).unwrap().lines().map(str::to_string).collect();
    assert_eq!(
        event_lines(&target),
        source_events,
        "the target holds the source's outbox, record for record"
    );
}
