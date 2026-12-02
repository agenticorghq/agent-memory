#!/usr/bin/python3.12
"""The person's authentication agent, registered for the logind SESSION (the role of the desktop
shell's agent). Logs every BeginAuthentication it receives and answers with the right password
(AM_PW) through polkit-agent-helper-1, as a person approving their own request would.
Usage: session_agent.py SESSION_ID [register-only]"""
import os, subprocess, sys
import dbus, dbus.mainloop.glib, dbus.service
from gi.repository import GLib

dbus.mainloop.glib.DBusGMainLoop(set_as_default=True)
bus = dbus.SystemBus()
user = subprocess.check_output(["id", "-un"], text=True).strip()
sid = sys.argv[1]

class Agent(dbus.service.Object):
    @dbus.service.method("org.freedesktop.PolicyKit1.AuthenticationAgent", in_signature="sssa{ss}sa(sa{sv})", out_signature="",
                         async_callbacks=("ok", "err"))
    def BeginAuthentication(self, action_id, message, icon, details, cookie, identities, ok, err):
        print(f"[person's session agent] BeginAuthentication for {action_id} (subject pid {details.get('polkit.subject-pid')}): the person approves", flush=True)
        h = subprocess.Popen(["/usr/lib/polkit-1/polkit-agent-helper-1", user], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True)
        h.stdin.write(cookie + "\n"); h.stdin.flush()
        for line in h.stdout:
            if line.startswith("PAM_PROMPT_ECHO"):
                h.stdin.write(os.environ["AM_PW"] + "\n"); h.stdin.flush()
            elif line.strip() in ("SUCCESS", "FAILURE"):
                print(f"[person's session agent] helper: {line.strip()}", flush=True)
                break
        h.wait(); ok()

    @dbus.service.method("org.freedesktop.PolicyKit1.AuthenticationAgent", in_signature="s", out_signature="")
    def CancelAuthentication(self, cookie):
        pass

Agent(bus, "/dev/agentmemory/spike/SessionAgent")
auth = dbus.Interface(bus.get_object("org.freedesktop.PolicyKit1", "/org/freedesktop/PolicyKit1/Authority"), "org.freedesktop.PolicyKit1.Authority")
label = "person" if len(sys.argv) < 3 else "attacker"
try:
    auth.RegisterAuthenticationAgent(("unix-session", {"session-id": sid}), "C.UTF-8", "/dev/agentmemory/spike/SessionAgent")
    print(f"[{label}] registered an agent for unix-session {sid}: ACCEPTED", flush=True)
except dbus.exceptions.DBusException as e:
    print(f"[{label}] registered an agent for unix-session {sid}: REFUSED: {e.get_dbus_message()}", flush=True)
    sys.exit(0)
if len(sys.argv) < 3:
    GLib.MainLoop().run()
