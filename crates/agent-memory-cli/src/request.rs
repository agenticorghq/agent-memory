//! The command line of an operation: global flags (the request metadata), the operation's fields
//! as `--flag value` from the generated tables, one positional primary field, and the protobuf
//! request they make. No reflection and no JSON library: the tables carry field numbers and
//! kinds, and the protobuf wire format of the few kinds in an `XInput` is written here.
//!
//! Spelling: `--max-tokens 800`, `--triple.subject Alice`, `--personal` / `--no-personal`,
//! repeated flags for lists (`--about A --about B`), `--entity-kinds Name=kind` for maps,
//! enums by word (`--kind fact`), times as RFC 3339 or Unix milliseconds.

use std::ffi::OsString;

use agent_memory_proto::time::parse_rfc3339;
use agent_memory_proto::v1;
use lexopt::prelude::*;
use prost::Message;

use crate::json::quote;
use crate::tables::{find_field, Field, Kind, Op};

/// Options that take a value but belong to no field: the request metadata and the client's own.
pub const GLOBAL_WITH_VALUE: &[&str] = &[
    "agent",
    "format",
    "session",
    "parent-session",
    "subagent",
    "trajectory",
    "workspace",
    "idempotency-key",
    "deadline-ms",
    "act-as",
    "content-trust",
    "input-json",
    "server",
    "server-id",
    "pin",
    "token-file",
    "name",
    "out",
    "to",
    "to-pin",
    "to-server-id",
    "policy",
];

/// The flags every operation takes.
#[derive(Debug, Default, Clone)]
pub struct Globals {
    pub agent: Option<String>,
    pub json: bool,
    pub session: Option<String>,
    pub parent_session: Option<String>,
    pub subagent: Option<String>,
    pub trajectory: Option<String>,
    pub workspace: Option<String>,
    pub idempotency_key: Option<String>,
    pub dry_run: bool,
    pub deadline_ms: Option<u32>,
    pub act_as: Option<i32>,
    pub content_trust: Option<i32>,
    pub input_json: Option<String>,
    pub server: Option<String>,
    pub server_id: Option<String>,
    pub pin: Option<String>,
    pub token_file: Option<String>,
    pub strict_host_token: bool,
    pub name: Option<String>,
    /// `agent export --out FILE`, and `agent move --to URL --to-pin PINS --to-server-id ID --policy P`.
    pub out: Option<String>,
    pub to: Option<String>,
    pub to_pin: Option<String>,
    pub to_server_id: Option<String>,
    pub policy: Option<String>,
    /// T1: the session's thread fields (`AGENT_MEMORY_THREAD_*`, `AGENT_MEMORY_FORK_OF`).
    pub thread: ThreadFlags,
    pub help: bool,
    pub no_wait: bool,
    pub all: bool,
}

/// A command line the CLI cannot use (exit 2).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Usage(pub String);

impl From<lexopt::Error> for Usage {
    fn from(e: lexopt::Error) -> Self {
        Usage(e.to_string())
    }
}

/// A parsed command line.
#[derive(Debug)]
pub struct Parsed {
    pub globals: Globals,
    /// The encoded `XInput` built from the flags and the positional.
    pub input: Vec<u8>,
    /// The positionals that were not command words, for commands that take their own.
    pub positionals: Vec<String>,
}

// ---- the protobuf wire format ----------------------------------------------------------------------

fn varint(out: &mut Vec<u8>, mut v: u64) {
    while v >= 0x80 {
        out.push((v as u8 & 0x7f) | 0x80);
        v >>= 7;
    }
    out.push(v as u8);
}

fn key(out: &mut Vec<u8>, number: u32, wire: u32) {
    varint(out, u64::from(number << 3 | wire));
}

fn put_len(out: &mut Vec<u8>, number: u32, bytes: &[u8]) {
    key(out, number, 2);
    varint(out, bytes.len() as u64);
    out.extend_from_slice(bytes);
}

/// An input message under construction: leaf fields already encoded, sub-messages merged.
#[derive(Default)]
struct Msg {
    entries: Vec<Entry>,
}

enum Entry {
    Leaf(Vec<u8>),
    Sub(u32, Msg),
}

