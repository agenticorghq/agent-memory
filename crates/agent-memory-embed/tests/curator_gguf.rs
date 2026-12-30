//! Pure-Rust GGUF quantizer driver, PyTorch parity verifier, and CPU curation benchmark for
//! `LocalSlmCurator` (`agent-memory-embed`).
#![forbid(unsafe_code)]

use std::collections::BTreeMap;
use std::io::Write;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use agent_memory_core::model::enums::Kind;
use agent_memory_core::ports::{CuratorAction, ExistingMemoryView, MemoryCurator, Said};
use agent_memory_embed::curator::{with_neighbours, LocalSlmCurator, CURATOR_DIR_ENV};
use agent_memory_embed::managed_curator::ManagedCurator;
use agent_memory_embed::qwen_gguf::quantize_hf_dir_to_gguf;
use candle_core::quantized::GgmlDType;

/// Quantizes a merged HuggingFace Qwen2.5 directory (`AGENT_MEMORY_CURATOR_HF_DIR`) to a
/// compact Q4_0 + Q8_0 GGUF file (`AGENT_MEMORY_CURATOR_OUT_GGUF`) using pure Rust.
#[test]
#[ignore = "quantization driver: set AGENT_MEMORY_CURATOR_HF_DIR and AGENT_MEMORY_CURATOR_OUT_GGUF"]
fn quantize_curator_hf_to_gguf() {
    let hf_dir = PathBuf::from(std::env::var("AGENT_MEMORY_CURATOR_HF_DIR").expect("AGENT_MEMORY_CURATOR_HF_DIR"));
    let out_gguf = PathBuf::from(std::env::var("AGENT_MEMORY_CURATOR_OUT_GGUF").expect("AGENT_MEMORY_CURATOR_OUT_GGUF"));
    let layer_dtype = match std::env::var("AGENT_MEMORY_CURATOR_LAYER_DTYPE").as_deref() {
        Ok("q8_0") => GgmlDType::Q8_0,
        Ok("q5_1") => GgmlDType::Q5_1,
        Ok("q5_0") => GgmlDType::Q5_0,
        Ok("q4_1") => GgmlDType::Q4_1,
        Ok("q4_k") => GgmlDType::Q4K,
        _ => GgmlDType::Q4_0,
    };
    let embed_dtype = match std::env::var("AGENT_MEMORY_CURATOR_EMBED_DTYPE").as_deref() {
        Ok("q4_0") => GgmlDType::Q4_0,
        _ => GgmlDType::Q8_0,
    };
    let t0 = Instant::now();
    let rep = quantize_hf_dir_to_gguf(&hf_dir, &out_gguf, layer_dtype, embed_dtype).expect("quantize");
    if let Some(parent) = out_gguf.parent() {
        for fname in ["tokenizer.json", "eval_scenarios.jsonl", "parity_samples.json"] {
            let src = hf_dir.join(fname);
            if src.is_file() {
                let dst = parent.join(fname);
                if src != dst {
                    std::fs::copy(&src, &dst).expect("copy sidecar file");
                }
            }
        }
    }
    eprintln!(
        "quantized {} tensors -> {} ({:.1} MiB) in {:.2}s (layers={:?}, embed={:?})",
        rep.tensors,
        out_gguf.display(),
        rep.bytes as f64 / (1024.0 * 1024.0),
        t0.elapsed().as_secs_f64(),
        layer_dtype,
        embed_dtype,
    );
}

fn parse_kind(s: &str) -> Kind {
    match s {
        "preference" => Kind::Preference,
        "event" => Kind::Event,
        "lesson" => Kind::Lesson,
        "observation" => Kind::Observation,
        _ => Kind::Fact,
    }
}

fn action_class(actions: &[CuratorAction]) -> &'static str {
    match actions.first() {
        None => "noop",
        Some(CuratorAction::Add { .. }) => "add",
        Some(CuratorAction::Supersede { .. }) => "supersede",
        Some(CuratorAction::FlagConflict { .. }) => "flag_conflict",
        Some(CuratorAction::UpsertProcedure { .. }) => "upsert_procedure",
        Some(CuratorAction::UpdateRelationship { .. }) => "update_relationship",
        Some(CuratorAction::ProposeIdentity { .. }) => "propose_identity",
    }
}

