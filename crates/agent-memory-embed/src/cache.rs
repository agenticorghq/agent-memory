//! The content-addressed model cache (server and CLI §9.3): `<data root>/models/<blake3>/` holds one
//! model's files (`0400`, the directory `0500`), named by the blake3 of its weights (the same hash
//! that names the embedding space). Nothing is ever placed there unverified: files stream into
//! `<data root>/models/.partial/<blake3>/` with their size and blake3 checked as they are written,
//! and the directory is renamed into place atomically when every file of the manifest is complete.
//!
//! The cache needs no network: [`ModelCache::install_from`] installs a directory or a tar archive
//! (`model install --from`), and the downloader (feature `download`) fills the same partial
//! directory.

use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use crate::manifest::{self, Manifest, ModelFile, VerifyError};

/// Why an install or a cache operation failed.
#[derive(Debug)]
pub enum CacheError {
    /// A file of the manifest is not in the source.
    Missing(&'static str),
    /// A file's size is not the pinned size (`found` bytes, or more than expected while streaming).
    Size {
        file: &'static str,
        expected: u64,
        found: u64,
    },
    /// A file's blake3 is not the pinned one.
    Hash {
        file: &'static str,
    },
    Io(String),
    /// The source is not a directory or a tar archive this build reads.
    Source(String),
}

impl std::fmt::Display for CacheError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            CacheError::Missing(n) => write!(f, "model file {n} is not in the source"),
            CacheError::Size { file, expected, found } => write!(f, "model file {file}: {found} bytes, expected {expected}"),
            CacheError::Hash { file } => write!(f, "model file {file}: blake3 does not match the manifest"),
            CacheError::Io(m) => write!(f, "model cache: {m}"),
            CacheError::Source(m) => write!(f, "{m}"),
        }
    }
}

impl std::error::Error for CacheError {}

fn io_err(what: &str, e: io::Error) -> CacheError {
    CacheError::Io(format!("{what}: {}", e.kind()))
}

/// The embedding manifests this build can use, by model name (the default first).
pub fn manifests() -> &'static [&'static Manifest] {
    &[&manifest::GRANITE_R2]
}

/// Auxiliary v2 neural models (System-1 5-class verifiers & System-2 local GGUF curator)
/// managed in the same content-addressed blake3 cache.
pub fn auxiliary_manifests() -> &'static [&'static Manifest] {
    &[
        &manifest::VERIFIER_V5_MULTILINGUAL,
        &manifest::VERIFIER_V5,
        &manifest::VERIFIER_DEEP_V2,
        &manifest::VERIFIER_DEEP_V1,
        &manifest::CURATOR_0_5B_V3_Q8,
        &manifest::CURATOR_0_5B_V2_Q8,
    ]
}

/// The manifest of an embedding model name (eligible for `model use`).
pub fn manifest_by_name(name: &str) -> Option<&'static Manifest> {
    manifests().iter().copied().find(|m| m.model == name)
}

/// Any pinned manifest installable into `<data_root>/models/` (embedder, verifier, or curator).
pub fn installable_manifest(name: &str) -> Option<&'static Manifest> {
    manifests()
        .iter()
        .chain(auxiliary_manifests().iter())
        .copied()
        .find(|m| m.model == name)
}

/// The blake3 that names a model's cache directory: its weights' hash.
pub fn cache_id(m: &Manifest) -> &'static str {
    m.file(manifest::WEIGHTS)
        .or_else(|| m.file(manifest::GGUF_WEIGHTS))
        .map(|f| f.blake3)
        .unwrap_or_default()
}

/// Our `LICENSE` and `NOTICE` for the model (the upstream repository ships neither, server and CLI
/// §9.3): the Apache-2.0 text and the attribution. They ship in the binary, never from a mirror.
pub const MODEL_LICENSE: &str = include_str!("../../../LICENSE");
pub const MODEL_NOTICE: &str = include_str!("../model/NOTICE");

/// What `gc` removed.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct GcReport {
    /// Cache directories removed (by their blake3 names), partial downloads included.
    pub removed: Vec<String>,
    pub bytes: u64,
}

