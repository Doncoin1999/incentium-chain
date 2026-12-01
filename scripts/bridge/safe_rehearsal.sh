#!/usr/bin/env bash
# Testnet rehearsal: a Safe (2-of-3 multisig) on the Incentium EVM as owner of the bridge.
#
# Safe's contracts are deployed directly (Safe's deterministic deployer is not available on new chains),
# a 2-of-3 Safe is created, the Incentium side of the v3 test route (router + cap module) is handed
# over to it, and the Safe then changes the cap: one signature must fail, two must work.
#
#   bash safe_rehearsal.sh keys      make three owner keys (addresses only are shown)
#   bash safe_rehearsal.sh fund      move 3 test ICT from the relayer key to the test key (gas for this)
#   bash safe_rehearsal.sh deploy    deploy Safe 1.4.1 (SafeL2, proxy factory, fallback handler)
#   bash safe_rehearsal.sh create    create the 2-of-3 Safe
#   bash safe_rehearsal.sh handover  give the Incentium router and its cap module to the Safe
#   bash safe_rehearsal.sh test      Safe changes the cap: 1 signature fails, 2 succeed, then back to 5
#   bash safe_rehearsal.sh status
#
# Runs on the testnet server next to bridge_v2_rehearsal.sh (uses ~/bridge-v2/state.env and keys).
set -euo pipefail
export PATH="$HOME/.foundry/bin:$PATH"
DIR=$HOME/bridge-v2
KEYS=$DIR/keys
SAFE_ENV=$DIR/safe.env
RPC=${INC_RPC:-http://127.0.0.1:8545}
PK=$(cat "$HOME/evm-testkey.txt")
ME=$(cast wallet address --private-key "$PK")
ZERO=0x0000000000000000000000000000000000000000
die() { echo "error: $*" >&2; exit 1; }
key() { cat "$KEYS/$1.key"; }
addr() { cast wallet address --private-key "$(key "$1")"; }
first() { awk '{print $1}'; }
. "$DIR/state.env"
[ -f "$SAFE_ENV" ] && . "$SAFE_ENV"

modules() {   # -> "ratelimit pausable" of the Incentium router's aggregation ISM
  local ism mods rl="" pa="" m
  ism=$(cast call --rpc-url "$RPC" "$INC_ROUTER" "interchainSecurityModule()(address)")
  mods=$(cast call --rpc-url "$RPC" "$ism" "modulesAndThreshold(bytes)(address[],uint8)" 0x | head -1 | tr -d '[],')
  for m in $mods; do
    if cast call --rpc-url "$RPC" "$m" "calculateCurrentLevel()(uint256)" >/dev/null 2>&1; then rl=$m
    elif cast call --rpc-url "$RPC" "$m" "paused()(bool)" >/dev/null 2>&1; then pa=$m; fi
  done
  echo "$rl $pa"
}

keys() {
  mkdir -p "$KEYS"; chmod 700 "$KEYS"
  for k in owner1 owner2 owner3; do
    [ -s "$KEYS/$k.key" ] || ( umask 077; python3 -c "import secrets; print('0x'+secrets.token_hex(32))" > "$KEYS/$k.key" )
    printf '%-7s %s\n' "$k" "$(addr $k)"
  done
}

fund() {
  cast send --rpc-url "$RPC" --private-key "$(key relayer)" "$ME" --value 3ether >/dev/null
  echo "test key now has $(cast balance --rpc-url "$RPC" --ether "$ME") ICT"
}

deploy_one() {   # $1 artifact path -> address
  local bc out
  bc=$(python3 -c "import json,sys; print(json.load(open(sys.argv[1]))['bytecode'])" "$1")
  out=$(cast send --rpc-url "$RPC" --private-key "$PK" --json --create "$bc")
  python3 -c "import json,sys; r=json.loads(sys.argv[1]); assert r['status'] in ('0x1',1), r; print(r['contractAddress'])" "$out"
}

deploy() {
  local A=$DIR/safe-1.4.1
  if [ ! -d "$A/package" ]; then
    mkdir -p "$A"; ( cd "$A" && npm pack -q @safe-global/safe-contracts@1.4.1 >/dev/null && tar xzf safe-global-safe-contracts-1.4.1.tgz )
  fi
  local B=$A/package/build/artifacts/contracts
  echo "deploying SafeProxyFactory…";            FACTORY=$(deploy_one "$B/proxies/SafeProxyFactory.sol/SafeProxyFactory.json")
  echo "deploying CompatibilityFallbackHandler…"; HANDLER=$(deploy_one "$B/handler/CompatibilityFallbackHandler.sol/CompatibilityFallbackHandler.json")
  echo "deploying SafeL2 (singleton)…"
  if ! SINGLETON=$(deploy_one "$B/SafeL2.sol/SafeL2.json" 2>/dev/null); then
    echo "SafeL2 failed (size?), deploying Safe instead…"; SINGLETON=$(deploy_one "$B/Safe.sol/Safe.json")
  fi
  printf 'FACTORY=%s\nHANDLER=%s\nSINGLETON=%s\n' "$FACTORY" "$HANDLER" "$SINGLETON" > "$SAFE_ENV"
  cat "$SAFE_ENV"
  echo "singleton VERSION: $(cast call --rpc-url "$RPC" "$SINGLETON" 'VERSION()(string)')"
}

create() {
  [ -n "${SINGLETON:-}" ] || die "run deploy first"
  local init salt=$(date +%s)
  init=$(cast calldata "setup(address[],uint256,address,bytes,address,address,uint256,address)" \
    "[$(addr owner1),$(addr owner2),$(addr owner3)]" 2 "$ZERO" 0x "$HANDLER" "$ZERO" 0 "$ZERO")
  SAFE=$(cast call --rpc-url "$RPC" --from "$ME" "$FACTORY" "createProxyWithNonce(address,bytes,uint256)(address)" "$SINGLETON" "$init" "$salt")
  cast send --rpc-url "$RPC" --private-key "$PK" "$FACTORY" "createProxyWithNonce(address,bytes,uint256)" "$SINGLETON" "$init" "$salt" >/dev/null
  grep -v '^SAFE=' "$SAFE_ENV" > "$SAFE_ENV.t"; echo "SAFE=$SAFE" >> "$SAFE_ENV.t"; mv "$SAFE_ENV.t" "$SAFE_ENV"
  echo "Safe: $SAFE"
  echo "owners: $(cast call --rpc-url "$RPC" "$SAFE" 'getOwners()(address[])')  threshold: $(cast call --rpc-url "$RPC" "$SAFE" 'getThreshold()(uint256)')"
}

handover() {
  [ -n "${SAFE:-}" ] || die "run create first"
  read -r RL _ < <(modules)
  cast send --rpc-url "$RPC" --private-key "$PK" "$RL" "transferOwnership(address)" "$SAFE" >/dev/null
  cast send --rpc-url "$RPC" --private-key "$PK" "$INC_ROUTER" "transferOwnership(address)" "$SAFE" >/dev/null
  echo "cap module owner: $(cast call --rpc-url "$RPC" "$RL" 'owner()(address)')"
  echo "router owner:     $(cast call --rpc-url "$RPC" "$INC_ROUTER" 'owner()(address)')"
  echo "(Safe: $SAFE)"
}

# Run a call through the Safe, signed by the listed owners. Prints the outcome; returns cast's status.
safe_exec() {   # $1 target  $2 calldata  $3.. owner names
  local to=$1 data=$2; shift 2
  local nonce hash sigs="" pair
  nonce=$(cast call --rpc-url "$RPC" "$SAFE" "nonce()(uint256)" | first)
  hash=$(cast call --rpc-url "$RPC" "$SAFE" \
    "getTransactionHash(address,uint256,bytes,uint8,uint256,uint256,uint256,address,address,uint256)(bytes32)" \
    "$to" 0 "$data" 0 0 0 0 "$ZERO" "$ZERO" "$nonce")
  # signatures must be ordered by signer address
  for pair in $(for o in "$@"; do echo "$(addr "$o" | tr 'A-F' 'a-f'):$o"; done | sort); do
    sigs="$sigs$(cast wallet sign --no-hash --private-key "$(key "${pair#*:}")" "$hash" | sed 's/^0x//')"
  done
  cast send --rpc-url "$RPC" --private-key "$PK" "$SAFE" \
    "execTransaction(address,uint256,bytes,uint8,uint256,uint256,uint256,address,address,bytes)" \
    "$to" 0 "$data" 0 0 0 0 "$ZERO" "$ZERO" "0x$sigs" >/dev/null 2>&1
}

capof() { cast call --rpc-url "$RPC" "$1" "maxCapacity()(uint256)" 2>/dev/null | first || echo "?"; }

test_safe() {
  [ -n "${SAFE:-}" ] || die "run create and handover first"
  read -r RL _ < <(modules)
  local six five
  six=$(( 6000000000000000000 / 86400 * 86400 )); five=$(( 5000000000000000000 / 86400 * 86400 ))
  echo "cap now: $(capof "$RL")"
  echo "1) owner1 alone asks the Safe to set the cap to 6 ICT (must fail):"
  if safe_exec "$RL" "$(cast calldata 'setRefillRate(uint256)' "$six")" owner1; then die "one signature was accepted"; fi
  echo "   refused, cap still $(capof "$RL")"
  echo "2) owner1 + owner2 (must work):"
  safe_exec "$RL" "$(cast calldata 'setRefillRate(uint256)' "$six")" owner1 owner2 || die "two signatures failed"
  echo "   done, cap now $(capof "$RL")"
  echo "3) owner2 + owner3 set it back to 5 ICT:"
  safe_exec "$RL" "$(cast calldata 'setRefillRate(uint256)' "$five")" owner2 owner3 || die "failed"
  echo "   done, cap now $(capof "$RL")"
  echo "4) the test key, no longer owner, tries directly (must fail):"
  if cast send --rpc-url "$RPC" --private-key "$PK" "$RL" "setRefillRate(uint256)" "$six" >/dev/null 2>&1; then die "old owner still in control"; fi
  echo "   refused. The Safe is in charge."
}

status() {
  echo "Safe:      ${SAFE:-not created}"
  [ -n "${SAFE:-}" ] && echo "owners:    $(cast call --rpc-url "$RPC" "$SAFE" 'getOwners()(address[])')  threshold $(cast call --rpc-url "$RPC" "$SAFE" 'getThreshold()(uint256)')  nonce $(cast call --rpc-url "$RPC" "$SAFE" 'nonce()(uint256)')"
  read -r RL _ < <(modules)
  echo "router owner:     $(cast call --rpc-url "$RPC" "$INC_ROUTER" 'owner()(address)')"
  echo "cap module owner: $(cast call --rpc-url "$RPC" "$RL" 'owner()(address)')  cap $(capof "$RL")"
}

case "${1:-status}" in
  keys) keys ;; fund) fund ;; deploy) deploy ;; create) create ;; handover) handover ;;
  test) test_safe ;; status) status ;;
  *) sed -n '2,15p' "$0" ;;
esac
