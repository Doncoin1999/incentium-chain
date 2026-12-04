#!/usr/bin/env bash
# ICT bridge to Base, MAINNET ("Beta": open with a daily cap, a pause and a guardian).
# Same design as the testnet rehearsal (bridge_v2_rehearsal.sh) and docs/BRIDGE.md:
#   Base side (mints ICT):         2-of-3 OUR validators watching Incentium + daily cap + pause
#   Incentium side (releases ICT): Hyperlane's own Base validators (3 of 5)  + daily cap + pause
#
# Runs on server C (94.72.107.58) as administrator. Server C also runs validator 3, the relayer and the
# guardian. Validators 1 and 2 run on server A and on 156.67.101.75 with validator-setup.sh.
# The deployer key made here is throwaway: it pays for the deployment and the test transfers, and owns
# nothing afterwards. Every contract is owned by OWNER below (kept OFF this server); the guardian key can
# only pause. Keys live in ~/bridge-mainnet/keys (mode 600) and are never printed.
#
# In order (docs/BRIDGE_MAINNET_SJEKKLISTE.md has the whole list):
#   bash bridge_mainnet.sh setup                 install Foundry, the Hyperlane CLI and Docker if missing
#   bash bridge_mainnet.sh archive-rpc [port]    a long-memory eth-rpc for the bridge (before 'core')
#   bash bridge_mainnet.sh keys                  make deployer, relayer and guardian keys; show what to fund
#   bash bridge_mainnet.sh balances              balances of all bridge keys
#   bash bridge_mainnet.sh core                  Hyperlane core on Incentium mainnet (owner = OWNER)
#   bash bridge_mainnet.sh agent-config          write agent-config.json (publish it on ict-swap.com)
#   bash bridge_mainnet.sh validators A B C      record the three validator addresses
#   bash bridge_mainnet.sh fund                  1 ICT to each validator, ICT+ETH to relayer and guardian
#   bash bridge_mainnet.sh announced             have all three validators announced themselves?
#   bash bridge_mainnet.sh deploy                the warp route, cap $CAP_ICT ICT per 24 h each way
#   bash bridge_mainnet.sh base-rpc              a Base RPC URL with an API key, for relayer and guardian
#   bash bridge_mainnet.sh relayer               start the relayer (Docker)
#   bash bridge_mainnet.sh guardian mail         enter the SMTP account for alert e-mails (stored mode 600)
#   bash bridge_mainnet.sh guardian mail-test    send a test e-mail to $ALERT_TO
#   bash bridge_mainnet.sh guardian install      run the guardian as a systemd service
#   bash bridge_mainnet.sh test                  1 ICT to Base and back, plus a pause drill on Base
#   bash bridge_mainnet.sh status                locked/supply, cap left, paused flags, containers
#   bash bridge_mainnet.sh links                 the lines for swap/web/links.js
#   bash bridge_mainnet.sh owner-commands        commands for OWNER: change the cap, move to a Safe
#   bash bridge_mainnet.sh deposit-address 0x..  the 5… address that funds a 0x address on Incentium
#   bash bridge_mainnet.sh logs [container]      last log lines of hyp-relayer (or hyp-validator)
set -euo pipefail
export PATH="$HOME/.foundry/bin:$HOME/hyperlane-cli/node_modules/.bin:$PATH"

# ---------------------------------------------------------------- decided values (3 Dec 2026)
OWNER=0x01C65ac8CD7D32336b54dfEEFCC8b485607741Da   # owns routers, cap modules, core, proxy admins
CAP_ICT=${CAP_ICT:-25000}                            # ICT per 24 h, each direction
ALERT_TO=mail@incentium.org
ROUTE_NAME=base-incentium
ROUTE=ICT/$ROUTE_NAME
IMG=${AGENT_IMAGE:-ghcr.io/hyperlane-xyz/hyperlane-agent:agents-v4.0.0}   # as rehearsed on testnet
CLI_VERSION=45.2.0                                                           # as rehearsed on testnet

DIR=$HOME/bridge-mainnet
KEYS=$DIR/keys
STATE=$DIR/state.env

INC=incentium
INC_DOMAIN=428428
INC_PUBLIC_RPC=https://evm.incentium.org
INC_GENESIS=0xb0544be0ccc0f6f3c6e9fe0a5817fc3bcb99a763ad6d2e8e25b462c5688fa04b   # mainnet ("Incentium"), checked 4 Dec 2026
BRIDGE_RPC_HOST=${BRIDGE_RPC_HOST:-evm-bridge.incentium.org}     # served by 'archive-rpc' on this server
BRIDGE_RPC_PORT=8546

BASE=base
BASE_DOMAIN=8453
BASE_PUBLIC_RPC=https://mainnet.base.org
# A Base RPC with an API key (Alchemy, QuickNode, ...) for the relayer and guardian: free public RPCs
# refuse log ranges and some receipt lookups. Set it with 'base-rpc'; it is kept in a mode-600 file and
# never written into the published agent-config.json.
BASE_RPC_FILE=$HOME/bridge-mainnet/base_rpc
BASE_RPC=${BASE_RPC:-$( [ -s "$BASE_RPC_FILE" ] && cat "$BASE_RPC_FILE" || echo "$BASE_PUBLIC_RPC" )}
# Hyperlane's core on Base (hyperlane-registry chains/base/addresses.yaml, checked 3 Dec 2026)
BASE_MAILBOX=0xeA87ae93Fa0019a82A727bfd3eBd1cFCa8f64f1D
BASE_MTH=0x19dc38aeae620380430C200a6E990D5Af5480117
BASE_VA=0x182E8d7c5F1B06201b102123FC7dF0EaeB445a7B
BASE_IGP=0xc3F23848Ed2e04C0c6d41bd7804fa8f89F940B94
# Hyperlane's validator set for Base as origin (SDK defaultMultisigConfigs: Abacus Works, Zee Prime,
# Substance Labs, Luganodes, Enigma; all five announced on Base's ValidatorAnnounce, checked 3 Dec 2026)
BASE_VALIDATORS='["0xa5962efa3ec138bf7ca8f7fde86b7ee32e24bf03", "0x5450447aee7b544c462c9352bef7cad049b0c2dc", "0xb8cf45d7bab79c965843206d5f4d83bb866d6e86", "0xe957310e17730f29862e896709cce62d24e4b773", "0x34a14934d7c18a21440b59dfe9bf132ce601457d"]'
BASE_THRESHOLD=3

