//! The `agentmemoryd` command line: `init`, `serve`, `schema` (apps/agent-memoryd is a 20-line
//! `main`). Exit codes as the light CLI's: 0 ok, 1 failed or refused, 2 unusable command line.

use std::ffi::OsString;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::time::Duration;

use lexopt::prelude::*;

use crate::init::{self, InitOptions};
use crate::layout::{default_data_root, Layout, Settings};
use crate::runtime::{self, BackendChoice, ServeConfig};

const HELP: &str = "\
agent-memoryd - the agent-memory server
  init     create the data root, the server id, the TLS keys and the settings
  serve    run the server in the foreground (SIGTERM or Ctrl-C stops it)
  schema   print the JSON Schemas of the operations: schema [<op>|all]
  setup    install the capture hooks of a harness: setup --harness claude-code|codex (setup --help)
  <op>     any other operation word (remember, recall, agent list, ...): forwarded to the running server
           as the owner admin key (--agent <id> to act for an agent); exit 1 when no server runs
  dogfood  report [--log <file>] [--since <dur|rfc3339>] [--days <n>] [--json]: the dogfood scoreboard; replay --transcripts <dir>: score real
           Claude Code conversations offline (dogfood --help)
  admin    with the server stopped: admin key add --kind owner|service (direct access to the data root is admin)
  mcp-key  manage revocable long-lived per-agent MCP API keys: mcp-key create|list|revoke (mcp-key --help)
Options (init, serve):
  --data-root <dir>          default $AGENT_MEMORY_DATA_ROOT or ~/.local/share/agent-memory
init:
  --listen <host:port>       TLS listener, default 127.0.0.1:7720
  --socket <path>            Unix socket, default $XDG_RUNTIME_DIR/agent-memory/agent-memoryd.sock
  --service-admin <path>     also create a service admin key for a host, written to <path> (0600)
admin key add:
  --kind owner|service       --name <label>   --config-dir <dir>   --out <file> (required for service)
serve:
  --backend <sqlite|memory>  default sqlite
  --listen <host:port|off>   --socket <path|off>   override the settings
  --mcp-http-listen <h:p>    enable standalone Streamable HTTP MCP (/mcp) on host:port (HTTPS by default)
  --mcp-http-no-tls          serve plaintext HTTP on loopback only (127.0.0.1/::1 behind Caddy/Tailscale)
  --inspect-http-listen <h:p>  enable the memory inspector (API and page) on host:port (HTTPS by default);
                             open it with: agent-memoryd ui login
  --inspect-http-no-tls      plaintext HTTP for the inspector, on loopback only
  --inspect-http-static <dir>  the built page to serve (apps/memory-ui/dist)
  --model-dir <dir>          the embedding model (build feature embed)
  --max-connections <n>      live connections over both listeners (default 1024; 0: no cap)
  --max-connections-per-ip <n>  live TLS connections per peer IP (default 64; 0: no cap)
  --config <file>            the configuration file (default $AGENT_MEMORY_CONFIG or <config dir>/config.toml)
  --download <auto|manual>   fetch a missing embedding model at start (auto, default) or never
                             touch the network (manual; install with `model install --from`)
";

fn usage(msg: &str) -> i32 {
    eprintln!("agentmemoryd: {msg}\ntry: agentmemoryd --help");
    2
}

/// Runs the command line; returns the process exit code.
pub fn run(args: Vec<OsString>) -> i32 {
    let all = args.clone();
    let mut parser = lexopt::Parser::from_args(args);
    let cmd = match parser.next() {
        Ok(Some(Value(v))) => v.to_string_lossy().into_owned(),
        Ok(Some(Long("help") | Short('h'))) | Ok(None) => {
            print!("{HELP}");
            return 0;
        }
        Ok(Some(Long("version"))) => {
            println!("agent-memoryd {}", env!("CARGO_PKG_VERSION"));
            return 0;
        }
        Ok(Some(other)) => return usage(&format!("unexpected {other:?}")),
        Err(e) => return usage(&e.to_string()),
    };
    match cmd.as_str() {
        "init" => init_cmd(parser),
        "serve" => serve_cmd(parser),
        "schema" => schema_cmd(parser),
        "admin" => admin_cmd(parser),
        "mcp-key" => crate::mcp_http::keys::cli(parser),
        "setup" => crate::setup::cli(parser),
        "dogfood" => crate::dogfood::cli::run(parser),
        "help" => {
            print!("{HELP}");
            0
        }
        _ => forward_cmd(all),
    }
}

