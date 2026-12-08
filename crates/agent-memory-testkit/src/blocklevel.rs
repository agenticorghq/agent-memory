//! The block-level power-loss test (evaluation §5, "Power loss, metadata"; storage §7.3): the
//! writes of a group-commit load under ext4 are recorded below the file system with the kernel's
//! `dm-log-writes` target, then replayed to every flush and FUA point (and, between two such
//! points, with an arbitrary subset of the writes the device was free to reorder), and the store
//! is verified on each replayed disk exactly as the LazyFS suite verifies it. LazyFS loses data,
//! not metadata or torn sectors; this test loses whatever a device may lose between barriers: the
//! directory fsync after a WAL's creation, a truncation, a rename.
//!
//! What needs the **reference runner** (owner decision D2): a kernel with device-mapper and the
//! `log-writes` target, `dmsetup`, root, loop devices (or a spare block device), `mkfs.ext4`. This
//! module checks for each and reports exactly what is missing ([`Missing`]) without pretending to
//! run. The log reader and replayer are plain code over bytes, unit-tested here on synthetic logs
//! written to the documented format (`Documentation/admin-guide/device-mapper/log-writes.rst`);
//! they have **not** been exercised against a log recorded by a real `dm-log-writes` device.
//!
//! The log format: sector 0 holds the super block (`magic`, `version`, `nr_entries`, `sectorsize`,
//! little endian), then for each entry one sector holding the 32-byte entry header (`sector`,
//! `nr_sectors`, `flags`, `data_len`) followed by `data_len` bytes of the payload: the written data
//! starts on the next sector, a mark's text follows the header in the same sector. `nr_sectors`
//! counts 512-byte sectors of the write, and `sector` is a 512-byte sector number of the device.

use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::process::Command;

/// The log's magic, `WRITE_LOG_MAGIC` of the kernel header (from the documentation: unchecked against a real log).
pub const MAGIC: u64 = 0x006a_7366_7773_6872;
pub const FLAG_FLUSH: u64 = 1;
pub const FLAG_FUA: u64 = 1 << 1;
pub const FLAG_DISCARD: u64 = 1 << 2;
pub const FLAG_MARK: u64 = 1 << 3;
pub const FLAG_METADATA: u64 = 1 << 4;

const HEADER: usize = 32;
const SECTOR: u64 = 512;

/// One log entry: a write, a discard or a mark.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub index: usize,
    pub sector: u64,
    pub nr_sectors: u64,
    pub flags: u64,
    /// The written bytes (empty for a discard and a mark).
    pub data: Vec<u8>,
    /// A mark's text.
    pub mark: Option<String>,
}

impl Entry {
    pub fn is_mark(&self) -> bool {
        self.flags & FLAG_MARK != 0
    }

    pub fn is_discard(&self) -> bool {
        self.flags & FLAG_DISCARD != 0
    }

    /// Completing this write made everything before it durable (a flush) or itself (FUA).
    pub fn is_barrier(&self) -> bool {
        self.flags & (FLAG_FLUSH | FLAG_FUA) != 0
    }
}

fn le64(b: &[u8], at: usize) -> u64 {
    u64::from_le_bytes(b[at..at + 8].try_into().unwrap_or([0; 8]))
}

