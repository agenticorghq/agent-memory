use super::*;

fn bf16_bytes(vals: &[f32]) -> Vec<u8> {
    vals.iter().flat_map(|v| ((v.to_bits() >> 16) as u16).to_le_bytes()).collect()
}

#[allow(clippy::too_many_arguments)]
fn build_test_adapter(
    hidden: usize,
    inter: usize,
    first_layer: usize,
    num_layers: usize,
    rank: usize,
    targets_mask: u32,
    num_states: usize,
    weights_hash: [u8; 32],
) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(MAGIC);
    for v in [
        VERSION,
        hidden as u32,
        inter as u32,
        first_layer as u32,
        num_layers as u32,
        rank as u32,
        targets_mask,
        num_states as u32,
        256u32,
        64u32,
        0u32,
    ] {
        out.extend_from_slice(&v.to_le_bytes());
    }
    out.extend_from_slice(&weights_hash);
    assert_eq!(out.len(), HEADER_LEN);
    let make_weights =
        |n: usize, seed: usize| -> Vec<f32> { (0..n).map(|i| (((i * 29 + seed * 13 + 7) % 89) as f32 - 44.0) / 100.0).collect() };
    for l in 0..num_layers {
        if targets_mask & TARGET_WQKV != 0 {
            out.extend_from_slice(&bf16_bytes(&make_weights(hidden * rank, 1 + l * 8)));
            out.extend_from_slice(&bf16_bytes(&make_weights(rank * 3 * hidden, 2 + l * 8)));
        }
        if targets_mask & TARGET_WO != 0 {
            out.extend_from_slice(&bf16_bytes(&make_weights(hidden * rank, 3 + l * 8)));
            out.extend_from_slice(&bf16_bytes(&make_weights(rank * hidden, 4 + l * 8)));
        }
        if targets_mask & TARGET_WI != 0 {
            out.extend_from_slice(&bf16_bytes(&make_weights(hidden * rank, 5 + l * 8)));
            out.extend_from_slice(&bf16_bytes(&make_weights(rank * 2 * inter, 6 + l * 8)));
        }
        if targets_mask & TARGET_MLP_WO != 0 {
            out.extend_from_slice(&bf16_bytes(&make_weights(inter * rank, 7 + l * 8)));
            out.extend_from_slice(&bf16_bytes(&make_weights(rank * hidden, 8 + l * 8)));
        }
    }
    for _ in 0..(num_states * hidden) {
        out.extend_from_slice(&0.1f32.to_le_bytes());
    }
    out.extend_from_slice(&0.5f32.to_le_bytes());
    out
}

#[test]
fn round_trips_valid_adapter_and_rejects_corrupt_or_mismatched() {
    let hash = *blake3::hash(b"granite-test").as_bytes();
    let bytes = build_test_adapter(8, 16, 2, 2, 4, TARGET_WQKV | TARGET_WO, 2, hash);
    let parsed = SecondStageAdapter::from_bytes(&bytes).expect("valid AM2C adapter");
    assert_eq!(parsed.hidden, 8);
    assert_eq!(parsed.intermediate, 16);
    assert_eq!(parsed.first_layer, 2);
    assert_eq!(parsed.num_layers, 2);
    assert!(parsed.layer(1).is_none());
    assert!(parsed.layer(2).is_some());
    assert!(parsed.layer(4).is_none());
    assert!(parsed.verify_weights_hash(&blake3::hash(b"granite-test").to_hex()).is_ok());
    assert!(parsed.verify_weights_hash(&blake3::hash(b"other-model").to_hex()).is_err());

    // Truncated or trailing bytes must fail closed.
    assert!(SecondStageAdapter::from_bytes(&bytes[..bytes.len() - 4]).is_err());
    let mut extra = bytes.clone();
    extra.push(0);
    assert!(SecondStageAdapter::from_bytes(&extra).is_err());
    // Bad magic must fail closed.
    let mut bad = bytes.clone();
    bad[0] = b'X';
    assert!(SecondStageAdapter::from_bytes(&bad).is_err());

    // Non-finite BF16 LoRA weight (NaN = 0x7fc0) must fail closed.
    let mut nan_lora = bytes.clone();
    nan_lora[HEADER_LEN..HEADER_LEN + 2].copy_from_slice(&0x7fc0u16.to_le_bytes());
    assert!(SecondStageAdapter::from_bytes(&nan_lora).is_err());

    // Non-finite F32 readout weight and bias must fail closed.
    let mut nan_readout = bytes.clone();
    let ro_bias_off = nan_readout.len() - 4;
    nan_readout[ro_bias_off..].copy_from_slice(&f32::NAN.to_le_bytes());
    assert!(SecondStageAdapter::from_bytes(&nan_readout).is_err());
    let mut inf_readout = bytes;
    let ro_w_off = inf_readout.len() - 8;
    inf_readout[ro_w_off..ro_w_off + 4].copy_from_slice(&f32::INFINITY.to_le_bytes());
    assert!(SecondStageAdapter::from_bytes(&inf_readout).is_err());
}