ZERO=0x0000000000000000000000000000000000000000
REG=$HOME/.hyperlane/chains/$INC/addresses.yaml

die() { echo "error: $*" >&2; exit 1; }
key() { cat "$KEYS/$1.key"; }
addr() { cast wallet address --private-key "$(key "$1")"; }
wei() { python3 -c "from decimal import Decimal as D; print(int(D('$1')*10**18))"; }
fmt() { python3 -c "print(f'{int(\"$1\")/10**18:,.6f}')"; }
first() { awk '{print $1}'; }
regaddr() { awk -v k="$1:" '$1==k{gsub(/"/,"",$2);print $2}' "$REG"; }
inc_rpc() {   # the bridge's own eth-rpc if it answers, else the public one
  if [ -f "$DIR/bridge-rpc.ok" ]; then echo "http://127.0.0.1:$BRIDGE_RPC_PORT"; else echo "$INC_PUBLIC_RPC"; fi
}
docker_cmd() { if docker ps >/dev/null 2>&1; then echo docker; else echo "sudo docker"; fi; }
load_state() { [ -f "$STATE" ] || die "nothing deployed yet (no $STATE)"; . "$STATE"; }
setstate() {  # setstate KEY VALUE
  mkdir -p "$DIR"; touch "$STATE"
  if grep -q "^$1=" "$STATE"; then sed -i "s|^$1=.*|$1=$2|" "$STATE"; else echo "$1=$2" >> "$STATE"; fi
}
cap_wei() { python3 -c "from decimal import Decimal as D; print(int(D('$CAP_ICT')*10**18)//86400*86400)"; }   # the SDK rounds to a multiple of 86400
ensure_ok() { python3 -c "import sys; sys.exit(0 if int('$1')>=int('$2') else 1)"; }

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
deposit_address() {   # native account of a 0x address on Incentium (pallet-revive fallback account)
  local a=${1,,}; [[ $a =~ ^0x[0-9a-f]{40}$ ]] || die "not a 0x address: $1"
  ss58 "${a}eeeeeeeeeeeeeeeeeeeeeeee"
}

# ---------------------------------------------------------------- setup
setup() {
  command -v python3 >/dev/null || die "python3 missing"
  if ! command -v cast >/dev/null; then
    curl -fsSL https://foundry.paradigm.xyz | bash
    "$HOME/.foundry/bin/foundryup"
  fi
  if ! command -v hyperlane >/dev/null; then
    command -v npm >/dev/null || die "node/npm missing: install Node 20 or 22 first (e.g. sudo apt-get install -y nodejs npm)"
    mkdir -p "$HOME/hyperlane-cli"
    ( cd "$HOME/hyperlane-cli" && npm init -y >/dev/null && npm install -q "@hyperlane-xyz/cli@$CLI_VERSION" )
  fi
  command -v docker >/dev/null || { sudo apt-get update -qq && sudo apt-get install -y -qq docker.io && sudo usermod -aG docker "$USER"; }
  echo "cast:       $(cast --version | head -1)"
  echo "hyperlane:  $(hyperlane --version 2>/dev/null | tail -1)"
  echo "docker:     $(docker --version 2>/dev/null || sudo docker --version)"
  [ "$(cast chain-id --rpc-url "$INC_PUBLIC_RPC")" = "$INC_DOMAIN" ] || die "$INC_PUBLIC_RPC is not chain $INC_DOMAIN"
  [ "$(cast chain-id --rpc-url "$BASE_RPC")" = "$BASE_DOMAIN" ] || die "$BASE_RPC is not Base mainnet"
  echo "both chains answer: Incentium $INC_DOMAIN, Base $BASE_DOMAIN"
}

