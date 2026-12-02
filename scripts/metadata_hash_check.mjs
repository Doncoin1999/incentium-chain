// Does the chain at <url> accept a transaction signed with CheckMetadataHash ON (mode 1), the way
// Talisman and Ledger sign? Meant for a Chopsticks fork (it gives //Alice 1,000 ICT there with
// dev_setStorage). Exit code 0 = accepted, 3 = rejected.
//
//   node metadata_hash_check.mjs ws://127.0.0.1:8000 [expected specVersion]
import { ApiPromise, WsProvider } from "@polkadot/api";
import { Keyring } from "@polkadot/keyring";
import { cryptoWaitReady } from "@polkadot/util-crypto";
import { u8aToHex } from "@polkadot/util";
import { merkleizeMetadata } from "@polkadot-api/merkleize-metadata";

const url = process.argv[2] || "ws://127.0.0.1:8000";
await cryptoWaitReady();
const provider = new WsProvider(url);
const api = await ApiPromise.create({ provider, noInitWarn: true });
const v = api.runtimeVersion;
console.log(`chain ${(await api.rpc.system.chain()).toString()}, specVersion ${v.specVersion}, transactionVersion ${v.transactionVersion}`);
const want = process.argv[3];
if (want && String(v.specVersion) !== want) {
  console.log(`  WRONG RUNTIME: expected specVersion ${want}; this is not the fork that was meant to be tested`);
  await api.disconnect(); process.exit(4);
}

const kr = new Keyring({ type: "sr25519", ss58Format: 42 });
const alice = kr.addFromUri("//Alice"), bob = kr.addFromUri("//Bob");
await provider.send("dev_setStorage", [{ System: { Account: [[[alice.address], { providers: 1, data: { free: "1000000000000" } }]] } }]);

const opaque = await api.call.metadata.metadataAtVersion(15);
const bytes = opaque.unwrap().toU8a(true);
const hash = u8aToHex(merkleizeMetadata(bytes, { decimals: 9, tokenSymbol: "ICT" }).digest());
console.log(`metadata hash (computed from the runtime's metadata, ICT, 9 decimals): ${hash}`);

async function send(label, opts) {
  const tx = api.tx.balances.transferKeepAlive(bob.address, 1_000_000_000n);
  try {
    await new Promise((resolve, reject) => {
      const t = setTimeout(() => reject(new Error("no block within 60 s")), 60000);
      tx.signAndSend(alice, opts, ({ status, dispatchError }) => {
        if (dispatchError) { clearTimeout(t); reject(new Error("dispatch error " + dispatchError.toString())); }
        if (status.isInBlock || status.isFinalized) { clearTimeout(t); resolve(); }
      }).catch((e) => { clearTimeout(t); reject(e); });
    });
    console.log(`  ${label}: ACCEPTED`);
    return true;
  } catch (e) {
    console.log(`  ${label}: REJECTED (${e.message.split("\n")[0]})`);
    return false;
  }
}

const off = await send("check off (mode 0, like scripts)", {});
const on = await send("check on  (mode 1, like Talisman/Ledger)", { mode: 1, metadataHash: hash });
await api.disconnect();
console.log(on && off ? "RESULT: OK, wallets with CheckMetadataHash can sign" : "RESULT: NOT OK");
process.exit(on && off ? 0 : 3);
