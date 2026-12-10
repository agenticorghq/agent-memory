//! C4c: the workspace port and its one path validator (architecture §4, ingestion §9.1). The
//! built-in worker and `source read` read `file:` and `repo:` documents only through it, and only
//! under the roots the server's configuration names: `repo:<name>/<path>` resolves under the root
//! whose directory name is `<name>`; `file:///<absolute path>` (or `file:/<path>`) must lie under
//! one of the roots after symlinks are resolved. A path with `..`, a NUL, a directory, a file over
//! [`FILE_MAX`] or text that is not UTF-8 is refused.

use std::path::{Component, Path, PathBuf};

/// The largest document the workspace serves.
pub const FILE_MAX: u64 = 4 * 1024 * 1024;

/// Why a workspace document could not be read; `retryable` when it may read later (a missing file,
/// an I/O error, a file being rewritten), not for a path the validator refuses.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReadError {
    pub message: String,
    pub retryable: bool,
}

impl ReadError {
    fn refused(m: &str) -> Self {
        ReadError {
            message: m.into(),
            retryable: false,
        }
    }
    fn later(m: &str) -> Self {
        ReadError {
            message: m.into(),
            retryable: true,
        }
    }
}

impl std::fmt::Display for ReadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

/// Reads documents for `source read` and the built-in worker.
pub trait Workspace: Send + Sync {
    /// The document's text: `Ok(None)` when the URI is not one this workspace serves (another
    /// scheme, or no root for it), an error when it is but cannot be read safely.
    fn read(&self, uri: &str) -> Result<Option<String>, ReadError>;
}

/// A workspace over directories on this machine.
#[derive(Debug, Clone, Default)]
pub struct Roots {
    /// (directory name, canonical path, path as configured).
    roots: Vec<(String, PathBuf, PathBuf)>,
}

impl Roots {
    /// The roots, canonicalized; a root that does not exist is an error.
    pub fn new<P: AsRef<Path>>(dirs: &[P]) -> Result<Roots, String> {
        let mut roots = Vec::new();
        for d in dirs {
            let d = d.as_ref();
            let c = d.canonicalize().map_err(|e| format!("workspace root {}: {e}", d.display()))?;
            if !c.is_dir() {
                return Err(format!("workspace root {} is not a directory", d.display()));
            }
            let name = c.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
            if name.is_empty() || name.contains('/') {
                return Err(format!("workspace root {} has no directory name", d.display()));
            }
            if roots.iter().any(|(n, _, _): &(String, PathBuf, PathBuf)| *n == name) {
                return Err(format!(
                    "two workspace roots are named {name}: repo:{name}/... would reach only one"
                ));
            }
            roots.push((name, c, d.to_path_buf()));
        }
        Ok(Roots { roots })
    }

    pub fn is_empty(&self) -> bool {
        self.roots.is_empty()
    }

    /// The validated path a URI names, `Ok(None)` when no root serves it.
    pub fn path(&self, uri: &str) -> Result<Option<PathBuf>, ReadError> {
        let (root, rel): (&PathBuf, PathBuf) = if let Some(rest) = uri.strip_prefix("repo:") {
            let (name, rel) = rest.split_once('/').unwrap_or((rest, ""));
            match self.roots.iter().find(|(n, _, _)| n == name) {
                Some((_, r, _)) => (r, PathBuf::from(decode(rel)?)),
                None => return Ok(None),
            }
        } else if let Some(rest) = uri.strip_prefix("file://").or_else(|| uri.strip_prefix("file:")) {
            let p = PathBuf::from(decode(rest)?);
            if !p.is_absolute() {
                return Err(ReadError::refused("a file: URI names an absolute path"));
            }
            if p.components().any(|c| matches!(c, Component::ParentDir | Component::CurDir)) {
                return Err(ReadError::refused("the path leaves the workspace root (.. or .)"));
            }
            // Match the root as configured or as resolved (a root behind a link, /tmp on macOS).
            let hit = self.roots.iter().find_map(|(_, r, conf)| {
                [r, conf]
                    .into_iter()
                    .find_map(|base| p.strip_prefix(base).ok().map(|rel| (r, rel.to_path_buf())))
            });
            match hit {
                Some(h) => h,
                None => return Ok(None),
            }
        } else {
            return Ok(None);
        };
        let rel = rel.as_path();
        if rel.as_os_str().is_empty() {
            return Err(ReadError::refused("the URI names no file"));
        }
        if rel.components().any(|c| !matches!(c, Component::Normal(_))) {
            return Err(ReadError::refused("the path leaves the workspace root (.., . or an absolute part)"));
        }
        let full = root
            .join(rel)
            .canonicalize()
            .map_err(|_| ReadError::later("no such file in the workspace"))?;
        if !full.starts_with(root) {
            return Err(ReadError::refused("the path leaves the workspace root (a link)"));
        }
        Ok(Some(full))
    }
}

