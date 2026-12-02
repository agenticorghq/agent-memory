//! Size probe baseline: std + anyhow + serde_json (which the server has anyway).
fn main() -> anyhow::Result<()> {
    let arg = std::env::args().nth(1).unwrap_or_default();
    let v: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(arg)?)?;
    println!("{}", v.as_array().map(Vec::len).unwrap_or(0));
    Ok(())
}
