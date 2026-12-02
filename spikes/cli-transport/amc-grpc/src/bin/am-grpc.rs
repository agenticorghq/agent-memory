//! V3: the light CLI as a tonic gRPC client (tokio current_thread) over TLS 1.3 (rustls, ring),
//! pinned server certificate, ALPN h2. gRPC responses carry typed data, not the frame's
//! server-rendered bytes, so this client renders text (and a minimal JSON) itself.
use amc::{cli, config::Config, pb, tls_rustls};
use amc_grpc::pb::agent_memory_client::AgentMemoryClient;
use hyper_util::rt::TokioIo;
use prost::Message;
use std::sync::{Arc, Mutex};
use std::time::Instant;
use tokio::net::TcpStream;
use tonic::transport::{Endpoint, Uri};

fn main() {
    let mut t = cli::Trace::start();
    let cmd = cli::parse();
    let conf = Config::load();
    let addr = conf.addr("127.0.0.1:7444");
    let name = conf.server_name().to_string();
    let pin = conf
        .pin()
        .unwrap_or_else(|| cli::die("agent-memory.json", "cert_sha256 missing or not 64 hex digits"));
    let tls = tokio_rustls::TlsConnector::from(Arc::new(tls_rustls::client_config(pin, Some(b"h2"))));
    t.mark("args");
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_io()
        .build()
        .unwrap_or_else(|e| cli::die("runtime", e));
    t.mark("runtime");
    // Times of TCP connect and TLS handshake, recorded inside the connector.
    let stamps: Arc<Mutex<Vec<Instant>>> = Arc::default();
    let st = stamps.clone();
    let out = rt.block_on(async move {
        let connector = tower::service_fn(move |_: Uri| {
            let (tls, addr, name, st) = (tls.clone(), addr.clone(), name.clone(), st.clone());
            async move {
                let tcp = TcpStream::connect(&addr).await?;
                tcp.set_nodelay(true)?;
                st.lock().unwrap().push(Instant::now());
                let name = tokio_rustls::rustls::pki_types::ServerName::try_from(name).map_err(std::io::Error::other)?;
                let s = tls.connect(name, tcp).await?;
                st.lock().unwrap().push(Instant::now());
                Ok::<_, std::io::Error>(TokioIo::new(s))
            }
        });
        let channel = Endpoint::from_static("http://agent-memoryd")
            .connect_with_connector(connector)
            .await?;
        let mut client = AgentMemoryClient::new(channel);
        let render = Some(if cmd.json { pb::Render::Json } else { pb::Render::Text } as i32);
        let meta = Some(pb::RequestMeta {
            render,
            agent: cli::agent(),
            ..Default::default()
        });
        Ok::<_, Box<dyn std::error::Error>>(match cmd.op {
            cli::Op::Remember => {
                let input = Some(pb::RememberInput {
                    text: cmd.text.clone(),
                    ..Default::default()
                });
                render_remember(&client.remember(pb::RememberRequest { meta, input }).await?.into_inner(), cmd.json)
            }
            cli::Op::Recall => {
                let input = Some(pb::RecallInput {
                    query: Some(cmd.text.clone()),
                    ..Default::default()
                });
                render_recall(&client.recall(pb::RecallRequest { meta, input }).await?.into_inner(), cmd.json)
            }
        })
    });
    let (text, code) = out.unwrap_or_else(|e| cli::die("grpc", e));
    let rr_end = Instant::now();
    for (i, s) in stamps.lock().unwrap().iter().enumerate() {
        t.mark_at(if i == 0 { "connect" } else { "handshake" }, *s);
    }
    t.mark_at("rr", rr_end);
    cli::print_bytes(text.as_bytes());
    t.mark("print");
    t.done();
    std::process::exit(code)
}

fn render_remember(r: &pb::RememberResponse, json: bool) -> (String, i32) {
    if let Some(e) = &r.error {
        return (format!("error: {}\n", e.message), 1);
    }
    let w = r.data.as_ref().and_then(|d| d.written.first()).cloned().unwrap_or_default();
    let stage = pb::Stage::try_from(w.stage)
        .map(|s| s.as_str_name().trim_start_matches("STAGE_").to_ascii_lowercase())
        .unwrap_or_default();
    let status = pb::Status::try_from(w.status)
        .map(|s| s.as_str_name().trim_start_matches("STATUS_").to_ascii_lowercase())
        .unwrap_or_default();
    if json {
        // A real client needs the generated AMP-JSON encoder here (interfaces §3.3).
        (format!("{{\"ok\":true,\"data\":{{\"written\":[{{\"ref\":\"{}\",\"stage\":\"{stage}\",\"status\":\"{status}\"}}],\"superseded\":[]}},\"error\":null}}\n", w.r#ref), 0)
    } else {
        (format!("remembered {} ({stage}, {status})\n", w.r#ref), 0)
    }
}

fn render_recall(r: &pb::RecallResponse, json: bool) -> (String, i32) {
    if let Some(e) = &r.error {
        return (format!("error: {}\n", e.message), 1);
    }
    let text = r.data.as_ref().map(|d| d.text.as_str()).unwrap_or("");
    if json {
        let esc = text.replace('\\', "\\\\").replace('"', "\\\"").replace('\n', "\\n");
        (
            format!(
                "{{\"ok\":true,\"data\":{{\"text\":\"{esc}\",\"memories\":[],\"conflicts\":[]}},\"error\":null,\"bytes\":{}}}\n",
                r.encoded_len()
            ),
            0,
        )
    } else {
        (text.to_string(), 0)
    }
}
