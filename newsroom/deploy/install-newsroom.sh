#!/usr/bin/env bash
# Install the newsroom (incentium.org/adm/) on the server that serves incentium.org (the testnet server).
#
#   cd ~/incentium-chain && git pull && bash newsroom/deploy/install-newsroom.sh
#
# 1. runs the newsroom's tests;
# 2. lets this user write in <web folder>/news (news.json and the story pages);
# 3. starts the service incentium-newsroom (127.0.0.1:8310, data in ~/incentium-newsroom);
# 4. adds /adm to Caddy's incentium.org site, open only to Incentium admins (auth.incentium.org).
# Sign in with the admin account of auth.incentium.org. The sign-in service needs the
# /verify?admin=1 check (auth/auth_service.py from 7 Dec 2026 or later) on server B.
set -euo pipefail
HERE="$(cd "$(dirname "$0")/.." && pwd)"
REPO="$(dirname "$HERE")"
PORT=${PORT:-8310}
DATA=${DATA:-$HOME/incentium-newsroom}

echo "== tests"
( cd "$HERE" && python3 -m unittest -q test_newsroom 2>&1 | tail -3 )

WEB=${WEBROOT:-$(sudo python3 -c "import sys; sys.path.insert(0, '$REPO/site/deploy'); from videos import webroot; print(webroot())")}
[ -f "$WEB/news/index.html" ] || { echo "ERROR: $WEB/news/index.html not found: publish the site first (bash site/deploy/install-site.sh)"; exit 1; }
echo "== web folder: $WEB"
sudo chown "$USER" "$WEB/news"
mkdir -p "$DATA"; chmod 700 "$DATA"

echo "== service"
sudo tee /etc/systemd/system/incentium-newsroom.service >/dev/null <<UNIT
[Unit]
Description=Incentium newsroom (incentium.org/adm/)
After=network.target

[Service]
User=$USER
ExecStart=/usr/bin/python3 $HERE/newsroom.py serve --port $PORT --data $DATA --webroot $WEB
Restart=always
RestartSec=3

[Install]
WantedBy=multi-user.target
UNIT
sudo systemctl daemon-reload
sudo systemctl enable --now incentium-newsroom >/dev/null 2>&1
sudo systemctl restart incentium-newsroom
sleep 1
systemctl is-active --quiet incentium-newsroom || { sudo journalctl -u incentium-newsroom -n 20 --no-pager; exit 1; }

echo "== caddy"
sudo python3 "$HERE/deploy/caddy_adm.py" --port "$PORT"
sudo systemctl reload caddy

echo "OK: https://incentium.org/adm/  (sign in with your auth.incentium.org admin account)"
