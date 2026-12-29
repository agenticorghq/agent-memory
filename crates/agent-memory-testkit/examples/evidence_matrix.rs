//! Opt-in paired Recall challenge. Run with `cargo run --release --locked -p
//! agent-memory-testkit --example evidence_matrix -- memory|sqlite`.
//!
//! Each history uses a fresh backend. Questions on a history are repeated reads;
//! wording variants, mutations and budgets from one scenario are correlated.
#![forbid(unsafe_code)]

#[path = "evidence_matrix/scenarios.rs"]
mod scenarios;

use std::collections::{BTreeMap, BTreeSet};
use std::io::{self, Write as _};
use std::process::ExitCode;
use std::sync::Arc;
use std::time::{Duration, Instant};

use agent_memory_core::pipeline::PipelineControl;
use agent_memory_core::ports::{SeqIds, VirtualClock};
use agent_memory_core::proto::time::parse_ms;
use agent_memory_core::{Caller, Engine, EngineConfig};
use agent_memory_testkit::{backends::TempDir, BackendKind};
use serde_json::{json, Value};

use scenarios::{Attribute, State, Timeline, ATTRIBUTES, DATES, STATES, TIMELINES};

const AGENT: &str = "agt_evidence_matrix";
const NOW: &str = "2026-09-10T12:00:00Z";
const STATE_START: &str = "2026-09-01T00:00:00Z";
const CORRECTION_START: &str = "2026-09-03T00:00:00Z";
const CORRECTION_END: &str = "2026-09-05T00:00:00Z";
const DAY_MS: i64 = 86_400_000;

struct Write {
    body: Value,
    marker: String,
}

impl Write {
    fn fact(subject: Option<&str>, text: String, marker: &str) -> Self {
        let mut body = json!({"text": text});
        if let Some(subject) = subject {
            body["about"] = json!([subject]);
        }
        Self {
            body,
            marker: marker.to_owned(),
        }
    }

    fn event(subject: &str, activity: &str, at: &str) -> Self {
        let text = format!("The {activity} was completed at {subject}.");
        let mut write = Self::fact(Some(subject), text.clone(), &text);
        write.body["kind"] = json!("event");
        write.body["valid_from"] = json!(at);
        write
    }

    fn state(scene: &State, subject: &str, value: &str, from: &str, to: Option<&str>) -> Self {
        let mut write = Self::fact(Some(subject), scene.predicate.evidence(subject, value), value);
        write.body["triple"] = json!({"subject": subject, "predicate": scene.predicate.name(), "object": value});
        write.body["valid_from"] = json!(from);
        if let Some(to) = to {
            write.body["valid_to"] = json!(to);
        }
        write
    }
}

#[derive(Clone, Copy)]
struct Pair {
    days: u32,
    wants_span: bool,
}

#[derive(Clone, Copy)]
struct Control {
    category: &'static str,
    arm: &'static str,
    required: &'static [usize],
    as_of: Option<&'static str>,
    known_before: bool,
    k: u32,
    pair: Option<Pair>,
}

impl Control {
    fn new(category: &'static str, arm: &'static str, required: &'static [usize]) -> Self {
        Self {
            category,
            arm,
            required,
            as_of: None,
            known_before: false,
            k: 10,
            pair: None,
        }
    }
}

struct Case {
    control: Control,
    wording: usize,
    query: String,
}

struct History {
    scenario: String,
    label: &'static str,
    writes: Vec<Write>,
    reverse: bool,
    revision_probe: Option<String>,
    cases: Vec<Case>,
}

impl History {
    fn new(scenario: String, label: &'static str, writes: Vec<Write>) -> Self {
        Self {
            scenario,
            label,
            writes,
            reverse: false,
            revision_probe: None,
            cases: Vec::new(),
        }
    }

    fn add(&mut self, control: Control, questions: [String; 8]) {
        self.cases.extend(
            questions
                .into_iter()
                .enumerate()
                .map(|(wording, query)| Case { control, wording, query }),
        );
    }
}