#[test]
fn rejects_malformed_huge_header_dims_without_oom() {
    let mut header = Vec::with_capacity(HEADER_LEN);
    header.extend_from_slice(MAGIC);
    for v in [
        VERSION,
        8u32,
        16u32,
        0u32,
        u32::MAX, // huge num_layers in an 80-byte buffer
        4u32,
        TARGET_WQKV,
        2u32,
        256u32,
        64u32,
        0u32,
    ] {
        header.extend_from_slice(&v.to_le_bytes());
    }
    header.extend_from_slice(&[0u8; 32]);
    assert_eq!(header.len(), HEADER_LEN);
    assert!(SecondStageAdapter::from_bytes(&header).is_err());

    // Overflowing hidden*3 must also fail closed.
    header[8..12].copy_from_slice(&u32::MAX.to_le_bytes());
    header[20..24].copy_from_slice(&1u32.to_le_bytes());
    assert!(SecondStageAdapter::from_bytes(&header).is_err());
}

#[test]
fn lora_pair_matches_exact_product() {
    // x = [[1, 2]], A = [[1, 0], [0, 1]] (rank 2), B = [[2, 3, 4], [5, 6, 7]]
    // x @ A = [1, 2]; (x @ A) @ B = [12, 15, 18]
    let pair = LoraPair {
        in_dim: 2,
        out_dim: 3,
        rank: 2,
        a: vec![1.0, 0.0, 0.0, 1.0],
        b: vec![2.0, 3.0, 4.0, 5.0, 6.0, 7.0],
    };
    let mut out = vec![10.0, 20.0, 30.0];
    pair.add_to(&[1.0, 2.0], 1, &mut out);
    assert_eq!(out, vec![22.0, 35.0, 48.0]);
}