/// Percent-decodes a URI path; a NUL or an invalid escape is refused.
fn decode(s: &str) -> Result<String, ReadError> {
    let bad = || ReadError::refused("an invalid path in the URI");
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' {
            let hex = s.get(i + 1..i + 3).ok_or_else(bad)?;
            out.push(u8::from_str_radix(hex, 16).map_err(|_| bad())?);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    let out = String::from_utf8(out).map_err(|_| bad())?;
    if out.contains('\0') {
        return Err(bad());
    }
    Ok(out)
}

impl Workspace for Roots {
    fn read(&self, uri: &str) -> Result<Option<String>, ReadError> {
        let Some(path) = self.path(uri)? else { return Ok(None) };
        let meta = std::fs::metadata(&path).map_err(|_| ReadError::later("the file cannot be read"))?;
        if !meta.is_file() {
            return Err(ReadError::refused("not a file"));
        }
        if meta.len() > FILE_MAX {
            return Err(ReadError::later("the file is over 4 MiB"));
        }
        let bytes = std::fs::read(&path).map_err(|_| ReadError::later("the file cannot be read"))?;
        String::from_utf8(bytes)
            .map(Some)
            .map_err(|_| ReadError::later("the file is not UTF-8 text"))
    }
}

/// The sections of a document: for Markdown (`.md`, `.markdown`, `.mdx`) each ATX heading outside
/// code fences starts one, anchored `#<slug>` (GitHub style; a repeated slug gets `-1`, `-2`, ...),
/// and text before the first heading is `#top`. Other documents have no sections (only `#`). At
/// most 2,000 sections; the rest stay with the last one.
pub fn sections(uri: &str, text: &str) -> Vec<(String, String)> {
    let lower = uri.to_ascii_lowercase();
    let path = lower.split(['?', '#']).next().unwrap_or("");
    if ![".md", ".markdown", ".mdx"].iter().any(|e| path.ends_with(e)) {
        return vec![];
    }
    let mut out: Vec<(String, String)> = Vec::new();
    let mut cur: Option<(String, String)> = None;
    // The open fence: its character and length.
    let mut fence: Option<(u8, usize)> = None;
    let mut taken: std::collections::HashSet<String> = std::collections::HashSet::new();
    for line in text.split_inclusive('\n') {
        // At most 3 spaces of indent: 4 or more is an indented code block.
        let indent = line.bytes().take_while(|b| *b == b' ').count();
        let t = if indent <= 3 { &line[indent..] } else { "" };
        if let Some((ch, len)) = fence {
            let run = t.bytes().take_while(|b| *b == ch).count();
            if run >= len && t[run..].trim().is_empty() {
                fence = None;
            }
        } else if let Some(f) = open_fence(t) {
            fence = Some(f);
        } else if let Some(title) = heading(t) {
            if out.len() + 1 < crate::write::source_read::CHUNKS_MAX {
                if let Some(c) = cur.take() {
                    push(&mut out, c);
                }
                let base = slug(title);
                let base = if base.is_empty() { "section".to_string() } else { base };
                let mut anchor = format!("#{base}");
                let mut n = 0;
                while taken.contains(&anchor) {
                    n += 1;
                    anchor = format!("#{base}-{n}");
                }
                taken.insert(anchor.clone());
                cur = Some((anchor, line.to_string()));
                continue;
            }
        }
        match &mut cur {
            Some((_, body)) => body.push_str(line),
            None => {
                taken.insert("#top".into());
                cur = Some(("#top".into(), line.to_string()));
            }
        }
    }
    if let Some(c) = cur {
        push(&mut out, c);
    }
    out
}

