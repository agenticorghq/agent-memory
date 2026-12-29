# BEAM and Memora Evaluation Instructions

Reproducible instructions for measuring `agent-memory` on the public long-memory benchmarks
**BEAM** (ICLR 2026, arXiv:2510.27246) and **Memora** (ACL 2026, arXiv:2604.20006) using
`agent-memory-bench` with local pinned models only (no GPT-4o or paid LLM API calls).

## 1. Upstream Licences (Read Before Downloading)

| Benchmark | Source | Code Licence | Dataset Licence | Policy |
| --- | --- | --- | --- | --- |
| **BEAM** | `mohammadtavakoli78/BEAM`, HF `Mohammadta/BEAM` (`100K`/`500K`/`1M`), `Mohammadta/BEAM-10M` | MIT | **CC BY-SA 4.0** (Share-Alike) | Local read-only evaluation only. Never commit BEAM text to this Apache-2.0 repository and never train on it. |
| **Memora** | `geniesinc/Memora` (`data/weekly`, `monthly`, `quarterly` × 10 personas) | Apache-2.0 | **Apache-2.0** | Local read-only evaluation outside Git scratch directory. |

## 2. Prerequisites: Datasets and Pinned Models

Place datasets and output stores in a scratch directory outside this repository (never inside
the Git working tree and never against a live server's memory bank):

```bash
export SCRATCH=/tmp/agent-memory-bench-scratch
mkdir -p "$SCRATCH/datasets" "$SCRATCH/models" "$SCRATCH/out"
```

### Datasets

```bash
# Memora (Apache-2.0)
git clone --depth 1 https://github.com/geniesinc/Memora.git "$SCRATCH/datasets/memora"

# BEAM (CC BY-SA 4.0 — local evaluation only; keep outside the repo)
# Requires git-lfs or huggingface-cli / hf_hub download of Mohammadta/BEAM
git clone --depth 1 https://huggingface.co/datasets/Mohammadta/BEAM "$SCRATCH/datasets/beam"
```

### Pinned Local Models

Install the pinned `agent-memory` models into `$SCRATCH/models` using `agent-memoryd`:

```bash
cargo build --locked --release -p agent-memory-server -p agent-memory-bench

for m in \
  granite-embedding-97m-multilingual-r2 \
  verifier-v5-multilingual \
  verifier-deep-v1 \
  curator-0.5b-v3-q8
do
  ./target/release/agent-memoryd model install --data-root "$SCRATCH" "$m"
done
```

Verify the four installed directories under `$SCRATCH/models/`:

```bash
export MODEL_DIR="$SCRATCH/models/granite-embedding-97m-multilingual-r2"
export VERIFIER_DIR="$SCRATCH/models/verifier-v5-multilingual"
export DEEP_VERIFIER_DIR="$SCRATCH/models/verifier-deep-v1"
export CURATOR_DIR="$SCRATCH/models/curator-0.5b-v3-q8"
```

## 3. Verify Harness Unit Tests

```bash
cargo test --locked --release -p agent-memory-testkit --lib -- beam:: memora::
```

## 4. Running Memora

**Important measurement rule:** A memory bank that never compares new facts against older ones
is not what `agent-memory` ships. Always run **background learning + comparison** (`--mode learn`)
as the **main** measurement, waiting until all background distillation and consolidation jobs
finish before querying (the harness drains after each session and runs a final drain past the
short-episode wait window before any `Recall`). Report **raw saving** (`--mode raw`) as the
**second** (baseline) number.

### 4a. Main Measurement: Background Learning + Comparison (`--mode learn`)

Captures each session as an episode (`Capture`), runs `curator-0.5b-v3-q8` background learning
(`pipeline::distill`) and `verifier-v5-multilingual` + curator background comparison
(`Consolidate`), waits for all pending jobs to complete, then queries both Default Recall
(`k=20, max_tokens=1000`, verified with `verifier-v5-multilingual` + `verifier-deep-v1`) and
Reader Recall (`k=200, max_tokens=32000`, unverified).

```bash
# Quick 2-persona smoke sample first:
nice -n 19 ./target/release/agent-memory-bench memora \
  --data "$SCRATCH/datasets/memora" \
  --out "$SCRATCH/out/memora-learn-sample" \
  --model "$MODEL_DIR" \
  --verifier "$VERIFIER_DIR" \
  --deep-verifier "$DEEP_VERIFIER_DIR" \
  --curator "$CURATOR_DIR" \
  --mode learn \
  --periods weekly \
  --limit 2 \
  --workers 2 \
  --embed-threads 2 \
  --curator-threads 2

# Full periods (run weekly first, then monthly, then quarterly):
nice -n 19 ./target/release/agent-memory-bench memora \
  --data "$SCRATCH/datasets/memora" \
  --out "$SCRATCH/out/memora-learn-weekly" \
  --model "$MODEL_DIR" \
  --verifier "$VERIFIER_DIR" \
  --deep-verifier "$DEEP_VERIFIER_DIR" \
  --curator "$CURATOR_DIR" \
  --mode learn \
  --periods weekly \
  --workers 2 \
  --embed-threads 2 \
  --curator-threads 2
```

### 4b. Second Measurement: Raw Saving Baseline (`--mode raw`)

Saves raw `user_agent` turns directly via `Remember` without background learning (add `--compare`
to enable verifier consolidation during raw ingest).

```bash
nice -n 19 ./target/release/agent-memory-bench memora \
  --data "$SCRATCH/datasets/memora" \
  --out "$SCRATCH/out/memora-raw-weekly" \
  --model "$MODEL_DIR" \
  --verifier "$VERIFIER_DIR" \
  --deep-verifier "$DEEP_VERIFIER_DIR" \
  --mode raw \
  --periods weekly \
  --workers 2 \
  --embed-threads 2
```

Use `--reuse` on subsequent runs against the same `--out` directory to re-query existing
settled SQLite stores without re-ingesting or re-distilling.

## 5. Running BEAM

Ingests each chat into an isolated SQLite store (`beam-<tier>-<chat_id>`), settles embeddings
and FTS5, and queries every probing question in Default Recall (`k=20, max_tokens=1000`,
verified) and Reader Recall (`k=200, max_tokens=32000`, unverified).

```bash
# Quick 1-chat smoke sample on 100K:
nice -n 19 ./target/release/agent-memory-bench beam \
  --data "$SCRATCH/datasets/beam" \
  --out "$SCRATCH/out/beam-100k-sample" \
  --model "$MODEL_DIR" \
  --verifier "$VERIFIER_DIR" \
  --deep-verifier "$DEEP_VERIFIER_DIR" \
  --tiers 100K \
  --limit 1 \
  --workers 1 \
  --embed-threads 2

# Full 100K tier (20 chats), or stratified subsets of 500K / 1M with --limit:
nice -n 19 ./target/release/agent-memory-bench beam \
  --data "$SCRATCH/datasets/beam" \
  --out "$SCRATCH/out/beam-100k" \
  --model "$MODEL_DIR" \
  --verifier "$VERIFIER_DIR" \
  --deep-verifier "$DEEP_VERIFIER_DIR" \
  --tiers 100K \
  --workers 2 \
  --embed-threads 2
```

## 6. Outputs and Comparability

Each run writes three artifacts into `--out`:
- `report.md`: Markdown summary tables (latency p50/p95, retrieval metrics, abstention/conflict rates).
- `summary.json`: machine-readable aggregates by tier/period and category/task.
- `per_question.jsonl`: per-question retrieval metrics (IDs and scores only; no dataset text).

**Comparability note:**
- Report **memory retrieval accuracy** (`Any@k`, `All@k`, `NDCG@10`, verifier abstention, and
  Memora retrieval `MPA`/`FAA`/`FAMA`) separately from **end-to-end QA accuracy**.
- Published BEAM (arXiv:2510.27246) and Memora (ACL 2026 Table 3, `gpt-4o-mini` + LLM judge)
  tables measure end-to-end LLM-answered and LLM-judged QA and are **not directly comparable**
  to retrieval-level metrics or to runs evaluated with a different answering/judging model.
- Record all results honestly as measured, naming the exact commit, models, and setup differences.