fn attribute_histories(histories: &mut Vec<History>, seed: &Attribute) {
    for arm in ["present", "missing", "wrong_subject", "split_evidence"] {
        let context = Write::fact(Some(seed.subject), seed.context.to_owned(), seed.context);
        let writes = match arm {
            "present" => vec![Write::fact(
                Some(seed.subject),
                format!("For {}, the {} is {}.", seed.subject, seed.property, seed.value),
                seed.value,
            )],
            "missing" => vec![context],
            "wrong_subject" => vec![
                context,
                Write::fact(
                    Some(seed.other),
                    format!("For {}, the {} is {}.", seed.other, seed.property, seed.wrong_value),
                    seed.wrong_value,
                ),
            ],
            "split_evidence" => vec![
                context,
                Write::fact(
                    None,
                    format!("The reference specimen's {} is {}.", seed.property, seed.wrong_value),
                    seed.wrong_value,
                ),
            ],
            _ => unreachable!("fixed control arms"),
        };
        let mut history = History::new(format!("attribute/{}", seed.name), arm, writes);
        history.add(
            Control::new("attribute", arm, if arm == "present" { &[0] } else { &[] }),
            seed.questions(),
        );
        histories.push(history);
    }
}

fn timeline_histories(histories: &mut Vec<History>, seed: &Timeline, ordinal: usize) {
    let dates = &DATES[seed.dates];
    let as_of = (dates.as_of != NOW).then_some(dates.as_of);
    for arm in ["present", "outside_window", "missing_endpoint", "wrong_subject_endpoint"] {
        let mut writes = vec![Write::event(seed.subject, seed.first_event, dates.first)];
        match arm {
            "present" => writes.push(Write::event(seed.subject, seed.last_event, dates.last)),
            "outside_window" => writes.push(Write::event(seed.subject, seed.last_event, dates.outside)),
            "wrong_subject_endpoint" => writes.push(Write::event(seed.other, seed.last_event, dates.last)),
            "missing_endpoint" => {}
            _ => unreachable!("fixed control arms"),
        }
        writes.push(Write::event(seed.subject, seed.distracting_event, dates.outside));
        let mut history = History::new(format!("timeline/{}", seed.name), arm, writes);
        history.reverse = ordinal.is_multiple_of(2);
        if matches!(arm, "present" | "outside_window") {
            history.add(
                Control {
                    as_of,
                    ..Control::new("window", arm, if arm == "present" { &[1] } else { &[] })
                },
                seed.window_questions(dates.day),
            );
        }
        if arm != "outside_window" {
            let required: &[usize] = if arm == "present" { &[0, 1] } else { &[] };
            for (category, questions, wants_span) in [
                ("order", seed.order_questions(), false),
                ("interval", seed.interval_questions(), true),
            ] {
                let pair = (!required.is_empty()).then_some(Pair {
                    days: dates.days,
                    wants_span,
                });
                history.add(
                    Control {
                        as_of,
                        pair,
                        ..Control::new(category, arm, required)
                    },
                    questions,
                );
            }
        }
        if arm == "present" {
            history.add(
                Control {
                    as_of,
                    k: 1,
                    ..Control::new("interval", "one_item_budget", &[])
                },
                seed.interval_questions(),
            );
        }
        histories.push(history);
    }
}

