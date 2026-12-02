"""Prints the CPU (in cores) used over 5 s by processes other than the given pids.
Run: python3 -I py/others_cpu.py <pid> ..."""
import os
import sys
import time

mine = [int(x) for x in sys.argv[1:]]
tick = os.sysconf("SC_CLK_TCK")


def busy():
    f = open("/proc/stat").readline().split()[1:]
    v = list(map(int, f))
    return v[0] + v[1] + v[2] + v[5] + v[6] + v[7]  # user nice system irq softirq steal


def own():
    t = 0
    for p in mine:
        try:
            s = open(f"/proc/{p}/stat").read().rsplit(")", 1)[1].split()
            t += int(s[11]) + int(s[12])
        except OSError:
            pass
    return t


b0, o0, t0 = busy(), own(), time.time()
time.sleep(5)
b1, o1, t1 = busy(), own(), time.time()
print(f"{max(0, (b1 - b0) - (o1 - o0)) / tick / (t1 - t0):.2f}")
