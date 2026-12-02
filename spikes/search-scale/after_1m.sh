#!/usr/bin/env bash
# After resume_1m.sh: real-1M recall (untimed), real-1M H17 latency and the 1M lexical re-time
# (both timed; each section waits for load < 1.5).
set -euo pipefail
cd "$(dirname "$0")"
until grep -q RESUME_DONE data/resume_1m.log; do sleep 15; done
/usr/bin/time -v ./target/release/vec --corpus data/wiki/c1m.f32 --queries data/wiki/queries.f32 --queries2 data/nq/queries.f32 \
  --xmean data/nq/corpus.f32 --db data/wiki/vec_1m.db --tag wiki_1m --phases build,recall,latency2 --nlat 500 \
  > out/run_vec_wiki_1m.log 2>&1
/usr/bin/time -v ./target/release/lex --set wiki --corpus data/wiki/corpus.jsonl --db data/wiki/lex_1m.db --tag wiki_1m_quiet \
  --phases retime --sets mixed,rare_only,frequent_only_derived --nmax 300 > out/run_lex_wiki_1m_quiet.log 2>&1
echo AFTER_1M_DONE >> out/run_lex_wiki_1m_quiet.log
