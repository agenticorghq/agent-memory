//! embed-candle-spike: `embed` writes embeddings of inputs.json for the correctness check;
//! `bench` measures load, RSS, latency, throughput and long inputs. See RESULTS.md.

use std::collections::HashMap;
use std::path::PathBuf;
use std::time::Instant;

use anyhow::{Context, Result, bail};
use embed_candle_spike::backends::{self, Embedder};
use embed_candle_spike::{MAX_TOKENS, encode, load_tokenizer, sys};
use serde_json::{Value, json};

struct Args(HashMap<String, String>);

impl Args {
    fn parse(v: &[String]) -> Result<Self> {
        let mut m = HashMap::new();
        let mut it = v.iter();
        while let Some(k) = it.next() {
            let k = k.strip_prefix("--").context("expected --key value")?;
            m.insert(k.to_string(), it.next().context("missing value")?.clone());
        }
        Ok(Self(m))
    }
    fn get(&self, k: &str, default: &str) -> String {
        self.0.get(k).cloned().unwrap_or_else(|| default.to_string())
    }
    fn num(&self, k: &str, default: usize) -> Result<usize> {
        Ok(self.get(k, &default.to_string()).parse()?)
    }
}

fn load_backend(a: &Args, dir: &std::path::Path, pad: u32) -> Result<Box<dyn Embedder>> {
    let threads = a.num("threads", 4)?;
    let onnx = dir.join("onnx").join(a.get("onnx", "model.onnx"));
    let _ = (threads, &onnx, pad);
    Ok(match a.get("backend", "candle").as_str() {
        "candle" => Box::new(backends::CandlePort::load(
            dir,
            backends::parse_dtype(&a.get("dtype", "f32"))?,
            backends::parse_dtype(&a.get("emb", "bf16"))?,
            &a.get("load", "mmap"),
            &a.get("quant", "none"),
            a.num("max-len", 4096)?,
        )?),
        "candle-upstream" => Box::new(backends::CandleUpstream::load(dir)?),
        #[cfg(feature = "ort")]
        "ort" => Box::new(backends::Ort::load(&onnx, threads, pad)?),
        #[cfg(feature = "tract")]
        "tract" => Box::new(backends::Tract::load(&onnx, threads, pad)?),
        b => bail!("backend {b} unknown or not compiled in"),
    })
}

fn main() -> Result<()> {
    let argv: Vec<String> = std::env::args().skip(1).collect();
    let (cmd, rest) = argv.split_first().context("usage: embed-candle-spike embed|bench --key value ...")?;
    let a = Args::parse(rest)?;
    match cmd.as_str() {
        "embed" => embed(&a),
        "bench" => bench(&a),
        "profile" => profile(&a),
        "qcheck" => qcheck(),
        "wcheck" => wcheck(&a),
        _ => bail!("unknown command {cmd}"),
    }
}

/// Embeds every text of inputs.json and writes row-major f32 (N x 384).
fn embed(a: &Args) -> Result<()> {
    let dir = PathBuf::from(a.get("model", "models/granite"));
    let tok = load_tokenizer(&dir, Some(a.num("max-tokens", MAX_TOKENS)?))?;
    let inputs: Vec<Value> = serde_json::from_str(&std::fs::read_to_string(a.get("inputs", "inputs.json"))?)?;
    let ids: Vec<Vec<u32>> = inputs
        .iter()
        .map(|x| encode(&tok, x["text"].as_str().unwrap_or(""), true))
        .collect::<Result<_>>()?;
    if let Some(p) = a.0.get("ids-out") {
        std::fs::write(p, serde_json::to_string(&ids)?)?;
    }
    let pad = tok.get_padding().map(|p| p.pad_id).unwrap_or(179935);
    let mut m = load_backend(a, &dir, pad)?;
    let batch = a.num("batch", 1)?;
    let mut out = Vec::with_capacity(ids.len() * 384);
    for chunk in ids.chunks(batch) {
        for row in m.embed_ids(chunk)? {
            out.extend(row);
        }
    }
    let bytes: Vec<u8> = out.iter().flat_map(|v| v.to_le_bytes()).collect();
    std::fs::write(a.get("out", "out/emb.f32"), bytes)?;
    eprintln!("wrote {} embeddings", ids.len());
    Ok(())
}

