#!/usr/bin/env python3
"""Generate traces/s03_importance_p1b.jsonl (S3, round 25): does importance (factor I) help ranking
where importance has evidence, without overriding relevance?

One agent's store of a software team: 24 components, each with one evidence-backed event (a host's
captured outcome: an incident, a revert, a CI failure or a rejected review, with stakes; or a
person's correction or praise) and two plain notes about the same component. Every memory is written
at system trust (the plain notes by an admin client asserting system trust), so trust `T` is equal
and only `I` separates them. 36 graded queries in two subsets:

* `tie` (24): the query names the component and the activity, which the event and a plain note
  share about equally. The event is graded 3 (the lesson the agent must not miss: what went wrong
  or what a person said), the two notes 1. Importance should break these near-ties.
* `relevance` (12): the query uses words only one plain note has (a specific detail), so the note is
  graded 3 and the event 1. Importance must not lift the event over the clearly relevant note.

The bench reports NDCG@k and recall@k per subset; compare `--tune ni=1` (rank without I). The file
also carries the large P1a corpus's lesson: a store with no evidence ranks the same with and without
I (the S3 P1a corpus, measured by the bench). Deterministic, standard library only.
"""

import json
import os

GEN = "tools/gen_importance.py"
AGENT = "agt_s3_imp"
SPEC = [
    "agent-memory-evaluation.md#4-deterministic-quality-suites",
    "agent-memory-recall.md#32-fusion-and-multipliers",
    "agent-memory-model.md#4-appraisal-and-salience",
]

