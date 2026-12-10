#!/usr/bin/env bash
# Runtime 22: no miner bans; every existing ban lifted (decided 10 Dec 2026). TESTNET FIRST.
#
#   On the TESTNET SERVER (has Rust, Node and the code), inside tmux:
#     NET=testnet bash upgrade-spec22-noban.sh build      tests, then the wasm (30-60 min)
#     NET=testnet bash upgrade-spec22-noban.sh rehearse   Chopsticks fork of the testnet with the new
#                                                         wasm: spec 22, no bans left, ordinary and
#                                                         Talisman-style transfers still work
#     NET=testnet bash upgrade-spec22-noban.sh upgrade    sudo set_code on the testnet (asks first)
#     NET=testnet bash upgrade-spec22-noban.sh status     spec version and banned hotkeys
#
#   Mainnet, only after the testnet has run cleanly (build and rehearse on the testnet server):
#     bash upgrade-spec22-noban.sh build
#     bash upgrade-spec22-noban.sh rehearse               against a fork of mainnet: UID 2 and UID 3
#                                                         must come out unbanned
#     copy ~/incentium-runtime-spec22-mainnet.wasm, ~/upgrade_runtime_wasm.py and this script to
#     SERVER A, there:
#     bash upgrade-spec22-noban.sh upgrade
#     bash upgrade-spec22-noban.sh status
#
# Sources: branch noban-testnet (= pq-testnet + this change) or noban-mainnet (= pq-mainnet + this
# change), from ~/incentium-noban.bundle if it is there, otherwise from $REMOTE.
set -euo pipefail
NET=${NET:-mainnet}
SPEC=22
if [ "$NET" = testnet ]; then
  BR=noban-testnet
  SRC=$HOME/incentium-build/noban-testnet
  WASM_OUT=${WASM_OUT:-$HOME/incentium-runtime-spec22-testnet.wasm}
  LIVE=${LIVE:-ws://127.0.0.1:9960}                 # the chain the rehearsal forks
  UP_URL=ws://127.0.0.1:9960; UP_KEY=$HOME/incentium-testnet/secrets/operator.json
else
  BR=noban-mainnet
  SRC=$HOME/incentium-build/noban-mainnet
  WASM_OUT=${WASM_OUT:-$HOME/incentium-runtime-spec22-mainnet.wasm}
  LIVE=${LIVE:-wss://rpc.incentium.org}
  UP_URL=ws://127.0.0.1:9946; UP_KEY=$HOME/incentium-mainnet/secrets/operator.json
fi
BUNDLE=${BUNDLE:-$HOME/incentium-noban.bundle}
REMOTE=${REMOTE:-https://git.incentium.org/incentium/incentium-chain.git}
REPO=${REPO:-$HOME/incentium-chain}
export CARGO_TARGET_DIR=$HOME/incentium-build/target-mainnet   # shared: most crates are already built there
CHECK=$HOME/spec22-check
die() { echo "error: $*" >&2; exit 1; }
PY=$HOME/incentium-venv/bin/python; [ -x "$PY" ] || PY=python3

build() {
  [ -d "$REPO/.git" ] || die "no git checkout at $REPO (set REPO=...)"
  export PATH="$HOME/.cargo/bin:$PATH"
  command -v cargo >/dev/null || die "cargo not found"
  rustup target list --installed | grep -q wasm32v1-none || rustup target add wasm32v1-none
  rustup component list --installed | grep -q rust-src || rustup component add rust-src
  if [ -f "$BUNDLE" ]; then git -C "$REPO" fetch -q "$BUNDLE" "$BR"; else git -C "$REPO" fetch -q "$REMOTE" "$BR"; fi
  local c; c=$(git -C "$REPO" rev-parse FETCH_HEAD)
  if [ -d "$SRC" ]; then git -C "$SRC" checkout -q --detach "$c"; else mkdir -p "$(dirname "$SRC")"; git -C "$REPO" worktree add -q --detach "$SRC" "$c"; fi
  grep -q "spec_version: $SPEC," "$SRC/runtime/src/lib.rs" || die "branch $BR does not have spec_version $SPEC"
  echo "building $BR ${c:0:10} (spec $SPEC); output in $CARGO_TARGET_DIR"
  echo "--- 1/2 tests: work-verify, consensus, the migration"
  ( cd "$SRC" && SKIP_WASM_BUILD=1 nice -n 19 cargo test --locked -j 2 -p pallet-work-verify \
      && SKIP_WASM_BUILD=1 nice -n 19 cargo test --locked -j 2 -p pallet-ict-consensus \
      && SKIP_WASM_BUILD=1 nice -n 19 cargo test --locked -j 2 -p incentium-runtime upgrade_lifts_every_miner_ban ) \
    || die "tests failed: do not upgrade"
  echo "--- 2/2 runtime wasm (--features metadata-hash)"
  export WASM_BUILD_WORKSPACE_HINT="$SRC"
  rm -rf "$CARGO_TARGET_DIR/release/wbuild/incentium-runtime"
  ( cd "$SRC" && nice -n 19 cargo build --release --locked -j 2 -p incentium-runtime --features metadata-hash )
  local w=$CARGO_TARGET_DIR/release/wbuild/incentium-runtime/incentium_runtime.compact.compressed.wasm
  [ -f "$w" ] || die "wasm not built (is wasm32v1-none installed?)"
  cp "$w" "$WASM_OUT"
  cp "$SRC/scripts/upgrade_runtime_wasm.py" "$HOME/"
  echo "wasm: $WASM_OUT  $(du -h "$WASM_OUT" | cut -f1)  sha256 $(sha256sum "$WASM_OUT" | cut -d' ' -f1)"
  echo "next: NET=$NET bash $0 rehearse"
}

write_status_py() {
  cat > "$1" <<'PY'
# Spec version, banned hotkeys and each SN0 miner's latest score epoch. Exit 3 if any ban is left.
import sys
from substrateinterface import SubstrateInterface
s = SubstrateInterface(url=sys.argv[1])
spec = s.get_block_runtime_version(s.get_chain_head())["specVersion"]
banned = [k.value for k, _ in s.query_map("WorkVerify", "Banned")]
print(f"  specVersion {spec}, banned hotkeys: {len(banned)}")
for b in banned:
    print(f"    banned: {b}")
for k, hk in s.query_map("Registry", "Neurons", [0]):
    sc = s.query("Registry", "NeuronScore", [0, k.value]).value
    print(f"    uid {k.value} {hk.value[:6]}..{hk.value[-4:]} last score epoch {sc[1] if sc else '-'}")
want = int(sys.argv[2]) if len(sys.argv) > 2 else None
sys.exit(3 if banned or (want and spec != want) else 0)
PY
}

rehearse() {
  [ -f "$WASM_OUT" ] || die "no $WASM_OUT: run build first"
  mkdir -p "$CHECK"
  cp "$SRC/scripts/metadata_hash_check.mjs" "$CHECK/" 2>/dev/null || die "missing scripts/metadata_hash_check.mjs in $SRC"
  write_status_py "$CHECK/status.py"
  if [ ! -d "$CHECK/node_modules/@polkadot-api/merkleize-metadata" ]; then
    ( cd "$CHECK" && { [ -f package.json ] || echo '{"type":"module"}' > package.json; } && \
      npm i -s @polkadot/api @polkadot/keyring @polkadot/util @polkadot/util-crypto @polkadot-api/merkleize-metadata )
  fi
  pkill -f "chopsticks" 2>/dev/null || true
  local log=$CHECK/chopsticks.log pid port="" ok=1
  echo "=== before: $LIVE"
  timeout 120 "$PY" "$CHECK/status.py" "$LIVE" || true
  echo "=== fork of $LIVE with runtime $SPEC ($WASM_OUT)"
  setsid bash -c 'cd "$1" && shift && exec npx -y @acala-network/chopsticks@latest "$@"' _ "$CHECK" \
    --endpoint "$LIVE" --port 8122 --build-block-mode Instant --wasm-override "$WASM_OUT" > "$log" 2>&1 &
  pid=$!
  for _ in $(seq 1 150); do
    port=$(grep -oE 'listening on http://[^ ]*:[0-9]+' "$log" 2>/dev/null | grep -oE '[0-9]+$' | head -1 || true)
    [ -n "$port" ] && break
    kill -0 $pid 2>/dev/null || break
    sleep 2
  done
  [ -n "$port" ] || { tail -20 "$log" >&2; die "the fork did not start"; }
  echo "=== 1) ordinary transfers (scripts and Talisman/Ledger style) still work; this also makes the"
  echo "       first block on the new runtime, which runs the migration"
  ( cd "$CHECK" && timeout 300 node metadata_hash_check.mjs "ws://127.0.0.1:$port" "$SPEC" ) || ok=0
  echo "=== 2) spec $SPEC and no banned hotkeys left"
  timeout 180 "$PY" "$CHECK/status.py" "ws://127.0.0.1:$port" "$SPEC" || ok=0
  kill -- -"$pid" 2>/dev/null || true; sleep 2; kill -9 -- -"$pid" 2>/dev/null || true
  if [ $ok = 1 ]; then
    echo; echo "REHEARSAL PASSED: next, $( [ "$NET" = testnet ] && echo "NET=testnet bash $0 upgrade" || echo "copy $WASM_OUT, ~/upgrade_runtime_wasm.py and $0 to server A and run: bash $0 upgrade")"
  else
    echo; echo "REHEARSAL FAILED: do not upgrade; send this output to Claude"; exit 1
  fi
}

upgrade() {
  [ -f "$WASM_OUT" ] || die "missing $WASM_OUT"
  [ -f "$HOME/upgrade_runtime_wasm.py" ] || die "missing ~/upgrade_runtime_wasm.py (copy it from the testnet server)"
  echo "wasm sha256 $(sha256sum "$WASM_OUT" | cut -d' ' -f1): compare with the build output"
  "$PY" "$HOME/upgrade_runtime_wasm.py" --url "$UP_URL" --key-file "$UP_KEY" --wasm "$WASM_OUT"
  status
}

status() {
  mkdir -p "$CHECK"; write_status_py "$CHECK/status.py"
  "$PY" "$CHECK/status.py" "$UP_URL" "$SPEC"
}

case "${1:-}" in build) build ;; rehearse) rehearse ;; upgrade) upgrade ;; status) status ;;
  *) sed -n '2,21p' "$0" ;; esac