fn load_tokenizer_trunc(mut tok: tokenizers::Tokenizer) -> Result<tokenizers::Tokenizer> {
    let trunc = tokenizers::TruncationParams { max_length: MAX_TOKENS, ..Default::default() };
    tok.with_truncation(Some(trunc)).map_err(|e| anyhow::anyhow!(e))?;
    Ok(tok)
}

fn pct(v: &mut [f64], p: f64) -> f64 {
    v.sort_by(|a, b| a.total_cmp(b));
    v[((p * v.len() as f64).ceil() as usize).clamp(1, v.len()) - 1]
}

/// Token sequences of exactly `n` tokens (CLS + content + SEP), cut from a stream of real text.
fn make_input(stream: &[u32], n: usize, offset: usize, cls: u32, sep: u32) -> Vec<u32> {
    let mut v = vec![cls];
    v.extend((0..n - 2).map(|i| stream[(offset + i) % stream.len()]));
    v.push(sep);
    v
}

fn bench(a: &Args) -> Result<()> {
    let dir = PathBuf::from(a.get("model", "models/granite"));
    let runs = a.num("runs", 200)?;
    let mut report = serde_json::Map::new();
    report.insert("label".into(), json!(a.get("label", "")));
    report.insert("args".into(), json!(a.0));
    report.insert("candle_threads".into(), json!(candle_core::utils::get_num_threads()));
    report.insert("rss_start_mb".into(), json!(sys::rss_mb()));

    let t = Instant::now();
    let mut tok = load_tokenizer(&dir, Some(MAX_TOKENS))?;
    let tok_ms = t.elapsed().as_secs_f64() * 1e3;
    let (rss_tok, heap_tok) = (sys::rss_mb(), sys::heap_in_use_mb());

    // Token stream from the fixture texts (no truncation), cycled to build inputs of exact sizes.
    // Same tokenizer instance: a second one would add its ~200 MB to the RSS figures.
    let inputs: Vec<Value> = serde_json::from_str(&std::fs::read_to_string(a.get("inputs", "inputs.json"))?)?;
    let text: Vec<&str> = inputs.iter().filter_map(|x| x["text"].as_str()).collect();
    tok.with_truncation(None).map_err(|e| anyhow::anyhow!(e))?;
    let stream = encode(&tok, &text.join("\n"), false)?;
    let tok = load_tokenizer_trunc(tok)?;
    let pad = tok.get_padding().map(|p| p.pad_id).unwrap_or(179935);
    let t = Instant::now();
    let mut m = load_backend(a, &dir, pad)?;
    let model_ms = t.elapsed().as_secs_f64() * 1e3;
    let (rss_model, hwm_load, heap_model) = (sys::rss_mb(), sys::hwm_mb(), sys::heap_in_use_mb());
    sys::malloc_trim();
    let rss_trim = sys::rss_mb();
    println!(
        "load: tokenizer {tok_ms:.0} ms (RSS {rss_tok:.0} MB, heap {heap_tok:.0} MB), model {model_ms:.0} ms; \
         RSS {rss_model:.0} MB (after malloc_trim {rss_trim:.0}), heap {heap_model:.0} MB, peak {hwm_load:.0} MB"
    );
    report.insert(
        "load".into(),
        json!({"tokenizer_ms": tok_ms, "model_ms": model_ms, "rss_after_tokenizer_mb": rss_tok,
               "heap_after_tokenizer_mb": heap_tok, "rss_after_load_mb": rss_model,
               "rss_after_trim_mb": rss_trim, "heap_after_load_mb": heap_model, "peak_rss_load_mb": hwm_load}),
    );
    let cls = tok.token_to_id("<|startoftext|>").context("cls")?;
    let sep = tok.token_to_id("<|return|>").context("sep")?;

    let t = Instant::now();
    m.embed_ids(&[make_input(&stream, 64, 0, cls, sep)])?;
    let first_ms = t.elapsed().as_secs_f64() * 1e3;
    report.insert("first_embed_64_ms".into(), json!(first_ms));
    report.insert("rss_after_first_embed_mb".into(), json!(sys::rss_mb()));
    println!("first embed (64 tok) {first_ms:.1} ms; RSS {:.0} MB, heap {:.0} MB", sys::rss_mb(), sys::heap_in_use_mb());
    report.insert("heap_after_first_embed_mb".into(), json!(sys::heap_in_use_mb()));
    if a.get("only-load", "0") == "1" {
        if let Some(p) = a.0.get("json") {
            std::fs::write(p, serde_json::to_string_pretty(&Value::Object(report))?)?;
        }
        return Ok(());
    }

    // Tokenization cost for a query of ~64 tokens.
    let q = "Which deployment step failed last week, and did we fix the flaky integration test?";
    let mut tv: Vec<f64> = (0..runs)
        .map(|_| {
            let t = Instant::now();
            let _ = encode(&tok, q, true);
            t.elapsed().as_secs_f64() * 1e3
        })
        .collect();
    report.insert("tokenize_query_p50_ms".into(), json!(pct(&mut tv, 0.5)));

    let mut single = Vec::new();
    for &n in &[16usize, 64, 256, 512] {
        let x = [make_input(&stream, n, 97 * n, cls, sep)];
        for _ in 0..10 {
            m.embed_ids(&x)?;
        }
        let (load, fg) = (sys::loadavg1(), sys::Foreign::start());
        let mut v: Vec<f64> = Vec::with_capacity(runs);
        for _ in 0..runs {
            let t = Instant::now();
            m.embed_ids(&x)?;
            v.push(t.elapsed().as_secs_f64() * 1e3);
        }
        let mean = v.iter().sum::<f64>() / v.len() as f64;
        let (p50, p95) = (pct(&mut v, 0.5), pct(&mut v, 0.95));
        let other = fg.cores();
        println!("single {n:>4} tok: p50 {p50:7.2} ms  p95 {p95:7.2} ms  mean {mean:7.2}  (load {load:.2}, other procs {other:.2} cores)");
        single.push(json!({"tokens": n, "p50_ms": p50, "p95_ms": p95, "mean_ms": mean, "runs": runs,
                           "loadavg1": load, "other_cores": other}));
    }
    report.insert("single".into(), json!(single));
    report.insert("peak_rss_after_512_mb".into(), json!(sys::hwm_mb()));

    let mut batches = Vec::new();
    for &bs in &[8usize, 32, 64] {
        let x: Vec<Vec<u32>> = (0..bs).map(|i| make_input(&stream, 128, 131 * i, cls, sep)).collect();
        m.embed_ids(&x)?;
        let (load, fg) = (sys::loadavg1(), sys::Foreign::start());
        let (t, mut iters) = (Instant::now(), 0usize);
        while iters < 3 || t.elapsed().as_secs_f64() < 3.0 {
            m.embed_ids(&x)?;
            iters += 1;
        }
        let secs = t.elapsed().as_secs_f64();
        let per_s = (iters * bs) as f64 / secs;
        let other = fg.cores();
        println!("batch {bs:>2} x 128 tok: {per_s:7.1} memories/s  ({:.1} ms/batch, load {load:.2}, other {other:.2})", secs * 1e3 / iters as f64);
        batches.push(json!({"batch": bs, "tokens": 128, "memories_per_s": per_s,
                            "ms_per_batch": secs * 1e3 / iters as f64, "loadavg1": load, "other_cores": other}));
    }
    report.insert("batch".into(), json!(batches));
    report.insert("peak_rss_after_batch_mb".into(), json!(sys::hwm_mb()));

    let mut long = Vec::new();
    for &n in &[1024usize, 2048] {
        let x = [make_input(&stream, n, 7 * n, cls, sep)];
        let r = (|| -> Result<Value> {
            m.embed_ids(&x)?;
            let (load, fg) = (sys::loadavg1(), sys::Foreign::start());
            let mut v: Vec<f64> = (0..a.num("long-runs", 10)?)
                .map(|_| {
                    let t = Instant::now();
                    m.embed_ids(&x).map(|_| t.elapsed().as_secs_f64() * 1e3)
                })
                .collect::<Result<_>>()?;
            let (p50, max) = (pct(&mut v, 0.5), pct(&mut v, 1.0));
            let other = fg.cores();
            println!("long {n:>4} tok: p50 {p50:8.1} ms  max {max:8.1} ms  peak RSS {:.0} MB (load {load:.2}, other {other:.2})", sys::hwm_mb());
            Ok(json!({"tokens": n, "p50_ms": p50, "max_ms": max, "peak_rss_mb": sys::hwm_mb(),
                      "loadavg1": load, "other_cores": other}))
        })();
        long.push(r.unwrap_or_else(|e| json!({"tokens": n, "error": e.to_string()})));
    }
    report.insert("long".into(), json!(long));
    report.insert("rss_end_mb".into(), json!(sys::rss_mb()));
    report.insert("peak_rss_end_mb".into(), json!(sys::hwm_mb()));

    if let Some(p) = a.0.get("json") {
        std::fs::write(p, serde_json::to_string_pretty(&Value::Object(report))?)?;
    }
    Ok(())
}

