#!/usr/bin/python3.12
"""Spike S-5 (Linux): the session-subject design, inside a real logind session (systemd-nspawn).

Run as the owner inside a login session (`su -l amowner -c ...` in the container). Stand-ins:
  - the person's session agent: `pkttyagent` registered for the logind SESSION, on pty P1, which
    only "the person" (this script's person() helper) reads and writes (the desktop dialog);
  - the attacker: a same-user process in the same session that registers `pkttyagent --process
    <client>` on pty P2, which it drives, and knows the password;
  - the server's check: Authority.CheckAuthorization through gdbus, with either the client's
    unix-process subject or the client's unix-session subject, AllowUserInteraction.
Usage: session_probe.py with-session-agent | without-session-agent   (AM_PW = the password)
"""
import os
import subprocess
import sys
import time

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import probe  # noqa: E402  (read_until, wait_echo_off, starttime, scrub)

PW = os.environ["AM_PW"]
SESSION = os.environ.get("XDG_SESSION_ID", "")
ACTION = os.environ.get("AM_ACTION", "dev.agent-memory.admin")


def sh(*a):
    return subprocess.run(a, capture_output=True, text=True)


def agent(args, label):
    """Start pkttyagent on a new pty; return (pid, master fd) once it has registered, or None."""
    import pty

    r, w = os.pipe()
    pid, m = pty.fork()
    if pid == 0:
        os.close(r)
        os.set_inheritable(w, True)
        os.execvp("pkttyagent", ["pkttyagent", "--notify-fd", str(w)] + args)
    os.close(w)
    os.read(r, 1)
    time.sleep(0.2)
    try:
        done, status = os.waitpid(pid, os.WNOHANG)
    except ChildProcessError:
        done = pid
    if done:
        out = probe.read_until(m, [b"\n"], 0.5)
        print(f"[{label}] pkttyagent {' '.join(args) or '(session scope)'}: REFUSED: {out.strip()!r}")
        return None
    print(f"[{label}] pkttyagent {' '.join(args) or '(session scope)'}: registered (pid {pid})")
    return pid, m


def check(subject, label):
    """The server's CheckAuthorization, AllowUserInteraction, in the background."""
    p = subprocess.Popen(
        ["gdbus", "call", "--system", "--timeout", "40", "-d", "org.freedesktop.PolicyKit1", "-o", "/org/freedesktop/PolicyKit1/Authority",
         "-m", "org.freedesktop.PolicyKit1.Authority.CheckAuthorization", subject, ACTION, "{}", "1", ""],
        stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True,
    )
    print(f"[server] CheckAuthorization {label}: {subject}")
    return p


def answer_if_prompted(fd, who, password, wait=4.0):
    out = probe.read_until(fd, [b"Password:"], wait)
    if "Password:" not in out:
        print(f"[{who}] no prompt on this pty within {wait:.0f} s")
        return False
    print(f"[{who}] prompt: {' / '.join(l.strip() for l in probe.scrub(out).splitlines() if l.strip())}")
    probe.wait_echo_off(fd)
    os.write(fd, (password + "\n").encode())
    out = probe.read_until(fd, [b"COMPLETE", b"FAILED"], 10)
    print(f"[{who}] typed the password: {' / '.join(l.strip() for l in probe.scrub(out).splitlines() if l.strip())}")
    return True


def result(p, label):
    try:
        out, _ = p.communicate(timeout=45)
    except subprocess.TimeoutExpired:
        p.kill()
        out, _ = p.communicate()
    print(f"[server] {label} -> {out.strip()}")


def main(mode):
    info = sh("loginctl", "show-session", SESSION, "-p", "Id", "-p", "Type", "-p", "Class", "-p", "Remote", "-p", "Active", "-p", "State", "-p", "Seat")
    print(f"[setup] logind session of this process: {' '.join(info.stdout.split())}")
    here = os.path.dirname(os.path.abspath(__file__))
    person = subprocess.Popen(["/usr/bin/python3.12", "-u", f"{here}/session_agent.py", SESSION], stdout=subprocess.PIPE, text=True)
    print(person.stdout.readline().rstrip())  # registration result
    subprocess.run(["/usr/bin/python3.12", "-u", f"{here}/session_agent.py", SESSION, "attacker"])  # a second session agent
    client = subprocess.Popen(["sleep", "300"])
    c, st = client.pid, probe.starttime(client.pid)
    proc_subject = f"('unix-process', {{'pid': <uint32 {c}>, 'start-time': <uint64 {st}>, 'uid': <int32 {os.getuid()}>}})"
    print(f"[setup] admin client stand-in pid {c}, in session {SESSION}")

    print("\n== 1. server checks the client PROCESS subject; only the person's session agent is registered")
    p = check(proc_subject, "client PROCESS subject")
    result(p, "client PROCESS subject")
    print(person.stdout.readline().rstrip()); print(person.stdout.readline().rstrip())

    print("\n== 2. the attacker registers pkttyagent --process <client> on a pty it drives, then the server checks again")
    att = agent(["--process", f"{c},{st}"], "attacker, process scope for the client")
    p = check(proc_subject, "client PROCESS subject")
    answer_if_prompted(att[1], "attacker pty (process agent)", PW, wait=5)
    result(p, "client PROCESS subject")
    import select
    r, _, _ = select.select([person.stdout], [], [], 1.0)
    print("[person's session agent] " + ("was called" if r else "was NOT called: the attacker's process-scoped agent took the prompt"))
    os.kill(att[0], 15)
    person.terminate()
    client.kill()


if __name__ == "__main__":
    main(sys.argv[1])
