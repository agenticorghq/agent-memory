//! `agent-memoryd setup --harness claude-code|codex` (server and CLI §8, interfaces §8.12):
//! installs the capture hooks. It shows the change first, checks the harness's version, and
//! writes only what the harness reads its hooks from:
//!
//! | Harness | Scope | File |
//! | --- | --- | --- |
//! | Claude Code | `local` (default) | `<repo>/.claude/settings.local.json` (not committed) |
//! | Claude Code | `project` | `<repo>/.claude/settings.json` (committed, shared) |
//! | Claude Code | `user` | `~/.claude/settings.json` |
//! | Codex | (one) | `$CODEX_HOME/config.toml`, else `~/.codex/config.toml` |
//!
//! Nothing else is created or edited. An existing file is copied to `<name>.agent-memory.bak`
//! first (once), and replaced atomically.

use std::io::{BufRead, IsTerminal, Write};
use std::path::{Path, PathBuf};

use crate::hooks::{plan_claude_code, plan_codex, Planned};

/// The oldest Claude Code with command hooks (`PostToolUse`, `Stop`, `SessionEnd`).
pub const CLAUDE_MIN: (u32, u32, u32) = (1, 0, 38);
/// The first Claude Code with the `PostToolUseFailure` event, where a failing command reports its
/// exit status. SPEC: written from the documented hook list, to be confirmed on a developer machine.
pub const CLAUDE_FAILURE_HOOK: (u32, u32, u32) = (2, 0, 0);
/// The oldest Codex with a `notify` program that receives the event as an argument.
pub const CODEX_MIN: (u32, u32, u32) = (0, 1, 0);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Harness {
    ClaudeCode,
    Codex,
}