/// Parses a log. `Err` names what is wrong with it.
pub fn parse(log: &[u8]) -> Result<Vec<Entry>, String> {
    if log.len() < 28 {
        return Err("the log is shorter than its super block".into());
    }
    if le64(log, 0) != MAGIC {
        return Err("not a dm-log-writes log (bad magic)".into());
    }
    if le64(log, 8) != 1 {
        return Err(format!("log version {} is not 1", le64(log, 8)));
    }
    let n = le64(log, 16) as usize;
    let sectorsize = u32::from_le_bytes(log[24..28].try_into().unwrap_or([0; 4])) as u64;
    if sectorsize < SECTOR || !sectorsize.is_power_of_two() {
        return Err(format!("sector size {sectorsize}"));
    }
    let align = |x: u64| x.div_ceil(sectorsize) * sectorsize;
    let mut at = sectorsize;
    let mut out = Vec::with_capacity(n);
    for index in 0..n {
        let h = at as usize;
        if h + HEADER > log.len() {
            // A log of a run that was cut off ends where it ends; what was written stands.
            break;
        }
        let (sector, nr_sectors, flags, data_len) = (le64(log, h), le64(log, h + 8), le64(log, h + 16), le64(log, h + 24));
        let mut e = Entry {
            index,
            sector,
            nr_sectors,
            flags,
            data: Vec::new(),
            mark: None,
        };
        if flags & FLAG_MARK != 0 {
            let end = h + HEADER + data_len as usize;
            if end > log.len() || data_len > sectorsize - HEADER as u64 {
                return Err(format!("entry {index}: a mark runs past its sector or the log"));
            }
            e.mark = Some(String::from_utf8_lossy(&log[h + HEADER..end]).into_owned());
            at += sectorsize;
        } else {
            at += sectorsize;
            if data_len > 0 && flags & FLAG_DISCARD == 0 {
                let end = at as usize + data_len as usize;
                if end > log.len() {
                    return Err(format!("entry {index}: {data_len} bytes of data run past the log"));
                }
                e.data = log[at as usize..end].to_vec();
                at += align(data_len);
            }
        }
        out.push(e);
    }
    Ok(out)
}

/// Builds a log in the same format (the tests' and the dry run's synthetic logs).
pub fn build(sectorsize: u32, entries: &[Entry]) -> Vec<u8> {
    let ss = sectorsize as usize;
    let mut log = vec![0u8; ss];
    log[0..8].copy_from_slice(&MAGIC.to_le_bytes());
    log[8..16].copy_from_slice(&1u64.to_le_bytes());
    log[16..24].copy_from_slice(&(entries.len() as u64).to_le_bytes());
    log[24..28].copy_from_slice(&sectorsize.to_le_bytes());
    for e in entries {
        let mut sector = vec![0u8; ss];
        let data_len = e.mark.as_ref().map_or(e.data.len(), String::len) as u64;
        sector[0..8].copy_from_slice(&e.sector.to_le_bytes());
        sector[8..16].copy_from_slice(&e.nr_sectors.to_le_bytes());
        sector[16..24].copy_from_slice(&e.flags.to_le_bytes());
        sector[24..32].copy_from_slice(&data_len.to_le_bytes());
        if let Some(m) = &e.mark {
            sector[HEADER..HEADER + m.len()].copy_from_slice(m.as_bytes());
            log.extend(sector);
        } else {
            log.extend(sector);
            log.extend(&e.data);
            log.resize(log.len().div_ceil(ss) * ss, 0);
        }
    }
    log
}

/// The indexes of the barriers (flush or FUA writes), in log order.
pub fn barriers(entries: &[Entry]) -> Vec<usize> {
    entries.iter().filter(|e| e.is_barrier() && !e.is_mark()).map(|e| e.index).collect()
}

/// Applies entry `e` to the disk image.
fn apply(img: &mut std::fs::File, e: &Entry) -> std::io::Result<()> {
    if e.is_mark() {
        return Ok(());
    }
    img.seek(SeekFrom::Start(e.sector * SECTOR))?;
    if e.is_discard() {
        // A discard may leave anything; zeroes are the harshest the verifier can be given.
        img.write_all(&vec![0u8; (e.nr_sectors * SECTOR) as usize])
    } else {
        img.write_all(&e.data)
    }
}

/// Replays every write up to and including entry `upto` onto `img` (the disk as it was when
/// recording began).
pub fn replay_prefix(img: &mut std::fs::File, entries: &[Entry], upto: usize) -> std::io::Result<()> {
    for e in entries.iter().take_while(|e| e.index <= upto) {
        apply(img, e)?;
    }
    Ok(())
}

