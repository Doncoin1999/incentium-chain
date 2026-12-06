//! `incentium-pq-wallet`: command-line wallet for Incentium post-quantum accounts.
//!
//! ```text
//! incentium-pq-wallet new      --scheme ml-dsa-65 --out ~/ict-pq-wallet.json
//! incentium-pq-wallet address  --wallet ~/ict-pq-wallet.json
//! incentium-pq-wallet balance  --wallet ~/ict-pq-wallet.json --rpc https://rpc.incentium.org
//! incentium-pq-wallet transfer --wallet ~/ict-pq-wallet.json --rpc https://rpc.incentium.org \
//!                              --to 5F... --amount 1.5
//! incentium-pq-wallet send-call --wallet ... --rpc ... --call 0x0403...   (any call, as hex)
//!
//! # Lock an existing account (keeps its address, stake and registrations):
//! incentium-pq-wallet lock-call --wallet ~/ict-pq-wallet.json --account 5Existing... --rpc ...
//!     (prints a call; send it from the existing account in Talisman / polkadot.js)
//! incentium-pq-wallet transfer --wallet ~/ict-pq-wallet.json --account 5Existing... --rpc ... ...
//! incentium-pq-wallet rotate --wallet old.json --new-wallet new.json --account 5Existing... --rpc ...
//! ```
//!
//! The wallet file holds the 24-word mnemonic in plain text (permissions 0600). Keep a paper
//! copy of the words offline; whoever has them controls the account. Instead of a file, the
//! words can be given in the environment variable `INCENTIUM_PQ_MNEMONIC` together with
//! `--scheme`.
//!
//! Transactions are general extrinsics (format 5) with transaction-extension version 1:
//! `AuthorizePq` + the runtime's ordinary extensions. See docs/PQ-ACCOUNTS.md.

use clap::{Parser, Subcommand, ValueEnum};
use codec::Encode;
use incentium_pq_crypto::tx::{
    build_extrinsic, era_birth, lock_call, rotate_call, transfer_all_call, transfer_call, ChainState, ERA_PERIOD,
};
use incentium_pq_crypto::{wallet::Keypair, Scheme};
use jsonrpsee::{core::client::ClientT, http_client::HttpClient, rpc_params, ws_client::WsClient};
use polkadot_sdk::sp_core::crypto::{AccountId32, Ss58AddressFormat, Ss58Codec};
use polkadot_sdk::sp_crypto_hashing::{blake2_128, twox_128};
use serde_json::Value;
use std::{path::PathBuf, time::Duration};
use zeroize::Zeroizing;

/// Runtime facts this tool relies on. They are checked against the chain where possible.
const SPEC_NAME: &str = "incentium";
const MIN_SPEC_VERSION: u64 = 20;
const SS58_PREFIX: u16 = 42;
const DECIMALS: u32 = 9;
/// Mortal era: the transaction is only valid for this many blocks (about 13 minutes).

#[derive(Parser)]
#[command(name = "incentium-pq-wallet", version, about = "Wallet for Incentium post-quantum accounts")]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Clone, Copy, ValueEnum)]
enum SchemeArg {
    #[value(name = "ml-dsa-65")]
    MlDsa65,
    #[value(name = "falcon-512")]
    Falcon512,
}

impl From<SchemeArg> for Scheme {
    fn from(s: SchemeArg) -> Self {
        match s {
            SchemeArg::MlDsa65 => Scheme::MlDsa65,
            SchemeArg::Falcon512 => Scheme::Falcon512,
        }
    }
}

#[derive(clap::Args)]
struct KeyArgs {
    /// Wallet file made by `new`.
    #[arg(long)]
    wallet: Option<PathBuf>,
    /// Scheme, when the mnemonic comes from INCENTIUM_PQ_MNEMONIC instead of a file.
    #[arg(long, value_enum)]
    scheme: Option<SchemeArg>,
    /// Act for an existing account locked to this key (`lock-call`), instead of the key's own
    /// post-quantum account.
    #[arg(long)]
    account: Option<String>,
}

