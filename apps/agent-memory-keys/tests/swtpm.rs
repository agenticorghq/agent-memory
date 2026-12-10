//! AC-11's TPM part (P2 C8) against `swtpm`: a key created through the helper signs for the light
//! CLI's `Signer`, never leaves the TPM (`Duplicate` is refused), and its blob fails to load on
//! another TPM; the file keeps the keystore's checks. Needs the `tpm` feature and `swtpm` on the
//! PATH; without them it says why and passes.
#![cfg(feature = "tpm")]
#![forbid(unsafe_code)]

use std::net::TcpStream;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use agent_memory_platform::signer::{self, Signer};

struct Swtpm {
    child: Child,
    port: u16,
    _dir: PathBuf,
}

impl Drop for Swtpm {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = std::fs::remove_dir_all(&self._dir);
    }
}

fn free_port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port()
}

fn swtpm(name: &str) -> Option<Swtpm> {
    let dir = std::env::temp_dir().join(format!("am-swtpm-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).ok()?;
    // The swtpm TCTI finds the control channel at the next port.
    let (port, ctrl) = loop {
        let p = free_port();
        if p < u16::MAX && std::net::TcpListener::bind(("127.0.0.1", p + 1)).is_ok() {
            break (p, p + 1);
        }
    };
    let child = Command::new("swtpm")
        .args(["socket", "--tpm2", "--flags", "not-need-init,startup-clear"])
        .arg("--tpmstate")
        .arg(format!("dir={}", dir.display()))
        .args(["--server", &format!("type=tcp,port={port},bindaddr=127.0.0.1")])
        .args(["--ctrl", &format!("type=tcp,port={ctrl},bindaddr=127.0.0.1")])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let t = Instant::now();
    while TcpStream::connect(("127.0.0.1", port)).is_err() {
        if t.elapsed() > Duration::from_secs(10) {
            return None;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    Some(Swtpm { child, port, _dir: dir })
}

fn helper() -> &'static str {
    env!("CARGO_BIN_EXE_agent-memory-keys")
}

fn run(tpm: &Swtpm, args: &[&str]) -> std::process::Output {
    Command::new(helper())
        .args(args)
        .env("AGENT_MEMORY_TPM_TCTI", format!("swtpm:host=127.0.0.1,port={}", tpm.port))
        .output()
        .unwrap()
}

fn tcti(tpm: &Swtpm) {
    // One test function per process: the platform's helper lookup reads these.
    std::env::set_var("AGENT_MEMORY_KEYS", helper());
    std::env::set_var("AGENT_MEMORY_TPM_TCTI", format!("swtpm:host=127.0.0.1,port={}", tpm.port));
}

#[test]
fn a_tpm_key_signs_for_the_cli_and_never_leaves_its_tpm() {
    if Command::new("swtpm").arg("--version").output().is_err() {
        eprintln!("swtpm is not installed: skipped");
        return;
    }
    let Some(a) = swtpm("a") else {
        eprintln!("swtpm did not start: skipped");
        return;
    };
    tcti(&a);
    // The listener is up before the TPM serves its first client: probe until it answers.
    let t = Instant::now();
    while !signer::tpm_available() {
        if t.elapsed() > Duration::from_secs(10) {
            let out = run(&a, &["probe"]);
            panic!("probe: {} {}", out.status, String::from_utf8_lossy(&out.stderr));
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let dir = std::env::temp_dir().join(format!("am-tpmkeys-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let path = dir.join("srv").join("agt.key");
    let point = signer::create_tpm(&path).unwrap();
    assert_eq!(point.len(), 65);
    assert_eq!(agent_memory_platform::fs::mode_of(&path).unwrap(), 0o600);
    assert_eq!(agent_memory_platform::fs::mode_of(path.parent().unwrap()).unwrap(), 0o700);
    assert!(matches!(
        signer::create_tpm(&path),
        Err(agent_memory_platform::keystore::KeyError::Exists)
    ));

    // The CLI's signer: the helper signs, the signature verifies against the stored point.
    let key = signer::load(&path).unwrap();
    assert!(matches!(key, Signer::Tpm(_)) && key.hardware());
    assert_eq!(key.public_point(), point);
    let mut times = Vec::new();
    for i in 0..30u32 {
        let msg = format!("enrollment proof {i}");
        let t = Instant::now();
        let sig = key.sign(msg.as_bytes()).unwrap();
        times.push(t.elapsed());
        assert!(
            ring::signature::UnparsedPublicKey::new(&ring::signature::ECDSA_P256_SHA256_FIXED, &point)
                .verify(msg.as_bytes(), &sig)
                .is_ok()
        );
    }
    times.sort();
    eprintln!(
        "fresh-process sign through the helper on swtpm: p50 {:?}, p95 {:?}",
        times[times.len() / 2],
        times[times.len() * 95 / 100]
    );

    // Not exportable: the TPM refuses Duplicate.
    let out = run(&a, &["duplicate", path.to_str().unwrap()]);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stdout));
    let said = String::from_utf8_lossy(&out.stdout);
    assert!(said.starts_with("refused") && said.contains("fixedTPM and fixedParent"), "{said}");

    // Another TPM cannot load the blob (its owner seed derives another parent).
    let b = swtpm("b").expect("a second swtpm");
    let t = Instant::now();
    while !run(&b, &["probe"]).status.success() {
        assert!(t.elapsed() < Duration::from_secs(10), "the second swtpm never answered");
        std::thread::sleep(Duration::from_millis(50));
    }
    let out = run(&b, &["sign", path.to_str().unwrap()]);
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(!out.status.success(), "the blob loaded on another TPM");
    assert!(!err.contains("connect"), "failed for another reason: {err}");
    // The first TPM still signs (nothing leaked into it by the failures above).
    assert!(run(&a, &["probe"]).status.success());

    // A damaged blob is refused before the TPM sees it.
    let mut bytes = std::fs::read(&path).unwrap();
    let n = bytes.len();
    bytes[n / 2] ^= 1;
    let bad = dir.join("srv").join("bad.key");
    std::fs::write(&bad, &bytes).unwrap();
    std::fs::set_permissions(&bad, std::os::unix::fs::PermissionsExt::from_mode(0o600)).unwrap();
    assert!(signer::load(&bad).is_err());
    let out = run(&a, &["public", bad.to_str().unwrap()]);
    assert!(!out.status.success());
    let _ = std::fs::remove_dir_all(&dir);
}
