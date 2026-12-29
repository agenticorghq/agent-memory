use super::*;

const FULL: &str = r#"
# a comment
[server]
data_root = "~/.local/share/agent-memory"
backend = "sqlite"
durability_mode = "stage"          # trailing comment
listen = ["unix:default", "tls://127.0.0.1:7720"]
max_connections = 1_024

[recall]
deadline_ms = 120
source_tag = false

[embedding]
mirrors = [
  "https://mirror.example/a",
  "https://mirror.example/b",   # two lines
]
download = 'manual'

[model]
salience_weights = { feedback = 0.9, outcome = 0.8, self_report = 0.3 }
decay_base = 0.5
"#;

#[test]
fn the_documented_file_parses_into_typed_values() {
    let c = FileConfig::from_text(FULL, "config.toml").unwrap();
    assert_eq!(c.str("server.backend"), Some("sqlite"));
    assert_eq!(c.int("server.max_connections"), Some(1024));
    assert_eq!(c.int("recall.deadline_ms"), Some(120));
    assert_eq!(c.bool("recall.source_tag"), Some(false));
    assert_eq!(c.strs("embedding.mirrors").unwrap().len(), 2);
    assert_eq!(c.str("embedding.download"), Some("manual"));
    assert_eq!(c.float("model.salience_weights.feedback"), Some(0.9));
    assert_eq!(c.float("model.decay_base"), Some(0.5));
    let (unix, tls) = c.listeners().unwrap().unwrap();
    assert!(unix.is_some() && tls.unwrap().port() == 7720);
}

#[test]
fn a_file_with_the_removed_rerank_keys_still_loads() {
    let c = FileConfig::from_text("[recall]\nrerank = \"auto\"\nrerank_top = 10\nverifier_top = 4\n", "c").unwrap();
    assert_eq!(c.warnings.len(), 2, "{:?}", c.warnings);
    assert!(c.warnings.iter().all(|w| w.contains("AM-ADR-137")), "{:?}", c.warnings);
    assert_eq!(c.int("recall.verifier_top"), Some(4));
}

#[test]
fn unknown_keys_warn_and_known_but_unapplied_keys_say_so() {
    let c = FileConfig::from_text(
        "[recall]\nvector_wait_ms = 5\nwarp = 9\n[stores]\nreaders = 64\n[nothing]\nx = 1\n",
        "c",
    )
    .unwrap();
    let w = c.warnings.join("\n");
    assert!(w.contains("unknown key recall.vector_wait_ms") && w.contains("AM-ADR-81"), "{w}");
    assert!(w.contains("unknown key recall.warp") && w.contains("unknown key nothing.x"), "{w}");
    assert!(w.contains("stores.readers is read but not applied"), "{w}");
    assert_eq!(c.int("stores.readers"), Some(64));
}

#[test]
fn a_bad_value_is_an_error_naming_the_key_and_the_line() {
    for (text, want) in [
        ("[recall]\ndeadline_ms = 5\n", "recall.deadline_ms: 5 is outside 20 to 10000"),
        (
            "\n[recall]\ndeadline_ms = \"fast\"\n",
            "c:3: recall.deadline_ms: expected an integer",
        ),
        (
            "[server]\nbackend = \"mysql\"\n",
            "server.backend: \"mysql\" is not one of sqlite, postgres",
        ),
        ("[auth]\nagent_token_minutes = 2000\n", "auth.agent_token_minutes"),
        ("[embedding]\nmirrors = \"x\"\n", "embedding.mirrors: expected a list of strings"),
        ("[recall]\nembed_first = 1\n", "recall.embed_first: expected true or false"),
        ("[recall]\ndeadline_ms = 30\ndeadline_ms = 40\n", "set twice"),
        ("[recall\n", "table header"),
        ("[recall]\ndeadline_ms 30\n", "expected ="),
        ("[recall]\ndeadline_ms = \n", "value is missing"),
        (
            "[model]\nsalience_weights = { feedback = 2.0 }\n",
            "model.salience_weights.feedback",
        ),
        ("[server]\nlisten = [\"http://x\"]\n", ""),
    ] {
        match FileConfig::from_text(text, "c") {
            Err(e) => assert!(e.contains(want), "{text:?}: {e}"),
            Ok(c) => assert!(c.listeners().is_err(), "{text:?} was accepted"),
        }
    }
}

