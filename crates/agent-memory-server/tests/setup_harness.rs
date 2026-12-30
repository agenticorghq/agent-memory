//! `agent-memoryd setup --harness` (I-15's sibling for the edges; plan B4): it shows the change,
//! checks the harness's version, and writes only inside the target repository or the harness's
//! own configuration path. Everything here runs in temporary directories with a fake harness
//! binary; no real home, no real harness.
#![forbid(unsafe_code)]

use std::io::Cursor;
use std::path::{Path, PathBuf};

use agent_memory_server::setup::{run, Harness, Options, Scope};

fn temp_base() -> PathBuf {
    std::env::var_os("TMPDIR")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            let d = std::env::temp_dir();
            if d.as_os_str().is_empty() {
                PathBuf::from("/tmp")
            } else {
                d
            }
        })
}

fn temp(tag: &str) -> PathBuf {
    let d = temp_base().join(format!("amt-setup-{}-{tag}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// A harness binary that prints `version` for `--version`.
fn fake_harness(dir: &Path, name: &str, version: &str) -> PathBuf {
    let p = dir.join(name);
    std::fs::write(&p, format!("#!/bin/sh\necho '{version}'\n")).unwrap();
    std::fs::set_permissions(&p, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    p
}

struct World {
    root: PathBuf,
    repo: PathBuf,
    home: PathBuf,
}

fn world(tag: &str) -> World {
    let root = temp(tag);
    let repo = root.join("repo");
    let home = root.join("home");
    std::fs::create_dir_all(repo.join(".git")).unwrap();
    std::fs::create_dir_all(&home).unwrap();
    World { root, repo, home }
}

impl World {
    fn opts(&self, harness: Harness, version: &str) -> Options {
        // One script per version: rewriting a binary other threads may be about to run is a race.
        let name = format!("harness-{}", version.replace([' ', '(', ')', '.'], "_"));
        let bin = self.root.join(&name);
        if !bin.exists() {
            fake_harness(&self.root, &name, version);
        }
        Options {
            harness,
            scope: Scope::Local,
            repo: self.repo.clone(),
            home: self.home.clone(),
            codex_home: None,
            agent: None,
            yes: true,
            dry_run: false,
            harness_bin: Some(bin),
            skip_version_check: false,
        }
    }

    /// Every file under the world's root, relative, sorted.
    fn files(&self) -> Vec<String> {
        fn walk(d: &Path, root: &Path, out: &mut Vec<String>) {
            for e in std::fs::read_dir(d).unwrap().flatten() {
                let p = e.path();
                if p.file_name().is_some_and(|n| n == ".git") {
                    continue;
                }
                if p.is_dir() {
                    walk(&p, root, out);
                } else {
                    out.push(p.strip_prefix(root).unwrap().to_string_lossy().into_owned());
                }
            }
        }
        let mut v = Vec::new();
        walk(&self.root, &self.root, &mut v);
        v.sort();
        v
    }
}

impl Drop for World {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn go(o: &Options, answer: &str, interactive: bool) -> (i32, String) {
    let mut out = Vec::new();
    let code = run(o, &mut out, &mut Cursor::new(answer.as_bytes().to_vec()), interactive);
    (code, String::from_utf8_lossy(&out).into_owned())
}

#[test]
fn claude_code_hooks_go_into_the_repositorys_local_settings_and_nothing_else_is_written() {
    let w = world("cc");
    let (code, out) = go(&w.opts(Harness::ClaudeCode, "2.0.5 (Claude Code)"), "", false);
    assert_eq!(code, 0, "{out}");
    assert!(
        out.contains("create ")
            && out.contains("PostToolUse (matcher Bash)")
            && out.contains("Stop: agent-memory capture --hook claude-code")
            && out.contains("SessionEnd: agent-memory capture --hook claude-code"),
        "{out}"
    );
    let files = w.files();
    assert_eq!(
        files,
        vec![
            "harness-2_0_5__Claude_Code_".to_string(),
            "repo/.claude/settings.local.json".to_string()
        ],
        "only the harness file is created: {files:?}"
    );
    let v: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(w.repo.join(".claude/settings.local.json")).unwrap()).unwrap();
    assert_eq!(v["hooks"]["PostToolUseFailure"][0]["matcher"], "Bash");
    assert_eq!(
        v["hooks"]["SessionEnd"][0]["hooks"][0]["command"],
        "agent-memory capture --hook claude-code"
    );
    // Again: nothing to change, nothing written.
    let (code, out) = go(&w.opts(Harness::ClaudeCode, "2.0.5 (Claude Code)"), "", false);
    assert_eq!(code, 0);
    assert!(out.contains("nothing to change"), "{out}");
    assert_eq!(w.files().len(), 2, "no backup of an unchanged file");
}

#[test]
fn an_existing_settings_file_is_kept_with_a_backup_and_its_other_keys() {
    let w = world("cc2");
    std::fs::create_dir_all(w.repo.join(".claude")).unwrap();
    std::fs::write(w.repo.join(".claude/settings.json"), r#"{"permissions":{"allow":["Bash(ls)"]}}"#).unwrap();
    let mut o = w.opts(Harness::ClaudeCode, "1.0.113 (Claude Code)");
    o.scope = Scope::Project;
    o.agent = Some("billing".into());
    let (code, out) = go(&o, "", false);
    assert_eq!(code, 0, "{out}");
    assert!(
        out.contains("modify ") && out.contains("--agent billing") && out.contains("no PostToolUseFailure hook"),
        "{out}"
    );
    let now: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(w.repo.join(".claude/settings.json")).unwrap()).unwrap();
    assert_eq!(now["permissions"]["allow"][0], "Bash(ls)");
    assert!(now["hooks"].get("PostToolUseFailure").is_none(), "1.0.x has no such event");
    assert_eq!(
        now["hooks"]["Stop"][0]["hooks"][0]["command"],
        "agent-memory capture --hook claude-code --agent billing"
    );
    assert_eq!(
        now["hooks"]["SessionEnd"][0]["hooks"][0]["command"], "agent-memory capture --hook claude-code --agent billing",
        "SessionEnd has Stop's version threshold: installed on 1.0.113 too"
    );
    let bak = std::fs::read_to_string(w.repo.join(".claude/settings.json.agent-memory.bak")).unwrap();
    assert_eq!(bak, r#"{"permissions":{"allow":["Bash(ls)"]}}"#);
}

#[test]
fn user_scope_writes_the_homes_claude_settings_and_codex_its_config() {
    let w = world("user");
    let mut o = w.opts(Harness::ClaudeCode, "2.1.0 (Claude Code)");
    o.scope = Scope::User;
    assert_eq!(go(&o, "", false).0, 0);
    assert!(w.home.join(".claude/settings.json").is_file());
    assert!(!w.repo.join(".claude").exists());
    let c = w.opts(Harness::Codex, "codex-cli 0.46.0");
    let (code, out) = go(&c, "", false);
    assert_eq!(code, 0, "{out}");
    let toml = std::fs::read_to_string(w.home.join(".codex/config.toml")).unwrap();
    assert_eq!(
        toml,
        "# agent-memory: capture each completed turn\nnotify = [\"agent-memory\", \"capture\", \"--hook\", \"codex\"]\n"
    );
    // CODEX_HOME moves it.
    let mut c2 = w.opts(Harness::Codex, "codex-cli 0.46.0");
    c2.codex_home = Some(w.root.join("codexhome"));
    assert_eq!(go(&c2, "", false).0, 0);
    assert!(w.root.join("codexhome/config.toml").is_file());
}

#[test]
fn another_notify_program_is_never_replaced() {
    let w = world("notify");
    std::fs::create_dir_all(w.home.join(".codex")).unwrap();
    let mine = "notify = [\"python3\", \"/home/me/notify.py\"]\n";
    std::fs::write(w.home.join(".codex/config.toml"), mine).unwrap();
    let (code, out) = go(&w.opts(Harness::Codex, "codex-cli 0.46.0"), "", false);
    assert_eq!(code, 1, "{out}");
    assert!(out.contains("already sets"), "{out}");
    assert_eq!(std::fs::read_to_string(w.home.join(".codex/config.toml")).unwrap(), mine);
}

#[test]
fn an_old_or_unreadable_harness_version_changes_nothing() {
    let w = world("old");
    let (code, out) = go(&w.opts(Harness::ClaudeCode, "0.2.9 (Claude Code)"), "", false);
    assert_eq!(code, 1);
    assert!(out.contains("older than 1.0.38") && out.contains("nothing was changed"), "{out}");
    let (code, out) = go(&w.opts(Harness::ClaudeCode, "who knows"), "", false);
    assert_eq!(code, 1, "{out}");
    let mut missing = w.opts(Harness::ClaudeCode, "2.0.0");
    missing.harness_bin = Some(w.root.join("no-such-binary"));
    assert_eq!(go(&missing, "", false).0, 1);
    assert!(
        w.files().iter().all(|f| f.starts_with("harness")),
        "nothing written: {:?}",
        w.files()
    );
    // The check can be skipped by name.
    let mut skip = w.opts(Harness::ClaudeCode, "who knows");
    skip.skip_version_check = true;
    assert_eq!(go(&skip, "", false).0, 0);
}

#[test]
fn the_change_is_shown_first_and_needs_a_yes() {
    let w = world("ask");
    let mut o = w.opts(Harness::ClaudeCode, "2.0.5");
    o.yes = false;
    // Not a terminal: nothing is applied, and it says how.
    let (code, out) = go(&o, "", false);
    assert_eq!(code, 1);
    assert!(out.contains("PostToolUse") && out.contains("run again with --yes"), "{out}");
    assert!(!w.repo.join(".claude").exists());
    // A terminal that answers no, then yes.
    assert_eq!(go(&o, "n\n", true).0, 1);
    assert!(!w.repo.join(".claude").exists());
    assert_eq!(go(&o, "y\n", true).0, 0);
    assert!(w.repo.join(".claude/settings.local.json").is_file());
    // A dry run writes nothing even with --yes.
    let w2 = world("dry");
    let mut d = w2.opts(Harness::ClaudeCode, "2.0.5");
    d.dry_run = true;
    let (code, out) = go(&d, "", false);
    assert_eq!(code, 0);
    assert!(out.contains("dry run"), "{out}");
    assert!(!w2.repo.join(".claude").exists());
}

#[test]
fn a_symbolic_link_out_of_the_repository_is_not_followed() {
    let w = world("link");
    let outside = w.root.join("outside");
    std::fs::create_dir_all(&outside).unwrap();
    std::os::unix::fs::symlink(&outside, w.repo.join(".claude")).unwrap();
    let (code, out) = go(&w.opts(Harness::ClaudeCode, "2.0.5"), "", false);
    assert_eq!(code, 1, "{out}");
    assert!(out.contains("outside"), "{out}");
    assert!(
        std::fs::read_dir(&outside).unwrap().next().is_none(),
        "nothing written through the link"
    );
}

#[test]
fn a_broken_settings_file_and_a_bad_handle_are_refused_untouched() {
    let w = world("bad");
    std::fs::create_dir_all(w.repo.join(".claude")).unwrap();
    std::fs::write(w.repo.join(".claude/settings.local.json"), "{ nope").unwrap();
    let (code, out) = go(&w.opts(Harness::ClaudeCode, "2.0.5"), "", false);
    assert_eq!(code, 1, "{out}");
    assert_eq!(
        std::fs::read_to_string(w.repo.join(".claude/settings.local.json")).unwrap(),
        "{ nope"
    );
    let mut o = w.opts(Harness::ClaudeCode, "2.0.5");
    o.agent = Some("a;rm -rf ~".into());
    assert_eq!(go(&o, "", false).0, 2);
}

#[test]
fn the_daemon_command_line_reaches_setup() {
    let w = world("cli");
    let bin = fake_harness(&w.root, "codex", "codex-cli 0.46.0");
    let args = |extra: &[&str]| -> Vec<std::ffi::OsString> {
        ["setup", "--harness", "codex", "--home"]
            .iter()
            .map(|s| s.to_string())
            .chain([w.home.to_string_lossy().into_owned()])
            .chain(["--harness-bin".to_string(), bin.to_string_lossy().into_owned()])
            .chain(extra.iter().map(|s| s.to_string()))
            .map(Into::into)
            .collect()
    };
    assert_eq!(agent_memory_server::daemon::run(args(&["--dry-run"])), 0);
    assert!(!w.home.join(".codex").exists());
    assert_eq!(agent_memory_server::daemon::run(args(&["--yes"])), 0);
    assert!(w.home.join(".codex/config.toml").is_file());
    assert_eq!(
        agent_memory_server::daemon::run(["setup".into()].to_vec()),
        2,
        "--harness is required"
    );
}
