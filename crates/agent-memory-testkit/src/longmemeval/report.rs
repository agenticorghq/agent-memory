//! The LongMemEval report: the ranking files in the spike's format (`{question_id, ranked}` per
//! line, official turn ids), the official metrics per condition (overall and per question type),
//! the spike's rows next to them, the calibration grid (evaluation §4.2), timings and the cache's
//! hit rate, as `results.json` and `results.md`.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use serde_json::{json, Value};

use super::agent::{fusion_name, Condition, QResult};
use super::data::{FileCheck, Question};
use super::metrics::{self, ki, Mean, QMetrics};
use super::Options;
use agent_memory_core::read::recall::rank::{FusionConfig, E1_FUSION};

/// The question types in the official order.
pub const QTYPES: [&str; 6] = [
    "single-session-user",
    "single-session-assistant",
    "single-session-preference",
    "multi-session",
    "temporal-reasoning",
    "knowledge-update",
];

/// Everything the report reads.
pub struct Context<'a> {
    pub options: &'a Options,
    pub questions: &'a [Question],
    pub results: &'a [QResult],
    pub conditions: &'a [Condition],
    pub grid: &'a [FusionConfig],
    pub check: &'a FileCheck,
    pub embedder: Value,
    pub cache_stats: Option<Value>,
    pub wall_s: f64,
}

/// One grid setting's numbers: its index, the fit and confirm objectives, the fit and confirm
/// halves' per-type means, and the mean over every scored question.
type GridRow = (usize, f64, f64, BTreeMap<String, Mean>, BTreeMap<String, Mean>, Mean);

/// A per-type row of the hybrid-against-singles table.
type TypeRow<'a> = (&'a str, Option<&'a Mean>, Option<&'a Mean>, Option<&'a Mean>);

/// What the bench prints.
pub struct Summary {
    pub markdown: String,
    pub json: Value,
}

fn pct(v: &mut [f64], p: f64) -> f64 {
    if v.is_empty() {
        return 0.0;
    }
    v.sort_by(f64::total_cmp);
    let i = ((v.len() - 1) as f64 * p).round() as usize;
    v[i.min(v.len() - 1)]
}

fn dist(mut v: Vec<f64>) -> Value {
    let n = v.len();
    let mean = if n == 0 { 0.0 } else { v.iter().sum::<f64>() / n as f64 };
    json!({"n": n, "mean": mean, "p50": pct(&mut v, 0.5), "p95": pct(&mut v, 0.95), "max": pct(&mut v, 1.0)})
}

/// Means of the questions in `idx` (overall) and per type.
fn means(ms: &[&QMetrics], qs: &[&Question]) -> (Mean, BTreeMap<String, Mean>) {
    let all = metrics::mean(ms.iter().copied());
    let mut by = BTreeMap::new();
    for t in QTYPES {
        let sel: Vec<&QMetrics> = ms.iter().zip(qs).filter(|(_, q)| q.qtype == t).map(|(m, _)| *m).collect();
        if !sel.is_empty() {
            by.insert(t.to_string(), metrics::mean(sel));
        }
    }
    (all, by)
}

/// The calibration objective: the macro average over question types of turn-level NDCG@10.
// SPEC: evaluation §4.2's objective is "the macro average of NDCG@10 over query subsets"; for
// LongMemEval the adapter reads NDCG@10 as the official turn-level `ndcg_any@10` (the turn is the
// retrieval unit, as the memory is in S3) and reports the session-level value next to it.
fn macro_ndcg10(by: &BTreeMap<String, Mean>, session: bool) -> f64 {
    let v: Vec<f64> = by
        .values()
        .map(|m| {
            if session {
                m.session[ki(10)].ndcg_any
            } else {
                m.turn[ki(10)].ndcg_any
            }
        })
        .collect();
    if v.is_empty() {
        0.0
    } else {
        v.iter().sum::<f64>() / v.len() as f64
    }
}

fn spike_rows(o: &Options) -> Option<Value> {
    let p = o.data.parent()?.join("out/retrieval.json");
    let v: Value = serde_json::from_str(&std::fs::read_to_string(p).ok()?).ok()?;
    v.get("results").cloned()
}

fn git(args: &[&str]) -> String {
    std::process::Command::new("git")
        .args(args)
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .output()
        .ok()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .unwrap_or_default()
}