#[derive(clap::Args)]
struct NetArgs {
    /// Node RPC endpoint (http, https, ws or wss).
    #[arg(long, default_value = "http://127.0.0.1:9944")]
    rpc: String,
}

#[derive(clap::Args)]
struct SendArgs {
    /// Only build the transaction and show the estimated fee; do not send.
    #[arg(long)]
    dry_run: bool,
    /// Do not wait for the transaction to be included.
    #[arg(long)]
    no_wait: bool,
}

#[derive(Subcommand)]
enum Cmd {
    /// Create a new post-quantum wallet (24-word mnemonic).
    New {
        #[arg(long, value_enum, default_value = "ml-dsa-65")]
        scheme: SchemeArg,
        /// Write the wallet to this file (mode 0600). Without it the words are printed.
        #[arg(long)]
        out: Option<PathBuf>,
    },
    /// Restore a wallet file from existing words (read from INCENTIUM_PQ_MNEMONIC).
    Restore {
        #[arg(long, value_enum)]
        scheme: SchemeArg,
        #[arg(long)]
        out: PathBuf,
    },
    /// Show the account address.
    Address {
        #[command(flatten)]
        key: KeyArgs,
    },
    /// Show the account's balance and nonce, and whether the chain accepts post-quantum
    /// transactions.
    Balance {
        #[command(flatten)]
        key: KeyArgs,
        #[command(flatten)]
        net: NetArgs,
    },
    /// Send ICT.
    Transfer {
        #[command(flatten)]
        key: KeyArgs,
        #[command(flatten)]
        net: NetArgs,
        #[command(flatten)]
        send: SendArgs,
        /// Recipient (SS58 address).
        #[arg(long)]
        to: String,
        /// Amount in ICT, e.g. 1.5. Use `--all` to send everything.
        #[arg(long, required_unless_present = "all")]
        amount: Option<String>,
        /// Send the whole balance and close the account.
        #[arg(long, conflicts_with = "amount")]
        all: bool,
        /// Allow the transfer to take the balance below the existential deposit.
        #[arg(long)]
        allow_death: bool,
    },
    /// Print the call that locks an existing account to this post-quantum key. Send it from the
    /// existing account (Talisman, SubWallet, polkadot.js). Irreversible with the old key.
    LockCall {
        #[command(flatten)]
        key: KeyArgs,
        #[command(flatten)]
        net: NetArgs,
    },
    /// Move a locked account (`--account`) from the key in `--wallet` to the key in `--new-wallet`.
    Rotate {
        #[command(flatten)]
        key: KeyArgs,
        #[command(flatten)]
        net: NetArgs,
        #[command(flatten)]
        send: SendArgs,
        /// Wallet file with the new post-quantum key.
        #[arg(long)]
        new_wallet: PathBuf,
    },
    /// Sign and send any call, given as SCALE-encoded hex (polkadot.js "encoded call data").
    SendCall {
        #[command(flatten)]
        key: KeyArgs,
        #[command(flatten)]
        net: NetArgs,
        #[command(flatten)]
        send: SendArgs,
        #[arg(long)]
        call: String,
    },
}

type Res<T> = Result<T, String>;

fn ss58(account: &[u8; 32]) -> String {
    AccountId32::from(*account).to_ss58check_with_version(Ss58AddressFormat::custom(SS58_PREFIX))
}

fn parse_ss58(s: &str) -> Res<[u8; 32]> {
    let (id, _format) =
        AccountId32::from_ss58check_with_version(s.trim()).map_err(|e| format!("bad address {s}: {e:?}"))?;
    Ok(id.into())
}

fn scheme_name(s: Scheme) -> &'static str {
    match s {
        Scheme::MlDsa65 => "ml-dsa-65",
        Scheme::Falcon512 => "falcon-512",
    }
}

fn scheme_from_name(s: &str) -> Res<Scheme> {
    match s {
        "ml-dsa-65" => Ok(Scheme::MlDsa65),
        "falcon-512" => Ok(Scheme::Falcon512),
        _ => Err(format!("unknown scheme {s}")),
    }
}

