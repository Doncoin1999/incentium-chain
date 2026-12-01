#!/usr/bin/env bash
# Testnet rehearsal of the mainnet bridge security setup ("option B": open with caps).
#
# A new ICT warp route, ICT/basesepolia-incentiumtestnet-v3, on a fresh Hyperlane core, with the
# security the mainnet route will have:
#   Base side (mints ICT):        2-of-3 of OUR validators watching Incentium  + daily cap + pause
#   Incentium side (releases ICT): Hyperlane's own Base Sepolia validators     + daily cap + pause
# The validators and the relayer are Hyperlane's Rust agents in Docker. On the testnet all three
# validators run on this server (local signature folders); on mainnet each runs at its own operator.
#
#   bash bridge_v2_rehearsal.sh keys          make validator, relayer and guardian keys (addresses only are shown)
#   bash bridge_v2_rehearsal.sh fund          send test ICT / test ETH to those keys from the test key
#   bash bridge_v2_rehearsal.sh core          fresh Hyperlane core on the testnet (old one backed up, old relayer stopped)
#   bash bridge_v2_rehearsal.sh deploy [cap]  deploy the v3 route, cap in ICT per 24 h each way (default 5)
#   bash bridge_v2_rehearsal.sh agents        start 3 validators + relayer (Docker), restart if running
#   bash bridge_v2_rehearsal.sh test          transfers both ways, pause/unpause, cap delay
#   bash bridge_v2_rehearsal.sh captest       cap test with a 1 ICT cap (needs only about 1.2 test ICT)
#   bash bridge_v2_rehearsal.sh setcap 5      set the cap on both sides (ICT per 24 h)
#   bash bridge_v2_rehearsal.sh guardian test drill: the guardian must pause both sides, then unpause
#   bash bridge_v2_rehearsal.sh guardian install   run the guardian as a systemd service
#   bash bridge_v2_rehearsal.sh status        balances, cap levels, paused flags, containers
#   bash bridge_v2_rehearsal.sh logs [name]   last log lines of hyp-val1..3 or hyp-relayer
#   bash bridge_v2_rehearsal.sh stop          stop the containers (keys and data are kept)
#
# Runs on the testnet server as administrator. Uses the test key in ~/evm-testkey.txt as deployer and
# owner. Keys live in ~/bridge-v2/keys (mode 600) and are never printed.
set -euo pipefail
export PATH="$HOME/.foundry/bin:$HOME/hyperlane-cli/node_modules/.bin:$PATH"

ROUTE_NAME=${ROUTE_NAME:-basesepolia-incentiumtestnet-v3}
ROUTE=ICT/$ROUTE_NAME
DIR=$HOME/bridge-v2
KEYS=$DIR/keys
STATE=$DIR/state.env
IMG=${AGENT_IMAGE:-ghcr.io/hyperlane-xyz/hyperlane-agent:agents-v4.0.0}

