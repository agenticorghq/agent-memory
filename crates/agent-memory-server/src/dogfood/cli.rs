//! `agent-memoryd dogfood report|replay`.

use std::path::PathBuf;

use lexopt::prelude::*;

use super::{replay, report, Log, FILE};
use crate::layout::default_data_root;

const HELP: &str = "\
agent-memoryd dogfood report   the scoreboard of the server's dogfood log
  --log <file>         default <data root>/dogfood.jsonl (the server writes it with [dogfood] log = true)
  --data-root <dir>    default $AGENT_MEMORY_DATA_ROOT or ~/.local/share/agent-memory
  --since <dur|ts>     only events at or after a duration ago (e.g. 1h, 30m, 7d) or RFC 3339 timestamp
  --days <n>           only the last n days
  --agent <id>         only this agent
  --examples <n>       re-ask examples to list (default 10)
  --json               the numbers as JSON instead of Markdown
  --check-slo          exit 1 when Recall is over one of these limits (never with fewer than 20 recalls):
  --max-p50-ms <n>     median latency
  --max-p95-ms <n>     95th percentile latency
  --max-vector-late-pct <n>  recalls answered before their vector was ready, in percent
agent-memoryd dogfood replay   replay Claude Code transcripts offline and score them
  --transcripts <dir>  required: e.g. ~/.claude/projects/<project> (every *.jsonl under it)
  --out <file>         the replay's dogfood log (default ./dogfood-replay.jsonl; replaced)
  --k <n>              memories per recall (default 10)
  --model-dir <dir>    the embedding model (build feature embed); without it recall is lexical and graph
  --json               print the scoreboard as JSON
Nothing calls a model service or the network.
";

fn usage(m: &str) -> i32 {
    eprintln!("agent-memoryd dogfood: {m}\ntry: agent-memoryd dogfood --help");
    2
}

pub fn run(mut p: lexopt::Parser) -> i32 {
    let sub = match p.next() {
        Ok(Some(Value(v))) => v.to_string_lossy().into_owned(),
        Ok(Some(Long("help") | Short('h'))) | Ok(None) => {
            print!("{HELP}");
            return 0;
        }
        Ok(Some(other)) => return usage(&format!("unexpected {other:?}")),
        Err(e) => return usage(&e.to_string()),
    };
    match sub.as_str() {
        "report" => report_cmd(p),
        "replay" => replay_cmd(p),
        other => usage(&format!("dogfood takes report or replay, not {other:?}")),
    }
}

fn num(p: &mut lexopt::Parser) -> Result<u64, String> {
    let v = p.value().map_err(|e| e.to_string())?;
    v.to_string_lossy().parse().map_err(|_| format!("{v:?} is not a number"))
}

fn limit(p: &mut lexopt::Parser) -> Result<f64, String> {
    let v = p.value().map_err(|e| e.to_string())?;
    match v.to_string_lossy().parse::<f64>() {
        Ok(n) if n.is_finite() && n >= 0.0 => Ok(n),
        _ => Err(format!("{v:?} is not a limit (a number, 0 or more)")),
    }
}

fn path(p: &mut lexopt::Parser) -> Result<PathBuf, String> {
    p.value().map(PathBuf::from).map_err(|e| e.to_string())
}

fn parse_since(raw: &str, now_ms: i64) -> Result<i64, String> {
    let s = raw.trim();
    if let Some(dur) = agent_memory_proto::time::parse_duration_ms(s) {
        return Ok(now_ms.saturating_sub(dur));
    }
    if let Ok(ms) = agent_memory_proto::time::parse_ms(s) {
        return Ok(ms);
    }
    Err(format!(
        "--since {raw:?}: expected a duration (e.g. 1h, 30m, 7d) or RFC 3339 timestamp (e.g. 2026-12-21T22:57:30Z)"
    ))
}