fn write_wallet(path: &PathBuf, scheme: Scheme, phrase: &str, kp: &Keypair) -> Res<()> {
    use std::io::Write;
    if path.exists() {
        return Err(format!("{} already exists; not overwriting", path.display()));
    }
    let json = serde_json::json!({
        "format": "incentium-pq-wallet/1",
        "scheme": scheme_name(scheme),
        "address": ss58(&kp.account()),
        "mnemonic": phrase,
    });
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut f = opts.open(path).map_err(|e| format!("cannot create {}: {e}", path.display()))?;
    f.write_all(serde_json::to_string_pretty(&json).unwrap().as_bytes())
        .map_err(|e| e.to_string())?;
    Ok(())
}

fn load_key(key: &KeyArgs) -> Res<Keypair> {
    if let Some(path) = &key.wallet {
        let text = Zeroizing::new(
            std::fs::read_to_string(path).map_err(|e| format!("cannot read {}: {e}", path.display()))?,
        );
        let v: Value = serde_json::from_str(&text).map_err(|e| format!("bad wallet file: {e}"))?;
        let scheme = scheme_from_name(v["scheme"].as_str().unwrap_or_default())?;
        let phrase = Zeroizing::new(v["mnemonic"].as_str().ok_or("wallet file has no mnemonic")?.to_string());
        let kp = Keypair::from_mnemonic(scheme, &phrase)?;
        if let Some(addr) = v["address"].as_str() {
            if addr != ss58(&kp.account()) {
                return Err("wallet file address does not match its mnemonic".into());
            }
        }
        return Ok(kp);
    }
    let scheme = key.scheme.ok_or("give --wallet FILE, or --scheme with INCENTIUM_PQ_MNEMONIC")?;
    let phrase = Zeroizing::new(
        std::env::var("INCENTIUM_PQ_MNEMONIC").map_err(|_| "INCENTIUM_PQ_MNEMONIC is not set")?,
    );
    Ok(Keypair::from_mnemonic(scheme.into(), &phrase)?)
}

fn load_wallet_file(path: &PathBuf) -> Res<Keypair> {
    load_key(&KeyArgs { wallet: Some(path.clone()), scheme: None, account: None })
}

/// The account a command acts for: the key's own post-quantum account, or `--account`.
fn locked_target(key: &KeyArgs) -> Res<Option<[u8; 32]>> {
    key.account.as_deref().map(parse_ss58).transpose()
}

fn parse_amount(s: &str) -> Res<u128> {
    let s = s.trim();
    let (int, frac) = s.split_once('.').unwrap_or((s, ""));
    if frac.len() > DECIMALS as usize || int.is_empty() && frac.is_empty() {
        return Err(format!("bad amount {s} (at most {DECIMALS} decimals)"));
    }
    let int: u128 = if int.is_empty() { 0 } else { int.parse().map_err(|_| format!("bad amount {s}"))? };
    let frac_padded = format!("{frac:0<width$}", width = DECIMALS as usize);
    let frac: u128 = frac_padded.parse().map_err(|_| format!("bad amount {s}"))?;
    int.checked_mul(10u128.pow(DECIMALS))
        .and_then(|v| v.checked_add(frac))
        .filter(|v| *v > 0)
        .ok_or_else(|| format!("bad amount {s}"))
}

fn fmt_ict(v: u128) -> String {
    let unit = 10u128.pow(DECIMALS);
    let frac = format!("{:09}", v % unit);
    let frac = frac.trim_end_matches('0');
    if frac.is_empty() {
        format!("{} ICT", v / unit)
    } else {
        format!("{}.{} ICT", v / unit, frac)
    }
}

fn hex_bytes(s: &str) -> Res<Vec<u8>> {
    hex::decode(s.trim().trim_start_matches("0x")).map_err(|e| format!("bad hex: {e}"))
}

fn h256(v: &Value) -> Res<[u8; 32]> {
    let b = hex_bytes(v.as_str().ok_or("expected a hash")?)?;
    b.try_into().map_err(|_| "expected 32 bytes".to_string())
}

