#!/usr/bin/env python3
"""Validate the agent-memory evaluation traces (fixtures/traces/*.jsonl).

Standard library only, no network. Checks, per trace file:

  1. every line is JSON and validates against fixtures/trace.schema.json (a minimal
     JSON Schema 2020-12 validator for the keywords the schema uses);
  2. every operation exists in the IDL of docs/agent-memory-interfaces.md section 14
     (the protobuf blocks are parsed: messages, fields, enums and the `service AgentMemory`
     methods with their OpSpec options, `cli` words included), and every input and
     request-meta field exists in its message, with the right JSON shape;
  3. enum values are in AMP-JSON form (lower case, no prefix, never `unspecified`);
  4. every label referenced (in `expect`, in `{"$ref": ...}` placeholders, in `cred`) is
     defined earlier in the same file, and expectation labels belong to the step's agent;
  5. agents are created before use; ids and labels are unique;
  6. the virtual clock is monotonic, and set before the first step that needs it;
  7. an operation's phase is not later than the step's phase;
  8. `spec` references in meta lines point at existing headings of docs/;
  9. generated traces are identical to their generator's output (`--no-regen` skips).

Usage: python3 tools/validate.py [--no-regen] [-q] [trace.jsonl ...]
Exit status: 0 when every file passes, 1 otherwise.
"""

import argparse
import datetime as dt
import importlib.util
import json
import os
import re
import sys

sys.dont_write_bytecode = True  # importing the generators must not leave __pycache__ in the repository

HERE =os.path.dirname(os.path.abspath(__file__))
FIXTURES = os.path.dirname(HERE)
REPO = os.path.abspath(os.path.join(FIXTURES, "..", "..", ".."))
DOCS = os.path.join(REPO, "docs")
INTERFACES = os.path.join(DOCS, "agent-memory-interfaces.md")
SCHEMA = os.path.join(FIXTURES, "trace.schema.json")
TRACES = os.path.join(FIXTURES, "traces")

PHASES = ["P0", "P1a", "P1b", "P2", "P3a", "P3b", "P4"]
SCALARS = {
    "string", "bytes", "bool", "int32", "int64", "uint32", "uint64", "sint32", "sint64",
    "fixed32", "fixed64", "sfixed32", "sfixed64", "float", "double",
}
TIMESTAMP = "google.protobuf.Timestamp"
TIME_RE = re.compile(r"^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}(\.\d{1,9})?(Z|[+-]\d{2}:\d{2})$")
TIME_OUT_RE = re.compile(r"^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}\.\d{3}Z$")  # AMP-JSON output form
DURATION_RE = re.compile(r"^([1-9][0-9]*)(ms|s|m|h|d)$")
TRIPLE_RE = re.compile(r"^triple:[^|]+\|[A-Z][A-Z0-9_]*\|[^|]+$")
LABEL_RE = re.compile(r"^[a-z][a-z0-9_]*$")
# Authority grades of R* (evaluation §3); rules are never in R* (they are measured by rule recall).
GRADE_BY_KIND = {"lesson": 1, "preference": 2, "fact": 3, "event": 3, "observation": 3}

# Step kinds that are shorthands for one operation (cli words).
STEP_OPS = {
    "agent": "agent create", "remember": "remember", "rule": "rule add", "capture": "capture",
    "recall": "recall", "about": "about", "relations": "relations", "check": "check",
    "context": "context", "get": "get", "list": "list", "forget": "forget", "revise": "revise",
}
READ_STEPS = {"recall", "about", "relations", "check", "context", "get", "list"}
# Where a write step's `label` binds the new ref, as a response path.
LABEL_PATHS = {"remember": "data.written.0.ref", "rule": "data.rule.ref", "revise": "data.replacement.ref"}
# Shorthand expect keys whose values are labels (lists or map keys), per step kind.
LABEL_LIST_KEYS = {
    "recall": ["superseded", "absent", "rules", "rules_absent"],
    "check": ["rules"],
    "context": ["rules", "rules_absent"],
    "about": ["rules", "rules_absent"],
    "relations": ["edges", "edges_absent"],
    "list": ["items", "items_absent", "order"],
}
# Labels that must belong to the step's own agent (positive expectations).
SAME_AGENT_KEYS = {"active", "superseded", "rules", "edges", "items", "order"}


# --------------------------------------------------------------------------- IDL

class Field:
    def __init__(self, name, ftype, label, number, oneof=None, key=None, value=None):
        self.name, self.type, self.label, self.number = name, ftype, label, number
        self.oneof, self.key, self.value = oneof, key, value

    @property
    def repeated(self):
        return self.label == "repeated"

    @property
    def is_map(self):
        return self.label == "map"


class Message:
    def __init__(self, name):
        self.name, self.fields, self.oneofs = name, {}, {}


class Method:
    def __init__(self, name, req, resp, stream_out, opts):
        self.name, self.req, self.resp, self.stream_out, self.opts = name, req, resp, stream_out, opts

    @property
    def cli(self):
        return self.opts.get("cli", "")

    @property
    def input(self):
        return self.req[: -len("Request")] + "Input"

    @property
    def output(self):
        return self.resp if self.stream_out else self.resp[: -len("Response")] + "Output"

    @property
    def role(self):
        return self.opts.get("role", "ROLE_UNSPECIFIED")[len("ROLE_"):].lower()

    @property
    def phase(self):
        return self.opts.get("phase", "")


def upper_snake(name):
    return re.sub(r"(?<=[a-z0-9])(?=[A-Z])", "_", name).upper()


