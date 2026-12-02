#!/usr/bin/env python3
"""Translate the design DDL (sql/store_v1.sql, storage §7.4) to Postgres, following the rules of
storage §8.2 (schema_per_agent) and §8.3 (shared). The design states the rules, not the DDL, so
this script is the spike's reading of them:

  - rowid `INTEGER PRIMARY KEY` -> `bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY`
    (a rowid PK that is also a foreign key, e.g. memory_details.memory_rid, stays a plain bigint)
  - `id TEXT NOT NULL UNIQUE` (UUIDv7 ids) -> `uuid`; other TEXT -> text; BLOB -> bytea;
    REAL -> double precision; INTEGER with a small enumerated CHECK -> smallint, else bigint
  - the VIRTUAL generated column `memories.class` -> STORED (Postgres 16 has no virtual columns)
  - FTS5 tables -> `search tsvector GENERATED ALWAYS AS (to_tsvector(...)) STORED` + GIN on the
    base table (memories, memory_details, episode_messages); the FTS triggers are dropped
  - `node_names` (FTS5 trigram) -> pg_trgm GIN on nodes.name_key and node_aliases.alias_key
  - memory_vectors: `vec vector(384)`, `code bit(384)`, `hot boolean`, partial HNSW `WHERE hot`
  - STRICT / WITHOUT ROWID dropped; reserved word `symmetric` quoted

shared (§8.3): every table gains `agent_rid bigint NOT NULL`, every primary key, unique constraint
and index leads with it (GIN through btree_gin), foreign keys become composite
`(agent_rid, col) -> (agent_rid, rid)` with `ON DELETE SET NULL (col)`, RLS with FORCE on every
table; no HNSW (binary-code scan by (agent_rid, tier) instead).

Usage: pg_ddl.py sql/store_v1.sql out_dir
Writes out_dir/pg_schema_per_agent.sql and out_dir/pg_shared.sql.
"""
import re
import sys

src = open(sys.argv[1]).read()
out_dir = sys.argv[2]

# Strip comments.
lines = []
for l in src.splitlines():
    i = l.find('--')
    if i >= 0:
        l = l[:i]
    if l.strip():
        lines.append(l.rstrip())
text = '\n'.join(lines)

# Split statements (triggers contain ';' inside BEGIN..END).
stmts, cur, in_trig = [], [], False
for l in text.splitlines():
    if not cur and l.strip().upper().startswith('CREATE TRIGGER'):
        in_trig = True
    cur.append(l)
    done = l.strip().upper() == 'END;' if in_trig else l.strip().endswith(';')
    if done:
        stmts.append('\n'.join(cur))
        cur, in_trig = [], False

SMALL_CHECK = re.compile(r"CHECK \((\w+) (IN \(([-\d, ]+)\)|BETWEEN -?\d+ AND \d+)\)")
FTS_TABLES = {'memory_fts': ('memories', "text || ' ' || search_extra", 'WHERE status <> 5'),
              'detail_fts': ('memory_details', 'detail', ''),
              'episode_fts': ('episode_messages', 'text', '')}


def split_cols(body):
    """Split a CREATE TABLE body on top-level commas."""
    parts, depth, cur, quoted = [], 0, '', False
    for ch in body:
        if ch == "'":
            quoted = not quoted
        if ch == '(' and not quoted:
            depth += 1
        elif ch == ')' and not quoted:
            depth -= 1
        if ch == ',' and depth == 0 and not quoted:
            parts.append(cur.strip())
            cur = ''
        else:
            cur += ch
    if cur.strip():
        parts.append(cur.strip())
    return parts