/// `<data root>/models`.
#[derive(Debug, Clone)]
pub struct ModelCache {
    root: PathBuf,
}

impl ModelCache {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// `<root>/<blake3>`: where a model's verified files live.
    pub fn dir_for(&self, m: &Manifest) -> PathBuf {
        self.root.join(cache_id(m))
    }

    /// `<root>/.partial/<blake3>`: where files stream in until the model is complete.
    pub fn partial_dir_for(&self, m: &Manifest) -> PathBuf {
        self.root.join(".partial").join(cache_id(m))
    }

    /// Every file is in place with its pinned size. (The embedder verifies the blake3 of each when
    /// it loads; [`ModelCache::verify_installed`] does so on demand.)
    pub fn is_installed(&self, m: &Manifest) -> bool {
        let d = self.dir_for(m);
        m.files
            .iter()
            .all(|f| fs::metadata(d.join(f.name)).is_ok_and(|x| x.is_file() && x.len() == f.size))
    }

    /// The preferred installed verifier: the newest multilingual one, then the newest English one.
    pub fn preferred_verifier_dir(&self) -> Option<PathBuf> {
        [&manifest::VERIFIER_V5_MULTILINGUAL, &manifest::VERIFIER_V5]
            .into_iter()
            .find(|m| self.is_installed(m))
            .map(|m| self.dir_for(m))
    }

    /// The installed verifier that reads the best memories again ([`crate::deep`]), the newest one first.
    pub fn preferred_deep_verifier_dir(&self) -> Option<PathBuf> {
        [&manifest::VERIFIER_DEEP_V2, &manifest::VERIFIER_DEEP_V1]
            .into_iter()
            .find(|m| self.is_installed(m))
            .map(|m| self.dir_for(m))
    }

    /// Returns the preferred installed local Curator directory, preferring the latest pinned
    /// curator (`curator-0.5b-v3-q8`) and falling back to earlier compatible releases (`v2-q8`).
    pub fn preferred_curator_dir(&self) -> Option<PathBuf> {
        [&manifest::CURATOR_0_5B_V3_Q8, &manifest::CURATOR_0_5B_V2_Q8]
            .into_iter()
            .find(|m| self.is_installed(m))
            .map(|m| self.dir_for(m))
    }

    /// Size and blake3 of every installed file.
    pub fn verify_installed(&self, m: &Manifest) -> Result<(), VerifyError> {
        manifest::verify(m, &self.dir_for(m))
    }

    /// Bytes of the manifest's files already in the partial directory (finished files and `.part`
    /// files), for progress after a restart.
    pub fn partial_bytes(&self, m: &Manifest) -> u64 {
        let d = self.partial_dir_for(m);
        m.files
            .iter()
            .map(|f| {
                fs::metadata(d.join(f.name))
                    .map(|x| x.len())
                    .or_else(|_| fs::metadata(d.join(format!("{}.part", f.name))).map(|x| x.len()))
                    .unwrap_or(0)
            })
            .sum()
    }

    fn make_dirs(&self, m: &Manifest) -> Result<PathBuf, CacheError> {
        let p = self.partial_dir_for(m);
        fs::create_dir_all(&p).map_err(|e| io_err("create the partial directory", e))?;
        Ok(p)
    }