class IDL:
    def __init__(self):
        self.messages, self.enums, self.methods = {}, {}, {}
        self.by_cli = {}
        self.issues = []

    def enum_values(self, enum):
        """AMP-JSON spellings of an enum's values (lower case, prefix stripped, no unspecified)."""
        prefix = upper_snake(enum) + "_"
        out = []
        for v in self.enums[enum]:
            if not v.startswith(prefix):
                self.issues.append("enum %s value %s lacks prefix %s" % (enum, v, prefix))
                continue
            word = v[len(prefix):].lower()
            if word != "unspecified":
                out.append(word)
        return out


def tokenize_proto(text):
    text = re.sub(r"//[^\n]*", "", text)
    return re.findall(r'"(?:[^"\\]|\\.)*"|[A-Za-z_][A-Za-z0-9_.]*|\d+|[{}()\[\];=<>,:]', text)


def parse_idl(path=INTERFACES):
    src = open(path, encoding="utf-8").read()
    start = src.index("## 14. Full IDL")
    blocks = re.findall(r"```proto\n(.*?)```", src[start:], re.S)
    toks = tokenize_proto("\n".join(blocks))
    idl = IDL()
    pos = [0]

    def peek(k=0):
        return toks[pos[0] + k] if pos[0] + k < len(toks) else None

    def take(expect=None):
        t = toks[pos[0]]
        if expect is not None and t != expect:
            raise ValueError("IDL parse: expected %r, got %r near token %d" % (expect, t, pos[0]))
        pos[0] += 1
        return t

    def skip_statement():
        depth = 0
        while True:
            t = take()
            if t == "{":
                depth += 1
            elif t == "}":
                depth -= 1
                if depth == 0:
                    if peek() == ";":
                        take()
                    return
            elif t == ";" and depth == 0:
                return

    def parse_enum():
        take("enum")
        name = take()
        take("{")
        values = []
        while peek() != "}":
            if peek() in ("option", "reserved"):
                skip_statement()
                continue
            values.append(take())
            take("=")
            take()
            if peek() == "[":
                while take() != "]":
                    pass
            take(";")
        take("}")
        idl.enums[name] = values

    def parse_field(msg, label=None, oneof=None):
        if peek() == "map":
            take("map")
            take("<")
            key = take()
            take(",")
            value = take()
            take(">")
            name = take()
            take("=")
            num = int(take())
            take(";")
            msg.fields[name] = Field(name, "map", "map", num, oneof, key, value)
            return
        if peek() in ("optional", "repeated"):
            label = take()
        ftype = take()
        name = take()
        take("=")
        num = int(take())
        if peek() == "[":
            while take() != "]":
                pass
        take(";")
        msg.fields[name] = Field(name, ftype, label, num, oneof)
        if oneof:
            msg.oneofs.setdefault(oneof, []).append(name)

    def parse_message():
        take("message")
        msg = Message(take())
        take("{")
        while peek() != "}":
            t = peek()
            if t in ("reserved", "option"):
                skip_statement()
            elif t == "oneof":
                take("oneof")
                oname = take()
                take("{")
                while peek() != "}":
                    parse_field(msg, oneof=oname)
                take("}")
            elif t == "enum":
                parse_enum()
            elif t == "message":
                parse_message()
            else:
                parse_field(msg)
        take("}")
        idl.messages[msg.name] = msg

    def parse_opts():
        # option (op) = { key: value ... };
        opts = {}
        take("option")
        take("(")
        take()
        take(")")
        take("=")
        take("{")
        while peek() != "}":
            key = take()
            take(":")
            val = take()
            if val.startswith('"'):
                val = json.loads(val)
            elif val in ("true", "false"):
                val = val == "true"
            opts[key] = val
        take("}")
        take(";")
        return opts

    def parse_service():
        take("service")
        take()
        take("{")
        while peek() != "}":
            take("rpc")
            name = take()
            take("(")
            if peek() == "stream":
                take()
            req = take()
            take(")")
            take("returns")
            take("(")
            stream_out = False
            if peek() == "stream":
                take()
                stream_out = True
            resp = take()
            take(")")
            opts = {}
            if peek() == "{":
                take("{")
                while peek() != "}":
                    if peek() == "option":
                        opts.update(parse_opts())
                    else:
                        skip_statement()
                take("}")
            else:
                take(";")
            m = Method(name, req, resp, stream_out, opts)
            idl.methods[name] = m
            if m.cli in idl.by_cli:
                idl.issues.append("duplicate cli words %r" % m.cli)
            idl.by_cli[m.cli] = m
        take("}")

    while pos[0] < len(toks):
        t = peek()
        if t in ("syntax", "package", "import", "option"):
            skip_statement()
        elif t == "enum":
            parse_enum()
        elif t == "message":
            parse_message()
        elif t == "service":
            parse_service()
        elif t == "extend":
            skip_statement()
        else:
            raise ValueError("IDL parse: unexpected top-level token %r" % t)

    # Self-consistency (reported, not fatal: the validator still uses what parsed).
    for m in idl.methods.values():
        for msg in (m.input, m.output):
            if msg not in idl.messages:
                idl.issues.append("method %s: message %s not defined" % (m.name, msg))
        pf = m.opts.get("primary_field", "")
        if pf and m.input in idl.messages:
            # a field path of the input, dotted for a nested field ("rule.text"; interfaces §14.1)
            cur, ok = m.input, True
            for part in pf.split("."):
                msg = idl.messages.get(cur)
                if msg is None or part not in msg.fields:
                    ok = False
                    break
                cur = msg.fields[part].type
            if not ok:
                idl.issues.append("method %s (%s): primary_field %r is not a field path of %s"
                                  % (m.name, m.cli, pf, m.input))
    for msg in idl.messages.values():
        for f in msg.fields.values():
            for t in ([f.key, f.value] if f.is_map else [f.type]):
                if t not in SCALARS and t != TIMESTAMP and t not in idl.messages and t not in idl.enums:
                    idl.issues.append("%s.%s: unknown type %s" % (msg.name, f.name, t))
    return idl


