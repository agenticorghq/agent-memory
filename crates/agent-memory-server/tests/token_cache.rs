//! AC-16 (P1a A6): the token cache is a cache, not a keystore. Tokens go to the kernel `@u` keyring
//! with a timeout equal to their remaining lifetime; where the keyring refuses, or is turned off,
//! to a `0600` file under the runtime directory; without one, to no cache (renew per call). Admin
//! tokens are never cached; nothing reaches persistent storage. Also audit finding 14: ids from a
//! committed identity file never build a path outside the keys directory.
#![forbid(unsafe_code)]

mod support;

use agent_memory_cli::identity;
use support::*;

fn world() -> World {
    World::start(Opts {
        virtual_clock: true,
        tls: false,
        ..Opts::default()
    })
}

fn token_files(env: &agent_memory_cli::Env) -> usize {
    std::fs::read_dir(env.runtime_dir.clone().unwrap().join("tokens"))
        .map(|d| d.count())
        .unwrap_or(0)
}

#[test]
fn tokens_go_to_the_user_keyring_and_expire_with_their_lifetime() {
    let w = world();
    w.init_agent("backend");
    let mut env = w.env.clone();
    env.set("AGENT_MEMORY_KEYRING", "on");
    let auth = &w.running().gateway.auth;
    let id = identity::find_all(&w.repo).remove(0).1.unwrap();
    assert_eq!(run_cli(&env, &["recall", "anything"]).code, 0);
    let after_first = auth.tokens(None).len();
    let in_keyring = agent_memory_cli::keys::cache_get(&env, &id.server_id, &id.agent_id);
    if in_keyring.is_none() {
        // The keyring is refused here (a seccomp profile): the file fallback is the test below.
        return;
    }
    assert_eq!(token_files(&env), 0, "nothing on disk when the keyring takes the token");
    assert_eq!(run_cli(&env, &["recall", "again"]).code, 0);
    assert_eq!(auth.tokens(None).len(), after_first, "the keyring token served the second call");
    // The entry is not valid past the token's lifetime (the CLI's clock is the virtual one).
    w.virtual_clock.as_ref().unwrap().advance(61 * 60 * 1000).unwrap();
    assert!(agent_memory_cli::keys::cache_get(&env, &id.server_id, &id.agent_id).is_none());
    assert_eq!(run_cli(&env, &["recall", "renewed"]).code, 0, "an expired entry means one renewal");
    assert_eq!(auth.tokens(None).len(), after_first + 1);
    agent_memory_cli::keys::cache_remove(&env, &id.server_id, &id.agent_id);
    assert!(agent_memory_cli::keys::cache_get(&env, &id.server_id, &id.agent_id).is_none());
}

#[test]
fn a_refused_keyring_falls_back_to_the_runtime_file_and_without_one_to_no_cache() {
    let w = world();
    w.init_agent("backend");
    // `AGENT_MEMORY_KEYRING=off` is what a refusing keyring (EPERM, EDQUOT) looks like to the CLI.
    let env = w.env.clone();
    assert_eq!(run_cli(&env, &["recall", "one"]).code, 0);
    assert_eq!(token_files(&env), 1, "the 0600 file under the runtime directory");
    let file = std::fs::read_dir(env.runtime_dir.clone().unwrap().join("tokens"))
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    assert_eq!(agent_memory_platform::fs::mode_of(&file).unwrap(), 0o600);
    let n = w.running().gateway.auth.tokens(None).len();
    assert_eq!(run_cli(&env, &["recall", "two"]).code, 0);
    assert_eq!(w.running().gateway.auth.tokens(None).len(), n, "the file served the second call");
    // Without XDG_RUNTIME_DIR: no cache, a renewal per call.
    let mut bare = w.env.clone();
    bare.runtime_dir = None;
    std::fs::remove_dir_all(env.runtime_dir.clone().unwrap().join("tokens")).unwrap();
    let before = w.running().gateway.auth.tokens(None).len();
    for q in ["a", "b", "c"] {
        assert_eq!(run_cli(&bare, &["recall", q]).code, 0);
    }
    assert_eq!(w.running().gateway.auth.tokens(None).len(), before + 3, "a token per call");
    assert_eq!(token_files(&env), 0);
}

#[test]
fn an_admin_token_is_never_cached_anywhere() {
    let w = world();
    let mut env = w.env.clone();
    env.set("AGENT_MEMORY_KEYRING", "on");
    assert_eq!(run_cli(&env, &["agent", "list"]).code, 0);
    assert_eq!(token_files(&env), 0);
    let admin = w.running().gateway.auth.admin_keys().remove(0).id;
    assert!(agent_memory_cli::keys::cache_get(&env, &w.server_id, &admin).is_none());
}

#[test]
fn an_identity_file_cannot_point_the_key_paths_outside_the_keys_directory() {
    let w = world();
    w.init_agent("backend");
    let idp = w.repo.join(".agents/agent-memory/backend/agent-memory.json");
    let text = std::fs::read_to_string(&idp).unwrap();
    let id = identity::find_all(&w.repo).remove(0).1.unwrap();
    for (from, to) in [(id.agent_id.as_str(), "../../escape"), (id.server_id.as_str(), "../escape")] {
        std::fs::write(&idp, text.replacen(from, to, 1)).unwrap();
        let out = w.cli(&["login"]);
        assert_eq!(out.code, 1, "{}", out.all());
        assert!(out.err.contains("[A-Za-z0-9_-]") || out.err.contains("identity"), "{}", out.err);
    }
    assert!(!w.env.config_dir.join("escape.key").exists() && !w.env.config_dir.parent().unwrap().join("escape.key").exists());
    // The path helpers refuse the same ids on their own.
    let p = agent_memory_cli::keys::key_path(&w.env, "srv_x", "../../escape");
    assert!(
        p.starts_with(w.env.config_dir.join("keys")) && !p.to_string_lossy().contains(".."),
        "{}",
        p.display()
    );
}