/// `agentmemoryd <op> ...`: not one of the daemon's own commands, so an operation for the running
/// server (server and CLI §2, §6.2), sent over the Unix socket as the owner admin key `init`
/// created, and printed as the light CLI prints it. Nothing is started and nothing is spooled.
fn forward_cmd(args: Vec<OsString>) -> i32 {
    let args: Vec<String> = args.iter().map(|a| a.to_string_lossy().into_owned()).collect();
    let mut env = agent_memory_cli::Env::from_process();
    crate::oneshot::point_at_server(&mut env, &default_data_root());
    let (mut out, mut err, mut input) = (std::io::stdout(), std::io::stderr(), std::io::stdin());
    let mut io = agent_memory_cli::Io {
        out: &mut out,
        err: &mut err,
        input: &mut input,
    };
    crate::oneshot::forward(&env, args, &mut io)
}

fn parse_addr(s: &str) -> Result<SocketAddr, String> {
    s.parse().map_err(|_| format!("{s:?} is not host:port (an address and a port)"))
}

fn init_cmd(mut p: lexopt::Parser) -> i32 {
    let mut root = default_data_root();
    let mut settings = Settings::default();
    let mut service_admin: Option<PathBuf> = None;
    loop {
        let arg = match p.next() {
            Ok(Some(a)) => a,
            Ok(None) => break,
            Err(e) => return usage(&e.to_string()),
        };
        let r: Result<(), String> = match arg {
            Long("data-root") => p.value().map(|v| root = v.into()).map_err(|e| e.to_string()),
            Long("listen") => p.value().map_err(|e| e.to_string()).and_then(|v| {
                let v = v.to_string_lossy().into_owned();
                parse_addr(&v).map(|_| settings.tls_listen = v)
            }),
            Long("socket") => p
                .value()
                .map(|v| settings.socket = Some(v.to_string_lossy().into_owned()))
                .map_err(|e| e.to_string()),
            Long("service-admin") => p.value().map(|v| service_admin = Some(PathBuf::from(v))).map_err(|e| e.to_string()),
            Long("help") | Short('h') => {
                print!("{HELP}");
                return 0;
            }
            other => Err(format!("unexpected {other:?}")),
        };
        if let Err(e) = r {
            return usage(&e);
        }
    }
    let mut opts = InitOptions::new(Layout::new(root), settings);
    opts.service_admin = service_admin;
    match init::run(opts) {
        Ok(r) => {
            println!("initialized {}", r.root.display());
            println!("server  {}", r.server_id);
            for pin in &r.pins {
                println!("pin     {pin}");
            }
            println!("socket  {}", r.socket.display());
            println!("tls     tls://{}", r.tls_listen);
            if let Some((id, path)) = &r.admin {
                println!("admin   {id} (key file {})", path.display());
            }
            if let Some((id, path)) = &r.service {
                println!("service {id} (key file {})", path.display());
            }
            for n in &r.notes {
                println!("note    {n}");
            }
            println!("next    agentmemoryd serve");
            0
        }
        Err(e) => {
            eprintln!("agentmemoryd: init: {e}");
            1
        }
    }
}

