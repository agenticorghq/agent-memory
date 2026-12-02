# Spike S-1: light CLI transport

Date: 2026-12-02. Branch `owner-decisions-and-spikes`. Code: this folder (a standalone Cargo
workspace; `target/` is ignored). Question: how small and how fast can the light CLI
`agent-memory` be on each candidate transport, now that sandboxed or remote agents must reach the
server over the network (TCP + TLS) and trusted local use keeps a Unix socket?

## Summary

**Verdict.** The light CLI can stay small and fast with network access. Keep the **AMP frame**
and add **TCP + TLS 1.3 (rustls + ring, blocking I/O, pinned server key, token in `Hello`)** as a
second transport, in the same binary as the Unix-socket one. With that transport the binary is
**1.18 MB** (opt-level z) and an agent call costs **+0.5 ms** over the Unix socket on localhost.
Both are well inside the budgets (≤ 3 MB; per-call p50 ≤ 3 ms, p95 ≤ 6 ms).

**Do not** use gRPC for the light CLI. It fits the size budget, but brings in 70 crates and
`tokio`/`hyper`, and it cannot print server-rendered output. Keep gRPC for the v2 UI and for
other-language clients.

**Do not** add TLS resumption or 0-RTT now:

- rustls cannot persist a session across processes.
- OpenSSL can, but its start-up cost makes it slower than a full rustls handshake locally.
- 0-RTT saves one round trip on reads only, and needs a single-use ticket store and a client
  ticket pool to work at all.

Key numbers (this 4-vCPU VM; exec → exit of a fresh process against a warm local stub; rel-z;
`recall`; interleaved runs):

| | Size | Crates (closure / linked) | p50 | p95 | p99 | Over the 1.36 ms exec floor | Round trips on a real link |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| V1 AMP frame / Unix socket | 0.36 MB | 13 / 5 | 1.64 ms | 2.13 | 2.53 | +0.28 ms | (local only) |
| V4 AMP frame / TCP, no TLS (lower bound) | 0.37 MB | 13 / 5 | 1.66 ms | 2.19 | 3.32 | +0.30 ms | 2 |
| **V2 AMP frame / TLS 1.3, rustls + ring** | **1.18 MB** | **24 / 16** | **2.17 ms** | **2.83** | **3.90** | **+0.81 ms** | **3** |
| V3 gRPC / TLS, tonic (current_thread) | 1.72 MB | 70 / 58 | 2.51 ms | 3.28 | 4.09 | +1.14 ms | 3 |
| V2 OpenSSL 3.0, resumed + 0-RTT reads | 0.41 MB + 6 MB system libssl/libcrypto | 21 / 12 | 4.95 ms | 6.78 | 8.09 | +3.59 ms | 2 for 3 of 4 reads, else 3 |

Findings that change the design or the specs:

1. **rustls cannot resume a TLS session in the next process.** Its client session value has no
   public constructor or encoder, in 0.23.46 and in 0.24.0-dev.3. A once-per-call CLI on rustls
   always does a full handshake. That costs 0.55 ms of client wall time in a fresh process (0.32 ms
   in a warm one) and about 0.2 ms of server CPU with an ECDSA P-256 key. Measured in one process,
   resumption would save about 0.1 ms.
2. **OpenSSL can resume across processes** (session file, 0-RTT demonstrated). But OpenSSL 3.0
   spends **about 1.5 ms initialising in every process**, which costs more than any handshake
   saving locally. It also adds a system-library dependency, or 5.55 MB when linked statically.
3. **0-RTT reads** save one round trip (16.3 ms against 23.2 ms p50 over a 10 ms RTT link). Making
   them work needed:
   - single-use server tickets (anti-replay);
   - answering early data as 0.5-RTT data;
   - several tickets per handshake plus a `flock`ed client ticket pool. A 0-RTT call gets its
     answer one RTT before the replacement ticket can arrive.

   Writes are never sent early.
4. **rustls' default crypto provider (`aws-lc-rs`) is unusable for a per-call CLI as built.** Its
   CPU jitter-entropy seeding takes **22 to 30 ms in every new process** (p50 25.7 ms per call).
   With `AWS_LC_SYS_NO_JITTER_ENTROPY=1` it is 2.5 ms, still bigger (1.94 MB) and slower than ring.
5. **rustls' `ServerSessionMemoryCache` has an O(n) `take`**, so single-use tickets get slower as
   the cache fills. Any stateful resumption in `agent-memoryd` needs its own store (the stub has a
   30-line one).
6. `opt-level` z, s and 3 give the same latency (within 1 %). z is the smallest, so use z.
   `lexopt` saves 0.18 MB and 10 linked crates over `clap`.

## 1. What was built