#[test]
fn lora_pair_glu_slice_matches_full_add_to_across_uneven_and_padded_slices() {
    let (in_dim, inter, rank, tokens) = (6usize, 19usize, 4usize, 3usize);
    let a: Vec<f32> = (0..in_dim * rank).map(|i| (((i * 19 + 5) % 41) as f32 - 20.0) / 30.0).collect();
    let b: Vec<f32> = (0..rank * 2 * inter).map(|i| (((i * 23 + 11) % 53) as f32 - 26.0) / 40.0).collect();
    let x: Vec<f32> = (0..tokens * in_dim).map(|i| (((i * 17 + 3) % 37) as f32 - 18.0) / 25.0).collect();
    let pair = LoraPair {
        in_dim,
        out_dim: 2 * inter,
        rank,
        a,
        b,
    };

    // Reference full [act | gate] output starting from non-zero base values.
    let base: Vec<f32> = (0..tokens * 2 * inter).map(|i| (i as f32) * 0.01 - 0.5).collect();
    let mut expected = base.clone();
    pair.add_to(&x, tokens, &mut expected);

    // Split inter=19 into tile_n=4 blocks (5 blocks -> padded width 20 > inter=19) across of=2, 3, 5.
    let tile_n = 4usize;
    let blocks = inter.div_ceil(tile_n);
    assert!(blocks * tile_n > inter, "must exercise col_start + width > inter tail");

    for of in [2usize, 3, 5] {
        for part in 0..of {
            let b_start = blocks * part / of;
            let b_end = blocks * (part + 1) / of;
            let col_start = b_start * tile_n;
            let width = (b_end - b_start) * tile_n;
            if width == 0 {
                continue;
            }
            let sentinel = -999.25f32;
            let mut act_slice = vec![sentinel; tokens * width];
            let mut gate_slice = vec![sentinel; tokens * width];
            let valid = width.min(inter.saturating_sub(col_start));
            for t in 0..tokens {
                for j in 0..valid {
                    act_slice[t * width + j] = base[t * 2 * inter + col_start + j];
                    gate_slice[t * width + j] = base[t * 2 * inter + inter + col_start + j];
                }
            }
            pair.add_to_glu_slice(&x, tokens, col_start, width, inter, &mut act_slice, &mut gate_slice);
            for t in 0..tokens {
                for j in 0..valid {
                    let exp_act = expected[t * 2 * inter + col_start + j];
                    let exp_gate = expected[t * 2 * inter + inter + col_start + j];
                    assert!(
                        (act_slice[t * width + j] - exp_act).abs() <= 1e-5,
                        "act mismatch of={of} part={part} t={t} j={j}: got {} vs {}",
                        act_slice[t * width + j],
                        exp_act
                    );
                    assert!(
                        (gate_slice[t * width + j] - exp_gate).abs() <= 1e-5,
                        "gate mismatch of={of} part={part} t={t} j={j}: got {} vs {}",
                        gate_slice[t * width + j],
                        exp_gate
                    );
                }
                // Tail lanes past `inter` must remain untouched.
                for j in valid..width {
                    assert_eq!(act_slice[t * width + j], sentinel);
                    assert_eq!(gate_slice[t * width + j], sentinel);
                }
            }
        }
    }
}