/// A crash between two barriers: the prefix up to barrier `from` and then each later write up to
/// barrier `to` independently with probability a half (a device may reorder everything between
/// flushes, and a torn write keeps a prefix of its sectors: `tear` cuts a kept write to its first
/// half-rounded sectors when the draw says so).
pub fn replay_reordered(
    img: &mut std::fs::File,
    entries: &[Entry],
    from: usize,
    to: usize,
    seed: u64,
    tear: bool,
) -> std::io::Result<usize> {
    replay_prefix(img, entries, from)?;
    let mut s = seed | 1;
    let mut next = move || {
        s ^= s >> 12;
        s ^= s << 25;
        s ^= s >> 27;
        s.wrapping_mul(0x2545_F491_4F6C_DD1D)
    };
    let mut kept = 0;
    for e in entries.iter().filter(|e| e.index > from && e.index < to) {
        if e.is_mark() || next() & 1 == 0 {
            continue;
        }
        if tear && !e.is_discard() && e.nr_sectors > 1 && next() & 3 == 0 {
            let keep = ((e.nr_sectors / 2).max(1) * SECTOR) as usize;
            let mut torn = e.clone();
            torn.data.truncate(keep);
            apply(img, &torn)?;
        } else {
            apply(img, e)?;
        }
        kept += 1;
    }
    Ok(kept)
}

/// The acknowledged ids that a disk replayed to `barrier` must hold: those named by the
/// `ack-<id>,<id>,...` marks before it. A mark is written after the acknowledgements it names, so
/// it never demands more than the device had been told was durable.
pub fn required_acks(entries: &[Entry], barrier: usize) -> Vec<u64> {
    let mut ids: Vec<u64> = entries
        .iter()
        .filter(|e| e.index < barrier)
        .filter_map(|e| e.mark.as_deref()?.strip_prefix("ack-"))
        .flat_map(|list| list.split(',').filter_map(|v| v.parse::<u64>().ok()).collect::<Vec<_>>())
        .collect();
    ids.sort_unstable();
    ids.dedup();
    ids
}

/// What this machine lacks to record a block-level log.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Missing {
    pub what: String,
    pub why: String,
}

fn on_path(name: &str) -> Option<PathBuf> {
    std::env::var_os("PATH")?
        .to_string_lossy()
        .split(':')
        .map(|d| Path::new(d).join(name))
        .find(|p| p.exists())
        .or_else(|| {
            ["/usr/sbin", "/sbin", "/usr/bin", "/bin"]
                .iter()
                .map(|d| Path::new(d).join(name))
                .find(|p| p.exists())
        })
}

/// Everything the recording needs and this machine does not have, with the reason, never faked.
pub fn missing() -> Vec<Missing> {
    let mut m = Vec::new();
    let mut need = |what: &str, why: &str| {
        m.push(Missing {
            what: what.into(),
            why: why.into(),
        })
    };
    if !effective_root() {
        need("root", "mounting, losetup and dmsetup need it");
    }
    if on_path("dmsetup").is_none() {
        need("dmsetup", "not on PATH: the device-mapper tool that creates the log-writes device");
    }
    let devices = std::fs::read_to_string("/proc/devices").unwrap_or_default();
    if !devices.lines().any(|l| l.trim_end().ends_with("device-mapper")) {
        need(
            "device-mapper in the kernel",
            "/proc/devices has no device-mapper entry (CONFIG_BLK_DEV_DM, and CONFIG_DM_LOG_WRITES for the target, are not built or loaded)",
        );
    }
    if on_path("dmsetup").is_some() {
        let targets = Command::new("dmsetup")
            .arg("targets")
            .output()
            .ok()
            .map(|o| String::from_utf8_lossy(&o.stdout).into_owned());
        if !targets.is_some_and(|t| t.lines().any(|l| l.starts_with("log-writes"))) {
            need(
                "the log-writes target",
                "`dmsetup targets` does not list it (modprobe dm-log-writes)",
            );
        }
    }
    for tool in ["losetup", "mkfs.ext4", "mount", "umount"] {
        if on_path(tool).is_none() {
            need(tool, "not on PATH");
        }
    }
    if !Path::new("/dev/loop-control").exists() {
        need(
            "loop devices",
            "/dev/loop-control is missing: a spare block device (--device) is the alternative",
        );
    }
    m
}

