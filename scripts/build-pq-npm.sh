#!/usr/bin/env bash
# Build the npm package @incentium/pq (tools/pq-wasm) and, when asked, publish it.
#
#   bash build-pq-npm.sh            # build into ~/incentium-pq-npm, run its check
#   bash build-pq-npm.sh publish    # the same, then npm publish (once: npm login, and an "incentium" org on npmjs.com)
#
# Uses the same source checkout and toolchain as build-pq-web.sh (branch pq-mainnet).
set -euo pipefail
REPO=${REPO:-$HOME/incentium-chain}
REMOTE=${REMOTE:-https://github.com/Doncoin1999/incentium-chain.git}
BR=pq-mainnet
SRC=$HOME/incentium-build/$BR
OUT=${OUT:-$HOME/incentium-pq-npm}
BINDGEN=0.2.130
export CARGO_TARGET_DIR=$HOME/incentium-build/target-web
export PATH="$HOME/.cargo/bin:$PATH"
die() { echo "ERROR: $*" >&2; exit 1; }

git -C "$REPO" fetch -q "$REMOTE" "$BR"
C=$(git -C "$REPO" rev-parse FETCH_HEAD)
if [ -d "$SRC" ]; then git -C "$SRC" checkout -q --detach "$C"; else mkdir -p "$(dirname "$SRC")"; git -C "$REPO" worktree add -q --detach "$SRC" "$C"; fi
echo "=== source $BR ${C:0:12}"

rustup target list --installed | grep -q '^wasm32-unknown-unknown$' || rustup target add wasm32-unknown-unknown
( cd "$SRC" && SKIP_WASM_BUILD=1 nice -n 19 cargo test -q --locked -p incentium-pq-wasm ) || die "tests failed"
( cd "$SRC" && nice -n 19 cargo build --release --locked -p incentium-pq-wasm --target wasm32-unknown-unknown )
WASM=$CARGO_TARGET_DIR/wasm32-unknown-unknown/release/incentium_pq_wasm.wasm
wasm-bindgen --version 2>/dev/null | grep -q " $BINDGEN" || nice -n 19 cargo install -q --locked wasm-bindgen-cli --version "$BINDGEN"

rm -rf "$OUT"; mkdir -p "$OUT"
wasm-bindgen --target web --out-dir "$OUT/web" "$WASM"
wasm-bindgen --target nodejs --out-dir "$OUT/node" "$WASM"
mv "$OUT/node/incentium_pq_wasm.js" "$OUT/node/incentium_pq_wasm.cjs"
cp "$SRC/tools/pq-wasm/npm/package.json" "$SRC/tools/pq-wasm/npm/README.md" "$SRC/tools/pq-wasm/npm/test-vectors.json" "$OUT/"
[ -f "$SRC/LICENSE" ] && cp "$SRC/LICENSE" "$OUT/" || echo "Apache-2.0: https://www.apache.org/licenses/LICENSE-2.0" > "$OUT/LICENSE"

if command -v node >/dev/null; then
  echo "=== check with node $(node --version)"
  ( cd "$OUT" && node -e '
    const pq = require("./node/incentium_pq_wasm.cjs"), v = require("./test-vectors.json");
    for (const [s, want] of Object.entries(v.accounts)) {
      const k = new pq.PqKey(s, v.mnemonic); if (k.account !== want) { console.error("MISMATCH", s, k.account); process.exit(1); } k.free();
    }
    const k = new pq.PqKey("falcon-512", pq.generateMnemonic());
    const g = "0x" + "11".repeat(32), xt = k.extrinsic(pq.transferCall("0x" + "22".repeat(32), "1000000000", true), 0, 20, 4, g, 100, g, "");
    if (!/^0x[0-9a-f]+$/.test(xt)) process.exit(1);
    console.log("recovery vectors OK, transfer built:", (xt.length - 2) / 2, "bytes");' )
else
  echo "(node not installed: skipped the JavaScript check)"
fi
( cd "$OUT" && ls -la web node && sha256sum web/*.wasm )

if [ "${1:-}" = publish ]; then
  command -v npm >/dev/null || die "npm is not installed (sudo apt install npm)"
  npm whoami >/dev/null 2>&1 || die "not logged in to npm: run  npm login  first"
  ( cd "$OUT" && npm publish --access public )
else
  echo "built: $OUT   (publish:  bash $(basename "$0") publish)"
fi
