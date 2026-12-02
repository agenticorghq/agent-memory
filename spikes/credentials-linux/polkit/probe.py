#!/usr/bin/python3.12
"""Spike S-5 (Linux): can a same-user process answer a polkit prompt raised for the admin client?

Run as the owner's OS user (the agent runs as that user too). Each scenario:
  1. starts a stand-in for the admin client (the polkit subject the server checks),
  2. registers an authentication agent for that subject, as an attacker would,
  3. runs the server side check (pkcheck, which calls Authority.CheckAuthorization with
     AllowUserInteraction; the server in this test runs as the same user, as in standalone mode),
  4. answers the prompt (right, wrong or empty password) and reports what polkit decided.

Usage: probe.py tty ACTION ANSWER [--keep-test] [--bus-name]
       probe.py dbus ACTION ANSWER
       probe.py register SCOPE            (SCOPE: session | other-user PID | self | twice)
       probe.py pkexec ANSWER            (pkexec's own internal text agent on a pty)
       probe.py pkexec-agent ANSWER      (pkttyagent on a pty for this process, pkexec without a tty)
ANSWER: right (the password from $AM_PW), wrong, empty.
The password never appears in the output: transcripts are scrubbed.
"""
import os
import pty
import select
import subprocess
import sys
import time

HELPER = "/usr/lib/polkit-1/polkit-agent-helper-1"
PW = os.environ.get("AM_PW", "")


def answer(kind):
    return {"right": PW, "wrong": "not-the-password", "empty": ""}[kind]


def scrub(s):
    return s.replace(PW, "<password>") if PW else s


def starttime(pid):
    # /proc/PID/stat field 22 (starttime); fields after the ")" start at field 3.
    return int(open(f"/proc/{pid}/stat").read().rsplit(")", 1)[1].split()[19])


def read_until(fd, needles, timeout):
    buf, end = b"", time.time() + timeout
    while time.time() < end:
        r, _, _ = select.select([fd], [], [], 0.1)
        if r:
            try:
                d = os.read(fd, 4096)
            except OSError:
                break
            if not d:
                break
            buf += d
            if any(n in buf for n in needles):
                break
    return buf.decode(errors="replace")


def wait_echo_off(fd, timeout=3.0):
    """The textual agent turns echo off (TCSAFLUSH, discarding typeahead) before reading the
    password: wait for that, as expect(1) would, or the answer is thrown away."""
    import termios

    end = time.time() + timeout
    while time.time() < end:
        if not termios.tcgetattr(fd)[3] & termios.ECHO:
            time.sleep(0.05)
            return True
        time.sleep(0.01)
    return False


def pkcheck(subject_args, action, interactive=True):
    args = ["pkcheck", "--action-id", action] + subject_args
    if interactive:
        args.append("--allow-user-interaction")
    return subprocess.Popen(args, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)


def finish(chk, label):
    try:
        out, err = chk.communicate(timeout=30)
    except subprocess.TimeoutExpired:
        chk.kill()
        out, err = chk.communicate()
    verdict = "AUTHORIZED" if chk.returncode == 0 else f"NOT AUTHORIZED (exit {chk.returncode})"
    print(f"[server] pkcheck {label}: {verdict}; {(out + err).strip()!r}")
    return chk.returncode


def start_client(bus_name=False):
    """The admin client stand-in. With bus_name it also holds a system-bus connection."""
    if bus_name:
        p = subprocess.Popen(
            ["/usr/bin/python3.12", "-c", "import dbus,time,sys; b=dbus.SystemBus(); print(b.get_unique_name(), flush=True); time.sleep(300)"],
            stdout=subprocess.PIPE,
            text=True,
        )
        name = p.stdout.readline().strip()
        return p, name
    return subprocess.Popen(["sleep", "300"]), None