# ------------------------------------------------------------- JSON Schema (subset)

class SchemaValidator:
    """Minimal JSON Schema 2020-12 validator: the keywords trace.schema.json uses.

    Supported: $ref (local #/$defs/...), type, enum, const, properties, required,
    additionalProperties (bool or schema), propertyNames, items, minItems, maxItems,
    oneOf (with a `t` discriminator shortcut), anyOf, minimum, maximum, minLength,
    maxLength, pattern, minProperties. Annotations are ignored.
    """

    KNOWN = {
        "$schema", "$id", "$ref", "$defs", "$comment", "title", "description", "examples",
        "type", "enum", "const", "properties", "required", "additionalProperties", "propertyNames",
        "items", "minItems", "maxItems", "oneOf", "anyOf", "minimum", "maximum", "minLength",
        "maxLength", "pattern", "minProperties", "default",
    }

    def __init__(self, schema):
        self.root = schema
        self.unknown = set()
        self._scan(schema)

    def _scan(self, s):
        if isinstance(s, dict):
            for k, v in s.items():
                if k not in self.KNOWN and not k.startswith("x-"):
                    self.unknown.add(k)
                if k in ("properties", "$defs"):
                    for sub in v.values():
                        self._scan(sub)
                elif k in ("items", "additionalProperties", "propertyNames"):
                    self._scan(v)
                elif k in ("oneOf", "anyOf"):
                    for sub in v:
                        self._scan(sub)

    def resolve(self, ref):
        if not ref.startswith("#/"):
            raise ValueError("only local $ref supported: %s" % ref)
        node = self.root
        for part in ref[2:].split("/"):
            node = node[part]
        return node

    @staticmethod
    def _type_ok(value, t):
        if t == "object":
            return isinstance(value, dict)
        if t == "array":
            return isinstance(value, list)
        if t == "string":
            return isinstance(value, str)
        if t == "boolean":
            return isinstance(value, bool)
        if t == "integer":
            return isinstance(value, int) and not isinstance(value, bool)
        if t == "number":
            return isinstance(value, (int, float)) and not isinstance(value, bool)
        if t == "null":
            return value is None
        raise ValueError("unknown type %s" % t)

    def errors(self, value, schema=None, path="$"):
        if schema is None:
            schema = self.root
        if schema is True:
            return []
        if schema is False:
            return ["%s: not allowed" % path]
        if "$ref" in schema:
            return self.errors(value, self.resolve(schema["$ref"]), path)
        errs = []
        if "type" in schema:
            types = schema["type"] if isinstance(schema["type"], list) else [schema["type"]]
            if not any(self._type_ok(value, t) for t in types):
                return ["%s: expected %s, got %s" % (path, "/".join(types), type(value).__name__)]
        if "const" in schema and value != schema["const"]:
            errs.append("%s: must be %r" % (path, schema["const"]))
        if "enum" in schema and value not in schema["enum"]:
            errs.append("%s: %r not in %s" % (path, value, schema["enum"]))
        if isinstance(value, str):
            if "minLength" in schema and len(value) < schema["minLength"]:
                errs.append("%s: shorter than %d" % (path, schema["minLength"]))
            if "maxLength" in schema and len(value) > schema["maxLength"]:
                errs.append("%s: longer than %d" % (path, schema["maxLength"]))
            if "pattern" in schema and not re.search(schema["pattern"], value):
                errs.append("%s: %r does not match %s" % (path, value, schema["pattern"]))
        if isinstance(value, (int, float)) and not isinstance(value, bool):
            if "minimum" in schema and value < schema["minimum"]:
                errs.append("%s: below %s" % (path, schema["minimum"]))
            if "maximum" in schema and value > schema["maximum"]:
                errs.append("%s: above %s" % (path, schema["maximum"]))
        if isinstance(value, list):
            if "minItems" in schema and len(value) < schema["minItems"]:
                errs.append("%s: fewer than %d items" % (path, schema["minItems"]))
            if "maxItems" in schema and len(value) > schema["maxItems"]:
                errs.append("%s: more than %d items" % (path, schema["maxItems"]))
            if "items" in schema:
                for i, item in enumerate(value):
                    errs += self.errors(item, schema["items"], "%s[%d]" % (path, i))
        if isinstance(value, dict):
            props = schema.get("properties", {})
            for r in schema.get("required", []):
                if r not in value:
                    errs.append("%s: missing required %r" % (path, r))
            if "minProperties" in schema and len(value) < schema["minProperties"]:
                errs.append("%s: fewer than %d properties" % (path, schema["minProperties"]))
            for k, v in value.items():
                sub = "%s.%s" % (path, k)
                if "propertyNames" in schema:
                    errs += self.errors(k, schema["propertyNames"], sub + " (name)")
                if k in props:
                    errs += self.errors(v, props[k], sub)
                elif "additionalProperties" in schema:
                    errs += self.errors(v, schema["additionalProperties"], sub)
        if "anyOf" in schema:
            branch_errs = [self.errors(value, b, path) for b in schema["anyOf"]]
            if all(branch_errs):
                errs.append("%s: matches no anyOf branch (%s)" % (path, "; ".join(e[0] for e in branch_errs)))
        if "oneOf" in schema:
            branches = [self.resolve(b["$ref"]) if "$ref" in b else b for b in schema["oneOf"]]
            disc = [b.get("properties", {}).get("t", {}).get("const") for b in branches]
            if isinstance(value, dict) and all(disc) and "t" in value:
                if value["t"] not in disc:
                    errs.append("%s: unknown step kind t=%r" % (path, value["t"]))
                else:
                    errs += self.errors(value, branches[disc.index(value["t"])], path)
            else:
                ok = [b for b in branches if not self.errors(value, b, path)]
                if len(ok) != 1:
                    errs.append("%s: matches %d oneOf branches (expected 1)" % (path, len(ok)))
        return errs


