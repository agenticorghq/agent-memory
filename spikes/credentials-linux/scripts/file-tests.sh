#!/usr/bin/env bash
# Spike S-5: the 0600 file keystore: creation, permissions, atomic no-replace write, refusals and
# corruption detection. Runs as amowner in run/filetest (git-ignored). Each line: what, outcome.
cd "$(dirname "$0")/.."
B=$PWD/target/spike/bin/lc-file; V=$PWD/target/spike/bin/credbench; T=$PWD/run/filetest
C=00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff
rm -rf "$T"; mkdir -p "$T"; chown amowner "$T"
su amowner -c "
B=$B; V=$V; T=$T; C=$C
say() { printf '%-66s %s\n' \"\$1\" \"\$2\"; }
run() { out=\$(\"\$@\" 2>&1); echo \"exit=\$? \$out\" | head -c 150 | tr '\n' ' '; }
cd \$T; umask 022
K=\$T/cfg/agent-memory/keys/srv_1/agt_1.key
PUB=\$(\$B ks-create \$K)
say 'create (umask 022): key file mode / dir modes' \"\$(stat -c %a \$K) / \$(stat -c %a \$T/cfg/agent-memory/keys/srv_1) \$(stat -c %a \$T/cfg/agent-memory/keys) \$(stat -c %a \$T/cfg)\"
say 'file size, magic' \"\$(stat -c %s \$K) B, \$(head -c 5 \$K)\"
SIG=\$(\$B ks-sign \$K \$C); say 'sign, verify with ring' \"\$(\$V verify \$PUB \$C \$SIG asn1)\"
say 'create again at the same path (RENAME_NOREPLACE)' \"\$(run \$B ks-create \$K)\"
say 'temporary files left behind' \"\$(ls -A \$(dirname \$K) | grep -c tmp)\"
cp -p \$K \$T/g.key; chmod 640 \$T/g.key; say 'load a 0640 key' \"\$(run \$B ks-sign \$T/g.key)\"
chmod 700 \$T/cfg/agent-memory/keys/srv_1; mkdir -m 755 \$T/open; say 'create in an existing 0755 directory' \"\$(run \$B ks-create \$T/open/x.key)\"
ln -s \$K \$T/link.key; say 'load through a symlink (O_NOFOLLOW)' \"\$(run \$B ks-sign \$T/link.key)\"
corrupt() { cp -p \$K \$T/c.key; python3 -c \"import sys;p='\$T/c.key';b=bytearray(open(p,'rb').read());\$1;open(p,'wb').write(b)\"; say \"corrupt: \$2\" \"\$(run \$B ks-sign \$T/c.key)\"; }
corrupt 'b[60]^=1' 'one bit flipped in the private key'
corrupt 'b[-1]^=1' 'one bit flipped in the checksum'
corrupt 'del b[-10:]' 'truncated by 10 bytes'
corrupt 'b[5]=2' 'unknown format version'
corrupt 'b[0:5]=b\"XXXXX\"' 'bad magic'
corrupt 'b.clear()' 'empty file'
python3 - \$K \$T/c.key <<'PY'
# A self-consistent file (valid checksum) whose PKCS#8 public point does not match the private scalar.
import hashlib, sys
b = bytearray(open(sys.argv[1], 'rb').read())
n = int.from_bytes(b[8:10], 'big'); body = b[10:10 + n]
body[-1] ^= 1                                  # last byte of the embedded public point
out = b[:10] + body
out += hashlib.sha256(out).digest()
open(sys.argv[2], 'wb').write(out)
PY
say 'consistent file, public point not matching the scalar' \"\$(run \$B ks-sign \$T/c.key)\"
"
