//! Size probe: baseline + tokenizers (fancy-regex).
fn main() -> anyhow::Result<()> {
    let mut a = std::env::args().skip(1);
    let dir = std::path::PathBuf::from(a.next().unwrap_or_default());
    let v: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(dir.join("config.json"))?)?;
    let tok = embed_candle_spike::load_tokenizer(&dir, Some(512))?;
    let ids = embed_candle_spike::encode(&tok, &a.next().unwrap_or_default(), true)?;
    println!("{} {:?}", v.as_object().map(|o| o.len()).unwrap_or(0), ids);
    Ok(())
}