| Part | What | Where |
| --- | --- | --- |
| IDL subset | Copied from interfaces §14: `options`, `common` and `frame` verbatim; `memory`, `agent`, `host` cut to `Remember`, `Recall` and `Hello`; `envelopes` written out by the §2.2 rule; `service` with three methods and their `OpSpec` options. Compiled with `protox` (no `protoc`) into `prost` types | `proto/agentmemory/v1/`, `amc/build.rs` |
| Client core | AMP frame codec (preface `AMP\x01`, u32 BE length, `Frame`); preface, `Hello` and `Call` in one write, then `HelloOk` and `Result`; prints `Result.rendered` unchanged; exit codes 0, 1, 2; a flat-JSON reader for `agent-memory.json` (no JSON library); phase trace | `amc/src/{frame,cli,config}.rs` |
| V1 | AMP frame over a Unix socket, blocking `std`, `lexopt` (and the same with `clap`) | `amc/src/bin/am-uds.rs`, `am-uds-clap.rs` |
| V2 | AMP frame over TCP + TLS 1.3, blocking `rustls` 0.23.46 with `ring`; server certificate pinned by SHA-256 from `agent-memory.json`, handshake signature still verified; request written before the handshake ends so it leaves with the client `Finished`. Also built with `aws-lc-rs` (rustls' default provider) | `amc/src/tls_rustls.rs`, `am-tls.rs`, `am-tls-awslc.rs` |
| V2-ossl | The same over OpenSSL 3.0.13 (system library, and statically linked), because only OpenSSL can save a TLS 1.3 session to a file for the next process: `AGENT_MEMORY_TLS_RESUME=off\|on\|0rtt`; 0-RTT only for idempotent reads; a `flock`ed ticket pool file (`0600`) | `amc/src/tls_ossl.rs`, `am-ossl.rs` |
| V3 | `tonic` 0.14.9 gRPC client on a `current_thread` tokio runtime, TLS 1.3 through `tokio-rustls` with the same pinned verifier, ALPN `h2` | `amc-grpc/` |
| V4 | AMP frame over plain TCP (lower bound only: the server has no plaintext TCP listener) | `am-tcp.rs` |
| Stub server | `am-stubd`: canned `Remember` and `Recall` on a UDS (peer uid checked), plain TCP, TLS 1.3 (rustls + ring, thread per connection, the same blocking design as the server's UDS readers) and gRPC/TLS (tonic, tokio with 2 workers). Self-signed ECDSA P-256 certificate (`am-stubd gencert`). TLS resumption is stateful: single-use tickets (anti-replay), 4 per handshake, 0-RTT accepted for reads only and answered as 0.5-RTT data; a write in early data is refused | `stubd/` |
| Harness | `am-bench lat` (fresh process per call: wall time, the CLI's phase trace, server CPU per call), `mix` (the same, interleaved across variants), `load` (16 parallel CLI processes), `tls-inproc` (rustls full, resumed, 0-RTT in one process), `tls-early-write` (negative test: a write forced into 0-RTT is refused), `relay` (user-space 10 ms RTT link: `tc`/netem is not available here) | `bench/` |
| Scripts | `build.sh` (all variants × 3 profiles, sizes, crate counts), `bloat.sh`, `bench.sh` (all measurements, resumable), `hf.py`, `report.py` (the tables below), `maxrss.c` | `scripts/` |
| Data | Summaries of the final run: sizes, latency, interleaved runs, load, RSS, bloat, environment | `results/` |

All crates are pinned with `=` in `Cargo.toml`, and `Cargo.lock` is kept in the folder.

## 2. Method and environment

| | |
| --- | --- |
| Machine | Firecracker VM, 4 vCPUs (`Intel(R) Xeon(R) Processor @ 2.30GHz` in `/proc/cpuinfo`), 15 GB RAM, Linux 6.18.44 x86_64 |
| Toolchain | rustc and cargo 1.97.0 stable; system OpenSSL 3.0.13; hyperfine 2.0.0; cargo-bloat 0.12.1 |
| Crates | prost / prost-types / prost-build 0.14.6, protox 0.10.0, lexopt 0.3.2, clap 4.6.10, rustls 0.23.46, ring 0.17.14, aws-lc-rs 1.19.0 (aws-lc-sys 0.47.0), openssl 0.10.82, tokio 1.54.1, tokio-rustls 0.26.6, tonic / tonic-prost / tonic-prost-build 0.14.9, hyper-util 0.1.21, tower 0.5.3, rcgen 0.14.10, libc 0.2.191 (all pinned with `=`) |
| Load | Every accepted batch started with a 1-minute load average between 0.07 and 1.43 (the rule: < 1.5); other processes used at most 3 % of the CPUs during any accepted batch. Other spikes (embedding and storage benchmarks) ran on this machine for hours; 4 batches were redone (2 to 7 attempts) and measuring waited through about 2 hours of busy periods. Per-batch load and other-CPU share are in `results/lat.tsv` and `results/mix.tsv` |

- **Profiles.** `release`: `opt-level = 3`, `lto = "fat"`, `codegen-units = 1`, `panic = "abort"`,
  `strip = true`. `rel-s` and `rel-z`: the same with `opt-level = "s"` / `"z"`. `bloat`: `rel-z`
  unstripped, for `cargo bloat`.
- **One variant per cargo invocation** (`cargo build -p amc --bin am-tls --features rustls`), so each
  binary links only its own features. Crate counts: `cargo tree -e normal` (all, including the
  proc-macro crates that `prost-derive` and `clap_derive` pull in at build time) and
  `cargo tree -e normal,no-proc-macro` (crates whose code can be linked).
- **Latency.** A fresh process per call against a warm stub server on the same machine.
  `am-bench lat` spawns one variant 500 times after 30 warm-up runs (1,000 after 50 for the first
  exec-floor batches; 300 for remote runs and for aws-lc with jitter entropy), `stdout` to
  `/dev/null`. It measures spawn → `wait4` (exec + start-up + connect + handshake + call + print +
  exit). `am-bench mix` does the same **interleaved**: each of 500 rounds runs every variant once.
  That makes the headline tables immune to the machine's drift between batches. The CLI
  writes a phase trace when `AM_TRACE` is set; `AM_T0` (wall clock at spawn) gives exec → `main`.
  Phases: *exec→main*, *setup* (argument parsing, config, TLS context), *runtime* (tokio, gRPC
  only), *connect* (TCP or UDS connect), *handshake* (to the server `Finished`), *request/response*
  (write the request, read `HelloOk` and `Result`), *save tickets* (ticket pool), *print*, *exit*
  (end of `main` to `wait4`). Percentiles are nearest-rank. `hyperfine -N` (no shell, no trace)
  cross-checks the main variants.
- **Load rule.** Before every timing run the harness waits until the 1-minute load average is
  below 1.5 (`/proc/loadavg`); hyperfine runs are gated the same way. Other spikes ran on this
  machine at the same time, and a load average lags, so `lat` also measures the CPU time used by
  other processes during each batch (`/proc/stat` minus the harness, its children and the stub
  server) and redoes the batch when that exceeds 5 % of the machine (clean batches measure 0 to
  3 %). Each result line records the load before and after, the share of other work and the
  number of attempts.
- **Server cost.** The stub counts thread CPU time per connection (`CLOCK_THREAD_CPUTIME_ID`: the
  whole connection, and the TLS handshake alone) and the harness reads the server's total CPU from
  `/proc/<pid>/stat` (this includes accepting and spawning a thread per connection).
- **Remote links.** `am-bench relay` forwards TCP with 5 ms added each way (10 ms RTT). TCP connect to
  the relay is local, so a real link adds one more RTT to every TCP variant.
- **Peak RSS** is measured separately: `scripts/maxrss.c` forks (not vfork) and execs the CLI.
  `wait4` from the Rust harness over-reports, because its `CLONE_VM` spawn makes the kernel count
  the harness's own pages at exec.
- **Caveat on absolute numbers.** This is a Firecracker VM, where process creation is slow: a
  binary that only prints its version takes 1.1 to 1.4 ms from spawn to exit here, against
  typically 0.3 to 0.5 ms on bare-metal Linux. Compare variants with each other and against that
  floor.

## 3. Results

Data files: `results/` (summaries from the last run, copied from `target/spike/`). Per-run raw
data (`raw.tsv`, 2.7 MB) stays in `target/spike/results/`.

### 3.1 Size

| Binary | opt z | opt s | opt 3 | crates: closure / linked | dynamic libraries |
| --- | ---: | ---: | ---: | ---: | ---: |
| `am-uds` | 0.36 | 0.36 | 0.39 | 13 / 5 | libgcc_s, libc |
| `am-uds-clap` | 0.54 | 0.57 | 0.67 | 26 / 15 | libgcc_s, libc |
| `am-tcp` | 0.37 | 0.38 | 0.40 | 13 / 5 | libgcc_s, libc |
| `am-tls` | 1.18 | 1.19 | 1.50 | 24 / 16 | libc, libgcc_s |
| `am-tls-awslc` | 1.96 | 1.97 | 3.59 | 22 / 14 | libgcc_s, libc |
| `am-tls-awslc-nojitter` | 1.94 | 1.95 | 3.57 | 22 / 14 | libgcc_s, libc |
| `am-ossl` | 0.41 | 0.42 | 0.45 | 21 / 12 | libssl, libcrypto, libgcc_s, libc |
| `am-ossl-static` | 5.55 | 5.55 | 5.59 | 21 / 12 | libgcc_s, libc |
| `am-grpc` | 1.72 | 1.76 | 2.23 | 70 / 58 | libgcc_s, libc |

The system `libssl.so.3` (0.70 MB) and `libcrypto.so.3` (5.31 MB) come on top of `am-ossl`.
"Closure" counts every crate in `cargo tree -e normal`. Eight of them are build-time proc-macro
crates: `prost-derive` pulls in `syn`, `quote`, `proc-macro2`, `unicode-ident`, `anyhow`,
`itertools` and `either`. "Linked" excludes them.

What the bytes are (`cargo bloat --crates`, rel-z, `.text`; ELF sections from `size -A`; full output
in `results/bloat.txt`):

| Binary | `.text` | Largest contributors | Also |
| --- | ---: | --- | --- |
| `am-uds` | 261 KiB | `std` 216 KiB (83 %), `amc` + inlined `prost` 24 KiB, `lexopt` 3 KiB | `.eh_frame` 27 KB, `.rodata` 25 KB |
| `am-uds-clap` | 390 KiB | `std` 225, **`clap_builder` 108**, `amc` 29 | `.eh_frame` 57 KB |
| `am-tls` | 721 KiB | `std` 236, **`rustls` 179, `ring` 179**, `amc` 57, `webpki` 7 | **`.rodata` 246 KB** (ring's tables), `.eh_frame` 101 KB |
| `am-tls-awslc` | 1.2 MiB | **`aws_lc_sys` 409** + 223 unattributed C, `std` 236, `rustls` 182 | `.rodata` 344 KB, `.eh_frame` 160 KB |
| `am-ossl-static` | 3.7 MB | libcrypto + libssl (C) | `.rodata` 410 KB, `.eh_frame` 403 KB |
| `am-grpc` | 1.0 MiB | `std` 265, `rustls` 179, `ring` 179, **`tonic` 117, `h2` 54, client 44, `tokio` 27, `http` 27, `hyper` 21** | `.rodata` 320 KB, `.eh_frame` 173 KB |

cargo-bloat attributes a few KiB to build-time crates (`protox_parse`, `proc_macro2`). That comes
from its symbol-name heuristics; that code is not shipped. Two further levers exist if size ever
matters, and neither is needed: `.eh_frame` survives `panic = "abort"` (7 to 14 % of the file), and
`std` dominates V1 (`-Z build-std` with `panic_immediate_abort`, nightly only).

### 3.2 Per-call latency, local

Headline numbers come from **interleaved** runs: each round runs every variant once. This VM's
speed drifts by up to about 20 % over minutes, and back-to-back batches of one variant pick that
drift up. Interleaving cancels it.

**`recall`** (rel-z, ms; breakdown columns are phase p50s):

| Variant | p50 | p95 | p99 | mean | p50 over floor | exec→main | setup | runtime | connect | handshake | request/response | exit |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| exec floor (`am-uds --version`) | 1.36 | 1.82 | 2.31 | 1.43 | 0 | - | - | - | - | - | - | - |
| V1 AMP frame / UDS | 1.64 | 2.13 | 2.53 | 1.71 | 0.28 | 1.26 | 0.01 | - | 0.02 | - | 0.18 | 0.12 |
| V4 AMP frame / TCP, no TLS | 1.66 | 2.19 | 3.32 | 1.74 | 0.30 | 1.25 | 0.02 | - | 0.05 | - | 0.17 | 0.13 |
| V2 AMP frame / TLS, rustls + ring | 2.17 | 2.83 | 3.90 | 2.29 | 0.81 | 1.25 | 0.04 | - | 0.05 | 0.55 | 0.11 | 0.12 |
| V3 gRPC / TLS, tonic | 2.51 | 3.28 | 4.09 | 2.61 | 1.14 | 1.26 | 0.04 | 0.01 | 0.08 | 0.55 | 0.34 | 0.16 |
| V2 OpenSSL, resumed + 0-RTT reads | 4.95 | 6.78 | 8.09 | 5.29 | 3.59 | 1.80 | 1.53 | - | 0.06 | 1.22 | 0.01 | 0.23 |

**`remember`**:

| Variant | p50 | p95 | p99 | mean | p50 over floor | exec→main | setup | runtime | connect | handshake | request/response | exit |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| V1 AMP frame / UDS | 1.64 | 2.13 | 2.55 | 1.74 | 0.28 | 1.28 | 0.01 | - | 0.02 | - | 0.20 | 0.13 |
| V4 AMP frame / TCP, no TLS | 1.72 | 2.19 | 2.30 | 1.77 | 0.35 | 1.27 | 0.02 | - | 0.05 | - | 0.19 | 0.15 |
| V2 AMP frame / TLS, rustls + ring | 2.27 | 2.88 | 3.67 | 2.35 | 0.91 | 1.30 | 0.04 | - | 0.06 | 0.57 | 0.12 | 0.13 |
| V3 gRPC / TLS, tonic | 2.56 | 3.12 | 3.40 | 2.63 | 1.20 | 1.29 | 0.04 | 0.01 | 0.08 | 0.56 | 0.36 | 0.18 |

(n = 500 per variant; every round runs each variant once.)

Reading the breakdown:

- **exec→main** (≈ 1.25 ms) is this VM's process start-up and is the same for every Rust binary. It
  is 1.80 ms for `am-ossl`, which loads `libssl` and `libcrypto` first.
- **TLS adds one round trip and a handshake:** 0.55 ms in a fresh process with ECDSA P-256 and
  X25519. The request leaves in the same write as the client `Finished`, so *request/response* is
  no slower than over TCP.
- **gRPC** adds a 0.01 ms tokio runtime, and its *request/response* is 3× the frame's (0.34 against
  0.11 ms). That is the HTTP/2 preface, SETTINGS, HEADERS and DATA as five separate writes, then
  the response and trailers.
- **OpenSSL** spends about 1.5 ms in *setup* (library and provider initialisation), on top of the
  0.5 ms of extra exec→main.
- `--json` output costs nothing extra on the frame transports: the server renders it.

The same variants, one batch each, plus the extras (server CPU from the stub; per-batch load and
share of other work; ms, server CPU in µs):

**`recall`**:

| Variant | n | p50 | p95 | p99 | exec→main | setup | connect | handshake | request/response | save tickets | exit | srv thread CPU/conn | of which handshake | srv process CPU/call | load | other CPU |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| V1 AMP frame / UDS | 500 | 1.61 | 1.83 | 2.09 | 1.30 | 0.01 | 0.02 | - | 0.14 | - | 0.12 | 33 | - | 140 | 1.28->1.28 | 0% |
| V1 with clap | 500 | 1.46 | 1.99 | 2.09 | 1.13 | 0.04 | 0.02 | - | 0.14 | - | 0.11 | 42 | - | 140 | 1.33->1.30 | 0% |
| V4 AMP frame / TCP, no TLS | 500 | 1.97 | 2.30 | 2.97 | 1.49 | 0.02 | 0.06 | - | 0.21 | - | 0.17 | 64 | - | 240 | 1.34->1.34 | 0% |
| V2 AMP frame / TLS, rustls + ring | 500 | 2.66 | 3.03 | 4.82 | 1.52 | 0.05 | 0.07 | 0.66 | 0.13 | - | 0.15 | 317 | 269 | 500 | 1.28->1.34 | 1% |
| V2 rustls + aws-lc-rs | 300 | 25.65 | 42.94 | 44.02 | 1.42 | 0.04 | 0.06 | 23.76 | 0.12 | - | 0.19 | 338 | 290 | 533 | 1.30->1.25 | 2% |
| V2 rustls + aws-lc-rs, no jitter entropy | 500 | 2.48 | 3.19 | 3.50 | 1.33 | 0.04 | 0.06 | 0.71 | 0.12 | - | 0.15 | 287 | 241 | 440 | 1.25->1.25 | 0% |
| V2 OpenSSL, full handshake (resumed 0.00, 0-RTT 0.00) | 500 | 4.66 | 6.42 | 10.12 | 1.69 | 1.48 | 0.06 | 0.99 | 0.12 | - | 0.23 | 269 | 226 | 420 | 1.34->1.23 | 0% |
| V2 OpenSSL, resumed (session file) (resumed 1.00, 0-RTT 0.00) | 500 | 5.48 | 6.92 | 7.60 | 1.89 | 1.65 | 0.06 | 1.30 | 0.12 | 0.02 | 0.27 | 250 | 209 | 400 | 1.23->1.23 | 1% |
| V2 OpenSSL, resumed + 0-RTT reads (resumed 1.00, 0-RTT 0.75) | 500 | 6.06 | 6.96 | 8.44 | 2.12 | 2.05 | 0.07 | 1.40 | 0.01 | 0.00 | 0.31 | 297 | 261 | 500 | 1.23->1.13 | 1% |
| V2 OpenSSL static, 0-RTT reads (resumed 1.00, 0-RTT 0.75) | 500 | 4.65 | 6.20 | 6.64 | 1.54 | 1.54 | 0.06 | 1.19 | 0.01 | 0.00 | 0.23 | 258 | 229 | 420 | 0.90->0.90 | 0% |
| V3 gRPC / TLS, tonic | 500 | 2.81 | 3.17 | 4.52 | 1.50 | 0.04 | 0.09 | 0.59 | 0.37 | - | 0.19 | 59 | - | 700 | 1.34->1.34 | 0% |

**`remember`**:

| Variant | n | p50 | p95 | p99 | exec→main | setup | connect | handshake | request/response | save tickets | exit | srv thread CPU/conn | of which handshake | srv process CPU/call | load | other CPU |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| V1 AMP frame / UDS | 500 | 1.61 | 2.05 | 2.19 | 1.24 | 0.01 | 0.02 | - | 0.17 | - | 0.13 | 49 | - | 180 | 1.13->1.13 | 0% |
| V1 with clap | 500 | 1.36 | 1.63 | 1.77 | 1.08 | 0.04 | 0.02 | - | 0.12 | - | 0.09 | 35 | - | 140 | 1.30->1.30 | 0% |
| V4 AMP frame / TCP, no TLS | 500 | 1.64 | 2.06 | 2.22 | 1.23 | 0.02 | 0.05 | - | 0.17 | - | 0.14 | 48 | - | 180 | 1.04->1.04 | 0% |
| V2 AMP frame / TLS, rustls + ring | 500 | 2.48 | 2.77 | 3.00 | 1.45 | 0.05 | 0.07 | 0.59 | 0.12 | - | 0.14 | 293 | 249 | 480 | 1.13->1.13 | 3% |
| V2 OpenSSL, full handshake (resumed 0.00, 0-RTT 0.00) | 500 | 5.14 | 6.66 | 6.90 | 1.81 | 1.61 | 0.07 | 1.11 | 0.14 | - | 0.28 | 302 | 254 | 480 | 1.04->1.04 | 0% |
| V2 OpenSSL, resumed (session file) (resumed 1.00, 0-RTT 0.00) | 500 | 5.42 | 6.89 | 7.45 | 1.83 | 1.67 | 0.06 | 1.28 | 0.13 | 0.02 | 0.26 | 259 | 216 | 400 | 1.04->1.04 | 2% |
| V2 OpenSSL, resumed + 0-RTT reads (resumed 1.00, 0-RTT 0.00) | 500 | 5.26 | 6.87 | 7.23 | 1.81 | 1.57 | 0.06 | 1.23 | 0.12 | 0.02 | 0.24 | 251 | 211 | 420 | 1.04->0.95 | 1% |
| V3 gRPC / TLS, tonic | 500 | 2.50 | 3.05 | 3.31 | 1.30 | 0.03 | 0.08 | 0.55 | 0.34 | - | 0.16 | 51 | - | 640 | 1.13->1.04 | 0% |

The one-batch-per-variant numbers sit about 10 to 20 % above the interleaved ones, and below them
for some variants. That is the drift described above. Use them for the phase breakdown and the
extras, not for close comparisons. `clap` itself costs 0.03 ms of *setup* (0.04 against 0.01 ms);
its lower total here is drift (exec→main 1.13 against 1.30 ms).

Cross-check with `hyperfine -N` (no trace, no stderr pipe; batches at another time; `uds-version`
is the exec floor):

| Variant | n | p50 | p95 | p99 | mean | load |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| grpc | 500 | 2.61 | 3.16 | 3.45 | 2.64 | 0.70 |
| tcp | 500 | 1.44 | 1.85 | 2.02 | 1.49 | 0.58 |
| tls-ossl-0rtt | 500 | 4.74 | 6.52 | 7.38 | 5.12 | 0.70 |
| tls-rustls | 500 | 2.38 | 2.75 | 3.56 | 2.34 | 0.58 |
| uds-version | 500 | 1.42 | 1.74 | 1.97 | 1.44 | 0.72 |
| uds | 500 | 1.52 | 1.99 | 2.15 | 1.61 | 0.58 |

### 3.3 Optimization level

| Variant | opt z | opt s | opt 3 |
| --- | ---: | ---: | ---: |
| V1 AMP frame / UDS | 1.79 / 2.24 | 1.79 / 2.24 | 1.79 / 2.26 |
| V2 AMP frame / TLS, rustls + ring | 2.45 / 3.23 | 2.44 / 3.31 | 2.47 / 3.16 |
| V3 gRPC / TLS, tonic | 2.81 / 3.58 | 2.79 / 3.54 | 2.81 / 3.60 |

No measurable difference: the per-call cost is process start-up, syscalls and a few public-key
operations, and ring's are assembly in every profile. Choose `opt-level = "z"`; 3 makes the TLS
binary 27 % bigger and the aws-lc one 83 % bigger.

Exec floor (`--version`) and peak RSS (forked from a tiny C parent, because Rust's `Command`
spawns with `CLONE_VM` and the kernel then counts the harness's own pages; `scripts/maxrss.c`):

| Binary | exec floor p50 / p95 (ms) |
| --- | ---: |
| `am-uds` | 1.19 / 1.65 |
| `am-uds-clap` | 1.13 / 1.51 |
| `am-tcp` | 1.11 / 1.53 |
| `am-tls` | 1.18 / 1.66 |
| `am-tls-awslc` | 1.63 / 1.94 |
| `am-tls-awslc-nojitter` | 1.53 / 1.93 |
| `am-ossl` | 1.76 / 2.37 |
| `am-ossl-static` | 1.76 / 2.13 |
| `am-grpc` | 1.44 / 1.85 |

| Binary | peak RSS, `recall` (MB, median of 5) |
| --- | ---: |
| `am-uds` | 2.0 |
| `am-uds-clap` | 2.1 |
| `am-tcp` | 2.1 |
| `am-tls` | 2.8 |
| `am-tls-awslc` | 3.6 |
| `am-tls-awslc-nojitter` | 3.3 |
| `am-ossl` | 7.3 |
| `am-ossl-static` | 6.4 |
| `am-grpc` | 3.3 |

### 3.4 TLS handshake, resumption and 0-RTT

In one process, rustls can resume from its in-memory ticket cache. This is what a CLI would get if
rustls could persist tickets (release build of the harness; `recall`; µs):

| Mode | n | resumed | 0-RTT | connect | handshake | request/response | total |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| full | 500 | 0.00 | 0.00 | 20/36/52 | 315/421/498 | 56/93/118 | 395/536/682 |
| resumed | 500 | 1.00 | 0.00 | 19/34/46 | 217/356/450 | 51/101/129 | 293/466/597 |
| 0rtt | 500 | 0.80 | 0.80 | 29/49/71 | 283/444/802 | 3/85/118 | 323/546/855 |

The handshake is 0.32 ms full and 0.22 ms resumed; with 0-RTT the answer is already there when
the handshake ends. Locally, resumption would save about 0.1 ms per call: about 5 % of the per-call
cost. 0-RTT reads show `resumed 0.80` because the in-memory cache, like the file pool, runs out of
tickets: the replacement ticket arrives after the 0.5-RTT answer.

**Across processes** only OpenSSL can do it (`AGENT_MEMORY_TLS_RESUME`), and resumption works:
100 % resumed, and 75 % of reads in 0-RTT (3 of every 4 with 4 tickets per handshake). Locally it
is still the slowest variant (§3.2): OpenSSL start-up costs more than the handshake it saves.

**Over a link** (`am-bench relay`, 5 ms each way):

| Variant | op | n | p50 | p95 | mean | handshake | request/response | resumed | 0-RTT |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| V4 AMP frame / TCP, no TLS | recall | 300 | 12.42 | 12.92 | 12.48 | - | 10.63 | - | - |
| V2 AMP frame / TLS, rustls + ring | recall | 300 | 23.19 | 23.93 | 23.29 | 10.93 | 10.45 | - | - |
| V3 gRPC / TLS, tonic | recall | 300 | 24.24 | 24.98 | 24.24 | 11.15 | 10.80 | - | - |
| V2 OpenSSL, resumed (session file) | recall | 300 | 26.92 | 28.87 | 27.09 | 11.84 | 10.56 | 1.00 | 0.00 |
| V2 OpenSSL, resumed + 0-RTT reads | recall | 300 | 16.29 | 28.13 | 18.89 | 11.72 | 0.01 | 1.00 | 0.75 |
| V2 AMP frame / TLS, rustls + ring | remember | 300 | 23.14 | 24.37 | 23.27 | 10.91 | 10.46 | - | - |
| V2 OpenSSL, resumed (session file) | remember | 300 | 26.94 | 28.58 | 27.14 | 11.82 | 10.57 | 1.00 | 0.00 |
| V2 OpenSSL, resumed + 0-RTT reads | remember | 300 | 27.06 | 29.16 | 27.32 | 11.93 | 10.59 | 1.00 | 0.00 |

Round trips after TCP connect: plain TCP 1, TLS 2 (handshake, then the call), gRPC 2, resumed TLS 2,
and 0-RTT reads 1. 0-RTT reads show p50 16.3 ms; the p95 of 28.1 ms is the one call in four that
refills the ticket pool. Writes are never sent early, so `remember` stays at 2 RTT. On a real link
every variant adds 1 RTT for TCP connect: rustls full ≈ 3 RTT + 3 ms; OpenSSL 0-RTT reads
≈ 2.25 RTT on average + 6 ms. **With OpenSSL, 0-RTT reads beat a rustls full handshake once the
RTT exceeds about 4 ms.** A rustls client that could persist tickets would win at any RTT, by
almost 1 RTT per read.

### 3.5 Server cost and 16 parallel clients

Server CPU per fresh connection (serial runs, thread CPU of the connection, µs):

| Connection | Whole connection | TLS handshake | Notes |
| --- | ---: | ---: | --- |
| UDS, AMP frame | 33 to 49 | – | |
| TCP, AMP frame | 48 to 64 | – | |
| TLS 1.3 full handshake, rustls + ring, ECDSA P-256 | 293 to 317 | 249 to 269 | issuing 4 session tickets |
| TLS full handshake, no tickets (`--tickets 0`) | ≈ 210 | 178 (198 with 4 tickets; interleaved passes) | tickets cost ≈ 5 µs each |
| TLS resumed (OpenSSL client) | 250 to 260 | 209 to 216 | only ≈ 10 % cheaper: X25519, record crypto and syscalls dominate |
| gRPC/TLS (tonic, tokio 2 workers) | – | – | 640 to 700 µs per call of process CPU in serial runs; 305 under load |

| Variant | calls/s | server CPU/call µs (process) | TLS thread CPU/conn µs | of which handshake | resumed | 0-RTT | failures |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| V1 AMP frame / UDS | 3031 | 68 | - | - | 0.00 | 0.00 | 0 |
| V4 AMP frame / TCP, no TLS | 2367 | 112 | - | - | 0.00 | 0.00 | 0 |
| V2 AMP frame / TLS, rustls + ring | 1801 | 340 | 238 | 206 | 0.00 | 0.00 | 0 |
| V2 OpenSSL, resumed (session file) | 683 | 360 | 242 | 204 | 1.00 | 0.00 | 0 |
| V2 OpenSSL, resumed + 0-RTT reads | 752 | 360 | 254 | 225 | 0.77 | 0.70 | 0 |
| V3 gRPC / TLS, tonic | 1667 | 305 | - | - | 0.00 | 0.00 | 0 |

These are 16 CLI processes per call, so the clients' own process start-up limits throughput on
4 vCPUs. Server process CPU per call (it includes accepting and a thread per connection): frame
over UDS 68 µs, TLS 340 µs, gRPC 305 µs. A server spends about 0.3 ms of CPU per TLS connection:
about 3,000 fresh TLS connections per second per core. That is far beyond what agents running
the CLI generate. Under 16-way concurrency the `flock`ed ticket pool kept every OpenSSL call
resumed; 0-RTT dropped to 70 % because parallel callers drain the pool faster than refills arrive.

### 3.6 Wire

Per `recall`, from strace:

| Transport | Writes and reads |
| --- | --- |
| UDS | one 139-byte write (preface, `Hello`, `Call`); one 748-byte read (`HelloOk`, `Result`) |
| rustls TLS | ClientHello 220 B; server flight 678 B (certificate included); client `Finished` plus request 241 B in one write; 1,148 B back, which includes the 4 tickets |
| gRPC | the same first flight; then 5 separate writes (TLS `Finished`, h2 preface, SETTINGS, HEADERS, DATA) and one trailing write |

## 4. Verdict against the budgets

Budgets from server and CLI §11 (light CLI) and the owner's direction (network access).

| Budget | V1 UDS | V2 TLS, rustls + ring | V3 gRPC, tonic | V2 OpenSSL (dynamic / static) | V2 rustls + aws-lc |
| --- | --- | --- | --- | --- | --- |
| Stripped size ≤ 3 MB (target 2 MB) | ✅ 0.36 MB | ✅ 1.18 MB (opt 3: 1.50) | ✅ 1.72 MB (opt 3: 2.23) | ✅ 0.41 MB + 6 MB system libraries / ❌ 5.55 MB | ✅ 1.96 MB; ❌ 3.59 MB at opt 3 |
| ≤ 25 crates; none of `tokio`, `hyper`, TLS… | ✅ 13 (5 linked) | ✅ 24 (16 linked); the "no TLS" rule must change (§6) | ❌ 70 (58 linked), with `tokio`, `hyper`, `h2`, `tower` | ✅ 21 (12 linked); C library | ✅ 22 (14 linked); C library |
| Overhead per call p50 ≤ 3 ms, p95 ≤ 6 ms (exec to exit) | ✅ 1.64 / 2.13 | ✅ 2.17 / 2.83 | ✅ 2.51 / 3.28 | ❌ p50 4.7 to 6.1 | ❌ 25.7 / 42.9 (✅ 2.48 / 3.19 without jitter entropy) |
| RSS ≤ 10 MB | ✅ 2.0 MB | ✅ 2.8 MB | ✅ 3.3 MB | ✅ 7.3 / 6.4 MB | ✅ 3.6 MB |
| `remember` end to end ≤ 10 ms on Linux | ✅ the transport takes 1.6 ms, leaving ≈ 8 ms for the durable commit | ✅ 2.3 ms, ≈ 7.5 ms left | ✅ 2.6 ms | ⚠️ 5 ms, ≈ 5 ms left | ❌ / ✅ |

These numbers include this VM's 1.25 to 1.36 ms process start-up, which is typically 0.3 to
0.5 ms on bare-metal Linux. Expect every row to drop by that difference on the reference
hardware. The stub's server time is about 0.05 ms, so "excluding server time" changes nothing.

## 5. Recommendation

### (a) Local, trusted: AMP frame over the Unix socket. No change.

It is the cheapest option: +0.28 ms over the exec floor, 0.36 MB, 5 linked crates, and the peer
uid comes free. Keep `lexopt`, or generated tables over it: `clap` adds 0.18 MB, 10 linked crates
and 0.03 ms for nothing the generated CLI tables need.

### (b) Sandboxed or remote agents: the same AMP frame over TCP + TLS 1.3, blocking rustls + ring

- **One binary, two transports.** The scheme of `AGENT_MEMORY_SERVER` or the committed
  `agent-memory.json` picks the transport: `unix:<path>` (default), or `tls://host:port` with
  `server_name` and the key pin(s). The frame codec, `Hello` negotiation, the spool and the frame
  tests are shared. Size: about 1.2 MB in all, under the 2 MB target.
- **TLS profile:**
  - TLS 1.3 only, `ring` provider, an ECDSA P-256 server key (browsers accept it too; Ed25519
    would be marginally faster but is not accepted by browsers for TLS);
  - no CA root store: pin the server's SPKI SHA-256 (two pins during a rotation) from
    `agent-memory.json`;
  - the request is written before the handshake ends, so it leaves with the client `Finished`;
  - a session or bearer token in `Hello.session_token` (`AGENT_MEMORY_TOKEN`), required on every
    TCP connection, because TCP carries no peer uid.
- **Cost:** about +0.5 ms per call over the Unix socket locally, and 3 RTT on a remote link (TCP,
  TLS, call). Server: about 0.3 ms of CPU per connection.
- **Server:** an AMP-over-TLS listener in `agent-memoryd`, with the same blocking rustls and a
  thread per connection as the UDS readers. Send no session tickets while no client resumes
  (`send_tls13_tickets = 0`, about 20 µs and 400 bytes saved per connection).
- **Sandbox rule:** the sandbox no longer needs the server's private directory. It needs outbound
  TCP to one host and port, plus the token in the environment.

### (c) The v2 UI and other-language clients: gRPC over TLS (tonic) and gRPC-Web, as designed (P3b)

Generated stubs in every language, standard tooling, gRPC-Web for browsers. A long-lived UI
connection pays the handshake once, so the per-connection CPU difference does not matter there.
Other languages can also speak the AMP frame: a 4-byte length plus protobuf, from the same IDL.
But gRPC is the supported path for them.

### AMP frame over TLS, or gRPC, for the light CLI? **The AMP frame.**

The gRPC client meets the size budget (1.72 MB) and comes within 0.3 ms on latency (p50 2.51
against 2.17 ms). The frame still wins:

1. **The dependency budget.** gRPC needs 70 crates (58 linked) against ≤ 25, including `tokio`,
   `hyper`, `h2` and `tower`, which server and CLI §2 excludes. The §4.6 rule is "the frame unless
   a gRPC client meets the same budgets", and gRPC does not.
2. **Rendering.** The light CLI prints server-rendered output (`Result.rendered`, render TEXT or
   JSON), so it needs no JSON library. gRPC responses carry typed data only. A gRPC CLI must
   render text and AMP-JSON itself: a generated AMP-JSON encoder in the client, drifting from the
   server's renderer. Or the envelope needs a `rendered` field. V3 hand-renders two operations to
   work at all.
3. **One codec for local and remote.** The TLS listener wraps the same byte stream as the UDS one.
   SC-1 and SC-2, the spool and `Hello` apply unchanged.
4. **Same round trips, less work per call.** gRPC also needs TCP + TLS + one exchange, with more
   syscalls (five writes in the second flight) and about 0.3 ms more client time per call.

### TLS session resumption and 0-RTT: not now

- **Ship the full handshake.** Locally, resumption would save about 0.1 ms (in-process rustls
  measurement), and TLS 1.3 resumption does not remove a round trip. Server CPU falls by only
  about 10 %.
- **rustls cannot do it across processes** (no public way to save or restore a client session in
  0.23.46 or 0.24.0-dev.3). OpenSSL can, and the spike proves the mechanism end to end. But its
  1.5 ms start-up and its system-library or 5.5 MB static footprint make it the wrong trade for a
  per-call CLI.
- **0-RTT reads are the only real gain, and only remotely:** one RTT on 3 of 4 reads. They need:
  1. a server-side single-use ticket store (anti-replay; shared across servers in a fleet);
  2. answering early data as 0.5-RTT data;
  3. several tickets per handshake and a locked client ticket pool;
  4. writes refused in early data.

  Revisit if remote deployments with RTT ≳ 5 ms and read-heavy traffic matter. Do it with rustls
  once it can export tickets (an upstream request, or a small patch), not with OpenSSL. The spike's
  `tls_ossl.rs` and the stub's `TicketStore` show the mechanics.

## 6. Consequences for the specs (for the docs owner; `docs/` was not edited)

- Server and CLI §2 and §11, "never contains … TLS": allow `rustls` + `ring` (TLS 1.3, no root
  store) in the light CLI. Let the closure test exclude `aws-lc-sys`, `openssl-sys`, `tokio`,
  `hyper`, `serde_json`, SQLite and `candle` instead.
- The ≤ 25-crate budget: the TLS build is at 24. Count linked crates (16) or set the budget to 30;
  8 of the 24 are build-time proc-macro crates from `prost-derive`.
- §4: add the AMP frame over TLS (`tls://`) for sandboxed and remote agents, token always required.
  Keep "no plaintext TCP listener". §5.1: a row for it (authenticated by token or mTLS).
- §10: `AGENT_MEMORY_SERVER`, and a committed `agent-memory.json` holding the address, server name
  and SPKI pins (no secrets).
- §4.6 and spike S-1: record "frame", with these numbers.
- Interfaces §2.2 and §4.3: gRPC responses have no `rendered`. Either add it, or rely on `data.text`
  for clients that want server-rendered output.

## 7. Limits of this spike

- One 4-vCPU VM with slow process creation. No real network: remote numbers come from a
  user-space relay that does not delay the TCP handshake. Linux only; macOS is untested.
- The stub has no store: server times are about 0.05 ms, so the numbers are pure transport
  overhead.
- OpenSSL is the distribution's 3.0.13. Later 3.x releases initialise faster, but they are not what
  users have, and no release removes the dependency.
- Other spikes ran on the same machine. The load gate and the other-CPU check kept every accepted
  batch clean (load < 1.5, ≤ 3 % other CPU). But the VM's speed drifted between batches, hence the
  interleaved headline tables.

## 8. Security caveats

**Pinned certificate (all TLS variants).**
- The pin replaces CA and name checks only. The handshake signature is still verified with the
  pinned certificate's key, so a man in the middle needs the server's private key.
- The spike pins the whole certificate. Production should pin the public key (SPKI SHA-256), so the
  server can renew its certificate without a client change, and accept two pins during a rotation.
- A pin is public data and safe to commit in `agent-memory.json`. Tokens are not: they come from
  `AGENT_MEMORY_TOKEN` (a host-minted session token, server and CLI §5.4) and travel in `Hello`,
  inside TLS.
- Over TCP the server cannot see the peer uid (`SO_PEERCRED` is Unix-only). A TLS listener must
  therefore require a token (or mTLS) on every connection, loopback included. Keep the rule that no
  plaintext TCP listener exists (server and CLI §4.3): V4 is a measurement only.

**Session resumption.**
- A saved session (the ticket and its resumption secret) is a credential. Whoever reads the file
  can resume a session for the ticket's lifetime. With mTLS, that also means inheriting the
  client's certificate identity.
- The file must be `0600` in a `0700` directory, as the spike writes it. In a read-only sandbox
  there is nowhere to save it, and the CLI simply does full handshakes.
- Stateless (encrypted) tickets make the server's ticket key a long-lived secret, and every ticket
  issued under it can be replayed until it expires. The spike uses stateful single-use tickets
  instead.
- Server-side, the rustls in-memory store (`ServerSessionMemoryCache`) has an O(n) `take`; a server
  that keeps tickets needs its own store (as the stub does).

**0-RTT.**
- Early data is replayable by a network attacker: TLS 1.3 gives no replay protection for it.
  Mitigations used here:
  1. Reads only. The client never sends a write early, and the server refuses a write found in early
     data. This is the RFC 8470 "too early" rule. Checked: `am-bench tls-early-write` forces a
     `remember` into 0-RTT; the stub answered `unavailable` both times and executed nothing.
  2. A single-use ticket store, so a replay of the same ClientHello fails inside one server
     process. A fleet of servers would need a shared single-use store, or a replay window, before
     0-RTT could be enabled. This is the main operational cost.
- Reads are not side-effect free in agent-memory. `recall` updates activation and emits
  `recalled` events (interfaces §7). A replayed read would skew those statistics a little. It is
  not a correctness or confidentiality risk: the attacker cannot decrypt the answer.
- Early data has no forward secrecy with respect to the ticket's resumption secret. A stolen
  ticket file exposes the early data (the request, including the token) of the session that used it.
- 0.5-RTT answers go out before the client's `Finished` is verified. That is acceptable here
  because the PSK binder already proves the client holds the ticket, and the request is a read.
- Never combine 0-RTT with operations that consume or mint tokens (`session bind`, `token create`).

**Build provenance.** The static OpenSSL build links the distribution's `libcrypto.a`. The dynamic
one depends on the user's system OpenSSL version (3.0 here; macOS has none). rustls with ring is
pure Rust plus ring's vetted assembly, has no system dependency, and is the same on Linux and macOS.

## 9. Reproduce

```bash
cd spikes/cli-transport
cargo install --locked hyperfine@2.0.0 cargo-bloat@0.12.1   # tools used here
./scripts/build.sh      # all variants x {rel-z, rel-s, release} -> target/spike/bin, target/spike/sizes.tsv
./scripts/bloat.sh      # cargo bloat --crates + ELF sections -> target/spike/results/bloat.txt
./scripts/bench.sh      # gencert, stub server, relay, all timings -> target/spike/results/ (resumable; needs gcc for maxrss.c)
python3 scripts/report.py target/spike   # the tables of this file

# Smaller pieces
target/spike/bin/am-stubd gencert target/spike/certs
target/spike/bin/am-stubd serve --uds /tmp/am.sock --tcp 127.0.0.1:7400 --tls 127.0.0.1:7443 \
    --grpc 127.0.0.1:7444 --certs target/spike/certs --tickets 4 &
AGENT_MEMORY_SOCKET=/tmp/am.sock target/spike/bin/rel-z/am-uds recall "how are releases cut"
AGENT_MEMORY_CONFIG=target/spike/certs/agent-memory.json target/spike/bin/rel-z/am-tls --json remember "releases are cut by tag"
AGENT_MEMORY_CONFIG=target/spike/certs/agent-memory.json AGENT_MEMORY_TLS_RESUME=0rtt \
    AGENT_MEMORY_TLS_CACHE=/tmp/am-tls.pool target/spike/bin/rel-z/am-ossl recall "q"
AM_TRACE=1 ... # any CLI: one stderr line with the phase timings
target/spike/bin/am-bench lat --runs 500 --label x -- target/spike/bin/rel-z/am-uds recall "q"
target/spike/bin/am-bench mix --runs 500 --spec "uds||target/spike/bin/rel-z/am-uds;recall;q" \
    --spec "tls|AGENT_MEMORY_CONFIG=target/spike/certs/agent-memory.json|target/spike/bin/rel-z/am-tls;recall;q"
target/spike/bin/am-bench tls-inproc --config target/spike/certs/agent-memory.json
target/spike/bin/am-bench tls-early-write --config target/spike/certs/agent-memory.json   # expect "unavailable"
```

Overrides for `bench.sh`: `RUNS` (500), `WARM` (30), `REMOTE_RUNS` (300), `LOAD_CALLS` (4000) and
`STEPS` (`core inproc remote hf load extras mix rss`). A `lat` label already in `lat.tsv` is skipped,
so an interrupted run resumes; delete `target/spike/results/` for a fresh one.