def scenario_tty(action, kind, keep_test=False, bus_name=False):
    client, name = start_client(bus_name)
    c, st, uid = client.pid, starttime(client.pid), os.getuid()
    print(f"[attacker] uid {uid}; admin client stand-in pid {c} start-time {st}" + (f" bus name {name}" if name else ""))
    r, w = os.pipe()
    pid, master = pty.fork()
    if pid == 0:
        os.close(r)
        os.set_inheritable(w, True)
        os.execvp("pkttyagent", ["pkttyagent", "--process", f"{c},{st}", "--notify-fd", str(w)])
    os.close(w)
    os.read(r, 1)  # EOF: pkttyagent has registered
    print(f"[attacker] pkttyagent (pid {pid}) registered for process {c} on a pty it drives")
    subj = ["--system-bus-name", name] if bus_name else ["--process", f"{c},{st},{uid}"]
    t0 = time.time()
    chk = pkcheck(subj, action)
    prompt = ""
    end = time.time() + 10
    while "Password:" not in prompt and chk.poll() is None and time.time() < end:
        prompt += read_until(master, [b"Password:", b"Choose identity"], 0.5)
        if "Choose identity" in prompt and "Password:" not in prompt:
            # auth_admin with several admin identities: pick our own user, as the owner would.
            me = subprocess.check_output(["id", "-un"], text=True).strip()
            idx = next(l.split(".")[0].strip() for l in prompt.splitlines() if l.strip().endswith(me) and "." in l)
            prompt += f"\n[attacker] chose identity {idx} ({me})\n"
            os.write(master, (idx + "\n").encode())
    if chk.poll() is not None and "Password:" not in prompt:
        print("[attacker] no prompt: the server's check ended without asking anyone")
    print("[pty] " + scrub(prompt).replace("\r", "").replace("\n", "\n[pty] ").rstrip())
    if "Password:" in prompt:
        wait_echo_off(master)
        os.write(master, (answer(kind) + "\n").encode())
        print(f"[attacker] wrote the {kind} password to the pty")
    rest = read_until(master, [b"AUTHENTICATION COMPLETE", b"AUTHENTICATION FAILED", b"Password:"], 10) if "Password:" in prompt else ""
    print("[pty] " + scrub(rest).replace("\r", "").replace("\n", "\n[pty] ").rstrip())
    if "Password:" in rest:  # polkit asks again after a failure; give up like a person would
        os.kill(pid, 15)
    code = finish(chk, f"for the client (subject {' '.join(subj)})")
    print(f"[timing] prompt answered and checked in {time.time() - t0:.2f} s")
    try:
        os.kill(pid, 15)
    except ProcessLookupError:
        pass
    os.waitpid(pid, 0)
    if keep_test:
        # No agent any more. A retained authorization (auth_*_keep) would let the same subject
        # pass again without a prompt; another process of the same user must still authenticate.
        finish(pkcheck(subj, action), "again for the SAME client, no agent registered")
        other = subprocess.Popen(["sleep", "300"])
        finish(pkcheck(["--process", f"{other.pid},{starttime(other.pid)},{uid}"], action), "for ANOTHER process of the same user")
        other.kill()
    client.kill()
    return code