fn serve_cmd(mut p: lexopt::Parser) -> i32 {
    let mut root = default_data_root();
    let mut cfg_backend = BackendChoice::Sqlite;
    let mut unix: Option<Option<PathBuf>> = None;
    let mut tls: Option<Option<SocketAddr>> = None;
    let mut mcp_http_listen: Option<SocketAddr> = None;
    let mut mcp_http_no_tls = false;
    let mut inspect_listen: Option<SocketAddr> = None;
    let mut inspect_no_tls = false;
    let mut inspect_static: Option<PathBuf> = None;
    let mut model: Option<PathBuf> = None;
    let mut max_conns: Option<usize> = None;
    let mut max_per_ip: Option<usize> = None;
    let mut download: Option<crate::model::DownloadMode> = None;
    let mut config_path: Option<PathBuf> = None;
    let mut root_flag = false;
    let mut backend_flag = false;
    loop {
        let arg = match p.next() {
            Ok(Some(a)) => a,
            Ok(None) => break,
            Err(e) => return usage(&e.to_string()),
        };
        let r: Result<(), String> = match arg {
            Long("data-root") => p
                .value()
                .map(|v| {
                    root = v.into();
                    root_flag = true;
                })
                .map_err(|e| e.to_string()),
            Long("config") => p.value().map(|v| config_path = Some(v.into())).map_err(|e| e.to_string()),
            Long("backend") => p
                .value()
                .map_err(|e| e.to_string())
                .and_then(|v| match v.to_string_lossy().as_ref() {
                    "sqlite" => {
                        cfg_backend = BackendChoice::Sqlite;
                        backend_flag = true;
                        Ok(())
                    }
                    "memory" => {
                        cfg_backend = BackendChoice::Memory;
                        backend_flag = true;
                        Ok(())
                    }
                    other => Err(format!("--backend takes sqlite or memory, not {other:?}")),
                }),
            Long("socket") => p.value().map_err(|e| e.to_string()).map(|v| {
                let v = v.to_string_lossy().into_owned();
                unix = Some((v != "off").then(|| PathBuf::from(v)));
            }),
            Long("listen") => p.value().map_err(|e| e.to_string()).and_then(|v| {
                let v = v.to_string_lossy().into_owned();
                if v == "off" {
                    tls = Some(None);
                    Ok(())
                } else {
                    parse_addr(&v).map(|a| tls = Some(Some(a)))
                }
            }),
            Long("mcp-http-listen") => p.value().map_err(|e| e.to_string()).and_then(|v| {
                let v = v.to_string_lossy().into_owned();
                parse_addr(&v).map(|a| mcp_http_listen = Some(a))
            }),
            Long("mcp-http-no-tls") => {
                mcp_http_no_tls = true;
                Ok(())
            }
            Long("inspect-http-listen") => p
                .value()
                .map_err(|e| e.to_string())
                .and_then(|v| parse_addr(&v.to_string_lossy()).map(|a| inspect_listen = Some(a))),
            Long("inspect-http-no-tls") => {
                inspect_no_tls = true;
                Ok(())
            }
            Long("inspect-http-static") => p.value().map(|v| inspect_static = Some(v.into())).map_err(|e| e.to_string()),
            Long("download") => p.value().map_err(|e| e.to_string()).and_then(|v| {
                let v = v.to_string_lossy().into_owned();
                crate::model::DownloadMode::parse(&v)
                    .map(|m| download = Some(m))
                    .ok_or_else(|| "--download takes auto or manual".to_string())
            }),
            Long("model-dir") => p.value().map(|v| model = Some(v.into())).map_err(|e| e.to_string()),
            Long("max-connections") => count_flag(&mut p).map(|n| max_conns = Some(n)),
            Long("max-connections-per-ip") => count_flag(&mut p).map(|n| max_per_ip = Some(n)),
            Long("help") | Short('h') => {
                print!("{HELP}");
                return 0;
            }
            other => Err(format!("unexpected {other:?}")),
        };
        if let Err(e) = r {
            return usage(&e);
        }
    }
    // Flag > environment variable > configuration file > default (architecture §12).
    let file = match crate::config_file::FileConfig::load_for_serve(config_path.as_deref(), &root) {
        Ok(f) => f,
        Err(e) => return usage(&e),
    };
    let loaded_config = file.path.clone();
    for w in &file.warnings {
        eprintln!("agent-memoryd: config warning: {w}");
    }
    if !root_flag && std::env::var_os("AGENT_MEMORY_DATA_ROOT").is_none_or(|v| v.is_empty()) {
        if let Some(r) = file.data_root() {
            root = r;
        }
    }
    if !backend_flag && file.str("server.backend") == Some("postgres") {
        return usage("server.backend = \"postgres\": this build has no postgres backend");
    }
    let mut cfg = ServeConfig::new(Layout::new(root));
    file.apply_limits(&mut cfg.limits);
    if let Some(n) = max_conns {
        cfg.limits.max_connections = n;
    }
    if let Some(n) = max_per_ip {
        cfg.limits.max_connections_per_ip = n;
    }
    cfg.backend = cfg_backend;
    cfg.unix_socket = unix;
    cfg.tls_listen = tls;
    if let Some(addr) = mcp_http_listen {
        let mut mcfg = match crate::mcp_http::McpHttpConfig::from_file(&file) {
            Ok(Some(existing)) => existing,
            Ok(None) => crate::mcp_http::McpHttpConfig {
                listen: addr,
                tls: true,
                tls_cert: None,
                tls_key: None,
                allowed_origins: Vec::new(),
                public_url: None,
                oauth_issuer: None,
                max_connections: 128,
            },
            Err(e) => return usage(&e),
        };
        mcfg.listen = addr;
        if mcp_http_no_tls {
            mcfg.tls = false;
        }
        if let Err(e) = mcfg.validate() {
            return usage(&e);
        }
        cfg.mcp_http = Some(mcfg);
    } else if mcp_http_no_tls {
        return usage("--mcp-http-no-tls requires --mcp-http-listen");
    }
    if let Some(addr) = inspect_listen {
        let mut icfg = match crate::inspect_http::InspectHttpConfig::from_file(&file) {
            Ok(Some(existing)) => existing,
            Ok(None) => crate::inspect_http::InspectHttpConfig {
                http: crate::http::HttpConfig::new(addr),
                static_dir: file.path("inspect_http.static_dir"),
                public_url: file.str("inspect_http.public_url").map(str::to_string),
            },
            Err(e) => return usage(&e),
        };
        icfg.http.listen = addr;
        icfg.http.tls &= !inspect_no_tls;
        icfg.static_dir = inspect_static.or(icfg.static_dir);
        if let Err(e) = icfg.http.validate(crate::inspect_http::TABLE) {
            return usage(&e);
        }
        cfg.inspect_http = Some(icfg);
    } else if inspect_no_tls || inspect_static.is_some() {
        return usage("--inspect-http-no-tls and --inspect-http-static require --inspect-http-listen");
    }
    cfg.model_dir = model;
    #[cfg(feature = "embed")]
    let models_file = file.clone();
    cfg.file = file;
    #[cfg(feature = "embed")]
    if cfg.model_dir.is_none() {
        // A build with the embedder manages the model: download on demand unless `--download
        // manual` (server and CLI §9.3).
        match crate::model::ModelsConfig::from_env_and_file(&models_file) {
            Ok(mut mc) => {
                if let Some(d) = download {
                    mc.download = d;
                }
                cfg.models = Some(mc);
            }
            Err(e) => return usage(&e),
        }
    }
    #[cfg(not(feature = "embed"))]
    let _ = download;
    let verify_on_read = cfg.file.bool("recall.verify_on_read").unwrap_or_else(|| {
        std::env::var("AGENT_MEMORY_VERIFY_ON_READ")
            .map(|raw| !matches!(raw.trim().to_ascii_lowercase().as_str(), "0" | "false" | "off" | "no"))
            .unwrap_or(true)
    });
    let curator_mode = cfg.file.str("curator.mode").unwrap_or("auto").to_string();
    let rerank_cfg = cfg.file.str("recall.rerank").unwrap_or("auto").to_string();
    #[cfg(feature = "embed")]
    let embed_unload_min = cfg.models.as_ref().map_or(0, |m| m.unload_after.as_secs() / 60);
    #[cfg(not(feature = "embed"))]
    let embed_unload_min = 0u64;
    if let Err(e) = agent_memory_platform::install_termination_handlers() {
        eprintln!("agentmemoryd: cannot install signal handlers: {e}");
        return 1;
    }
    let running = match runtime::start(cfg) {
        Ok(r) => r,
        Err(e) => {
            eprintln!("agentmemoryd: {e}");
            return 1;
        }
    };
    eprintln!("agent-memoryd serving: {}", running.listening().join(" "));
    match &loaded_config {
        Some(p) => eprintln!("agent-memoryd: config {}", p.display()),
        None => eprintln!("agent-memoryd: config defaults (no config.toml found)"),
    }
    #[cfg(feature = "embed")]
    let simd_lanes = agent_memory_embed::simd_f32_lanes();
    #[cfg(not(feature = "embed"))]
    let simd_lanes = 0usize;
    eprintln!(
        "agent-memoryd: runtime simd_lanes={simd_lanes} embed_unload={embed_unload_min}m verify_on_read={verify_on_read} curator={curator_mode} rerank={rerank_cfg}"
    );
    while agent_memory_platform::termination_requests() == 0 {
        std::thread::sleep(Duration::from_millis(50));
    }
    eprintln!("agent-memoryd: shutting down");
    // A second signal exits at once; committed transactions are durable.
    std::thread::spawn(|| {
        while agent_memory_platform::termination_requests() < 2 {
            std::thread::sleep(Duration::from_millis(20));
        }
        std::process::exit(0);
    });
    running.shutdown();
    0
}