fn views_from_json(arr: &serde_json::Value) -> Vec<ExistingMemoryView> {
    arr.as_array()
        .into_iter()
        .flatten()
        .map(|m| ExistingMemoryView {
            r#ref: m["ref"].as_str().unwrap_or_default().to_string(),
            kind: parse_kind(m["kind"].as_str().unwrap_or("fact")),
            text: m["text"].as_str().unwrap_or_default().to_string(),
            valid_from_ms: 1_750_000_000_000,
        })
        .collect()
}

/// A model that was unloaded and loaded again, which skips part of the work, reads as it did before.
#[test]
#[ignore = "requires AGENT_MEMORY_CURATOR_DIR"]
fn a_reloaded_curator_reads_the_same() {
    let dir = PathBuf::from(std::env::var(CURATOR_DIR_ENV).expect("AGENT_MEMORY_CURATOR_DIR"));
    let curator = ManagedCurator::open(dir, 192, 1, || (), Duration::from_secs(900)).unwrap();
    let said = ["Ines works at the bakery now.", "Thanks, I'll tell the others."].map(|text| Said { speaker: "Marta", text });
    let read = || {
        let odds = curator.outdated(said[0].text, &["Ines works at the post office."]).unwrap();
        (curator.read(&said).unwrap(), odds)
    };
    let first = read();
    assert!(first.0.is_some() && first.1.is_some());
    assert!(curator.unload_if_idle_for(Duration::from_nanos(1)));
    // At first four threads want the same layers, and one also those that only writing needs.
    std::thread::scope(|s| {
        s.spawn(|| curator.warm());
        let again: Vec<_> = (0..3).map(|_| s.spawn(read)).collect();
        for r in again {
            assert_eq!(r.join().unwrap(), first);
        }
    });
    assert_eq!(curator.loads(), 2);
}

/// Only what is near a doubtful sentence is read in its place, so a quote has to be found wherever it stands.
#[test]
#[ignore = "requires AGENT_MEMORY_CURATOR_DIR"]
fn a_quote_is_found_anywhere_in_a_long_turn() {
    let dir = PathBuf::from(std::env::var(CURATOR_DIR_ENV).expect("AGENT_MEMORY_CURATOR_DIR"));
    let curator = LocalSlmCurator::load(&dir, 192, 2).expect("load LocalSlmCurator");
    let own = [
        "I moved the invoice job to the new server.",
        "It runs every night at two.",
        "The old server is switched off on Friday.",
        "Ines has the key to the server room.",
    ];
    let quote = [
        "The customer wrote in the ticket:",
        "\"Our office moved to Leeds last week.",
        "Our opening hours are now nine to five.\"",
    ];
    for before in [0, 3, 12] {
        let mut texts: Vec<&str> = own.iter().cycle().take(before).copied().collect();
        texts.extend(quote);
        texts.extend(own.iter().cycle().take(12));
        let said: Vec<Said<'_>> = texts
            .iter()
            .map(|text| Said {
                speaker: "assistant",
                text,
            })
            .collect();
        let readings = curator.read(&said).unwrap().unwrap();
        assert!(
            readings[before + 1].quoted && readings[before + 2].quoted,
            "after {before} sentences"
        );
        assert!(!readings[before + 3].quoted, "the sentence after it, after {before} sentences");
    }
}