/// Per-op breakdown of the candle port (run with SPIKE_PROFILE=1).
fn profile(a: &Args) -> Result<()> {
    use embed_candle_spike::granite::prof;
    let dir = PathBuf::from(a.get("model", "models/granite"));
    let mut m = load_backend(a, &dir, 179935)?;
    for &(b, n, runs) in &[(1usize, 16usize, 50usize), (1, 64, 50), (1, 512, 10), (32, 128, 3)] {
        let x: Vec<Vec<u32>> = (0..b).map(|i| make_input(&(1000..9000).collect::<Vec<u32>>(), n, 37 * i, 179934, 179938)).collect();
        for _ in 0..3 {
            m.embed_ids(&x)?;
        }
        prof::take();
        let t = Instant::now();
        for _ in 0..runs {
            m.embed_ids(&x)?;
        }
        let total = t.elapsed().as_secs_f64() * 1e3 / runs as f64;
        let mut ops = prof::take();
        ops.sort_by(|x, y| y.1.total_cmp(&x.1));
        let covered: f64 = ops.iter().map(|o| o.1).sum::<f64>() * 1e3 / runs as f64;
        println!("== batch {b} x {n} tokens: {total:.2} ms per call ({covered:.2} ms in profiled ops)");
        for (name, secs, calls) in ops {
            let ms = secs * 1e3 / runs as f64;
            println!("  {name:20} {ms:8.2} ms  {:5.1} %  ({} calls)", 100.0 * ms / total, calls / runs as u64);
        }
    }
    Ok(())
}

