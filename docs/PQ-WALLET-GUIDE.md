# Using a post-quantum account

A post-quantum account is an ordinary Incentium address (it starts with `5`) whose ICT can only be
moved with a post-quantum signature: ML-DSA-65 (the NIST standard, FIPS 204) or Falcon-512. A
future quantum computer that could break today's wallet keys could not move ICT from it.

You do not have to do anything: ordinary accounts keep working. If you hold ICT for the long term,
you can either move it to a new post-quantum account (steps 2–4) or lock your existing account to a
post-quantum key and keep your address (step 5).

**Available:** on the testnet once runtime 20 is switched on; on mainnet after a governance vote.
`incentium-pq-wallet balance` tells you whether a chain accepts post-quantum transactions.

## 1. Get the wallet tool

Phase 1 has a command-line wallet, `incentium-pq-wallet` (browser wallets such as Talisman cannot
sign post-quantum transactions yet). Build it from the Incentium code:

```bash
git clone https://github.com/Doncoin1999/incentium-chain.git && cd incentium-chain
cargo build --release -p incentium-pq-wallet
cp target/release/incentium-pq-wallet ~/bin/      # or anywhere on your PATH
```

## 2. Create an account

```bash
incentium-pq-wallet new --scheme ml-dsa-65 --out ~/ict-pq-wallet.json
```

It prints your new address and writes a wallet file (readable only by you) holding 24 words.

- **Write the 24 words on paper and keep them offline.** Anyone with the words controls the ICT.
  Lose them and the ICT is gone; nobody can recover it.
- **Write down the scheme as well** (`ml-dsa-65` or `falcon-512`). The same words give a
  different address for each scheme.

Which scheme? `ml-dsa-65` is the NIST standard and the default. `falcon-512` makes transactions about
three times smaller and slightly cheaper, but is not yet a final standard.

Show the address again at any time:

```bash
incentium-pq-wallet address --wallet ~/ict-pq-wallet.json
```

## 3. Move your ICT

Send ICT to the new address the usual way, from Talisman, SubWallet or polkadot.js. To move
everything from an old account, use "transfer all" (Balances → `transferAll`, `keepAlive` off).
Receiving needs no post-quantum signature, so this works with any wallet.

Check that it arrived:

```bash
incentium-pq-wallet balance --wallet ~/ict-pq-wallet.json --rpc wss://rpc.incentium.org
```

## 4. Send ICT from the post-quantum account

```bash
incentium-pq-wallet transfer --wallet ~/ict-pq-wallet.json --rpc wss://rpc.incentium.org \
    --to 5F...recipient --amount 2.5
```

Add `--dry-run` to see the fee without sending. `--all` sends everything and closes the account.
The fee is about 0.025 ICT (ML-DSA-65) or 0.017 ICT (Falcon-512) on mainnet (0.014 and 0.010 ICT on the testnet), against about 0.008 ICT for an
ordinary transfer, because the post-quantum signature is larger and costs more to check.

Other actions (staking, governance votes, …) work with `send-call`: build the call in polkadot.js
Apps (Developer → Extrinsics), copy the **encoded call data** and run

```bash
incentium-pq-wallet send-call --wallet ~/ict-pq-wallet.json --rpc wss://rpc.incentium.org --call 0x...
```

## 5. Or: lock your existing account (keep your address)

Instead of moving to a new address you can lock the account you already have. Its address,
balance, stake and registrations stay; afterwards only the post-quantum key can move anything.

1. Create a post-quantum wallet (step 2) and **write the 24 words on paper first**.
2. Make the lock call for your existing address:

   ```bash
   incentium-pq-wallet lock-call --wallet ~/ict-pq-wallet.json --account 5YourExistingAddress \
       --rpc wss://rpc.incentium.org
   ```

3. Open the polkadot.js Apps link it prints (or paste the call under Developer → Extrinsics →
   Decode), choose your existing account, and sign with Talisman as usual.
4. Check: `incentium-pq-wallet balance --wallet ~/ict-pq-wallet.json --account 5YourExistingAddress --rpc ...`
   shows `locked: yes`.

From then on Talisman, Ledger and your old seed phrase can no longer sign for that account. Send
with the post-quantum wallet and `--account`:

```bash
incentium-pq-wallet transfer --wallet ~/ict-pq-wallet.json --account 5YourExistingAddress \
    --rpc wss://rpc.incentium.org --to 5F...recipient --amount 2.5
```

To move the account to another post-quantum key later: `incentium-pq-wallet rotate --wallet old.json
--new-wallet new.json --account 5YourExistingAddress --rpc ...`. There is no way back to the old key.

Do **not** lock an account your mining or validator software signs with until that software
supports post-quantum keys; lock the account that holds your ICT and stake instead.

## 6. Restore on another computer

```bash
export INCENTIUM_PQ_MNEMONIC="word1 word2 ... word24"
incentium-pq-wallet restore --scheme ml-dsa-65 --out ~/ict-pq-wallet.json
unset INCENTIUM_PQ_MNEMONIC
```

The address must be the same as before. If it differs, check the words and the scheme.

## Good to know

- The account needs no registration. You can receive ICT before ever sending a transaction.
- Keep at least 0.001 ICT on it (the existential deposit) unless you use `--all`.
- A transaction is only valid for about 13 minutes (64 blocks). If it is not included, send again.
- On the explorer the transfer appears as an ordinary transfer, and the event
  `PqAccounts.Authorized` shows that a post-quantum signature authorized it.
- What is *not* post-quantum yet: block production, MetaMask/EVM accounts, the bridge to Base, and
  ICT on Base or on exchanges.