enum Rpc {
    Http(HttpClient),
    Ws(WsClient),
}

struct Chain {
    rpc: Rpc,
}

impl Chain {
    async fn connect(url: &str) -> Res<Self> {
        let rpc = if url.starts_with("ws://") || url.starts_with("wss://") {
            Rpc::Ws(
                jsonrpsee::ws_client::WsClientBuilder::default()
                    .max_request_size(16 * 1024 * 1024)
                    .request_timeout(Duration::from_secs(60))
                    .build(url)
                    .await
                    .map_err(|e| format!("cannot connect to {url}: {e}"))?,
            )
        } else {
            Rpc::Http(
                jsonrpsee::http_client::HttpClientBuilder::default()
                    .max_request_size(16 * 1024 * 1024)
                    .request_timeout(Duration::from_secs(60))
                    .build(url)
                    .map_err(|e| format!("cannot use RPC {url}: {e}"))?,
            )
        };
        Ok(Self { rpc })
    }

    async fn call(&self, method: &str, params: jsonrpsee::core::params::ArrayParams) -> Res<Value> {
        let r = match &self.rpc {
            Rpc::Http(c) => c.request(method, params).await,
            Rpc::Ws(c) => c.request(method, params).await,
        };
        r.map_err(|e| format!("RPC {method}: {e}"))
    }

    async fn storage(&self, key: &[u8]) -> Res<Option<Vec<u8>>> {
        let v = self.call("state_getStorage", rpc_params![format!("0x{}", hex::encode(key))]).await?;
        match v.as_str() {
            None => Ok(None),
            Some(s) => Ok(Some(hex_bytes(s)?)),
        }
    }

    async fn pq_enabled(&self) -> Res<bool> {
        let mut key = twox_128(b"PqAccounts").to_vec();
        key.extend(twox_128(b"Enabled"));
        Ok(self.storage(&key).await? == Some(vec![1]))
    }

    async fn genesis(&self) -> Res<[u8; 32]> {
        h256(&self.call("chain_getBlockHash", rpc_params![0]).await?)
    }

    /// `PqAccounts.LockedTo[who]`: (scheme id, key commitment).
    async fn locked_to(&self, who: &[u8; 32]) -> Res<Option<(u8, [u8; 64])>> {
        let mut key = twox_128(b"PqAccounts").to_vec();
        key.extend(twox_128(b"LockedTo"));
        key.extend(blake2_128(who));
        key.extend(who);
        let Some(b) = self.storage(&key).await? else { return Ok(None) };
        if b.len() != 65 {
            return Err("unexpected PqAccounts.LockedTo layout".into());
        }
        Ok(Some((b[0], b[1..].try_into().unwrap())))
    }

    /// Check that `account` is locked to `kp`'s key.
    async fn check_locked_to(&self, account: &[u8; 32], kp: &Keypair) -> Res<()> {
        match self.locked_to(account).await? {
            None => Err(format!("{} is not locked to a post-quantum key (see lock-call)", ss58(account))),
            Some((scheme, c))
                if scheme == kp.scheme().id()
                    && c == incentium_pq_crypto::commitment(kp.scheme(), kp.public_key()) =>
            {
                Ok(())
            }
            Some(_) => Err(format!("{} is locked to a different key than this wallet's", ss58(account))),
        }
    }

    /// (free, reserved, frozen) and nonce from `System.Account`.
    async fn account(&self, who: &[u8; 32]) -> Res<(u128, u128, u128, u32)> {
        let mut key = twox_128(b"System").to_vec();
        key.extend(twox_128(b"Account"));
        key.extend(blake2_128(who));
        key.extend(who);
        let Some(b) = self.storage(&key).await? else { return Ok((0, 0, 0, 0)) };
        if b.len() < 16 + 48 {
            return Err("unexpected System.Account layout".into());
        }
        let u32_at = |i: usize| u32::from_le_bytes(b[i..i + 4].try_into().unwrap());
        let u128_at = |i: usize| u128::from_le_bytes(b[i..i + 16].try_into().unwrap());
        Ok((u128_at(16), u128_at(32), u128_at(48), u32_at(0)))
    }
}