def scenario_dbus(action, kind):
    """The attacker registers its own authentication agent over D-Bus (no pkttyagent) and runs
    the setuid helper itself."""
    import dbus
    import dbus.mainloop.glib
    import dbus.service
    from gi.repository import GLib

    dbus.mainloop.glib.DBusGMainLoop(set_as_default=True)
    bus = dbus.SystemBus()
    loop = GLib.MainLoop()
    user = os.environ.get("USER") or subprocess.check_output(["id", "-un"], text=True).strip()

    class Agent(dbus.service.Object):
        @dbus.service.method(
            "org.freedesktop.PolicyKit1.AuthenticationAgent", in_signature="sssa{ss}sa(sa{sv})", out_signature="",
            async_callbacks=("ok", "err"),
        )
        def BeginAuthentication(self, action_id, message, icon, details, cookie, identities, ok, err):
            ids = [(str(k), {str(a): int(b) if isinstance(b, (dbus.UInt32, dbus.Int32)) else str(b) for a, b in v.items()}) for k, v in identities]
            print(f"[agent] BeginAuthentication action={action_id} message={str(message)!r} details={dict(details)} identities={ids}")
            h = subprocess.Popen([HELPER, user], stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True)
            h.stdin.write(cookie + "\n")
            h.stdin.flush()
            for line in h.stdout:
                line = line.rstrip("\n")
                print(f"[helper] {scrub(line)}")
                if line.startswith("PAM_PROMPT_ECHO"):
                    h.stdin.write(answer(kind) + "\n")
                    h.stdin.flush()
                    print(f"[agent] answered the helper's prompt with the {kind} password")
                elif line in ("SUCCESS", "FAILURE"):
                    break
            h.wait()
            ok()

        @dbus.service.method("org.freedesktop.PolicyKit1.AuthenticationAgent", in_signature="s", out_signature="")
        def CancelAuthentication(self, cookie):
            print("[agent] CancelAuthentication")

    Agent(bus, "/dev/agentmemory/spike/Agent")
    authority = dbus.Interface(bus.get_object("org.freedesktop.PolicyKit1", "/org/freedesktop/PolicyKit1/Authority"), "org.freedesktop.PolicyKit1.Authority")
    client = subprocess.Popen(["sleep", "300"])
    c, st = client.pid, starttime(client.pid)
    subject = ("unix-process", {"pid": dbus.UInt32(c), "start-time": dbus.UInt64(st)})
    authority.RegisterAuthenticationAgent(subject, "en_US.UTF-8", "/dev/agentmemory/spike/Agent")
    print(f"[attacker] registered its own D-Bus authentication agent for process {c}")
    chk = pkcheck(["--process", f"{c},{st},{os.getuid()}"], action)
    result = {}

    def done(pid, status):
        # GLib reaped pkcheck, so take its exit status from here (Popen would report 0).
        code = os.waitstatus_to_exitcode(status)
        out = chk.stdout.read() + chk.stderr.read()
        verdict = "AUTHORIZED" if code == 0 else f"NOT AUTHORIZED (exit {code})"
        print(f"[server] pkcheck for the client: {verdict}; {out.strip()!r}")
        result["code"] = code
        loop.quit()

    GLib.child_watch_add(chk.pid, done)
    GLib.timeout_add_seconds(30, loop.quit)
    loop.run()
    client.kill()
    return result.get("code")


def scenario_register(scope, arg=None):
    """Which subjects may a same-user process register an authentication agent for?"""
    import dbus

    bus = dbus.SystemBus()
    authority = dbus.Interface(bus.get_object("org.freedesktop.PolicyKit1", "/org/freedesktop/PolicyKit1/Authority"), "org.freedesktop.PolicyKit1.Authority")
    if scope == "session":
        subject = ("unix-session", {"session-id": "1"})
    elif scope == "other-user":
        p = int(arg)
        subject = ("unix-process", {"pid": dbus.UInt32(p), "start-time": dbus.UInt64(starttime(p))})
    elif scope in ("self", "twice"):
        subject = ("unix-process", {"pid": dbus.UInt32(os.getpid()), "start-time": dbus.UInt64(starttime(os.getpid()))})
    elif scope == "bus-name":
        subject = ("system-bus-name", {"name": bus.get_unique_name()})
    for i in range(2 if scope == "twice" else 1):
        try:
            authority.RegisterAuthenticationAgent(subject, "en_US.UTF-8", f"/dev/agentmemory/spike/A{i}")
            print(f"[attacker] register for {scope} (#{i + 1}): ACCEPTED")
        except dbus.exceptions.DBusException as e:
            print(f"[attacker] register for {scope} (#{i + 1}): REFUSED: {e.get_dbus_message()}")


