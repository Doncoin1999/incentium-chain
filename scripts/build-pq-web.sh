#!/usr/bin/env bash
# Build the browser module of the quantum-safe wallet (incentium.org/wallet/quantum/) and put it
# where incentium.org is published from.
#
#   bash build-pq-web.sh                 # on the server that serves incentium.org (testnet server)
#   SITE=/path/to/site bash build-pq-web.sh
#
# What it does:
#   1. fetches branch pq-mainnet into ~/incentium-build/pq-mainnet (as upgrade-spec20-pq.sh does);
#   2. compiles tools/pq-wasm for wasm32-unknown-unknown (the same signing code as the
#      command-line wallet) and runs its tests natively first;
#   3. writes the JavaScript glue with wasm-bindgen (installed once, pinned to 0.2.130) into
#      $SITE/assets/pq/: incentium_pq_wasm.js and incentium_pq_wasm_bg.wasm;
#   4. prints the sha256 of both files.
# Then publish as usual: cd ~/incentium-chain && bash site/deploy/install-site.sh
set -euo pipefail
REPO=${REPO:-$HOME/incentium-chain}
SITE=${SITE:-$REPO/site}
REMOTE=${REMOTE:-https://github.com/Doncoin1999/incentium-chain.git}
BR=pq-mainnet
SRC=$HOME/incentium-build/$BR
OUT=$SITE/assets/pq
BINDGEN=0.2.130
export CARGO_TARGET_DIR=$HOME/incentium-build/target-web
export PATH="$HOME/.cargo/bin:$PATH"
die() { echo "ERROR: $*" >&2; exit 1; }

[ -d "$REPO/.git" ] || die "no git checkout at $REPO (set REPO=...)"
[ -f "$SITE/wallet/quantum/index.html" ] || die "$SITE/wallet/quantum/index.html missing: git pull the site first (branch main)"
command -v cargo >/dev/null || die "cargo not found"

echo "=== 1/4 source ($BR)"
git -C "$REPO" fetch -q "$REMOTE" "$BR"
C=$(git -C "$REPO" rev-parse FETCH_HEAD)
if [ -d "$SRC" ]; then git -C "$SRC" checkout -q --detach "$C"; else mkdir -p "$(dirname "$SRC")"; git -C "$REPO" worktree add -q --detach "$SRC" "$C"; fi
echo "commit ${C:0:12}"

echo "=== 2/4 tests, then wasm32-unknown-unknown"
rustup target list --installed | grep -q '^wasm32-unknown-unknown$' || rustup target add wasm32-unknown-unknown
( cd "$SRC" && SKIP_WASM_BUILD=1 nice -n 19 cargo test -q --locked -p incentium-pq-wasm ) || die "tests failed"
( cd "$SRC" && nice -n 19 cargo build --release --locked -p incentium-pq-wasm --target wasm32-unknown-unknown )
WASM=$CARGO_TARGET_DIR/wasm32-unknown-unknown/release/incentium_pq_wasm.wasm
[ -f "$WASM" ] || die "not built: $WASM"

echo "=== 3/4 wasm-bindgen $BINDGEN"
if ! wasm-bindgen --version 2>/dev/null | grep -q " $BINDGEN"; then
  echo "installing wasm-bindgen-cli $BINDGEN (a few minutes, once)"
  nice -n 19 cargo install -q --locked wasm-bindgen-cli --version "$BINDGEN"
fi
mkdir -p "$OUT"
wasm-bindgen --target web --no-typescript --out-dir "$OUT" "$WASM"
if command -v wasm-opt >/dev/null; then wasm-opt -Oz -o "$OUT/incentium_pq_wasm_bg.wasm" "$OUT/incentium_pq_wasm_bg.wasm"; fi

echo "=== 4/4 files"
ls -la "$OUT"
( cd "$OUT" && sha256sum incentium_pq_wasm.js incentium_pq_wasm_bg.wasm )
echo "next: cd $REPO && bash site/deploy/install-site.sh   (then open https://incentium.org/wallet/quantum/)"