#[test]
fn the_file_applies_to_the_engine_and_the_limits() {
    let c = FileConfig::from_text(
        "[recall]\ndeadline_ms = 150\nfusion_reserve_ms = 6\nlexical_max_terms = 12\n[limits]\nnotes_max_tokens = 900\n[search]\nfrequent_term_docs = 0.05\n[server]\nmax_connections = 7\nhello_deadline_s = 3\n",
        "c",
    )
    .unwrap();
    let mut e = agent_memory_core::EngineConfig::default();
    c.apply_engine(&mut e);
    assert_eq!(
        (e.recall.deadline_ms, e.recall.fusion_reserve_ms, e.recall.lexical_max_terms),
        (150, 6, Some(12))
    );
    assert!(!e.recall.second_stage_check);
    assert_eq!(e.recall.second_stage_budget_ms, 25);
    let s2 = FileConfig::from_text(
        "[recall]\nsecond_stage_check = true\nsecond_stage_adapter = \"/tmp/s2.bin\"\nsecond_stage_budget_ms = 30\n",
        "c",
    )
    .unwrap();
    s2.apply_engine(&mut e);
    assert!(e.recall.second_stage_check);
    assert_eq!(e.recall.second_stage_budget_ms, 30);
    assert_eq!(
        s2.path("recall.second_stage_adapter"),
        Some(std::path::PathBuf::from("/tmp/s2.bin"))
    );
    assert!(FileConfig::from_text("[recall]\nsecond_stage_budget_ms = 0\n", "c").is_err());
    assert!((e.recall.min_score_ratio - agent_memory_core::config::DEFAULT_MIN_SCORE_RATIO).abs() < 1e-12);
    let tail = FileConfig::from_text("[recall]\nmin_score_ratio = 0.45\n", "c").unwrap();
    tail.apply_engine(&mut e);
    assert!((e.recall.min_score_ratio - 0.45).abs() < 1e-12);
    assert!(FileConfig::from_text("[recall]\nmin_score_ratio = -0.1\n", "c").is_err());
    assert!(FileConfig::from_text("[recall]\nmin_score_ratio = 1.5\n", "c").is_err());
    assert_eq!((e.notes_max_tokens, e.lexical.frequent_docs), (900, 0.05));
    let mut l = crate::conn::Limits::default();
    c.apply_limits(&mut l);
    assert_eq!((l.max_connections, l.hello_deadline.as_secs()), (7, 3));
    assert_eq!(l.max_connections_per_ip, 64, "a key that is absent keeps the default");
}

#[test]
fn a_missing_default_file_is_empty_and_a_named_one_must_exist() {
    let p = std::env::temp_dir().join(format!("am-nocfg-{}.toml", std::process::id()));
    assert!(FileConfig::load(&p, false).unwrap().path.is_none());
    assert!(FileConfig::load(&p, true).is_err());
    std::fs::write(&p, "[recall]\ndeadline_ms = 90\n").unwrap();
    assert_eq!(FileConfig::load(&p, true).unwrap().int("recall.deadline_ms"), Some(90));
    let _ = std::fs::remove_file(p);
}

#[test]
fn saved_facts_are_put_to_the_curator_only_when_asked() {
    let engine = |text: &str| {
        let c = FileConfig::from_text(text, "c").unwrap();
        assert!(c.warnings.is_empty(), "{:?}", c.warnings);
        let mut e = agent_memory_core::EngineConfig::default();
        c.apply_engine(&mut e);
        e
    };
    assert!(!engine("[curator]\nmode = \"local\"\n").check_saved_facts);
    assert!(engine("[curator]\ncheck_saved_facts = true\n").check_saved_facts);
}