/// Whether this process runs as root, from `/proc/self/status` (the effective uid, the second
/// number of the `Uid:` line).
fn effective_root() -> bool {
    std::fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|s| s.lines().find_map(|l| l.strip_prefix("Uid:").map(str::to_string)))
        .and_then(|l| l.split_whitespace().nth(1).map(str::to_string))
        .is_some_and(|u| u == "0")
}

fn run(cmd: &mut Command) -> Result<String, String> {
    let out = cmd.output().map_err(|e| format!("{cmd:?}: {e}"))?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
    } else {
        Err(format!("{cmd:?}: {}", String::from_utf8_lossy(&out.stderr).trim()))
    }
}

/// A loop device over `file`, detached when dropped.
pub struct Loop {
    pub dev: String,
}

impl Loop {
    pub fn attach(file: &Path) -> Result<Loop, String> {
        run(Command::new("losetup").args(["-f", "--show"]).arg(file)).map(|dev| Loop { dev })
    }
}

impl Drop for Loop {
    fn drop(&mut self) {
        let _ = Command::new("losetup").args(["-d", &self.dev]).status();
    }
}

/// Where a recording lives and how big it is.
#[derive(Debug, Clone)]
pub struct Recording {
    pub dir: PathBuf,
    /// The disk before the load: `mkfs` done, nothing mounted.
    pub base: PathBuf,
    pub log: PathBuf,
    pub disk_bytes: u64,
}

fn sparse(path: &Path, bytes: u64) -> Result<(), String> {
    let f = std::fs::File::create(path).map_err(|e| format!("{}: {e}", path.display()))?;
    f.set_len(bytes).map_err(|e| e.to_string())
}

/// Records `seconds` of the writer's load (the bench's `powerloss-child`, which runs against the
/// mounted ext4) under `dm-log-writes`, marking `ack-<id>` as acknowledgements arrive. Needs
/// [`missing`] to be empty.
pub fn record(dir: &Path, exe: &Path, seconds: u64, disk_mib: u64) -> Result<Recording, String> {
    use std::io::{BufRead, BufReader};
    use std::process::Stdio;
    use std::time::{Duration, Instant};
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let rec = Recording {
        dir: dir.to_path_buf(),
        base: dir.join("base.img"),
        log: dir.join("log.img"),
        disk_bytes: disk_mib << 20,
    };
    sparse(&dir.join("disk.img"), rec.disk_bytes)?;
    sparse(&rec.log, rec.disk_bytes * 4)?;
    let disk = Loop::attach(&dir.join("disk.img"))?;
    run(Command::new("mkfs.ext4").args(["-q", "-F", &disk.dev]))?;
    run(&mut Command::new("sync"))?;
    std::fs::copy(dir.join("disk.img"), &rec.base).map_err(|e| e.to_string())?;
    let logdev = Loop::attach(&rec.log)?;
    let sectors = rec.disk_bytes / SECTOR;
    let name = format!("amblw{}", std::process::id());
    run(Command::new("dmsetup").args([
        "create",
        &name,
        "--table",
        &format!("0 {sectors} log-writes {} {}", disk.dev, logdev.dev),
    ]))?;
    let mnt = dir.join("mnt");
    std::fs::create_dir_all(&mnt).map_err(|e| e.to_string())?;
    let result = (|| {
        run(Command::new("mount").arg(format!("/dev/mapper/{name}")).arg(&mnt))?;
        let root = mnt.join("data");
        std::fs::create_dir_all(&root).map_err(|e| e.to_string())?;
        let mut child = Command::new(exe)
            .args(["powerloss-child", &root.to_string_lossy(), "a", "steady", "1", "4"])
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .map_err(|e| format!("spawn {}: {e}", exe.display()))?;
        let lines = BufReader::new(child.stdout.take().ok_or("no stdout")?).lines();
        let t = Instant::now();
        let (mut pending, mut last) = (Vec::<u64>::new(), Instant::now());
        for l in lines.map_while(Result::ok) {
            if let Some(id) = l.strip_prefix("ack ").and_then(|v| v.parse::<u64>().ok()) {
                pending.push(id);
                // Marks follow the acknowledgements they name (a mark holds about 60 ids): late
                // rather than early, so a mark never demands more than was acknowledged.
                if pending.len() >= 40 || (last.elapsed() > Duration::from_millis(10) && !pending.is_empty()) {
                    let list: Vec<String> = pending.drain(..).map(|i| i.to_string()).collect();
                    run(Command::new("dmsetup").args(["message", &name, "0", &format!("mark ack-{}", list.join(","))]))?;
                    last = Instant::now();
                }
            }
            if t.elapsed() > Duration::from_secs(seconds) {
                break;
            }
        }
        let _ = child.kill();
        let _ = child.wait();
        Ok::<(), String>(())
    })();
    let _ = run(Command::new("umount").arg(&mnt));
    let _ = run(Command::new("dmsetup").args(["remove", &name]));
    drop(logdev);
    drop(disk);
    result.map(|()| rec)
}

