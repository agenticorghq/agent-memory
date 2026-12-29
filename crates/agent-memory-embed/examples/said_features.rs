//! What the models say about every labelled sentence next to every memory: the input of `tools/train-said/fit.py`.
//!
//! `cargo run --release -p agent-memory-embed --example said_features -- <verifier dir> <sentences> <embedder dir>`

use std::path::Path;

use agent_memory_core::ports::{Embedder, Purpose, Verifier};
use agent_memory_embed::verifier::BertVerifier;
use agent_memory_embed::{EmbedConfig, GraniteEmbedder, WeightQuant};

type Failure = Box<dyn std::error::Error>;

fn main() -> Result<(), Failure> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [verifier, sentences, embedder] = &args[..] else {
        return Err("usage: said_features <verifier dir> <sentences> <embedder dir>".into());
    };
    let verifier = BertVerifier::load(Path::new(verifier), 160, 4, WeightQuant::VERIFIER)?;
    let embedder = GraniteEmbedder::load_from(Path::new(embedder), &EmbedConfig::default())?;
    let text = std::fs::read_to_string(sentences)?;
    let (mut memories, mut said) = (vec![], vec![]);
    for line in text.lines() {
        if let Some(memory) = line.strip_prefix("M: ") {
            memories.push(memory);
        } else if let Some((mark @ ("+u" | "-u" | "+a" | "-a"), sentence)) = line.split_once(": ") {
            said.push((memories.len() - 1, &mark[..1], sentence));
        }
    }
    let embed = |texts: Vec<&str>| -> Result<Vec<Vec<f32>>, Failure> {
        let mut out = vec![];
        for batch in texts.chunks(16) {
            out.extend(embedder.embed(Purpose::Document, batch)?);
        }
        Ok(out)
    };
    let (vectors, said_vectors) = (embed(memories.clone())?, embed(said.iter().map(|s| s.2).collect())?);
    for (i, memory) in memories.iter().enumerate() {
        for (batch, near) in said.chunks(16).zip(said_vectors.chunks(16)) {
            let pairs: Vec<(&str, &str)> = batch.iter().flat_map(|s| [(s.2, *memory), (*memory, s.2)]).collect();
            let relations = verifier.relate(&pairs)?.ok_or("this verifier cannot compare")?;
            let scores = verifier.verify(&pairs)?;
            for (j, (of, mark, sentence)) in batch.iter().enumerate() {
                let alike: f32 = vectors[i].iter().zip(&near[j]).map(|(a, b)| a * b).sum();
                print!("{}\t{alike:.3}", if *of == i { mark } else { "x" });
                for (r, s) in relations[2 * j..2 * j + 2].iter().zip(&scores[2 * j..]) {
                    print!("\t{:.3}\t{:.3}\t{:.3}\t{:.3}", r.same, r.replaces, r.conflicts, s.support);
                }
                println!("\t{memory}\t{sentence}");
            }
        }
    }
    Ok(())
}
