//! AC-16 (P1a A6): the token cache is a cache, not a keystore. Tokens go to the kernel `@u` keyring
//! with a timeout equal to their remaining lifetime; where the keyring refuses, or is turned off,
//! to a `0600` file under the runtime directory; without one, to no cache (renew per call). Admin
//! tokens are never cached; nothing reaches persistent storage. Also audit finding 14: ids from a
//! committed identity file never build a path outside the keys directory.
#![forbid(unsafe_code)]

mod support;

use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use agent_memory_cli::{identity, keys, Env};
use agent_memory_platform::{keyring_add, keyring_read, keyring_remove};
use support::*;

fn world() -> World {
    World::start(Opts {
        virtual_clock: true,
        tls: false,
        ..Opts::default()
    })
}

fn token_files(env: &Env) -> Vec<PathBuf> {
    match fs::read_dir(env.runtime_dir.as_ref().unwrap().join("tokens")) {
        Ok(entries) => entries.map(|entry| entry.unwrap().path()).collect(),
        Err(err) if err.kind() == ErrorKind::NotFound => Vec::new(),
        Err(err) => panic!("cannot inspect runtime token directory: {err}"),
    }
}

fn keyring_available(server_id: &str) -> bool {
    // Test the user keyring with a short-lived, non-secret entry unique to this test world.
    // The CLI lookup also reads the fallback file, so it cannot identify the backend in use.
    let desc = format!("agent-memory:test:token-cache:{server_id}");
    let payload = b"keyring availability probe";
    let added = keyring_add(&desc, payload, 30);
    let read = added.as_ref().ok().map(|_| keyring_read(&desc));
    let removed = keyring_remove(&desc);
    match added {
        Ok(()) => {
            removed.expect("remove the keyring probe");
            assert_eq!(read.unwrap().expect("read the keyring probe").as_deref(), Some(payload.as_slice()));
            true
        }
        Err(err)
            if matches!(
                err.kind(),
                ErrorKind::PermissionDenied | ErrorKind::QuotaExceeded | ErrorKind::Unsupported
            ) =>
        {
            false
        }
        Err(err) => panic!("unexpected keyring probe failure: {err}"),
    }
}

fn assert_no_token_on_disk(root: &Path, token: &str, cache_file: Option<&Path>) {
    for entry in fs::read_dir(root).unwrap() {
        let entry = entry.unwrap();
        let path = entry.path();
        let kind = entry.file_type().unwrap();
        if kind.is_dir() {
            assert_no_token_on_disk(&path, token, cache_file);
        } else if kind.is_file() && Some(path.as_path()) != cache_file {
            let bytes = fs::read(&path).unwrap();
            assert!(
                !bytes.windows(token.len()).any(|window| window == token.as_bytes()),
                "access token reached {}",
                path.display()
            );
        }
    }
}

fn run_without_printing_tokens(env: &Env, args: &[&str]) {
    let out = run_cli(env, args);
    let output = out.all();
    assert!(!output.contains("amt_"), "{} printed an access token", args[0]);
    assert_eq!(out.code, 0, "{output}");
}

#[test]
fn tokens_use_the_available_backend_until_expiry_or_logout() {
    let w = world();
    let keyring_available = keyring_available(&w.server_id);
    w.init_agent("backend");
    let mut env = w.env.clone();
    env.set("AGENT_MEMORY_KEYRING", "on");
    let mut keyring_only = env.clone();
    keyring_only.runtime_dir = None;
    let auth = &w.running().gateway.auth;
    let id = identity::find_all(&w.repo).remove(0).1.unwrap();
    let cached = || keys::cache_get(&env, &id.server_id, &id.agent_id);
    let assert_storage = |token: &str| {
        let files = token_files(&env);
        let in_keyring = keys::cache_get(&keyring_only, &id.server_id, &id.agent_id);
        if keyring_available {
            assert!(files.is_empty(), "the user keyring holds the token");
            assert!(in_keyring.is_some_and(|entry| entry.token == token));
        } else {
            assert!(in_keyring.is_none());
            assert_eq!(files.len(), 1, "the runtime directory holds the fallback token");
            assert_eq!(agent_memory_platform::fs::mode_of(&files[0]).unwrap(), 0o600);
        }
        assert_no_token_on_disk(&w.root, token, files.first().map(PathBuf::as_path));
    };

    run_without_printing_tokens(&env, &["recall", "anything"]);
    let first = cached().expect("the first call cached a token");
    assert_storage(&first.token);
    let after_first = auth.tokens(Some(&id.agent_id)).len();
    run_without_printing_tokens(&env, &["recall", "again"]);
    assert_eq!(
        auth.tokens(Some(&id.agent_id)).len(),
        after_first,
        "the cached token served the second call"
    );

    // The entry is not valid past the token's lifetime (the CLI's clock is the virtual one).
    w.virtual_clock.as_ref().unwrap().advance(61 * 60 * 1000).unwrap();
    assert!(cached().is_none());
    run_without_printing_tokens(&env, &["recall", "renewed"]);
    assert_eq!(
        auth.tokens(Some(&id.agent_id)).len(),
        after_first + 1,
        "the expired token was renewed once"
    );
    let renewed = cached().expect("the renewed token is cached");
    assert!(renewed.token != first.token);
    assert_storage(&renewed.token);

    run_without_printing_tokens(&env, &["logout"]);
    assert!(cached().is_none(), "logout removed the cached token");
    assert!(token_files(&env).is_empty());
    assert!(auth.check_token(&renewed.token).is_err(), "logout revoked the token on the server");
    assert_no_token_on_disk(&w.root, &renewed.token, None);
}

#[test]
fn a_disabled_keyring_falls_back_to_the_runtime_file_and_without_one_to_no_cache() {
    let w = world();
    w.init_agent("backend");
    let mut env = w.env.clone();
    env.set("AGENT_MEMORY_KEYRING", "off");
    assert_eq!(run_cli(&env, &["recall", "one"]).code, 0);
    let files = token_files(&env);
    assert_eq!(files.len(), 1, "the 0600 file under the runtime directory");
    assert_eq!(agent_memory_platform::fs::mode_of(&files[0]).unwrap(), 0o600);
    let n = w.running().gateway.auth.tokens(None).len();
    assert_eq!(run_cli(&env, &["recall", "two"]).code, 0);
    assert_eq!(w.running().gateway.auth.tokens(None).len(), n, "the file served the second call");
    // Without XDG_RUNTIME_DIR: no cache, a renewal per call.
    let mut bare = env.clone();
    bare.runtime_dir = None;
    std::fs::remove_dir_all(env.runtime_dir.clone().unwrap().join("tokens")).unwrap();
    let before = w.running().gateway.auth.tokens(None).len();
    for q in ["a", "b", "c"] {
        assert_eq!(run_cli(&bare, &["recall", q]).code, 0);
    }
    assert_eq!(w.running().gateway.auth.tokens(None).len(), before + 3, "a token per call");
    assert!(token_files(&env).is_empty());
}

#[test]
fn an_admin_token_is_never_cached_anywhere() {
    let w = world();
    let mut env = w.env.clone();
    env.set("AGENT_MEMORY_KEYRING", "on");
    assert_eq!(run_cli(&env, &["agent", "list"]).code, 0);
    assert!(token_files(&env).is_empty());
    let admin = w.running().gateway.auth.admin_keys().remove(0).id;
    assert!(keys::cache_get(&env, &w.server_id, &admin).is_none());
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