/// The states to verify: every barrier up to `limit` (spread evenly when there are more), each as
/// a prefix and, when `reorder`, once more as a reordered crash before it.
pub fn plan(entries: &[Entry], limit: usize, reorder: bool) -> Vec<(usize, Option<usize>)> {
    let b = barriers(entries);
    let step = b.len().div_ceil(limit.max(1)).max(1);
    let picked: Vec<usize> = b.iter().copied().step_by(step).collect();
    let mut out = Vec::new();
    for (k, &to) in picked.iter().enumerate() {
        out.push((to, None));
        if reorder && k > 0 {
            out.push((to, Some(picked[k - 1])));
        }
    }
    out
}

/// Rewrites `work` as the base disk with the planned state applied.
pub fn make_state(rec: &Recording, entries: &[Entry], state: (usize, Option<usize>), work: &Path, seed: u64) -> Result<(), String> {
    std::fs::copy(&rec.base, work).map_err(|e| e.to_string())?;
    let mut img = std::fs::OpenOptions::new().write(true).open(work).map_err(|e| e.to_string())?;
    match state {
        (to, None) => replay_prefix(&mut img, entries, to).map_err(|e| e.to_string()),
        (to, Some(from)) => replay_reordered(&mut img, entries, from, to, seed ^ to as u64, true)
            .map(|_| ())
            .map_err(|e| e.to_string()),
    }
}