def conv_type(table, col, rest):
    """Returns the Postgres column definition for one SQLite column definition."""
    r = rest
    if col == 'symmetric':
        col = '"symmetric"'
        r = r.replace('CHECK (symmetric', 'CHECK ("symmetric"')
    m = re.match(r'(INTEGER|TEXT|REAL|BLOB)\b(.*)', r, re.S)
    typ, tail = m.group(1), m.group(2)
    if typ == 'INTEGER' and re.match(r'\s*PRIMARY KEY\s*$', tail):
        return f'{col} bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY', True
    if typ == 'INTEGER' and re.match(r'\s*PRIMARY KEY\s+REFERENCES', tail):
        return f'{col} bigint{tail}', False
    if typ == 'INTEGER' and 'GENERATED ALWAYS AS' in tail:
        tail = tail.replace('VIRTUAL', 'STORED')
        return f'{col} smallint{tail}', False
    if typ == 'INTEGER':
        pg = 'smallint' if SMALL_CHECK.search(tail) and 'BETWEEN 8 AND 4096' not in tail else 'bigint'
    elif typ == 'TEXT':
        pg = 'uuid' if (col == 'id' and 'UNIQUE' in tail and table != 'sessions') else 'text'
    elif typ == 'REAL':
        pg = 'double precision'
    else:
        pg = 'bytea'
    if table == 'memory_vectors' and col == 'vec':
        pg, tail = 'vector(384)', ' NOT NULL'
    if table == 'memory_vectors' and col == 'code':
        pg, tail = 'bit(384)', ' NOT NULL'
    return f'{col} {pg}{tail}', False


def table_parts(stmt):
    m = re.match(r'CREATE TABLE (\w+) \((.*)\)\s*(STRICT)?(, WITHOUT ROWID)?;', stmt, re.S)
    return m.group(1), split_cols(m.group(2))


# ------------------------------------------------------------------ schema_per_agent
per_agent = []
tables = []
for s in stmts:
    u = s.strip()
    if u.startswith('CREATE TABLE'):
        name, cols = table_parts(u)
        tables.append(name)
        out = []
        for c in cols:
            c = ' '.join(c.split())
            if re.match(r'(CHECK|PRIMARY KEY|UNIQUE|FOREIGN KEY)\b', c):
                out.append(c)
                continue
            col, rest = c.split(' ', 1)
            d, _ = conv_type(name, col, rest)
            out.append(d)
        if name in [v[0] for v in FTS_TABLES.values()]:
            expr = [v[1] for v in FTS_TABLES.values() if v[0] == name][0]
            out.append(f"search tsvector GENERATED ALWAYS AS (to_tsvector('english'::regconfig, {expr})) STORED")
        if name == 'memory_vectors':
            out.append('hot boolean NOT NULL DEFAULT true')
        per_agent.append(f'CREATE TABLE {name} (\n  ' + ',\n  '.join(out) + '\n);')
    elif u.startswith('CREATE VIRTUAL TABLE'):
        vname = re.match(r'CREATE VIRTUAL TABLE (\w+)', u).group(1)
        if vname in FTS_TABLES:
            t, _, where = FTS_TABLES[vname]
            per_agent.append(f'CREATE INDEX {vname} ON {t} USING gin (search) {where};'.replace(' ;', ';'))
        elif vname == 'node_names':
            per_agent.append('CREATE INDEX node_names_trgm ON nodes USING gin (name_key gin_trgm_ops);')
            per_agent.append('CREATE INDEX node_aliases_trgm ON node_aliases USING gin (alias_key gin_trgm_ops);')
    elif u.startswith('CREATE TRIGGER'):
        continue  # FTS maintenance: generated tsvector columns replace them
    elif u.startswith('CREATE') and 'INDEX' in u.split('(')[0]:
        per_agent.append(' '.join(u.split()))
    else:
        raise SystemExit('unhandled: ' + u[:80])
per_agent.append('CREATE INDEX memory_vectors_hnsw ON memory_vectors USING hnsw (vec vector_cosine_ops) WHERE hot;')

hdr = ('-- Generated by scripts/pg_ddl.py from sql/store_v1.sql (storage §7.4) with the rules of\n'
       '-- storage §8.2. Run with search_path set to the agent schema (am_a_<hash12>), extensions\n'
       '-- (vector, pg_trgm) installed in schema am_shared or public.\n')
open(f'{out_dir}/pg_schema_per_agent.sql', 'w').write(hdr + '\n'.join(per_agent) + '\n')

# ------------------------------------------------------------------ shared
pk_cols = {}  # table -> rowid pk col (for FK targets)
shared = []
for s in stmts:
    u = s.strip()
    if not u.startswith('CREATE TABLE'):
        continue
    name, cols = table_parts(u)
    for c in cols:
        c = ' '.join(c.split())
        if re.match(r'\w+ INTEGER PRIMARY KEY', c):
            pk_cols[name] = c.split()[0]