#[test]
fn synthetic_granite_scores_with_adapter_without_mutating_embeddings() {
    use crate::crew::Crew;
    use crate::granite::{Config, Granite, TOK_EMB};
    use crate::quant::WeightQuant;
    use crate::stfile::StFile;

    let (vocab, h, inter, layers, heads) = (16usize, 8usize, 16usize, 2usize, 2usize);
    let mut tensors: Vec<(String, Vec<usize>, Vec<f32>)> = Vec::new();
    let make = |n: usize, seed: usize| -> Vec<f32> { (0..n).map(|i| (((i * 31 + seed * 17) % 97) as f32 - 48.0) / 200.0).collect() };
    tensors.push((TOK_EMB.into(), vec![vocab, h], make(vocab * h, 1)));
    tensors.push(("embeddings.norm.weight".into(), vec![h], vec![1.0; h]));
    tensors.push(("final_norm.weight".into(), vec![h], vec![1.0; h]));
    for i in 0..layers {
        if i > 0 {
            tensors.push((format!("layers.{i}.attn_norm.weight"), vec![h], vec![1.0; h]));
        }
        tensors.push((format!("layers.{i}.attn.Wqkv.weight"), vec![3 * h, h], make(3 * h * h, 10 + i)));
        tensors.push((format!("layers.{i}.attn.Wo.weight"), vec![h, h], make(h * h, 20 + i)));
        tensors.push((format!("layers.{i}.mlp_norm.weight"), vec![h], vec![1.0; h]));
        tensors.push((format!("layers.{i}.mlp.Wi.weight"), vec![2 * inter, h], make(2 * inter * h, 30 + i)));
        tensors.push((format!("layers.{i}.mlp.Wo.weight"), vec![h, inter], make(h * inter, 40 + i)));
    }

    // Write a minimal safetensors file to temp dir.
    let mut header_map = serde_json::Map::new();
    let mut data = Vec::<u8>::new();
    for (name, shape, vals) in &tensors {
        let start = data.len();
        for v in vals {
            data.extend_from_slice(&v.to_le_bytes());
        }
        let end = data.len();
        header_map.insert(
            name.clone(),
            serde_json::json!({
                "dtype": "F32",
                "shape": shape,
                "data_offsets": [start, end]
            }),
        );
    }
    let header_bytes = serde_json::to_vec(&serde_json::Value::Object(header_map)).unwrap();
    let path = std::env::temp_dir().join(format!("am-granite-s2-{}.safetensors", std::process::id()));
    let mut file_bytes = Vec::with_capacity(8 + header_bytes.len() + data.len());
    file_bytes.extend_from_slice(&(header_bytes.len() as u64).to_le_bytes());
    file_bytes.extend_from_slice(&header_bytes);
    file_bytes.extend_from_slice(&data);
    std::fs::write(&path, &file_bytes).unwrap();

    let st = Arc::new(StFile::open(&path).unwrap());
    let cfg = Config {
        vocab_size: vocab,
        hidden_size: h,
        num_hidden_layers: layers,
        num_attention_heads: heads,
        head_dim: h / heads,
        intermediate_size: inter,
        norm_eps: 1e-5,
        global_attn_every_n_layers: 1,
        global_rope_theta: 10_000.0,
        local_attention: 128,
        local_rope_theta: 10_000.0,
        hidden_activation: "silu".into(),
        pad_token_id: 0,
        biases: false,
    };
    let granite = Arc::new(Granite::load(&st, st.clone(), &cfg, 64, WeightQuant::Bf16).unwrap());
    let crew = Crew::alone();
    let seqs: [&[u32]; 2] = [&[1, 3, 4, 2, 5, 2], &[1, 6, 2, 7, 8, 9, 2]];

    let emb_before = granite.embed_batch(&seqs, &crew).unwrap();
    let hash = *blake3::hash(&file_bytes).as_bytes();
    let adapter_attn =
        Arc::new(SecondStageAdapter::from_bytes(&build_test_adapter(h, inter, 0, layers, 4, TARGET_WQKV | TARGET_WO, 2, hash)).unwrap());
    let scores_attn = granite.score_batch_with_adapter(&seqs, &adapter_attn, &crew).unwrap();
    assert_eq!(scores_attn.len(), 2);
    assert!(scores_attn.iter().all(|s| s.is_finite() && (0.0..=1.0).contains(s)));

    // Also test full targets (wqkv + wo + wi + mlp_wo).
    let adapter_all = Arc::new(
        SecondStageAdapter::from_bytes(&build_test_adapter(
            h,
            inter,
            0,
            layers,
            4,
            TARGET_WQKV | TARGET_WO | TARGET_WI | TARGET_MLP_WO,
            2,
            hash,
        ))
        .unwrap(),
    );
    let scores_all = granite.score_batch_with_adapter(&seqs, &adapter_all, &crew).unwrap();
    assert_eq!(scores_all.len(), 2);
    assert!(scores_all.iter().all(|s| s.is_finite() && (0.0..=1.0).contains(s)));

    // Multi-threaded Crew must match single-threaded scores for --targets all (including wi).
    let mt_crew = Crew::new(4, "s2-mt").unwrap();
    let scores_all_mt = granite.score_batch_with_adapter(&seqs, &adapter_all, &mt_crew).unwrap();
    assert_eq!(scores_all_mt.len(), scores_all.len());
    for (a, b) in scores_all.iter().zip(&scores_all_mt) {
        assert!((a - b).abs() <= 1e-5, "single-thread {a} vs multi-thread {b}");
    }

    // Shared embedding weights must remain bit-identical after adapted passes.
    let emb_after = granite.embed_batch(&seqs, &crew).unwrap();
    assert_eq!(emb_before, emb_after);

    // Startup dimension validation rejects mismatched hidden, intermediate, layer range, and num_states.
    let bad_hidden = SecondStageAdapter::from_bytes(&build_test_adapter(h + 2, inter, 0, layers, 4, TARGET_WO, 2, hash)).unwrap();
    assert!(granite.validate_adapter(&bad_hidden).is_err());
    let bad_inter = SecondStageAdapter::from_bytes(&build_test_adapter(h, inter + 2, 0, layers, 4, TARGET_WO, 2, hash)).unwrap();
    assert!(granite.validate_adapter(&bad_inter).is_err());
    let bad_layers = SecondStageAdapter::from_bytes(&build_test_adapter(h, inter, 1, layers, 4, TARGET_WO, 2, hash)).unwrap();
    assert!(granite.validate_adapter(&bad_layers).is_err());
    let bad_states = SecondStageAdapter::from_bytes(&build_test_adapter(h, inter, 0, layers, 4, TARGET_WO, layers + 1, hash)).unwrap();
    assert!(granite.validate_adapter(&bad_states).is_err());

    let _ = std::fs::remove_file(path);
}

