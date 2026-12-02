#!/usr/bin/python3.12
"""Can a same-user process read a token from another process's memory (/proc/PID/mem, i.e.
ptrace access mode ATTACH)? `memread.py hold [nodump]` holds a fake admin token and prints its
pid and address; `memread.py read PID ADDR` reads it from another process of the same user."""
import ctypes, os, sys, time
if sys.argv[1] == "hold":
    if len(sys.argv) > 2:
        libc = ctypes.CDLL(None)
        libc.prctl(4, 0, 0, 0, 0)  # PR_SET_DUMPABLE = 4, value 0
    buf = ctypes.create_string_buffer(b"amt_FAKE_ADMIN_TOKEN_0123456789abcdef")
    print(os.getpid(), ctypes.addressof(buf), flush=True)
    time.sleep(30)
else:
    pid, addr = int(sys.argv[2]), int(sys.argv[3])
    try:
        with open(f"/proc/{pid}/mem", "rb") as f:
            f.seek(addr)
            print("read:", f.read(37))
    except OSError as e:
        print("refused:", e)