for s in stmts:
    u = s.strip()
    if u.startswith('CREATE TABLE'):
        name, cols = table_parts(u)
        out = ['agent_rid bigint NOT NULL']
        cons = []
        for c in cols:
            c = ' '.join(c.split())
            if c.startswith('PRIMARY KEY'):
                cons.append(c.replace('PRIMARY KEY (', 'PRIMARY KEY (agent_rid, '))
                continue
            if c.startswith('UNIQUE'):
                cons.append(c.replace('UNIQUE (', 'UNIQUE (agent_rid, '))
                continue
            if c.startswith('CHECK'):
                cons.append(c)
                continue
            col, rest = c.split(' ', 1)
            d, ident = conv_type(name, col, rest)
            qcol = d.split(' ', 1)[0]
            # Inline FK -> composite FK.
            fk = re.search(r'REFERENCES (\w+)\((\w+)\)( ON DELETE (CASCADE|SET NULL))?', d)
            if fk:
                d = d[:fk.start()].rstrip() + d[fk.end():]
                act = fk.group(4)
                on = '' if not act else (' ON DELETE CASCADE' if act == 'CASCADE' else f' ON DELETE SET NULL ({qcol})')
                cons.append(f'FOREIGN KEY (agent_rid, {qcol}) REFERENCES {fk.group(1)} (agent_rid, {fk.group(2)}){on}')
            if ident:
                d = d.replace(' PRIMARY KEY', '')
                cons.append(f'PRIMARY KEY (agent_rid, {qcol})')
            elif ' PRIMARY KEY' in d:
                d = d.replace(' PRIMARY KEY', '')
                cons.append(f'PRIMARY KEY (agent_rid, {qcol})')
            if ' UNIQUE' in d:
                d = d.replace(' UNIQUE', '')
                cons.append(f'UNIQUE (agent_rid, {qcol})')
            out.append(d)
        if name in [v[0] for v in FTS_TABLES.values()]:
            expr = [v[1] for v in FTS_TABLES.values() if v[0] == name][0]
            out.append(f"search tsvector GENERATED ALWAYS AS (to_tsvector('english'::regconfig, {expr})) STORED")
        if name == 'memory_vectors':
            out.append('hot boolean NOT NULL DEFAULT true')
        shared.append(f'CREATE TABLE {name} (\n  ' + ',\n  '.join(out + cons) + '\n);')
    elif u.startswith('CREATE VIRTUAL TABLE'):
        vname = re.match(r'CREATE VIRTUAL TABLE (\w+)', u).group(1)
        if vname in FTS_TABLES:
            t, _, where = FTS_TABLES[vname]
            shared.append(f'CREATE INDEX {vname} ON {t} USING gin (agent_rid, search) {where};'.replace(' ;', ';'))
        elif vname == 'node_names':
            shared.append('CREATE INDEX node_names_trgm ON nodes USING gin (agent_rid, name_key gin_trgm_ops);')
            shared.append('CREATE INDEX node_aliases_trgm ON node_aliases USING gin (agent_rid, alias_key gin_trgm_ops);')
    elif u.startswith('CREATE TRIGGER'):
        continue
    elif u.startswith('CREATE') and 'INDEX' in u.split('(')[0]:
        x = ' '.join(u.split())
        x = re.sub(r' ON (\w+)\(', r' ON \1(agent_rid, ', x, count=1)
        shared.append(x)
shared.append('CREATE INDEX memory_vectors_code ON memory_vectors (agent_rid, hot) INCLUDE (memory_rid);')
for t in tables:
    shared.append(f'ALTER TABLE {t} ENABLE ROW LEVEL SECURITY; ALTER TABLE {t} FORCE ROW LEVEL SECURITY; '
                  f"CREATE POLICY {t}_agent ON {t} USING (agent_rid = current_setting('am.agent')::bigint) "
                  f"WITH CHECK (agent_rid = current_setting('am.agent')::bigint);")
hdr = ('-- Generated by scripts/pg_ddl.py from sql/store_v1.sql with the rules of storage §8.3 (shared):\n'
       '-- agent_rid leads every key and index, composite FKs, RLS with FORCE on every table.\n')
open(f'{out_dir}/pg_shared.sql', 'w').write(hdr + '\n'.join(shared) + '\n')
print(f'tables {len(tables)}; per-agent statements {len(per_agent)}; shared statements {len(shared)}')
