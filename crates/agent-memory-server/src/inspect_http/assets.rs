//! The built page: files of one directory, `index.html` for the page's own routes.

use std::path::{Component, Path, PathBuf};

use crate::http::{percent_decode, Response};

/// Memory text is untrusted, so the page runs only its own files and is framed by nobody.
const CSP: &str = "default-src 'self'; img-src 'self' data:; style-src 'self' 'unsafe-inline'; object-src 'none'; \
                   base-uri 'none'; form-action 'self'; frame-ancestors 'none'";

pub struct Assets {
    root: PathBuf,
}

impl Assets {
    pub fn open(dir: &Path) -> Result<Assets, String> {
        let root = dir
            .canonicalize()
            .map_err(|e| format!("inspect_http.static_dir {}: {e}", dir.display()))?;
        if !root.join("index.html").is_file() {
            return Err(format!(
                "inspect_http.static_dir {}: no index.html (build the page first)",
                dir.display()
            ));
        }
        Ok(Assets { root })
    }

    /// The file of a URL path; the page itself for a path without an extension.
    pub fn serve(&self, path: &str) -> Response {
        let page = || self.read(&self.root.join("index.html"));
        let found = match percent_decode(path).as_deref().map(|p| p.trim_start_matches('/')) {
            None => None,
            Some("") => page(),
            Some(rel) => self
                .resolve(rel)
                .and_then(|file| self.read(&file))
                .or_else(|| Path::new(rel).extension().is_none().then(page).flatten()),
        };
        found.unwrap_or_else(|| Response::error(404, "not_found", "no such file"))
    }

    /// A regular file below the root, after links are followed.
    fn resolve(&self, rel: &str) -> Option<PathBuf> {
        let plain = Path::new(rel).components().all(|c| matches!(c, Component::Normal(_)));
        let file = plain.then(|| self.root.join(rel).canonicalize().ok()).flatten()?;
        (file.starts_with(&self.root) && file.is_file()).then_some(file)
    }

    fn read(&self, file: &Path) -> Option<Response> {
        let body = std::fs::read(file).ok()?;
        let content_type = match file.extension().and_then(|e| e.to_str()).unwrap_or("") {
            "html" => "text/html; charset=utf-8",
            "js" | "mjs" => "text/javascript; charset=utf-8",
            "css" => "text/css; charset=utf-8",
            "json" | "map" => "application/json",
            "svg" => "image/svg+xml",
            "png" => "image/png",
            "ico" => "image/x-icon",
            "woff2" => "font/woff2",
            "txt" => "text/plain; charset=utf-8",
            _ => "application/octet-stream",
        };
        // Vite names the files under assets/ by their content.
        let hashed = file.parent().is_some_and(|p| p.ends_with("assets"));
        let cache = if hashed {
            "public, max-age=31536000, immutable"
        } else {
            "no-cache"
        };
        Some(
            Response::body(200, content_type, body)
                .with("Content-Security-Policy", CSP)
                .with("Cache-Control", cache),
        )
    }
}
