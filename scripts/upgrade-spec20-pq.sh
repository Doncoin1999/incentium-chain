#!/usr/bin/env bash
# Runtime 20: post-quantum accounts (docs/PQ-ACCOUNTS.md). TESTNET FIRST.
#
#   On the TESTNET SERVER (has Rust, Node and the code), inside tmux:
#     NET=testnet bash upgrade-spec20-pq.sh build      tests, then the wasm and the wallet tool (30-60 min)
#     NET=testnet bash upgrade-spec20-pq.sh rehearse   Chopsticks fork of the testnet with the new wasm:
#                                                      ordinary, Talisman-style and substrate-interface
#                                                      transfers still work, post-quantum transfers work
#                                                      (ML-DSA-65, Falcon-512), and //Dave locks his
#                                                      account: ordinary signature refused, PQ key works
#     NET=testnet bash upgrade-spec20-pq.sh upgrade    sudo set_code on the testnet (asks before sending)
#     NET=testnet bash upgrade-spec20-pq.sh enable     sudo pqAccounts.setEnabled(true) on the testnet
#     NET=testnet bash upgrade-spec20-pq.sh smoke      a real post-quantum transfer on the testnet
#
#   Weights (phase B), before mainnet is switched on:
#     bash upgrade-spec20-pq.sh bench-build            testnet server: runtime with benchmarks (pq-mainnet)
#     copy ~/incentium-runtime-bench-pq.wasm and this script to SERVER A, there:
#     bash upgrade-spec20-pq.sh bench                  measure pallet_pq_accounts, print the weights
#
#   Mainnet, only after the testnet has run cleanly (on the testnet server, then server A):
#     bash upgrade-spec20-pq.sh build | rehearse       as above, against a fork of mainnet
#     copy ~/incentium-runtime-spec20-mainnet.wasm, ~/upgrade_runtime_wasm.py, ~/pq_switch.py and this
#     script to SERVER A, there:
#     bash upgrade-spec20-pq.sh upgrade                the switch stays OFF
#     switching on: a root-track referendum (or sudo while it exists): python3 pq_switch.py ... on
#
# Sources: branch pq-testnet (testnet, = testnet-spec18 + PQ) or pq-mainnet (mainnet, = mainnet
# runtime 19 + PQ), from a bundle file if there is one, otherwise from $REMOTE.
set -euo pipefail
NET=${NET:-mainnet}
SPEC=20
if [ "$NET" = testnet ]; then
  BR=pq-testnet
  SRC=$HOME/incentium-build/pq-testnet
  WASM_OUT=${WASM_OUT:-$HOME/incentium-runtime-spec20-testnet.wasm}
  LIVE=${LIVE:-ws://127.0.0.1:9960}                 # the chain the rehearsal forks
  UP_URL=ws://127.0.0.1:9960; UP_KEY=$HOME/incentium-testnet/secrets/operator.json
else
  BR=pq-mainnet
  SRC=$HOME/incentium-build/pq-mainnet
  WASM_OUT=${WASM_OUT:-$HOME/incentium-runtime-spec20-mainnet.wasm}
  LIVE=${LIVE:-wss://rpc.incentium.org}
  UP_URL=ws://127.0.0.1:9946; UP_KEY=$HOME/incentium-mainnet/secrets/operator.json
fi
BUNDLE=${BUNDLE:-$HOME/incentium-$BR.bundle}
REMOTE=${REMOTE:-https://github.com/Doncoin1999/incentium-chain.git}
REPO=${REPO:-$HOME/incentium-chain}
export CARGO_TARGET_DIR=$HOME/incentium-build/target-mainnet   # shared: most crates are already built there
WALLET_BIN=$HOME/bin/incentium-pq-wallet
CHECK=$HOME/spec20-check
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
  echo "--- 1/3 tests: post-quantum crypto (NIST + Falcon vectors), pallet, runtime, wallet tool"
  ( cd "$SRC" && SKIP_WASM_BUILD=1 nice -n 19 cargo test --locked -j 2 -p incentium-pq-crypto --features signing \
      && SKIP_WASM_BUILD=1 nice -n 19 cargo test --locked -j 2 -p pallet-pq-accounts \
      && SKIP_WASM_BUILD=1 nice -n 19 cargo test --locked -j 2 -p incentium-runtime pq_tests \
      && SKIP_WASM_BUILD=1 nice -n 19 cargo test --locked -j 2 -p incentium-pq-wallet ) || die "tests failed: do not upgrade"
  echo "--- 2/3 runtime wasm (--features metadata-hash)"
  export WASM_BUILD_WORKSPACE_HINT="$SRC"
  rm -rf "$CARGO_TARGET_DIR/release/wbuild/incentium-runtime"
  ( cd "$SRC" && nice -n 19 cargo build --release --locked -j 2 -p incentium-runtime --features metadata-hash )
  local lock=$CARGO_TARGET_DIR/release/wbuild/incentium-runtime/Cargo.lock
  grep -A1 'name = "alloy-trie"' "$lock" | grep -q '0.9.8' || die "the wasm build did not use the locked versions ($lock)"
  local w=$CARGO_TARGET_DIR/release/wbuild/incentium-runtime/incentium_runtime.compact.compressed.wasm
  [ -f "$w" ] || die "wasm not built (is wasm32v1-none installed?)"
  cp "$w" "$WASM_OUT"
  echo "--- 3/3 wallet tool"
  ( cd "$SRC" && nice -n 19 cargo build --release --locked -j 2 -p incentium-pq-wallet )
  mkdir -p "$HOME/bin"; cp "$CARGO_TARGET_DIR/release/incentium-pq-wallet" "$WALLET_BIN"
  cp "$SRC/scripts/upgrade_runtime_wasm.py" "$SRC/scripts/pq_switch.py" "$HOME/"
  echo "wasm:   $WASM_OUT  $(du -h "$WASM_OUT" | cut -f1)  sha256 $(sha256sum "$WASM_OUT" | cut -d' ' -f1)"
  echo "wallet: $WALLET_BIN ($("$WALLET_BIN" --version))"
  echo "next:   NET=$NET bash $0 rehearse"
}

# Start a Chopsticks fork of $LIVE with the new wasm; prints the port. $1 = port to ask for.
fork_start() {
  local log=$CHECK/chopsticks-$1.log pid port=""
  setsid bash -c 'cd "$1" && shift && exec npx -y @acala-network/chopsticks@latest "$@"' _ "$CHECK" \
    --endpoint "$LIVE" --port "$1" --build-block-mode Instant --wasm-override "$WASM_OUT" > "$log" 2>&1 &
  pid=$!; echo $pid > "$CHECK/fork.pid"
  for _ in $(seq 1 150); do
    port=$(grep -oE 'listening on http://[^ ]*:[0-9]+' "$log" 2>/dev/null | grep -oE '[0-9]+$' | head -1 || true)
    [ -n "$port" ] && break
    kill -0 $pid 2>/dev/null || break
    sleep 2
  done
  [ -n "$port" ] || { echo "the fork did not start; last lines of $log:" >&2; tail -20 "$log" >&2; return 5; }
  echo "$port"
}
fork_stop() { local pid; pid=$(cat "$CHECK/fork.pid" 2>/dev/null || true); [ -n "$pid" ] && { kill -- -"$pid" 2>/dev/null || true; sleep 2; kill -9 -- -"$pid" 2>/dev/null || true; }; }

rehearse() {
  [ -f "$WASM_OUT" ] || die "no $WASM_OUT: run build first"
  [ -x "$WALLET_BIN" ] || die "no $WALLET_BIN: run build first"
  mkdir -p "$CHECK"
  cp "$SRC/scripts/metadata_hash_check.mjs" "$CHECK/" 2>/dev/null || die "missing scripts/metadata_hash_check.mjs in $SRC"
  cat > "$CHECK/pq_fund.mjs" <<'MJS'
// Chopsticks fork only: switch post-quantum transactions on and give <address> 10 ICT.
import { ApiPromise, WsProvider } from "@polkadot/api";
const [url, address] = process.argv.slice(2);
const provider = new WsProvider(url);
const api = await ApiPromise.create({ provider, noInitWarn: true });
await provider.send("dev_setStorage", [{
  PqAccounts: { Enabled: true },
  System: { Account: [[[address], { providers: 1, data: { free: "10000000000" } }]] },
}]);
console.log(`pqAccounts.enabled = ${(await api.query.pqAccounts.enabled()).toString()}, ${address} funded`);
await api.disconnect();
MJS
  cat > "$CHECK/pq_lock.mjs" <<'MJS'
// Chopsticks fork only: //Dave sends the lock call <hex> with his ordinary sr25519 key (as from
// Talisman); then an ordinary transfer from Dave must be REFUSED. Exit 0 = both as expected.
import { ApiPromise, WsProvider } from "@polkadot/api";
import { Keyring } from "@polkadot/keyring";
import { cryptoWaitReady } from "@polkadot/util-crypto";
const [url, hex] = process.argv.slice(2);
await cryptoWaitReady();
const api = await ApiPromise.create({ provider: new WsProvider(url), noInitWarn: true });
const dave = new Keyring({ type: "sr25519", ss58Format: 42 }).addFromUri("//Dave");
const bob = "5FHneW46xGXgs5mUiveU4sbTyGBzmstUspZC92UhjJM694ty";
function send(tx) {
  return new Promise((resolve, reject) => {
    const t = setTimeout(() => reject(new Error("no block within 60 s")), 60000);
    tx.signAndSend(dave, ({ status, dispatchError }) => {
      if (dispatchError) { clearTimeout(t); reject(new Error("dispatch error " + dispatchError.toString())); }
      if (status.isInBlock || status.isFinalized) { clearTimeout(t); resolve(); }
    }).catch((e) => { clearTimeout(t); reject(e); });
  });
}
let ok = true;
try { await send(api.tx(api.createType("Call", hex))); console.log("  lock from Dave (ordinary key): ACCEPTED"); }
catch (e) { console.log(`  lock from Dave: REJECTED (${e.message.split("\n")[0]})`); ok = false; }
console.log(`  pqAccounts.lockedTo(Dave): ${(await api.query.pqAccounts.lockedTo(dave.address)).isSome ? "set" : "NOT SET"}`);
try { await send(api.tx.balances.transferKeepAlive(bob, 1_000_000_000n)); console.log("  ordinary transfer from locked Dave: ACCEPTED (WRONG)"); ok = false; }
catch (e) { console.log(`  ordinary transfer from locked Dave: refused, as it should be (${e.message.split("\n")[0].slice(0, 80)})`); }
await api.disconnect();
process.exit(ok ? 0 : 3);
MJS
  cat > "$CHECK/si_check.py" <<'PY'
# substrate-interface (used by every ops script) still signs ordinary transactions on runtime 20.
import sys
from substrateinterface import Keypair, SubstrateInterface
s = SubstrateInterface(url=sys.argv[1])
kp = Keypair.create_from_uri("//Ferdie")
s.rpc_request("dev_setStorage", [{"System": {"Account": [[[kp.ss58_address], {"providers": 1, "data": {"free": "1000000000000"}}]]}}])
call = s.compose_call("Balances", "transfer_keep_alive", {"dest": "5FHneW46xGXgs5mUiveU4sbTyGBzmstUspZC92UhjJM694ty", "value": 10**9})
r = s.submit_extrinsic(s.create_signed_extrinsic(call=call, keypair=kp), wait_for_inclusion=True)
print("  substrate-interface transfer:", "ACCEPTED" if r.is_success else f"REJECTED {r.error_message}")
sys.exit(0 if r.is_success else 3)
PY
  if [ ! -d "$CHECK/node_modules/@polkadot-api/merkleize-metadata" ]; then
    ( cd "$CHECK" && { [ -f package.json ] || echo '{"type":"module"}' > package.json; } && \
      npm i -s @polkadot/api @polkadot/keyring @polkadot/util @polkadot/util-crypto @polkadot-api/merkleize-metadata )
  fi
  pkill -f "chopsticks" 2>/dev/null || true
  local port ok=1
  echo "=== fork of $LIVE with runtime $SPEC ($WASM_OUT)"
  port=$(fork_start 8120) || die "fork failed"
  echo "   fork on ws://127.0.0.1:$port"
  echo "=== 1) ordinary transfers (scripts and Talisman/Ledger style) still work"
  ( cd "$CHECK" && timeout 300 node metadata_hash_check.mjs "ws://127.0.0.1:$port" "$SPEC" ) || ok=0
  for scheme in ml-dsa-65 falcon-512; do
    echo "=== 2) post-quantum transfer, $scheme"
    rm -f "$CHECK/pq-$scheme.json"
    "$WALLET_BIN" new --scheme "$scheme" --out "$CHECK/pq-$scheme.json" >/dev/null
    local addr; addr=$("$WALLET_BIN" address --wallet "$CHECK/pq-$scheme.json" 2>/dev/null)
    ( cd "$CHECK" && timeout 120 node pq_fund.mjs "ws://127.0.0.1:$port" "$addr" ) || ok=0
    if timeout 180 "$WALLET_BIN" transfer --wallet "$CHECK/pq-$scheme.json" --rpc "ws://127.0.0.1:$port" \
        --to 5FHneW46xGXgs5mUiveU4sbTyGBzmstUspZC92UhjJM694ty --amount 1; then
      "$WALLET_BIN" balance --wallet "$CHECK/pq-$scheme.json" --rpc "ws://127.0.0.1:$port" || true
    else ok=0; fi
  done
  echo "=== 3) ordinary scripts (substrate-interface) still work"
  timeout 180 "$PY" "$CHECK/si_check.py" "ws://127.0.0.1:$port" || ok=0
  echo "=== 4) lock an existing account (//Dave) to a post-quantum key, keep its address"
  local dave=5DAAnrj7VHTznn2AWBemMuyBwZWs6FNFjdyVXUeYum3PTXFy
  ( cd "$CHECK" && timeout 120 node pq_fund.mjs "ws://127.0.0.1:$port" "$dave" ) || ok=0
  local lockhex
  lockhex=$("$WALLET_BIN" lock-call --wallet "$CHECK/pq-ml-dsa-65.json" --account "$dave" --rpc "ws://127.0.0.1:$port" | grep -m1 '^0x' || true)
  [ -n "$lockhex" ] || { echo "   lock-call failed"; ok=0; }
  ( cd "$CHECK" && timeout 180 node pq_lock.mjs "ws://127.0.0.1:$port" "$lockhex" ) || ok=0
  if timeout 180 "$WALLET_BIN" transfer --wallet "$CHECK/pq-ml-dsa-65.json" --account "$dave" \
      --rpc "ws://127.0.0.1:$port" --to 5FHneW46xGXgs5mUiveU4sbTyGBzmstUspZC92UhjJM694ty --amount 1; then
    "$WALLET_BIN" balance --wallet "$CHECK/pq-ml-dsa-65.json" --account "$dave" --rpc "ws://127.0.0.1:$port" || true
  else ok=0; fi
  fork_stop
  if [ $ok = 1 ]; then
    echo; echo "REHEARSAL PASSED: next, $( [ "$NET" = testnet ] && echo "NET=testnet bash $0 upgrade" || echo "copy $WASM_OUT, ~/upgrade_runtime_wasm.py, ~/pq_switch.py and $0 to server A and run: bash $0 upgrade")"
  else
    echo; echo "REHEARSAL FAILED: do not upgrade; send this output to Claude"; exit 1
  fi
}

upgrade() {
  [ -f "$WASM_OUT" ] || die "missing $WASM_OUT"
  [ -f "$HOME/upgrade_runtime_wasm.py" ] || die "missing ~/upgrade_runtime_wasm.py (copy it from the testnet server)"
  echo "wasm sha256 $(sha256sum "$WASM_OUT" | cut -d' ' -f1): compare with the build output"
  "$PY" "$HOME/upgrade_runtime_wasm.py" --url "$UP_URL" --key-file "$UP_KEY" --wasm "$WASM_OUT"
  "$PY" "$HOME/pq_switch.py" --url "$UP_URL" status
}

enable() {
  [ "$NET" = testnet ] || die "on mainnet the switch is a governance decision: python3 ~/pq_switch.py --url $UP_URL --referendum on (or sudo while it exists)"
  "$PY" "$HOME/pq_switch.py" --url "$UP_URL" --key-file "$UP_KEY" on
}

smoke() {   # a real post-quantum transfer on the live chain $UP_URL (testnet)
  [ "$NET" = testnet ] || die "smoke is for the testnet"
  local w=$HOME/incentium-testnet/secrets/pq-smoke-ml-dsa-65.json
  [ -f "$w" ] || "$WALLET_BIN" new --scheme ml-dsa-65 --out "$w"
  local addr; addr=$("$WALLET_BIN" address --wallet "$w" 2>/dev/null)
  echo "smoke wallet $addr. Send it 2 test ICT (faucet or Talisman), then press Enter."; read -r _
  "$WALLET_BIN" balance --wallet "$w" --rpc "$UP_URL"
  # 1 ICT to //Bob's address (any address will do on the testnet).
  "$WALLET_BIN" transfer --wallet "$w" --rpc "$UP_URL" --to 5FHneW46xGXgs5mUiveU4sbTyGBzmstUspZC92UhjJM694ty \
    --amount 1 || die "transfer failed"
  "$WALLET_BIN" balance --wallet "$w" --rpc "$UP_URL"
}

# --- weights for pallet_pq_accounts (phase B) -------------------------------------------------
BENCH_WASM=${BENCH_WASM:-$HOME/incentium-runtime-bench-pq.wasm}

bench_build() {   # on the testnet server: the runtime with benchmarks compiled in (branch pq-mainnet)
  [ -d "$REPO/.git" ] || die "no git checkout at $REPO (set REPO=...)"
  export PATH="$HOME/.cargo/bin:$PATH"
  command -v cargo >/dev/null || die "cargo not found"
  rustup target list --installed | grep -q wasm32v1-none || rustup target add wasm32v1-none
  rustup component list --installed | grep -q rust-src || rustup component add rust-src
  local br=pq-mainnet src=$HOME/incentium-build/pq-mainnet
  if [ -f "$HOME/incentium-$br.bundle" ]; then git -C "$REPO" fetch -q "$HOME/incentium-$br.bundle" "$br"; else git -C "$REPO" fetch -q "$REMOTE" "$br"; fi
  local c; c=$(git -C "$REPO" rev-parse FETCH_HEAD)
  if [ -d "$src" ]; then git -C "$src" checkout -q --detach "$c"; else mkdir -p "$(dirname "$src")"; git -C "$REPO" worktree add -q --detach "$src" "$c"; fi
  # A target directory of its own: the benchmark build must not mix with the upgrade wasm.
  export CARGO_TARGET_DIR=$HOME/incentium-build/target-bench
  # pallet-revive's own benchmark contracts need the Solidity compiler; only pallet_pq_accounts is
  # measured here, so build without them.
  export SKIP_PALLET_REVIVE_FIXTURES=1
  echo "building $br ${c:0:10} with --features runtime-benchmarks (30-60 min the first time)"
  ( cd "$src" && SKIP_WASM_BUILD=1 nice -n 19 cargo test --locked -j 2 -p pallet-pq-accounts --features runtime-benchmarks ) \
    || die "the pallet's benchmarks fail in its test runtime"
  export WASM_BUILD_WORKSPACE_HINT="$src"
  ( cd "$src" && nice -n 19 cargo build --release --locked -j 2 -p incentium-runtime --features runtime-benchmarks )
  local w=$CARGO_TARGET_DIR/release/wbuild/incentium-runtime/incentium_runtime.compact.compressed.wasm
  [ -f "$w" ] || die "benchmark wasm not built"
  cp "$w" "$BENCH_WASM"
  echo "benchmark wasm: $BENCH_WASM ($(du -h "$BENCH_WASM" | cut -f1)). NOT for upgrades."
  echo "next: copy it and this script to server A and run there: bash $(basename "$0") bench"
}

bench() {   # on server A (mainnet hardware), when it is otherwise quiet: measure and print the weights
  [ -s "$BENCH_WASM" ] || die "missing $BENCH_WASM: run bench-build on the testnet server and copy it here"
  local b=$HOME/benchmark tool=$HOME/benchmark/frame-omni-bencher out=$HOME/benchmark/weights/pallet_pq_accounts.rs
  mkdir -p "$b/weights"
  if [ ! -x "$tool" ]; then
    for url in https://github.com/paritytech/polkadot-sdk/releases/download/polkadot-stable2610/frame-omni-bencher \
               https://github.com/paritytech/polkadot-sdk/releases/latest/download/frame-omni-bencher; do
      echo "downloading frame-omni-bencher from $url"
      if curl -fsSL -o "$tool" "$url"; then chmod +x "$tool"; break; fi
    done
  fi
  [ -x "$tool" ] || die "could not download frame-omni-bencher"
  "$tool" --version
  echo "measuring pallet_pq_accounts (5-15 min)"
  "$tool" v1 benchmark pallet --runtime "$BENCH_WASM" --pallet pallet_pq_accounts --extrinsic "*" \
    --steps 50 --repeat 20 --output "$out"
  echo; echo "=== weights measured on $(hostname), $(nproc) cores, $(grep -m1 'model name' /proc/cpuinfo | cut -d: -f2)"
  # One line per function: base time, time per byte (n), reads/writes. Send this block to Claude.
  awk '/fn [a-z0-9_]+\(/ { match($0, /fn [a-z0-9_]+/); f=substr($0, RSTART+3, RLENGTH-3) }
       /Weight::from_parts\(/ && !/saturating_mul/ && f { match($0, /from_parts\([0-9_]+/); printf "%-22s base %s ps\n", f, substr($0, RSTART+11, RLENGTH-11) }
       /saturating_mul\(n/ && f { match($0, /from_parts\([0-9_]+/); printf "%-22s per byte %s ps\n", f, substr($0, RSTART+11, RLENGTH-11) }
       /reads\(|writes\(/ && f { gsub(/^[ \t.]+/, ""); printf "%-22s %s\n", f, $0 }' "$out"
  echo; echo "full file: $out"
}

case "${1:-}" in build) build ;; rehearse) rehearse ;; upgrade) upgrade ;; enable) enable ;; smoke) smoke ;;
  bench-build) bench_build ;; bench) bench ;; *) sed -n '2,28p' "$0" ;; esac
