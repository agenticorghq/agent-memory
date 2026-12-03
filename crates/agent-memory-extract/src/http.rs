//! Blocking HTTPS for the live adapters: one `ureq` agent (rustls, bundled web roots, the proxy
//! of the environment), JSON in and out, retries with backoff on rate limits, server errors and
//! network failures. Nothing here ever logs or echoes a header, so a key cannot leak through it.

use std::time::Duration;

use serde_json::Value;
use ureq::tls::{Certificate, PemItem, RootCerts, TlsConfig};

use crate::Error;

/// Attempts per call and the longest wait between them.
const ATTEMPTS: u32 = 5;
const MAX_WAIT: Duration = Duration::from_secs(60);

pub struct Http {
    agent: ureq::Agent,
}

/// Extra trust anchors from the environment (`SSL_CERT_FILE`, as curl and most tools read it):
/// a TLS-inspecting proxy's CA is added to the bundled web roots, never replaces verification.
fn extra_roots() -> Vec<Certificate<'static>> {
    let Some(path) = std::env::var_os("SSL_CERT_FILE") else {
        return vec![];
    };
    let Ok(pem) = std::fs::read(path) else { return vec![] };
    ureq::tls::parse_pem(&pem)
        .filter_map(Result::ok)
        .filter_map(|i| match i {
            PemItem::Certificate(c) => Some(c),
            _ => None,
        })
        .collect()
}

impl Http {
    pub fn new(timeout: Duration) -> Self {
        let mut tls = TlsConfig::builder();
        let extra = extra_roots();
        if !extra.is_empty() {
            let mut roots = vec![];
            roots.extend(extra);
            tls = tls.root_certs(RootCerts::new_with_certs(&roots));
        }
        let config = ureq::Agent::config_builder()
            .http_status_as_error(false)
            .timeout_global(Some(timeout))
            .tls_config(tls.build())
            .build();
        Self {
            agent: ureq::Agent::new_with_config(config),
        }
    }

    /// POSTs `body` and returns the JSON answer of a 2xx status.
    pub fn post_json(&self, url: &str, headers: &[(&str, &str)], body: &Value) -> Result<Value, Error> {
        let text = body.to_string();
        let mut last = Error::new("no attempt", true);
        for attempt in 0..ATTEMPTS {
            let mut req = self.agent.post(url).header("content-type", "application/json");
            for (k, v) in headers {
                req = req.header(*k, *v);
            }
            let mut wait = Duration::from_secs(1 << attempt.min(6));
            match req.send(text.as_str()) {
                Ok(mut resp) => {
                    let status = resp.status().as_u16();
                    let retry_after = resp
                        .headers()
                        .get("retry-after")
                        .and_then(|v| v.to_str().ok())
                        .and_then(|v| v.trim().parse::<u64>().ok());
                    let body = resp.body_mut().read_to_string().unwrap_or_default();
                    if (200..300).contains(&status) {
                        return serde_json::from_str(&body).map_err(|_| Error::new("the response is not JSON", true));
                    }
                    let msg = api_message(&body);
                    let retryable = status == 429 || status >= 500 || status == 408;
                    last = Error::new(format!("HTTP {status}: {msg}"), retryable);
                    if !retryable {
                        return Err(last);
                    }
                    if let Some(s) = retry_after {
                        wait = Duration::from_secs(s);
                    }
                }
                Err(e) => last = Error::new(format!("network: {}", e.to_string().chars().take(200).collect::<String>()), true),
            }
            if attempt + 1 < ATTEMPTS {
                std::thread::sleep(wait.min(MAX_WAIT));
            }
        }
        Err(last)
    }
}

/// `error.message` of an API error body, clipped; the body is never echoed whole.
fn api_message(body: &str) -> String {
    let v: Value = serde_json::from_str(body).unwrap_or(Value::Null);
    let m = v
        .pointer("/error/message")
        .and_then(Value::as_str)
        .map(str::to_string)
        .unwrap_or_else(|| "no message".into());
    m.chars().take(300).collect()
}