# (component, activity, event kind, event text, plain note A (shares the activity), plain note B
#  (a specific detail), detail query words)
TOPICS = [
    ("Billing_Service", "deploy", "incident", "Billing_Service deploy caused a production incident: invoices were double charged for 40 minutes",
     "Billing_Service deploy runs every Tuesday after the release train", "Billing_Service stores invoices in the ledger schema with daily partitions", "ledger schema daily partitions"),
    ("Auth_Gateway", "migration", "revert", "Auth_Gateway migration was reverted after tokens from the old issuer were rejected",
     "Auth_Gateway migration to the new issuer is tracked in the platform board", "Auth_Gateway rotates its signing keys every ninety days through the vault job", "signing keys ninety days vault"),
    ("Search_Indexer", "reindex", "ci", "Search_Indexer reindex failed CI on main: the shard mapping test timed out",
     "Search_Indexer reindex is scheduled for the weekend maintenance window", "Search_Indexer keeps synonyms in a YAML file owned by the relevance team", "synonyms YAML relevance team"),
    ("Payments_API", "retry", "review", "Payments_API retry change was rejected in review: retries must be idempotent with a request key",
     "Payments_API retry logic lives in the client middleware package", "Payments_API exposes a sandbox environment for partner onboarding", "sandbox partner onboarding"),
    ("Mobile_App", "release", "feedback-", "Dana corrected me: Mobile_App release notes must never mention unreleased features",
     "Mobile_App release notes are drafted in the shared product doc", "Mobile_App uses the design tokens package for colors and spacing", "design tokens colors spacing"),
    ("Data_Pipeline", "backfill", "incident", "Data_Pipeline backfill overloaded the warehouse and paged the on-call for two hours",
     "Data_Pipeline backfill jobs are launched from the orchestration console", "Data_Pipeline writes parquet files compressed with zstd level three", "parquet zstd level three"),
    ("Cache_Cluster", "upgrade", "revert", "Cache_Cluster upgrade was reverted when eviction storms hit the checkout path",
     "Cache_Cluster upgrade to the next major version is planned this quarter", "Cache_Cluster runs on memory optimized nodes in three zones", "memory optimized nodes three zones"),
    ("Notification_Worker", "refactor", "feedback+", "Priya praised the Notification_Worker refactor: the queue code is finally readable",
     "Notification_Worker refactor split the email and push senders", "Notification_Worker throttles push messages to five per user per hour", "throttles push five per hour"),
    ("Reporting_DB", "vacuum", "incident", "Reporting_DB vacuum locked the dashboards table and froze every report for an hour",
     "Reporting_DB vacuum settings are kept in the database runbook", "Reporting_DB replicas lag about two seconds behind the primary", "replicas lag two seconds primary"),
    ("Feature_Flags", "cleanup", "ci", "Feature_Flags cleanup broke CI on main: a removed flag was still read by the checkout tests",
     "Feature_Flags cleanup happens at the end of every sprint", "Feature_Flags are evaluated locally with a cached ruleset refreshed each minute", "cached ruleset refreshed each minute"),
    ("Edge_Proxy", "config", "revert", "Edge_Proxy config change was reverted after it dropped websocket upgrades",
     "Edge_Proxy config is generated from the routes repository", "Edge_Proxy terminates TLS with certificates from the internal authority", "terminates TLS certificates internal authority"),
    ("User_Profile", "schema", "review", "User_Profile schema change was rejected in review: personal fields need the privacy team's sign off",
     "User_Profile schema changes go through the migrations folder", "User_Profile avatars are resized by an image service before storage", "avatars resized image service"),
    ("Checkout_Flow", "experiment", "feedback-", "Marco corrected me: Checkout_Flow experiments must never run during the holiday freeze",
     "Checkout_Flow experiment results are reviewed in the growth sync", "Checkout_Flow supports guest purchases without an account", "guest purchases without account"),
    ("Metrics_Agent", "rollout", "incident", "Metrics_Agent rollout leaked file handles and crashed hosts in the eu region",
     "Metrics_Agent rollout follows the staged canary plan", "Metrics_Agent ships histograms with exponential buckets", "histograms exponential buckets"),
    ("Docs_Site", "redesign", "feedback+", "Lena praised the Docs_Site redesign: support tickets about setup dropped by half",
     "Docs_Site redesign moved the guides into a sidebar", "Docs_Site is built by a static generator on every merge", "static generator every merge"),
    ("Queue_Broker", "failover", "incident", "Queue_Broker failover lost unacknowledged messages and orders had to be replayed",
     "Queue_Broker failover is tested in the quarterly drill", "Queue_Broker partitions topics by tenant identifier", "partitions topics tenant identifier"),
    ("Image_Service", "resize", "ci", "Image_Service resize change failed CI: the golden thumbnails differed by one pixel",
     "Image_Service resize uses the lanczos filter by default", "Image_Service caches originals in object storage for thirty days", "originals object storage thirty days"),
    ("Admin_Console", "permissions", "review", "Admin_Console permissions change was rejected in review: support staff must not see payment details",
     "Admin_Console permissions are defined as roles in the policy file", "Admin_Console has a dark mode toggle in the header", "dark mode toggle header"),
    ("Scheduler", "timezone", "revert", "Scheduler timezone fix was reverted because recurring jobs ran twice after daylight saving",
     "Scheduler timezone handling converts every cron to UTC", "Scheduler stores job history for ninety days in the audit table", "job history audit table"),
    ("Analytics_SDK", "upgrade", "feedback-", "Omar corrected me: Analytics_SDK upgrades must wait for the legal review of tracking changes",
     "Analytics_SDK upgrade notes are posted in the mobile channel", "Analytics_SDK batches events and flushes every thirty seconds", "batches events flushes thirty seconds"),
    ("Inventory_Sync", "batch", "incident", "Inventory_Sync batch wrote negative stock counts and oversold three products",
     "Inventory_Sync batch runs nightly against the supplier feeds", "Inventory_Sync matches products by barcode and supplier code", "barcode supplier code"),
    ("Chat_Widget", "launch", "feedback+", "Sofia praised the Chat_Widget launch: response times for customers improved a lot",
     "Chat_Widget launch was announced in the company newsletter", "Chat_Widget loads lazily after the page becomes interactive", "loads lazily page interactive"),
    ("Backup_Job", "restore", "ci", "Backup_Job restore test failed on main: the snapshot checksum did not match",
     "Backup_Job restore drills are logged in the reliability tracker", "Backup_Job encrypts snapshots with a per tenant key", "encrypts snapshots per tenant key"),
    ("Rate_Limiter", "tuning", "revert", "Rate_Limiter tuning was reverted after legitimate partners were throttled at peak",
     "Rate_Limiter tuning is done with the traffic replay tool", "Rate_Limiter keeps counters in a sliding window per API key", "sliding window per API key"),
]

