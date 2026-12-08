//! The query cap (P1a A14, recall §3.5): a query is embedded from its first 32 tokens, and the
//! cache key is the truncated token sequence.
#![forbid(unsafe_code)]

use std::path::PathBuf;
use std::sync::OnceLock;
use std::time::Instant;

use agent_memory_core::ports::{Embedder, Purpose};
use agent_memory_embed::{model_or_skip, EmbedConfig, GraniteEmbedder};

fn embedder() -> Option<&'static GraniteEmbedder> {
    static E: OnceLock<Option<GraniteEmbedder>> = OnceLock::new();
    E.get_or_init(|| {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
        let default = PathBuf::from("spikes/embed-candle/models/granite");
        let dir = model_or_skip(&root, Some(&default), "the query cut tests")?;
        Some(
            GraniteEmbedder::load(&EmbedConfig {
                model_dir: Some(dir),
                ..Default::default()
            })
            .expect("the model loads"),
        )
    })
    .as_ref()
}

fn long_query(words: usize) -> String {
    (0..words).map(|i| format!("alpha{i}")).collect::<Vec<_>>().join(" ")
}

#[test]
fn a_long_query_is_cut_at_32_tokens_and_keyed_by_them() {
    let Some(e) = embedder() else { return };
    let q = long_query(300);
    let cut = e.query_cut(&q, 32);
    let ids = e.token_ids(&cut.text).unwrap();
    // The cut re-tokenizes to about 32 tokens (plus the two special ones).
    assert!(ids.len() <= 32 + 4, "{} tokens", ids.len());
    assert!(!cut.text.contains("alpha299"));
    // The same first 32 tokens give the same key and the same text; a different start another key.
    let same = e.query_cut(&format!("{} and more words after the cut", q), 32);
    assert_eq!(same.key, cut.key);
    assert_eq!(same.text, cut.text);
    assert_ne!(e.query_cut(&format!("zzz {q}"), 32).key, cut.key);
    // A short query is embedded as it is; a larger cap keeps more.
    let short = e.query_cut("what did Alice say about the deploy", 32);
    assert_eq!(short.text, "what did Alice say about the deploy");
    assert_ne!(e.query_cut(&q, 64).key, cut.key);
    // Cutting changes the vector a little and keeps it unit length.
    let v = e.embed(Purpose::Query, &[cut.text.as_str()]).unwrap().remove(0);
    let n: f32 = v.iter().map(|x| x * x).sum::<f32>().sqrt();
    assert!((n - 1.0).abs() < 1e-3);
}

/// The cut query embeds faster than the 512-token one (the point of the cap).
#[test]
fn the_cap_makes_a_long_query_cheap() {
    let Some(e) = embedder() else { return };
    let q = long_query(300);
    let cut = e.query_cut(&q, 32);
    let time = |text: &str| {
        let _ = e.embed(Purpose::Query, &[text]).unwrap();
        let t = Instant::now();
        for _ in 0..3 {
            let _ = e.embed(Purpose::Query, &[text]).unwrap();
        }
        t.elapsed() / 3
    };
    let (cut_t, full_t) = (time(&cut.text), time(&q));
    println!("embedding: cut {cut_t:?}, full {full_t:?}");
    assert!(cut_t < full_t, "{cut_t:?} vs {full_t:?}");
}