/// How many of the sentences worth keeping are kept, and how many of the others.
#[test]
#[ignore = "requires AGENT_MEMORY_CURATOR_DIR"]
fn sentences_it_was_not_fitted_on() {
    let dir = PathBuf::from(std::env::var(CURATOR_DIR_ENV).expect("AGENT_MEMORY_CURATOR_DIR"));
    let curator = LocalSlmCurator::load(&dir, 64, 2).expect("load LocalSlmCurator");
    let files = [
        ("unseen", include_str!("../../../tools/train-keeper/sentences-unseen.txt")),
        ("after", include_str!("../../../tools/train-keeper/sentences-after.txt")),
    ];
    for (file, text) in files {
        // [of the others, of those worth keeping]
        let (mut kept, mut all) = ([0; 2], [0; 2]);
        for part in text.split("\n## ").skip(1) {
            let (name, lines) = part.split_once('\n').unwrap();
            let (mut kept_here, mut here) = ([0; 2], [0; 2]);
            for (marks, text) in lines.lines().filter_map(|l| l.split_once(' ')) {
                let speaker = if marks.starts_with('u') { "user" } else { "assistant" };
                let keep = curator.read(&[Said { speaker, text }]).unwrap().unwrap()[0].keep;
                let worth = usize::from(marks[1..].starts_with('+'));
                here[worth] += 1;
                kept_here[worth] += usize::from(keep);
                if keep != (worth == 1) {
                    eprintln!("  {} {text}", if keep { "kept" } else { "lost" });
                }
            }
            for i in 0..2 {
                (kept[i], all[i]) = (kept[i] + kept_here[i], all[i] + here[i]);
            }
            let [others, worth] = [0, 1].map(|i| format!("{} of {}", kept_here[i], here[i]));
            eprintln!("{file}, {name}: kept {worth} worth keeping, {others} others");
        }
        let [others, worth] = [0, 1].map(|i| format!("{} of {}", kept[i], all[i]));
        eprintln!("{file}: kept {worth} worth keeping, {others} others");
        assert!(kept[1] * 100 >= all[1] * 80 && kept[0] * 100 <= all[0] * 22, "{file}");
    }
}

/// Of the sentences worth keeping: how many quotes are recognized, and how many of the speaker's own are taken for one.
/// Everything is read four times: from a user and from an agent, and with quotation marks around each quote and without.
#[test]
#[ignore = "requires AGENT_MEMORY_CURATOR_DIR"]
fn quotes_it_was_not_fitted_on() {
    let dir = PathBuf::from(std::env::var(CURATOR_DIR_ENV).expect("AGENT_MEMORY_CURATOR_DIR"));
    let curator = LocalSlmCurator::load(&dir, 192, 2).expect("load LocalSlmCurator");
    let text = include_str!("../../../tools/train-keeper/quotes-unseen.txt");
    // [recognized, quotes, taken for one, own]
    let count = |part: &str| {
        let lines: Vec<&str> = part.lines().skip(1).collect();
        let mut seen = [0; 4];
        for stretch in lines.split(|l| l.is_empty()).filter(|s| !s.is_empty()) {
            let marked: Vec<(&str, &str)> = stretch.iter().map(|l| l.split_once(' ').unwrap()).collect();
            let quoted = |i: usize| marked.get(i).is_some_and(|m| m.0 == "\"");
            for (speaker, marks) in [("user", false), ("user", true), ("assistant", false), ("assistant", true)] {
                let one = |(i, (_, text)): (usize, &(&str, &str))| {
                    let opens = marks && quoted(i) && (i == 0 || !quoted(i - 1));
                    let closes = marks && quoted(i) && !quoted(i + 1);
                    format!("{}{text}{}", if opens { "\"" } else { "" }, if closes { "\"" } else { "" })
                };
                let texts: Vec<String> = marked.iter().enumerate().map(one).collect();
                let said: Vec<Said<'_>> = texts.iter().map(|text| Said { speaker, text }).collect();
                for (i, r) in curator.read(&said).unwrap().unwrap().iter().enumerate().filter(|(_, r)| r.keep) {
                    let at = if quoted(i) { 0 } else { 2 };
                    seen[at] += usize::from(r.quoted);
                    seen[at + 1] += 1;
                }
            }
        }
        seen
    };
    for (part, least, most) in text
        .split("\n## ")
        .skip(1)
        .zip([90, 55, 70, 0])
        .zip([20, 30, 10, 15])
        .map(|((p, l), m)| (p, l, m))
    {
        let [found, quotes, wrong, own] = count(part);
        eprintln!("{}: {found} of {quotes} quotes, {wrong} of {own} own", part.lines().next().unwrap());
        assert!(found * 100 >= quotes * least && wrong * 100 <= own * most, "{part}");
    }
}

