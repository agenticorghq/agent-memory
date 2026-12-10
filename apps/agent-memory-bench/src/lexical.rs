//! `agent-memory-bench lexical [--rows 10000] [--queries 300] [--backend sqlite]`: H16 at 10k
//! (evaluation §5, "Lexical at 10k (E1, again at P1a)"): a synthetic store of memory-length texts
//! over a Zipf-like vocabulary, and the lexical generator timed per query class (frequent-only,
//! mixed, rare-only) with the frequent-term floor of 500 rows; p50 / p95 / p99 against the 3 ms
//! budget (storage §10.1). Run on a quiet machine; the reference runner's numbers gate.

use std::time::Instant;

use agent_memory_core::model::enums::Kind;
use agent_memory_core::ports::SeqIds;
use agent_memory_core::read::lexical::{search, LexConfig};
use agent_memory_core::storage::*;
use agent_memory_testkit::conformance::mem;
use agent_memory_testkit::BackendKind;

/// A deterministic generator (xorshift).
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
}

/// Words made of letters only, distinct after stemming (`w` + base-26 digits + `x`).
fn word(prefix: char, i: usize) -> String {
    let mut s = String::from(prefix);
    let mut n = i;
    loop {
        s.push((b'a' + (n % 26) as u8) as char);
        n /= 26;
        if n == 0 {
            break;
        }
    }
    s.push('x');
    s
}

fn pct(v: &mut [f64], p: f64) -> f64 {
    v.sort_by(|a, b| a.total_cmp(b));
    v[((v.len() as f64 - 1.0) * p).round() as usize]
}

pub fn run(rows: usize, queries: usize, kind: BackendKind) -> Result<String, String> {
    const FREQUENT: usize = 30;
    const RARE: usize = 3_000;
    let inst = kind.make()?;
    let b = &inst.backend;
    let id = b
        .create(&NewStore {
            store_id: "bench-lexical".into(),
            agent: "agt_bench".into(),
            display_name: "bench".into(),
            settings: vec![],
            created_at: 0,
        })
        .map_err(|e| e.to_string())?;
    let store = b.open(&id).map_err(|e| e.to_string())?;
    let ids = SeqIds::new(42);
    let mut rng = Rng(0x9e37_79b9_7f4a_7c15);
    let frequent: Vec<String> = (0..FREQUENT).map(|i| word('f', i)).collect();
    let rare: Vec<String> = (0..RARE).map(|i| word('r', i)).collect();
    for chunk in 0..rows.div_ceil(1000) {
        let mut w = store.write(WriteOpts::default()).map_err(|e| e.to_string())?;
        let mut batch = Vec::new();
        for i in chunk * 1000..((chunk + 1) * 1000).min(rows) {
            // About 90 bytes: 3 frequent words (each in about 10 % of rows) and 7 rare ones
            // (each in about 0.2 %), with filler.
            let mut words: Vec<&str> = (0..3).map(|_| frequent[rng.below(FREQUENT)].as_str()).collect();
            words.extend((0..7).map(|_| rare[rng.below(RARE)].as_str()));
            let text = format!("Note {i}: {} and the rest.", words.join(" "));
            batch.push(mem(&ids, &text, Kind::Fact, i as i64));
        }
        w.insert_memories(&batch).map_err(|e| e.to_string())?;
        // C7a: indexed as the pipeline's round would (the store queues new memories).
        w.index_pending(u32::MAX).map_err(|e| e.to_string())?;
        w.commit().map_err(|e| e.to_string())?;
    }
    let filter = MemoryFilter::current(rows as i64 + 1);
    let cfg = LexConfig::default();
    let mut out = format!(
        "# H16 lexical at {rows} memories ({} backend, floor 500, {queries} queries per class)\n\n| Class | p50 ms | p95 ms | p99 ms | mean hits | Budget p95 |\n| --- | ---: | ---: | ---: | ---: | --- |\n",
        kind.name()
    );
    for class in ["frequent-only", "mixed", "rare-only"] {
        let mut times = Vec::with_capacity(queries);
        let mut hits = 0usize;
        for _ in 0..queries {
            let q = match class {
                "frequent-only" => format!("{} {}", frequent[rng.below(FREQUENT)], frequent[rng.below(FREQUENT)]),
                "mixed" => format!(
                    "{} {} {}",
                    frequent[rng.below(FREQUENT)],
                    rare[rng.below(RARE)],
                    rare[rng.below(RARE)]
                ),
                _ => format!("{} {} {}", rare[rng.below(RARE)], rare[rng.below(RARE)], rare[rng.below(RARE)]),
            };
            let txn = store.read().map_err(|e| e.to_string())?;
            let t0 = Instant::now();
            let r = search(txn.as_ref(), &filter, &q, 50, &cfg).map_err(|e| e.to_string())?;
            times.push(t0.elapsed().as_secs_f64() * 1000.0);
            hits += r.hits.len();
        }
        let (p50, p95, p99) = (pct(&mut times, 0.5), pct(&mut times, 0.95), pct(&mut times, 0.99));
        let verdict = if p95 <= 3.0 { "<= 3 ms: pass" } else { "<= 3 ms: over" };
        out.push_str(&format!(
            "| {class} | {p50:.2} | {p95:.2} | {p99:.2} | {:.1} | {verdict} |\n",
            hits as f64 / queries as f64
        ));
    }
    Ok(out)
}