fn report_cmd(mut p: lexopt::Parser) -> i32 {
    let (mut log, mut root, mut json) = (None, default_data_root(), false);
    let mut days = None;
    let mut since_raw: Option<String> = None;
    let (mut check_slo, mut slo) = (false, report::Slo::default());
    let mut o = report::Options {
        examples: 10,
        ..Default::default()
    };
    loop {
        let arg = match p.next() {
            Ok(Some(a)) => a,
            Ok(None) => break,
            Err(e) => return usage(&e.to_string()),
        };
        let r: Result<(), String> = match arg {
            Long("log") => path(&mut p).map(|v| log = Some(v)),
            Long("data-root") => path(&mut p).map(|v| root = v),
            Long("since") => p
                .value()
                .map(|v| since_raw = Some(v.to_string_lossy().into_owned()))
                .map_err(|e| e.to_string()),
            Long("days") => num(&mut p).map(|v| days = Some(v as i64)),
            Long("agent") => p
                .value()
                .map(|v| o.agent = Some(v.to_string_lossy().into_owned()))
                .map_err(|e| e.to_string()),
            Long("examples") => num(&mut p).map(|v| o.examples = v as usize),
            Long("check-slo") => {
                check_slo = true;
                Ok(())
            }
            Long("max-p50-ms") => limit(&mut p).map(|v| slo.max_p50_ms = Some(v)),
            Long("max-p95-ms") => limit(&mut p).map(|v| slo.max_p95_ms = Some(v)),
            Long("max-vector-late-pct") => limit(&mut p).map(|v| slo.max_vector_late_pct = Some(v)),
            Long("json") => {
                json = true;
                Ok(())
            }
            Long("help") | Short('h') => {
                print!("{HELP}");
                return 0;
            }
            other => Err(format!("unexpected {other:?}")),
        };
        if let Err(m) = r {
            return usage(&m);
        }
    }
    let limits = [slo.max_p50_ms, slo.max_p95_ms, slo.max_vector_late_pct];
    if check_slo != limits.iter().any(Option::is_some) {
        return usage("--check-slo goes with at least one of --max-p50-ms, --max-p95-ms and --max-vector-late-pct");
    }
    let file = log.unwrap_or_else(|| root.join(FILE));
    let text = match std::fs::read_to_string(&file) {
        Ok(t) => t,
        Err(e) => {
            eprintln!(
                "agent-memoryd dogfood: {}: {e}\nhint: turn the log on with `[dogfood] log = true` in the server's config.toml and restart it",
                file.display()
            );
            return 1;
        }
    };
    if since_raw.is_some() && days.is_some() {
        return usage("pass either --since or --days, not both");
    }
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64);
    if let Some(raw) = &since_raw {
        match parse_since(raw, now) {
            Ok(ms) => o.since = Some(ms),
            Err(m) => return usage(&m),
        }
    } else if let Some(d) = days {
        o.since = Some(now - d * 86_400_000);
    }
    let board = report::score(&text, &o);
    if json {
        println!("{}", board.json());
    } else {
        print!("{}", board.markdown(o.examples));
    }
    if !check_slo {
        return 0;
    }
    if board.recalls() < report::SLO_MIN_RECALLS {
        eprintln!("slo: {} recalls, too few to check", board.recalls());
        return 0;
    }
    let breaches = board.breaches(&slo);
    for b in &breaches {
        eprintln!("slo: {b}");
    }
    i32::from(!breaches.is_empty())
}

fn replay_cmd(mut p: lexopt::Parser) -> i32 {
    let (mut dir, mut out, mut json) = (None, PathBuf::from("dogfood-replay.jsonl"), false);
    let mut model: Option<PathBuf> = None;
    let mut k = 10u32;
    loop {
        let arg = match p.next() {
            Ok(Some(a)) => a,
            Ok(None) => break,
            Err(e) => return usage(&e.to_string()),
        };
        let r: Result<(), String> = match arg {
            Long("transcripts") => path(&mut p).map(|v| dir = Some(v)),
            Long("out") => path(&mut p).map(|v| out = v),
            Long("model-dir") => path(&mut p).map(|v| model = Some(v)),
            Long("k") => num(&mut p).map(|v| k = v.clamp(1, 100) as u32),
            Long("json") => {
                json = true;
                Ok(())
            }
            Long("help") | Short('h') => {
                print!("{HELP}");
                return 0;
            }
            other => Err(format!("unexpected {other:?}")),
        };
        if let Err(m) = r {
            return usage(&m);
        }
    }
    let Some(dir) = dir else {
        return usage("replay needs --transcripts <dir>");
    };
    match replay_run(&dir, &out, model, k) {
        Ok((summary, text)) => {
            let board = report::score(&text, &report::Options::default());
            eprintln!(
                "replayed {} prompts of {} sessions from {} transcripts ({} remembered, {} refused); log: {}",
                summary.prompts,
                summary.sessions,
                summary.transcripts,
                summary.remembered,
                summary.refused,
                out.display()
            );
            if json {
                println!("{}", board.json());
            } else {
                print!("{}", board.markdown(10));
            }
            0
        }
        Err(e) => {
            eprintln!("agent-memoryd dogfood replay: {e}");
            1
        }
    }
}

fn replay_run(dir: &std::path::Path, out: &std::path::Path, model: Option<PathBuf>, k: u32) -> Result<(replay::Summary, String), String> {
    #[cfg(feature = "embed")]
    let embedder = match &model {
        Some(d) => Some(crate::runtime::load_embedder(d)?),
        None => None,
    };
    #[cfg(not(feature = "embed"))]
    let embedder = match model {
        Some(_) => return Err("--model-dir needs the build feature embed".into()),
        None => None,
    };
    let files = replay::transcripts(dir)?;
    let mut prompts = Vec::new();
    for f in &files {
        let text = std::fs::read_to_string(f).map_err(|e| format!("{}: {e}", f.display()))?;
        let stem = f.file_stem().and_then(|s| s.to_str()).unwrap_or("session");
        prompts.extend(replay::prompts_of(&text, stem));
    }
    if prompts.is_empty() {
        return Err(format!("no person prompts in the *.jsonl files under {}", dir.display()));
    }
    let _ = std::fs::remove_file(out);
    let log = Log::open(out, true)?;
    let mut summary = replay::run(&mut prompts, &log, &replay::Options { k, embedder })?;
    summary.transcripts = files.len();
    drop(log);
    let text = std::fs::read_to_string(out).map_err(|e| format!("{}: {e}", out.display()))?;
    Ok((summary, text))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_since_supports_durations_and_rfc3339() {
        let now = 1_797_894_000_000i64;
        assert_eq!(parse_since("1h", now).unwrap(), now - 3_600_000);
        assert_eq!(parse_since("30m", now).unwrap(), now - 1_800_000);
        assert_eq!(parse_since("7d", now).unwrap(), now - 7 * 86_400_000);
        assert_eq!(
            parse_since("2026-12-21T22:57:30Z", now).unwrap(),
            agent_memory_proto::time::parse_ms("2026-12-21T22:57:30Z").unwrap()
        );
        assert!(parse_since("yesterday", now).is_err());
        assert!(parse_since("0h", now).is_err());
    }
}