fn state_history(histories: &mut Vec<History>, seed: &State) {
    let original = Write::state(seed, seed.subject, seed.original, STATE_START, None);
    let distraction = Write::state(seed, seed.other, seed.distraction, STATE_START, None);
    let correction = Write::state(seed, seed.subject, seed.correction, CORRECTION_START, Some(CORRECTION_END));
    let mut history = History::new(
        format!("state/{}", seed.subject.to_ascii_lowercase().replace(' ', "-")),
        "correction",
        vec![original, distraction, correction],
    );
    history.revision_probe = Some(seed.subject.to_owned());
    for (category, arm, required, as_of, known_before) in [
        (
            "effective_state",
            "absent_before_start",
            &[][..],
            Some("2026-08-31T23:59:59Z"),
            false,
        ),
        (
            "effective_state",
            "prior_effective_value",
            &[0][..],
            Some("2026-09-02T10:00:00Z"),
            false,
        ),
        (
            "effective_state",
            "correction_start_inclusive",
            &[2][..],
            Some(CORRECTION_START),
            false,
        ),
        ("effective_state", "correction_end_exclusive", &[0][..], Some(CORRECTION_END), false),
        ("effective_state", "current_restored_value", &[0][..], None, false),
        (
            "knowledge_revision",
            "before_correction",
            &[0][..],
            Some("2026-09-03T15:00:00Z"),
            true,
        ),
        (
            "knowledge_revision",
            "after_correction",
            &[2][..],
            Some("2026-09-03T15:00:00Z"),
            false,
        ),
    ] {
        history.add(
            Control {
                as_of,
                known_before,
                ..Control::new(category, arm, required)
            },
            seed.predicate.questions(seed.subject),
        );
    }
    histories.push(history);
}

struct Fixture {
    engine: Engine,
    clock: Arc<VirtualClock>,
    _dir: Option<TempDir>,
}

impl Fixture {
    fn open(backend: BackendKind, verifier: Option<&Arc<dyn agent_memory_core::ports::Verifier>>) -> Result<Self, String> {
        let instance = backend.make()?;
        let clock = Arc::new(VirtualClock::new(parse_ms(NOW).expect("fixed clock")));
        let mut engine = Engine::open(EngineConfig::default(), instance.backend, clock.clone(), Arc::new(SeqIds::new(553)));
        if let Some(v) = verifier {
            engine = engine.with_verifier(v.clone());
        }
        let fixture = Self {
            engine,
            clock,
            _dir: instance.dir,
        };
        let create = fixture.engine.handle_json(
            &Caller::admin("adm_evidence_matrix"),
            "AgentCreate",
            &json!({"meta": {}, "input": {"agent_id": AGENT, "display_name": "Paired evidence"}}).to_string(),
        );
        Self::checked("AgentCreate", create.to_amp_json().to_value())?;
        Ok(fixture)
    }

    fn checked(method: &str, mut reply: Value) -> Result<Value, String> {
        if reply["ok"] == true && reply["error"].is_null() && reply["data"].is_object() {
            Ok(reply["data"].take())
        } else {
            Err(format!("{method}: {reply}"))
        }
    }

    fn write(&self, write: &Write) -> Result<String, String> {
        let reply = self.engine.handle_json(
            &Caller::admin("adm_evidence_matrix"),
            "Remember",
            &json!({"meta": {"agent": AGENT}, "input": write.body}).to_string(),
        );
        let data = Self::checked("Remember", reply.to_amp_json().to_value())?;
        data["written"][0]["ref"]
            .as_str()
            .filter(|r| !r.is_empty())
            .map(str::to_owned)
            .ok_or_else(|| format!("Remember did not return a reference: {data}"))
    }

    fn settle(&self) -> Result<(), String> {
        let report = self
            .engine
            .drain(Some(&AGENT.to_owned()), Instant::now() + Duration::from_secs(30))
            .map_err(|error| format!("pipeline did not settle: {error:?}"))?;
        if !report.pending.is_empty() {
            return Err(format!("pipeline returned unfinished work: {:?}", report.pending));
        }
        let reply = self.engine.handle_json(
            &Caller::agent(AGENT, "dev_evidence_matrix"),
            "Status",
            &json!({"meta": {"agent": AGENT}, "input": {}}).to_string(),
        );
        let status = Self::checked("Status after drain", reply.to_amp_json().to_value())?;
        if ["pending", "dead_jobs"]
            .iter()
            .any(|field| !status[field].is_null() && as_u64(&status[field]) != Some(0))
        {
            return Err(format!("pipeline status is not clean: {status}"));
        }
        Ok(())
    }