    /// Streams `src` into `dest`, checking the size while it streams (more than `f.size` bytes is
    /// refused at once) and the blake3 at the end. On any failure `dest` is removed.
    fn copy_verified(f: &ModelFile, mut src: impl Read, dest: &Path, done: &mut dyn FnMut(u64)) -> Result<(), CacheError> {
        let r = (|| {
            let mut out = File::create(dest).map_err(|e| io_err("create", e))?;
            let mut hasher = blake3::Hasher::new();
            let mut buf = vec![0u8; 1 << 20];
            let mut total = 0u64;
            loop {
                let n = src.read(&mut buf).map_err(|e| io_err("read", e))?;
                if n == 0 {
                    break;
                }
                total += n as u64;
                if total > f.size {
                    return Err(CacheError::Size {
                        file: f.name,
                        expected: f.size,
                        found: total,
                    });
                }
                hasher.update(&buf[..n]);
                out.write_all(&buf[..n]).map_err(|e| io_err("write", e))?;
                done(n as u64);
            }
            if total != f.size {
                return Err(CacheError::Size {
                    file: f.name,
                    expected: f.size,
                    found: total,
                });
            }
            if hasher.finalize().to_hex().as_str() != f.blake3 {
                return Err(CacheError::Hash { file: f.name });
            }
            out.sync_all().map_err(|e| io_err("sync", e))?;
            Ok(())
        })();
        if r.is_err() {
            let _ = fs::remove_file(dest);
        }
        r
    }

    /// Installs a model from a directory holding the manifest's files, or from a tar archive
    /// (uncompressed, the files at any depth): every file is verified against the manifest while
    /// it is copied, and nothing is installed unless all of them are right. `progress(done,
    /// total)` counts bytes.
    pub fn install_from(&self, m: &Manifest, src: &Path, progress: &mut dyn FnMut(u64, u64)) -> Result<PathBuf, CacheError> {
        let total: u64 = m.files.iter().map(|f| f.size).sum();
        let mut done_bytes = 0u64;
        let partial = self.make_dirs(m)?;
        // A fresh partial directory: an earlier failed install must not leak into this one.
        for f in m.files {
            let _ = fs::remove_file(partial.join(f.name));
            let _ = fs::remove_file(partial.join(format!("{}.part", f.name)));
        }
        let meta = fs::metadata(src).map_err(|e| io_err("source", e))?;
        let r = if meta.is_dir() {
            (|| {
                for f in m.files {
                    let p = src.join(f.name);
                    let file = File::open(&p).map_err(|_| CacheError::Missing(f.name))?;
                    Self::copy_verified(f, file, &partial.join(f.name), &mut |n| {
                        done_bytes += n;
                        progress(done_bytes, total);
                    })?;
                }
                Ok(())
            })()
        } else if meta.is_file() {
            self.install_tar(m, src, &partial, &mut |n| {
                done_bytes += n;
                progress(done_bytes, total);
            })
        } else {
            Err(CacheError::Source(format!("{} is neither a directory nor a file", src.display())))
        };
        if let Err(e) = r {
            let _ = fs::remove_dir_all(&partial);
            return Err(e);
        }
        self.promote(m)
    }

    fn install_tar(&self, m: &Manifest, archive: &Path, partial: &Path, done: &mut dyn FnMut(u64)) -> Result<(), CacheError> {
        let mut f = File::open(archive).map_err(|e| io_err("archive", e))?;
        let mut head = [0u8; 2];
        let n = f.read(&mut head).map_err(|e| io_err("archive", e))?;
        if n == 2 && head == [0x1f, 0x8b] {
            return Err(CacheError::Source(
                "a gzip-compressed archive is not read: gunzip it, or pass the directory".into(),
            ));
        }
        drop(f);
        let mut f = File::open(archive).map_err(|e| io_err("archive", e))?;
        let mut seen = vec![false; m.files.len()];
        let mut header = [0u8; 512];
        loop {
            match f.read_exact(&mut header) {
                Ok(()) => {}
                Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => break,
                Err(e) => return Err(io_err("archive", e)),
            }
            if header.iter().all(|b| *b == 0) {
                break;
            }
            let name_raw = &header[..100];
            let name = String::from_utf8_lossy(&name_raw[..name_raw.iter().position(|b| *b == 0).unwrap_or(100)]).to_string();
            let size_s = String::from_utf8_lossy(&header[124..136])
                .trim_matches(|c: char| c == '\0' || c == ' ')
                .to_string();
            let size = u64::from_str_radix(&size_s, 8).map_err(|_| CacheError::Source("the archive is not a tar file".into()))?;
            let kind = header[156];
            let base = name.rsplit('/').next().unwrap_or("");
            let padded = size.div_ceil(512) * 512;
            let wanted = if kind == b'0' || kind == 0 {
                m.files.iter().position(|mf| mf.name == base)
            } else {
                None
            };
            match wanted {
                Some(i) => {
                    let mf = &m.files[i];
                    let limited = (&mut f).take(size);
                    Self::copy_verified(mf, limited, &partial.join(mf.name), done)?;
                    seen[i] = true;
                    let skip = padded - size;
                    io::copy(&mut (&mut f).take(skip), &mut io::sink()).map_err(|e| io_err("archive", e))?;
                }
                None => {
                    io::copy(&mut (&mut f).take(padded), &mut io::sink()).map_err(|e| io_err("archive", e))?;
                }
            }
        }
        for (i, ok) in seen.iter().enumerate() {
            if !ok {
                return Err(CacheError::Missing(m.files[i].name));
            }
        }
        Ok(())
    }