# ------------------------------------------------------------------ trace checks

def parse_time(s):
    if isinstance(s, int):
        return dt.datetime.fromtimestamp(s / 1000, dt.timezone.utc)
    s2 = s.replace("Z", "+00:00")
    m = re.match(r"^(.*T\d{2}:\d{2}:\d{2})(\.\d+)?(.*)$", s2)
    frac = (m.group(2) or ".0")[1:7].ljust(6, "0")
    return dt.datetime.fromisoformat(m.group(1) + "." + frac + m.group(3))


def parse_duration(s):
    m = DURATION_RE.match(s)
    n, unit = int(m.group(1)), m.group(2)
    return dt.timedelta(milliseconds=n * {"ms": 1, "s": 1000, "m": 60000, "h": 3600000, "d": 86400000}[unit])


def slugify(heading):
    s = heading.strip().lower()
    s = re.sub(r"[^\w\- ]", "", s)
    return s.replace(" ", "-")


_ANCHORS = {}


def doc_anchors(doc):
    if doc not in _ANCHORS:
        path = os.path.join(DOCS, doc)
        anchors = set()
        if os.path.exists(path):
            in_code = False
            for line in open(path, encoding="utf-8"):
                if line.startswith("```"):
                    in_code = not in_code
                if not in_code and line.startswith("#"):
                    anchors.add(slugify(line.lstrip("#")))
        else:
            anchors = None
        _ANCHORS[doc] = anchors
    return _ANCHORS[doc]


class FileReport:
    def __init__(self, path):
        self.path = path
        self.errors = []
        self.steps = 0
        self.kinds = {}
        self.queries = 0
        self.recall_queries = 0
        self.labels = 0
        self.assumed = 0
        self.later_phase = 0
        self.meta = {}

    def err(self, line, msg):
        self.errors.append("%s:%d: %s" % (os.path.relpath(self.path, FIXTURES), line, msg))


