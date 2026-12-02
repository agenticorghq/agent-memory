#!/usr/bin/env bash
# Spike S-5: TPM 2.0 device key on swtpm: create, sign, verify, export attempt, other TPM.
cd "$(dirname "$0")/.."
export TCTI="swtpm:host=127.0.0.1,port=2321" TPM2TOOLS_TCTI="swtpm:host=127.0.0.1,port=2321"
B=target/spike/bin; C=00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff
v() { $B/credbench verify "$1" $C "$2" fixed | sed 's/^/  /'; }
echo "\$ ks-tpm tpm-create run/tpm/key"; rm -rf run/tpm/key; PUB=$($B/ks-tpm tpm-create run/tpm/key)
echo "  public point ${PUB:0:24}...; wrapped blob on disk: $(cd run/tpm/key && stat -c '%n %s B' * | paste -sd, -)"
for c in "ks-tpm tpm-sign" "ks-tpm tpm-sign-cp" "lc-tpm tpm-sign"; do
  echo "\$ $c run/tpm/key CHALLENGE"; SIG=$($B/$c run/tpm/key $C); v "$PUB" "$SIG"; done
echo "  (tpm-sign: Load under the persistent primary 0x81000001; tpm-sign-cp: CreatePrimary from the SRK template first)"
echo "\$ ks-tpm tpm-export run/tpm/key   (TPM2_Duplicate of the loaded key)"; $B/ks-tpm tpm-export run/tpm/key 2>&1 | grep -v '^WARNING\|^ERROR' | sed 's/^/  /'
echo "\$ tpm2_readpublic of the key: attributes"
python3 - <<'PY'
d=open("run/tpm/key/key.pub","rb").read(); open("run/tpm/key.tpm2b.pub","wb").write(len(d).to_bytes(2,"big")+d)
d=open("run/tpm/key/key.priv","rb").read(); open("run/tpm/key.tpm2b.priv","wb").write(len(d).to_bytes(2,"big")+d)
PY
tpm2_load -Q -C 0x81000001 -u run/tpm/key.tpm2b.pub -r run/tpm/key.tpm2b.priv -c run/tpm/key.ctx && tpm2_readpublic -c run/tpm/key.ctx | grep -A1 '^attributes' | sed 's/^/  /'
echo "\$ tpm2_duplicate -C null -c run/tpm/key.ctx -G null ..."; tpm2_duplicate -C null -c run/tpm/key.ctx -G null -r run/tpm/dup.priv -s run/tpm/dup.seed 2>&1 | head -2 | sed 's/^/  /'
tpm2_flushcontext -t
echo "\$ the same blob on another TPM (a second swtpm with fresh state, its own 0x81000001)"
rm -rf run/tpmstate2; mkdir -p run/tpmstate2; swtpm socket --tpm2 --tpmstate dir=run/tpmstate2 --server type=tcp,port=2331 --ctrl type=tcp,port=2332 --flags not-need-init,startup-clear --daemon; sleep 0.3
T2="swtpm:host=127.0.0.1,port=2331"
TPM2TOOLS_TCTI=$T2 tpm2_createprimary -Q -C o -g sha256 -G ecc256 -c run/tpm/primary2.ctx && TPM2TOOLS_TCTI=$T2 tpm2_evictcontrol -Q -C o -c run/tpm/primary2.ctx 0x81000001; TPM2TOOLS_TCTI=$T2 tpm2_flushcontext -t
TCTI=$T2 $B/ks-tpm tpm-sign run/tpm/key $C 2>&1 | grep -v '^WARNING' | sed 's/^/  /'
pkill -f 'port=2331' || true