/// Dense vs candle QMatMul on random data, per shape used by the model: relative error.
fn qcheck() -> Result<()> {
    use candle_core::quantized::{GgmlDType, QMatMul, QTensor};
    use candle_core::{Device, Module, Tensor};
    let dev = Device::Cpu;
    for &(m, k, n) in &[(1, 384, 1152), (4, 384, 1152), (16, 384, 1152), (64, 384, 1536), (64, 1536, 384), (16, 1536, 384), (1, 1536, 384), (5, 1536, 384)] {
        let w = (Tensor::randn(0f32, 1.0, (n, k), &dev)? * 0.05)?;
        let x = Tensor::randn(0f32, 1.0, (1, m, k), &dev)?;
        let dense = x.broadcast_matmul(&w.t()?)?;
        let mut line = format!("m {m:>3} k {k:>4} n {n:>4}:");
        for q in [GgmlDType::Q8_0, GgmlDType::Q4_0] {
            let qm = QMatMul::from_qtensor(QTensor::quantize(&w, q)?)?;
            let y = qm.forward(&x)?;
            let err = ((&y - &dense)?.sqr()?.sum_all()?.to_scalar::<f32>()? / dense.sqr()?.sum_all()?.to_scalar::<f32>()?).sqrt();
            line += &format!("  {q:?} rel.err {err:.4}");
        }
        println!("{line}");
    }
    Ok(())
}

/// Q8_0 round-trip error of each real weight matrix, and its largest |w| relative to its RMS.
fn wcheck(a: &Args) -> Result<()> {
    use candle_core::quantized::{GgmlDType, QTensor};
    use candle_core::{DType, Device};
    let f = embed_candle_spike::stfile::StFile::open(&PathBuf::from(a.get("model", "models/granite")).join("model.safetensors"))?;
    let mut names: Vec<&String> = f.names().filter(|n| n.contains("layers.0.") || n.contains("layers.11.")).collect();
    names.sort();
    for name in names {
        let w = f.tensor(name)?.to_dtype(DType::F32)?;
        if w.rank() != 2 {
            continue;
        }
        let rms = w.sqr()?.mean_all()?.to_scalar::<f32>()?.sqrt();
        let max = w.abs()?.max_all()?.to_scalar::<f32>()?;
        let d = QTensor::quantize(&w, GgmlDType::Q8_0)?.dequantize(&Device::Cpu)?;
        let err = ((&d - &w)?.sqr()?.mean_all()?.to_scalar::<f32>()?.sqrt()) / rms;
        let cs = (d.dims(), w.dims());
        println!("{name:32} {:?} rms {rms:.4} max/rms {:7.1}  q8_0 rel.err {err:.5}  shapes {:?}", w.dims(), max / rms, cs);
    }
    Ok(())
}