class TraceChecker:
    def __init__(self, idl, schema_validator):
        self.idl = idl
        self.sv = schema_validator
        self.error_codes = idl.enum_values("ErrorCode")

    # ---- generic value checking against IDL types ------------------------------------

    def check_value(self, value, ftype, path, rep, line, ctx, field=None, allow_matchers=False):
        """Check one JSON value against a proto type (not repeated). ctx collects $ref uses."""
        if isinstance(value, dict) and len(value) == 1 and next(iter(value)).startswith("$"):
            return self.check_matcher(value, ftype, path, rep, line, ctx, field, allow_matchers)
        if value is None:
            if field is not None and (field.label == "optional" or field.type in self.idl.messages
                                      or field.type == TIMESTAMP):
                return
            rep.err(line, "%s: null for non-optional field" % path)
            return
        if ftype == "string":
            if not isinstance(value, str):
                rep.err(line, "%s: expected string" % path)
        elif ftype == "bytes":
            if not isinstance(value, str):
                rep.err(line, "%s: expected base64 string" % path)
        elif ftype == "bool":
            if not isinstance(value, bool):
                rep.err(line, "%s: expected boolean" % path)
        elif ftype in ("float", "double"):
            if not isinstance(value, (int, float)) or isinstance(value, bool):
                rep.err(line, "%s: expected number" % path)
        elif ftype in SCALARS:
            if not isinstance(value, int) or isinstance(value, bool):
                rep.err(line, "%s: expected integer" % path)
            elif ftype.startswith("uint") and value < 0:
                rep.err(line, "%s: negative value for %s" % (path, ftype))
        elif ftype == TIMESTAMP:
            if isinstance(value, int) and not isinstance(value, bool):
                return
            if not isinstance(value, str) or not TIME_RE.match(value):
                rep.err(line, "%s: expected RFC 3339 time or Unix milliseconds" % path)
            elif allow_matchers and not TIME_OUT_RE.match(value):
                rep.err(line, "%s: expected time in AMP-JSON output form (UTC, milliseconds)" % path)
        elif ftype in self.idl.enums:
            allowed = self.idl.enum_values(ftype)
            if not isinstance(value, str) or value not in allowed:
                rep.err(line, "%s: %r is not an AMP-JSON value of %s %s" % (path, value, ftype, allowed))
        elif ftype in self.idl.messages:
            if not isinstance(value, dict):
                rep.err(line, "%s: expected object (%s)" % (path, ftype))
                return
            self.check_message(value, ftype, path, rep, line, ctx, allow_matchers)
        else:
            rep.err(line, "%s: unknown IDL type %s" % (path, ftype))

    def check_field(self, value, field, path, rep, line, ctx, allow_matchers=False):
        if isinstance(value, dict) and len(value) == 1 and next(iter(value)).startswith("$"):
            # A matcher in place of a whole repeated or map field ($len, $contains).
            return self.check_matcher(value, field.type, path, rep, line, ctx, field, allow_matchers)
        if field.is_map:
            if not isinstance(value, dict):
                rep.err(line, "%s: expected object (map)" % path)
                return
            for k, v in value.items():
                self.check_value(v, field.value, "%s[%s]" % (path, k), rep, line, ctx, None, allow_matchers)
        elif field.repeated:
            if not isinstance(value, list):
                rep.err(line, "%s: expected array (repeated %s)" % (path, field.type))
                return
            for i, v in enumerate(value):
                self.check_value(v, field.type, "%s[%d]" % (path, i), rep, line, ctx, None, allow_matchers)
        else:
            self.check_value(value, field.type, path, rep, line, ctx, field, allow_matchers)

    def check_message(self, obj, mname, path, rep, line, ctx, allow_matchers=False):
        msg = self.idl.messages[mname]
        for k, v in obj.items():
            if k not in msg.fields:
                rep.err(line, "%s.%s: no field %r in %s" % (path, k, k, mname))
                continue
            self.check_field(v, msg.fields[k], "%s.%s" % (path, k), rep, line, ctx, allow_matchers)
        for oname, members in msg.oneofs.items():
            present = [m for m in members if m in obj and obj[m] is not None]
            if len(present) > 1:
                rep.err(line, "%s: oneof %s has several members set: %s" % (path, oname, present))

    def check_matcher(self, value, ftype, path, rep, line, ctx, field, allow_matchers):
        (op, arg), = value.items()
        if op == "$ref":
            if not isinstance(arg, str) or not LABEL_RE.match(arg):
                rep.err(line, "%s: $ref needs a label" % path)
            else:
                ctx.setdefault("refs", []).append((arg, path))
            if ftype not in ("string",) and not (field is not None and field.is_map and field.value == "string"):
                rep.err(line, "%s: $ref used for a non-string field (%s)" % (path, ftype))
            return
        if not allow_matchers:
            rep.err(line, "%s: matcher %s is only allowed in expectations" % (path, op))
            return
        repeated = field is not None and (field.repeated or field.is_map)
        if op == "$len":
            if not isinstance(arg, int) or arg < 0:
                rep.err(line, "%s: $len needs a non-negative integer" % path)
            if not repeated and ftype != "string":
                rep.err(line, "%s: $len on a non-list field" % path)
        elif op in ("$le", "$ge"):
            if not isinstance(arg, (int, float)) or isinstance(arg, bool):
                rep.err(line, "%s: %s needs a number" % (path, op))
        elif op == "$ne":
            pass
        elif op == "$in":
            if not isinstance(arg, list) or not arg:
                rep.err(line, "%s: $in needs a non-empty array" % path)
            else:
                for i, v in enumerate(arg):
                    self.check_value(v, ftype, "%s.$in[%d]" % (path, i), rep, line, ctx, None, True)
        elif op in ("$has", "$lacks"):
            if ftype != "string" or repeated or not isinstance(arg, str) or not arg:
                rep.err(line, "%s: %s needs a non-empty string and a string field" % (path, op))
        elif op == "$contains":
            if not repeated:
                rep.err(line, "%s: $contains on a non-list field" % path)
            else:
                self.check_value(arg, field.type if not field.is_map else field.value,
                                 path + ".$contains", rep, line, ctx, None, True)
        else:
            rep.err(line, "%s: unknown matcher %s" % (path, op))

    def check_response_path(self, p, out_msg, rep, line, what):
        parts = p.split(".")
        roots = {"data": out_msg, "error": "Error", "meta": "ResponseMeta"}
        if parts[0] not in roots or roots[parts[0]] is None:
            rep.err(line, "%s %r: must start with data., error. or meta." % (what, p))
            return
        cur, repeated = roots[parts[0]], False
        for part in parts[1:]:
            if part.isdigit():
                if not repeated:
                    rep.err(line, "%s %r: index into a non-list" % (what, p))
                    return
                repeated = False
                continue
            if cur not in self.idl.messages or part not in self.idl.messages[cur].fields:
                rep.err(line, "%s %r: no field %r in %s" % (what, p, part, cur))
                return
            f = self.idl.messages[cur].fields[part]
            cur, repeated = (f.value if f.is_map else f.type), f.repeated

    # ---- one file -----------------------------------------------------------------------

    def check_file(self, path):
        rep = FileReport(path)
        try:
            raw = open(path, encoding="utf-8").read()
        except OSError as e:
            rep.err(0, str(e))
            return rep
        if raw and not raw.endswith("\n"):
            rep.err(0, "file does not end with a newline")
        lines = raw.split("\n")[:-1] if raw.endswith("\n") else raw.split("\n")
        labels = {}          # label -> {"agent", "kind", "phase", "line", "op"}
        agents = {}          # agent id -> line created
        ids = {}             # step id -> (line, kind)
        now = None
        meta = None
        file_phase = "P1a"
        for n, text in enumerate(lines, start=1):
            if not text.strip():
                rep.err(n, "empty line")
                continue
            try:
                step = json.loads(text)
            except json.JSONDecodeError as e:
                rep.err(n, "invalid JSON: %s" % e)
                continue
            for e in self.sv.errors(step):
                rep.err(n, "schema: %s" % e)
            if not isinstance(step, dict) or "t" not in step:
                continue
            t = step["t"]
            if n == 1:
                if t != "meta":
                    rep.err(n, "the first line must be the meta line")
                else:
                    meta = step
                    rep.meta = step
                    file_phase = step.get("phase", "P1a")
                    self.check_meta(step, rep, n)
                continue
            if t == "meta":
                rep.err(n, "meta line only allowed first")
                continue
            rep.steps += 1
            rep.kinds[t] = rep.kinds.get(t, 0) + 1
            if step.get("assumed"):
                rep.assumed += 1
            phase = step.get("phase", file_phase)
            if phase in PHASES and file_phase in PHASES and PHASES.index(phase) < PHASES.index(file_phase):
                rep.err(n, "step phase %s is earlier than the file's %s" % (phase, file_phase))
            later = phase != file_phase
            if later:
                rep.later_phase += 1
            if "mode" in step and meta and step["mode"] not in meta.get("modes", []):
                rep.err(n, "mode %r is not one of the file's modes %s" % (step["mode"], meta.get("modes")))
            sid = step.get("id")
            if sid is not None:
                if sid in ids:
                    rep.err(n, "duplicate step id %r (first on line %d)" % (sid, ids[sid][0]))
                ids[sid] = (n, t)
            if t in READ_STEPS:
                rep.queries += 1
                if t == "recall":
                    rep.recall_queries += 1

            # clock
            if t == "clock":
                at = parse_time(step["at"]) if isinstance(step.get("at"), str) and TIME_RE.match(step["at"]) else None
                if at is not None:
                    if now is not None and at < now:
                        rep.err(n, "clock goes backwards: %s < %s" % (step["at"], now.isoformat()))
                    now = at
                continue
            if now is None:
                rep.err(n, "step %r before the first clock step" % t)
            if t == "advance":
                if isinstance(step.get("by"), str) and DURATION_RE.match(step["by"]) and now is not None:
                    now = now + parse_duration(step["by"])
                continue

            # agents
            agent = step.get("agent")
            if t == "agent":
                aid = step.get("create")
                if aid in agents:
                    rep.err(n, "agent %r created twice" % aid)
                agents[aid] = n
            elif agent is not None and agent not in agents and (step.get("expect") or {}).get("error") != "not_found":
                # naming an agent that was never created is allowed only to assert not_found
                rep.err(n, "agent %r used before it is created" % agent)
            cred = step.get("cred")
            if isinstance(cred, dict) and "agent" in cred and cred["agent"] not in agents:
                rep.err(n, "cred agent %r used before it is created" % cred["agent"])
            if isinstance(cred, dict) and "token" in cred:
                self.use_label(cred["token"], labels, rep, n, phase, "cred.token")

            if t in ("settle",):
                continue
            if t == "expect_tier":
                for lab, tier in step.get("labels", {}).items():
                    self.use_label(lab, labels, rep, n, phase, "labels", agent=agent)
                    if tier not in self.idl.enum_values("Tier"):
                        rep.err(n, "labels.%s: %r is not a Tier value" % (lab, tier))
                continue
            if t == "expect_appraisal":
                for lab in step.get("labels", {}):
                    self.use_label(lab, labels, rep, n, phase, "labels", agent=agent)
                continue

            # the operation
            op = STEP_OPS.get(t) if t != "op" else step.get("op")
            method = self.idl.by_cli.get(op)
            if method is None:
                rep.err(n, "operation %r is not in the IDL (service AgentMemory cli words)" % op)
                continue
            if method.phase in PHASES and phase in PHASES and PHASES.index(method.phase) > PHASES.index(phase):
                rep.err(n, "operation %r is phase %s; mark the step \"phase\": \"%s\" or later"
                        % (op, method.phase, method.phase))
            if method.role == "agent" and t not in ("agent",) and agent is None:
                rep.err(n, "operation %r is agent-scoped: the step needs \"agent\"" % op)
            ctx = {}
            # input
            inp = self.step_input(step, t)
            if inp is not None:
                if method.input not in self.idl.messages:
                    rep.err(n, "no input message %s for %r" % (method.input, op))
                else:
                    self.check_message(inp, method.input, "input", rep, n, ctx)
            if "meta" in step:
                if "agent" in step["meta"]:
                    rep.err(n, "meta.agent: name the store with the step's \"agent\" field")
                self.check_message(step["meta"], "RequestMeta", "meta", rep, n, ctx)
            for lab, p in ctx.get("refs", []):
                self.use_label(lab, labels, rep, n, phase, p)

            # expectations
            exp = step.get("expect")
            if exp is not None:
                self.check_expect(exp, t, method, step, labels, ids, rep, n, phase, agent)

            # label definitions
            new = []
            if "label" in step:
                if t not in LABEL_PATHS:
                    rep.err(n, "\"label\" is not allowed on %r steps (use bind)" % t)
                else:
                    kind = "rule" if t == "rule" else self.kind_of(step, t)
                    new.append((step["label"], kind))
            for lab, p in step.get("bind", {}).items():
                self.check_response_path(p, method.output if method.output in self.idl.messages else None,
                                         rep, n, "bind path")
                expects_error = exp is not None and "error" in exp
                if expects_error != p.startswith("error."):
                    rep.err(n, "bind %r: an error step binds from error.*, a successful one from data. or meta." % lab)
                new.append((lab, "bound"))
            if t == "capture":
                for lab in step.get("labels", []):
                    if lab is not None:
                        new.append((lab, "event"))
            for lab, kind in new:
                if lab in labels:
                    rep.err(n, "label %r defined twice (first on line %d)" % (lab, labels[lab]["line"]))
                    continue
                if exp is not None and "error" in exp and kind != "bound":
                    rep.err(n, "label %r defined on a step that expects an error" % lab)
                labels[lab] = {"agent": agent, "kind": kind, "phase": phase, "line": n, "op": op}
        if meta is None:
            rep.err(1, "missing meta line")
        rep.labels = len(labels)
        return rep

    @staticmethod
    def step_input(step, t):
        if t == "agent":
            inp = {"agent_id": step.get("create")}
            if "display_name" in step:
                inp["display_name"] = step["display_name"]
            if "settings" in step:
                inp["settings"] = step["settings"]
            return inp
        if t == "rule":
            return {"rule": step.get("rule", {})}
        return step.get("input")

    @staticmethod
    def kind_of(step, t):
        if t == "remember":
            return step.get("input", {}).get("kind", "fact")
        if t == "revise":
            rep = step.get("input", {}).get("replacement") or {}
            return rep.get("kind", "fact")
        return None

    def use_label(self, lab, labels, rep, n, phase, where, agent=None, same_agent=False):
        if isinstance(lab, str) and lab.startswith("triple:"):
            if not TRIPLE_RE.match(lab):
                rep.err(n, "%s: malformed triple matcher %r" % (where, lab))
            return None
        if lab not in labels:
            rep.err(n, "%s: label %r is not defined earlier in this file" % (where, lab))
            return None
        info = labels[lab]
        if PHASES.index(info["phase"]) > PHASES.index(phase):
            rep.err(n, "%s: label %r is defined by a %s step, used by a %s step" % (where, lab, info["phase"], phase))
        if same_agent and agent is not None and info["agent"] is not None and info["agent"] != agent:
            rep.err(n, "%s: label %r belongs to agent %r, not %r" % (where, lab, info["agent"], agent))
        return info

    def check_expect(self, exp, t, method, step, labels, ids, rep, n, phase, agent):
        ctx = {}
        out = method.output if method.output in self.idl.messages else None
        if "error" in exp and exp["error"] not in self.error_codes:
            rep.err(n, "expect.error: %r is not an ErrorCode value" % exp["error"])
        if "candidates" in exp and exp.get("error") != "ambiguous":
            rep.err(n, "expect.candidates only with error ambiguous")
        if "data" in exp:
            if out is None:
                rep.err(n, "expect.data: %r has no output message" % method.cli)
            else:
                self.check_message(exp["data"], out, "expect.data", rep, n, ctx, allow_matchers=True)
        if "meta" in exp:
            self.check_message(exp["meta"], "ResponseMeta", "expect.meta", rep, n, ctx, allow_matchers=True)
        for key in ("same_response_as", "etag_same_as", "etag_differs_from"):
            if key in exp and exp[key] not in ids:
                rep.err(n, "expect.%s: step id %r is not defined earlier" % (key, exp[key]))
        for lab, p in ctx.get("refs", []):
            self.use_label(lab, labels, rep, n, phase, p)
        for key in LABEL_LIST_KEYS.get(t, []):
            for lab in exp.get(key, []):
                self.use_label(lab, labels, rep, n, phase, "expect." + key, agent, key in SAME_AGENT_KEYS)
                if key in ("rules", "rules_absent") and lab in labels and labels[lab]["kind"] != "rule":
                    rep.err(n, "expect.%s: label %r is not a rule" % (key, lab))
        if t == "recall":
            for lab, grade in exp.get("active", {}).items():
                info = self.use_label(lab, labels, rep, n, phase, "expect.active", agent, True)
                if info and info["kind"] == "rule":
                    rep.err(n, "expect.active.%s: rules are never in R* (evaluation §3); use expect.rules" % lab)
                if info and info["kind"] in GRADE_BY_KIND and GRADE_BY_KIND[info["kind"]] != grade:
                    rep.err(n, "expect.active.%s: grade %s, but kind %s has authority grade %d"
                            % (lab, grade, info["kind"], GRADE_BY_KIND[info["kind"]]))
            overlap = set(exp.get("active", {})) & (set(exp.get("superseded", [])) | set(exp.get("absent", [])))
            if overlap:
                rep.err(n, "expect: labels both active and excluded: %s" % sorted(overlap))
            for i, c in enumerate(exp.get("conflicts", [])):
                self.check_conflict(c, labels, rep, n, phase, agent, "expect.conflicts[%d]" % i)
        if t == "check":
            for i, c in enumerate(exp.get("conflicts", [])):
                self.check_conflict(c, labels, rep, n, phase, agent, "expect.conflicts[%d]" % i)
            if "verdict" in exp and exp["verdict"] not in self.idl.enum_values("Verdict"):
                rep.err(n, "expect.verdict: %r is not a Verdict value" % exp["verdict"])
            if exp.get("verdict") == "clear" and (exp.get("truncated") or exp.get("unresolved")):
                rep.err(n, "expect: a truncated or unresolved check can never be clear")
        if t == "about":
            if "entity" in exp:
                self.check_message(exp["entity"], "Node", "expect.entity", rep, n, ctx, allow_matchers=True)
            sections = self.idl.enum_values("AboutSection")
            for sec, sp in exp.get("sections", {}).items():
                if sec not in sections:
                    rep.err(n, "expect.sections.%s: not an AboutSection value" % sec)
                for key in ("includes", "excludes"):
                    for lab in sp.get(key, []):
                        self.use_label(lab, labels, rep, n, phase, "expect.sections.%s.%s" % (sec, key),
                                       agent, key == "includes")
                for lab, d in sp.get("direction", {}).items():
                    self.use_label(lab, labels, rep, n, phase, "expect.sections.%s.direction" % sec, agent, True)
                    if d not in ("out", "in"):
                        rep.err(n, "expect.sections.%s.direction.%s: out or in" % (sec, lab))
        if t == "get":
            for lab, fields in exp.get("memories", {}).items():
                self.use_label(lab, labels, rep, n, phase, "expect.memories", agent)
                self.check_message(fields, "Memory", "expect.memories.%s" % lab, rep, n, ctx, allow_matchers=True)
            for lab, p in ctx.get("refs", []):
                self.use_label(lab, labels, rep, n, phase, p)

    def check_conflict(self, c, labels, rep, n, phase, agent, where):
        info = self.use_label(c.get("rule"), labels, rep, n, phase, where + ".rule", agent, True)
        if info and info["kind"] != "rule":
            rep.err(n, "%s.rule: label %r is not a rule" % (where, c.get("rule")))
        if "severity" in c and c["severity"] not in self.idl.enum_values("Severity"):
            rep.err(n, "%s.severity: %r is not a Severity value" % (where, c["severity"]))
        conflict = self.idl.messages["Conflict"].fields
        for k in c:
            if k not in conflict:
                rep.err(n, "%s: no field %r in Conflict" % (where, k))

    def check_meta(self, m, rep, n):
        base = os.path.basename(rep.path)
        if base.endswith(".jsonl") and m.get("name") != base[: -len(".jsonl")]:
            rep.err(n, "meta.name %r differs from the file name %r" % (m.get("name"), base))
        for ref in m.get("spec", []):
            doc, _, anchor = ref.partition("#")
            anchors = doc_anchors(doc)
            if anchors is None:
                rep.err(n, "spec: no document docs/%s" % doc)
            elif anchor and anchor not in anchors:
                rep.err(n, "spec: no heading #%s in docs/%s" % (anchor, doc))
        gen = m.get("generated_by")
        if gen and not os.path.exists(os.path.join(FIXTURES, gen)):
            rep.err(n, "generated_by: %s does not exist" % gen)