OUTCOME = {
    "incident": ("incident", "failure", 0.9),
    "revert": ("revert", "reverted", 0.8),
    "ci": ("ci", "failure", 0.7),
    "review": ("review", "rejected", 0.6),
}


def build():
    lines = []
    add = lambda d: lines.append(json.dumps(d, ensure_ascii=False, separators=(",", ":")))
    add({
        "t": "meta", "suite": "S3", "name": "s03_importance_p1b", "phase": "P1b", "modes": ["settle"], "spec": SPEC,
        "description": "Importance on a store with evidence: 24 components, each with one evidence-backed event (a captured incident, revert, CI failure or rejected review with stakes, or a person's correction or praise) and two plain notes, all at system trust. 24 `importance` queries (the event and a note share the words; the event is the answer) and 12 `importance_guard` queries (a detail only a note has; the note is the answer). Compare with `--tune ni=1`: I should raise the `importance` subset and leave `importance_guard` unchanged.",
        "gates": {"ndcg@10_importance_with_I_minus_without": "reported, not gated", "ndcg@10_importance_guard_with_I_minus_without": "reported, not gated"},
        "metrics": {"k": 10},
        "generated_by": GEN,
    })
    add({"t": "clock", "at": "2026-06-01T09:00:00.000Z"})
    add({"t": "agent", "create": AGENT, "display_name": "S3 importance agent"})
    sysmeta = {"content_trust": "system"}
    for i, (comp, act, kind, ev, note_a, note_b, _) in enumerate(TOPICS):
        n = "%02d" % (i + 1)
        add({"t": "remember", "agent": AGENT, "label": "a" + n, "cred": "admin", "meta": sysmeta,
             "input": {"text": note_a, "kind": "event", "about": [comp]}})
        add({"t": "remember", "agent": AGENT, "label": "b" + n, "cred": "admin", "meta": sysmeta,
             "input": {"text": note_b, "kind": "fact", "about": [comp]}})
        if kind in OUTCOME:
            src, outcome, stakes = OUTCOME[kind]
            event = {"outcome": {"source_kind": src, "outcome": outcome, "summary": ev, "about": [comp], "stakes": stakes}}
            meta = sysmeta
        else:
            polarity = "praise" if kind.endswith("+") else "correction"
            who = ev.split()[0]
            event = {"feedback": {"polarity": polarity, "strength": 0.8, "text": ev,
                                  "author": {"name": who, "kind": "person"}}}
            meta = {"content_trust": "person"}
        add({"t": "capture", "id": "cap" + n, "agent": AGENT, "cred": "admin", "meta": meta, "labels": ["e" + n],
             "input": {"events": [event]}, "expect": {"data": {"accepted": [{"event": 0, "stage": "received"}]}}})
        add({"t": "advance", "by": "1h"})
    add({"t": "advance", "by": "1d"})
    for i, (comp, act, *_rest) in enumerate(TOPICS):
        n = "%02d" % (i + 1)
        add({"t": "recall", "id": "tie" + n, "agent": AGENT, "subset": "importance",
             "input": {"query": "%s %s" % (comp.replace("_", " "), act), "k": 10},
             "expect": {"active": {"e" + n: 3}}})
    for i, (comp, *_mid, detail) in enumerate(TOPICS):
        if i % 2:
            continue
        n = "%02d" % (i + 1)
        add({"t": "recall", "id": "rel" + n, "agent": AGENT, "subset": "importance_guard",
             "input": {"query": "%s %s" % (comp.replace("_", " "), detail), "k": 10},
             "expect": {"active": {"b" + n: 3}}})
    return {"s03_importance_p1b.jsonl": lines}


if __name__ == "__main__":
    here = os.path.dirname(os.path.abspath(__file__))
    for name, lines in build().items():
        with open(os.path.join(here, "..", "traces", name), "w", encoding="utf-8") as f:
            f.write("".join(line + "\n" for line in lines))
        print("wrote traces/%s (%d lines)" % (name, len(lines)))
