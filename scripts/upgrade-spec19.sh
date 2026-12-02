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
set -euo pipefail
BUNDLE=${BUNDLE:-$HOME/incentium-mainnet-spec17-evm.bundle}
REPO=${REPO:-$HOME/incentium-chain}
SRC=$HOME/incentium-build/spec19
export CARGO_TARGET_DIR=$HOME/incentium-build/target-mainnet
WASM_OUT=$HOME/incentium-runtime-spec19-mainnet.wasm
MAINNET=${MAINNET:-wss://rpc.incentium.org}
CHECK=$HOME/spec19-check
die() { echo "error: $*" >&2; exit 1; }

build() {
  [ -f "$BUNDLE" ] || die "missing $BUNDLE (copy the latest bundle here first)"
  [ -d "$REPO/.git" ] || die "no git checkout at $REPO (set REPO=...)"
  export PATH="$HOME/.cargo/bin:$PATH"
  command -v cargo >/dev/null || die "cargo not found"
  rustup target list --installed | grep -q wasm32v1-none || rustup target add wasm32v1-none
  rustup component list --installed | grep -q rust-src || rustup component add rust-src
  git -C "$REPO" fetch -q "$BUNDLE" mainnet-spec17-evm
  local c; c=$(git -C "$REPO" rev-parse FETCH_HEAD)
  if [ -d "$SRC" ]; then git -C "$SRC" checkout -q --detach "$c"; else mkdir -p "$(dirname "$SRC")"; git -C "$REPO" worktree add -q --detach "$SRC" "$c"; fi
  grep -q 'spec_version: 19,' "$SRC/runtime/src/lib.rs" || die "the bundle does not have spec_version 19"
  echo "building ${c:0:10} (spec 19) with --features metadata-hash; output in $CARGO_TARGET_DIR"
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
  cp "$SRC/scripts/upgrade_runtime_wasm.py" "$SRC/scripts/metadata_hash_check.mjs" "$HOME/"
  echo "next: bash $0 rehearse"
}

fork() {   # $1 = "" or a wasm to override with; runs the check against a fresh fork; prints its result
  local log=$CHECK/chopsticks.log pid rc
  ( cd "$CHECK" && npx -y @acala-network/chopsticks@latest --endpoint "$MAINNET" --port 8000 \
      --build-block-mode Instant ${1:+--wasm-override "$1"} > "$log" 2>&1 ) & pid=$!
  for _ in $(seq 1 120); do
    curl -s -m 2 -H 'content-type: application/json' -d '{"jsonrpc":"2.0","id":1,"method":"system_chain","params":[]}' http://127.0.0.1:8000 2>/dev/null | grep -q result && break
    sleep 2
  done
  set +e; ( cd "$CHECK" && node metadata_hash_check.mjs ws://127.0.0.1:8000 ); rc=$?; set -e
  pkill -P $pid 2>/dev/null || true; kill $pid 2>/dev/null || true; sleep 2
  return $rc
}

rehearse() {
  mkdir -p "$CHECK"; cp "$HOME/metadata_hash_check.mjs" "$CHECK/" 2>/dev/null || cp "$SRC/scripts/metadata_hash_check.mjs" "$CHECK/"
  if [ ! -d "$CHECK/node_modules/@polkadot-api/merkleize-metadata" ]; then
    ( cd "$CHECK" && { [ -f package.json ] || echo '{"type":"module"}' > package.json; } && \
      npm i -s @polkadot/api @polkadot/keyring @polkadot/util @polkadot/util-crypto @polkadot-api/merkleize-metadata )
  fi
  echo "=== 1) mainnet as it is now"
  if fork ""; then echo "   (already accepted: the live runtime has the hash)"; else echo "   rejected, as expected before the upgrade"; fi
  [ -f "$WASM_OUT" ] || { echo "no $WASM_OUT: run build first"; return 0; }
  echo "=== 2) mainnet with the new runtime 19 ($WASM_OUT)"
  if fork "$WASM_OUT"; then echo; echo "REHEARSAL PASSED: copy the wasm to server A and run: bash $0 upgrade"
  else echo; echo "REHEARSAL FAILED: do not upgrade; send this output to Claude"; exit 1; fi
}

upgrade() {   # on server A
  [ -f "$WASM_OUT" ] || die "missing $WASM_OUT (copy it from the testnet server)"
  [ -f "$HOME/upgrade_runtime_wasm.py" ] || die "missing ~/upgrade_runtime_wasm.py (copy it from the testnet server)"
  echo "wasm sha256 $(sha256sum "$WASM_OUT" | cut -d' ' -f1): compare with the build output on the testnet server"
  "$HOME/incentium-venv/bin/python" "$HOME/upgrade_runtime_wasm.py" --url ws://127.0.0.1:9946 \
    --key-file "$HOME/incentium-mainnet/secrets/operator.json" --wasm "$WASM_OUT"
}

case "${1:-}" in build) build ;; rehearse) rehearse ;; upgrade) upgrade ;; *) sed -n '2,13p' "$0" ;; esac
