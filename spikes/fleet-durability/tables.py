#!/usr/bin/env python3
"""Print the Markdown tables of RESULTS.md from out/ (run from spikes/fleet-durability)."""
import glob
import json
import os
import re


def load(p):
    try:
        return json.load(open(p))
    except Exception:
        return None


def ms(s, k='p50_ms'):
    return '-' if not s or not s.get('n') else f"{s[k]:.2f}"


def p(s):
    return '-' if not s or not s.get('n') else f"{s['p50_ms']:.2f} / {s['p95_ms']:.2f}"


print('## Fleet: Zipf runs')
print('| Zipf s | load | hit rate | hit read p50/p95 | hit write p50/p95 | miss read p50/p95 | miss write p50/p95 | miss, file < 50 % cached | miss, file cached | open on miss p50/p95 | evict close p50/p95 | reader opens on hits | FDs end | RSS end MiB |')
print('| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |')
for f in sorted(glob.glob('out/fleet_run_zipf*.json')):
    d = load(f)
    if not d:
        continue
    print(f"| {d['zipf_s']} | {d['load1']:.2f} | {d['hit_rate']*100:.1f} % | {p(d['hit_read'])} | {p(d['hit_write'])} | {p(d['miss_read'])} | {p(d['miss_write'])} | "
          f"{p(d['miss_cold_lt50pct_resident'])} (n={d['miss_cold_lt50pct_resident'].get('n', 0)}) | {p(d['miss_warm'])} (n={d['miss_warm'].get('n', 0)}) | {p(d['open_on_miss'])} | {p(d['evict_close'])} | "
          f"{d.get('reader_opens_on_hits', '-')} | {d['fds_end']} | {d['rss_kib_end']/1024:.0f} |")

if os.path.exists('out/fleet_opencost.txt'):
    txt = open('out/fleet_opencost.txt').read().strip().splitlines()[-1]
    d = json.loads(txt)
    print('\n## Fleet: open cost')
    print('| Page cache | load | resident before | open + pragmas + schema check p50/p95 | + reader + first recall p50/p95 | first request total p50/p95 | close (checkpoint TRUNCATE) p50/p95 |')
    print('| --- | --- | --- | --- | --- | --- | --- |')
    for m in ['cold', 'warm']:
        x = d[m]
        print(f"| {m} | {x['load1']:.2f} | {x['resident_fraction']*100:.0f} % | {p(x['open_schema_check'])} | {p(x['reader_and_first_recall'])} | {p(x['total'])} | {p(x['close'])} |")

d = load('out/fleet_migrate.json')
if d:
    print('\n## Fleet: lazy migration of every store')
    print(f"stores {d['stores']}, load {d['load1_before']:.2f} -> {d['load1_after']:.2f}, wall {d['wall_s']:.1f} s, resident before {d['resident_fraction_sampled_before']*100:.0f} %")
    print('| Step | p50 / p95 ms | mean ms |')
    print('| --- | --- | --- |')
    for k in ['open_and_version_check', 'migration_step', 'quick_check', 'foreign_key_check', 'checkpoint_close', 'per_store_total_without_backup', 'backup_vacuum_into_sample']:
        print(f"| {k} | {p(d[k])} | {d[k].get('mean_ms', 0):.2f} |")
    print(f"backup mean size {d['backup_mean_bytes']/1e6:.1f} MB")

for part in ['a', 'b', 'b2']:
    f = f'out/lanes_{part}.jsonl'
    if not os.path.exists(f):
        continue
    print(f'\n## Lanes ({part})')
    print('| Run | load | pool | clients / offered rate | acks/s | commits/s | mean batch | ack p50 / p95 / p99 ms | COMMIT call p50 / p95 ms | syncfs p50 / p95 |')
    print('| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |')
    for l in open(f):
        l = l.strip()
        if not l.startswith('{'):
            continue
        d = json.loads(l)
        a = d['ack_latency']
        print(f"| {d['label']} | {d['load1_before']:.2f} | {d['pool']} | {d['clients'] or str(int(d['offered_rate'])) + '/s'} | {d['acks_per_s']:.0f} | {d['commits_per_s']:.0f} | {d['mean_batch']:.1f} | "
              f"{a['p50_ms']:.2f} / {a['p95_ms']:.2f} / {a['p99_ms']:.2f} | {p(d['commit_call'])} | {p(d['syncfs_call'])} |")

print('\n## Postgres')
for f in sorted(glob.glob('out/pg_catalog_*.json')):
    d = load(f)
    if d:
        print(f"{d['db']}: schemas {d['agent_schemas']}, pg_class {d['pg_class_rows']} ({', '.join(d['pg_class_by_kind'])}), pg_attribute {d['pg_attribute_rows']}, pg_depend {d['pg_depend_rows']}, "
              f"catalog {d['catalog_bytes']/2**20:.0f} MiB (pg_class {d['pg_class_bytes']/2**20:.0f}, pg_attribute {d['pg_attribute_bytes']/2**20:.0f}, pg_depend {d['pg_depend_bytes']/2**20:.0f}), db {d['database_bytes']/2**30:.2f} GiB")
print('| db | load | first touch request p50/p95 | first touch H16 p50/p95 | warm request p50/p95 | warm H16 p50/p95 | backend after first touch (contexts / CacheMemoryContext / RSS anon MiB) |')
print('| --- | --- | --- | --- | --- | --- | --- |')
for f in sorted(glob.glob('out/pg_query_*.json')):
    d = load(f)
    if not d:
        continue
    b = d['backend_after_first_touch']
    print(f"| {d['db']} | {d['load1']:.2f} | {p(d['first_touch_request'])} | {p(d['first_touch_h16'])} | {p(d['warm_request'])} | {p(d['warm_h16'])} | "
          f"{b['contexts_total_kib']/1024:.0f} / {b['cache_memory_context_kib']/1024:.0f} / {b['backend_rss_anon_kib']/1024:.0f} |")
for f in sorted(glob.glob('out/pg_migrate_*.json')) + sorted(glob.glob('out/pg_create_sample_*.json')):
    d = load(f)
    if d:
        k = 'migrate_schema' if 'migrate_schema' in d else 'create_agent'
        print(f"{os.path.basename(f)}: {k} {p(d[k])} ms, wall {d['wall_s']:.1f} s, load {d.get('load1', d.get('load1_start'))}")
for f in sorted(glob.glob('out/pg_backend_*.json')):
    d = load(f)
    if not d:
        continue
    print(f"\n{os.path.basename(f)} ({d['mode']}):")
    print('| schemas touched | contexts total MiB | CacheMemoryContext MiB | index info contexts | backend RSS anon MiB | elapsed s |')
    print('| --- | --- | --- | --- | --- | --- |')
    for x in d['points']:
        m = x['mem']
        print(f"| {x['touched']} | {m['contexts_total_kib']/1024:.1f} | {m['cache_memory_context_kib']/1024:.1f} | {m['index_info_contexts']} | {m['backend_rss_anon_kib']/1024:.1f} | {x.get('elapsed_s', 0):.1f} |")