impl Msg {
    fn encode(&self) -> Vec<u8> {
        let mut out = Vec::new();
        for e in &self.entries {
            match e {
                Entry::Leaf(b) => out.extend_from_slice(b),
                Entry::Sub(n, m) => put_len(&mut out, *n, &m.encode()),
            }
        }
        out
    }

    fn sub(&mut self, number: u32) -> &mut Msg {
        let pos = self.entries.iter().position(|e| matches!(e, Entry::Sub(n, _) if *n == number));
        let i = pos.unwrap_or_else(|| {
            self.entries.push(Entry::Sub(number, Msg::default()));
            self.entries.len() - 1
        });
        match &mut self.entries[i] {
            Entry::Sub(_, m) => m,
            Entry::Leaf(_) => unreachable!("an index of a sub-message"),
        }
    }
}

fn scalar(f: &Field, kind: Kind, text: &str, out: &mut Vec<u8>) -> Result<(), String> {
    match kind {
        Kind::Str | Kind::Bytes => put_len(out, f.number, text.as_bytes()),
        Kind::Bool => {
            key(out, f.number, 0);
            varint(out, u64::from(matches!(text, "true" | "1" | "yes")));
        }
        Kind::Uint => {
            let v: u64 = text
                .parse()
                .map_err(|_| format!("--{} takes a non-negative integer, not {text:?}", f.flag()))?;
            key(out, f.number, 0);
            varint(out, v);
        }
        Kind::Int => {
            let v: i64 = text.parse().map_err(|_| format!("--{} takes an integer, not {text:?}", f.flag()))?;
            key(out, f.number, 0);
            varint(out, v as u64);
        }
        Kind::Float => {
            let v: f32 = text.parse().map_err(|_| format!("--{} takes a number, not {text:?}", f.flag()))?;
            key(out, f.number, 5);
            out.extend_from_slice(&v.to_le_bytes());
        }
        Kind::Double => {
            let v: f64 = text.parse().map_err(|_| format!("--{} takes a number, not {text:?}", f.flag()))?;
            key(out, f.number, 1);
            out.extend_from_slice(&v.to_le_bytes());
        }
        Kind::Enum(words) => {
            let n = words.iter().find(|(w, _)| *w == text).map(|(_, n)| *n).ok_or_else(|| {
                let names: Vec<&str> = words.iter().map(|(w, _)| *w).collect();
                format!("--{} takes one of {}, not {text:?}", f.flag(), names.join("|"))
            })?;
            key(out, f.number, 0);
            varint(out, n as u64);
        }
        Kind::Time => {
            let ms = match text.parse::<i64>() {
                Ok(ms) => ms,
                Err(_) => {
                    let (seconds, nanos) = parse_rfc3339(text).map_err(|e| format!("--{}: {e}", f.flag()))?;
                    if matches!(f.flag().as_str(), "due-at" | "defer-until") && nanos % 1_000_000 != 0 {
                        return Err(format!("--{} requires millisecond precision", f.flag()));
                    }
                    seconds * 1000 + i64::from(nanos / 1_000_000)
                }
            };
            put_len(out, f.number, &agent_memory_proto::time::ms_timestamp(ms).encode_to_vec());
        }
        Kind::Msg(_) => {
            return Err(format!(
                "--{} is a group of fields: set one of them, as --{}.<field>",
                f.flag(),
                f.flag()
            ))
        }
    }
    Ok(())
}