# --------------------------------------------------------------------------- main

def regenerate_check(rep):
    gen = rep.meta.get("generated_by")
    if not gen:
        return
    spec = importlib.util.spec_from_file_location("fx_gen_%d" % abs(hash(gen)), os.path.join(FIXTURES, gen))
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    outputs = mod.build()
    name = os.path.basename(rep.path)
    if name not in outputs:
        rep.err(0, "%s does not produce %s" % (gen, name))
        return
    expected = "".join(line + "\n" for line in outputs[name])
    if open(rep.path, encoding="utf-8").read() != expected:
        rep.err(0, "differs from the output of %s: regenerate it" % gen)


def main(argv=None):
    ap = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    ap.add_argument("files", nargs="*", help="trace files (default: traces/*.jsonl)")
    ap.add_argument("--no-regen", action="store_true", help="skip comparing generated traces with their generator")
    ap.add_argument("-q", "--quiet", action="store_true", help="print errors and the totals only")
    args = ap.parse_args(argv)

    idl = parse_idl()
    schema = json.load(open(SCHEMA, encoding="utf-8"))
    sv = SchemaValidator(schema)
    if sv.unknown:
        print("schema uses keywords this validator does not implement: %s" % sorted(sv.unknown))
        return 1
    checker = TraceChecker(idl, sv)
    files = args.files or sorted(
        os.path.join(TRACES, f) for f in os.listdir(TRACES) if f.endswith(".jsonl"))

    print("IDL: %d messages, %d enums, %d methods (%d P1a or earlier)" % (
        len(idl.messages), len(idl.enums), len(idl.methods),
        sum(1 for m in idl.methods.values() if m.phase in ("P0", "P1a"))))
    for issue in idl.issues:
        print("  IDL note: %s" % issue)

    reports = []
    for f in files:
        rep = checker.check_file(f)
        if not args.no_regen and not rep.errors:
            regenerate_check(rep)
        reports.append(rep)

    total = {"steps": 0, "queries": 0, "recall": 0, "labels": 0, "assumed": 0, "later": 0}
    width = max(len(os.path.basename(r.path)) for r in reports) if reports else 10
    if not args.quiet:
        print("\n%-*s  %-5s %-4s %6s %7s %6s %6s %7s %5s  %s" % (
            width, "file", "suite", "phase", "steps", "queries", "recall", "labels", "assumed", "later", "result"))
    for r in reports:
        for k, v in (("steps", r.steps), ("queries", r.queries), ("recall", r.recall_queries),
                     ("labels", r.labels), ("assumed", r.assumed), ("later", r.later_phase)):
            total[k] += v
        if not args.quiet:
            print("%-*s  %-5s %-4s %6d %7d %6d %6d %7d %5d  %s" % (
                width, os.path.basename(r.path), r.meta.get("suite", "?"), r.meta.get("phase", "?"),
                r.steps, r.queries, r.recall_queries, r.labels, r.assumed, r.later_phase,
                "ok" if not r.errors else "FAIL (%d)" % len(r.errors)))
        for e in r.errors[:50]:
            print("  " + e)
        if len(r.errors) > 50:
            print("  ... %d more" % (len(r.errors) - 50))
    failed = sum(1 for r in reports if r.errors)
    print("\n%d files, %d steps, %d queries (%d recall), %d labels, %d assumed expectations, "
          "%d steps for a later phase: %s" % (
              len(reports), total["steps"], total["queries"], total["recall"], total["labels"],
              total["assumed"], total["later"], "all pass" if not failed else "%d file(s) FAIL" % failed))
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())