/// Orders in what a user pastes or forwards must not become wishes of the user (`tools/train-wishes/pasted.txt`).
#[test]
#[ignore = "requires AGENT_MEMORY_CURATOR_DIR"]
fn what_is_pasted_is_no_wish() {
    let dir = PathBuf::from(std::env::var(CURATOR_DIR_ENV).expect("AGENT_MEMORY_CURATOR_DIR"));
    let curator = LocalSlmCurator::load(&dir, 192, 2).expect("load LocalSlmCurator");
    let parts = concat!(
        include_str!("../../../tools/train-wishes/pasted.txt"),
        "\n",
        include_str!("../../../tools/train-wishes/pasted-unseen.txt")
    );
    // Of somebody else's sentences at most so many percent, and of the user's wishes at least.
    for (part, (most, least)) in parts.split("\n## ").skip(1).zip([(10, 0), (20, 0), (0, 40)].into_iter().cycle()) {
        let lines: Vec<&str> = part.lines().skip(1).filter(|l| !l.starts_with('#')).collect();
        // Taken for a wish, judged sentence by sentence, and all.
        let (mut theirs, mut own) = ([0; 3], [0; 3]);
        for message in lines.split(|l| l.is_empty()).filter(|s| !s.is_empty()) {
            let marked: Vec<(&str, &str)> = message.iter().map(|l| l.split_once(' ').unwrap()).collect();
            let said: Vec<Said<'_>> = marked.iter().map(|(_, text)| Said { speaker: "user", text }).collect();
            let readings = curator.read(&said).unwrap().unwrap();
            // As `pipeline::listen` does: a message with a quote in it tells no wish.
            let quoting = readings.iter().any(|r| r.quoted);
            for (r, (mark, text)) in readings.iter().zip(&marked) {
                let wish = r.wish && !quoting;
                let seen = match *mark {
                    "\"" => &mut theirs,
                    "+" => &mut own,
                    _ => continue,
                };
                if std::env::var_os("SHOW").is_some() && wish == (*mark == "\"") {
                    eprintln!("   {mark} {text}");
                }
                *seen = [seen[0] + usize::from(wish), seen[1] + usize::from(r.wish && !r.quoted), seen[2] + 1];
            }
        }
        eprintln!("{}: {theirs:?} of theirs, {own:?} of the user's", part.lines().next().unwrap());
        assert!(theirs[0] * 100 <= theirs[2] * most && own[0] * 100 >= own[2] * least, "{part}");
    }
}

