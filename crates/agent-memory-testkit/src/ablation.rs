//! S3's ablations (evaluation §4: "the harness runs every query three ways"): the same recall
//! request re-run lexical only, vector only, lexical + vector, and lexical only with the
//! unwindowed shape and without the frequent-term floor, through the engine's bench-only generator switches. Each ranking is scored
//! against the step's `active` set; the step's pass or fail is the hybrid's alone.

use agent_memory_core::read::lexical::LexConfig;
use agent_memory_core::read::recall::Generators;
use agent_memory_core::{Caller, Engine};
use serde_json::Value;

use crate::expect::rank_of;
use crate::matchers::Labels;
use crate::metrics::Ranking;

/// The lexical shape of a mode: as configured, unwindowed (plain BM25 over every term), or the 2 %
/// rule without its 500-row floor (to show what the floor does on a small store).
#[derive(Clone, Copy)]
enum Shape {
    Configured,
    Unwindowed,
    NoFloor,
}

const LEX: Generators = Generators {
    lexical: true,
    vector: false,
    graph: false,
};

const MODES: &[(&str, Generators, Shape)] = &[
    ("lexical", LEX, Shape::Configured),
    (
        "vector",
        Generators {
            lexical: false,
            vector: true,
            graph: false,
        },
        Shape::Configured,
    ),
    (
        "lexical+vector",
        Generators {
            lexical: true,
            vector: true,
            graph: false,
        },
        Shape::Configured,
    ),
    ("lexical_unwindowed", LEX, Shape::Unwindowed),
    ("lexical_no_floor", LEX, Shape::NoFloor),
];

/// Whether the vector generator ran for a response (no `vector_*` word in `meta.degraded`).
pub fn vector_ran(env: &Value) -> bool {
    !env.get("meta")
        .and_then(|m| m.get("degraded"))
        .and_then(Value::as_array)
        .is_some_and(|d| d.iter().any(|x| x.as_str().is_some_and(|s| s.starts_with("vector"))))
}

fn refs(env: &Value) -> Vec<String> {
    env.get("data")
        .and_then(|d| d.get("memories"))
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|m| m.get("ref").and_then(Value::as_str))
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

/// One ranking of a response.
pub fn ranking(mode: &str, env: &Value, want: &Value, labels: &Labels, k: usize) -> Option<Ranking> {
    let (recall, ndcg) = rank_of(want, env.get("data").unwrap_or(&Value::Null), labels, k)?;
    Some(Ranking {
        mode: mode.into(),
        recall,
        ndcg,
        refs: refs(env),
        vector_ran: vector_ran(env),
    })
}

/// Re-runs a recall request in every ablation mode; the engine is left on the full hybrid.
pub fn run(engine: &Engine, caller: &Caller, method: &str, request: &str, want: &Value, labels: &Labels, k: usize) -> Vec<Ranking> {
    let mut out = Vec::new();
    for (mode, gens, shape) in MODES {
        engine.set_recall_generators(*gens);
        engine.set_lexical_config(match shape {
            Shape::Configured => None,
            Shape::Unwindowed => Some(LexConfig {
                unwindowed: true,
                ..LexConfig::default()
            }),
            Shape::NoFloor => Some(LexConfig {
                floor: 0,
                ..LexConfig::default()
            }),
        });
        let env = engine.handle_json(caller, method, request).to_amp_json().to_value();
        // Without vectors the vector-dependent modes measure nothing: they are left out.
        if env.get("error").is_some_and(|e| !e.is_null()) || (gens.vector && !vector_ran(&env)) {
            continue;
        }
        out.extend(ranking(mode, &env, want, labels, k));
    }
    engine.set_recall_generators(Generators::ALL);
    engine.set_lexical_config(None);
    out
}