/// The field a dotted path names, with the fields walked through.
fn resolve_path(fields: &'static [Field], path: &str) -> Result<Vec<&'static Field>, String> {
    let mut out: Vec<&'static Field> = Vec::new();
    let mut level = fields;
    let parts: Vec<&str> = path.split('.').collect();
    for (i, part) in parts.iter().enumerate() {
        let f = find_field(level, part).ok_or_else(|| format!("unknown flag --{}", path.replace('_', "-")))?;
        out.push(f);
        if i + 1 < parts.len() {
            match f.kind {
                Kind::Msg(_) if f.repeated => {
                    return Err(format!(
                        "--{} is a list of messages: pass the whole input with --input-json",
                        f.flag()
                    ));
                }
                Kind::Msg(sub) => level = sub,
                _ => return Err(format!("--{path}: {} has no fields of its own", f.name)),
            }
        }
    }
    Ok(out)
}

fn assign(root: &mut Msg, path: &[&'static Field], text: &str) -> Result<(), String> {
    let (last, parents) = path.split_last().ok_or("empty path")?;
    let mut cur = root;
    for p in parents {
        cur = cur.sub(p.number);
    }
    if last.map {
        let Kind::Msg(entry) = last.kind else {
            return Err("a map without an entry".into());
        };
        let (k, v) = text.split_once('=').ok_or_else(|| format!("--{} takes key=value", last.flag()))?;
        let mut e = Vec::new();
        scalar(&entry[0], entry[0].kind, k, &mut e)?;
        scalar(&entry[1], entry[1].kind, v, &mut e)?;
        let mut bytes = Vec::new();
        put_len(&mut bytes, last.number, &e);
        cur.entries.push(Entry::Leaf(bytes));
        return Ok(());
    }
    if last.repeated {
        if let Kind::Msg(_) = last.kind {
            return Err(format!(
                "--{} is a list of messages: pass the whole input with --input-json",
                last.flag()
            ));
        }
        // Enums and strings may be given comma-separated: `--kinds fact,lesson`.
        let parts: Vec<&str> = if matches!(last.kind, Kind::Enum(_)) {
            text.split(',').collect()
        } else {
            vec![text]
        };
        for part in parts {
            let mut b = Vec::new();
            scalar(last, last.kind, part, &mut b)?;
            cur.entries.push(Entry::Leaf(b));
        }
        return Ok(());
    }
    let mut b = Vec::new();
    scalar(last, last.kind, text, &mut b)?;
    // A single field set twice: the last one wins.
    cur.entries.push(Entry::Leaf(b));
    Ok(())
}

/// The command words of an operation (`rule add`) stay out of the positionals.
pub fn parse(op: Option<&'static Op>, words: usize, args: &[String]) -> Result<Parsed, Usage> {
    let mut p = lexopt::Parser::from_args(args.iter().map(OsString::from));
    let mut g = Globals::default();
    let mut positionals: Vec<String> = Vec::new();
    let mut skip = words;
    let mut root = Msg::default();
    let fields: &'static [Field] = op.map_or(&[], |o| o.input);
    while let Some(arg) = p.next()? {
        match arg {
            Value(v) => {
                let v = v.to_string_lossy().into_owned();
                if skip > 0 {
                    skip -= 1;
                } else {
                    positionals.push(v);
                }
            }
            Short('h') | Long("help") => g.help = true,
            Long("json") => g.json = true,
            Long("dry-run") => g.dry_run = true,
            Long("no-wait") => g.no_wait = true,
            Long("all") if !op.is_some_and(|o| find_field(o.input, "all").is_some()) => g.all = true,
            Long("strict-host-token") => g.strict_host_token = true,
            Long(name) if GLOBAL_WITH_VALUE.contains(&name) && !op.is_some_and(|o| find_field(o.input, name).is_some()) => {
                let name = name.to_string();
                let v = p.value()?.to_string_lossy().into_owned();
                match name.as_str() {
                    "agent" => g.agent = Some(v),
                    "format" => match v.as_str() {
                        "json" => g.json = true,
                        "text" => g.json = false,
                        _ => return Err(Usage(format!("--format takes text or json, not {v:?}"))),
                    },
                    "session" => g.session = Some(v),
                    "parent-session" => g.parent_session = Some(v),
                    "subagent" => g.subagent = Some(v),
                    "trajectory" => g.trajectory = Some(v),
                    "workspace" => g.workspace = Some(v),
                    "idempotency-key" => g.idempotency_key = Some(v),
                    "deadline-ms" => g.deadline_ms = Some(v.parse().map_err(|_| Usage("--deadline-ms takes milliseconds".into()))?),
                    "act-as" => {
                        g.act_as = Some(match v.as_str() {
                            "agent" => v1::ActAs::Agent as i32,
                            "admin" => v1::ActAs::Admin as i32,
                            _ => return Err(Usage("--act-as takes agent or admin".into())),
                        })
                    }
                    "content-trust" => {
                        g.content_trust = Some(match v.as_str() {
                            "admin" => v1::Trust::Admin as i32,
                            "system" => v1::Trust::System as i32,
                            "agent" => v1::Trust::Agent as i32,
                            "external" => v1::Trust::External as i32,
                            "person" => v1::Trust::Person as i32,
                            _ => return Err(Usage("--content-trust takes admin|system|person|agent|external".into())),
                        })
                    }
                    "input-json" => g.input_json = Some(v),
                    "server" => g.server = Some(v),
                    "server-id" => g.server_id = Some(v),
                    "pin" => g.pin = Some(v),
                    "token-file" => g.token_file = Some(v),
                    "name" => g.name = Some(v),
                    "out" => g.out = Some(v),
                    "to" => g.to = Some(v),
                    "to-pin" => g.to_pin = Some(v),
                    "to-server-id" => g.to_server_id = Some(v),
                    "policy" => g.policy = Some(v),
                    _ => {}
                }
            }
            Long(name) if op.is_some() => {
                let name = name.to_string();
                let (negated, flag) = match name.strip_prefix("no-") {
                    Some(rest)
                        if find_field(fields, rest.split('.').next().unwrap_or(rest)).is_some_and(|f| matches!(f.kind, Kind::Bool)) =>
                    {
                        (true, rest)
                    }
                    _ => (false, name.as_str()),
                };
                let flag = crate::source_flag::alias(fields, flag);
                if let Some(anchor) = crate::source_flag::anchor(fields, &flag) {
                    // `--source <uri>#<anchor>` (ingestion §9.1): the URI and the anchor in one value.
                    let v = p.value()?.to_string_lossy().into_owned();
                    let (uri, frag) = match v.find('#') {
                        Some(i) => (&v[..i], &v[i..]),
                        None => (v.as_str(), "#"),
                    };
                    assign(&mut root, &[anchor, crate::source_flag::field(anchor, "uri")], uri).map_err(Usage)?;
                    assign(&mut root, &[anchor, crate::source_flag::field(anchor, "anchor")], frag).map_err(Usage)?;
                    continue;
                }
                let path = resolve_path(fields, &flag.replace('-', "_")).map_err(Usage)?;
                let last = path.last().ok_or_else(|| Usage("empty flag".into()))?;
                let text = if matches!(last.kind, Kind::Bool) {
                    match p.optional_value() {
                        Some(v) => v.to_string_lossy().into_owned(),
                        None => (!negated).to_string(),
                    }
                } else {
                    p.value()?.to_string_lossy().into_owned()
                };
                assign(&mut root, &path, &text).map_err(Usage)?;
            }
            Long(name) => return Err(Usage(format!("unknown flag --{name}"))),
            Short(c) => return Err(Usage(format!("unknown flag -{c}"))),
        }
    }
    // The primary field takes the positionals.
    if let Some(o) = op {
        if !positionals.is_empty() && !o.primary.is_empty() {
            let mut path = resolve_path(fields, o.primary).map_err(Usage)?;
            // A message (a oneof member such as `refs { refs }`): the positionals go to its first field.
            while let Some(Kind::Msg(sub)) = path.last().map(|f| f.kind) {
                let Some(first) = sub.first() else { break };
                path.push(first);
            }
            let last = *path.last().ok_or_else(|| Usage("no primary field".into()))?;
            if !last.repeated && positionals.len() > 1 {
                return Err(Usage(format!(
                    "{} takes one {}, got {}",
                    o.cli,
                    last.name.replace('_', " "),
                    positionals.len()
                )));
            }
            for v in std::mem::take(&mut positionals) {
                assign(&mut root, &path, &v).map_err(Usage)?;
            }
        }
    }
    Ok(Parsed {
        globals: g,
        input: root.encode(),
        positionals,
    })
}

// ---- the request ------------------------------------------------------------------------------------

/// T1: what kind of thread the session is, its title and link, and the session it was forked from.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct ThreadFlags {
    pub kind: Option<String>,
    pub title: Option<String>,
    pub link: Option<String>,
    pub fork_of: Option<String>,
}

impl ThreadFlags {
    /// The wire session with these thread fields.
    pub fn session(&self, id: &str, parent: Option<String>, label: Option<String>, model: Option<String>) -> v1::Session {
        v1::Session {
            id: id.to_string(),
            parent,
            label,
            model,
            kind: self.kind.clone(),
            title: self.title.clone(),
            link: self.link.clone(),
            fork_of: self.fork_of.as_ref().map(|s| v1::ForkPoint {
                session: s.clone(),
                episode: None,
                seq: None,
            }),
        }
    }
}

/// What the metadata of a request needs besides the flags.
pub struct MetaParts<'a> {
    pub thread: ThreadFlags,
    pub agent: &'a str,
    pub render: v1::Render,
    pub idempotency_key: Option<&'a str>,
    pub session: Option<&'a str>,
    pub parent_session: Option<&'a str>,
    pub subagent: Option<&'a str>,
    pub model: Option<&'a str>,
    pub trajectory: Option<&'a str>,
    pub workspace: Option<&'a str>,
    pub dry_run: bool,
    pub deadline_ms: Option<u32>,
    pub act_as: Option<i32>,
    pub content_trust: Option<i32>,
}