fn f3(x: f64) -> String {
    format!("{x:.3}")
}

/// Writes every output and returns the summary.
pub fn write(c: &Context) -> Result<Summary, String> {
    let o = c.options;
    let qs: Vec<&Question> = c.questions.iter().collect();
    let scored: Vec<usize> = (0..qs.len()).filter(|&i| qs[i].scored()).collect();
    let sq: Vec<&Question> = scored.iter().map(|&i| qs[i]).collect();

    // Ranking files, every question in dataset order.
    for (ci, cond) in c.conditions.iter().enumerate() {
        let name = format!("rankings_{}_turn.jsonl", cond.name.replace('+', "_plus_"));
        let mut text = String::new();
        for (q, r) in qs.iter().zip(c.results) {
            text.push_str(&json!({"question_id": q.id, "ranked": r.rankings[ci]}).to_string());
            text.push('\n');
        }
        std::fs::write(o.out.join(&name), text).map_err(|e| format!("{name}: {e}"))?;
        if o.episodes {
            let name = format!("facts_{}.jsonl", cond.name.replace('+', "_plus_"));
            let mut text = String::new();
            for (q, r) in qs.iter().zip(c.results) {
                text.push_str(&json!({"question_id": q.id, "facts": r.facts[ci]}).to_string());
                text.push('\n');
            }
            std::fs::write(o.out.join(&name), text).map_err(|e| format!("{name}: {e}"))?;
        }
    }

    // Per question and grid setting: turn NDCG@10, turn R_all@10, session R_all@10, session NDCG@10.
    if !c.grid.is_empty() {
        let mut text = String::new();
        for (q, r) in qs.iter().zip(c.results) {
            let rows: Vec<[f64; 4]> = r
                .grid
                .iter()
                .map(|m| {
                    let (t, s) = (m.turn[ki(10)], m.session[ki(10)]);
                    [t.ndcg_any, t.recall_all, s.recall_all, s.ndcg_any]
                })
                .collect();
            text.push_str(&json!({"question_id": q.id, "question_type": q.qtype, "scored": q.scored(), "grid": rows}).to_string());
            text.push('\n');
        }
        let settings: Vec<String> = c.grid.iter().map(fusion_name).collect();
        std::fs::write(o.out.join("grid_settings.json"), json!({"settings": settings, "columns": ["turn ndcg_any@10", "turn recall_all@10", "session recall_all@10", "session ndcg_any@10"]}).to_string() + "\n")
            .map_err(|e| format!("grid_settings.json: {e}"))?;
        std::fs::write(o.out.join("grid_per_question.jsonl"), text).map_err(|e| format!("grid_per_question.jsonl: {e}"))?;
    }

    // Metrics per condition.
    let mut cond_json = serde_json::Map::new();
    let mut cond_means: Vec<(Mean, BTreeMap<String, Mean>)> = Vec::new();
    for (ci, cond) in c.conditions.iter().enumerate() {
        let ms: Vec<&QMetrics> = scored.iter().map(|&i| &c.results[i].metrics[ci]).collect();
        let (all, by) = means(&ms, &sq);
        let by_json: serde_json::Map<String, Value> = by.iter().map(|(t, m)| (t.clone(), m.to_json())).collect();
        cond_json.insert(
            cond.name.clone(),
            json!({"avg": all.to_json(), "by_type": by_json, "macro_turn_ndcg@10": macro_ndcg10(&by, false)}),
        );
        cond_means.push((all, by));
    }
    let ci_of = |name: &str| c.conditions.iter().position(|x| x.name == name);
    let identical_repeat = match (ci_of("hybrid"), ci_of("hybrid_repeat")) {
        (Some(a), Some(b)) => c.results.iter().filter(|r| r.rankings[a] != r.rankings[b]).count(),
        _ => 0,
    };

    // Calibration (evaluation §4.2) on the stratified split; the plain seeded half is reported too.
    let eval = |idx: &[usize], f: &dyn Fn(&QResult) -> &QMetrics| {
        let ms: Vec<&QMetrics> = idx.iter().map(|&i| f(&c.results[i])).collect();
        let qq: Vec<&Question> = idx.iter().map(|&i| qs[i]).collect();
        means(&ms, &qq)
    };
    let calibrate = |fit_ids: Vec<String>, confirm_ids: Vec<String>, how: &str| -> (Value, String) {
        let half = |ids: &[String]| -> Vec<usize> { scored.iter().copied().filter(|&i| ids.contains(&qs[i].id)).collect() };
        let (fit, confirm) = (half(&fit_ids), half(&confirm_ids));
        let mut grid_rows: Vec<GridRow> = Vec::new();
        for gi in 0..c.grid.len() {
            let (_, bf) = eval(&fit, &|r| &r.grid[gi]);
            let (_, bc) = eval(&confirm, &|r| &r.grid[gi]);
            let (aa, _) = eval(&scored, &|r| &r.grid[gi]);
            grid_rows.push((gi, macro_ndcg10(&bf, false), macro_ndcg10(&bc, false), bf, bc, aa));
        }
        // The calibration's baseline: the weights E1 shipped.
        let default = E1_FUSION;
        let di = c.grid.iter().position(|g| *g == default);
        let mut calib = Value::Null;
        let mut calib_md = String::new();
        if let Some(di) = di {
            let (d_fit, d_conf) = (grid_rows[di].1, grid_rows[di].2);
            // The best on the fit half. Ties keep the default (evaluation §4.2); other ties go to the
            // setting closest to the defaults: first the ratio w_G / w_L (LongMemEval cannot tell w_G
            // apart: its stores have no entities, so G is empty), then the distance of each value.
            // SPEC: evaluation §4.2 says "a tie keeps the defaults" but not how ties between other
            // settings break; the adapter breaks them toward the defaults as above.
            let closeness = |g: &FusionConfig| {
                let d = E1_FUSION;
                (
                    score_key((g.w_graph / g.w_lexical - d.w_graph / d.w_lexical).abs()),
                    score_key(
                        (g.w_lexical - d.w_lexical).abs()
                            + (g.w_vector - d.w_vector).abs()
                            + (g.w_graph - d.w_graph).abs()
                            + (g.k - d.k).abs() / d.k,
                    ),
                )
            };
            let mut best = di;
            for r in &grid_rows {
                let (a, b) = (score_key(r.1), score_key(grid_rows[best].1));
                if a > b || (a == b && closeness(&c.grid[r.0]) < closeness(&c.grid[best])) {
                    best = r.0;
                }
            }
            let b = &grid_rows[best];
            let single = |idx: &[usize], name: &str| ci_of(name).map(|ci| eval(idx, &|r| &r.metrics[ci]).1);
            let per_type = |row: &GridRow, d: &GridRow| {
                let mut out = serde_json::Map::new();
                for t in QTYPES {
                    let g = |m: &BTreeMap<String, Mean>| m.get(t).map(|x| x.turn[ki(10)].ndcg_any);
                    out.insert(
                        t.into(),
                        json!({"fit": g(&row.3), "confirm": g(&row.4), "default_fit": g(&d.3), "default_confirm": g(&d.4)}),
                    );
                }
                Value::Object(out)
            };
            // Each subset should stay within 2 points of its better single generator (reported).
            let mut within = serde_json::Map::new();
            for (hname, idx) in [("fit", &fit), ("confirm", &confirm)] {
                let (Some(l), Some(v)) = (single(idx, "lexical"), single(idx, "vector")) else {
                    continue;
                };
                let rowm = if hname == "fit" { &b.3 } else { &b.4 };
                let mut t_out = serde_json::Map::new();
                for t in QTYPES {
                    let (Some(lx), Some(vx), Some(h)) = (l.get(t), v.get(t), rowm.get(t)) else {
                        continue;
                    };
                    let better = lx.turn[ki(10)].ndcg_any.max(vx.turn[ki(10)].ndcg_any);
                    let h = h.turn[ki(10)].ndcg_any;
                    t_out.insert(
                        t.into(),
                        json!({"setting": h, "better_single": better, "within_2_points": h >= better - 0.02}),
                    );
                }
                within.insert(hname.into(), Value::Object(t_out));
            }
            let mut order: Vec<usize> = (0..grid_rows.len()).collect();
            order.sort_by(|a, b| score_key(grid_rows[*b].1).cmp(&score_key(grid_rows[*a].1)).then(a.cmp(b)));
            let rank_of_default = order.iter().position(|&i| i == di).unwrap_or(0) + 1;
            calib = json!({
                "grid": {"weights": [0.5, 0.75, 1.0, 1.5, 2.0], "k": [20, 60], "settings": c.grid.len()},
                "objective": "macro average over the question types of turn-level ndcg_any@10 (official definition)",
                "split": {"how": how, "seed": o.split_seed, "fit": fit.len(), "confirm": confirm.len(), "fit_ids": fit_ids, "confirm_ids": confirm_ids},
                "default": {"setting": fusion_name(&default), "fit": d_fit, "confirm": d_conf, "rank_on_fit": rank_of_default},
                "best": {"setting": fusion_name(&c.grid[best]), "fit": b.1, "confirm": b.2,
                         "fit_session_macro_ndcg@10": macro_ndcg10(&b.3, true), "confirm_session_macro_ndcg@10": macro_ndcg10(&b.4, true),
                         "all_turn_ndcg@10": b.5.turn[ki(10)].ndcg_any, "all_session_recall_all@10": b.5.session[ki(10)].recall_all,
                         "per_type": per_type(b, &grid_rows[di]), "within_2_points_of_better_single": within},
                "confirm_improves": score_key(b.2) > score_key(d_conf) && best != di,
                "rows": grid_rows.iter().map(|r| json!({"setting": fusion_name(&c.grid[r.0]), "w_lexical": c.grid[r.0].w_lexical,
                    "w_vector": c.grid[r.0].w_vector, "w_graph": c.grid[r.0].w_graph, "k": c.grid[r.0].k, "fit": r.1, "confirm": r.2,
                    "fit_session": macro_ndcg10(&r.3, true), "confirm_session": macro_ndcg10(&r.4, true),
                    "all_turn_ndcg@10": r.5.turn[ki(10)].ndcg_any, "all_session_recall_all@10": r.5.session[ki(10)].recall_all})).collect::<Vec<_>>(),
            });
            let _ = writeln!(
            calib_md,
            "\n## Calibration (evaluation §4.2, E2-3)\n\nGrid: w_L, w_V, w_G in {{0.5, 0.75, 1, 1.5, 2}}, k in {{20, 60}} ({} settings). Objective: macro average over the six question types of turn `ndcg_any@10`. Split: {how}, seed {}: fit {} questions, confirm {}.\n",
            c.grid.len(),
            o.split_seed,
            fit.len(),
            confirm.len()
        );
            let _ = writeln!(
                calib_md,
                "| Setting | Fit | Confirm | Fit (session NDCG@10) | Confirm (session) | All: turn NDCG@10 | All: session R_all@10 |"
            );
            let _ = writeln!(calib_md, "| --- | ---: | ---: | ---: | ---: | ---: | ---: |");
            let mut shown: Vec<usize> = order.iter().take(12).copied().collect();
            if !shown.contains(&di) {
                shown.push(di);
            }
            for i in shown {
                let r = &grid_rows[i];
                let tag = match (i == di, i == best, c.grid[i] == FusionConfig::default()) {
                    (true, _, _) => " (E1 weights)",
                    (_, true, true) => " (best; the engine's defaults)",
                    (_, true, false) => " (best)",
                    (_, _, true) => " (the engine's defaults)",
                    _ => "",
                };
                let _ = writeln!(
                    calib_md,
                    "| {}{tag} | {} | {} | {} | {} | {} | {} |",
                    fusion_name(&c.grid[i]),
                    f3(r.1),
                    f3(r.2),
                    f3(macro_ndcg10(&r.3, true)),
                    f3(macro_ndcg10(&r.4, true)),
                    f3(r.5.turn[ki(10)].ndcg_any),
                    f3(r.5.session[ki(10)].recall_all)
                );
            }
            let _ = writeln!(
            calib_md,
            "\nE1 weights' rank on the fit half: {rank_of_default} of {}. Best on the fit half: {} (fit {} vs E1 weights {}; confirm {} vs E1 weights {}). Confirming half improves: {}.",
            c.grid.len(),
            fusion_name(&c.grid[best]),
            f3(b.1),
            f3(d_fit),
            f3(b.2),
            f3(d_conf),
            calib["confirm_improves"]
        );
        }
        (calib, calib_md)
    };
    let pairs: Vec<(String, String)> = sq.iter().map(|q| (q.id.clone(), q.qtype.clone())).collect();
    let (fit_ids, confirm_ids) = super::split_by_type(&pairs, o.split_seed);
    let (mut calib, mut calib_md) = calibrate(fit_ids, confirm_ids, "stratified by question type");
    let (fit_u, confirm_u) = super::split(&sq.iter().map(|q| q.id.clone()).collect::<Vec<_>>(), o.split_seed);
    let (plain, _) = calibrate(fit_u, confirm_u, "plain seeded half");
    if !calib.is_null() {
        let _ = writeln!(
            calib_md,
            "\nThe plain seeded half (not stratified): best {} (fit {} vs E1 weights {}; confirm {} vs E1 weights {}).",
            plain["best"]["setting"].as_str().unwrap_or(""),
            f3(plain["best"]["fit"].as_f64().unwrap_or(0.0)),
            f3(plain["default"]["fit"].as_f64().unwrap_or(0.0)),
            f3(plain["best"]["confirm"].as_f64().unwrap_or(0.0)),
            f3(plain["default"]["confirm"].as_f64().unwrap_or(0.0))
        );
        calib["plain_split"] = json!({"split": {"fit": plain["split"]["fit"], "confirm": plain["split"]["confirm"]},
            "default": plain["default"], "best": {"setting": plain["best"]["setting"], "fit": plain["best"]["fit"], "confirm": plain["best"]["confirm"], "per_type": plain["best"]["per_type"]},
            "confirm_improves": plain["confirm_improves"]});
    }

    // Timings.
    let fresh: Vec<&QResult> = c.results.iter().filter(|r| r.remembers > 0).collect();
    let remembers: usize = fresh.iter().map(|r| r.remembers).sum();
    let ingest_s: f64 = fresh.iter().map(|r| r.ingest_ms).sum::<f64>() / 1e3;
    let settle_s: f64 = fresh.iter().map(|r| r.settle_ms).sum::<f64>() / 1e3;
    let mut recall_t = serde_json::Map::new();
    for (ci, cond) in c.conditions.iter().enumerate() {
        recall_t.insert(cond.name.clone(), dist(c.results.iter().map(|r| r.recall_ms[ci]).collect()));
    }
    let timings = json!({
        "workers": o.workers, "wall_s": c.wall_s,
        "agents_ingested": fresh.len(), "remembers": remembers,
        "ingest_s_summed": ingest_s, "remember_per_s_per_worker": if ingest_s > 0.0 { remembers as f64 / ingest_s } else { 0.0 },
        "ingest_ms_per_agent": dist(fresh.iter().map(|r| r.ingest_ms).collect()),
        "settle_ms_per_agent": dist(fresh.iter().map(|r| r.settle_ms).collect()),
        "settle_s_summed": settle_s,
        "recall_ms": recall_t,
        "grid_recall_ms": dist(c.results.iter().flat_map(|r| r.grid_ms.iter().copied()).collect()),
        "memories_per_store": dist(c.results.iter().map(|r| r.record["remembers"].as_f64().unwrap_or(0.0)).collect()),
    });

    // Data facts.
    let sum = |k: &str| c.results.iter().map(|r| r.record[k].as_u64().unwrap_or(0)).sum::<u64>();
    let facts = json!({
        "questions": qs.len(), "scored": scored.len(),
        "unsorted_histories_in_file": qs.iter().filter(|q| q.unsorted_in_file).count(),
        "question_dated_before_last_session": c.results.iter().filter(|r| r.record["question_before_last_session"] == json!(true)).count(),
        "user_turns": sum("user_turns"), "remembers": sum("remembers"), "chunked_turns": sum("chunked_turns"),
        "dropped_pieces": sum("dropped_pieces"), "refused_remembers": sum("refused"),
        "tag_misses": sum("tag_misses"), "ref_mismatches": sum("ref_mismatches"),
        "hybrid_repeat_differs": identical_repeat,
    });
    let commit = git(&["rev-parse", "HEAD"]);
    let dirty = !git(&["status", "--porcelain", "--untracked-files=no"]).is_empty();
    let out = json!({
        "report": "agent-memory-bench/longmemeval/1",
        "run": {
            "dataset": {"hf_repo": "xiaowu0162/longmemeval-cleaned", "revision": super::data::HF_REVISION, "file": super::data::S_FILE,
                        "bytes": c.check.bytes, "blake3": c.check.blake3, "sha256_pinned_by_spike": super::data::S_SHA256, "pinned": c.check.pinned},
            "engine_commit": commit, "worktree_modified": dirty,
            "backend": o.backend.name(), "model_dir": o.model_dir.display().to_string(),
            "embedding": c.embedder, "cache": c.cache_stats,
            "recall": {"k": o.k, "max_tokens": o.max_tokens, "as_of": "none: clock = question date (or the last write when later)"},
            "time_zone": "haystack_dates and question_date read as UTC",
        },
        "data": facts,
        "conditions": cond_json,
        "timings": timings,
        "calibration": calib,
    });
    std::fs::write(
        o.out.join("results.json"),
        serde_json::to_string_pretty(&out).unwrap_or_default() + "\n",
    )
    .map_err(|e| format!("results.json: {e}"))?;

    // Markdown.
    let spike = spike_rows(o);
    let mut md = String::new();
    let _ = writeln!(md, "# LongMemEval-S retrieval through the engine\n");
    let _ = writeln!(
        md,
        "Backend {}, {} questions ({} scored), engine {}{}, data revision {} (file pinned: {}). Recall k = {}, max_tokens = {}, no `as_of`.\n",
        o.backend.name(),
        qs.len(),
        scored.len(),
        commit.get(..12).unwrap_or(""),
        if dirty { " (modified)" } else { "" },
        &super::data::HF_REVISION[..12],
        c.check.pinned,
        o.k,
        o.max_tokens
    );
    let row = |m: &Mean| {
        format!(
            "{} | {} | {} | {} | {} | {} | {} | {} | {} | {}",
            f3(m.turn[ki(5)].recall_all),
            f3(m.turn[ki(5)].ndcg_any),
            f3(m.turn[ki(10)].recall_all),
            f3(m.turn[ki(10)].ndcg_any),
            f3(m.turn[ki(10)].recall_any),
            f3(m.session[ki(5)].recall_all),
            f3(m.session[ki(5)].ndcg_any),
            f3(m.session[ki(10)].recall_all),
            f3(m.session[ki(10)].ndcg_any),
            f3(m.session[ki(10)].recall_any)
        )
    };
    let spike_mean = |key: &str| -> Option<Mean> {
        let v = spike.as_ref()?.get(key)?;
        let lv = |l: &str| -> Option<Vec<metrics::At>> {
            let a = v.get(l)?.get("avg")?;
            Some(
                metrics::KS
                    .iter()
                    .map(|k| metrics::At {
                        recall_any: a[format!("recall_any@{k}")].as_f64().unwrap_or(f64::NAN),
                        recall_all: a[format!("recall_all@{k}")].as_f64().unwrap_or(f64::NAN),
                        ndcg_any: a[format!("ndcg_any@{k}")].as_f64().unwrap_or(f64::NAN),
                    })
                    .collect(),
            )
        };
        Some(Mean {
            n: v.get("turn")?.get("n")?.as_u64()? as usize,
            turn: lv("turn")?,
            session: lv("session")?,
        })
    };
    let spike_list = [
        ("Spike: hybrid as designed (2 % rule, no floor)", "hybrid@turn"),
        ("Spike: hybrid, frequent-term rule off", "hybrid_unw50@turn"),
        ("Spike: lexical as designed", "lexical@turn"),
        ("Spike: lexical, full FTS5 BM25", "lexical_full@turn"),
        ("Spike: vector", "vector@turn"),
        ("Official flat-bm25 (spike)", "bm25_official@turn"),
    ];
    let _ = writeln!(md, "## Turn and session (from turns) metrics, {} scored questions\n", scored.len());
    let _ = writeln!(
        md,
        "| Row | Turn R_all@5 | NDCG@5 | R_all@10 | NDCG@10 | R_any@10 | Session R_all@5 | NDCG@5 | R_all@10 | NDCG@10 | R_any@10 |"
    );
    let _ = writeln!(md, "| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |");
    for (ci, cond) in c.conditions.iter().enumerate() {
        if cond.name == "hybrid_repeat" {
            continue;
        }
        let _ = writeln!(md, "| Engine: {} | {} |", cond.name, row(&cond_means[ci].0));
    }
    for (label, key) in spike_list {
        if let Some(m) = spike_mean(key) {
            let _ = writeln!(md, "| {label} | {} |", row(&m));
        }
    }
    let _ = writeln!(
        md,
        "\n## Per question type: session R_all@5 / R_all@10 (from turns), turn NDCG@10\n"
    );
    let mut head = String::from("| Row |");
    let mut sep = String::from("| --- |");
    for t in QTYPES {
        let n = sq.iter().filter(|q| q.qtype == t).count();
        let _ = write!(head, " {t} ({n}) |");
        sep.push_str(" --- |");
    }
    let _ = writeln!(md, "{head}\n{sep}");
    let cell = |m: Option<&Mean>| {
        m.map(|m| {
            format!(
                "{} / {}, {}",
                f3(m.session[ki(5)].recall_all),
                f3(m.session[ki(10)].recall_all),
                f3(m.turn[ki(10)].ndcg_any)
            )
        })
        .unwrap_or_else(|| "-".into())
    };
    for (ci, cond) in c.conditions.iter().enumerate() {
        if cond.name == "hybrid_repeat" || cond.name == "graph" {
            continue;
        }
        let mut line = format!("| Engine: {} |", cond.name);
        for t in QTYPES {
            let _ = write!(line, " {} |", cell(cond_means[ci].1.get(t)));
        }
        let _ = writeln!(md, "{line}");
    }
    for (label, key) in spike_list {
        let Some(v) = spike.as_ref().and_then(|s| s.get(key)) else {
            continue;
        };
        let mut line = format!("| {label} |");
        for t in QTYPES {
            let bt = |l: &str, k: &str| v[l]["by_type"][t][k].as_f64();
            let s = match (
                bt("session", "recall_all@5"),
                bt("session", "recall_all@10"),
                bt("turn", "ndcg_any@10"),
            ) {
                (Some(a), Some(b), Some(n)) => format!("{} / {}, {}", f3(a), f3(b), f3(n)),
                _ => "-".into(),
            };
            let _ = write!(line, " {s} |");
        }
        let _ = writeln!(md, "{line}");
    }
    // Hybrid against its better single generator, per type.
    if let (Some(h), Some(l), Some(v)) = (ci_of("hybrid"), ci_of("lexical"), ci_of("vector")) {
        let _ = writeln!(
            md,
            "\n## Hybrid minus the better single generator (turn NDCG@10; session R_all@10)\n"
        );
        let _ = writeln!(
            md,
            "| Type | Hybrid | Lexical | Vector | Hybrid - better (NDCG@10) | Hybrid - better (session R_all@10) |"
        );
        let _ = writeln!(md, "| --- | ---: | ---: | ---: | ---: | ---: |");
        let mut types: Vec<TypeRow> = vec![("all", Some(&cond_means[h].0), Some(&cond_means[l].0), Some(&cond_means[v].0))];
        for t in QTYPES {
            types.push((t, cond_means[h].1.get(t), cond_means[l].1.get(t), cond_means[v].1.get(t)));
        }
        for (t, hm, lm, vm) in types {
            let (Some(hm), Some(lm), Some(vm)) = (hm, lm, vm) else { continue };
            let n = |m: &Mean| m.turn[ki(10)].ndcg_any;
            let s = |m: &Mean| m.session[ki(10)].recall_all;
            let _ = writeln!(
                md,
                "| {t} | {} | {} | {} | {:+.3} | {:+.3} |",
                f3(n(hm)),
                f3(n(lm)),
                f3(n(vm)),
                n(hm) - n(lm).max(n(vm)),
                s(hm) - s(lm).max(s(vm))
            );
        }
    }
    md.push_str(&calib_md);
    let _ = writeln!(
        md,
        "\n## Run facts\n\n```json\n{}\n```",
        serde_json::to_string_pretty(
            &json!({"data": out["data"], "timings": out["timings"], "cache": out["run"]["cache"], "embedding": out["run"]["embedding"]})
        )
        .unwrap_or_default()
    );
    std::fs::write(o.out.join("results.md"), &md).map_err(|e| format!("results.md: {e}"))?;
    Ok(Summary { markdown: md, json: out })
}

fn score_key(x: f64) -> i64 {
    (x * 1e9).round() as i64
}