    fn recall(&self, input: Value) -> (Value, Option<String>) {
        let reply = self.engine.handle_json(
            &Caller::agent(AGENT, "dev_evidence_matrix"),
            "Recall",
            &json!({"meta": {"agent": AGENT, "render": "text"}, "input": input}).to_string(),
        );
        (reply.to_amp_json().to_value(), reply.rendered)
    }

    // A finite correction splits its predecessor. Establish the continuation
    // identity independently of Recall and require the exact original payload.
    fn continuation(&self, history: &History, refs: &[String]) -> Result<Vec<String>, String> {
        if history.revision_probe.is_none() {
            return Ok(vec![]);
        }
        let reply = self.engine.handle_json(
            &Caller::agent(AGENT, "dev_evidence_matrix"),
            "List",
            &json!({"meta": {"agent": AGENT}, "input": {"as_of": CORRECTION_END}}).to_string(),
        );
        let data = Self::checked("List", reply.to_amp_json().to_value())?;
        let initial = &history.writes[0].body;
        let mut matches = data["memories"].as_array().into_iter().flatten().filter(|row| {
            row["triple"] == initial["triple"]
                && row["text"] == initial["text"]
                && row["valid_from"].as_str().and_then(|s| parse_ms(s).ok()) == parse_ms(CORRECTION_END).ok()
                && row["valid_to"].is_null()
        });
        let mut tail = refs.to_vec();
        tail[0] = matches
            .next()
            .and_then(|row| row["ref"].as_str())
            .filter(|r| !r.is_empty() && !refs.iter().any(|id| id == r) && matches.next().is_none())
            .ok_or_else(|| format!("List lacked unique restored record: {data}"))?
            .to_owned();
        Ok(tail)
    }

    fn populate(&self, history: &History) -> Result<(Vec<String>, Option<u64>), String> {
        let mut order: Vec<usize> = (0..history.writes.len()).collect();
        if history.reverse {
            order.reverse();
        }
        let mut refs = vec![String::new(); history.writes.len()];
        let mut revision = None;
        for index in order {
            if let Some(probe) = history.revision_probe.as_ref().filter(|_| index == history.writes.len() - 1) {
                self.settle()?;
                let (reply, _) = self.recall(json!({"query": probe}));
                let data = Self::checked("Recall revision probe", reply)?;
                revision =
                    Some(as_u64(&data["knowledge_revision"]).ok_or_else(|| format!("Recall revision probe lacked revision: {data}"))?);
                self.clock.advance(DAY_MS)?;
            }
            refs[index] = self.write(&history.writes[index])?;
        }
        self.settle()?;
        if refs.iter().collect::<BTreeSet<_>>().len() != refs.len() {
            return Err(format!("Remember returned duplicate source references: {refs:?}"));
        }
        Ok((refs, revision))
    }
}

fn as_u64(value: &Value) -> Option<u64> {
    value.as_u64().or_else(|| value.as_str()?.parse().ok())
}

fn recall_input(case: &Case, known_before: Option<u64>) -> Value {
    let mut input = json!({"query": case.query, "k": case.control.k, "max_tokens": 800});
    if let Some(as_of) = case.control.as_of {
        input["as_of"] = json!(as_of);
    }
    if case.control.known_before {
        input["known_at_revision"] = json!(known_before.expect("prepared prior revision"));
    }
    input
}

fn utc_day(value: &Value) -> Option<i64> {
    Some(parse_ms(value.as_str()?).ok()?.div_euclid(DAY_MS))
}