fn open_fence(t: &str) -> Option<(u8, usize)> {
    let ch = *t.as_bytes().first()?;
    if ch != b'`' && ch != b'~' {
        return None;
    }
    let len = t.bytes().take_while(|b| *b == ch).count();
    (len >= 3).then_some((ch, len))
}

fn push(out: &mut Vec<(String, String)>, c: (String, String)) {
    if !c.1.trim().is_empty() && crate::model::source::valid_anchor(&c.0) {
        out.push(c);
    }
}

/// The title of an ATX heading line (`#` to `######`, then a space).
fn heading(t: &str) -> Option<&str> {
    let level = t.bytes().take_while(|b| *b == b'#').count();
    if !(1..=6).contains(&level) {
        return None;
    }
    let rest = &t[level..];
    if !(rest.starts_with(' ') || rest.starts_with('\t') || rest.trim().is_empty()) {
        return None;
    }
    Some(rest.trim().trim_end_matches('#').trim())
}

/// GitHub's heading slug: lowercase, letters, digits, `-` and `_` kept, spaces to `-`; at most
/// 200 bytes, so an anchor with its suffix stays within 256.
fn slug(title: &str) -> String {
    let mut out = String::new();
    for c in title.to_lowercase().chars() {
        let c = match c {
            ' ' => '-',
            c if c.is_alphanumeric() || c == '-' || c == '_' => c,
            _ => continue,
        };
        if out.len() + c.len_utf8() > 200 {
            break;
        }
        out.push(c);
    }
    out
}

/// The blake3 of a text, as `source read` registers it.
pub fn hash(text: &str) -> String {
    blake3::hash(text.as_bytes()).to_hex().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn markdown_sections_by_heading() {
        let doc = "Intro line.\n# Deploys\nNever on Fridays.\n```\n# not a heading\n```\n## Deploys\nCanary.\n#nospace\n### \n";
        let s = sections("repo:x/docs/handbook.md", doc);
        let anchors: Vec<&str> = s.iter().map(|(a, _)| a.as_str()).collect();
        assert_eq!(anchors, vec!["#top", "#deploys", "#deploys-1", "#section"]);
        let clash = "pre\n# Top\n# Deploys\na\n# Deploys 1\nb\n# Deploys\nc\n````\n```\n# x\n````\n    # indented\n";
        let anchors: Vec<String> = sections("a.md", clash).into_iter().map(|(a, _)| a).collect();
        assert_eq!(anchors, vec!["#top", "#top-1", "#deploys", "#deploys-1", "#deploys-2"]);
        let long = format!("# {}\nx\n", "長".repeat(90));
        let l = sections("a.md", &long);
        assert_eq!(l.len(), 1);
        assert!(l[0].0.len() <= 256);
        assert!(s[1].1.contains("# not a heading"));
        assert!(s[2].1.contains("#nospace"));
        assert!(sections("repo:x/src/main.rs", doc).is_empty());
    }

    #[test]
    fn paths_stay_under_the_roots() {
        let dir = std::env::temp_dir().join(format!("am-ws-{}", std::process::id()));
        let root = dir.join("billing");
        std::fs::create_dir_all(root.join("docs")).unwrap();
        std::fs::write(root.join("docs/a.md"), "# A\nx\n").unwrap();
        std::fs::write(dir.join("secret.txt"), "s").unwrap();
        let ws = Roots::new(&[&root]).unwrap();
        assert_eq!(ws.read("repo:billing/docs/a.md").unwrap().as_deref(), Some("# A\nx\n"));
        let abs = format!("file://{}", root.canonicalize().unwrap().join("docs/a.md").display());
        assert!(ws.read(&abs).unwrap().is_some());
        assert!(ws.read("repo:billing/../secret.txt").is_err());
        assert!(ws.read("repo:billing/docs%2F..%2F..%2Fsecret.txt").is_err());
        assert!(ws.read("repo:billing/docs/missing.md").unwrap_err().retryable);
        assert!(Roots::new(&[&root, &root]).is_err());
        assert!(ws.read("repo:billing/docs").is_err());
        assert_eq!(ws.read("repo:other/a.md").unwrap(), None);
        assert_eq!(ws.read("https://x/a.md").unwrap(), None);
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(dir.join("secret.txt"), root.join("link.txt")).unwrap();
            assert!(ws.read("repo:billing/link.txt").is_err());
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
