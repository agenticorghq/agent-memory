#!/usr/bin/env bash
# Downloads LongMemEval (cleaned) S and oracle files at a pinned Hugging Face revision and checks
# their sha256, and checks out the official code at a pinned commit (read, never executed, except
# that py/validate_pipeline.py parses two of its files with `ast`). Everything lands in data/
# (git-ignored); the data is never committed or redistributed.
set -euo pipefail
cd "$(dirname "$0")"
REV=98d7416c24c778c2fee6e6f3006e7a073259d48f
COMMIT=9e0b455f4ef0e2ab8f2e582289761153549043fc
mkdir -p data/raw/lme data/ext
for f in longmemeval_s_cleaned.json longmemeval_oracle.json; do
  [ -f "data/raw/lme/$f" ] || curl -sSL --fail -o "data/raw/lme/$f" \
    "https://huggingface.co/datasets/xiaowu0162/longmemeval-cleaned/resolve/$REV/$f"
done
sha256sum -c - <<'EOF'
d6f21ea9d60a0d56f34a05b609c79c88a451d2ae03597821ea3d5a9678c3a442  data/raw/lme/longmemeval_s_cleaned.json
821a2034d219ab45846873dd14c14f12cfe7776e73527a483f9dac095d38620c  data/raw/lme/longmemeval_oracle.json
EOF
if [ ! -d data/ext/LongMemEval ]; then
  git clone --quiet https://github.com/xiaowu0162/LongMemEval.git data/ext/LongMemEval
fi
git -C data/ext/LongMemEval checkout --quiet "$COMMIT"
git -C data/ext/LongMemEval log -1 --format='LongMemEval code at %H (%cd)'