/// Build, sign and (unless dry-run) submit a post-quantum transaction for `call`.
async fn send(
    chain: &Chain,
    kp: &Keypair,
    locked: Option<[u8; 32]>,
    call: Vec<u8>,
    opts: &SendArgs,
) -> Res<()> {
    let version = chain.call("state_getRuntimeVersion", rpc_params![]).await?;
    let spec_name = version["specName"].as_str().unwrap_or_default();
    let spec = version["specVersion"].as_u64().ok_or("no specVersion")?;
    let txv = version["transactionVersion"].as_u64().ok_or("no transactionVersion")?;
    if spec_name != SPEC_NAME || spec < MIN_SPEC_VERSION {
        return Err(format!(
            "this chain runs {spec_name} runtime {spec}; post-quantum accounts need {SPEC_NAME} {MIN_SPEC_VERSION} or later"
        ));
    }
    if !chain.pq_enabled().await? {
        return Err("post-quantum transactions are switched off on this chain (pqAccounts.enabled = false)".into());
    }
    let genesis = h256(&chain.call("chain_getBlockHash", rpc_params![0]).await?)?;
    let finalized = chain.call("chain_getFinalizedHead", rpc_params![]).await?;
    let header = chain.call("chain_getHeader", rpc_params![finalized.clone()]).await?;
    let number = u64::from_str_radix(
        header["number"].as_str().ok_or("no block number")?.trim_start_matches("0x"),
        16,
    )
    .map_err(|e| e.to_string())?;
    let birth = era_birth(ERA_PERIOD, number);
    let birth_hash = h256(&chain.call("chain_getBlockHash", rpc_params![birth]).await?)?;
    if let Some(account) = &locked {
        chain.check_locked_to(account, kp).await?;
    }
    let account = locked.unwrap_or_else(|| kp.account());
    let nonce = chain
        .call("system_accountNextIndex", rpc_params![ss58(&account)])
        .await?
        .as_u64()
        .ok_or("no nonce")? as u32;
    let state = ChainState { spec_version: spec as u32, transaction_version: txv as u32, genesis, number, birth_hash };
    let xt = build_extrinsic(kp, &call, nonce, 0, &state, locked)?;
    let xt_hex = format!("0x{}", hex::encode(&xt));

    let info = chain.call("payment_queryInfo", rpc_params![xt_hex.clone()]).await;
    let fee = info
        .ok()
        .and_then(|i| i["partialFee"].as_str().and_then(|s| s.parse::<u128>().ok()).or(i["partialFee"].as_u64().map(u128::from)));
    println!(
        "from:    {} ({}{})",
        ss58(&account),
        kp.scheme().name(),
        if locked.is_some() { ", locked account" } else { "" }
    );
    println!("nonce:   {nonce}   size: {} bytes   valid for {ERA_PERIOD} blocks from #{birth}", xt.len());
    if let Some(fee) = fee {
        println!("fee:     about {}", fmt_ict(fee));
    }
    if opts.dry_run {
        println!("dry run, not sent. Extrinsic:\n{xt_hex}");
        return Ok(());
    }
    let hash = chain.call("author_submitExtrinsic", rpc_params![xt_hex]).await?;
    println!("sent:    {}", hash.as_str().unwrap_or_default());
    if opts.no_wait {
        return Ok(());
    }
    for _ in 0..30 {
        tokio::time::sleep(Duration::from_secs(4)).await;
        // The nonce in the chain's state at the best block, not `system_accountNextIndex`,
        // which already counts the transaction while it waits in the pool.
        let next = chain.account(&account).await?.3;
        if next > nonce {
            println!("included in a block: the account's nonce is now {next}");
            return Ok(());
        }
    }
    Err("not included after 2 minutes; check the explorer, or run `balance`".into())
}