fn word<'a>(table: &[(&'a str, i32)], n: i32) -> &'a str {
    table.iter().find(|(_, v)| *v == n).map_or("", |(w, _)| w)
}

const ACT_AS: &[(&str, i32)] = &[("admin", 1), ("agent", 2)];
const TRUST: &[(&str, i32)] = &[("admin", 1), ("system", 2), ("agent", 3), ("external", 4), ("person", 5)];

/// The encoded `XRequest`: `{ meta = 1, input = 2 }`.
pub fn encode_request(m: &MetaParts, input: &[u8]) -> Vec<u8> {
    let meta = v1::RequestMeta {
        idempotency_key: m.idempotency_key.unwrap_or_default().to_string(),
        dry_run: m.dry_run,
        render: Some(m.render as i32),
        agent: m.agent.to_string(),
        session: m.session.map(|id| {
            m.thread.session(
                id,
                m.parent_session.map(str::to_string),
                m.subagent.map(str::to_string),
                m.model.map(str::to_string),
            )
        }),
        trajectory: m.trajectory.map(str::to_string),
        workspace: m.workspace.map(str::to_string),
        act_as: m.act_as,
        deadline_ms: m.deadline_ms,
        content_trust: m.content_trust,
        attribution: None,
    };
    let mut out = Vec::new();
    put_len(&mut out, 1, &meta.encode_to_vec());
    if !input.is_empty() {
        put_len(&mut out, 2, input);
    }
    out
}

