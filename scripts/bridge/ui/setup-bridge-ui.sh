#!/usr/bin/env bash
# ICT bridge web page (Hyperlane Warp UI, pinned) behind Caddy.
#
#   bash setup-bridge-ui.sh testnet [host]   default host bridge-testnet.incentium.org, route from ~/bridge-v2/state.env
#   bash setup-bridge-ui.sh mainnet <host> <incentium router> <base router> <cap>
#
# Run from the folder that holds customize.py and the three logo SVGs. Builds in ~/bridge-ui-<net>
# (5-10 minutes, about 4 GB RAM), runs `next start` on 127.0.0.1:3100 (testnet) or :3101 (mainnet)
# as a systemd service, and adds a Caddy site for the host (DNS A record must point here).
set -euo pipefail
NET=${1:?testnet or mainnet}
HERE=$(cd "$(dirname "$0")" && pwd)
COMMIT=916fd4afe28189571ecc3da1fd848b875fee02b4   # last Warp UI before the Universal Router Engine
if [ "$NET" = testnet ]; then
  HOST=${2:-bridge-testnet.incentium.org}
  # shellcheck disable=SC1091
  . "$HOME/bridge-v2/state.env"
  INC=$INC_ROUTER; BASE=$BASE_ROUTER; CAP=$(python3 -c "print(round($CAP/1e18))"); PORT=3100
else
  HOST=${2:?host}; INC=${3:?incentium router}; BASE=${4:?base router}; CAP=${5:?cap}; PORT=3101
fi
APP=$HOME/bridge-ui-$NET

command -v node >/dev/null || { echo "node is missing"; exit 1; }
# pnpm 11 through Ubuntu's corepack fails on Node 22 (ERR_VM_DYNAMIC_IMPORT_CALLBACK_MISSING) and a global
# npm install may land outside PATH, so run the exact version through npx.
pnpm() { npx -y pnpm@11.1.3 "$@"; }
pnpm -v

if [ ! -d "$APP/.git" ]; then
  git init -q "$APP"
  git -C "$APP" remote add origin https://github.com/hyperlane-xyz/hyperlane-warp-ui-template
fi
git -C "$APP" fetch -q --depth 1 origin "$COMMIT"
git -C "$APP" checkout -q -f "$COMMIT"
git -C "$APP" clean -qfd -e node_modules -e .next
python3 "$HERE/customize.py" "$APP" --net "$NET" --inc-router "$INC" --base-router "$BASE" --cap "$CAP"

cd "$APP"
CI=true pnpm install --frozen-lockfile --config.engine-strict=false
# WalletConnect needs a project id (free at cloud.reown.com); without one, browser wallets
# (MetaMask, Talisman, Rabby) still work and only the WalletConnect QR option fails.
NEXT_PUBLIC_WALLET_CONNECT_ID=${WALLET_CONNECT_ID:-00000000000000000000000000000000} \
  NEXT_TELEMETRY_DISABLED=1 NODE_OPTIONS=--max-old-space-size=4096 pnpm build

sudo tee "/etc/systemd/system/bridge-ui-$NET.service" >/dev/null <<EOF
[Unit]
Description=ICT bridge page ($NET)
After=network-online.target
[Service]
User=$USER
WorkingDirectory=$APP
Environment=NODE_ENV=production NEXT_TELEMETRY_DISABLED=1 PATH=$(dirname "$(command -v node)"):/usr/local/bin:/usr/bin:/bin
ExecStart=$(command -v node) $APP/node_modules/next/dist/bin/next start -H 127.0.0.1 -p $PORT
Restart=always
RestartSec=5
[Install]
WantedBy=multi-user.target
EOF
sudo systemctl daemon-reload
sudo systemctl enable --now "bridge-ui-$NET"
sudo systemctl restart "bridge-ui-$NET"

CF=/etc/caddy/Caddyfile
SITE="$HOST {\n\tencode gzip\n\treverse_proxy 127.0.0.1:$PORT\n}\n"
if [ -d /etc/caddy/sites ] && sudo grep -q "import sites/" "$CF"; then
  # server with one file per site (server B): replace the placeholder or earlier version
  SF=/etc/caddy/sites/bridge-ui-$NET.caddy
  [ -f "$SF" ] && sudo cp "$SF" "$SF.bak"
  printf "$SITE" | sudo tee "$SF" >/dev/null
  sudo caddy validate --config "$CF" --adapter caddyfile >/dev/null || { [ -f "$SF.bak" ] && sudo cp "$SF.bak" "$SF" || sudo rm -f "$SF"; echo "Caddy config invalid, restored"; exit 1; }
  sudo systemctl reload caddy
elif ! sudo grep -q "^$HOST" "$CF"; then
  sudo cp "$CF" "$CF.bak-bridge-ui"
  printf "\n$SITE" | sudo tee -a "$CF" >/dev/null
  sudo caddy validate --config "$CF" --adapter caddyfile >/dev/null || { sudo cp "$CF.bak-bridge-ui" "$CF"; echo "Caddy config invalid, restored"; exit 1; }
  sudo systemctl reload caddy
fi
sleep 5
curl -fsS -o /dev/null -w "local page: HTTP %{http_code}\n" "http://127.0.0.1:$PORT/" || true
echo "done: https://$HOST/  (route $INC <-> $BASE, cap $CAP ICT/24 h)"
