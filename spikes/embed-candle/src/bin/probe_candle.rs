//! Size probe: baseline + tokenizers + the candle embedding path.
use embed_candle_spike::backends::Embedder;
fn main() -> anyhow::Result<()> {
    let mut a = std::env::args().skip(1);
    let dir = std::path::PathBuf::from(a.next().unwrap_or_default());
    let v: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(dir.join("config.json"))?)?;
    let tok = embed_candle_spike::load_tokenizer(&dir, Some(512))?;
    let ids = embed_candle_spike::encode(&tok, &a.next().unwrap_or_default(), true)?;
    let quant = a.next().unwrap_or_else(|| "none".into());
    let mut m = embed_candle_spike::backends::CandlePort::load(&dir, candle_core::DType::F32, candle_core::DType::BF16, "pread", &quant, 512)?;
    let e = m.embed_ids(&[ids])?;
    println!("{} {:?}", v.as_object().map(|o| o.len()).unwrap_or(0), &e[0][..4]);
    Ok(())
}