/// The AMP-JSON `XRequest` for `--input-json`: the user's input object, the metadata from flags.
pub fn json_request(m: &MetaParts, input_json: &str) -> String {
    let mut meta = vec![
        format!("\"agent\":{}", quote(m.agent)),
        format!(
            "\"render\":{}",
            quote(match m.render {
                v1::Render::Json => "json",
                v1::Render::None => "none",
                _ => "text",
            })
        ),
    ];
    if let Some(k) = m.idempotency_key {
        meta.push(format!("\"idempotency_key\":{}", quote(k)));
    }
    if let Some(s) = m.session {
        let mut parts = vec![format!("\"id\":{}", quote(s))];
        if let Some(p) = m.parent_session {
            parts.push(format!("\"parent\":{}", quote(p)));
        }
        if let Some(l) = m.subagent {
            parts.push(format!("\"label\":{}", quote(l)));
        }
        if let Some(mo) = m.model {
            parts.push(format!("\"model\":{}", quote(mo)));
        }
        meta.push(format!("\"session\":{{{}}}", parts.join(",")));
    }
    if let Some(t) = m.trajectory {
        meta.push(format!("\"trajectory\":{}", quote(t)));
    }
    if let Some(w) = m.workspace {
        meta.push(format!("\"workspace\":{}", quote(w)));
    }
    if m.dry_run {
        meta.push("\"dry_run\":true".into());
    }
    if let Some(d) = m.deadline_ms {
        meta.push(format!("\"deadline_ms\":{d}"));
    }
    if let Some(a) = m.act_as {
        meta.push(format!("\"act_as\":{}", quote(word(ACT_AS, a))));
    }
    if let Some(t) = m.content_trust {
        meta.push(format!("\"content_trust\":{}", quote(word(TRUST, t))));
    }
    format!("{{\"meta\":{{{}}},\"input\":{}}}", meta.join(","), input_json)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tables::by_cli;

    fn args(s: &[&str]) -> Vec<String> {
        s.iter().map(|x| x.to_string()).collect()
    }

    fn input<M: Message + Default>(parsed: &Parsed) -> M {
        M::decode(parsed.input.as_slice()).unwrap()
    }

    #[test]
    fn watch_deadlines_do_not_round_down_submillisecond_instants() {
        for (command, flag) in [("add", "--due-at"), ("done", "--defer-until")] {
            let op = by_cli(&format!("watch {command}")).unwrap();
            let request = |instant: &str| parse(Some(op), 2, &args(&["watch", command, "example", flag, instant]));
            assert!(request("2026-03-01T10:00:00.123400Z").err().unwrap().0.contains("millisecond"));
            assert!(request("2026-03-01T10:00:00.123000Z").is_ok());
            assert!(request("1772359200123").is_ok());
        }
    }

    #[test]
    fn all_belongs_to_the_operation_that_has_it() {
        let p = parse(by_cli("maintain"), 1, &args(&["maintain", "requeue", "--all"])).unwrap();
        assert!(input::<v1::MaintainInput>(&p).all);
        assert!(parse(None, 1, &args(&["logout", "--all"])).unwrap().globals.all);
    }

    #[test]
    fn remember_flags_become_the_typed_input() {
        let op = by_cli("remember").unwrap();
        let p = parse(
            Some(op),
            1,
            &args(&[
                "remember",
                "Billing tests fail",
                "--kind",
                "lesson",
                "--about",
                "Billing",
                "--about",
                "CI",
                "--personal",
                "--intensity",
                "0.5",
                "--felt",
                "fear",
                "--triple.subject",
                "Ana",
                "--triple.predicate",
                "owns",
                "--triple.object",
                "Billing",
                "--tags",
                "a",
                "--entity-kinds",
                "Ana=person",
                "--valid-from",
                "2026-03-01T09:00:00Z",
                "--confidence",
                "0.9",
            ]),
        )
        .unwrap();
        let i: v1::RememberInput = input(&p);
        assert_eq!(i.text, "Billing tests fail");
        assert_eq!(i.kind, Some(v1::MemoryKind::Lesson as i32));
        assert_eq!(i.about, ["Billing", "CI"]);
        assert!(i.personal);
        assert_eq!(i.intensity, Some(0.5));
        assert_eq!(i.felt, Some(v1::Emotion::Fear as i32));
        let t = i.triple.unwrap();
        assert_eq!(
            (t.subject.as_str(), t.predicate.as_str(), t.object.as_str()),
            ("Ana", "owns", "Billing")
        );
        assert_eq!(i.entity_kinds.get("Ana").map(String::as_str), Some("person"));
        assert_eq!(i.valid_from.unwrap().seconds, 1_772_355_600);
        assert_eq!(i.confidence, Some(0.9));
    }

    #[test]
    fn positionals_group_by_primary_field_and_nested_primaries_descend() {
        let forget = by_cli("forget").unwrap();
        let p = parse(Some(forget), 1, &args(&["forget", "m-1", "m-2", "--reason", "wrong"])).unwrap();
        let i: v1::ForgetInput = input(&p);
        assert_eq!(i.reason, "wrong");
        match i.target {
            Some(v1::forget_input::Target::Refs(r)) => assert_eq!(r.refs, ["m-1", "m-2"]),
            other => panic!("{other:?}"),
        }
        let rule = by_cli("rule add").unwrap();
        let p = parse(
            Some(rule),
            2,
            &args(&[
                "rule",
                "add",
                "Never ask for reviews.",
                "--rule.polarity",
                "forbid",
                "--rule.target",
                "Code_Review",
            ]),
        )
        .unwrap();
        let i: v1::RuleAddInput = input(&p);
        let r = i.rule.unwrap();
        assert_eq!(r.text, "Never ask for reviews.");
        assert_eq!(r.polarity, v1::Polarity::Forbid as i32);
        let recall = by_cli("recall").unwrap();
        assert!(parse(Some(recall), 1, &args(&["recall", "a", "b"])).is_err(), "one query only");
        let check = by_cli("check").unwrap();
        let i: v1::CheckInput = input(&parse(Some(check), 1, &args(&["check", "Docling", "Python"])).unwrap());
        assert_eq!(i.entities, ["Docling", "Python"]);
    }

    #[test]
    fn bad_flags_and_values_are_usage_errors_that_say_what_is_wrong() {
        let op = by_cli("remember").unwrap();
        for (a, needle) in [
            (vec!["remember", "x", "--nope", "1"], "unknown flag --nope"),
            (vec!["remember", "x", "--kind", "bogus"], "fact"),
            (vec!["remember", "x", "--intensity", "high"], "takes a number"),
            (vec!["remember", "x", "--kind"], "missing argument"),
            (vec!["remember", "x", "--triple", "y"], "group of fields"),
            (vec!["remember", "x", "--entity-kinds", "novalue"], "key=value"),
            (vec!["remember", "x", "--valid-from", "yesterday"], "valid-from"),
        ] {
            let e = parse(Some(op), 1, &args(&a)).unwrap_err();
            assert!(e.0.contains(needle), "{a:?}: {}", e.0);
        }
        let list = by_cli("list").unwrap();
        assert!(parse(Some(list), 1, &args(&["list", "--around.ref", "m-1"])).is_ok());
        let check = by_cli("check").unwrap();
        let e = parse(Some(check), 1, &args(&["check", "--proposed.subject", "x"])).unwrap_err();
        assert!(e.0.contains("--input-json"), "{}", e.0);
    }

    #[test]
    fn globals_do_not_leak_into_the_input() {
        let op = by_cli("recall").unwrap();
        let p = parse(
            Some(op),
            1,
            &args(&[
                "--agent",
                "backend",
                "recall",
                "deploy steps",
                "--format",
                "json",
                "--dry-run",
                "--deadline-ms",
                "500",
                "--max-tokens",
                "200",
                "--act-as",
                "agent",
            ]),
        )
        .unwrap();
        assert_eq!(p.globals.agent.as_deref(), Some("backend"));
        assert!(p.globals.json && p.globals.dry_run);
        assert_eq!(p.globals.deadline_ms, Some(500));
        assert_eq!(p.globals.act_as, Some(v1::ActAs::Agent as i32));
        let i: v1::RecallInput = input(&p);
        assert_eq!((i.query.as_deref(), i.max_tokens), (Some("deploy steps"), Some(200)));
    }

    #[test]
    fn the_request_envelope_decodes_as_the_typed_request() {
        let op = by_cli("remember").unwrap();
        let p = parse(Some(op), 1, &args(&["remember", "text text text"])).unwrap();
        let bytes = encode_request(
            &MetaParts {
                thread: Default::default(),
                agent: "agt_a",
                render: v1::Render::Text,
                idempotency_key: Some("01JE8S5Q7W9X2Y4Z6A8B0C1D3E"),
                session: Some("s1"),
                parent_session: None,
                subagent: None,
                model: None,
                trajectory: None,
                workspace: None,
                dry_run: false,
                deadline_ms: None,
                act_as: None,
                content_trust: None,
            },
            &p.input,
        );
        let req = v1::RememberRequest::decode(bytes.as_slice()).unwrap();
        let meta = req.meta.unwrap();
        assert_eq!(meta.agent, "agt_a");
        assert_eq!(meta.render, Some(v1::Render::Text as i32));
        assert_eq!(meta.session.unwrap().id, "s1");
        assert_eq!(req.input.unwrap().text, "text text text");
        let j = json_request(
            &MetaParts {
                thread: Default::default(),
                agent: "agt_a",
                render: v1::Render::Json,
                idempotency_key: Some("k"),
                session: Some("s1"),
                parent_session: Some("p"),
                subagent: None,
                model: None,
                trajectory: None,
                workspace: None,
                dry_run: true,
                deadline_ms: Some(5),
                act_as: Some(2),
                content_trust: Some(2),
            },
            r#"{"text":"x"}"#,
        );
        assert_eq!(
            j,
            r#"{"meta":{"agent":"agt_a","render":"json","idempotency_key":"k","session":{"id":"s1","parent":"p"},"dry_run":true,"deadline_ms":5,"act_as":"agent","content_trust":"system"},"input":{"text":"x"}}"#
        );
    }
}
