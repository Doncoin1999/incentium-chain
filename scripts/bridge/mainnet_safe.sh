#!/usr/bin/env bash
# Incentium MAINNET: create the bridge owners' Safe (Safe 1.4.1, 2 of 3) on the Incentium EVM.
#
#   bash mainnet_safe.sh key       make a throwaway deployer key and show where to send ICT for gas
#   bash mainnet_safe.sh balance   show the deployer's ICT balance
#   bash mainnet_safe.sh deploy    deploy Safe's contracts (proxy factory, fallback handler, SafeL2)
#   bash mainnet_safe.sh create    create the Safe with the three owners below, threshold 2
#   bash mainnet_safe.sh status
#
# Run on the testnet server (it has Foundry's cast). Talks to mainnet through https://evm.incentium.org.
# The deployer key gets no rights over the Safe; the Safe belongs to the three owners only.
# The bridge's router and cap module are handed to this Safe later, when the mainnet bridge is deployed.
set -euo pipefail
export PATH="$HOME/.foundry/bin:$PATH"
RPC=${RPC:-https://evm.incentium.org}
CHAIN=428428
DIR=$HOME/safe-mainnet
ENVF=$DIR/safe.env
OWNERS="0x3B9222f2c02c4887079B26726DAAd687E749683E,0x770bB863aDC5c2f27659d5300213CD0a1777F02D,0x95ab5579bBC33476aAC059cDF5bD6D0FF3c061FA"
THRESHOLD=2
ZERO=0x0000000000000000000000000000000000000000
die() { echo "error: $*" >&2; exit 1; }
mkdir -p "$DIR"; chmod 700 "$DIR"
[ -f "$ENVF" ] && . "$ENVF"
command -v cast >/dev/null || die "cast (Foundry) not found"
[ "$(cast chain-id --rpc-url "$RPC")" = "$CHAIN" ] || die "$RPC is not Incentium mainnet (chain $CHAIN)"
PK() { [ -s "$DIR/deployer.key" ] || die "run: bash $0 key"; cat "$DIR/deployer.key"; }
ME() { cast wallet address --private-key "$(PK)"; }

ss58() {   # 0x + 64 hex -> SS58 address with prefix 42
  python3 - "$1" <<'P'
import sys, hashlib
b = bytes([42]) + bytes.fromhex(sys.argv[1][2:])
b += hashlib.blake2b(b"SS58PRE" + b, digest_size=64).digest()[:2]
A = "123456789ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz"
n = int.from_bytes(b, "big"); s = ""
while n: n, r = divmod(n, 58); s = A[r] + s
print("1" * (len(b) - len(b.lstrip(b"\0"))) + s)
P
}

key() {
  [ -s "$DIR/deployer.key" ] || ( umask 077; python3 -c "import secrets; print('0x'+secrets.token_hex(32))" > "$DIR/deployer.key" )
  local a; a=$(ME)
  local pad="${a,,}eeeeeeeeeeeeeeeeeeeeeeee"
  echo "Deployer (throwaway, no rights over the Safe): $a"
  echo
  echo "Send 5 ICT on Incentium MAINNET to this address (from Talisman or Polkadot.js):"
  echo "  $(ss58 "$pad")"
  echo "That is the native account of $a. Then run: bash $0 balance"
}

balance() { echo "$(ME): $(cast balance --rpc-url "$RPC" --ether "$(ME)") ICT"; }

deploy_one() {   # $1 artifact -> address. A fresh gas price each try gives a new transaction hash, so a
  local bc out gp  # transaction the node rejected earlier (and banned for ~30 min) is never resent as is.
  bc=$(python3 -c "import json,sys; print(json.load(open(sys.argv[1]))['bytecode'])" "$1")
  gp=$(( $(cast gas-price --rpc-url "$RPC") + RANDOM % 1000 + 1 ))
  out=$(cast send --rpc-url "$RPC" --private-key "$(PK)" --gas-price "$gp" --json --create "$bc" 2>&1 || true)
  python3 - "$out" <<'P'
import json, sys
t = sys.argv[1].strip()
try: r = json.loads(t[t.index("{"):])
except Exception: sys.exit("cast said: " + t[:600])
if "success" in r and "schema_version" in r:
    if not r["success"]: sys.exit("cast error: " + "; ".join(e.get("message", "") for e in r.get("errors", [])))
    r = r["data"]
if str(r.get("status")) not in ("0x1", "1"): sys.exit("transaction failed: " + json.dumps(r)[:600])
print(r["contractAddress"])
P
}

deploy() {
  [ -z "${SINGLETON:-}" ] || die "already deployed: $SINGLETON (see $ENVF)"
  local A=$DIR/safe-1.4.1
  if [ ! -d "$A/package" ]; then
    mkdir -p "$A"; ( cd "$A" && npm pack -q @safe-global/safe-contracts@1.4.1 >/dev/null && tar xzf safe-global-safe-contracts-1.4.1.tgz )
  fi
  local B=$A/package/build/artifacts/contracts
  echo "deploying SafeProxyFactory…";            FACTORY=$(deploy_one "$B/proxies/SafeProxyFactory.sol/SafeProxyFactory.json") || die "factory not deployed"
  echo "   $FACTORY"
  echo "deploying CompatibilityFallbackHandler…"; HANDLER=$(deploy_one "$B/handler/CompatibilityFallbackHandler.sol/CompatibilityFallbackHandler.json") || die "handler not deployed"
  echo "   $HANDLER"
  echo "deploying SafeL2 (singleton)…"
  if ! SINGLETON=$(deploy_one "$B/SafeL2.sol/SafeL2.json" 2>/dev/null); then
    echo "SafeL2 failed, deploying Safe instead…"; SINGLETON=$(deploy_one "$B/Safe.sol/Safe.json")
  fi
  printf 'FACTORY=%s\nHANDLER=%s\nSINGLETON=%s\n' "$FACTORY" "$HANDLER" "$SINGLETON" > "$ENVF"
  cat "$ENVF"
  echo "singleton VERSION: $(cast call --rpc-url "$RPC" "$SINGLETON" 'VERSION()(string)')"
}

create() {
  [ -n "${SINGLETON:-}" ] || die "run deploy first"
  [ -z "${SAFE:-}" ] || die "Safe already created: $SAFE"
  local init salt=1
  init=$(cast calldata "setup(address[],uint256,address,bytes,address,address,uint256,address)" \
    "[$OWNERS]" "$THRESHOLD" "$ZERO" 0x "$HANDLER" "$ZERO" 0 "$ZERO")
  SAFE=$(cast call --rpc-url "$RPC" --from "$(ME)" "$FACTORY" "createProxyWithNonce(address,bytes,uint256)(address)" "$SINGLETON" "$init" "$salt")
  cast send --rpc-url "$RPC" --private-key "$(PK)" "$FACTORY" "createProxyWithNonce(address,bytes,uint256)" "$SINGLETON" "$init" "$salt" >/dev/null
  echo "SAFE=$SAFE" >> "$ENVF"
  status
}

status() {
  echo "Safe:      ${SAFE:-not created}"
  [ -n "${SAFE:-}" ] || return 0
  echo "owners:    $(cast call --rpc-url "$RPC" "$SAFE" 'getOwners()(address[])')"
  echo "threshold: $(cast call --rpc-url "$RPC" "$SAFE" 'getThreshold()(uint256)') of 3   nonce: $(cast call --rpc-url "$RPC" "$SAFE" 'nonce()(uint256)')   version: $(cast call --rpc-url "$RPC" "$SAFE" 'VERSION()(string)')"
  echo "signing page: https://ict-swap.com/bridge/owners/?net=mainnet&safe=$SAFE"
}

case "${1:-status}" in
  key) key ;; balance) balance ;; deploy) deploy ;; create) create ;; status) status ;;
  *) sed -n '2,13p' "$0" ;;
esac