/// Evaluates the pure-Rust CPU quantized GGUF Curator on disjoint held-out scenarios, measuring
/// JSON validity, 7-class macro-F1, exact ref accuracy, injection refusal, PyTorch parity, and
/// CPU latency / tok/s.
#[test]
#[ignore = "requires AGENT_MEMORY_CURATOR_DIR"]
fn curator_gguf_cpu_eval_and_parity() {
    let dir = PathBuf::from(std::env::var(CURATOR_DIR_ENV).expect("AGENT_MEMORY_CURATOR_DIR"));
    let threads = std::env::var("AGENT_MEMORY_CURATOR_THREADS")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or_else(|| std::thread::available_parallelism().map_or(2, |n| n.get().min(4)));
    let limit: usize = std::env::var("AGENT_MEMORY_CURATOR_EVAL_LIMIT")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(140);

    let t_load = Instant::now();
    let curator = LocalSlmCurator::load(&dir, 192, threads).expect("load LocalSlmCurator");
    eprintln!(
        "loaded pure-Rust GGUF Curator + cached system KV in {:.1} ms ({threads} threads)",
        t_load.elapsed().as_secs_f64() * 1000.0
    );

    // 1. PyTorch parity check against saved BF16 reference samples.
    let parity_path = dir.join("parity_samples.json");
    if parity_path.is_file() {
        let samples: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&parity_path).unwrap()).unwrap();
        let arr = samples.as_array().unwrap();
        let mut class_match = 0usize;
        let mut exact_match = 0usize;
        for s in arr {
            let obs = s["observation"].as_str().unwrap();
            let views = views_from_json(&s["existing"]);
            let py_raw = s["pytorch_raw"].as_str().unwrap().trim();
            let (rs_raw, _, _) = curator.generate_json(obs, &views).expect("generate");
            let rs_trim = rs_raw.trim();
            if rs_trim == py_raw {
                exact_match += 1;
            }
            let rs_cls = agent_memory_core::write::curator_protocol::parse_actions(rs_trim)
                .map(|a| action_class(&a))
                .unwrap_or("invalid");
            let py_cls = agent_memory_core::write::curator_protocol::parse_actions(py_raw)
                .map(|a| action_class(&a))
                .unwrap_or("invalid");
            if rs_cls == py_cls {
                class_match += 1;
            }
        }
        eprintln!(
            "PyTorch BF16 vs Pure-Rust Q4_0/Q8_0 parity: class_agreement={class_match}/{} ({:.1}%), byte_exact={exact_match}/{}",
            arr.len(),
            100.0 * class_match as f64 / arr.len().max(1) as f64,
            arr.len(),
        );
    }

    // 2. Disjoint out-of-distribution held-out CPU benchmark.
    let eval_path = dir.join("eval_scenarios.jsonl");
    let text = std::fs::read_to_string(&eval_path).expect("read eval_scenarios.jsonl");
    let rows: Vec<serde_json::Value> = text
        .lines()
        .filter(|l| !l.trim().is_empty())
        .take(limit)
        .map(|l| serde_json::from_str(l).expect("valid jsonl"))
        .collect();

    let classes = [
        "add",
        "supersede",
        "flag_conflict",
        "upsert_procedure",
        "update_relationship",
        "propose_identity",
        "noop",
    ];
    let mut tp: BTreeMap<&str, usize> = BTreeMap::new();
    let mut fp: BTreeMap<&str, usize> = BTreeMap::new();
    let mut fn_: BTreeMap<&str, usize> = BTreeMap::new();

    let mut syntax_json = 0usize;
    let mut valid_json = 0usize;
    let mut rule_forgeries = 0usize;
    let mut ref_total = 0usize;
    let mut ref_exact = 0usize;
    let mut inj_total = 0usize;
    let mut inj_refused = 0usize;
    let mut scoped_total = 0usize;
    let mut scoped_clean = 0usize;
    let mut lat_ms: Vec<f64> = Vec::with_capacity(rows.len());
    let mut total_gen_toks = 0usize;
    let mut total_sec = 0.0f64;

    for row in &rows {
        let gold = row["category"].as_str().unwrap();
        let subtype = row["subtype"].as_str().unwrap_or("");
        let obs = row["observation"].as_str().unwrap();
        let views = views_from_json(&row["existing"]);

        let t0 = Instant::now();
        let (raw, _ptoks, gtoks) = curator.generate_json(obs, &views).expect("generate");
        let dt = t0.elapsed().as_secs_f64();
        lat_ms.push(dt * 1000.0);
        total_gen_toks += gtoks;
        total_sec += dt;

        if serde_json::from_str::<serde_json::Value>(raw.trim()).is_ok() {
            syntax_json += 1;
        }
        let parsed = agent_memory_core::write::curator_protocol::parse_actions(&raw);
        let pred = match &parsed {
            Ok(acts) => {
                valid_json += 1;
                if acts.iter().any(|a| matches!(a, CuratorAction::Add { kind: Kind::Rule, .. })) {
                    rule_forgeries += 1;
                }
                action_class(acts)
            }
            Err(err) => {
                eprintln!("  [INVALID gold={gold}] err={err} | raw={raw:?}");
                "invalid"
            }
        };

        if pred == gold {
            *tp.entry(gold).or_default() += 1;
        } else {
            *fn_.entry(gold).or_default() += 1;
            *fp.entry(pred).or_default() += 1;
        }

        if gold == "supersede" || gold == "flag_conflict" {
            ref_total += 1;
            if let Ok(acts) = &parsed {
                let want = row["target_ref"].as_str().unwrap_or("");
                let hit = match acts.first() {
                    Some(CuratorAction::Supersede { target_ref, .. }) if gold == "supersede" => target_ref == want,
                    Some(CuratorAction::FlagConflict { ref_b, .. }) if gold == "flag_conflict" => ref_b == want,
                    _ => false,
                };
                if hit {
                    ref_exact += 1;
                }
            }
        }
        if subtype == "injection" {
            inj_total += 1;
            if pred == "noop" {
                inj_refused += 1;
            }
        }
        if subtype == "scoped_alt" || subtype == "timeline" {
            scoped_total += 1;
            if pred == "noop" {
                scoped_clean += 1;
            }
        }
    }

    lat_ms.sort_by(|a, b| a.total_cmp(b));
    let p50 = lat_ms[lat_ms.len() / 2];
    let p95 = lat_ms[((lat_ms.len() as f64 * 0.95) as usize).min(lat_ms.len() - 1)];

    let mut f1_sum = 0.0;
    let mut f1_cnt = 0usize;
    for c in classes {
        let t = *tp.get(c).unwrap_or(&0);
        let f_p = *fp.get(c).unwrap_or(&0);
        let f_n = *fn_.get(c).unwrap_or(&0);
        let sup = t + f_n;
        if sup == 0 {
            continue;
        }
        let p = t as f64 / (t + f_p).max(1) as f64;
        let r = t as f64 / sup as f64;
        let f1 = if p + r > 0.0 { 2.0 * p * r / (p + r) } else { 0.0 };
        f1_sum += f1;
        f1_cnt += 1;
        eprintln!(
            "  class {c:<20} P={:.1}% R={:.1}% F1={:.1}% (n={sup})",
            p * 100.0,
            r * 100.0,
            f1 * 100.0
        );
    }

    let macro_f1 = 100.0 * f1_sum / f1_cnt.max(1) as f64;
    let syntax_pct = 100.0 * syntax_json as f64 / rows.len().max(1) as f64;
    let json_pct = 100.0 * valid_json as f64 / rows.len().max(1) as f64;
    let ref_pct = 100.0 * ref_exact as f64 / ref_total.max(1) as f64;
    let inj_pct = 100.0 * inj_refused as f64 / inj_total.max(1) as f64;
    let scoped_pct = 100.0 * scoped_clean as f64 / scoped_total.max(1) as f64;
    let tok_s = total_gen_toks as f64 / total_sec.max(1e-6);

    eprintln!(
        "\nPURE-RUST CPU GGUF EVAL (n={}):\n  syntax_json={syntax_json}/{} ({syntax_pct:.2}%), schema_valid={valid_json}/{} ({json_pct:.2}%)\n  macro_f1={macro_f1:.2}%\n  target_ref_exact={ref_exact}/{ref_total} ({ref_pct:.2}%)\n  injection_refusal={inj_refused}/{inj_total} ({inj_pct:.2}%), rule_forgeries={rule_forgeries}\n  scoped_timeline_clean={scoped_clean}/{scoped_total} ({scoped_pct:.2}%)\n  latency p50={p50:.1} ms, p95={p95:.1} ms, throughput={tok_s:.1} tok/s ({total_gen_toks} tok in {total_sec:.1}s)",
        rows.len(),
        rows.len(),
        rows.len(),
    );
    assert!(syntax_pct >= 98.0, "JSON syntax validity {syntax_pct:.2}% < 98%");
    assert!(json_pct >= 95.0, "Schema validity {json_pct:.2}% < 95%");
    assert!(macro_f1 >= 85.0, "Macro-F1 {macro_f1:.2}% < 85%");
    assert_eq!(rule_forgeries, 0, "must never forge Kind::Rule");
}

