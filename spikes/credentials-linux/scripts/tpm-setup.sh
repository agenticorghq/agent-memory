#!/usr/bin/env bash
# Start a software TPM 2.0 (swtpm, TCP) and provision the storage primary at 0x81000001.
set -euo pipefail
cd "$(dirname "$0")/.."
mkdir -p run/tpmstate run/tpm
pgrep -x swtpm >/dev/null || swtpm socket --tpm2 --tpmstate dir=run/tpmstate \
  --server type=tcp,port=2321 --ctrl type=tcp,port=2322 --flags not-need-init,startup-clear --daemon
export TPM2TOOLS_TCTI="swtpm:host=127.0.0.1,port=2321"
sleep 0.3
if ! tpm2_readpublic -c 0x81000001 >/dev/null 2>&1; then
  tpm2_createprimary -Q -C o -g sha256 -G ecc256 -c run/tpm/primary.ctx
  tpm2_evictcontrol -Q -C o -c run/tpm/primary.ctx 0x81000001
fi
tpm2_flushcontext -t; tpm2_flushcontext -s   # no resource manager on the TCP swtpm: drop leftovers
tpm2_getcap properties-fixed | grep -A1 -E 'TPM2_PT_MANUFACTURER|TPM2_PT_FIRMWARE_VERSION_1' | grep -E 'raw|value' | head -4
tpm2_readpublic -c 0x81000001 | grep -E 'name-alg|attributes|type' | head -5