# ---------------------------------------------------------------- long-memory eth-rpc for the bridge
# The public eth-rpc keeps only the last 10,000 blocks (~17 h). Validators rebuild the mailbox's message
# tree from its first message, so a validator that (re)starts later needs older logs. This second eth-rpc
# keeps 5,000,000 blocks (~1 year at 6 s) and is started BEFORE the core is deployed, so it has every
# bridge log from the first block on. It reads the local mainnet node over WebSocket.
archive_rpc() {
  local port=${1:-}
  [ -x "$HOME/bin/eth-rpc" ] || die "~/bin/eth-rpc missing: copy it from the testnet server (docs/EVM.md, section eth-rpc)"
  if [ -z "$port" ]; then
    echo "WebSocket ports this server listens on (pick the MAINNET node's RPC port):"
    sudo ss -ltnp | awk 'NR>1{print $4, $6}' | grep -E ':(99[0-9][0-9]|9944|9945)\b' || true
    die "run again with the port, e.g.: bash $0 archive-rpc 9944"
  fi
  # check that this port is mainnet: its genesis must match the public mainnet node's genesis
  local g_local g_pub
  g_local=$(curl -fsS -H 'content-type: application/json' -d '{"jsonrpc":"2.0","id":1,"method":"chain_getBlockHash","params":[0]}' "http://127.0.0.1:$port" | python3 -c "import json,sys; print(json.load(sys.stdin)['result'])") \
    || die "no node RPC on 127.0.0.1:$port"
  # mainnet genesis from the public Substrate RPC (eth-rpc has no block 0); fixed value as fallback
  g_pub=$(curl -fsS -H 'content-type: application/json' -d '{"jsonrpc":"2.0","id":1,"method":"chain_getBlockHash","params":[0]}' https://rpc.incentium.org 2>/dev/null \
    | python3 -c "import json,sys; print(json.load(sys.stdin)['result'])" 2>/dev/null || echo "$INC_GENESIS")
  echo "node on :$port genesis $g_local"
  echo "public mainnet genesis $g_pub"
  [ "${g_local,,}" = "${g_pub,,}" ] || die "port $port is not the mainnet node (genesis differs): try another port"
  # its own database, so it never shares one with another eth-rpc on this server
  local dbflag="" help; help=$("$HOME/bin/eth-rpc" --help 2>&1 || true)
  mkdir -p "$HOME/eth-rpc-bridge-db"
  if grep -q -- '--database-url' <<<"$help"; then dbflag="--database-url sqlite://$HOME/eth-rpc-bridge-db/eth-rpc.db?mode=rwc"
  elif grep -q -- '--base-path' <<<"$help"; then dbflag="--base-path $HOME/eth-rpc-bridge-db"; fi
  sudo tee /etc/systemd/system/eth-rpc-bridge.service >/dev/null <<EOF
[Unit]
Description=Incentium mainnet eth-rpc for the bridge agents (keeps 5,000,000 blocks)
After=network-online.target
[Service]
User=$USER
WorkingDirectory=$HOME/eth-rpc-bridge-db
ExecStart=$HOME/bin/eth-rpc --node-rpc-url ws://127.0.0.1:$port --eth-pruning 5000000 --rpc-port $BRIDGE_RPC_PORT --rpc-cors all $dbflag
Restart=always
RestartSec=10
[Install]
WantedBy=multi-user.target
EOF
  sudo systemctl daemon-reload
  sudo systemctl enable --now eth-rpc-bridge
  sleep 15
  local cid; cid=$(cast chain-id --rpc-url "http://127.0.0.1:$BRIDGE_RPC_PORT" 2>/dev/null || true)
  [ "$cid" = "$INC_DOMAIN" ] || { journalctl -u eth-rpc-bridge -n 20 --no-pager; die "eth-rpc-bridge does not answer with chain $INC_DOMAIN"; }
  touch "$DIR/bridge-rpc.ok" 2>/dev/null || { mkdir -p "$DIR"; touch "$DIR/bridge-rpc.ok"; }
  echo "eth-rpc-bridge runs on 127.0.0.1:$BRIDGE_RPC_PORT (chain $cid, block $(cast block-number --rpc-url "http://127.0.0.1:$BRIDGE_RPC_PORT"))"
  # public HTTPS name for the validators on the other servers
  if command -v caddy >/dev/null && [ -f /etc/caddy/Caddyfile ]; then
    if ! sudo grep -q "^$BRIDGE_RPC_HOST" /etc/caddy/Caddyfile; then
      sudo cp /etc/caddy/Caddyfile /etc/caddy/Caddyfile.bak-eth-rpc-bridge
      printf "\n%s {\n\tencode gzip\n\treverse_proxy 127.0.0.1:%s\n}\n" "$BRIDGE_RPC_HOST" "$BRIDGE_RPC_PORT" | sudo tee -a /etc/caddy/Caddyfile >/dev/null
      sudo caddy validate --config /etc/caddy/Caddyfile --adapter caddyfile >/dev/null \
        || { sudo cp /etc/caddy/Caddyfile.bak-eth-rpc-bridge /etc/caddy/Caddyfile; die "Caddy config invalid, restored"; }
      sudo systemctl reload caddy
    fi
    echo "Caddy serves https://$BRIDGE_RPC_HOST once its DNS A record points to this server (Njalla)."
  else
    echo "No Caddy on this server: install it (sudo apt-get install -y caddy) and run this again,"
    echo "or leave it: the agents then fall back to $INC_PUBLIC_RPC."
  fi
}