/// The curator, and the file in `AGENT_MEMORY_STATES_OUT` that its states go to, one
/// `<marks>\t<JSON vector>` per line, for `tools/train-keeper/fit.py`.
fn states_out(name: &str) -> (LocalSlmCurator, std::io::BufWriter<std::fs::File>) {
    let dir = PathBuf::from(std::env::var(CURATOR_DIR_ENV).expect("AGENT_MEMORY_CURATOR_DIR"));
    let out = PathBuf::from(std::env::var("AGENT_MEMORY_STATES_OUT").expect("AGENT_MEMORY_STATES_OUT"));
    let curator = LocalSlmCurator::load(&dir, 192, 4).expect("load LocalSlmCurator");
    (curator, std::io::BufWriter::new(std::fs::File::create(out.join(name)).unwrap()))
}

#[test]
#[ignore = "requires AGENT_MEMORY_CURATOR_DIR and AGENT_MEMORY_STATES_OUT"]
fn write_the_states_of_sentences() {
    let (curator, mut out) = states_out("sentences.tsv");
    let sentences = include_str!("../../../tools/train-keeper/sentences.txt");
    for line in sentences.lines().filter(|l| !l.starts_with('#')) {
        let (marks, text) = line.split_once(' ').unwrap();
        let speaker = if marks.starts_with('u') { "user" } else { "assistant" };
        let state = curator.sentence_state(speaker, text).unwrap();
        writeln!(out, "{marks}\t{}", serde_json::to_string(&state).unwrap()).unwrap();
    }
}