INC=incentiumtestnet
INC_RPC=${INC_RPC:-http://127.0.0.1:8545}
INC_DOMAIN=20261118
# Core addresses from the local registry (a fresh core for v3: the testnet eth-rpc had pruned the logs of
# the old mailbox's first messages, so validators could not rebuild its message tree).
REG=$HOME/.hyperlane/chains/$INC/addresses.yaml
regaddr() { awk -v k="$1:" '$1==k{gsub(/"/,"",$2);print $2}' "$REG"; }
INC_MAILBOX=$(regaddr mailbox)
INC_MTH=$(regaddr merkleTreeHook)
INC_VA=$(regaddr validatorAnnounce)

BASE=basesepolia
BASE_RPC=${BASE_SEPOLIA_RPC:-https://base-sepolia-rpc.publicnode.com}
BASE_DOMAIN=84532
BASE_MAILBOX=0x6966b0E55883d49BFB24539356a2f8A673E02039
BASE_MTH=0x86fb9F1c124fB20ff130C41a79a432F770f67AFD
BASE_VA=0x20c44b1E3BeaDA1e9826CFd48BeEDABeE9871cE9
BASE_IGP=0x28B02B97a850872C4D33C3E024fab6499ad96564
# Hyperlane's validator set for Base Sepolia as origin (SDK defaultMultisigConfigs, agents-v4.0.0)
BASE_VALIDATORS='["0x3c659e0fe8d01b80d7828b421630085777346e7c"]'
BASE_THRESHOLD=1

PK=$(cat "$HOME/evm-testkey.txt")
OWNER=$(cast wallet address --private-key "$PK")
ZERO=0x0000000000000000000000000000000000000000

die() { echo "error: $*" >&2; exit 1; }
key() { cat "$KEYS/$1.key"; }
addr() { cast wallet address --private-key "$(key "$1")"; }
wei() { python3 -c "from decimal import Decimal as D; print(int(D('$1')*10**18))"; }
fmt() { python3 -c "print(f'{int(\"$1\")/10**18:,.6f}')"; }
first() { awk '{print $1}'; }
load_state() { [ -f "$STATE" ] || die "run 'deploy' first"; . "$STATE"; }

keys() {
  mkdir -p "$KEYS"; chmod 700 "$DIR" "$KEYS"
  for k in val1 val2 val3 relayer guardian; do
    if [ ! -s "$KEYS/$k.key" ]; then
      ( umask 077; python3 -c "import secrets; print('0x'+secrets.token_hex(32))" > "$KEYS/$k.key" )
    fi
    printf '%-9s %s\n' "$k" "$(addr $k)"
  done
}

fund() {
  [ -f "$KEYS/val1.key" ] || die "run 'keys' first"
  # Validators announce once on Incentium (gas in ICT); the relayer pays gas on both chains;
  # the guardian pauses on both chains.
  for k in val1 val2 val3; do
    cast send --rpc-url "$INC_RPC" --private-key "$PK" "$(addr $k)" --value "$(wei 1)" >/dev/null
  done
  cast send --rpc-url "$INC_RPC" --private-key "$PK" "$(addr relayer)" --value "$(wei 5)" >/dev/null
  cast send --rpc-url "$INC_RPC" --private-key "$PK" "$(addr guardian)" --value "$(wei 1)" >/dev/null
  cast send --rpc-url "$BASE_RPC" --private-key "$PK" "$(addr relayer)" --value 600000000000000 >/dev/null   # 0.0006 ETH
  cast send --rpc-url "$BASE_RPC" --private-key "$PK" "$(addr guardian)" --value 200000000000000 >/dev/null  # 0.0002 ETH
  echo "funded: 1 ICT to each validator, 5 ICT + 0.0006 ETH to the relayer, 1 ICT + 0.0002 ETH to the guardian"
}

deploy() {
  [ -f "$KEYS/val1.key" ] || die "run 'keys' and 'fund' first"
  local cap; cap=$(wei "${1:-5}")
  cap=$(( cap / 86400 * 86400 ))     # the SDK rounds the cap down to a multiple of 86400
  local guardian v1 v2 v3; guardian=$(addr guardian); v1=$(addr val1); v2=$(addr val2); v3=$(addr val3)
  local d="$HOME/.hyperlane/deployments/warp_routes/ICT"
  mkdir -p "$d"
  cat > "$d/$ROUTE_NAME-deploy.yaml" <<EOF
# Bridge v2 rehearsal: 2-of-3 own validators (Incentium -> Base), Hyperlane validators (Base -> Incentium),
# daily cap and pause on both sides. All modules must accept (threshold 3).
$INC:
  type: native
  owner: "$OWNER"
  mailbox: "$INC_MAILBOX"
  interchainSecurityModule:
    type: staticAggregationIsm
    threshold: 3
    modules:
      - type: messageIdMultisigIsm
        validators: $BASE_VALIDATORS
        threshold: $BASE_THRESHOLD
      - type: rateLimitedIsm
        maxCapacity: "$cap"
        owner: "$OWNER"
      - type: pausableIsm
        owner: "$guardian"
        paused: false
$BASE:
  type: synthetic
  name: "Incentium"
  symbol: "ICT"
  decimals: 18
  owner: "$OWNER"
  mailbox: "$BASE_MAILBOX"
  interchainSecurityModule:
    type: staticAggregationIsm
    threshold: 3
    modules:
      - type: messageIdMultisigIsm
        validators: ["$v1", "$v2", "$v3"]
        threshold: 2
      - type: rateLimitedIsm
        maxCapacity: "$cap"
        owner: "$OWNER"
      - type: pausableIsm
        owner: "$guardian"
        paused: false
EOF
  local inc_from base_from
  # Our validators rebuild the Incentium merkle tree from the mailbox's first message, so they index
  # from the block the mailbox was deployed in (the eth-rpc must still have the logs from then).
  # Mailbox.deployedBlock() alone proved too late on the testnet (message 2 sat one block before it),
  # so start well before it.
  inc_from=$(cast call --rpc-url "$INC_RPC" "$INC_MAILBOX" "deployedBlock()(uint256)" | first)
  inc_from=$(( inc_from > 20000 ? inc_from - 20000 : 0 ))
  base_from=$(cast block-number --rpc-url "$BASE_RPC")
  HYP_KEY=$PK hyperlane warp deploy -w "$ROUTE" --yes
  local cfg="$d/$ROUTE_NAME-config.yaml"
  [ -f "$cfg" ] || die "deploy wrote no $cfg"
  local inc_router base_router
  inc_router=$(python3 - "$cfg" <<'PY'
import sys,re
s=open(sys.argv[1]).read()
for blk in s.split('\n  - '):
    if 'chainName: incentiumtestnet' in blk:
        print(re.search(r'addressOrDenom:\s*"?(0x[0-9a-fA-F]{40})', blk).group(1))
PY
)
  base_router=$(python3 - "$cfg" <<'PY'
import sys,re
s=open(sys.argv[1]).read()
for blk in s.split('\n  - '):
    if 'chainName: basesepolia' in blk:
        print(re.search(r'addressOrDenom:\s*"?(0x[0-9a-fA-F]{40})', blk).group(1))
PY
)
  [ -n "$inc_router" ] && [ -n "$base_router" ] || die "could not read router addresses from $cfg"
  cat > "$STATE" <<EOF
INC_ROUTER=$inc_router
BASE_ROUTER=$base_router
INC_FROM=$inc_from
BASE_FROM=$base_from
CAP=$cap
EOF
  echo "deployed: Incentium router $inc_router, Base Sepolia router (synthetic ICT) $base_router, cap $(fmt "$cap") ICT/24h"
}

core() {
  local bk; bk=$HOME/hyperlane/addresses-before-v3-$(date +%Y%m%d%H%M).yaml
  cp "$REG" "$bk"
  sudo systemctl stop hyperlane-relayer 2>/dev/null || true
  sudo systemctl disable hyperlane-relayer 2>/dev/null || true
  stop
  rm -rf "$DIR/db" "$STATE"
  ( cd "$HOME/hyperlane" && HYP_KEY=$PK hyperlane core deploy --chain "$INC" --yes )
  echo "old core addresses saved in $bk; new ones:"
  grep -E 'mailbox|merkleTreeHook|validatorAnnounce' "$REG"
}

agent_config() {
  load_state
  local igp; igp=$(awk '/interchainGasPaymaster:/{gsub(/"/,"",$2);print $2}' "$HOME/.hyperlane/chains/$INC/addresses.yaml" 2>/dev/null || true)
  python3 - "$DIR/agent-config.json" <<EOF
import json,sys
cfg={"chains":{
 "$INC":{"name":"$INC","domainId":$INC_DOMAIN,"chainId":$INC_DOMAIN,"protocol":"ethereum",
   "rpcUrls":[{"http":"$INC_RPC"}],
   "blocks":{"confirmations":1,"estimateBlockTime":6,"reorgPeriod":2},
   "nativeToken":{"name":"Incentium","symbol":"ICT","decimals":18},
   "mailbox":"$INC_MAILBOX","merkleTreeHook":"$INC_MTH","validatorAnnounce":"$INC_VA",
   "interchainGasPaymaster":"${igp:-$ZERO}","index":{"from":$INC_FROM,"chunk":1000}},
 "$BASE":{"name":"$BASE","domainId":$BASE_DOMAIN,"chainId":$BASE_DOMAIN,"protocol":"ethereum",
   "rpcUrls":[{"http":"$BASE_RPC"},{"http":"https://sepolia.base.org"}],
   "blocks":{"confirmations":1,"estimateBlockTime":2,"reorgPeriod":1},
   "nativeToken":{"name":"Ether","symbol":"ETH","decimals":18},
   "mailbox":"$BASE_MAILBOX","merkleTreeHook":"$BASE_MTH","validatorAnnounce":"$BASE_VA",
   "interchainGasPaymaster":"$BASE_IGP","index":{"from":$BASE_FROM,"chunk":1000}}}}
json.dump(cfg,open(sys.argv[1],"w"),indent=1)
EOF
}

agents() {
  load_state
  command -v docker >/dev/null || { sudo apt-get update -qq && sudo apt-get install -y -qq docker.io && sudo usermod -aG docker "$USER"; }
  local D="docker"; docker ps >/dev/null 2>&1 || D="sudo docker"
  agent_config
  mkdir -p "$DIR/sigs" "$DIR/db"
  $D pull -q "$IMG" >/dev/null
  local i
  for i in 1 2 3; do
    mkdir -p "$DIR/sigs/val$i" "$DIR/db/val$i"
    ( umask 077; printf 'HYP_VALIDATOR_KEY=%s\nHYP_CHAINS_%s_SIGNER_KEY=%s\nHYP_METRICSPORT=%s\n' \
        "$(key val$i)" "${INC^^}" "$(key val$i)" "909$i" > "$DIR/val$i.env" )
    $D rm -f "hyp-val$i" >/dev/null 2>&1 || true
    $D run -d --name "hyp-val$i" --restart unless-stopped --network host --user "$(id -u):$(id -g)" \
      --env-file "$DIR/val$i.env" -e CONFIG_FILES=/config/agent-config.json \
      -v "$DIR/agent-config.json:/config/agent-config.json:ro" \
      -v "$DIR/db/val$i:/hyperlane_db" -v "$DIR/sigs:$DIR/sigs" \
      "$IMG" ./validator --db /hyperlane_db --originChainName "$INC" \
      --checkpointSyncer.type localStorage --checkpointSyncer.path "$DIR/sigs/val$i" >/dev/null
  done
  mkdir -p "$DIR/db/relayer"
  ( umask 077; printf 'HYP_DEFAULTSIGNER_KEY=%s\nHYP_METRICSPORT=9095\n' "$(key relayer)" > "$DIR/relayer.env" )
  local wl
  wl=$(printf '[{"originDomain":%s,"senderAddress":"%s","destinationDomain":%s,"recipientAddress":"%s"},{"originDomain":%s,"senderAddress":"%s","destinationDomain":%s,"recipientAddress":"%s"}]' \
    "$INC_DOMAIN" "$INC_ROUTER" "$BASE_DOMAIN" "$BASE_ROUTER" "$BASE_DOMAIN" "$BASE_ROUTER" "$INC_DOMAIN" "$INC_ROUTER")
  $D rm -f hyp-relayer >/dev/null 2>&1 || true
  $D run -d --name hyp-relayer --restart unless-stopped --network host --user "$(id -u):$(id -g)" \
    --env-file "$DIR/relayer.env" -e CONFIG_FILES=/config/agent-config.json \
    -v "$DIR/agent-config.json:/config/agent-config.json:ro" \
    -v "$DIR/db/relayer:/hyperlane_db" -v "$DIR/sigs:$DIR/sigs:ro" \
    "$IMG" ./relayer --db /hyperlane_db --relayChains "$INC,$BASE" \
    --allowLocalCheckpointSyncers true --gasPaymentEnforcement '[{"type":"none"}]' \
    --igpIndexingEnabled false --whitelist "$wl" >/dev/null
  sleep 20
  $D ps --filter name=hyp- --format '{{.Names}}  {{.Status}}'
  echo "validator announcements on Incentium:"
  cast call --rpc-url "$INC_RPC" "$INC_VA" "getAnnouncedStorageLocations(address[])(string[][])" \
    "[$(addr val1),$(addr val2),$(addr val3)]" || true
}

# The aggregation ISM of a router and its rate-limit / pausable modules.
modules() {   # $1 rpc  $2 router  -> prints "ratelimit pausable"
  local ism mods rl="" pa="" m
  ism=$(cast call --rpc-url "$1" "$2" "interchainSecurityModule()(address)")
  mods=$(cast call --rpc-url "$1" "$ism" "modulesAndThreshold(bytes)(address[],uint8)" 0x | head -1 | tr -d '[],')
  for m in $mods; do
    if cast call --rpc-url "$1" "$m" "calculateCurrentLevel()(uint256)" >/dev/null 2>&1; then rl=$m
    elif cast call --rpc-url "$1" "$m" "paused()(bool)" >/dev/null 2>&1; then pa=$m; fi
  done
  echo "$rl $pa"
}

status() {
  load_state
  local me; me=$OWNER
  read -r INC_RL INC_PA < <(modules "$INC_RPC" "$INC_ROUTER")
  read -r BASE_RL BASE_PA < <(modules "$BASE_RPC" "$BASE_ROUTER")
  echo "route               $ROUTE"
  echo "locked on Incentium $(fmt "$(cast balance --rpc-url "$INC_RPC" "$INC_ROUTER")") ICT"
  echo "synthetic on Base   $(fmt "$(cast call --rpc-url "$BASE_RPC" "$BASE_ROUTER" 'totalSupply()(uint256)' | first)") ICT"
  echo "test key on Base    $(fmt "$(cast call --rpc-url "$BASE_RPC" "$BASE_ROUTER" 'balanceOf(address)(uint256)' "$me" | first)") ICT"
  echo "cap left -> Base    $(fmt "$(cast call --rpc-url "$BASE_RPC" "$BASE_RL" 'calculateCurrentLevel()(uint256)' | first)") of $(fmt "$CAP") ICT"
  echo "cap left -> Inc.    $(fmt "$(cast call --rpc-url "$INC_RPC" "$INC_RL" 'calculateCurrentLevel()(uint256)' | first)") of $(fmt "$CAP") ICT"
  echo "paused Base / Inc.  $(cast call --rpc-url "$BASE_RPC" "$BASE_PA" 'paused()(bool)') / $(cast call --rpc-url "$INC_RPC" "$INC_PA" 'paused()(bool)')"
  local n i; n=$(cast call --rpc-url "$INC_RPC" "$INC_MTH" "count()(uint32)" | first)
  for i in 1 2 3; do
    echo "val$i signed up to   $(cat "$DIR/sigs/val$i/index.json" 2>/dev/null || echo none) (messages on Incentium: $n, last index $((n-1)))"
  done
  local D="docker"; docker ps >/dev/null 2>&1 || D="sudo docker"
  $D ps -a --filter name=hyp- --format 'container           {{.Names}}  {{.Status}}' 2>/dev/null || true
}

send() {   # $1 origin  $2 destination  $3 ICT
  HYP_KEY=$PK hyperlane warp send -w "$ROUTE" --origin "$1" --destination "$2" --amount "$(wei "$3")" --quick --yes
}

wait_base_balance() {   # $1 target wei  $2 seconds
  local t=0 b
  while [ $t -lt "$2" ]; do
    b=$(cast call --rpc-url "$BASE_RPC" "$BASE_ROUTER" 'balanceOf(address)(uint256)' "$OWNER" | first)
    python3 -c "import sys; sys.exit(0 if int('$b')>=int('$1') else 1)" && { echo "  delivered after ${t}s"; return 0; }
    sleep 10; t=$((t+10))
  done
  echo "  not delivered within $2 s"; return 1
}

test_route() {
  load_state
  read -r _ BASE_PA < <(modules "$BASE_RPC" "$BASE_ROUTER")
  local start; start=$(cast call --rpc-url "$BASE_RPC" "$BASE_ROUTER" 'balanceOf(address)(uint256)' "$OWNER" | first)
  echo "1) 1 ICT Incentium -> Base (2-of-3 own validators must sign)"
  send "$INC" "$BASE" 1
  wait_base_balance "$(python3 -c "print($start+10**18)")" 300 || die "transfer 1 failed: see 'logs hyp-relayer' and 'logs hyp-val1'"

  echo "2) pause the Base side, send 0.5 ICT: must NOT arrive"
  cast send --rpc-url "$BASE_RPC" --private-key "$(key guardian)" "$BASE_PA" "pause()" >/dev/null
  send "$INC" "$BASE" 0.5
  if wait_base_balance "$(python3 -c "print($start+15*10**17)")" 90; then die "delivered while paused"; fi
  echo "   unpause: now it must arrive"
  cast send --rpc-url "$BASE_RPC" --private-key "$(key guardian)" "$BASE_PA" "unpause()" >/dev/null
  wait_base_balance "$(python3 -c "print($start+15*10**17)")" 600 || die "not delivered after unpause"

  echo "3) 0.5 ICT Base -> Incentium (Hyperlane's Base Sepolia validators)"
  local before; before=$(cast balance --rpc-url "$INC_RPC" "$OWNER")
  send "$BASE" "$INC" 0.5
  local t=0 now
  while [ $t -lt 600 ]; do
    now=$(cast balance --rpc-url "$INC_RPC" "$OWNER")
    python3 -c "import sys; sys.exit(0 if int('$now')>int('$before')+4*10**17 else 1)" && { echo "  delivered after ${t}s"; break; }
    sleep 15; t=$((t+15))
  done
  [ $t -lt 600 ] || echo "  not delivered within 600 s (check 'logs hyp-relayer')"

  echo "4) cap: send more than is left of today's cap -> waits, then arrives when the cap refills"
  read -r BASE_RL _ < <(modules "$BASE_RPC" "$BASE_ROUTER")
  local left amount
  left=$(cast call --rpc-url "$BASE_RPC" "$BASE_RL" 'calculateCurrentLevel()(uint256)' | first)
  amount=$(python3 -c "print(f'{($left+10**17)/10**18:.6f}')")
  echo "   cap left $(fmt "$left") ICT, sending $amount ICT (0.1 over)"
  start=$(cast call --rpc-url "$BASE_RPC" "$BASE_ROUTER" 'balanceOf(address)(uint256)' "$OWNER" | first)
  send "$INC" "$BASE" "$amount"
  if wait_base_balance "$(python3 -c "print($start+$left)")" 60; then die "delivered over the cap"; fi
  echo "   held back as expected; it is delivered automatically once 0.1 ICT of cap has refilled"
  echo "   (about $(python3 -c "print(round(0.1*86400/($CAP/1e18)/60))") minutes). Check later with: bash $0 status"
}

setcap() {   # set the cap on both sides (owner = test key); the current level is not reset
  load_state
  local cap; cap=$(wei "${1:?ICT per 24 h}"); cap=$(( cap / 86400 * 86400 ))
  read -r BASE_RL _ < <(modules "$BASE_RPC" "$BASE_ROUTER")
  read -r INC_RL _ < <(modules "$INC_RPC" "$INC_ROUTER")
  cast send --rpc-url "$BASE_RPC" --private-key "$PK" "$BASE_RL" "setRefillRate(uint256)" "$cap" >/dev/null
  cast send --rpc-url "$INC_RPC" --private-key "$PK" "$INC_RL" "setRefillRate(uint256)" "$cap" >/dev/null
  sed -i "s/^CAP=.*/CAP=$cap/" "$STATE"
  echo "cap now $(fmt "$cap") ICT per 24 h on both sides"
}

captest() {   # lower the cap to 1 ICT, send 0.1 over what is left: it must be held back
  load_state
  echo "test key on Incentium: $(fmt "$(cast balance --rpc-url "$INC_RPC" "$OWNER")") ICT"
  setcap 1
  read -r BASE_RL _ < <(modules "$BASE_RPC" "$BASE_ROUTER")
  local left amount start
  # use up half the cap first, so "0.1 over what is left" stays below the cap itself
  start=$(cast call --rpc-url "$BASE_RPC" "$BASE_ROUTER" 'balanceOf(address)(uint256)' "$OWNER" | first)
  send "$INC" "$BASE" 0.5
  wait_base_balance "$(python3 -c "print($start+5*10**17)")" 600 || die "0.5 ICT not delivered"
  left=$(cast call --rpc-url "$BASE_RPC" "$BASE_RL" 'calculateCurrentLevel()(uint256)' | first)
  amount=$(python3 -c "print(f'{($left+10**17)/10**18:.6f}')")
  echo "cap left $(fmt "$left") ICT, sending $amount ICT (0.1 over)"
  start=$(cast call --rpc-url "$BASE_RPC" "$BASE_ROUTER" 'balanceOf(address)(uint256)' "$OWNER" | first)
  send "$INC" "$BASE" "$amount"
  if wait_base_balance "$(python3 -c "print($start+$left)")" 90; then die "delivered over the cap"; fi
  echo "held back as expected: it arrives by itself once 0.1 ICT of cap has refilled (about 2.4 hours at 1 ICT/day)."
  echo "check later with: bash $0 status   (restore the cap afterwards with: bash $0 setcap 5)"
}

guardian() {   # test: one normal check + a drill that must pause both sides, then unpause | install: systemd service
  load_state
  local G=$HOME/bridge_guardian.py
  [ -f "$G" ] || G=$HOME/incentium-chain/scripts/bridge/bridge_guardian.py
  [ -f "$G" ] || die "bridge_guardian.py not found in ~ or ~/incentium-chain/scripts/bridge"
  read -r _ INC_PA < <(modules "$INC_RPC" "$INC_ROUTER")
  read -r _ BASE_PA < <(modules "$BASE_RPC" "$BASE_ROUTER")
  local conf
  conf() { cat <<EOF
{"incentium_rpc": "$INC_RPC", "base_rpc": "$BASE_RPC",
 "incentium_router": "$INC_ROUTER", "base_router": "$BASE_ROUTER",
 "incentium_pausable": "$INC_PA", "base_pausable": "$BASE_PA",
 "key_file": "$KEYS/guardian.key", "interval": 30, "tolerance_wei": "$1"}
EOF
  }
  conf 0 > "$DIR/guardian.json"
  case "${1:-test}" in
    test)
      echo "1) normal check (must say ok):"
      python3 "$G" --config "$DIR/guardian.json" --once || die "normal check failed"
      echo "2) drill: pretend the books are off by 1 wei (must pause both sides):"
      conf -1 > "$DIR/guardian-drill.json"
      python3 "$G" --config "$DIR/guardian-drill.json" --once && die "drill did not trigger"
      rm -f "$DIR/guardian-drill.json"
      echo "   paused Base / Incentium: $(cast call --rpc-url "$BASE_RPC" "$BASE_PA" 'paused()(bool)') / $(cast call --rpc-url "$INC_RPC" "$INC_PA" 'paused()(bool)')"
      echo "3) unpause both (a manual decision on mainnet):"
      cast send --rpc-url "$BASE_RPC" --private-key "$(key guardian)" "$BASE_PA" "unpause()" >/dev/null
      cast send --rpc-url "$INC_RPC" --private-key "$(key guardian)" "$INC_PA" "unpause()" >/dev/null
      echo "   paused Base / Incentium: $(cast call --rpc-url "$BASE_RPC" "$BASE_PA" 'paused()(bool)') / $(cast call --rpc-url "$INC_RPC" "$INC_PA" 'paused()(bool)')"
      ;;
    install)
      sudo tee /etc/systemd/system/bridge-guardian-testnet.service >/dev/null <<EOF
[Unit]
Description=ICT bridge guardian (testnet rehearsal route)
After=network-online.target
[Service]
User=$USER
Environment=PATH=$HOME/.foundry/bin:/usr/local/bin:/usr/bin:/bin
ExecStart=/usr/bin/python3 $G --config $DIR/guardian.json
Restart=always
RestartSec=10
[Install]
WantedBy=multi-user.target
EOF
      sudo systemctl daemon-reload
      sudo systemctl enable --now bridge-guardian-testnet
      sleep 5; journalctl -u bridge-guardian-testnet -n 3 --no-pager
      ;;
  esac
}

logs() {
  local D="docker"; docker ps >/dev/null 2>&1 || D="sudo docker"
  $D logs --tail 40 "${1:-hyp-relayer}" 2>&1
}

stop() {
  local D="docker"; docker ps >/dev/null 2>&1 || D="sudo docker"
  $D stop hyp-val1 hyp-val2 hyp-val3 hyp-relayer 2>/dev/null || true
}

case "${1:-status}" in
  keys) keys ;;
  fund) fund ;;
  core) core ;;
  deploy) deploy "${2:-5}" ;;
  agents) agents ;;
  test) test_route ;;
  status) status ;;
  logs) logs "${2:-}" ;;
  setcap) setcap "${2:-}" ;;
  captest) captest ;;
  guardian) guardian "${2:-test}" ;;
  stop) stop ;;
  *) sed -n '2,22p' "$0" ;;
esac