# ---------------------------------------------------------------- Base RPC with an API key
base_rpc() {
  mkdir -p "$DIR"; chmod 700 "$DIR"
  local u
  read -rsp "Base mainnet RPC URL with your API key (not shown): " u; echo
  [[ $u =~ ^https:// ]] || die "must start with https://"
  [ "$(cast chain-id --rpc-url "$u" 2>/dev/null)" = "$BASE_DOMAIN" ] || die "that URL does not answer as Base mainnet ($BASE_DOMAIN)"
  local bn r chunk=""; bn=$(cast block-number --rpc-url "$u")
  # the largest log range this key allows (free plans allow 10 to 100 blocks); the relayer reads Base in chunks of that size
  for r in 1000 500 100 50 10; do
    if cast logs --rpc-url "$u" --from-block $((bn - r + 1)) --to-block "$bn" --address "$BASE_MAILBOX" >/dev/null 2>&1; then chunk=$r; break; fi
  done
  [ -n "$chunk" ] || die "that URL refuses even a 10-block log query: try another provider"
  ( umask 077; printf '%s\n' "$u" > "$BASE_RPC_FILE"; printf '%s\n' "$chunk" > "$DIR/base_chunk" )
  echo "saved (mode 600). Base answers at block $bn; log queries up to $chunk blocks, so the relayer reads Base $chunk blocks at a time."
}

# ---------------------------------------------------------------- keys and funding
keys() {
  mkdir -p "$KEYS"; chmod 700 "$DIR" "$KEYS"
  local k
  for k in deployer relayer guardian; do
    [ -f "$KEYS/$k.key" ] || ( umask 077; python3 -c "import secrets; print('0x'+secrets.token_hex(32))" > "$KEYS/$k.key" )
  done
  local d; d=$(addr deployer)
  echo "deployer  $d   (throwaway: pays for the deployment, owns nothing)"
  echo "relayer   $(addr relayer)"
  echo "guardian  $(addr guardian)   (can only pause)"
  echo "owner     $OWNER   (kept off this server)"
  echo
  echo "Fund the DEPLOYER only; 'fund' passes ICT and ETH on to the others:"
  echo "  1) 30 ICT on Incentium mainnet, from Talisman/SubWallet/Nova, to the deployer's 5… address:"
  echo "       $(deposit_address "$d")"
  echo "  2) 0.007 ETH on Base mainnet, from MetaMask (network: Base), to the deployer's 0x address:"
  echo "       $d"
  echo "Leftovers stay on the deployer key; 'balances' shows them."
}

balances() {
  local k a
  for k in deployer relayer guardian; do
    [ -f "$KEYS/$k.key" ] || continue
    a=$(addr "$k")
    printf '%-9s %s  Incentium %12s ICT   Base %.6f ETH\n' "$k" "$a" \
      "$(cast balance --rpc-url "$(inc_rpc)" --ether "$a")" "$(cast balance --rpc-url "$BASE_RPC" --ether "$a")"
  done
  if [ -f "$STATE" ]; then . "$STATE"; fi
  for k in 1 2 3; do
    eval "a=\${VAL$k:-}"
    [ -n "$a" ] && printf 'val%s      %s  Incentium %12s ICT\n' "$k" "$a" "$(cast balance --rpc-url "$(inc_rpc)" --ether "$a")"
  done
  return 0
}

need() {   # need <key> <ICT on Incentium> <ETH on Base>
  local a; a=$(addr "$1")
  ensure_ok "$(cast balance --rpc-url "$(inc_rpc)" "$a")" "$(wei "$2")" || die "$1 $a has under $2 ICT on Incentium (see 'keys')"
  ensure_ok "$(cast balance --rpc-url "$BASE_RPC" "$a")" "$(wei "$3")" || die "$1 $a has under $3 ETH on Base (see 'keys')"
}

validators() {
  local v
  for v in "$@"; do [[ ${v,,} =~ ^0x[0-9a-f]{40}$ ]] || die "not a 0x address: $v"; done
  [ $# -eq 3 ] || die "give exactly three validator addresses (server A, 156.67.101.75, server C)"
  [ "${1,,}" != "${2,,}" ] && [ "${1,,}" != "${3,,}" ] && [ "${2,,}" != "${3,,}" ] || die "the three addresses must differ"
  setstate VAL1 "$1"; setstate VAL2 "$2"; setstate VAL3 "$3"
  echo "validators recorded: $1 $2 $3"
}

fund() {   # safe to run again: only tops up what is still missing
  load_state
  [ -n "${VAL1:-}" ] || die "run 'validators A B C' first"
  local R; R=$(inc_rpc)
  local DK; DK=$(key deployer)
  topup() {   # topup <rpc> <address> <amount> <label>
    local have; have=$(cast balance --rpc-url "$1" "$2")
    if ensure_ok "$have" "$(wei "$3")"; then echo "ok    $4 already has $3"; return; fi
    cast send --async --rpc-url "$1" --private-key "$DK" "$2" --value "$(wei "$3")" >/dev/null
    echo "sent  $3 -> $4"
  }
  local v
  for v in "$VAL1" "$VAL2" "$VAL3"; do topup "$R" "$v" 1 "validator $v (ICT)"; done
  topup "$R" "$(addr relayer)" 5 "relayer (ICT)"
  topup "$R" "$(addr guardian)" 1 "guardian (ICT)"
  topup "$BASE_RPC" "$(addr relayer)" 0.002 "relayer (ETH on Base)"
  topup "$BASE_RPC" "$(addr guardian)" 0.0005 "guardian (ETH on Base)"
  sleep 15
  balances
}

# ---------------------------------------------------------------- Hyperlane core on Incentium
core() {
  [ ! -f "$REG" ] || die "core already deployed ($REG). Remove it only if you know the old core is unused."
  [ -f "$DIR/bridge-rpc.ok" ] || die "run 'archive-rpc' first, so the bridge's eth-rpc has every log from the core's first block"
  need deployer 20 0
  mkdir -p "$HOME/.hyperlane/chains/$INC" "$DIR/configs"
  cat > "$HOME/.hyperlane/chains/$INC/metadata.yaml" <<EOF
chainId: $INC_DOMAIN
domainId: $INC_DOMAIN
name: $INC
displayName: Incentium
protocol: ethereum
rpcUrls:
  - http: $INC_PUBLIC_RPC
nativeToken:
  name: Incentium
  symbol: ICT
  decimals: 18
blocks:
  confirmations: 1
  estimateBlockTime: 6
  reorgPeriod: 2
isTestnet: false
EOF
  cat > "$DIR/configs/core-config.yaml" <<EOF
# Hyperlane core on Incentium mainnet. Our routers set their own security module; this default
# applies only to other apps. Messages leave through the merkle tree hook (no gas payment hook).
owner: "$OWNER"
defaultIsm:
  type: messageIdMultisigIsm
  validators: $BASE_VALIDATORS
  threshold: $BASE_THRESHOLD
defaultHook:
  type: merkleTreeHook
requiredHook:
  type: protocolFee
  owner: "$OWNER"
  beneficiary: "$OWNER"
  maxProtocolFee: "1000000000000000000"
  protocolFee: "0"
proxyAdmin:
  owner: "$OWNER"
EOF
  echo "deploying Hyperlane core on Incentium mainnet (owner $OWNER)…"
  HYP_KEY=$(key deployer) hyperlane core deploy --chain "$INC" --config "$DIR/configs/core-config.yaml" --yes
  [ -f "$REG" ] || die "core deploy wrote no $REG"
  cp "$REG" "$DIR/core-addresses.yaml"
  local mb; mb=$(regaddr mailbox)
  setstate INC_MAILBOX "$mb"
  setstate INC_MTH "$(regaddr merkleTreeHook)"
  setstate INC_VA "$(regaddr validatorAnnounce)"
  setstate INC_MAILBOX_BLOCK "$(cast call --rpc-url "$(inc_rpc)" "$mb" 'deployedBlock()(uint256)' | first)"
  echo "core deployed:"; grep -E 'mailbox|merkleTreeHook|validatorAnnounce' "$REG"
  echo "mailbox owner: $(cast call --rpc-url "$(inc_rpc)" "$mb" 'owner()(address)')   (must be $OWNER)"
  echo "next: bash $0 agent-config"
}

# ---------------------------------------------------------------- agent config (validators + relayer)
agent_config() {
  load_state
  [ -n "${INC_MAILBOX:-}" ] || die "run 'core' first"
  local from=$(( INC_MAILBOX_BLOCK > 2000 ? INC_MAILBOX_BLOCK - 2000 : 0 ))
  local base_from=${BASE_FROM:-$(cast block-number --rpc-url "$BASE_PUBLIC_RPC")}
  setstate BASE_FROM "$base_from"
  local rpcs="[{\"http\":\"https://$BRIDGE_RPC_HOST\"},{\"http\":\"$INC_PUBLIC_RPC\"}]"
  curl -fsS -m 10 -o /dev/null -H 'content-type: application/json' -d '{"jsonrpc":"2.0","id":1,"method":"eth_chainId","params":[]}' "https://$BRIDGE_RPC_HOST" 2>/dev/null \
    || { echo "note: https://$BRIDGE_RPC_HOST does not answer yet; agents use $INC_PUBLIC_RPC until it does"; rpcs="[{\"http\":\"$INC_PUBLIC_RPC\"}]"; }
  python3 - "$DIR/agent-config.json" <<EOF
import json, sys
cfg = {"chains": {
 "$INC": {"name": "$INC", "domainId": $INC_DOMAIN, "chainId": $INC_DOMAIN, "protocol": "ethereum",
   "rpcUrls": $rpcs,
   "blocks": {"confirmations": 1, "estimateBlockTime": 6, "reorgPeriod": 2},
   "nativeToken": {"name": "Incentium", "symbol": "ICT", "decimals": 18},
   "mailbox": "$INC_MAILBOX", "merkleTreeHook": "$INC_MTH", "validatorAnnounce": "$INC_VA",
   "interchainGasPaymaster": "$ZERO", "index": {"from": $from, "chunk": 1000}},
 "$BASE": {"name": "$BASE", "domainId": $BASE_DOMAIN, "chainId": $BASE_DOMAIN, "protocol": "ethereum",
   "rpcUrls": [{"http": "$BASE_PUBLIC_RPC"}],
   "blocks": {"confirmations": 3, "estimateBlockTime": 2, "reorgPeriod": 10},
   "nativeToken": {"name": "Ether", "symbol": "ETH", "decimals": 18},
   "mailbox": "$BASE_MAILBOX", "merkleTreeHook": "$BASE_MTH", "validatorAnnounce": "$BASE_VA",
   "interchainGasPaymaster": "$BASE_IGP", "index": {"from": $base_from, "chunk": 1000}}}}
json.dump(cfg, open(sys.argv[1], "w"), indent=1)
EOF
  echo "wrote $DIR/agent-config.json"
  echo "publish it as https://ict-swap.com/bridge/agent-config.json (validator-setup.sh downloads it from there),"
  echo "then start validators 1-3: bash validator-setup.sh init / s3 / start (see the checklist)."
}

announced() {
  load_state
  [ -n "${VAL1:-}" ] || die "run 'validators A B C' first"
  cast call --rpc-url "$(inc_rpc)" "$INC_VA" "getAnnouncedStorageLocations(address[])(string[][])" "[$VAL1,$VAL2,$VAL3]"
}

# ---------------------------------------------------------------- the warp route
deploy() {
  load_state
  [ -n "${INC_MAILBOX:-}" ] || die "run 'core' first"
  [ -n "${VAL1:-}" ] || die "run 'validators A B C' first"
  [ -z "${INC_ROUTER:-}" ] || die "route already deployed: $INC_ROUTER <-> $BASE_ROUTER"
  local locs; locs=$(announced)
  python3 - "$locs" <<'P' || die "not all three validators have announced yet (run 'announced' and check each validator's logs)"
import sys
s = sys.argv[1]
sys.exit(0 if s.count("s3://") + s.count("gs://") >= 3 else 1)
P
  need deployer 4 0.002
  local cap; cap=$(cap_wei)   # never in bash arithmetic: 64-bit, overflows above 9.2 ICT
  local guardian; guardian=$(addr guardian)
  local d="$HOME/.hyperlane/deployments/warp_routes/ICT"
  mkdir -p "$d"
  cat > "$d/$ROUTE_NAME-deploy.yaml" <<EOF
# ICT bridge mainnet (Beta). All three modules must accept (threshold 3).
# Incentium side releases ICT: Hyperlane's Base validators (3 of 5) + daily cap + pause.
# Base side mints ICT: our three Incentium validators (2 of 3) + daily cap + pause.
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
  # Leave through Base's merkle tree hook only: Hyperlane's default hook on Base also charges an
  # interchain gas payment, which has no price for Incentium. Our relayer delivers without payment.
  hook: "$BASE_MTH"
  interchainSecurityModule:
    type: staticAggregationIsm
    threshold: 3
    modules:
      - type: messageIdMultisigIsm
        validators: ["$VAL1", "$VAL2", "$VAL3"]
        threshold: 2
      - type: rateLimitedIsm
        maxCapacity: "$cap"
        owner: "$OWNER"
      - type: pausableIsm
        owner: "$guardian"
        paused: false
EOF
  [ -s "$BASE_RPC_FILE" ] || die "set a Base RPC with an API key first: bash $0 base-rpc"
  hl_base_override
  echo "deploying warp route $ROUTE (cap $CAP_ICT ICT/24 h, owner $OWNER, guardian $guardian)…"
  HYP_KEY=$(key deployer) hyperlane warp deploy -w "$ROUTE" --yes
  local cfg="$d/$ROUTE_NAME-config.yaml"
  [ -f "$cfg" ] || die "deploy wrote no $cfg"
  local inc_router base_router
  read -r inc_router base_router < <(python3 - "$cfg" <<'PY'
import sys, re
s = open(sys.argv[1]).read()
out = {}
for blk in s.split('\n  - '):
    m = re.search(r'chainName:\s*(\S+)', blk)
    a = re.search(r'addressOrDenom:\s*"?(0x[0-9a-fA-F]{40})', blk)
    if m and a:
        out[m.group(1)] = a.group(1)
print(out.get("incentium", ""), out.get("base", ""))
PY
)
  [ -n "$inc_router" ] && [ -n "$base_router" ] || die "could not read router addresses from $cfg"
  setstate INC_ROUTER "$inc_router"; setstate BASE_ROUTER "$base_router"; setstate CAP "$cap"
  . "$STATE"
  read -r INC_RL INC_PA < <(modules "$(inc_rpc)" "$INC_ROUTER")
  read -r BASE_RL BASE_PA < <(modules "$BASE_RPC" "$BASE_ROUTER")
  setstate INC_RL "$INC_RL"; setstate INC_PA "$INC_PA"; setstate BASE_RL "$BASE_RL"; setstate BASE_PA "$BASE_PA"
  echo "deployed: Incentium router $inc_router, Base router (ICT on Base) $base_router"
  verify
}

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

verify() {   # read the deployed route back and compare with what was decided
  load_state
  local ok=1 R; R=$(inc_rpc)
  chk() { if [ "${2,,}" = "${3,,}" ]; then echo "  ok   $1: $2"; else echo "  FAIL $1: $2 (expected $3)"; ok=0; fi; }
  echo "checking the deployed route:"
  chk "Incentium router owner" "$(cast call --rpc-url "$R" "$INC_ROUTER" 'owner()(address)')" "$OWNER"
  chk "Base router owner" "$(cast call --rpc-url "$BASE_RPC" "$BASE_ROUTER" 'owner()(address)')" "$OWNER"
  chk "Incentium cap owner" "$(cast call --rpc-url "$R" "$INC_RL" 'owner()(address)')" "$OWNER"
  chk "Base cap owner" "$(cast call --rpc-url "$BASE_RPC" "$BASE_RL" 'owner()(address)')" "$OWNER"
  chk "Incentium pause owner" "$(cast call --rpc-url "$R" "$INC_PA" 'owner()(address)')" "$(addr guardian)"
  chk "Base pause owner" "$(cast call --rpc-url "$BASE_RPC" "$BASE_PA" 'owner()(address)')" "$(addr guardian)"
  chk "Incentium cap ($CAP_ICT ICT)" "$(cast call --rpc-url "$R" "$INC_RL" 'maxCapacity()(uint256)' | first)" "$(cap_wei)"
  chk "Base cap ($CAP_ICT ICT)" "$(cast call --rpc-url "$BASE_RPC" "$BASE_RL" 'maxCapacity()(uint256)' | first)" "$(cap_wei)"
  chk "Base router hook" "$(cast call --rpc-url "$BASE_RPC" "$BASE_ROUTER" 'hook()(address)')" "$BASE_MTH"
  chk "ICT on Base symbol" "$(cast call --rpc-url "$BASE_RPC" "$BASE_ROUTER" 'symbol()(string)' | tr -d '"')" "ICT"
  local ism vals
  ism=$(cast call --rpc-url "$BASE_RPC" "$BASE_ROUTER" "interchainSecurityModule()(address)")
  echo "  Base ISM modules and threshold: $(cast call --rpc-url "$BASE_RPC" "$ism" 'modulesAndThreshold(bytes)(address[],uint8)' 0x | tr '\n' ' ')"
  for m in $(cast call --rpc-url "$BASE_RPC" "$ism" "modulesAndThreshold(bytes)(address[],uint8)" 0x | head -1 | tr -d '[],'); do
    vals=$(cast call --rpc-url "$BASE_RPC" "$m" "validatorsAndThreshold(bytes)(address[],uint8)" 0x 2>/dev/null | tr '\n' ' ' || true)
    [ -n "$vals" ] && echo "  Base signers (must be our three, threshold 2): $vals"
  done
  [ $ok = 1 ] && echo "route matches the decided setup" || die "route does NOT match: do not open it, ask for a review"
}

# The Hyperlane CLI reads Base's RPCs from the public registry (free endpoints that fail under load).
# A local registry entry overrides them with our own Base RPC first. Mode 600: it holds the API key.
hl_base_override() {
  local f="$HOME/.hyperlane/chains/$BASE/metadata.yaml"
  mkdir -p "$(dirname "$f")"
  ( umask 077; cat > "$f" <<EOF
blockExplorers:
  - apiUrl: https://base.blockscout.com/api
    family: blockscout
    name: Base Mainnet explorer
    url: https://base.blockscout.com
blocks:
  confirmations: 3
  estimateBlockTime: 2
  reorgPeriod: 10
chainId: $BASE_DOMAIN
displayName: Base
domainId: $BASE_DOMAIN
name: $BASE
nativeToken:
  decimals: 18
  name: Ether
  symbol: ETH
protocol: ethereum
rpcUrls:
  - http: $BASE_RPC
  - http: $BASE_PUBLIC_RPC
technicalStack: opstack
EOF
  )
}

reset_route() {   # forget a route that holds nothing, so 'deploy' makes a new one
  load_state
  [ -n "${INC_ROUTER:-}" ] || die "no route recorded"
  local locked supply
  locked=$(cast balance --rpc-url "$(inc_rpc)" "$INC_ROUTER")
  supply=$(cast call --rpc-url "$BASE_RPC" "$BASE_ROUTER" 'totalSupply()(uint256)' | first)
  [ "$locked" = 0 ] && [ "$supply" = 0 ] || die "route $INC_ROUTER holds ICT (locked $locked, Base supply $supply): not resetting"
  local stamp; stamp=$(date +%Y%m%d-%H%M%S)
  echo "OLD_ROUTE_$stamp=$INC_ROUTER/$BASE_ROUTER" >> "$DIR/old-routes.txt"
  sed -i -E '/^(INC_ROUTER|BASE_ROUTER|CAP|INC_RL|INC_PA|BASE_RL|BASE_PA)=/d' "$STATE"
  local d="$HOME/.hyperlane/deployments/warp_routes/ICT"
  [ -d "$d" ] && mv "$d" "$d.old-$stamp"
  echo "route $INC_ROUTER <-> $BASE_ROUTER forgotten (empty, never used; listed in $DIR/old-routes.txt)."
  echo "next: bash $0 deploy"
}

# ---------------------------------------------------------------- relayer
relayer() {
  load_state
  [ -n "${INC_ROUTER:-}" ] || die "run 'deploy' first"
  [ -f "$DIR/agent-config.json" ] || die "run 'agent-config' first"
  local D; D=$(docker_cmd)
  mkdir -p "$DIR/db/relayer"
  [ -s "$BASE_RPC_FILE" ] || die "set a Base RPC with an API key first: bash $0 base-rpc"
  ( umask 077; printf 'HYP_DEFAULTSIGNER_KEY=%s\nHYP_METRICSPORT=9095\nHYP_CHAINS_BASE_CUSTOMRPCURLS=%s\nHYP_CHAINS_BASE_INDEX_CHUNK=%s\n' "$(key relayer)" "$(cat "$BASE_RPC_FILE")" "$(( $(cat "$DIR/base_chunk" 2>/dev/null || echo 1000) - 1 ))" > "$DIR/relayer.env" )   # the agent reads from..=from+chunk: chunk+1 blocks
  local wl
  wl=$(printf '[{"originDomain":%s,"senderAddress":"%s","destinationDomain":%s,"recipientAddress":"%s"},{"originDomain":%s,"senderAddress":"%s","destinationDomain":%s,"recipientAddress":"%s"}]' \
    "$INC_DOMAIN" "$INC_ROUTER" "$BASE_DOMAIN" "$BASE_ROUTER" "$BASE_DOMAIN" "$BASE_ROUTER" "$INC_DOMAIN" "$INC_ROUTER")
  $D pull -q "$IMG" >/dev/null
  $D rm -f hyp-relayer >/dev/null 2>&1 || true
  $D run -d --name hyp-relayer --restart unless-stopped --network host --user "$(id -u):$(id -g)" \
    --env-file "$DIR/relayer.env" -e CONFIG_FILES=/config/agent-config.json \
    -v "$DIR/agent-config.json:/config/agent-config.json:ro" -v "$DIR/db/relayer:/hyperlane_db" \
    "$IMG" ./relayer --db /hyperlane_db --relayChains "$INC,$BASE" \
    --allowLocalCheckpointSyncers false --gasPaymentEnforcement '[{"type":"none"}]' \
    --igpIndexingEnabled false --whitelist "$wl" >/dev/null
  sleep 20
  $D ps --filter name=hyp- --format '{{.Names}}  {{.Status}}'
}

# ---------------------------------------------------------------- guardian
guardian() {
  load_state
  [ -n "${INC_ROUTER:-}" ] || die "run 'deploy' first"
  local G; G=$(cd "$(dirname "$0")" && pwd)/bridge_guardian.py
  [ -f "$G" ] || die "bridge_guardian.py not found next to this script"
  conf() {
    python3 - "$DIR/guardian.json" "$1" <<EOF
import json, os, sys
c = {"incentium_rpc": "$(inc_rpc)", "base_rpc": "$BASE_RPC",
     "incentium_router": "$INC_ROUTER", "base_router": "$BASE_ROUTER",
     "incentium_pausable": "$INC_PA", "base_pausable": "$BASE_PA",
     "incentium_ratelimit": "$INC_RL", "base_ratelimit": "$BASE_RL",
     "key_file": "$KEYS/guardian.key", "interval": 30, "tolerance_wei": sys.argv[2],
     "state_file": "$DIR/guardian-state.json"}
if os.path.exists("$DIR/mail.json"):
    c["mail"] = json.load(open("$DIR/mail.json"))
if os.path.exists("$DIR/healthcheck_url"):
    c["healthcheck_url"] = open("$DIR/healthcheck_url").read().strip()
json.dump(c, open(sys.argv[1], "w"), indent=1)
EOF
  }
  case "${1:-}" in
    mail)
      local H P U S F
      read -rp "SMTP server (e.g. smtp.example.com): " H
      read -rp "Security [starttls/ssl] (starttls): " S; S=${S:-starttls}
      read -rp "Port ($( [ "$S" = ssl ] && echo 465 || echo 587)): " P; P=${P:-$( [ "$S" = ssl ] && echo 465 || echo 587)}
      read -rp "User name (often the full address): " U
      read -rp "From address ($U): " F; F=${F:-$U}
      ( umask 077; read -rsp "Password (not shown): " PW; echo; printf '%s\n' "$PW" > "$DIR/smtp.pass" )
      python3 - "$DIR/mail.json" <<EOF
import json, sys
json.dump({"to": "$ALERT_TO", "from": "$F", "host": "$H", "port": $P, "user": "$U",
           "password_file": "$DIR/smtp.pass", "security": "$S"}, open(sys.argv[1], "w"), indent=1)
EOF
      chmod 600 "$DIR/mail.json"
      echo "saved. Optional dead-man's switch: paste a healthchecks.io ping URL (empty to skip):"
      read -r HC; [ -n "$HC" ] && echo "$HC" > "$DIR/healthcheck_url"
      echo "next: bash $0 guardian mail-test"
      ;;
    mail-test)
      conf 0; python3 "$G" --config "$DIR/guardian.json" --mail-test
      echo "a test e-mail went to $ALERT_TO (check spam too)"
      ;;
    test)
      conf 0
      echo "normal check (must say ok):"
      python3 "$G" --config "$DIR/guardian.json" --once || die "normal check failed"
      ;;
    install)
      [ -f "$DIR/mail.json" ] || die "run 'guardian mail' first"
      conf 0
      python3 "$G" --config "$DIR/guardian.json" --once || die "the guardian's first check is not ok: do not install, look first"
      sudo tee /etc/systemd/system/bridge-guardian.service >/dev/null <<EOF
