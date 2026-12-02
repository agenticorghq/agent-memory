pub mod backends;
pub mod granite;
pub mod stfile;

use std::path::Path;

use anyhow::{Result, anyhow};
use tokenizers::{Tokenizer, TruncationParams};

/// The server truncates inputs at 512 tokens (server and CLI §9.2).
pub const MAX_TOKENS: usize = 512;

/// Loads tokenizer.json with truncation at `max_len` tokens (special tokens included) and no
/// padding (the backends pad).
pub fn load_tokenizer(dir: &Path, max_len: Option<usize>) -> Result<Tokenizer> {
    let mut t = Tokenizer::from_file(dir.join("tokenizer.json")).map_err(|e| anyhow!(e))?;
    let trunc = max_len.map(|m| TruncationParams { max_length: m, ..Default::default() });
    t.with_truncation(trunc).map_err(|e| anyhow!(e))?;
    t.with_padding(None);
    Ok(t)
}

pub fn encode(t: &Tokenizer, text: &str, special: bool) -> Result<Vec<u32>> {
    Ok(t.encode(text, special).map_err(|e| anyhow!(e))?.get_ids().to_vec())
}

/// Linux /proc readings for the benchmark.
pub mod sys {
    fn status_kb(key: &str) -> u64 {
        let s = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
        s.lines()
            .find(|l| l.starts_with(key))
            .and_then(|l| l.split_whitespace().nth(1))
            .and_then(|v| v.parse().ok())
            .unwrap_or(0)
    }
    /// Resident set size now, MB.
    pub fn rss_mb() -> f64 {
        status_kb("VmRSS:") as f64 / 1024.0
    }
    /// Peak resident set size so far, MB.
    pub fn hwm_mb() -> f64 {
        status_kb("VmHWM:") as f64 / 1024.0
    }
    /// glibc heap bytes in use (malloc'd, including mmap'd chunks), MB.
    pub fn heap_in_use_mb() -> f64 {
        // SAFETY: mallinfo2 only reads allocator statistics.
        let mi = unsafe { libc::mallinfo2() };
        (mi.uordblks + mi.hblkhd) as f64 / 1048576.0
    }
    /// Returns free heap pages to the OS (what a server can do once after loading).
    pub fn malloc_trim() {
        // SAFETY: malloc_trim has no preconditions.
        unsafe { libc::malloc_trim(0) };
    }
    pub fn loadavg1() -> f64 {
        std::fs::read_to_string("/proc/loadavg")
            .ok()
            .and_then(|s| s.split_whitespace().next().and_then(|v| v.parse().ok()))
            .unwrap_or(f64::NAN)
    }
    /// Busy clock ticks of all CPUs (user, nice, system, irq, softirq, steal).
    fn all_busy_ticks() -> u64 {
        let s = std::fs::read_to_string("/proc/stat").unwrap_or_default();
        let f: Vec<u64> = s.lines().next().unwrap_or("").split_whitespace().skip(1).filter_map(|v| v.parse().ok()).collect();
        [0, 1, 2, 5, 6, 7].iter().map(|&i| f.get(i).copied().unwrap_or(0)).sum()
    }
    /// User + system clock ticks of this process (all threads).
    fn self_ticks() -> u64 {
        let s = std::fs::read_to_string("/proc/self/stat").unwrap_or_default();
        let rest = s.rsplit_once(')').map(|(_, r)| r).unwrap_or("");
        // `rest` starts at field 3 (state, the only non-numeric field, dropped here); fields 14
        // and 15 are utime and stime. i64 because tpgid can be -1.
        let f: Vec<i64> = rest.split_whitespace().filter_map(|v| v.parse().ok()).collect();
        (f.get(10).copied().unwrap_or(0) + f.get(11).copied().unwrap_or(0)) as u64
    }
    /// Measures CPU used by *other* processes while a section runs, in cores.
    pub struct Foreign {
        t: std::time::Instant,
        all: u64,
        me: u64,
    }
    impl Foreign {
        pub fn start() -> Self {
            Self { t: std::time::Instant::now(), all: all_busy_ticks(), me: self_ticks() }
        }
        pub fn cores(&self) -> f64 {
            let secs = self.t.elapsed().as_secs_f64();
            let other = (all_busy_ticks() - self.all) as f64 - (self_ticks() - self.me) as f64;
            (other / 100.0 / secs).max(0.0)
        }
    }
}
