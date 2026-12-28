//! The mandatory parity tests of plan §3 (E1-2), against the committed S-2 fixture (100 inputs
//! from `spikes/embed-candle/inputs.json`; reference vectors from sentence-transformers on PyTorch
//! f32 at truncation 512, and token ids from the Python HF fast tokenizer):
//! - the reference-vector test: min cosine ≥ 0.999;
//! - the token-id parity test: identical ids for every input.
//!
//! They need the model files: `AGENT_MEMORY_MODEL_DIR` (a relative path is taken from the
//! workspace root), else the spike's `spikes/embed-candle/models/granite`. Without them they print
//! a visible `SKIPPED:` line, or fail with `AGENT_MEMORY_REQUIRE_MODEL=1`.
#![forbid(unsafe_code)]

use std::path::PathBuf;
use std::sync::OnceLock;

use agent_memory_core::ports::{Embedder, Purpose};
use agent_memory_embed::{model_or_skip, EmbedConfig, GraniteEmbedder};

fn data(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/data").join(name)
}

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn embedder() -> Option<&'static GraniteEmbedder> {
    static E: OnceLock<Option<GraniteEmbedder>> = OnceLock::new();
    E.get_or_init(|| {
        let default = PathBuf::from("spikes/embed-candle/models/granite");
        let dir = model_or_skip(&root(), Some(&default), "the embedder's reference tests")?;
        let cfg = EmbedConfig {
            model_dir: Some(dir),
            ..Default::default()
        };
        Some(GraniteEmbedder::load(&cfg).expect("the model directory verifies and loads"))
    })
    .as_ref()
}

fn inputs() -> Vec<String> {
    let v: serde_json::Value = serde_json::from_slice(&std::fs::read(data("s2_inputs.json")).unwrap()).unwrap();
    v.as_array()
        .unwrap()
        .iter()
        .map(|x| x["text"].as_str().unwrap().to_string())
        .collect()
}

#[test]
fn token_ids_match_the_python_tokenizer() {
    let Some(e) = embedder() else { return };
    let want: Vec<Vec<u32>> = serde_json::from_slice::<serde_json::Value>(&std::fs::read(data("s2_ref_ids.json")).unwrap())
        .unwrap()
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r.as_array().unwrap().iter().map(|x| x.as_u64().unwrap() as u32).collect())
        .collect();
    let texts = inputs();
    assert_eq!(texts.len(), 100);
    assert_eq!(want.len(), texts.len());
    let mismatched: Vec<usize> = texts
        .iter()
        .zip(&want)
        .enumerate()
        .filter(|(_, (t, w))| e.token_ids(t).unwrap() != **w)
        .map(|(i, _)| i)
        .collect();
    assert!(mismatched.is_empty(), "token ids differ for inputs {mismatched:?}");
}

#[test]
fn embeddings_match_the_reference_vectors() {
    let Some(e) = embedder() else { return };
    let raw = std::fs::read(data("s2_reference_st_f32.f32")).unwrap();
    let reference: Vec<f32> = raw
        .as_chunks::<4>()
        .0
        .iter()
        .map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]]))
        .collect();
    let texts = inputs();
    let dims = e.space().dims as usize;
    assert_eq!(reference.len(), texts.len() * dims);
    let refs: Vec<&str> = texts.iter().map(String::as_str).collect();
    let got = e.embed(Purpose::Document, &refs).unwrap();
    let mut min = f32::MAX;
    for (i, v) in got.iter().enumerate() {
        assert_eq!(v.len(), dims);
        let norm = v.iter().map(|x| x * x).sum::<f32>().sqrt();
        assert!((norm - 1.0).abs() < 1e-4, "input {i} is not unit norm: {norm}");
        let cos: f32 = v.iter().zip(&reference[i * dims..(i + 1) * dims]).map(|(a, b)| a * b).sum();
        min = min.min(cos);
    }
    eprintln!("min cosine against the S-2 reference: {min:.6}");
    assert!(min >= 0.999, "min cosine {min}");
    // The query pool gives the same vectors (no prefixes for this model).
    let q = e.embed(Purpose::Query, &refs[10..12]).unwrap();
    for (a, b) in q.iter().zip(&got[10..12]) {
        let cos: f32 = a.iter().zip(b).map(|(x, y)| x * y).sum();
        assert!(cos > 0.99999, "query vs document {cos}");
    }
}