[Unit]
Description=ICT bridge guardian (mainnet)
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
      sudo systemctl enable --now bridge-guardian
      sleep 5; journalctl -u bridge-guardian -n 5 --no-pager
      ;;
    *) die "guardian mail | mail-test | test | install" ;;
  esac
}

# ---------------------------------------------------------------- test with the deployer's own ICT
send() {   # $1 origin  $2 destination  $3 ICT
  hl_base_override
  HYP_KEY=$(key deployer) hyperlane warp send -w "$ROUTE" --origin "$1" --destination "$2" --amount "$(wei "$3")" --quick --yes
}
base_bal() { cast call --rpc-url "$BASE_RPC" "$BASE_ROUTER" 'balanceOf(address)(uint256)' "$(addr deployer)" | first; }
wait_until() {   # $1 python condition using b (current)  $2 seconds  $3 command printing current
  local t=0 b
  while [ $t -lt "$2" ]; do
    b=$($3)
    python3 -c "import sys; b=int('$b'); sys.exit(0 if ($1) else 1)" && { echo "   arrived after ${t}s"; return 0; }
    sleep 10; t=$((t+10))
  done
  return 1
}
inc_bal() { cast balance --rpc-url "$(inc_rpc)" "$(addr deployer)"; }
test_route() {
  load_state
  need deployer 2.5 0.0003
  local start; start=$(base_bal)
  echo "1) 1 ICT Incentium -> Base (2 of our 3 validators must sign)"
  send "$INC" "$BASE" 1
  wait_until "b >= $start + 10**18" 600 base_bal || die "not delivered in 10 min: bash $0 logs; check the validators"
  echo "2) pause drill on Base: pause, send 0.1 ICT (must wait), unpause (must arrive)"
  cast send --rpc-url "$BASE_RPC" --private-key "$(key guardian)" "$BASE_PA" "pause()" >/dev/null
  send "$INC" "$BASE" 0.1
  if wait_until "b >= $start + 11*10**17" 90 base_bal; then die "delivered while paused: STOP, do not open"; fi
  echo "   held back while paused, as it should be"
  cast send --rpc-url "$BASE_RPC" --private-key "$(key guardian)" "$BASE_PA" "unpause()" >/dev/null
  wait_until "b >= $start + 11*10**17" 600 base_bal || die "not delivered after unpause"
  echo "3) 1.1 ICT Base -> Incentium (Hyperlane's Base validators, 3 of 5)"
  local before; before=$(inc_bal)
  send "$BASE" "$INC" 1.1
  wait_until "b > $before + 10**18" 1200 inc_bal || die "not back on Incentium in 20 min: bash $0 logs"
  echo "round trip ok"
  status
}

