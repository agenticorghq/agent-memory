//! INT8 against the file's own precision on the real models: embedding cosines, verifier scores,
//! and (`--ignored`) a speed report. Skipped without `AGENT_MEMORY_MODEL_DIR`.

use std::path::Path;
use std::time::Instant;

use agent_memory_core::ports::{Embedder, Purpose, Verifier};
use agent_memory_embed::{model_or_skip, verifier::BertVerifier, EmbedConfig, GraniteEmbedder, WeightQuant};

const PEOPLE: [&str; 3] = ["Ada", "Tomás", "Inês"];

/// 54 sentences in English, Spanish and Portuguese, 4 to about 60 tokens.
fn sentences() -> Vec<String> {
    let frames = [
        "Where does {} keep the spare keys?",
        "{} moved the billing service to port 9443 after the March incident.",
        "{} prefers written summaries over calls, unless a release is blocked.",
        "Last Tuesday {} replaced the rear brake cable, cleaned the chain, and noted that the front tyre will need changing before the long ride in June.",
        "deploy --region eu-west-1 --owner {}",
        "{} said the invoice was 240 euros; the bank shows 315.",
        "¿Dónde guarda {} las llaves de repuesto?",
        "{} cambió el puerto del servicio de pagos al 9443 después del incidente.",
        "{} prefiere resúmenes escritos y no llamadas, salvo que haya una entrega bloqueada.",
        "El martes pasado {} cambió el cable del freno y anotó que la rueda delantera no llegará al verano.",
        "{} dijo que la factura era de 240 euros.",
        "Reunión con {} el jueves a las diez.",
        "Onde é que {} guarda as chaves suplentes?",
        "{} mudou o serviço de pagamentos para a porta 9443 depois do incidente.",
        "{} prefere resumos escritos a chamadas, exceto quando uma entrega está bloqueada.",
        "Na terça-feira passada {} trocou o cabo do travão e escreveu que o pneu da frente não chega ao verão.",
        "{} disse que a fatura era de 240 euros.",
        "Reunião com {} na quinta às dez.",
    ];
    PEOPLE.iter().flat_map(|p| frames.iter().map(move |f| f.replace("{}", p))).collect()
}

fn embedder(dir: &Path, quant: WeightQuant, query_threads: usize) -> GraniteEmbedder {
    GraniteEmbedder::load(&EmbedConfig {
        model_dir: Some(dir.to_path_buf()),
        quant,
        query_threads,
        ..EmbedConfig::default()
    })
    .expect("load the embedder")
}

#[test]
fn int8_embeddings_stay_within_a_cosine_of_0_995() {
    let Some(dir) = model_or_skip(Path::new("../.."), None, "weight_quant") else {
        return;
    };
    let texts = sentences();
    let refs: Vec<&str> = texts.iter().map(String::as_str).collect();
    let embed = |q| embedder(&dir, q, 2).embed(Purpose::Document, &refs).expect("embed");
    let (full, int8) = (embed(WeightQuant::Bf16), embed(WeightQuant::Int8));
    let cosines: Vec<f32> = full
        .iter()
        .zip(&int8)
        .map(|(a, b)| a.iter().zip(b).map(|(x, y)| x * y).sum())
        .collect();
    let min = cosines.iter().copied().fold(1.0f32, f32::min);
    eprintln!(
        "INT8_COSINE | n={} min={min:.5} mean={:.5}",
        cosines.len(),
        cosines.iter().sum::<f32>() / cosines.len() as f32
    );
    assert!(min >= 0.995, "minimum cosine {min}");
}

fn p50_p95(mut run: impl FnMut()) -> (f64, f64) {
    run();
    let mut ms: Vec<f64> = (0..60)
        .map(|_| {
            let t = Instant::now();
            run();
            t.elapsed().as_secs_f64() * 1000.0
        })
        .collect();
    ms.sort_by(f64::total_cmp);
    (ms[30], ms[57])
}

#[test]
#[ignore = "a speed report: needs both models and an idle machine"]
fn weight_quant_speed() {
    let dir = model_or_skip(Path::new("../.."), None, "weight_quant_speed").expect("the embedding model");
    let verifier = std::env::var(agent_memory_embed::verifier::VERIFIER_DIR_ENV).expect("the verifier");
    let (short, long) = (
        "Where does Ada keep the spare keys?",
        "Ada keeps the spare keys in the blue tin. ".repeat(12),
    );
    let pair = (
        short,
        "The spare keys are kept inside the blue tin on the top pantry shelf, behind the flour.",
    );
    println!("lanes {}", agent_memory_embed::simd_f32_lanes());
    for quant in [WeightQuant::Bf16, WeightQuant::Int8] {
        for threads in [1, 2] {
            let g = embedder(&dir, quant, threads);
            for (name, text) in [("short", short), ("long", long.as_str())] {
                let tokens = g.token_ids(text).expect("tokens").len();
                let (p50, p95) = p50_p95(|| drop(g.embed(Purpose::Query, &[text]).expect("embed")));
                println!("granite {quant:?} threads={threads} {name}({tokens}) p50={p50:.2} p95={p95:.2} ms");
            }
            drop(g);
            let v = BertVerifier::load(Path::new(&verifier), 160, threads, quant).expect("load the verifier");
            for n in [1, 6] {
                let (p50, p95) = p50_p95(|| drop(v.verify(&vec![pair; n]).expect("verify")));
                println!("verifier {quant:?} threads={threads} pairs={n} p50={p50:.2} p95={p95:.2} ms");
            }
        }
    }
}