fn schema_cmd(mut p: lexopt::Parser) -> i32 {
    let mut op = String::from("all");
    while let Ok(Some(arg)) = p.next() {
        match arg {
            Value(v) => op = v.to_string_lossy().into_owned(),
            Long("help") | Short('h') => {
                print!("{HELP}");
                return 0;
            }
            other => return usage(&format!("unexpected {other:?}")),
        }
    }
    let value = if op == "all" {
        agent_memory_proto::json::schema::all()
    } else if let Some(spec) = agent_memory_proto::catalogue::by_cli(&op).or_else(|| agent_memory_proto::catalogue::by_method(&op)) {
        agent_memory_proto::json::schema::operation(spec)
    } else {
        eprintln!("agentmemoryd: no operation {op:?}; try: agentmemoryd schema all");
        return 1;
    };
    println!("{}", serde_json::to_string_pretty(&value).unwrap_or_default());
    0
}

fn count_flag(p: &mut lexopt::Parser) -> Result<usize, String> {
    let v = p.value().map_err(|e| e.to_string())?;
    v.to_string_lossy()
        .parse()
        .map_err(|_| "a connection cap is a whole number".to_string())
}

/// `agentmemoryd admin key add --kind owner|service`: the one-shot recovery and the way to add a
/// key with no admin key at hand (access §6.5, AC-17). It opens `registry.db` directly, so the
/// server must be stopped.
fn admin_cmd(mut p: lexopt::Parser) -> i32 {
    use agent_memory_proto::v1::AdminKeyKind;
    let mut words: Vec<String> = Vec::new();
    let mut root = default_data_root();
    let mut kind: Option<AdminKeyKind> = None;
    let mut name: Option<String> = None;
    let mut config_dir: Option<PathBuf> = None;
    let mut out: Option<PathBuf> = None;
    loop {
        let arg = match p.next() {
            Ok(Some(a)) => a,
            Ok(None) => break,
            Err(e) => return usage(&e.to_string()),
        };
        let r: Result<(), String> = match arg {
            Value(v) => {
                words.push(v.to_string_lossy().into_owned());
                Ok(())
            }
            Long("data-root") => p.value().map(|v| root = v.into()).map_err(|e| e.to_string()),
            Long("kind") => p
                .value()
                .map_err(|e| e.to_string())
                .and_then(|v| match v.to_string_lossy().as_ref() {
                    "owner" => {
                        kind = Some(AdminKeyKind::Owner);
                        Ok(())
                    }
                    "service" => {
                        kind = Some(AdminKeyKind::Service);
                        Ok(())
                    }
                    other => Err(format!("--kind takes owner or service, not {other:?}")),
                }),
            Long("name") => p
                .value()
                .map(|v| name = Some(v.to_string_lossy().into_owned()))
                .map_err(|e| e.to_string()),
            Long("config-dir") => p.value().map(|v| config_dir = Some(v.into())).map_err(|e| e.to_string()),
            Long("out") => p.value().map(|v| out = Some(v.into())).map_err(|e| e.to_string()),
            Long("help") | Short('h') => {
                print!("{HELP}");
                return 0;
            }
            other => Err(format!("unexpected {other:?}")),
        };
        if let Err(e) = r {
            return usage(&e);
        }
    }
    if words != ["key", "add"] {
        return usage("admin takes: key add --kind owner|service");
    }
    let Some(kind) = kind else {
        return usage("admin key add needs --kind owner|service");
    };
    let layout = Layout::new(root);
    match init::add_admin_key_offline(&layout, kind, name.as_deref(), config_dir.as_deref(), out.as_deref()) {
        Ok((id, path)) => {
            println!(
                "added {} admin key {id} (key file {})",
                if kind == AdminKeyKind::Owner { "owner" } else { "service" },
                path.display()
            );
            0
        }
        Err(e) => {
            eprintln!("agentmemoryd: admin key add: {e}");
            1
        }
    }
}
