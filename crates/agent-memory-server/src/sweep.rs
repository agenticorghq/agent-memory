//! The data root's leftovers (storage §2.2, §12; round 20, F5 and F6): upload and import files an
//! admin never finished, and archives past their 30 days. The housekeeping thread runs it hourly
//! ([`crate::fleet::Housekeeper`]); the clock is a parameter, so tests move time with file
//! modification times.

use std::path::Path;
use std::time::{Duration, SystemTime};

/// An upload (`.part`, `.export`) or an import checkpoint untouched this long is abandoned.
pub const STALE_AFTER: Duration = Duration::from_secs(24 * 3600);
/// An archive in `trash/` is restorable this long (storage §12).
pub const TRASH_KEEP: Duration = Duration::from_secs(30 * 24 * 3600);

/// What a sweep removed.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Swept {
    pub uploads: usize,
    pub imports: usize,
    pub trash: usize,
}

fn older_than(path: &Path, now: SystemTime, limit: Duration) -> bool {
    std::fs::symlink_metadata(path)
        .and_then(|m| m.modified())
        .is_ok_and(|t| now.duration_since(t).is_ok_and(|age| age > limit))
}

/// Removes the regular files of `dir` that `pick` accepts and that are older than `limit`.
fn sweep_files(dir: &Path, now: SystemTime, limit: Duration, pick: impl Fn(&str) -> bool) -> usize {
    let Ok(entries) = std::fs::read_dir(dir) else { return 0 };
    let mut n = 0;
    for e in entries.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        let is_file = e.file_type().is_ok_and(|t| t.is_file());
        if is_file && pick(&name) && older_than(&e.path(), now, limit) && std::fs::remove_file(e.path()).is_ok() {
            n += 1;
        }
    }
    n
}

/// One pass over `<root>/uploads`, `<root>/imports` and `<root>/trash` at time `now`.
///
/// - `uploads/*.part` and `uploads/*.export` older than 24 hours (a chunk or a finished upload
///   nobody imported);
/// - `imports/` files older than 24 hours (a checkpoint is rewritten before every batch, so an old
///   one belongs to an import nobody resumed);
/// - `trash/` entries older than 30 days. An archive's age is the modification time of its
///   directory, which the archive step sets when it moves the store there.
pub fn sweep_root(root: &Path, now: SystemTime) -> Swept {
    let mut s = Swept {
        uploads: sweep_files(&root.join("uploads"), now, STALE_AFTER, |n| {
            n.ends_with(".part") || n.ends_with(".export")
        }),
        imports: sweep_files(&root.join("imports"), now, STALE_AFTER, |_| true),
        trash: 0,
    };
    if let Ok(entries) = std::fs::read_dir(root.join("trash")) {
        for e in entries.flatten() {
            let is_dir = e.file_type().is_ok_and(|t| t.is_dir());
            if is_dir && older_than(&e.path(), now, TRASH_KEEP) && std::fs::remove_dir_all(e.path()).is_ok() {
                s.trash += 1;
            }
        }
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(tag: &str) -> std::path::PathBuf {
        let p = std::env::temp_dir().join(format!("am-sweep-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(&p).unwrap();
        p
    }

    fn age(path: &Path, by: Duration) {
        let f = std::fs::File::open(path).unwrap();
        f.set_modified(SystemTime::now() - by).unwrap();
    }

    fn touch(path: &Path, by: Duration) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, b"x").unwrap();
        age(path, by);
    }

    const HOUR: Duration = Duration::from_secs(3600);
    const DAY: Duration = Duration::from_secs(24 * 3600);

    #[test]
    fn stale_uploads_and_import_checkpoints_go_and_fresh_ones_stay() {
        let r = tmp("files");
        touch(&r.join("uploads/up_old.part"), 25 * HOUR);
        touch(&r.join("uploads/up_old.export"), 25 * HOUR);
        touch(&r.join("uploads/up_new.part"), HOUR);
        touch(&r.join("uploads/up_new.export"), 23 * HOUR);
        touch(&r.join("uploads/readme.txt"), 40 * DAY);
        touch(&r.join("imports/old.json"), 25 * HOUR);
        touch(&r.join("imports/new.json"), HOUR);
        let swept = sweep_root(&r, SystemTime::now());
        assert_eq!(
            swept,
            Swept {
                uploads: 2,
                imports: 1,
                trash: 0
            }
        );
        for gone in ["uploads/up_old.part", "uploads/up_old.export", "imports/old.json"] {
            assert!(!r.join(gone).exists(), "{gone}");
        }
        for kept in [
            "uploads/up_new.part",
            "uploads/up_new.export",
            "uploads/readme.txt",
            "imports/new.json",
        ] {
            assert!(r.join(kept).exists(), "{kept}");
        }
        // Time passing is the injected clock: a day later the fresh ones are stale too.
        let later = sweep_root(&r, SystemTime::now() + 2 * DAY);
        assert_eq!((later.uploads, later.imports), (2, 1));
        assert!(r.join("uploads/readme.txt").exists(), "only upload files are swept");
        let _ = std::fs::remove_dir_all(r);
    }

    #[test]
    fn archives_older_than_thirty_days_are_removed_and_younger_ones_kept() {
        let r = tmp("trash");
        for (name, by) in [
            ("old--aaa", 31 * DAY),
            ("old--bbb.1772000000000", 45 * DAY),
            ("young--ccc", 29 * DAY),
        ] {
            let d = r.join("trash").join(name);
            std::fs::create_dir_all(d.join("backups")).unwrap();
            std::fs::write(d.join("memory.db"), b"x").unwrap();
            age(&d, by);
        }
        let swept = sweep_root(&r, SystemTime::now());
        assert_eq!(swept.trash, 2);
        assert!(!r.join("trash/old--aaa").exists() && !r.join("trash/old--bbb.1772000000000").exists());
        assert!(r.join("trash/young--ccc/memory.db").exists());
        // With the clock 2 days on, the young archive is past its 30 days as well.
        assert_eq!(sweep_root(&r, SystemTime::now() + 2 * DAY).trash, 1);
        // A missing root is not an error.
        assert_eq!(sweep_root(&r.join("nowhere"), SystemTime::now()), Swept::default());
        let _ = std::fs::remove_dir_all(r);
    }
}