/// The manifest's code centre on the model's real vectors (the S-2 reference, no model needed):
/// centring balances the bits (storage §10.3), and the resident index finds each vector first.
#[test]
fn the_centre_balances_the_codes_of_real_vectors() {
    use agent_memory_core::model::enums::{Status, Tier};
    use agent_memory_core::model::vectors::{centred_code, code_flags};
    use agent_memory_core::runtime::codes::CodeIndex;
    use agent_memory_core::storage::{CodeRow, EmbeddingSpace, SpaceState, VecRid};
    let raw = std::fs::read(data("s2_reference_st_f32.f32")).unwrap();
    let v: Vec<f32> = raw
        .as_chunks::<4>()
        .0
        .iter()
        .map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]]))
        .collect();
    let m = agent_memory_embed::GRANITE_R2;
    let dims = m.dims as usize;
    let rows: Vec<&[f32]> = v.chunks_exact(dims).collect();
    let centre = m.centre();
    // Share of dimensions whose bit is set in 30-70 % of the vectors.
    let balanced = |c: &[f32]| {
        let codes: Vec<Vec<u8>> = rows.iter().map(|r| centred_code(r, c)).collect();
        (0..dims)
            .filter(|d| {
                let set = codes.iter().filter(|x| x[d / 8] >> (d % 8) & 1 == 1).count() as f64 / codes.len() as f64;
                (0.3..=0.7).contains(&set)
            })
            .count()
    };
    let (plain, centred) = (balanced(&vec![0.0; dims]), balanced(&centre));
    eprintln!("dimensions with balanced bits: plain {plain}, centred {centred} of {dims}");
    assert!(centred > plain + 40, "centring balances the bits: plain {plain}, centred {centred}");
    let space = EmbeddingSpace {
        id: 1,
        name: "granite".into(),
        model: m.model.into(),
        weights_hash: String::new(),
        dims: m.dims,
        pooling: m.pooling.into(),
        query_prefix: String::new(),
        doc_prefix: String::new(),
        max_tokens: m.max_tokens,
        code_center: centre.clone(),
        center_hash: String::new(),
        state: SpaceState::Active,
        created_at: 0,
    };
    let flags = code_flags(Tier::Hot, Status::Active, false);
    let codes = rows
        .iter()
        .enumerate()
        .map(|(i, r)| CodeRow {
            rid: VecRid(i as u64 + 1),
            code: centred_code(r, &centre),
            flags,
        })
        .collect();
    let ix = CodeIndex::build(&space, codes);
    for (i, r) in rows.iter().enumerate() {
        let c = ix.candidates(r, 1, |_| true);
        assert_eq!(c, vec![VecRid(i as u64 + 1)], "input {i}");
    }
}

/// Check singleton projections on both sides of the short-query tile boundaries. The
/// document path uses the original implementation with these same model inputs.
#[test]
fn single_query_and_reference_agree_across_projection_boundaries() {
    let Some(e) = embedder() else { return };
    let texts = [
        "Bento",
        "Which station should we meet at tomorrow?",
        "What was the date Ana preferred for meeting her new project manager?",
        "¿A quién debía llamar después de volver a la oficina la próxima semana?",
        "Where did we last see Maya, 李 and Zoë? Was it before the holiday or after we drove to the coast?",
    ];
    for text in texts {
        let query = e.embed(Purpose::Query, &[text]).unwrap();
        let base = e
            .embed_ids(&[e.token_ids(&format!("{}{text}", e.space().query_prefix)).unwrap()])
            .unwrap();
        let max_diff = query[0].iter().zip(&base[0]).map(|(x, y)| (x - y).abs()).fold(0.0_f32, f32::max);
        let cos: f32 = query[0].iter().zip(&base[0]).map(|(x, y)| x * y).sum();
        assert!(cos > 0.99999 && max_diff < 1e-4, "cosine {cos}, max {max_diff}");
    }
}