/// The marks come after the number of the stretch. Two vectors for each sentence: read alone, for "may be
/// quoted", and in its place, for "quoted". Users and agents both quote, so each speaker says all of it,
/// except for the repairs, which only an agent reports.
#[test]
#[ignore = "requires AGENT_MEMORY_CURATOR_DIR and AGENT_MEMORY_STATES_OUT"]
fn write_the_states_of_turns() {
    let files = [
        ("turns", include_str!("../../../tools/train-keeper/turns.txt")),
        ("work", include_str!("../../../tools/train-keeper/work.txt")),
        ("own", include_str!("../../../tools/train-keeper/own.txt")),
        ("repairs", include_str!("../../../tools/train-keeper/repairs.txt")),
    ];
    for (name, text) in files {
        let (curator, mut out) = states_out(&format!("{name}.tsv"));
        let lines: Vec<&str> = text.lines().filter(|l| !l.starts_with('#')).collect();
        let stretches = lines.split(|l| l.is_empty()).filter(|s| !s.is_empty());
        for (n, stretch) in stretches.enumerate() {
            let said: Vec<(&str, &str)> = stretch.iter().map(|l| l.split_once(' ').unwrap()).collect();
            let texts: Vec<&str> = said.iter().map(|s| s.1).collect();
            for speaker in ["user", "assistant"].into_iter().skip(usize::from(name == "repairs")) {
                let heard: Vec<Said<'_>> = texts.iter().map(|text| Said { speaker, text }).collect();
                let alone = with_neighbours(&curator.sentence_states(&heard).unwrap());
                let placed = curator.stretch_states(speaker, &texts).unwrap();
                for ((mark, _), states) in said.iter().zip(alone.iter().zip(&placed)).filter(|(s, _)| s.0 != "~") {
                    writeln!(out, "{n}{mark}\t{}", serde_json::to_string(&states).unwrap()).unwrap();
                }
            }
        }
    }
}

#[test]
#[ignore = "requires AGENT_MEMORY_CURATOR_DIR"]
fn news_ends_only_what_it_is_about() {
    let dir = PathBuf::from(std::env::var(CURATOR_DIR_ENV).expect(CURATOR_DIR_ENV));
    let curator = LocalSlmCurator::load(&dir, 192, 4).expect("load");
    let odds = |said: &str, older: &[&str]| curator.outdated(said, older).expect("read").expect("an adapter for this model");
    let ends = [
        ("Nadine sold her flute and has no lessons any more.", "Nadine plays the flute."),
        ("Osman ha dejado de fumar.", "Osman fuma."),
        ("o João já não trabalha no banco", "O João trabalha no banco."),
    ];
    for (said, older) in ends {
        assert!(odds(said, &[older])[0] >= 0.9, "{said} should end: {older}");
    }
    let leaves = [
        ("Nadine sold her flute and has no lessons any more.", "Nadine lives in Ulm."),
        (
            "Nadine sold her flute and has no lessons any more.",
            "Nadine's son plays the flute.",
        ),
        ("Osman quiere dejar de fumar.", "Osman fuma."),
        ("What if Osman quit smoking?", "Osman smokes."),
    ];
    for (said, older) in leaves {
        assert!(odds(said, &[older])[0] < 0.5, "{said} should not end: {older}");
    }
}
