#!/usr/bin/env bash
# Spike S-5: every polkit scenario on this machine (no logind), as root after polkit-setup.sh.
# Writes results/polkit/01-08. The attacker is always an unprivileged process of amowner.
cd "$(dirname "$0")/.."
D=$PWD; O=$D/results/polkit; mkdir -p "$O"
PW=$(cat run/amowner.pw)
run() { echo "\$ su amowner -c 'polkit/probe.py $*'"; timeout 120 su amowner -c "cd /tmp && AM_PW='$PW' timeout 100 /usr/bin/python3.12 -u $D/polkit/probe.py $*" 2>&1 | sed 's/\x1b\[[0-9;]*m//g'; echo; }
{ run tty dev.agent-memory.admin right; run tty dev.agent-memory.admin wrong
  run tty dev.agent-memory.admin right --bus-name; run tty dev.agent-memory.admin-admin right; } > "$O/01-pkttyagent-pty.txt"
{ run dbus dev.agent-memory.admin right; run dbus dev.agent-memory.admin wrong; } > "$O/02-own-dbus-agent.txt"
OTHER=$(su amother -c 'setsid sleep 600 >/dev/null 2>&1 & echo $!'); sleep 0.3
{ run register self; run register twice; run register session; run register other-user "$OTHER"; run register bus-name; } > "$O/03-register-scopes.txt"
kill "$OTHER"
{ run tty dev.agent-memory.admin-self-keep right --keep-test; run tty dev.agent-memory.admin-admin-keep right --keep-test
  run tty dev.agent-memory.admin right --keep-test; } > "$O/04-keep.txt"
{ echo '# empty password: passwd -d amowner (pam_unix nullok in common-auth)'; passwd -d amowner >/dev/null; echo "\$ passwd -d amowner"
  run tty dev.agent-memory.admin empty; run dbus dev.agent-memory.admin empty
  echo "amowner:$PW" | chpasswd
  echo '# locked password: passwd -l amowner (typical for SSH-key-only cloud users)'; passwd -l amowner >/dev/null; echo "\$ passwd -l amowner"
  run tty dev.agent-memory.admin right
  passwd -u amowner >/dev/null; echo "\$ passwd -u amowner"; run tty dev.agent-memory.admin right; } > "$O/05-empty-locked.txt" 2>&1
{ echo '# pkexec under a pty (org.freedesktop.policykit.exec, auth_admin)'; run pkexec wrong; run pkexec right
  echo '# pkexec with a pty-driven pkttyagent registered for its caller'; run pkexec-agent right; } > "$O/06-pkexec.txt"
CL=$(su amowner -c 'setsid sleep 600 >/dev/null 2>&1 & echo $!'); sleep 0.3; ST=$(awk '{print $22}' /proc/$CL/stat); U=$(id -u amowner)
{ echo "# Server under its own OS user (amsvc) checks the owner's admin client (amowner pid $CL)"
  for a in dev.agent-memory.admin dev.agent-memory.admin-owned; do
    echo "\$ su amsvc -c 'pkcheck --action-id $a --process $CL,$ST,$U'"; su amsvc -c "pkcheck --action-id $a --process $CL,$ST,$U; echo exit=\$?" 2>&1
    echo "\$ su amsvc -c 'pkcheck --action-id $a --process $CL,$ST,$U --detail operation \"agent delete backend\"'"
    su amsvc -c "pkcheck --action-id $a --process $CL,$ST,$U --detail operation 'agent delete backend'; echo exit=\$?" 2>&1
  done
  echo "# The owner's own process as server passing details on the owned action (owner is amsvc)"
  su amowner -c "pkcheck --action-id dev.agent-memory.admin-owned --process $CL,$ST,$U --detail operation x; echo exit=\$?" 2>&1
  echo "# amsvc's server checks interactively; amowner's pkttyagent on a pty it drives answers"
  su amowner -c "cd /tmp; AM_PW='$PW' AM_CLIENT=$CL /usr/bin/python3.12 -u - <<'PY'
import os, pty, sys, time
sys.path.insert(0, '$D/polkit'); import probe
c = int(os.environ['AM_CLIENT']); st = probe.starttime(c)
r, w = os.pipe(); pid, m = pty.fork()
if pid == 0:
    os.close(r); os.set_inheritable(w, True)
    os.execvp('pkttyagent', ['pkttyagent', '--process', f'{c},{st}', '--notify-fd', str(w)])
os.close(w); os.read(r, 1); open('/tmp/am-agent-ready', 'w').write('1')
out, end = '', time.time() + 20
while 'Password:' not in out and time.time() < end:
    out += probe.read_until(m, [b'Password:'], 0.5)
probe.wait_echo_off(m); os.write(m, (os.environ['AM_PW'] + '\n').encode())
out += probe.read_until(m, [b'COMPLETE', b'FAILED'], 10)
print('[pty, attacker = amowner] ' + probe.scrub(out).replace('\r', '').replace('\n', '\n[pty] '))
os.kill(pid, 15)
PY" > /tmp/am-own-user-agent.txt 2>&1 &
  for _ in $(seq 50); do [ -f /tmp/am-agent-ready ] && break; sleep 0.1; done; rm -f /tmp/am-agent-ready
  echo "\$ su amsvc -c 'pkcheck --action-id dev.agent-memory.admin-owned --process $CL,$ST,$U --allow-user-interaction --detail operation \"agent delete backend\"'"
  su amsvc -c "pkcheck --action-id dev.agent-memory.admin-owned --process $CL,$ST,$U --allow-user-interaction --detail operation 'agent delete backend'; echo exit=\$?" 2>&1
  wait; sed 's/\x1b\[[0-9;]*m//g' /tmp/am-own-user-agent.txt; rm -f /tmp/am-own-user-agent.txt; } > "$O/07-server-own-user.txt"
kill "$CL"
{ for mode in "" nodump; do
    echo "\$ memread.py hold $mode   (as amowner), then: memread.py read PID ADDR   (another amowner process)"
    su amowner -c "/usr/bin/python3.12 $D/polkit/memread.py hold $mode" > /tmp/am-hold.txt &
    for _ in $(seq 50); do [ -s /tmp/am-hold.txt ] && break; sleep 0.1; done
    read P A < /tmp/am-hold.txt; su amowner -c "/usr/bin/python3.12 $D/polkit/memread.py read $P $A"; kill "$P"; wait 2>/dev/null; rm -f /tmp/am-hold.txt
  done
  echo "yama ptrace_scope: $(cat /proc/sys/kernel/yama/ptrace_scope 2>&1)"; } > "$O/08-memory-read.txt" 2>&1
ls -la "$O"