    /// Moves a complete partial directory into place (every file there, size and blake3 checked
    /// again), `0400` for the files and `0500` for the directory, atomically.
    pub fn promote(&self, m: &Manifest) -> Result<PathBuf, CacheError> {
        let partial = self.partial_dir_for(m);
        manifest::verify(m, &partial).map_err(|e| match e {
            VerifyError::Missing(n) => CacheError::Missing(n),
            VerifyError::Size { file, expected, found } => CacheError::Size { file, expected, found },
            VerifyError::Hash { file } => CacheError::Hash { file },
            VerifyError::Io { file, kind } => CacheError::Io(format!("{file}: {kind}")),
        })?;
        // Nothing but the manifest's files goes into the cache.
        if let Ok(rd) = fs::read_dir(&partial) {
            for e in rd.flatten() {
                if !m.files.iter().any(|f| f.name == e.file_name().to_string_lossy()) {
                    let _ = fs::remove_file(e.path());
                }
            }
        }
        for f in m.files {
            fs::set_permissions(partial.join(f.name), fs::Permissions::from_mode(0o400)).map_err(|e| io_err("chmod", e))?;
        }
        let dest = self.dir_for(m);
        if dest.exists() {
            // Installed meanwhile (a second installer): the cache already holds this content.
            remove_dir_readonly(&partial);
            return Ok(dest);
        }
        fs::rename(&partial, &dest).map_err(|e| io_err("install", e))?;
        fs::set_permissions(&dest, fs::Permissions::from_mode(0o500)).map_err(|e| io_err("chmod", e))?;
        if let Some(parent) = dest.parent() {
            let _ = File::open(parent).and_then(|d| d.sync_all());
        }
        Ok(dest)
    }

    /// The model `model use` selected (`<root>/active`), if any.
    pub fn active(&self) -> Option<String> {
        fs::read_to_string(self.root.join("active"))
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
    }

    pub fn set_active(&self, name: &str) -> Result<(), CacheError> {
        fs::create_dir_all(&self.root).map_err(|e| io_err("create", e))?;
        let tmp = self.root.join("active.tmp");
        fs::write(&tmp, format!("{name}\n")).map_err(|e| io_err("write", e))?;
        fs::rename(&tmp, self.root.join("active")).map_err(|e| io_err("rename", e))
    }

    /// Removes cached weights not named in `keep` (cache ids) and every partial download that is
    /// not in `keep` either (`model gc`).
    pub fn gc(&self, keep: &[String]) -> GcReport {
        let mut rep = GcReport::default();
        if let Ok(rd) = fs::read_dir(&self.root) {
            for e in rd.flatten() {
                let name = e.file_name().to_string_lossy().to_string();
                let p = e.path();
                if name.starts_with('.') || !p.is_dir() || keep.contains(&name) {
                    continue;
                }
                rep.bytes += dir_size(&p);
                remove_dir_readonly(&p);
                rep.removed.push(name);
            }
        }
        let partial_root = self.root.join(".partial");
        if let Ok(rd) = fs::read_dir(&partial_root) {
            for e in rd.flatten() {
                let name = e.file_name().to_string_lossy().to_string();
                if !keep.contains(&name) {
                    rep.bytes += dir_size(&e.path());
                    remove_dir_readonly(&e.path());
                    rep.removed.push(format!(".partial/{name}"));
                }
            }
        }
        rep.removed.sort();
        rep
    }
}

