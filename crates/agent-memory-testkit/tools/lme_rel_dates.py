"""Annotate every 'Session Date:' line of packed reader prompts with its age at the question date."""
import json, re, sys
sys.path.insert(0, "/home/user/agent-memory/crates/agent-memory-testkit/tools")
from lme_i4_pack import rel_date
SD = re.compile(r"^Session Date: (\d{4}/\d\d/\d\d \(\w{3}\) \d\d:\d\d)$", re.M)
CD = re.compile(r"\nCurrent Date: (\d{4}/\d\d/\d\d \(\w{3}\) \d\d:\d\d)\nQuestion: ")
n = 0
with open(sys.argv[2], "w") as out:
    for l in open(sys.argv[1]):
        r = json.loads(l)
        p = r["prompt"]
        head, sep, tail = p.rpartition("\n\nCurrent Date: ")   # annotate only the history part
        qd = CD.search(p).group(1)
        head, k = SD.subn(lambda m: "Session Date: " + rel_date(m.group(1), qd), head)
        n += k
        r["prompt"] = head + sep + tail
        out.write(json.dumps(r) + "\n")
print("annotated", n, "date lines")