#[test]
fn curator_unload_after_minutes_parses_zero_and_positive_and_rejects_negative() {
    let c15 = FileConfig::from_text("[curator]\nmode = \"local\"\nunload_after_minutes = 15\n", "c").unwrap();
    assert_eq!(c15.int("curator.unload_after_minutes"), Some(15));
    assert!(c15.warnings.is_empty(), "{:?}", c15.warnings);
    let c0 = FileConfig::from_text("[curator]\nmode = \"local\"\nunload_after_minutes = 0\n", "c").unwrap();
    assert_eq!(c0.int("curator.unload_after_minutes"), Some(0));
    assert!(FileConfig::from_text("[curator]\nunload_after_minutes = -1\n", "c").is_err());

    let e0 = FileConfig::from_text("[embedding]\nunload_after_minutes = 0\n", "c").unwrap();
    assert_eq!(e0.int("embedding.unload_after_minutes"), Some(0));
    assert!(e0.warnings.is_empty(), "{:?}", e0.warnings);
    assert!(FileConfig::from_text("[embedding]\nunload_after_minutes = -1\n", "c").is_err());
}

#[test]
fn mcp_http_table_parses_and_validates_loopback_rule() {
    let ok = FileConfig::from_text(
        "[mcp_http]\nlisten = \"127.0.0.1:7721\"\ntls = false\nallowed_origins = [\"https://app.example\"]\npublic_url = \"https://mem.example\"\noauth_issuer = \"https://auth.example\"\n",
        "c",
    )
    .unwrap();
    assert!(ok.warnings.is_empty(), "{:?}", ok.warnings);
    let cfg = crate::mcp_http::McpHttpConfig::from_file(&ok).unwrap().unwrap();
    assert!(!cfg.tls);
    assert_eq!(cfg.listen.port(), 7721);

    let bad = FileConfig::from_text("[mcp_http]\nlisten = \"0.0.0.0:7721\"\ntls = false\n", "c").unwrap();
    assert!(crate::mcp_http::McpHttpConfig::from_file(&bad).is_err());
}

#[test]
fn serve_config_falls_back_to_data_root_and_warns_on_duplicate() {
    let dir = std::env::temp_dir().join(format!("am-cfg-fb-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let xdg = dir.join("xdg.toml");
    let data = dir.join("data.toml");

    // Neither exists -> defaults with no path.
    let empty = FileConfig::load_with_fallback(&xdg, false, &data).unwrap();
    assert!(empty.path.is_none());

    // Only data_root/config.toml exists -> loaded as fallback.
    std::fs::write(&data, "[embedding]\nunload_after_minutes = 0\nquery_threads = 1\n").unwrap();
    let fb = FileConfig::load_with_fallback(&xdg, false, &data).unwrap();
    assert_eq!(fb.path.as_deref(), Some(data.as_path()));
    assert_eq!(fb.int("embedding.unload_after_minutes"), Some(0));
    assert_eq!(fb.int("embedding.query_threads"), Some(1));
    assert!(fb.warnings.is_empty(), "{:?}", fb.warnings);

    // Both exist -> loads primary and warns explicitly about the ignored data_root file.
    std::fs::write(&xdg, "[recall]\ndeadline_ms = 120\n").unwrap();
    let both = FileConfig::load_with_fallback(&xdg, false, &data).unwrap();
    assert_eq!(both.path.as_deref(), Some(xdg.as_path()));
    assert_eq!(both.int("recall.deadline_ms"), Some(120));
    assert!(
        both.warnings.iter().any(|w| w.contains("ignoring") && w.contains("data.toml")),
        "{:?}",
        both.warnings
    );

    let _ = std::fs::remove_dir_all(&dir);
}