fn dir_size(p: &Path) -> u64 {
    fs::read_dir(p)
        .map(|rd| rd.flatten().map(|e| e.metadata().map(|m| m.len()).unwrap_or(0)).sum())
        .unwrap_or(0)
}

/// Removes a cache directory whose permissions are `0500` and files `0400`.
pub fn remove_dir_readonly(p: &Path) {
    let _ = fs::set_permissions(p, fs::Permissions::from_mode(0o700));
    let _ = fs::remove_dir_all(p);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write_sparse_file(path: &Path, len: u64) {
        let f = File::create(path).expect("create file");
        f.set_len(len).expect("set_len");
    }

    fn seed_manifest_files(cache: &ModelCache, m: &Manifest) {
        let dir = cache.dir_for(m);
        fs::create_dir_all(&dir).expect("mkdir");
        for f in m.files {
            write_sparse_file(&dir.join(f.name), f.size);
        }
    }

    #[test]
    fn preferred_curator_dir_prefers_v3_and_falls_back_to_v2() {
        let root = std::env::temp_dir().join(format!("am-cache-curator-prio-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let cache = ModelCache::new(&root);

        assert!(cache.preferred_curator_dir().is_none());

        seed_manifest_files(&cache, &manifest::CURATOR_0_5B_V2_Q8);
        assert_eq!(cache.preferred_curator_dir(), Some(cache.dir_for(&manifest::CURATOR_0_5B_V2_Q8)));

        seed_manifest_files(&cache, &manifest::CURATOR_0_5B_V3_Q8);
        assert_eq!(cache.preferred_curator_dir(), Some(cache.dir_for(&manifest::CURATOR_0_5B_V3_Q8)));

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn the_newest_multilingual_verifier_is_preferred() {
        let root = std::env::temp_dir().join(format!("am-cache-verifier-prio-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let cache = ModelCache::new(&root);

        assert!(cache.preferred_verifier_dir().is_none());

        // Each one installed on top of the others takes over.
        for m in [&manifest::VERIFIER_V5, &manifest::VERIFIER_V5_MULTILINGUAL] {
            seed_manifest_files(&cache, m);
            assert_eq!(cache.preferred_verifier_dir(), Some(cache.dir_for(m)), "{}", m.model);
        }

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn the_deep_verifier_is_found_beside_the_others_and_kept_with_them() {
        let root = std::env::temp_dir().join(format!("am-cache-deep-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let cache = ModelCache::new(&root);
        seed_manifest_files(&cache, &manifest::VERIFIER_V5_MULTILINGUAL);
        assert!(cache.preferred_deep_verifier_dir().is_none());
        seed_manifest_files(&cache, &manifest::VERIFIER_DEEP_V1);
        let deep = cache.dir_for(&manifest::VERIFIER_DEEP_V1);
        assert_eq!(cache.preferred_deep_verifier_dir(), Some(deep.clone()));
        assert_ne!(cache.preferred_verifier_dir(), Some(deep.clone()), "it only reads again");
        seed_manifest_files(&cache, &manifest::VERIFIER_DEEP_V2);
        let newer = cache.dir_for(&manifest::VERIFIER_DEEP_V2);
        assert_eq!(cache.preferred_deep_verifier_dir(), Some(newer.clone()));
        let keep: Vec<String> = auxiliary_manifests().iter().map(|m| cache_id(m).to_string()).collect();
        cache.gc(&keep);
        assert!(cache.is_installed(&manifest::VERIFIER_DEEP_V1) && cache.is_installed(&manifest::VERIFIER_DEEP_V2));
        cache.gc(&[]);
        assert!(!deep.exists() && !newer.exists());
        let _ = fs::remove_dir_all(&root);
    }
}