status() {
  load_state
  local R; R=$(inc_rpc)
  echo "route               $ROUTE   ($INC_ROUTER <-> $BASE_ROUTER)"
  if [ -n "${INC_ROUTER:-}" ]; then
    echo "locked on Incentium $(fmt "$(cast balance --rpc-url "$R" "$INC_ROUTER")") ICT"
    echo "ICT on Base         $(fmt "$(cast call --rpc-url "$BASE_RPC" "$BASE_ROUTER" 'totalSupply()(uint256)' | first)") ICT"
    echo "cap left -> Base    $(fmt "$(cast call --rpc-url "$BASE_RPC" "$BASE_RL" 'calculateCurrentLevel()(uint256)' | first)") of $(fmt "$CAP") ICT"
    echo "cap left -> Inc.    $(fmt "$(cast call --rpc-url "$R" "$INC_RL" 'calculateCurrentLevel()(uint256)' | first)") of $(fmt "$CAP") ICT"
    echo "paused Base / Inc.  $(cast call --rpc-url "$BASE_RPC" "$BASE_PA" 'paused()(bool)') / $(cast call --rpc-url "$R" "$INC_PA" 'paused()(bool)')"
    echo "messages sent from Incentium: $(cast call --rpc-url "$R" "$INC_MTH" 'count()(uint32)' | first)"
  fi
  local D; D=$(docker_cmd)
  $D ps -a --filter name=hyp- --format 'container           {{.Names}}  {{.Status}}' 2>/dev/null || true
  systemctl is-active --quiet bridge-guardian && echo "guardian            running" || echo "guardian            NOT running"
}