/// Reads a recorded log from disk.
pub fn load_log(path: &Path) -> Result<Vec<Entry>, String> {
    let mut b = Vec::new();
    std::fs::File::open(path)
        .and_then(|mut f| f.read_to_end(&mut b))
        .map_err(|e| format!("{}: {e}", path.display()))?;
    parse(&b)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(index: usize, sector: u64, bytes: u8, sectors: u64, flags: u64) -> Entry {
        Entry {
            index,
            sector,
            nr_sectors: sectors,
            flags,
            data: vec![bytes; (sectors * SECTOR) as usize],
            mark: None,
        }
    }

    fn mark(index: usize, text: &str) -> Entry {
        Entry {
            index,
            sector: 0,
            nr_sectors: 0,
            flags: FLAG_MARK,
            data: vec![],
            mark: Some(text.into()),
        }
    }

    fn synthetic() -> Vec<Entry> {
        vec![
            write(0, 8, 1, 2, 0),
            write(1, 16, 2, 1, FLAG_FUA),
            mark(2, "ack-3,7"),
            write(3, 8, 3, 1, 0),
            write(4, 24, 4, 1, 0),
            write(5, 32, 5, 1, FLAG_FLUSH),
            mark(6, "ack-9"),
            write(7, 40, 6, 1, FLAG_FUA),
        ]
    }

    #[test]
    fn a_log_in_the_documented_format_round_trips_at_both_sector_sizes() {
        for ss in [512u32, 4096] {
            let e = synthetic();
            let log = build(ss, &e);
            let got = parse(&log).unwrap();
            assert_eq!(got, e, "sector size {ss}");
        }
    }

    #[test]
    fn a_bad_or_cut_log_is_refused_or_ends_where_it_ends() {
        assert!(parse(b"short").is_err());
        let mut log = build(512, &synthetic());
        log[0] ^= 1;
        assert!(parse(&log).unwrap_err().contains("magic"));
        let good = build(512, &synthetic());
        let cut = &good[..good.len() - 512 * 3];
        assert!(
            parse(cut).is_err() || parse(cut).unwrap().len() < 8,
            "a cut log never invents entries"
        );
    }

    #[test]
    fn barriers_are_flush_and_fua_writes_not_marks() {
        assert_eq!(barriers(&synthetic()), vec![1, 5, 7]);
    }

    #[test]
    fn a_prefix_replay_applies_exactly_the_writes_up_to_the_barrier() {
        let dir = std::env::temp_dir().join(format!("am-blw-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("disk.img");
        std::fs::write(&p, vec![0u8; 64 * 512]).unwrap();
        let mut f = std::fs::OpenOptions::new().read(true).write(true).open(&p).unwrap();
        replay_prefix(&mut f, &synthetic(), 5).unwrap();
        let d = std::fs::read(&p).unwrap();
        let at = |s: usize| d[s * 512];
        // sector 8 holds the later write (3) over the first (1), sector 9 the first's second sector
        assert_eq!((at(8), at(9), at(16), at(24), at(32), at(40)), (3, 1, 2, 4, 5, 0));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_reordered_crash_keeps_the_prefix_and_some_of_the_writes_between_barriers() {
        let dir = std::env::temp_dir().join(format!("am-blw-r-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("disk.img");
        let mut kept_total = 0;
        for seed in 1..40 {
            std::fs::write(&p, vec![0u8; 64 * 512]).unwrap();
            let mut f = std::fs::OpenOptions::new().read(true).write(true).open(&p).unwrap();
            kept_total += replay_reordered(&mut f, &synthetic(), 1, 5, seed, false).unwrap();
            let d = std::fs::read(&p).unwrap();
            assert_eq!(d[16 * 512], 2, "the prefix up to the barrier is always there");
            assert_eq!(d[32 * 512], 0, "the barrier's own write is not part of a crash before it");
        }
        assert!(
            kept_total > 0 && kept_total < 39 * 2,
            "a subset, not all and not none: {kept_total}"
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn the_required_acknowledgements_are_those_the_marks_before_the_barrier_name() {
        let e = synthetic();
        assert!(required_acks(&e, 1).is_empty());
        assert_eq!(required_acks(&e, 5), vec![3, 7]);
        assert_eq!(required_acks(&e, 7), vec![3, 7, 9]);
    }

    #[test]
    fn the_plan_spreads_over_the_barriers_and_adds_reordered_states() {
        let e = synthetic();
        assert_eq!(plan(&e, 10, false), vec![(1, None), (5, None), (7, None)]);
        assert_eq!(
            plan(&e, 10, true),
            vec![(1, None), (5, None), (5, Some(1)), (7, None), (7, Some(5))]
        );
        assert_eq!(plan(&e, 1, false), vec![(1, None)]);
    }

    #[test]
    fn missing_names_what_this_machine_lacks_and_never_claims_more() {
        // On any machine the report is a list of named gaps; an empty list is the only "ready".
        for m in missing() {
            assert!(!m.what.is_empty() && !m.why.is_empty());
        }
    }
}
