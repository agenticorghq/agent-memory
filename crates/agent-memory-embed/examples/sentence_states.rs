//! What the models make of every line of a file: the input of `tools/train-wishes/fit.py`.
//!
//! `cargo run --release -p agent-memory-embed --example sentence_states -- <curator dir> <lines> > states.tsv`

use std::path::Path;

use agent_memory_core::ports::Said;
use agent_memory_embed::curator::LocalSlmCurator;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [curator, lines] = &args[..] else {
        return Err("usage: sentence_states <curator dir> <lines>".into());
    };
    let curator = LocalSlmCurator::load(Path::new(curator), 1, 4)?;
    let text = std::fs::read_to_string(lines)?;
    for batch in text.lines().collect::<Vec<_>>().chunks(16) {
        let said: Vec<Said<'_>> = batch.iter().map(|text| Said { speaker: "user", text }).collect();
        for state in curator.sentence_states(&said)? {
            println!("{}", state.iter().map(f32::to_string).collect::<Vec<_>>().join("\t"));
        }
    }
    Ok(())
}