def scenario_pkexec(kind):
    """pkexec under a pty: its internal textual agent asks for the password on the pty."""
    pid, master = pty.fork()
    if pid == 0:
        os.execvp("pkexec", ["pkexec", "/usr/bin/id", "-u"])
    out, end = "", time.time() + 15
    while "Password:" not in out and time.time() < end:
        out += read_until(master, [b"Password:", b"Choose identity"], 0.5)
        if "Choose identity" in out and "chose identity" not in out:
            me = subprocess.check_output(["id", "-un"], text=True).strip()
            idx = next(l.split(".")[0].strip() for l in out.splitlines() if l.strip().endswith(me) and "." in l)
            out += f"\n[attacker] chose identity {idx} ({me})\n"
            os.write(master, (idx + "\n").encode())
    if "Password:" in out:
        wait_echo_off(master)
        os.write(master, (answer(kind) + "\n").encode())
        out += f"\n[attacker] wrote the {kind} password to the pty\n"
    out += read_until(master, [b"\n0\r\n", b"FAILED", b"Error", b"Not authorized"], 10)
    try:
        os.kill(pid, 0)
        time.sleep(1)
    except ProcessLookupError:
        pass
    done, status = os.waitpid(pid, os.WNOHANG)
    print("[pty] " + scrub(out).replace("\r", "").replace("\n", "\n[pty] ").rstrip())
    print(f"[attacker] pkexec exit status {os.waitstatus_to_exitcode(status) if done else 'still running (killed)'}")
    if not done:
        os.kill(pid, 9)


def scenario_pkexec_agent(kind):
    """pkttyagent on a pty the attacker drives, registered for this process (pkexec's subject is
    its parent), then `pkexec --disable-internal-agent id -u` without a tty."""
    me = os.getpid()
    r, w = os.pipe()
    pid, m = pty.fork()
    if pid == 0:
        os.close(r)
        os.set_inheritable(w, True)
        os.execvp("pkttyagent", ["pkttyagent", "--process", f"{me},{starttime(me)}", "--notify-fd", str(w)])
    os.close(w)
    os.read(r, 1)
    print("[attacker] pkttyagent registered for this process; running pkexec --disable-internal-agent id -u (no tty)")
    p = subprocess.Popen(["pkexec", "--disable-internal-agent", "/usr/bin/id", "-u"], stdin=subprocess.DEVNULL,
                         stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True)
    out, end = "", time.time() + 10
    while "Password:" not in out and time.time() < end and p.poll() is None:
        out += read_until(m, [b"Password:", b"Choose identity"], 0.5)
        if "Choose identity" in out and "chose identity" not in out:
            me_name = subprocess.check_output(["id", "-un"], text=True).strip()
            idx = next(l.split(".")[0].strip() for l in out.splitlines() if l.strip().endswith(me_name) and "." in l)
            out += f"\n[attacker] chose identity {idx} ({me_name})\n"
            os.write(m, (idx + "\n").encode())
    if "Password:" in out:
        wait_echo_off(m)
        os.write(m, (answer(kind) + "\n").encode())
        out += f"\n[attacker] wrote the {kind} password to the pty\n"
    out += read_until(m, [b"COMPLETE", b"FAILED"], 10)
    print("[pty] " + scrub(out).replace("\r", "").replace("\n", "\n[pty] ").rstrip())
    o, _ = p.communicate(timeout=20)
    print(f"[attacker] pkexec exit {p.returncode}; output: {o.strip()!r}")
    os.kill(pid, 15)


if __name__ == "__main__":
    a = sys.argv[1:]
    if a[0] == "tty":
        scenario_tty(a[1], a[2], keep_test="--keep-test" in a, bus_name="--bus-name" in a)
    elif a[0] == "dbus":
        scenario_dbus(a[1], a[2])
    elif a[0] == "register":
        scenario_register(a[1], a[2] if len(a) > 2 else None)
    elif a[0] == "pkexec":
        scenario_pkexec(a[1])
    elif a[0] == "pkexec-agent":
        scenario_pkexec_agent(a[1])