fn check_pair(data: &Value, memories: &[Value], control: Control, refs: &[String], failures: &mut Vec<String>) -> &'static str {
    let span = &data["event_span"];
    if let Some(pair) = control.pair {
        let first = &refs[control.required[0]];
        let last = &refs[control.required[1]];
        let index = |want: &str| memories.iter().position(|row| row["ref"] == want);
        if let (Some(a), Some(b)) = (index(first), index(last)) {
            if a >= b {
                failures.push("structured endpoints are out of chronological order".into());
            }
            let days = utc_day(&memories[b]["valid_from"])
                .zip(utc_day(&memories[a]["valid_from"]))
                .map(|(end, start)| end - start);
            if days != Some(i64::from(pair.days)) {
                failures.push(format!("returned endpoint dates imply {days:?} days, expected {}", pair.days));
            }
        }
        if span.is_null() {
            return if pair.wants_span { "missing" } else { "not_requested" };
        }
        if span["first_ref"] == first.as_str()
            && span["last_ref"] == last.as_str()
            && as_u64(&span["calendar_days"]) == Some(u64::from(pair.days))
            && index(first).is_some()
            && index(last).is_some()
        {
            return "correct";
        }
        return "incorrect";
    }
    if span.is_null() {
        "not_requested"
    } else {
        "unexpected"
    }
}

fn check_render(label: &str, rendered: &str, history: &History, control: Control, refs: &[String], failures: &mut Vec<String>) {
    for (index, (write, reference)) in history.writes.iter().zip(refs).enumerate() {
        if control.required.contains(&index) {
            if !rendered.contains(&write.marker) || !rendered.contains(reference) {
                failures.push(format!("{label} lacks required source {index} ({reference}) or its value"));
            }
        } else if rendered.contains(&write.marker) || rendered.contains(reference) {
            failures.push(format!("{label} exposed distractor {index} ({reference}): {}", write.marker));
        }
    }
    if control.pair.is_some() {
        let first = rendered.find(&refs[control.required[0]]);
        let last = rendered.find(&refs[control.required[1]]);
        if matches!((first, last), (Some(a), Some(b)) if a >= b) {
            failures.push(format!("{label} lists endpoints out of chronological order"));
        }
    }
}

const EMPTY_LIST: &[Value] = &[];

fn check_case(record: &mut Value, history: &History, control: Control, refs: &[String], reply: Value, rendered: Option<String>) {
    if reply["ok"] != true || !reply["error"].is_null() || !reply["data"].is_object() {
        record["outcome"] = json!(if reply["error"]["code"] == "unsupported" {
            "unsupported"
        } else {
            "error"
        });
        record["diagnostics"] = json!([reply]);
        return;
    }
    let data = &reply["data"];
    let mut failures = Vec::new();
    let expected_status = if control.required.is_empty() { "abstain" } else { "answerable" };
    let actual_status = &data["answer_status"];
    record["status"] = actual_status.clone();
    // Without a verifier, what is found stays unchecked.
    if actual_status != expected_status && !(actual_status.is_null() && expected_status == "answerable") {
        failures.push(format!("expected status {expected_status}, received {actual_status}"));
    }
    let memories = match &data["memories"] {
        Value::Array(memories) => memories.as_slice(),
        Value::Null => EMPTY_LIST,
        unexpected => {
            failures.push(format!("malformed structured memories: {unexpected}"));
            EMPTY_LIST
        }
    };
    let returned_refs: Vec<_> = memories.iter().map(|row| &row["ref"]).collect();
    if memories.len() != control.required.len() {
        failures.push(format!(
            "expected {} structured memories, got {returned_refs:?}",
            control.required.len()
        ));
    }
    for &index in control.required {
        if !memories.iter().any(|row| {
            row["ref"] == refs[index].as_str()
                && row["text"]
                    .as_str()
                    .is_some_and(|text| text.contains(&history.writes[index].marker))
        }) {
            failures.push(format!(
                "structured pack lacks required source {index} ({}) or its value",
                refs[index]
            ));
        }
    }
    let mut structured = data.clone();
    if let Some(fields) = structured.as_object_mut() {
        fields.remove("text");
    }
    // A correction may link to its predecessor. This is provenance, not
    // a second returned value. Check all other IDs and every value as usual.
    if history.revision_probe.is_some() && control.required == [2] {
        for row in structured["memories"].as_array_mut().into_iter().flatten() {
            if row["ref"] == refs[2] && row["supersedes"] == refs[0] {
                row["supersedes"] = Value::Null;
            }
        }
    }
    let serialized = structured.to_string();
    for (index, (write, reference)) in history.writes.iter().zip(refs).enumerate() {
        if !control.required.contains(&index) && (serialized.contains(&write.marker) || serialized.contains(reference)) {
            failures.push(format!(
                "structured pack exposed distractor {index} ({reference}): {}",
                write.marker
            ));
        }
    }
    for list in ["evidence", "conflicts", "rules"] {
        if !data[list].is_null() && !data[list].as_array().is_some_and(Vec::is_empty) {
            failures.push(format!("unexpected structured {list}: {}", data[list]));
        }
    }
    let text = data["text"].as_str().unwrap_or_default();
    check_render("data.text", text, history, control, refs, &mut failures);
    if let Some(frame) = rendered {
        if frame != text {
            check_render("frame text", &frame, history, control, refs, &mut failures);
        }
    }
    record["projection"] = json!(check_pair(data, memories, control, refs, &mut failures));
    record["outcome"] = json!(if failures.is_empty() { "pass" } else { "fail" });
    if !failures.is_empty() {
        record["diagnostics"] = json!(failures);
        record["output"] = data.clone();
    }
}