impl Harness {
    pub fn name(self) -> &'static str {
        match self {
            Harness::ClaudeCode => "claude-code",
            Harness::Codex => "codex",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scope {
    Local,
    Project,
    User,
}

#[derive(Debug, Clone)]
pub struct Options {
    pub harness: Harness,
    pub scope: Scope,
    /// The repository (default: the working directory).
    pub repo: PathBuf,
    /// The user's home (default: `$HOME`).
    pub home: PathBuf,
    /// `$CODEX_HOME`, when set.
    pub codex_home: Option<PathBuf>,
    /// Which agent of the repository the hooks capture for (several agents share a repository).
    pub agent: Option<String>,
    pub yes: bool,
    pub dry_run: bool,
    /// The harness binary whose version is checked (default: `claude` or `codex` on `PATH`).
    pub harness_bin: Option<PathBuf>,
    pub skip_version_check: bool,
}

/// `(major, minor, patch)` from the first dotted number in a `--version` output.
pub fn parse_version(text: &str) -> Option<(u32, u32, u32)> {
    for word in text.split(|c: char| c.is_whitespace() || c == '(' || c == ')') {
        let word = word.trim_start_matches('v');
        let mut nums = word
            .split('.')
            .map(|p| p.chars().take_while(|c| c.is_ascii_digit()).collect::<String>());
        let (Some(a), Some(b), Some(c)) = (nums.next(), nums.next(), nums.next()) else {
            continue;
        };
        if let (Ok(a), Ok(b), Ok(c)) = (a.parse(), b.parse(), c.parse()) {
            return Some((a, b, c));
        }
    }
    None
}

fn on_path(name: &str) -> Option<PathBuf> {
    std::env::var_os("PATH")?
        .to_string_lossy()
        .split(':')
        .map(|d| Path::new(d).join(name))
        .find(|p| p.is_file())
}

/// The installed harness's version, or why it cannot be told.
fn installed_version(o: &Options) -> Result<(u32, u32, u32), String> {
    let (bin, name) = match o.harness {
        Harness::ClaudeCode => ("claude", "Claude Code"),
        Harness::Codex => ("codex", "Codex"),
    };
    let path = o
        .harness_bin
        .clone()
        .or_else(|| on_path(bin))
        .ok_or_else(|| format!("{name} (`{bin}`) is not on PATH, so its version cannot be checked; name it with --harness-bin <path>, or pass --skip-version-check"))?;
    let mut tries = 0;
    let out = loop {
        match std::process::Command::new(&path)
            .arg("--version")
            .stdin(std::process::Stdio::null())
            .output()
        {
            Ok(o) => break o,
            // A binary another process has just finished writing is briefly busy.
            Err(e) if e.kind() == std::io::ErrorKind::ExecutableFileBusy && tries < 20 => {
                tries += 1;
                std::thread::sleep(std::time::Duration::from_millis(25));
            }
            Err(e) => return Err(format!("{} --version failed: {e}", path.display())),
        }
    };
    let text = String::from_utf8_lossy(&out.stdout).into_owned() + &String::from_utf8_lossy(&out.stderr);
    parse_version(&text).ok_or_else(|| format!("{} --version printed no version: {:?}", path.display(), text.trim()))
}

fn at_least(have: (u32, u32, u32), min: (u32, u32, u32)) -> bool {
    have >= min
}

fn dotted(v: (u32, u32, u32)) -> String {
    format!("{}.{}.{}", v.0, v.1, v.2)
}

/// The file the hooks go in.
fn target(o: &Options) -> PathBuf {
    match (o.harness, o.scope) {
        (Harness::ClaudeCode, Scope::Local) => o.repo.join(".claude/settings.local.json"),
        (Harness::ClaudeCode, Scope::Project) => o.repo.join(".claude/settings.json"),
        (Harness::ClaudeCode, Scope::User) => o.home.join(".claude/settings.json"),
        (Harness::Codex, _) => o.codex_home.clone().unwrap_or_else(|| o.home.join(".codex")).join("config.toml"),
    }
}

/// The directory a target may live under: the repository for repository scopes, else the home
/// (or `$CODEX_HOME`).
fn allowed_root(o: &Options) -> PathBuf {
    match (o.harness, o.scope) {
        (Harness::ClaudeCode, Scope::Local | Scope::Project) => o.repo.clone(),
        (Harness::Codex, _) => o.codex_home.clone().unwrap_or_else(|| o.home.clone()),
        _ => o.home.clone(),
    }
}

/// Whether `path` stays under `root` once the directories that exist are resolved (a symbolic
/// link out of the repository or the home is not followed to write there).
fn stays_inside(root: &Path, path: &Path) -> bool {
    match (resolve_existing(root), resolve_existing(path)) {
        (Some(root), Some(real)) => real.starts_with(&root),
        _ => false,
    }
}

/// `path` with the part that exists resolved (links followed) and the rest appended as written.
fn resolve_existing(path: &Path) -> Option<PathBuf> {
    let mut rest = Vec::new();
    let mut ancestor = path.to_path_buf();
    while !ancestor.exists() {
        rest.push(ancestor.file_name()?.to_os_string());
        if !ancestor.pop() {
            return None;
        }
    }
    let mut real = std::fs::canonicalize(&ancestor).ok()?;
    real.extend(rest.iter().rev());
    Some(real)
}

fn valid_handle(h: &str) -> bool {
    (1..=128).contains(&h.len()) && h.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

/// The hook command: the light CLI's own.
fn command_words(o: &Options) -> Vec<String> {
    let mut w: Vec<String> = ["agent-memory", "capture", "--hook", o.harness.name()].map(String::from).to_vec();
    if let Some(a) = &o.agent {
        w.push("--agent".into());
        w.push(a.clone());
    }
    w
}

fn write_atomic(path: &Path, text: &str) -> std::io::Result<()> {
    let dir = path.parent().unwrap_or(Path::new("."));
    std::fs::create_dir_all(dir)?;
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    if path.exists() {
        let bak = dir.join(format!("{name}.agent-memory.bak"));
        if !bak.exists() {
            std::fs::copy(path, &bak)?;
        }
    }
    let tmp = dir.join(format!(".{name}.agent-memory.tmp"));
    std::fs::write(&tmp, text)?;
    if let Ok(meta) = std::fs::metadata(path) {
        let _ = std::fs::set_permissions(&tmp, meta.permissions());
    }
    std::fs::rename(&tmp, path)
}

/// Runs the setup: returns the exit code (0 done or nothing to do, 1 refused or declined).
pub fn run(o: &Options, out: &mut dyn Write, input: &mut dyn BufRead, interactive: bool) -> i32 {
    macro_rules! say {
        ($($a:tt)*) => { let _ = writeln!(out, $($a)*); };
    }
    if let Some(a) = &o.agent {
        if !valid_handle(a) {
            say!("error: --agent takes an agent handle ([A-Za-z0-9_-], 1 to 128 bytes)");
            return 2;
        }
    }
    if !o.repo.is_dir() && matches!((o.harness, o.scope), (Harness::ClaudeCode, Scope::Local | Scope::Project)) {
        say!("error: {} is not a directory: name the repository with --repo", o.repo.display());
        return 2;
    }
    // The harness version first: an unsupported one gets nothing written.
    let mut with_failure_hook = true;
    if o.skip_version_check {
        say!("harness version: not checked (--skip-version-check)");
    } else {
        let min = match o.harness {
            Harness::ClaudeCode => CLAUDE_MIN,
            Harness::Codex => CODEX_MIN,
        };
        match installed_version(o) {
            Ok(v) if at_least(v, min) => {
                say!("harness version: {} {}", o.harness.name(), dotted(v));
                with_failure_hook = o.harness != Harness::ClaudeCode || at_least(v, CLAUDE_FAILURE_HOOK);
                if !with_failure_hook {
                    say!(
                        "note: {} has no PostToolUseFailure hook (from {}), so failing test and build commands are not captured; passing ones and turns are",
                        dotted(v),
                        dotted(CLAUDE_FAILURE_HOOK)
                    );
                }
            }
            Ok(v) => {
                say!(
                    "error: {} {} is older than {}, the first version whose hooks this adapter (claude-code/1, codex/1) reads; nothing was changed",
                    o.harness.name(),
                    dotted(v),
                    dotted(min)
                );
                return 1;
            }
            Err(e) => {
                say!("error: {e}");
                return 1;
            }
        }
    }
    let path = target(o);
    if !stays_inside(&allowed_root(o), &path) {
        say!(
            "error: {} would be outside {}; nothing was changed",
            path.display(),
            allowed_root(o).display()
        );
        return 1;
    }
    let existing = match std::fs::read_to_string(&path) {
        Ok(t) => Some(t),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => {
            say!("error: {}: {e}", path.display());
            return 1;
        }
    };
    let words = command_words(o);
    let planned: Result<Planned, String> = match o.harness {
        Harness::ClaudeCode if with_failure_hook => plan_claude_code(existing.as_deref(), &words.join(" ")),
        Harness::ClaudeCode => without_failure_hook(existing.as_deref(), &words.join(" ")),
        Harness::Codex => plan_codex(existing.as_deref(), &words),
    };
    let plan = match planned {
        Ok(p) => p,
        Err(e) => {
            say!("error: {}: {e}", path.display());
            return 1;
        }
    };
    if plan.unchanged {
        say!(
            "{} already has the {} capture hooks; nothing to change",
            path.display(),
            o.harness.name()
        );
        return 0;
    }
    say!("{} {}:", if existing.is_some() { "modify" } else { "create" }, path.display());
    for l in &plan.added {
        say!("  + {l}");
    }
    say!("the hooks run: {}", words.join(" "));
    if o.dry_run {
        say!("dry run: nothing was written");
        return 0;
    }
    if !o.yes {
        if !interactive {
            say!("not applied: run again with --yes to write this (nothing was changed)");
            return 1;
        }
        let _ = write!(out, "apply? [y/N] ");
        let _ = out.flush();
        let mut answer = String::new();
        let _ = input.read_line(&mut answer);
        if !matches!(answer.trim(), "y" | "Y" | "yes") {
            say!("not applied");
            return 1;
        }
    }
    match write_atomic(&path, &plan.after) {
        Ok(()) => {
            say!("wrote {}", path.display());
            0
        }
        Err(e) => {
            say!("error: {}: {e}", path.display());
            1
        }
    }
}

/// The Claude plan without `PostToolUseFailure` (a harness that lacks the event).
fn without_failure_hook(existing: Option<&str>, command: &str) -> Result<Planned, String> {
    let full = plan_claude_code(existing, command)?;
    let mut v: serde_json::Value = serde_json::from_str(&full.after).map_err(|e| e.to_string())?;
    let had = existing
        .and_then(|t| serde_json::from_str::<serde_json::Value>(t).ok())
        .is_some_and(|e| e["hooks"].get("PostToolUseFailure").is_some());
    if !had {
        if let Some(h) = v["hooks"].as_object_mut() {
            h.remove("PostToolUseFailure");
        }
    }
    let added: Vec<String> = full.added.into_iter().filter(|l| !l.starts_with("PostToolUseFailure")).collect();
    let unchanged = added.is_empty();
    Ok(Planned {
        after: serde_json::to_string_pretty(&v).map_err(|e| e.to_string())? + "\n",
        added,
        unchanged,
    })
}

const HELP: &str = "\
agent-memoryd setup --harness claude-code|codex  install the capture hooks
  --scope local|project|user   Claude Code: .claude/settings.local.json (default), .claude/settings.json, ~/.claude/settings.json
  --repo <dir>                 the repository (default: the working directory)
  --home <dir>                 the user's home (default: $HOME); --codex-home <dir> for Codex's (default: $CODEX_HOME or <home>/.codex)
  --agent <handle>             which agent's memory the hooks capture for (several agents in one repository)
  --yes                        write without asking
  --dry-run                    show the change and write nothing
  --harness-bin <path>         the harness binary whose version is checked
  --skip-version-check         do not run the harness to read its version
It shows the change first and writes only the harness's own hook file (Codex: $CODEX_HOME or ~/.codex/config.toml).
";

/// The command line of `agent-memoryd setup`.
pub fn cli(mut p: lexopt::Parser) -> i32 {
    use lexopt::prelude::*;
    let mut harness = None;
    let mut scope = Scope::Local;
    let mut opts = Options {
        harness: Harness::ClaudeCode,
        scope,
        repo: std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")),
        home: std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default(),
        codex_home: std::env::var_os("CODEX_HOME")
            .map(PathBuf::from)
            .filter(|p| !p.as_os_str().is_empty()),
        agent: None,
        yes: false,
        dry_run: false,
        harness_bin: None,
        skip_version_check: false,
    };
    let usage = |m: &str| {
        eprintln!("agent-memoryd setup: {m}\ntry: agent-memoryd setup --help");
        2
    };
    loop {
        let arg = match p.next() {
            Ok(Some(a)) => a,
            Ok(None) => break,
            Err(e) => return usage(&e.to_string()),
        };
        let r: Result<(), String> = match arg {
            Long("harness") => p
                .value()
                .map_err(|e| e.to_string())
                .and_then(|v| match v.to_string_lossy().as_ref() {
                    "claude-code" => {
                        harness = Some(Harness::ClaudeCode);
                        Ok(())
                    }
                    "codex" => {
                        harness = Some(Harness::Codex);
                        Ok(())
                    }
                    other => Err(format!("--harness takes claude-code or codex, not {other:?}")),
                }),
            Long("scope") => p
                .value()
                .map_err(|e| e.to_string())
                .and_then(|v| match v.to_string_lossy().as_ref() {
                    "local" => {
                        scope = Scope::Local;
                        Ok(())
                    }
                    "project" => {
                        scope = Scope::Project;
                        Ok(())
                    }
                    "user" => {
                        scope = Scope::User;
                        Ok(())
                    }
                    other => Err(format!("--scope takes local, project or user, not {other:?}")),
                }),
            Long("repo") => p.value().map(|v| opts.repo = PathBuf::from(v)).map_err(|e| e.to_string()),
            Long("home") => p
                .value()
                .map(|v| {
                    // An explicit home is the whole truth: the environment's CODEX_HOME does not apply.
                    opts.home = PathBuf::from(v);
                    opts.codex_home = None;
                })
                .map_err(|e| e.to_string()),
            Long("codex-home") => p
                .value()
                .map(|v| opts.codex_home = Some(PathBuf::from(v)))
                .map_err(|e| e.to_string()),
            Long("agent") => p
                .value()
                .map(|v| opts.agent = Some(v.to_string_lossy().into_owned()))
                .map_err(|e| e.to_string()),
            Long("harness-bin") => p
                .value()
                .map(|v| opts.harness_bin = Some(PathBuf::from(v)))
                .map_err(|e| e.to_string()),
            Long("yes") | Short('y') => {
                opts.yes = true;
                Ok(())
            }
            Long("dry-run") => {
                opts.dry_run = true;
                Ok(())
            }
            Long("skip-version-check") => {
                opts.skip_version_check = true;
                Ok(())
            }
            Long("help") | Short('h') => {
                print!("{HELP}");
                return 0;
            }
            other => Err(format!("unexpected {other:?}")),
        };
        if let Err(e) = r {
            return usage(&e);
        }
    }
    let Some(harness) = harness else {
        return usage("--harness claude-code|codex is required");
    };
    opts.harness = harness;
    opts.scope = scope;
    if harness == Harness::Codex && scope != Scope::Local {
        return usage("--scope is a Claude Code option: Codex has one config file");
    }
    let stdin = std::io::stdin();
    let interactive = stdin.is_terminal() && std::io::stdout().is_terminal();
    let mut out = std::io::stdout();
    run(&opts, &mut out, &mut stdin.lock(), interactive)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_are_read_from_the_usual_outputs() {
        assert_eq!(parse_version("1.0.113 (Claude Code)"), Some((1, 0, 113)));
        assert_eq!(parse_version("codex-cli 0.46.0\n"), Some((0, 46, 0)));
        assert_eq!(parse_version("v2.1.3"), Some((2, 1, 3)));
        assert_eq!(parse_version("no version here"), None);
    }

    #[test]
    fn only_handle_characters_reach_the_command_line() {
        assert!(valid_handle("billing_bot-2"));
        assert!(!valid_handle("a b"));
        assert!(!valid_handle("a;rm -rf"));
        assert!(!valid_handle(""));
    }
}
