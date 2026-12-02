#!/usr/bin/env bash
# Mainnet runtime 19: the same code as 18, built WITH the metadata hash, so wallets that sign with
# CheckMetadataHash on (Talisman, Ledger) work again. Runtimes 17 and 18 were built without it.
#
#   On the TESTNET SERVER (has Rust, Node and the code):
#     bash upgrade-spec19.sh build      build the wasm from the bundle (30-60 min; run inside tmux)
#     bash upgrade-spec19.sh rehearse   fork mainnet with Chopsticks: today's runtime must REJECT a
#                                       Talisman-style transaction, the new wasm must ACCEPT it
#   Then copy ~/incentium-runtime-spec19-mainnet.wasm to SERVER A and there:
#     bash upgrade-spec19.sh upgrade    sudo set_code on mainnet (asks before sending)
#     bash upgrade-spec19.sh rehearse   (optional, from the testnet server, after the upgrade:
#                                       both forks now accept)
#   The testnet (runtime 17 -> 18), all on the testnet server, with ~/incentium-testnet-spec18.bundle:
#     NET=testnet bash upgrade-spec19.sh build | rehearse | upgrade
set -euo pipefail
# NET=testnet: the same fix for the testnet (runtime 17 -> 18, branch testnet-spec18), all on the testnet server.
NET=${NET:-mainnet}
if [ "$NET" = testnet ]; then
  BR=testnet-spec18; SPEC=18
  BUNDLE=${BUNDLE:-$HOME/incentium-testnet-spec18.bundle}
  SRC=$HOME/incentium-build/testnet18
  WASM_OUT=${WASM_OUT:-$HOME/incentium-runtime-spec18-testnet.wasm}
  MAINNET=${MAINNET:-ws://127.0.0.1:9960}        # the chain the rehearsal forks
  UP_URL=ws://127.0.0.1:9960; UP_KEY=$HOME/incentium-testnet/secrets/operator.json
else
  BR=mainnet-spec17-evm; SPEC=19
  BUNDLE=${BUNDLE:-$HOME/incentium-mainnet-spec17-evm.bundle}
  SRC=$HOME/incentium-build/spec19
  WASM_OUT=${WASM_OUT:-$HOME/incentium-runtime-spec19-mainnet.wasm}
  MAINNET=${MAINNET:-wss://rpc.incentium.org}
  UP_URL=ws://127.0.0.1:9946; UP_KEY=$HOME/incentium-mainnet/secrets/operator.json
fi
REPO=${REPO:-$HOME/incentium-chain}
export CARGO_TARGET_DIR=$HOME/incentium-build/target-mainnet   # shared: most crates are already built there
CHECK=$HOME/spec19-check
die() { echo "error: $*" >&2; exit 1; }

build() {
  [ -f "$BUNDLE" ] || die "missing $BUNDLE (copy the latest bundle here first)"
  [ -d "$REPO/.git" ] || die "no git checkout at $REPO (set REPO=...)"
  export PATH="$HOME/.cargo/bin:$PATH"
  command -v cargo >/dev/null || die "cargo not found"
  rustup target list --installed | grep -q wasm32v1-none || rustup target add wasm32v1-none
  rustup component list --installed | grep -q rust-src || rustup component add rust-src
  git -C "$REPO" fetch -q "$BUNDLE" "$BR"
  local c; c=$(git -C "$REPO" rev-parse FETCH_HEAD)
  if [ -d "$SRC" ]; then git -C "$SRC" checkout -q --detach "$c"; else mkdir -p "$(dirname "$SRC")"; git -C "$REPO" worktree add -q --detach "$SRC" "$c"; fi
  grep -q "spec_version: $SPEC," "$SRC/runtime/src/lib.rs" || die "the bundle does not have spec_version $SPEC"
  echo "building $BR ${c:0:10} (spec $SPEC) with --features metadata-hash; output in $CARGO_TARGET_DIR"
  # The wasm is built in a separate cargo project under wbuild/. It must use the workspace's
  # Cargo.lock: point it at the source and start that project afresh, or it resolves the newest
  # crates (an unlocked alloy-trie breaks pallet-revive 0.22).
  export WASM_BUILD_WORKSPACE_HINT="$SRC"
  rm -rf "$CARGO_TARGET_DIR/release/wbuild/incentium-runtime"
  ( cd "$SRC" && nice -n 19 cargo build --release --locked -j 2 -p incentium-runtime --features metadata-hash )
  local lock=$CARGO_TARGET_DIR/release/wbuild/incentium-runtime/Cargo.lock
  grep -A1 'name = "alloy-trie"' "$lock" | grep -q '0.9.8' || die "the wasm build did not use the locked versions ($lock)"
  local w=$CARGO_TARGET_DIR/release/wbuild/incentium-runtime/incentium_runtime.compact.compressed.wasm
  [ -f "$w" ] || die "wasm not built (is wasm32v1-none installed?)"
  cp "$w" "$WASM_OUT"
  echo "wasm: $WASM_OUT  $(du -h "$WASM_OUT" | cut -f1)  sha256 $(sha256sum "$WASM_OUT" | cut -d' ' -f1)"
  cp "$SRC/scripts/upgrade_runtime_wasm.py" "$HOME/"
  echo "next: bash $0 rehearse"
}

fork() {   # $1 port to ask for  $2 expected specVersion ("" = any)  $3 "" or a wasm to override with
  # Chopsticks moves to the next free port when the one asked for is busy, so the port is read
  # from its log. It runs in its own process group so that all of it can be stopped afterwards.
  local want=$2 log=$CHECK/chopsticks-$1.log rc=0 pid port=""
  setsid bash -c 'cd "$1" && shift && exec npx -y @acala-network/chopsticks@latest "$@"' _ "$CHECK" \
    --endpoint "$MAINNET" --port "$1" --build-block-mode Instant ${3:+--wasm-override "$3"} > "$log" 2>&1 &
  pid=$!
  for _ in $(seq 1 150); do
    port=$(grep -oE 'listening on http://[^ ]*:[0-9]+' "$log" 2>/dev/null | grep -oE '[0-9]+$' | head -1 || true)
    [ -n "$port" ] && break
    kill -0 $pid 2>/dev/null || break
    sleep 2
  done
  if [ -z "$port" ]; then echo "   the fork did not start; last lines of $log:"; tail -20 "$log"; kill -- -$pid 2>/dev/null || true; return 5; fi
  echo "   fork listening on port $port"
  set +e; ( cd "$CHECK" && timeout 300 node metadata_hash_check.mjs "ws://127.0.0.1:$port" "$want" ); rc=$?; set -e
  kill -- -$pid 2>/dev/null || true; sleep 2; kill -9 -- -$pid 2>/dev/null || true
  return $rc
}

rehearse() {
  mkdir -p "$CHECK"
  # the check itself (same as scripts/metadata_hash_check.mjs), written fresh every time
  cat > "$CHECK/metadata_hash_check.mjs" <<'MJS'
// Does the chain at <url> accept a transaction signed with CheckMetadataHash ON (mode 1), the way
// Talisman and Ledger sign? Meant for a Chopsticks fork (it gives //Alice and //Charlie 1,000 ICT there with
// dev_setStorage). Exit code 0 = accepted, 3 = rejected.
//
//   node metadata_hash_check.mjs ws://127.0.0.1:8000 [expected specVersion]
import { ApiPromise, WsProvider } from "@polkadot/api";
import { Keyring } from "@polkadot/keyring";
import { cryptoWaitReady } from "@polkadot/util-crypto";
import { u8aToHex } from "@polkadot/util";
import { merkleizeMetadata } from "@polkadot-api/merkleize-metadata";

const url = process.argv[2] || "ws://127.0.0.1:8000";
await cryptoWaitReady();
const provider = new WsProvider(url);
const api = await ApiPromise.create({ provider, noInitWarn: true });
const v = api.runtimeVersion;
console.log(`chain ${(await api.rpc.system.chain()).toString()}, specVersion ${v.specVersion}, transactionVersion ${v.transactionVersion}`);
const want = process.argv[3];
if (want && String(v.specVersion) !== want) {
  console.log(`  WRONG RUNTIME: expected specVersion ${want}; this is not the fork that was meant to be tested`);
  await api.disconnect(); process.exit(4);
}

const kr = new Keyring({ type: "sr25519", ss58Format: 42 });
// two senders, one per test, so the second test never reuses the first one's nonce
const alice = kr.addFromUri("//Alice"), charlie = kr.addFromUri("//Charlie"), bob = kr.addFromUri("//Bob");
const funded = { providers: 1, data: { free: "1000000000000" } };
await provider.send("dev_setStorage", [{ System: { Account: [[[alice.address], funded], [[charlie.address], funded]] } }]);

const opaque = await api.call.metadata.metadataAtVersion(15);
const bytes = opaque.unwrap().toU8a(true);
const hash = u8aToHex(merkleizeMetadata(bytes, { decimals: 9, tokenSymbol: "ICT" }).digest());
console.log(`metadata hash (computed from the runtime's metadata, ICT, 9 decimals): ${hash}`);

async function send(label, who, opts) {
  const tx = api.tx.balances.transferKeepAlive(bob.address, 1_000_000_000n);
  try {
    await new Promise((resolve, reject) => {
      const t = setTimeout(() => reject(new Error("no block within 60 s")), 60000);
      tx.signAndSend(who, opts, ({ status, dispatchError }) => {
        if (dispatchError) { clearTimeout(t); reject(new Error("dispatch error " + dispatchError.toString())); }
        if (status.isInBlock || status.isFinalized) { clearTimeout(t); resolve(); }
      }).catch((e) => { clearTimeout(t); reject(e); });
    });
    console.log(`  ${label}: ACCEPTED`);
    return true;
  } catch (e) {
    console.log(`  ${label}: REJECTED (${e.message.split("\n")[0]})`);
    return false;
  }
}

const off = await send("check off (mode 0, like scripts)", alice, {});
const on = await send("check on  (mode 1, like Talisman/Ledger)", charlie, { mode: 1, metadataHash: hash });
await api.disconnect();
console.log(on && off ? "RESULT: OK, wallets with CheckMetadataHash can sign" : "RESULT: NOT OK");
process.exit(on && off ? 0 : 3);
MJS
  if [ ! -d "$CHECK/node_modules/@polkadot-api/merkleize-metadata" ]; then
    ( cd "$CHECK" && { [ -f package.json ] || echo '{"type":"module"}' > package.json; } && \
      npm i -s @polkadot/api @polkadot/keyring @polkadot/util @polkadot/util-crypto @polkadot-api/merkleize-metadata )
  fi
  pkill -f "chopsticks" 2>/dev/null || true
  echo "=== 1) $NET as it is now (fork of $MAINNET)"
  if fork 8100 "" ""; then echo "   (already accepted: the live runtime has the hash)"; else echo "   rejected, as expected before the upgrade"; fi
  [ -f "$WASM_OUT" ] || { echo "no $WASM_OUT: run build first"; return 0; }
  echo "=== 2) $NET with the new runtime $SPEC (fork with $WASM_OUT)"
  if fork 8101 "$SPEC" "$WASM_OUT"; then echo; echo "REHEARSAL PASSED: next, $( [ "$NET" = testnet ] && echo "on this server: NET=testnet bash $0 upgrade" || echo "copy the wasm to server A and run: bash $0 upgrade")"
  else echo; echo "REHEARSAL FAILED: do not upgrade; send this output to Claude"; exit 1; fi
}

upgrade() {   # on server A
  [ -f "$WASM_OUT" ] || die "missing $WASM_OUT (copy it from the testnet server)"
  [ -f "$HOME/upgrade_runtime_wasm.py" ] || die "missing ~/upgrade_runtime_wasm.py (copy it from the testnet server)"
  echo "wasm sha256 $(sha256sum "$WASM_OUT" | cut -d' ' -f1): compare with the build output on the testnet server"
  "$HOME/incentium-venv/bin/python" "$HOME/upgrade_runtime_wasm.py" --url "$UP_URL" \
    --key-file "$UP_KEY" --wasm "$WASM_OUT"
}

case "${1:-}" in build) build ;; rehearse) rehearse ;; upgrade) upgrade ;; *) sed -n '2,13p' "$0" ;; esac
