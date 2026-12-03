#!/usr/bin/env bash
# Incentium bridge validator (Hyperlane), for an independent operator on a small Ubuntu VPS
# (1 vCPU, 2 GB RAM is enough). It watches the Incentium chain and signs every bridge message
# that leaves it; the signatures go to the operator's own public bucket (Amazon S3 or Google Cloud
# Storage). Two of the three validators must sign before ICT can be minted on Base.
#
#   bash validator-setup.sh init      install Docker, make the validator key, print its address
#   bash validator-setup.sh s3        use Amazon S3: bucket, region and access key (stored mode 600)
#   bash validator-setup.sh gcs       or Google Cloud Storage: bucket and service account key file
#   bash validator-setup.sh start     download the agent config and start (or restart) the validator
#   bash validator-setup.sh status    container state and the last signed message index
#   bash validator-setup.sh logs      last 40 log lines
#
# Send the address that `init` prints to the Incentium bridge coordinator. They put it in the
# bridge's validator list and send a little ICT for the one-time announcement.
# Never share validator.key, the S3 secret or the Google key file. Back up validator.key offline.
set -euo pipefail
DIR=$HOME/hyperlane-validator
IMG=${AGENT_IMAGE:-ghcr.io/hyperlane-xyz/hyperlane-agent:agents-v4.0.0}
CONFIG_URL=${CONFIG_URL:-https://ict-swap.com/bridge/agent-config.json}
ORIGIN=incentium
D="docker"

need_docker() {
  command -v docker >/dev/null || { sudo apt-get update -qq && sudo apt-get install -y -qq docker.io; sudo usermod -aG docker "$USER"; }
  docker ps >/dev/null 2>&1 || D="sudo docker"
}

init() {
  need_docker
  mkdir -p "$DIR"; chmod 700 "$DIR"
  if [ ! -f "$DIR/validator.key" ]; then
    ( umask 077; python3 -c "import secrets; print('0x'+secrets.token_hex(32))" > "$DIR/validator.key" )
  fi
  $D pull -q "$IMG" >/dev/null
  # derive the address with the agent image's own tooling-free path: python + coincurve is not
  # guaranteed, so use a throwaway Foundry container
  local a
  a=$($D run --rm -e K="$(cat "$DIR/validator.key")" ghcr.io/foundry-rs/foundry:stable 'cast wallet address --private-key $K')
  echo "$a" > "$DIR/address.txt"
  echo "validator address: $a"
  echo "send this address to the bridge coordinator; back up $DIR/validator.key offline"
}

s3() {
  mkdir -p "$DIR"; rm -f "$DIR/gcs.env"
  read -rp "S3 bucket name: " B
  read -rp "S3 region (e.g. eu-central-1): " R
  read -rp "AWS access key id: " AK
  read -rsp "AWS secret access key: " SK; echo
  ( umask 077; printf 'BUCKET=%s\nREGION=%s\nAWS_ACCESS_KEY_ID=%s\nAWS_SECRET_ACCESS_KEY=%s\n' "$B" "$R" "$AK" "$SK" > "$DIR/s3.env" )
  echo "saved to $DIR/s3.env"
}

gcs() {
  mkdir -p "$DIR"; chmod 700 "$DIR"
  read -rp "Google Cloud Storage bucket name: " B
  read -rp "Path on this server to the service account key file (.json): " F
  [ -s "$F" ] || { echo "no file at $F"; exit 1; }
  python3 -c "import json,sys; k=json.load(open(sys.argv[1])); assert k.get('type')=='service_account' and k.get('private_key')" "$F" \
    || { echo "$F is not a Google service account key (.json)"; exit 1; }
  ( umask 077; cp "$F" "$DIR/gcs-key.json"; printf 'BUCKET=%s\n' "$B" > "$DIR/gcs.env" )
  rm -f "$DIR/s3.env"
  echo "saved to $DIR/gcs.env and $DIR/gcs-key.json (mode 600). You can now delete $F."
}

start() {
  need_docker
  [ -f "$DIR/validator.key" ] || { echo "run init first"; exit 1; }
  [ -f "$DIR/s3.env" ] || [ -f "$DIR/gcs.env" ] || { echo "run s3 or gcs first"; exit 1; }
  curl -fsSL "$CONFIG_URL" -o "$DIR/agent-config.json"
  mkdir -p "$DIR/db"
  local k; k=$(cat "$DIR/validator.key")
  local syncer vol=()
  if [ -f "$DIR/gcs.env" ]; then
    # shellcheck disable=SC1091
    . "$DIR/gcs.env"
    ( umask 077; printf 'HYP_VALIDATOR_KEY=%s\nHYP_CHAINS_%s_SIGNER_KEY=%s\n' "$k" "${ORIGIN^^}" "$k" > "$DIR/agent.env" )
    syncer=(--checkpointSyncer.type gcs --checkpointSyncer.bucket "$BUCKET" --checkpointSyncer.serviceAccountKey /keys/gcs-key.json)
    vol=(-v "$DIR/gcs-key.json:/keys/gcs-key.json:ro")
  else
    # shellcheck disable=SC1091
    . "$DIR/s3.env"
    ( umask 077; printf 'HYP_VALIDATOR_KEY=%s\nHYP_CHAINS_%s_SIGNER_KEY=%s\nAWS_ACCESS_KEY_ID=%s\nAWS_SECRET_ACCESS_KEY=%s\n' \
        "$k" "${ORIGIN^^}" "$k" "$AWS_ACCESS_KEY_ID" "$AWS_SECRET_ACCESS_KEY" > "$DIR/agent.env" )
    syncer=(--checkpointSyncer.type s3 --checkpointSyncer.bucket "$BUCKET" --checkpointSyncer.region "$REGION")
  fi
  $D rm -f hyp-validator >/dev/null 2>&1 || true
  $D run -d --name hyp-validator --restart unless-stopped --user "$(id -u):$(id -g)" \
    --env-file "$DIR/agent.env" -e CONFIG_FILES=/config/agent-config.json \
    -v "$DIR/agent-config.json:/config/agent-config.json:ro" -v "$DIR/db:/hyperlane_db" "${vol[@]}" \
    "$IMG" ./validator --db /hyperlane_db --originChainName "$ORIGIN" "${syncer[@]}" >/dev/null
  sleep 15; status
}

status() {
  need_docker
  $D ps -a --filter name=hyp-validator --format '{{.Names}}  {{.Status}}'
  # shellcheck disable=SC1091
  if [ -f "$DIR/gcs.env" ]; then
    . "$DIR/gcs.env"
    echo "last signed index: $(curl -fsS "https://storage.googleapis.com/$BUCKET/gcsLatestIndexKey" 2>/dev/null || echo 'none yet (or the bucket is not public)')"
  elif [ -f "$DIR/s3.env" ]; then
    . "$DIR/s3.env"
    echo "last signed index: $(curl -fsS "https://$BUCKET.s3.$REGION.amazonaws.com/checkpoint_latest_index.json" 2>/dev/null || echo 'none yet')"
  fi
}

logs() { need_docker; $D logs --tail 40 hyp-validator 2>&1; }

case "${1:-}" in
  init) init ;; s3) s3 ;; gcs) gcs ;; start) start ;; status) status ;; logs) logs ;;
  *) sed -n '2,18p' "$0" ;;
esac