#[test]
fn synthetic_granite_multithread_wi_lora_splits_and_matches_single_thread() {
    use crate::crew::Crew;
    use crate::granite::{Config, Granite, TOK_EMB};
    use crate::quant::WeightQuant;
    use crate::stfile::StFile;

    // Dimensions chosen so 2 * total_tokens * inter * h > PARALLEL_THRESHOLD (750_000),
    // forcing `wi_act.parts(2 * s.count, 4) > 1` on Crew::new(4).
    let (vocab, h, inter, layers, heads) = (32usize, 64usize, 256usize, 2usize, 4usize);
    let mut tensors: Vec<(String, Vec<usize>, Vec<f32>)> = Vec::new();
    let make = |n: usize, seed: usize| -> Vec<f32> { (0..n).map(|i| (((i * 31 + seed * 17) % 97) as f32 - 48.0) / 200.0).collect() };
    tensors.push((TOK_EMB.into(), vec![vocab, h], make(vocab * h, 1)));
    tensors.push(("embeddings.norm.weight".into(), vec![h], vec![1.0; h]));
    tensors.push(("final_norm.weight".into(), vec![h], vec![1.0; h]));
    for i in 0..layers {
        if i > 0 {
            tensors.push((format!("layers.{i}.attn_norm.weight"), vec![h], vec![1.0; h]));
        }
        tensors.push((format!("layers.{i}.attn.Wqkv.weight"), vec![3 * h, h], make(3 * h * h, 10 + i)));
        tensors.push((format!("layers.{i}.attn.Wo.weight"), vec![h, h], make(h * h, 20 + i)));
        tensors.push((format!("layers.{i}.mlp_norm.weight"), vec![h], vec![1.0; h]));
        tensors.push((format!("layers.{i}.mlp.Wi.weight"), vec![2 * inter, h], make(2 * inter * h, 30 + i)));
        tensors.push((format!("layers.{i}.mlp.Wo.weight"), vec![h, inter], make(h * inter, 40 + i)));
    }

    let mut header_map = serde_json::Map::new();
    let mut data = Vec::<u8>::new();
    for (name, shape, vals) in &tensors {
        let start = data.len();
        for v in vals {
            data.extend_from_slice(&v.to_le_bytes());
        }
        let end = data.len();
        header_map.insert(
            name.clone(),
            serde_json::json!({
                "dtype": "F32",
                "shape": shape,
                "data_offsets": [start, end]
            }),
        );
    }
    let header_bytes = serde_json::to_vec(&serde_json::Value::Object(header_map)).unwrap();
    let path = std::env::temp_dir().join(format!("am-granite-s2-mt-{}.safetensors", std::process::id()));
    let mut file_bytes = Vec::with_capacity(8 + header_bytes.len() + data.len());
    file_bytes.extend_from_slice(&(header_bytes.len() as u64).to_le_bytes());
    file_bytes.extend_from_slice(&header_bytes);
    file_bytes.extend_from_slice(&data);
    std::fs::write(&path, &file_bytes).unwrap();

    let st = Arc::new(StFile::open(&path).unwrap());
    let cfg = Config {
        vocab_size: vocab,
        hidden_size: h,
        num_hidden_layers: layers,
        num_attention_heads: heads,
        head_dim: h / heads,
        intermediate_size: inter,
        norm_eps: 1e-5,
        global_attn_every_n_layers: 1,
        global_rope_theta: 10_000.0,
        local_attention: 128,
        local_rope_theta: 10_000.0,
        hidden_activation: "silu".into(),
        pad_token_id: 0,
        biases: false,
    };
    let granite = Arc::new(Granite::load(&st, st.clone(), &cfg, 64, WeightQuant::Bf16).unwrap());
    let seq1: Vec<u32> = (0..50).map(|i| ((i * 7 + 1) % (vocab - 2) + 1) as u32).collect();
    let seq2: Vec<u32> = (0..50).map(|i| ((i * 11 + 3) % (vocab - 2) + 1) as u32).collect();
    let seqs: [&[u32]; 2] = [&seq1, &seq2];
    let total_tokens = seq1.len() + seq2.len();

    // Must actually split `wi` across multiple Crew parts (not degenerate `of == 1`).
    assert!(
        granite.wi_parts(total_tokens, 4) > 1,
        "expected wi_act.parts(2 * {total_tokens}, 4) > 1"
    );

    let hash = *blake3::hash(&file_bytes).as_bytes();
    let adapter_all = Arc::new(
        SecondStageAdapter::from_bytes(&build_test_adapter(
            h,
            inter,
            0,
            layers,
            4,
            TARGET_WQKV | TARGET_WO | TARGET_WI | TARGET_MLP_WO,
            2,
            hash,
        ))
        .unwrap(),
    );
    let st_scores = granite.score_batch_with_adapter(&seqs, &adapter_all, &Crew::alone()).unwrap();
    let mt_crew = Crew::new(4, "s2-wi-mt").unwrap();
    let mt_scores = granite.score_batch_with_adapter(&seqs, &adapter_all, &mt_crew).unwrap();
    assert_eq!(st_scores.len(), mt_scores.len());
    for (a, b) in st_scores.iter().zip(&mt_scores) {
        assert!((a - b).abs() <= 1e-5, "single-thread {a} vs multi-thread {b}");
    }

    let _ = std::fs::remove_file(path);
}