links() {
  load_state
  cat <<EOF
// paste into swap/web/links.js
  bridge: "https://bridge.ict-swap.com/",
  ictOnBase: "$BASE_ROUTER",
  capPerDay: "$(python3 -c "print(f'{$CAP_ICT:,}')")",
EOF
}

owner_commands() {
  load_state
  cat <<EOF
Run these on your own computer (Foundry installed), never on a server. --ledger signs with a Ledger;
use --interactive instead to paste a private key at the prompt (it is not stored).

Change the daily cap (example 50,000 ICT; both sides):
  CAP=\$(python3 -c "print(50000*10**18//86400*86400)")
  cast send --ledger --rpc-url $BASE_RPC $BASE_RL "setRefillRate(uint256)" \$CAP
  cast send --ledger --rpc-url $INC_PUBLIC_RPC $INC_RL "setRefillRate(uint256)" \$CAP

Move ownership to a Safe (do both routers AND both cap modules; Base Safe and Incentium Safe differ):
  cast send --ledger --rpc-url $BASE_RPC $BASE_ROUTER "transferOwnership(address)" <BASE_SAFE>
  cast send --ledger --rpc-url $BASE_RPC $BASE_RL "transferOwnership(address)" <BASE_SAFE>
  cast send --ledger --rpc-url $INC_PUBLIC_RPC $INC_ROUTER "transferOwnership(address)" <INCENTIUM_SAFE>
  cast send --ledger --rpc-url $INC_PUBLIC_RPC $INC_RL "transferOwnership(address)" <INCENTIUM_SAFE>
  (also the proxy admins and the Incentium core; 'hyperlane warp read -w $ROUTE' lists them)

Unpause after the guardian paused (only once the cause is known), with the guardian key on server C:
  bash $0 unpause
EOF
}

unpause() {
  load_state
  cast send --rpc-url "$BASE_RPC" --private-key "$(key guardian)" "$BASE_PA" "unpause()" >/dev/null
  cast send --rpc-url "$(inc_rpc)" --private-key "$(key guardian)" "$INC_PA" "unpause()" >/dev/null
  status
}

logs() { $(docker_cmd) logs --tail 40 "${1:-hyp-relayer}" 2>&1; }

case "${1:-}" in
  setup) setup ;;
  archive-rpc) archive_rpc "${2:-}" ;;
  keys) keys ;;
  balances) balances ;;
  base-rpc) base_rpc ;;
  core) core ;;
  agent-config) agent_config ;;
  validators) shift; validators "$@" ;;
  fund) fund ;;
  announced) announced ;;
  deploy) deploy ;;
  verify) verify ;;
  reset-route) reset_route ;;
  relayer) relayer ;;
  guardian) guardian "${2:-}" ;;
  test) test_route ;;
  status) status ;;
  links) links ;;
  owner-commands) owner_commands ;;
  unpause) unpause ;;
  deposit-address) deposit_address "${2:?0x address}" ;;
  logs) logs "${2:-}" ;;
  *) sed -n '2,36p' "$0" ;;
esac
