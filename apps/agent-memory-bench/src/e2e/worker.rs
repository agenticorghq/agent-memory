//! `agent-memory-bench e2e-worker --spec <file>`: what runs inside a sandbox (a network namespace
//! or a container). It starts the light CLI as a fresh process once per call, times exec to exit,
//! and prints one JSON line per call, so the clock never leaves the sandbox. Also: the TCP connect
//! time to the server (the network hop) and the exec floor of `--version`.

use std::io::Write;
use std::process::{Command, Stdio};
use std::time::Instant;

use serde_json::{json, Value};

/// `{"op": "calls"|"connect"|"floor", "cli", "env": {..}, "verb", "args": [[..], ..], "addr", "n"}`.
pub fn run(spec_path: &str) -> Result<(), String> {
    let text = std::fs::read_to_string(spec_path).map_err(|e| format!("{spec_path}: {e}"))?;
    let spec: Value = serde_json::from_str(&text).map_err(|e| e.to_string())?;
    let op = spec["op"].as_str().unwrap_or("calls");
    let out = std::io::stdout();
    let mut out = out.lock();
    match op {
        "connect" => {
            let addr = spec["addr"].as_str().ok_or("addr")?;
            for _ in 0..spec["n"].as_u64().unwrap_or(200) {
                let t = Instant::now();
                let s = std::net::TcpStream::connect(addr).map_err(|e| format!("{addr}: {e}"))?;
                let us = t.elapsed().as_micros() as u64;
                drop(s);
                writeln!(out, "{}", json!({"us": us})).ok();
            }
        }
        "floor" => {
            let cli = spec["cli"].as_str().ok_or("cli")?;
            for _ in 0..spec["n"].as_u64().unwrap_or(200) {
                let t = Instant::now();
                let st = Command::new(cli)
                    .arg("--version")
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .status()
                    .map_err(|e| e.to_string())?;
                let us = t.elapsed().as_micros() as u64;
                writeln!(out, "{}", json!({"us": us, "ok": st.success()})).ok();
            }
        }
        _ => calls(&spec, &mut out)?,
    }
    Ok(())
}

pub fn calls(spec: &Value, out: &mut impl Write) -> Result<(), String> {
    let cli = spec["cli"].as_str().ok_or("cli")?;
    let verb: Vec<&str> = spec["verb"].as_array().ok_or("verb")?.iter().filter_map(Value::as_str).collect();
    let env: Vec<(&str, &str)> = spec["env"]
        .as_object()
        .ok_or("env")?
        .iter()
        .filter_map(|(k, v)| v.as_str().map(|v| (k.as_str(), v)))
        .collect();
    let pace = std::time::Duration::from_millis(spec["pace_ms"].as_u64().unwrap_or(0));
    for args in spec["args"].as_array().ok_or("args")? {
        if !pace.is_zero() {
            std::thread::sleep(pace);
        }
        let args: Vec<&str> = args.as_array().ok_or("args")?.iter().filter_map(Value::as_str).collect();
        let mut c = Command::new(cli);
        c.env_clear().args(&verb).args(&args).args(["--format", "json"]);
        for (k, v) in &env {
            c.env(k, v);
        }
        let t = Instant::now();
        let o = c.stdin(Stdio::null()).output().map_err(|e| e.to_string())?;
        let us = t.elapsed().as_micros() as u64;
        let body: Value = serde_json::from_slice(&o.stdout).unwrap_or(Value::Null);
        let meta = &body["meta"];
        let degraded: Vec<&str> = meta["degraded"]
            .as_array()
            .map(|a| a.iter().filter_map(Value::as_str).collect())
            .unwrap_or_default();
        writeln!(
            out,
            "{}",
            json!({
                "us": us,
                "ok": o.status.success() && body["ok"].as_bool().unwrap_or(false),
                "srv_ms": meta["elapsed_ms"].as_f64().unwrap_or(-1.0),
                "late": degraded.contains(&"vector_late"),
                "no_vector": degraded.contains(&"vector_unavailable"),
                "err": if o.status.success() && body["ok"].as_bool() == Some(true) { Value::Null } else { Value::String(format!("{} {}", body["error"], String::from_utf8_lossy(&o.stderr)).chars().take(200).collect()) },
            })
        )
        .ok();
    }
    Ok(())
}
