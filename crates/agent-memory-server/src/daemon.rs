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
Options (init, serve):
  --data-root <dir>          default $AGENT_MEMORY_DATA_ROOT or ~/.local/share/agent-memory
init:
  --listen <host:port>       TLS listener, default 127.0.0.1:7720
  --socket <path>            Unix socket, default $XDG_RUNTIME_DIR/agent-memory/agent-memoryd.sock
  --single-user <true|false> automatic enrollment over the Unix socket, default true
serve:
  --backend <sqlite|memory>  default sqlite
  --listen <host:port|off>   --socket <path|off>   override the settings
  --model-dir <dir>          the embedding model (build feature embed)
  --download <auto|manual>   fetch a missing embedding model at start (auto, default) or never
                             touch the network (manual; install with `model install --from`)
";

fn usage(msg: &str) -> i32 {
    eprintln!("agentmemoryd: {msg}\ntry: agentmemoryd --help");
    2
}

/// Runs the command line; returns the process exit code.
pub fn run(args: Vec<OsString>) -> i32 {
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
        "help" => {
            print!("{HELP}");
            0
        }
        other => usage(&format!("unknown command {other:?}")),
    }
}

fn parse_addr(s: &str) -> Result<SocketAddr, String> {
    s.parse().map_err(|_| format!("{s:?} is not host:port (an address and a port)"))
}

fn init_cmd(mut p: lexopt::Parser) -> i32 {
    let mut root = default_data_root();
    let mut settings = Settings::default();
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
            Long("single-user") => p
                .value()
                .map_err(|e| e.to_string())
                .and_then(|v| match v.to_string_lossy().as_ref() {
                    "true" => {
                        settings.single_user = true;
                        Ok(())
                    }
                    "false" => {
                        settings.single_user = false;
                        Ok(())
                    }
                    other => Err(format!("--single-user takes true or false, not {other:?}")),
                }),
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
    match init::run(InitOptions {
        layout: Layout::new(root),
        settings,
        owner_admin_key: true,
        config_dir: None,
    }) {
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
    let mut model: Option<PathBuf> = None;
    let mut download: Option<crate::model::DownloadMode> = None;
    loop {
        let arg = match p.next() {
            Ok(Some(a)) => a,
            Ok(None) => break,
            Err(e) => return usage(&e.to_string()),
        };
        let r: Result<(), String> = match arg {
            Long("data-root") => p.value().map(|v| root = v.into()).map_err(|e| e.to_string()),
            Long("backend") => p
                .value()
                .map_err(|e| e.to_string())
                .and_then(|v| match v.to_string_lossy().as_ref() {
                    "sqlite" => {
                        cfg_backend = BackendChoice::Sqlite;
                        Ok(())
                    }
                    "memory" => {
                        cfg_backend = BackendChoice::Memory;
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
            Long("download") => p.value().map_err(|e| e.to_string()).and_then(|v| {
                let v = v.to_string_lossy().into_owned();
                crate::model::DownloadMode::parse(&v)
                    .map(|m| download = Some(m))
                    .ok_or_else(|| "--download takes auto or manual".to_string())
            }),
            Long("model-dir") => p.value().map(|v| model = Some(v.into())).map_err(|e| e.to_string()),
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
    let mut cfg = ServeConfig::new(Layout::new(root));
    cfg.backend = cfg_backend;
    cfg.unix_socket = unix;
    cfg.tls_listen = tls;
    cfg.model_dir = model;
    #[cfg(feature = "embed")]
    if cfg.model_dir.is_none() {
        // A build with the embedder manages the model: download on demand unless `--download
        // manual` (server and CLI §9.3).
        match crate::model::ModelsConfig::from_env() {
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
