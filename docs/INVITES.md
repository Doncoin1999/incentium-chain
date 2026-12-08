# Invite codes: approving mainnet miners in advance (launch period)

Until the launch period ends on 1 January 2027, `Registry.register_neuron` accepts only the account in
`Registry.BootstrapOperator`. Without invites, every new miner waits until the operator registers its
hotkey by hand. With invites, the operator approves in advance: they make single-use codes and hand them
out. A miner who enters a code in the dashboard (or `INCENTIUM_INVITE=… bash install-miner.sh` on Linux)
is registered at once by the registration service at `register-mainnet.incentium.org`.

- One code registers one miner. A used code works again only for the same hotkey, so a retry after a
  network error is answered "already registered".
- The book (`invites.json`) keeps only a SHA-256 of each code: codes are shown once, when made.
- Wrong codes: after 10 from one IP in 24 h, that IP is blocked for the day.
- A daily total (`--daily-total`, default 50) caps registrations even with valid codes.
- No code: the request (name, email, note) waits in the book, and the operator can approve it by hand.
- A registered miner cannot be removed (no `remove_neuron`), so a code is as final as a hand approval.
- On 1 January 2027 the service answers 409 by itself and everyone registers on chain directly.

## 1. A registrar key of its own (once)

The service must run online with the key that may register. Genesis made that the operator, which is
also the sudo account. Do not put the sudo key on an always-on web service: point `BootstrapOperator`
at a new key that can only register neurons (and end the launch period early).

Rehearse on the testnet first (same commands with the testnet URL and `~/incentium-testnet/secrets`).

On the server that will run the service (not server A, which holds sudo):

```bash
cd ~/incentium-chain && git pull
~/incentium-venv/bin/python scripts/set_registrar.py keygen ~/incentium-mainnet/secrets/registrar.json
# prints the registrar address 5...: back up the file like the other secrets
```

Send the registrar 5 ICT for fees from the operator account (ordinary transfer).

On server A, with the sudo key:

```bash
~/incentium-venv/bin/python scripts/set_registrar.py call --url ws://127.0.0.1:9944 \
    --account 5...registrar --submit --sudo ~/incentium-mainnet/secrets/operator.json
~/incentium-venv/bin/python scripts/set_registrar.py show --url ws://127.0.0.1:9944
```

(Without `--submit` it prints the call data to paste into polkadot.js, Developer > Extrinsics > Decode,
signed with the sudo account.) To undo, run `call` again with `--account` set to the operator address.

After this, the operator account can no longer register neurons itself during the launch period: use
`register_service.py approve` (step 4), which signs with the registrar key.

## 2. The service

```bash
sudo tee /etc/systemd/system/incentium-mainnet-register.service >/dev/null <<EOF
[Unit]
Description=Incentium mainnet miner registration (invite codes)
After=network-online.target

[Service]
User=administrator
WorkingDirectory=/home/administrator/incentium-chain
ExecStart=/home/administrator/incentium-venv/bin/python scripts/register_service.py \
  --network mainnet --url ws://127.0.0.1:9944 --port 8203 \
  --operator /home/administrator/incentium-mainnet/secrets/registrar.json \
  --invites /home/administrator/incentium-mainnet/invites.json \
  --state /home/administrator/incentium-mainnet/register-state.json --daily-total 50
Restart=always
RestartSec=10

[Install]
WantedBy=multi-user.target
EOF
sudo systemctl daemon-reload && sudo systemctl enable --now incentium-mainnet-register
journalctl -u incentium-mainnet-register -n 5   # "registration service for mainnet ..., invite book ..."
```

Use the local RPC port of the mainnet node on that server (9944 above). The service refuses to start if
its key is not the one in `BootstrapOperator`.

DNS at Njalla: `register-mainnet` → that server. Caddy:

```
register-mainnet.incentium.org {
    reverse_proxy 127.0.0.1:8203
}
```

Check: `curl https://register-mainnet.incentium.org/` → `{"network": "mainnet", ..., "open": true, "invites": true}`.

## 3. Making and handing out codes

```bash
cd ~/incentium-chain
~/incentium-venv/bin/python scripts/invites.py --book ~/incentium-mainnet/invites.json new 10 --note "First ten"
~/incentium-venv/bin/python scripts/invites.py --book ~/incentium-mainnet/invites.json list
~/incentium-venv/bin/python scripts/invites.py --book ~/incentium-mainnet/invites.json revoke ICT-7K3M-Q9TD
```

Codes look like `ICT-7K3M-Q9TD` (no 0/O or 1/I/L). Case, spaces and dashes do not matter.

## 4. Requests without a code

```bash
~/incentium-venv/bin/python scripts/invites.py --book ~/incentium-mainnet/invites.json pending
~/incentium-venv/bin/python scripts/register_service.py approve 5...hotkey --network mainnet \
    --url ws://127.0.0.1:9944 --operator ~/incentium-mainnet/secrets/registrar.json \
    --invites ~/incentium-mainnet/invites.json
```

Or send that person a code by email: when they enter it, they are registered and leave the list.

## Miner side

- Mac/Windows (Incentium Node): the dashboard asks for the invite code; name and email are needed only
  without a code. While a request waits, the form stays open so a code can be added later.
- Linux: `curl -sSL …/install-miner.sh | INCENTIUM_REGISTER=https://register-mainnet.incentium.org INCENTIUM_INVITE=ICT-XXXX-XXXX bash`
  (with `INCENTIUM_RPC` set to mainnet).

## After the launch period: the first 1,000 new miners (decided 8 Dec 2026)

From 1 January 2027 anyone registers on chain for a fee that is burned (1 ICT; it doubles after
a 600-block interval with more than 3 registrations). New miners hold no ICT, so the service pays
the fee for them, without a code, for 1,000 miners in all (codes used in the launch period count
too). Then it answers 410 and miners register with their own ICT.

- One per IP every 24 h, at most `--daily-total` a day (36 keeps within 3 per fee interval), at most
  `--max-fee` 2 ICT each, and never a fourth registration in one fee interval.
- The money: the "Miner onboarding" bounty (1,200 ICT), added to the launch plan with
  `python scripts/launch_plan.py --url ws://127.0.0.1:9946 add-onboarding` on server A (sudo, before
  1 January 2027). The curator pays it in parts to the registrar account.
- The service's unit gets `--sponsor-cap 1000 --sponsor-state /home/administrator/incentium-mainnet/sponsored.json --daily-total 36`.
- `curl https://register-mainnet.incentium.org/` shows `sponsored_left`.

## Disclosure

The explorer shows `BootstrapOperator`; after step 1 it is the registrar address. Say on incentium.org
(network/launch section) that launch-period registrations are signed by a registrar key held by the
launch operator, and give its address.