#[test]
fn trained_granite_r2_adapter_loads_and_matches_manifest_when_present() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../artifacts/second_stage_granite_r2.bin");
    if !path.is_file() {
        return;
    }
    let adapter = SecondStageAdapter::load_file(&path).expect("trained AM2C adapter must parse cleanly");
    assert_eq!(adapter.hidden, 384);
    assert_eq!(adapter.intermediate, 1536);
    assert_eq!(adapter.first_layer, 0);
    assert_eq!(adapter.num_layers, 12);
    assert_eq!(adapter.rank, 16);
    assert_eq!(
        adapter.targets_mask,
        TARGET_WQKV | TARGET_WO | TARGET_WI | TARGET_MLP_WO,
        "unexpected targets_mask: {}",
        adapter.targets_mask
    );
    assert_eq!(adapter.num_states, 3);
    assert_eq!(adapter.max_tokens, 256);
    assert_eq!(adapter.query_max_tokens, 64);

    let expected_hex = crate::manifest::GRANITE_R2
        .files
        .iter()
        .find(|f| f.name == crate::manifest::WEIGHTS)
        .expect("GRANITE_R2 weights entry")
        .blake3;
    let actual_hex: String = adapter.weights_blake3.iter().map(|b| format!("{b:02x}")).collect();
    assert_eq!(actual_hex, expected_hex, "adapter weights_blake3 must match pinned GRANITE_R2");
}
