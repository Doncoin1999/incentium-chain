# @incentium/pq

Post-quantum accounts for the [Incentium](https://incentium.org) network (ICT) in JavaScript, via
WebAssembly. ML-DSA-65 (NIST FIPS 204) and Falcon-512 keys from a 24-word BIP-39 phrase, account
addresses, signed transactions ready for `author_submitExtrinsic`, and the proof that locks an
existing account to a post-quantum key. It is the code that signs on
[incentium.org/wallet/quantum](https://incentium.org/wallet/quantum/), built from the Rust crate
`incentium-pq-crypto` that the Incentium runtime's own tests check.

Keys stay in the page or process that created them. Call `free()` on a key when you are done.

## Use

```js
import init, { PqKey, generateMnemonic, transferCall, eraBirth } from "@incentium/pq";
await init();                                   // in browsers and bundlers (Node: import "@incentium/pq/node", no init)

const words = generateMnemonic();               // 24 words from crypto.getRandomValues
const key = new PqKey("ml-dsa-65", words);      // or "falcon-512"
key.account;                                    // 0x… 32 bytes; encode as SS58 with prefix 42

// a transfer of 1 ICT (9 decimals) to a 32-byte account, keep-alive
const call = transferCall("0x" + "22".repeat(32), "1000000000", true);

// read these from the node first (polkadot.js or raw JSON-RPC)
const { specVersion, transactionVersion } = await rpc("state_getRuntimeVersion");
const genesis = await rpc("chain_getBlockHash", [0]);
const best = parseInt((await rpc("chain_getHeader", [await rpc("chain_getFinalizedHead")])).number, 16);
const birth = await rpc("chain_getBlockHash", [eraBirth(best)]);
const nonce = await rpc("system_accountNextIndex", [ss58Address]);

const xt = key.extrinsic(call, nonce, specVersion, transactionVersion, genesis, best, birth, "");
await rpc("author_submitExtrinsic", [xt]);      // raw bytes: polkadot.js cannot encode format-5 extrinsics yet
key.free();
```

### Lock an existing account

```js
const lockCall = key.lockCall(existingAccountHex, genesis);   // pqAccounts.lockToPqKey(proof)
// sign and send lockCall with the account's ORDINARY key (Talisman, SubWallet, polkadot.js):
await api.tx(api.createType("Call", lockCall)).signAndSend(address, { signer });
// from then on, sign for that account with the post-quantum key:
key.extrinsic(call, nonce, specVersion, transactionVersion, genesis, best, birth, existingAccountHex);
```

`key.commitment` equals `pqAccounts.lockedTo(account).commitment` for an account locked to this key.
`key.rotateCall(account, genesis)` (made with the NEW key) moves a locked account to another key.

## Check your integration

`test-vectors.json` holds the accounts both schemes must derive from a fixed phrase. The network's
switch is `pqAccounts.enabled`; the testnet (`wss://testnet-rpc.incentium.org`) has it on.
Specification: [incentium.org/spec, section 20](https://incentium.org/spec/#20-post-quantum-accounts-runtime-20-module-pq-accounts).
Questions: mail@incentium.org.

## License

Apache-2.0.