async fn run(cli: Cli) -> Res<()> {
    match cli.cmd {
        Cmd::New { scheme, out } => {
            let scheme: Scheme = scheme.into();
            let phrase = Zeroizing::new(incentium_pq_crypto::wallet::generate_mnemonic()?);
            let kp = Keypair::from_mnemonic(scheme, &phrase)?;
            println!("scheme:  {}", scheme.name());
            println!("address: {}", ss58(&kp.account()));
            match out {
                Some(path) => {
                    write_wallet(&path, scheme, &phrase, &kp)?;
                    println!("wallet:  {} (mode 0600)", path.display());
                    println!("\nWrite down the 24 words in the file on paper and keep them offline.");
                    println!("Anyone with the words controls the account. Note the scheme too: {}.", scheme_name(scheme));
                }
                None => {
                    println!("\nmnemonic (write it down, keep it offline, never share it):\n{}", *phrase);
                    println!("\nscheme to restore with: {}", scheme_name(scheme));
                }
            }
        }
        Cmd::Restore { scheme, out } => {
            let phrase = Zeroizing::new(
                std::env::var("INCENTIUM_PQ_MNEMONIC").map_err(|_| "set INCENTIUM_PQ_MNEMONIC to the 24 words")?,
            );
            let scheme: Scheme = scheme.into();
            let kp = Keypair::from_mnemonic(scheme, &phrase)?;
            write_wallet(&out, scheme, &phrase, &kp)?;
            println!("address: {}\nwallet:  {} (mode 0600)", ss58(&kp.account()), out.display());
        }
        Cmd::Address { key } => {
            let kp = load_key(&key)?;
            match locked_target(&key)? {
                Some(account) => {
                    println!("{}", ss58(&account));
                    eprintln!("locked account, signed with {} key of {}", kp.scheme().name(), ss58(&kp.account()));
                }
                None => {
                    println!("{}", ss58(&kp.account()));
                    eprintln!("scheme {}, account 0x{}", kp.scheme().name(), hex::encode(kp.account()));
                }
            }
        }
        Cmd::Balance { key, net } => {
            let kp = load_key(&key)?;
            let locked = locked_target(&key)?;
            let account = locked.unwrap_or_else(|| kp.account());
            let chain = Chain::connect(&net.rpc).await?;
            let (free, reserved, frozen, nonce) = chain.account(&account).await?;
            println!("address:  {} ({})", ss58(&account), kp.scheme().name());
            println!("free:     {}", fmt_ict(free));
            if reserved > 0 || frozen > 0 {
                println!("reserved: {}   frozen: {}", fmt_ict(reserved), fmt_ict(frozen));
            }
            println!("nonce:    {nonce}");
            match chain.locked_to(&account).await? {
                Some(_) => match chain.check_locked_to(&account, &kp).await {
                    Ok(()) => println!("locked:   yes, to this wallet's key (ordinary signatures refused)"),
                    Err(_) => println!("locked:   yes, to ANOTHER key"),
                },
                None if locked.is_some() => println!("locked:   no (see lock-call)"),
                None => {}
            }
            let on = chain.pq_enabled().await?;
            println!("post-quantum transactions on this chain: {}", if on { "on" } else { "OFF" });
        }
        Cmd::Transfer { key, net, send: opts, to, amount, all, allow_death } => {
            let kp = load_key(&key)?;
            let locked = locked_target(&key)?;
            let chain = Chain::connect(&net.rpc).await?;
            let dest = parse_ss58(&to)?;
            let call = if all {
                println!("sending: everything to {to}");
                transfer_all_call(&dest, false) // keep_alive = false: empties the account
            } else {
                let value = parse_amount(amount.as_deref().unwrap_or_default())?;
                println!("sending: {} to {to}", fmt_ict(value));
                transfer_call(&dest, value, !allow_death)
            };
            send(&chain, &kp, locked, call, &opts).await?;
        }
        Cmd::SendCall { key, net, send: opts, call } => {
            let kp = load_key(&key)?;
            let locked = locked_target(&key)?;
            let chain = Chain::connect(&net.rpc).await?;
            send(&chain, &kp, locked, hex_bytes(&call)?, &opts).await?;
        }
        Cmd::LockCall { key, net } => {
            let kp = load_key(&key)?;
            let account = locked_target(&key)?.ok_or("give the existing account to lock with --account")?;
            let chain = Chain::connect(&net.rpc).await?;
            if !chain.pq_enabled().await? {
                return Err("post-quantum transactions are switched off on this chain; locking is not possible yet".into());
            }
            if chain.locked_to(&account).await?.is_some() {
                return Err(format!("{} is already locked (to change the key, use rotate)", ss58(&account)));
            }
            let call = lock_call(&kp, &account, &chain.genesis().await?)?;
            let hex = format!("0x{}", hex::encode(&call));
            println!("Locks {} to this wallet's {} key ({}).", ss58(&account), kp.scheme().name(), ss58(&kp.account()));
            println!("AFTER THIS, ORDINARY SIGNATURES (Talisman, Ledger, seed phrase) NO LONGER WORK FOR THIS ACCOUNT.");
            println!("Only this wallet's 24 words can move its ICT. Check that you have them on paper first.\n");
            println!("Send this call from {} (Talisman, SubWallet or polkadot.js):", ss58(&account));
            println!("{hex}\n");
            let rpc = net.rpc.replacen("http://", "ws://", 1).replacen("https://", "wss://", 1);
            println!("polkadot.js Apps: https://polkadot.js.org/apps/?rpc={rpc}#/extrinsics/decode/{hex}");
            println!("Then check with: incentium-pq-wallet balance --wallet ... --account {} --rpc ...", ss58(&account));
        }
        Cmd::Rotate { key, net, send: opts, new_wallet } => {
            let kp = load_key(&key)?;
            let account = locked_target(&key)?.ok_or("give the locked account with --account")?;
            let new_kp = load_wallet_file(&new_wallet)?;
            let chain = Chain::connect(&net.rpc).await?;
            let call = rotate_call(&new_kp, &account, &chain.genesis().await?)?;
            println!("rotating {} to the {} key of {}", ss58(&account), new_kp.scheme().name(), new_wallet.display());
            send(&chain, &kp, Some(account), call, &opts).await?;
        }
    }
    Ok(())
}

