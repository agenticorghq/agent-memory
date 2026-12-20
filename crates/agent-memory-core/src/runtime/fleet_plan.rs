//! Fleet descriptor and memory budgeting arithmetic (storage §7.2).

/// The descriptor and memory arithmetic of storage §7.2, from the process' `RLIMIT_NOFILE`.
///
/// A writer uses 3 descriptors (`memory.db`, `-wal`, `-shm`), design B's WAL-sync stage 1 more, each
/// open reader 2, plus at most 1 deferred `memory.db` descriptor per store: `5` per store plus `2`
/// per reader, and `max_open` is lowered to `(nofile - reserve - 2 x readers) / 5`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FleetPlan {
    pub max_open: usize,
    /// Reader connections kept in the process: `max_open / 2`.
    pub readers: usize,
    /// Descriptors the plan can use at its peak, `reserve` included.
    pub descriptors: u64,
    /// `max_open` was lowered to fit `RLIMIT_NOFILE`.
    pub lowered: bool,
    /// The fixed page-cache split: readers 1.5 MiB each, writers 256 KiB each.
    pub page_cache_bytes: u64,
    /// Parsed schema, about 0.5 MiB per connection.
    pub schema_bytes: u64,
}

/// Descriptors per open store (writer 3, the WAL-sync stage 1, one deferred) and per reader.
pub const FDS_PER_STORE: u64 = 5;
pub const FDS_PER_READER: u64 = 2;
/// Descriptors the server keeps for sockets, listeners, logs and the model files.
pub const FD_RESERVE: u64 = 256;
const WRITER_CACHE: u64 = 256 << 10;
const READER_CACHE: u64 = 1536 << 10;
const SCHEMA_PER_CONN: u64 = 512 << 10;

impl FleetPlan {
    /// The plan for `requested` open stores under a descriptor limit; `Err` when the limit cannot
    /// hold even one store (the server refuses to start, with the numbers in the message).
    pub fn new(requested: usize, nofile: u64, reserve: u64) -> Result<FleetPlan, String> {
        let mut m = requested.max(1) as u64;
        let usable = nofile.saturating_sub(reserve);
        let cost = |m: u64| FDS_PER_STORE * m + FDS_PER_READER * (m / 2);
        // The largest `max_open` whose stores and its `max_open / 2` readers fit.
        while m > 0 && cost(m) > usable {
            m = m.min(usable / (FDS_PER_STORE + FDS_PER_READER / 2)).min(m - 1);
        }
        if m == 0 {
            return Err(format!(
                "RLIMIT_NOFILE is {nofile}, too low for the store manager (it needs {reserve} descriptors of reserve and about 6 per open store): raise the limit"
            ));
        }
        let readers = m / 2;
        Ok(FleetPlan {
            max_open: m as usize,
            readers: readers as usize,
            descriptors: reserve + FDS_PER_STORE * m + FDS_PER_READER * readers,
            lowered: (m as usize) < requested.max(1),
            page_cache_bytes: m * WRITER_CACHE + readers * READER_CACHE,
            schema_bytes: (m + readers) * SCHEMA_PER_CONN,
        })
    }

    /// The memory the pools can hold at their peak (page cache and parsed schemas).
    pub fn rss_bytes(&self) -> u64 {
        self.page_cache_bytes + self.schema_bytes
    }
}
