//! `agent-memory-keys`: the key helper of the light CLI (access §6.2, P2 C8). The CLI spawns it for
//! one operation on a TPM 2.0 device key and reads one line back; it links no TPM library itself.
//!
//! ```text
//! agent-memory-keys probe              exit 0 when a TPM answers (TCTI below)
//! agent-memory-keys create <path>      create a key in the TPM, store its wrapped blob at <path>
//!                                      (never replacing a key); print the public point, hex
//! agent-memory-keys sign <path>        sign stdin (at most 64 KiB) with ECDSA P-256 / SHA-256;
//!                                      print the fixed 64-byte r ‖ s, hex
//! agent-memory-keys public <path>      print the public point, hex
//! agent-memory-keys duplicate <path>   try to export the key (`Duplicate`): exit 0 when the TPM
//!                                      refuses, 3 when it does not (the AC-11 check)
//! ```
//!
//! The TPM is `device:/dev/tpmrm0` (the kernel resource manager, never `/dev/tpm0`), or the TCTI
//! in `AGENT_MEMORY_TPM_TCTI` (for example `swtpm:host=127.0.0.1,port=2321`). Built without the
//! `tpm` feature, every command says so and exits 2.

#![forbid(unsafe_code)]

#[cfg(feature = "tpm")]
mod tpm;

/// Hex of bytes, lower case.
pub fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let code = run(&args);
    std::process::exit(code);
}

#[cfg(feature = "tpm")]
fn run(args: &[String]) -> i32 {
    match tpm::command(args) {
        Ok(code) => code,
        Err(e) => {
            eprintln!("agent-memory-keys: {e}");
            1
        }
    }
}

#[cfg(not(feature = "tpm"))]
fn run(args: &[String]) -> i32 {
    let _ = args;
    eprintln!("agent-memory-keys: built without TPM support (feature `tpm`)");
    2
}
