#!/usr/bin/env python3
"""Raw fsync latency of the disk: N times (write 4 KiB at the end of a file, fdatasync), and the same
from T threads on T different files at once (does the disk/file system overlap flushes?).
Usage: fsync_probe.py <dir> [n] [threads]"""
import os, sys, threading, time
d = sys.argv[1]; n = int(sys.argv[2]) if len(sys.argv) > 2 else 1000; T = int(sys.argv[3]) if len(sys.argv) > 3 else 1
os.makedirs(d, exist_ok=True)
lat = [[] for _ in range(T)]
def run(k):
    fd = os.open(f"{d}/probe{k}", os.O_CREAT | os.O_WRONLY | os.O_TRUNC, 0o600)
    buf = os.urandom(4096)
    for _ in range(n):
        t = time.perf_counter(); os.write(fd, buf); os.fdatasync(fd); lat[k].append(time.perf_counter() - t)
    os.close(fd); os.unlink(f"{d}/probe{k}")
t0 = time.perf_counter()
th = [threading.Thread(target=run, args=(k,)) for k in range(T)]
[x.start() for x in th]; [x.join() for x in th]
wall = time.perf_counter() - t0
a = sorted(x for l in lat for x in l)
q = lambda p: a[min(len(a) - 1, int(round((len(a) - 1) * p)))] * 1e3
print(f"threads {T}: {len(a)} write+fdatasync, p50 {q(.5):.3f} ms, p95 {q(.95):.3f} ms, p99 {q(.99):.3f} ms; {len(a)/wall:.0f} fsyncs/s total; load {os.getloadavg()[0]:.2f}")