fn run_history(
    backend: BackendKind,
    verifier: Option<&Arc<dyn agent_memory_core::ports::Verifier>>,
    history: &History,
    results: &mut Vec<Value>,
) {
    let prepared = Fixture::open(backend, verifier).and_then(|fixture| {
        let (refs, revision) = fixture.populate(history)?;
        let tail = fixture.continuation(history, &refs)?;
        Ok((fixture, refs, revision, tail))
    });
    for case in &history.cases {
        let control = case.control;
        let pair_id = format!("{}/{}/{:02}", control.category, history.scenario, case.wording);
        let id = format!("{pair_id}/{}", control.arm);
        let mut record = json!({
            "id": id,
            "pair_id": pair_id,
            "correlation_group": history.scenario,
            "history": history.label,
            "category": control.category,
            "arm": control.arm,
            "wording": if case.wording == 0 { "original" } else { "variant" },
            "query": case.query,
            "expected_status": if control.required.is_empty() { "abstain" } else { "answerable" },
        });
        match &prepared {
            Ok((fixture, refs, revision, tail)) => {
                let refs = if matches!(control.arm, "correction_end_exclusive" | "current_restored_value") {
                    tail
                } else {
                    refs
                };
                let input = recall_input(case, *revision);
                let (reply, frame) = fixture.recall(input.clone());
                record["input"] = input;
                check_case(&mut record, history, control, refs, reply, frame);
            }
            Err(error) => {
                record["outcome"] = json!("error");
                record["diagnostics"] = json!([error]);
            }
        }
        results.push(record);
    }
}

