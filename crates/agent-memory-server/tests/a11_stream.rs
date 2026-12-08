//! A11: the streaming `AgentExport` call: events in chunks, `last` on the final one, a caller that
//! goes away stops it (`cancelled`), a plain call is refused, `since` is not built, and only an
//! admin may export.
#![forbid(unsafe_code)]

mod support;

use agent_memory_proto::v1::{AgentExportInput, ErrorCode, ExportChunk, RequestMeta};
use agent_memory_server::gateway::{ConnInfo, Credential, Payload};
use agent_memory_server::BackendChoice;
use prost::Message;
use support::*;

#[test]
fn the_export_streams_in_chunks_and_a_cancel_stops_it() {
    let w = World::start(Opts {
        backend: BackendChoice::Sqlite,
        tls: false,
        ..Opts::default()
    });
    w.init_agent("coder");
    // Twelve memories of about 60 KB each: the stream is several chunks of 256 KiB.
    let big = "word ".repeat(12_000);
    for i in 0..12 {
        assert_eq!(w.cli(&["remember", &format!("{big} {i}")]).code, 0);
    }
    let id = agent_memory_cli::identity::find_all(&w.repo).remove(0).1.unwrap().agent_id;
    let gw = &w.running().gateway;
    let admin = Credential::Trusted(agent_memory_core::Caller::admin("adm_test"));
    let req = request(
        RequestMeta::default(),
        &AgentExportInput {
            agent_id: id.clone(),
            episodes: true,
            vectors: false,
            since: None,
            events: false,
        },
    );
    let mut chunks = Vec::new();
    let reply = gw.call_stream(
        &ConnInfo::in_process(),
        &admin,
        &method("AgentExport"),
        Payload::Binary(&req),
        &mut |item| {
            chunks.push(ExportChunk::decode(item.as_slice()).unwrap());
            true
        },
    );
    assert!(reply.ok(), "{:?}", reply.raw().error);
    assert!(chunks.len() >= 3, "{} chunks", chunks.len());
    assert!(
        chunks.iter().rev().skip(1).all(|c| !c.last) && chunks.last().unwrap().last,
        "only the last says last"
    );
    let bytes: Vec<u8> = chunks.iter().flat_map(|c| c.data.clone()).collect();
    assert!(bytes.starts_with(b"{\"type\":\"header\"") && String::from_utf8_lossy(&bytes).contains("\"type\":\"footer\""));
    // A caller that goes away after the first chunk stops the export with `cancelled`.
    let mut n = 0;
    let reply = gw.call_stream(
        &ConnInfo::in_process(),
        &admin,
        &method("AgentExport"),
        Payload::Binary(&req),
        &mut |_| {
            n += 1;
            false
        },
    );
    assert_eq!(reply.code, Some(ErrorCode::Cancelled), "{:?}", reply.raw().error);
    assert_eq!(n, 1, "no chunk after the refusal");
    // Called as a plain call it says it streams; `since` (incremental) is not built.
    let plain = gw.call(&ConnInfo::in_process(), &admin, &method("AgentExport"), Payload::Binary(&req));
    assert_eq!(plain.code, Some(ErrorCode::Unsupported));
    let out = w.cli(&["agent", "export", &id, "--since", "5"]);
    assert_eq!(out.code, 1, "{}", out.all());
    assert!(out.err.contains("unsupported"), "{}", out.err);
    // Without a credential: unauthenticated.
    let denied = gw.call(
        &ConnInfo::in_process(),
        &Credential::Anonymous,
        &method("AgentExport"),
        Payload::Binary(&req),
    );
    assert_eq!(denied.code, Some(ErrorCode::Unauthenticated), "{:?}", denied.raw().error);
}