#[tokio::main(flavor = "current_thread")]
async fn main() {
    if let Err(e) = run(Cli::parse()).await {
        eprintln!("error: {e}");
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn amounts() {
        assert_eq!(parse_amount("1").unwrap(), 1_000_000_000);
        assert_eq!(parse_amount("1.5").unwrap(), 1_500_000_000);
        assert_eq!(parse_amount("0.000000001").unwrap(), 1);
        assert_eq!(parse_amount(".25").unwrap(), 250_000_000);
        assert!(parse_amount("0").is_err());
        assert!(parse_amount("1.0000000001").is_err());
        assert!(parse_amount("abc").is_err());
        assert_eq!(fmt_ict(1_500_000_000), "1.5 ICT");
        assert_eq!(fmt_ict(2_000_000_000), "2 ICT");
    }

    #[test]
    fn era_matches_sp_runtime() {
        use polkadot_sdk::sp_runtime::generic::Era;
        for current in [0u64, 1, 63, 64, 1000, 123_456, 9_999_999] {
            let era = Era::mortal(ERA_PERIOD, current);
            assert_eq!(era.encode(), incentium_pq_crypto::tx::mortal_era(ERA_PERIOD, current).to_vec(), "{current}");
            assert_eq!(era.birth(current), era_birth(ERA_PERIOD, current), "{current}");
        }
    }

    #[test]
    fn addresses_roundtrip() {
        let a = [0x11u8; 32];
        assert_eq!(parse_ss58(&ss58(&a)).unwrap(), a);
        assert!(ss58(&a).starts_with('5'));
    }

    /// The bytes this tool sends are decoded, validated and applied by the real runtime.
    #[test]
    fn extrinsic_is_accepted_by_the_runtime() {
        use codec::Decode;
        use incentium_runtime::{
            Balances, Executive, Runtime, RuntimeGenesisConfig, System,
            UncheckedExtrinsic, UNIT, VERSION,
        };
        use polkadot_sdk::{frame_support, frame_system, sp_io};
        // The development preset, merged over the default genesis as the node does.
        fn merge(a: &mut Value, b: Value) {
            match (a, b) {
                (Value::Object(a), Value::Object(b)) => {
                    for (k, v) in b {
                        merge(a.entry(k).or_insert(Value::Null), v);
                    }
                }
                (a, b) => *a = b,
            }
        }
        let patch: Value = serde_json::from_slice(
            &incentium_runtime::genesis_config_presets::get_preset(&"development".into()).unwrap(),
        )
        .unwrap();
        let mut full = serde_json::to_value(RuntimeGenesisConfig::default()).unwrap();
        merge(&mut full, patch);
        let mut ext = sp_io::TestExternalities::default();
        ext.execute_with(|| {
            frame_support::genesis_builder_helper::build_state::<RuntimeGenesisConfig>(
                serde_json::to_vec(&full).unwrap(),
            )
            .unwrap();
            System::initialize(&1, &Default::default(), &Default::default());

            for scheme in [Scheme::MlDsa65, Scheme::Falcon512] {
                let phrase = incentium_pq_crypto::wallet::generate_mnemonic().unwrap();
                let kp = Keypair::from_mnemonic(scheme, &phrase).unwrap();
                let who = polkadot_sdk::sp_runtime::AccountId32::from(kp.account());
                frame_support::assert_ok!(Balances::force_set_balance(
                    frame_system::RawOrigin::Root.into(),
                    who.clone().into(),
                    10 * UNIT
                ));
                let bob = [0x22u8; 32];
                let call = transfer_call(&bob, 2 * UNIT, true);
                let genesis: [u8; 32] = System::block_hash(0).into();
                let state = ChainState {
                    spec_version: VERSION.spec_version,
                    transaction_version: VERSION.transaction_version,
                    genesis,
                    number: 0,
                    birth_hash: genesis,
                };
                let xt = build_extrinsic(&kp, &call, 0, 0, &state, None).unwrap();
                let uxt = UncheckedExtrinsic::decode(&mut &xt[..]).unwrap();
                frame_support::assert_ok!(Executive::apply_extrinsic(uxt).unwrap());
                assert_eq!(
                    Balances::free_balance(polkadot_sdk::sp_runtime::AccountId32::from(bob)),
                    2 * UNIT
                );
                assert_eq!(frame_system::Pallet::<Runtime>::account_nonce(&who), 1);
                // Lock an existing account (Alice-like, ordinary key) with `lock_call`, then act
                // for it with `build_extrinsic(.., Some(account))`.
                let existing = [0x40u8 + scheme.id(); 32];
                let existing_id = polkadot_sdk::sp_runtime::AccountId32::from(existing);
                frame_support::assert_ok!(Balances::force_set_balance(
                    frame_system::RawOrigin::Root.into(),
                    existing_id.clone().into(),
                    10 * UNIT
                ));
                let call_bytes = lock_call(&kp, &existing, &genesis).unwrap();
                let lock = incentium_runtime::RuntimeCall::decode(&mut &call_bytes[..]).unwrap();
                {
                    use polkadot_sdk::sp_runtime::traits::Dispatchable;
                    frame_support::assert_ok!(
                        lock.dispatch(incentium_runtime::RuntimeOrigin::signed(existing_id.clone()))
                    );
                }
                let xt = build_extrinsic(&kp, &call, 0, 0, &state, Some(existing)).unwrap();
                let uxt = UncheckedExtrinsic::decode(&mut &xt[..]).unwrap();
                frame_support::assert_ok!(Executive::apply_extrinsic(uxt).unwrap());
                assert_eq!(
                    Balances::free_balance(polkadot_sdk::sp_runtime::AccountId32::from(bob)),
                    4 * UNIT
                );
                assert_eq!(frame_system::Pallet::<Runtime>::account_nonce(&existing_id), 1);
                // Clean up for the next scheme.
                frame_support::assert_ok!(Balances::force_set_balance(
                    frame_system::RawOrigin::Root.into(),
                    polkadot_sdk::sp_runtime::AccountId32::from(bob).into(),
                    0
                ));
            }
        });
    }
}