fn summary(backend: BackendKind, histories: &[History], results: Vec<Value>) -> Value {
    let mut totals: BTreeMap<&str, usize> = BTreeMap::new();
    let mut projections: BTreeMap<&str, usize> = BTreeMap::new();
    let mut categories: BTreeMap<&str, BTreeMap<&str, usize>> = BTreeMap::new();
    let mut categories_by_arm: BTreeMap<&str, BTreeMap<&str, BTreeMap<&str, usize>>> = BTreeMap::new();
    let mut categories_by_wording: BTreeMap<&str, BTreeMap<&str, BTreeMap<&str, usize>>> = BTreeMap::new();
    for row in &results {
        let category = row["category"].as_str().expect("case category");
        let arm = row["arm"].as_str().expect("case arm");
        let wording = row["wording"].as_str().expect("case wording");
        let outcome = row["outcome"].as_str().expect("case outcome");
        let projection = row["projection"].as_str().unwrap_or("unscored_error");
        *totals.entry(outcome).or_default() += 1;
        *projections.entry(projection).or_default() += 1;
        *categories.entry(category).or_default().entry(outcome).or_default() += 1;
        *categories_by_arm
            .entry(category)
            .or_default()
            .entry(arm)
            .or_default()
            .entry(outcome)
            .or_default() += 1;
        *categories_by_wording
            .entry(category)
            .or_default()
            .entry(wording)
            .or_default()
            .entry(outcome)
            .or_default() += 1;
    }
    let groups = histories.iter().map(|h| &h.scenario).collect::<BTreeSet<_>>().len();
    let unique_questions = results
        .iter()
        .map(|row| row["query"].as_str().expect("case query"))
        .collect::<BTreeSet<_>>()
        .len();
    let paired_sets = results
        .iter()
        .map(|row| row["pair_id"].as_str().expect("pair id"))
        .collect::<BTreeSet<_>>()
        .len();
    json!({
        "schema_version": 1,
        "backend": backend.name(),
        "fixture_scope": "settled public engine JSON, generated paired controls; wording variants and counterfactuals within each scenario are correlated",
        "cases": results.len(),
        "distinct_question_texts": unique_questions,
        "correlation_groups": groups,
        "histories": histories.len(),
        "paired_sets": paired_sets,
        "totals": totals,
        "by_category": categories,
        "by_category_and_arm": categories_by_arm,
        "by_category_and_wording": categories_by_wording,
        "optional_event_span_projection": projections,
        "results": results,
    })
}

fn main() -> ExitCode {
    let mut args = std::env::args().skip(1);
    let backend = match (args.next().as_deref(), args.next()) {
        (Some("memory"), None) => BackendKind::Memory,
        (Some("sqlite"), None) => BackendKind::Sqlite,
        _ => {
            eprintln!("Usage: evidence_matrix memory|sqlite");
            return ExitCode::from(2);
        }
    };
    let mut histories = Vec::new();
    for seed in ATTRIBUTES {
        attribute_histories(&mut histories, seed);
    }
    for (index, seed) in TIMELINES.iter().enumerate() {
        timeline_histories(&mut histories, seed, index);
    }
    for seed in STATES {
        state_history(&mut histories, seed);
    }
    let mut inputs = BTreeSet::new();
    for history in &histories {
        let written: Vec<_> = history.writes.iter().map(|write| &write.body).collect();
        let shape = json!({"writes": written, "reverse": history.reverse, "revision_probe": history.revision_probe}).to_string();
        for case in &history.cases {
            let input = recall_input(case, Some(0)).to_string();
            assert!(inputs.insert((shape.clone(), input)), "duplicate query and history: {}", case.query);
        }
    }
    assert!(inputs.len() >= 1_000, "paired challenge has fewer than 1,000 distinct inputs");
    let verifier = match agent_memory_testkit::load_verifier() {
        Ok(v) => v,
        Err(error) => {
            eprintln!("Could not load semantic verifier: {error}");
            return ExitCode::from(2);
        }
    };
    let mut results = Vec::with_capacity(inputs.len());
    for history in &histories {
        run_history(backend, verifier.as_ref(), history, &mut results);
    }
    let has_miss = results.iter().any(|row| row["outcome"] != "pass");
    let report = summary(backend, &histories, results);
    let mut stdout = io::stdout().lock();
    if let Err(error) = serde_json::to_writer(&mut stdout, &report) {
        eprintln!("Could not write evidence matrix: {error}");
        return ExitCode::from(2);
    }
    if let Err(error) = writeln!(stdout).and_then(|_| stdout.flush()) {
        eprintln!("Could not finish evidence matrix output: {error}");
        return ExitCode::from(2);
    }
    if has_miss {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    }
}
