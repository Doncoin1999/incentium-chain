// Signing page for the owners of the bridge Safe (Safe 1.4.1, 2-of-3) on the Incentium EVM.
// Requests travel between owners as text: "ICTSAFE1:" + base64(JSON). Every signature is an EIP-712
// SafeTx signature; the page recomputes the hash on chain and checks each signer before sending.
"use strict";
(() => {
const E = ethers;
const NETS = {
  mainnet: { chainId: 428428, name: "Incentium", rpc: "https://evm.incentium.org" },
  testnet: { chainId: 20261118, name: "Incentium testnet", rpc: "https://evm-testnet.incentium.org" },
};
const Q = new URLSearchParams(location.search);
if (Q.get("rpc") && Q.get("chain")) NETS.custom = { chainId: +Q.get("chain"), name: "Custom", rpc: Q.get("rpc") };
const ZERO = E.ZeroAddress;
const SAFE_ABI = [
  "function getOwners() view returns (address[])", "function getThreshold() view returns (uint256)",
  "function nonce() view returns (uint256)", "function VERSION() view returns (string)",
  "function getTransactionHash(address,uint256,bytes,uint8,uint256,uint256,uint256,address,address,uint256) view returns (bytes32)",
  "function execTransaction(address,uint256,bytes,uint8,uint256,uint256,uint256,address,address,bytes) payable returns (bool)",
  "function swapOwner(address,address,address)", "function changeThreshold(uint256)",
];
const CAP_ABI = ["function maxCapacity() view returns (uint256)", "function calculateCurrentLevel() view returns (uint256)",
  "function owner() view returns (address)", "function setRefillRate(uint256) returns (uint256)", "function DURATION() view returns (uint256)"];
const IFACE = new E.Interface([...SAFE_ABI, ...CAP_ABI, "function transferOwnership(address)"]);
const TYPES = { SafeTx: [
  { name: "to", type: "address" }, { name: "value", type: "uint256" }, { name: "data", type: "bytes" }, { name: "operation", type: "uint8" },
  { name: "safeTxGas", type: "uint256" }, { name: "baseGas", type: "uint256" }, { name: "gasPrice", type: "uint256" },
  { name: "gasToken", type: "address" }, { name: "refundReceiver", type: "address" }, { name: "nonce", type: "uint256" } ] };

const $ = (id) => document.getElementById(id);
const log = (m, bad) => { $("log").innerHTML = m ? `<span class="${bad ? "bad" : "ok"}">${m}</span>` : ""; };
const esc = (s) => String(s).replace(/[&<>"]/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;" })[c]);
const fmt = (wei) => Number(E.formatUnits(wei, 18)).toLocaleString("en-US", { maximumFractionDigits: 4 });
const short = (a) => a.slice(0, 6) + "…" + a.slice(-4);

let net, ro, owners = [], threshold = 0n, nonce = 0n, account = null, current = null;

// ---- setup ----
for (const k of ["net", "safe", "cap"]) if (Q.get(k)) $(k).value = Q.get(k);
if (NETS.custom) { const o = document.createElement("option"); o.value = "custom"; o.textContent = `Custom (chain ${NETS.custom.chainId})`; $("net").appendChild(o); $("net").value = "custom"; }

function addr(id) {
  const v = $(id).value.trim();
  if (!E.isAddress(v)) throw new Error(`${id === "safe" ? "Safe" : id === "cap" ? "Cap module" : "Address"}: not a valid 0x address`);
  return E.getAddress(v);
}
function safeC(runner) { return new E.Contract(addr("safe"), SAFE_ABI, runner || ro); }

async function load() {
  try {
    net = NETS[$("net").value];
    ro = new E.JsonRpcProvider(net.rpc, net.chainId, { staticNetwork: true, batchMaxCount: 1 });
    const s = safeC();
    if ((await ro.getCode(addr("safe"))) === "0x") throw new Error(`there is no contract at ${addr("safe")} on ${net.name} (chain ${net.chainId}). Check the network and the address.`);
    try { [owners, threshold, nonce] = await Promise.all([s.getOwners(), s.getThreshold(), s.nonce()]); }
    catch { throw new Error(`${addr("safe")} is a contract, but not a Safe.`); }
    owners = owners.map(E.getAddress);
    const rows = [["Safe", `<span class="mono">${esc(addr("safe"))}</span>`],
      ["Owners", owners.map((o) => `<div class="mono">${o}${account && o === account ? ' <span class="ok">(you)</span>' : ""}</div>`).join("")],
      ["Signatures needed", `${threshold} of ${owners.length}`], ["Next request number (nonce)", String(nonce)]];
    if ($("cap").value.trim()) {
      const c = new E.Contract(addr("cap"), CAP_ABI, ro);
      let mx, lvl, own;
      try { [mx, lvl, own] = await Promise.all([c.maxCapacity(), c.calculateCurrentLevel(), c.owner()]); }
      catch { throw new Error(`the cap module address ${addr("cap")} is not a cap module on ${net.name}. Leave that field empty until the bridge is deployed.`); }
      rows.push(["Daily cap now", `${fmt(mx)} ICT per 24 h`], ["Left in the cap right now", `${fmt(lvl)} ICT`],
        ["Cap module owner", E.getAddress(own) === addr("safe") ? '<span class="ok">the Safe ✓</span>' : `<span class="bad">${esc(own)} (not the Safe!)</span>`]);
    }
    $("info").innerHTML = rows.map(([a, b]) => `<tr><td>${a}</td><td>${b}</td></tr>`).join("");
    const keep = $("oldo").value;
    $("oldo").innerHTML = owners.map((o) => `<option value="${o}">${o}</option>`).join("");
    if (owners.includes(keep)) $("oldo").value = keep;
    log("");
    return true;
  } catch (e) { log("Could not load: " + (e.shortMessage || e.message), true); return false; }
}

async function connect() {
  if (!window.ethereum) return log("MetaMask was not found in this browser.", true);
  net = NETS[$("net").value];
  const hex = "0x" + net.chainId.toString(16);
  try {
    await ethereum.request({ method: "eth_requestAccounts" });
    try { await ethereum.request({ method: "wallet_switchEthereumChain", params: [{ chainId: hex }] }); }
    catch (e) {
      if (e.code !== 4902 && e?.data?.originalError?.code !== 4902) throw e;
      await ethereum.request({ method: "wallet_addEthereumChain", params: [{ chainId: hex, chainName: net.name, rpcUrls: [net.rpc],
        nativeCurrency: { name: "ICT", symbol: "ICT", decimals: 18 } }] });
    }
    const signer = await new E.BrowserProvider(window.ethereum).getSigner();
    account = E.getAddress(await signer.getAddress());
    if (!$("safe").value.trim()) { owners = []; $("who").innerHTML = `${short(account)} connected · <span class="bad">enter the Safe address and press Load</span>`; return; }
    if (!(await load())) { $("who").textContent = short(account) + " connected"; return; }
    const isOwner = owners.includes(account);
    $("who").innerHTML = `${short(account)} ${isOwner ? '<span class="ok">is an owner</span>' : '<span class="bad">is not an owner of this Safe</span>'}`;
  } catch (e) { log("MetaMask: " + (e.shortMessage || e.message), true); }
}
async function signer() {
  if (!account) await connect();
  const p = new E.BrowserProvider(window.ethereum);
  const n = await p.getNetwork();
  if (Number(n.chainId) !== net.chainId) throw new Error(`MetaMask is on chain ${n.chainId}, not ${net.chainId}. Press Connect MetaMask.`);
  return p.getSigner();
}

// ---- requests ----
function encode(r) { return "ICTSAFE1:" + btoa(unescape(encodeURIComponent(JSON.stringify(r)))); }
function decode(t) {
  t = t.trim();
  if (!t.startsWith("ICTSAFE1:")) throw new Error("This is not a bridge owner request (it should start with ICTSAFE1:).");
  return JSON.parse(decodeURIComponent(escape(atob(t.slice(9)))));
}
function txArgs(tx) { return [tx.to, tx.value, tx.data, tx.operation, tx.safeTxGas, tx.baseGas, tx.gasPrice, tx.gasToken, tx.refundReceiver]; }

function describe(r) {
  const tx = r.tx, safe = E.getAddress(r.safe);
  let p = null; try { p = IFACE.parseTransaction({ data: tx.data }); } catch {}
  if (tx.operation !== 0 || BigInt(tx.value) !== 0n) return { text: "Unusual request (delegate call or value)", risky: true };
  if (p?.name === "setRefillRate") return { text: `Set the daily cap to ${fmt(p.args[0])} ICT per 24 hours`, sub: `on contract ${tx.to}` };
  if (p?.name === "swapOwner" && E.getAddress(tx.to) === safe) return { text: `Replace owner ${p.args[1]} with ${p.args[2]}` };
  if (p?.name === "changeThreshold" && E.getAddress(tx.to) === safe) return { text: `Change the number of signatures needed to ${p.args[0]}`, risky: true };
  if (p?.name === "transferOwnership") return { text: `Hand ownership of contract ${tx.to} to ${p.args[0]}`, risky: true };
  return { text: `Other call to ${tx.to}`, sub: `data ${tx.data.slice(0, 74)}${tx.data.length > 74 ? "…" : ""}`, risky: true };
}

async function check(r) {   // recompute the hash on chain and verify every signature
  if (NETS[$("net").value].chainId !== r.chainId) {
    const k = Object.keys(NETS).find((k) => NETS[k].chainId === r.chainId);
    if (!k) throw new Error(`The request is for chain ${r.chainId}, which this page does not know.`);
    $("net").value = k;
  }
  $("safe").value = r.safe;
  if (!(await load())) throw new Error("Could not read the Safe.");
  const hash = await safeC().getTransactionHash(...txArgs(r.tx), r.tx.nonce);
  const domain = { chainId: r.chainId, verifyingContract: E.getAddress(r.safe) };
  if (E.TypedDataEncoder.hash(domain, TYPES, r.tx) !== hash) throw new Error("The request does not match the Safe's own hash. Do not sign it.");
  const good = {};
  for (const [who, sig] of Object.entries(r.sigs || {})) {
    const rec = E.getAddress(E.verifyTypedData(domain, TYPES, r.tx, sig));
    if (rec !== E.getAddress(who) || !owners.includes(rec)) throw new Error(`A signature in the request is not valid (${short(who)}). Do not sign it.`);
    good[rec] = sig;
  }
  return { hash, good };
}

async function show(r) {
  current = r;
  const { hash, good } = await check(r);
  r.sigs = good;
  const d = describe(r);
  $("vwhat").innerHTML = (d.risky ? '<span class="bad">⚠ </span>' : "") + esc(d.text) + (d.sub ? `<div style="font:15px var(--sans);color:var(--muted)">${esc(d.sub)}</div>` : "");
  const n = BigInt(r.tx.nonce);
  const status = n === nonce ? '<span class="ok">ready</span>' : n < nonce ? '<span class="bad">already used: this request was sent or replaced</span>' : `<span class="bad">waits for request ${nonce} first</span>`;
  $("vtab").innerHTML = [["Safe", `<span class="mono">${esc(r.safe)}</span>`], ["Request number", `${r.tx.nonce} (${status})`],
    ["Safe hash", `<span class="mono">${hash}</span>`], ["Made", esc(r.made || "")]].map(([a, b]) => `<tr><td>${a}</td><td>${b}</td></tr>`).join("");
  const have = Object.keys(good).length;
  $("vsigs").innerHTML = `<b>Signatures: ${have} of ${threshold}</b>` + owners.map((o) =>
    `<div class="sig mono">${good[o] ? "✓" : "·"} ${o}${o === account ? " (you)" : ""}</div>`).join("");
  $("view").classList.remove("hide");
  $("sign").disabled = n !== nonce || (account && !!good[account]);
  $("exec").disabled = n !== nonce || BigInt(have) < threshold;
  $("req").value = encode(r);
}

async function signReq(r) {
  const s = await signer();
  const me = E.getAddress(await s.getAddress());
  if (!owners.includes(me)) throw new Error(`${short(me)} is not an owner of this Safe. Switch account in MetaMask.`);
  const sig = await s.signTypedData({ chainId: r.chainId, verifyingContract: E.getAddress(r.safe) }, TYPES, r.tx);
  r.sigs = { ...(r.sigs || {}), [me]: sig };
  return r;
}

async function propose() {
  try {
    if (!(await load())) return;
    const a = $("action").value; let to, data;
    if (a === "cap") {
      const v = $("capv").value.trim().replace(/[\s,]/g, "");
      if (!/^\d+(\.\d+)?$/.test(v) || Number(v) <= 0) throw new Error("Write the new cap as a number of ICT, e.g. 10000.");
      const c = new E.Contract(addr("cap"), CAP_ABI, ro);
      const dur = await c.DURATION();
      const wei = E.parseUnits(v, 18) / dur * dur;
      to = addr("cap"); data = IFACE.encodeFunctionData("setRefillRate", [wei]);
    } else if (a === "swap") {
      const old = E.getAddress($("oldo").value), nu = addr("newo");
      if (owners.includes(nu)) throw new Error("The new address is already an owner.");
      const i = owners.indexOf(old), prev = i === 0 ? "0x0000000000000000000000000000000000000001" : owners[i - 1];
      to = addr("safe"); data = IFACE.encodeFunctionData("swapOwner", [prev, old, nu]);
    } else {
      to = addr("ct"); data = $("cd").value.trim();
      if (!E.isHexString(data) || data.length < 10) throw new Error("Call data must be hex starting with 0x.");
    }
    const tx = { to, value: "0", data, operation: 0, safeTxGas: "0", baseGas: "0", gasPrice: "0", gasToken: ZERO, refundReceiver: ZERO, nonce: nonce.toString() };
    let r = { v: 1, chainId: net.chainId, safe: addr("safe"), tx, sigs: {}, made: new Date().toISOString().slice(0, 16).replace("T", " ") + " UTC" };
    log("Check the signature request in MetaMask…");
    r = await signReq(r);
    await show(r);
    log("Signed. Copy the request and send it to a second owner (any channel: it holds no secrets).");
    $("cosign").scrollIntoView({ behavior: "smooth" });
  } catch (e) { log(e.shortMessage || e.message, true); }
}

async function execute() {
  try {
    const r = current; const { good } = await check(r);
    const signers = Object.keys(good).sort((x, y) => (BigInt(x) < BigInt(y) ? -1 : 1));
    if (BigInt(signers.length) < threshold) throw new Error("Not enough signatures yet.");
    const sigs = E.concat(signers.slice(0, Number(threshold)).map((a) => good[a]));
    const s = await signer();
    log("Confirm the transaction in MetaMask (you pay a small fee in ICT)…");
    const t = await safeC(s).execTransaction(...txArgs(r.tx), sigs);
    log("Sent, waiting for the block…");
    const rc = await t.wait();
    await load(); await show(r).catch(() => {});
    log(rc.status === 1 ? `Done ✓ Included in block ${rc.blockNumber}. Transaction ${rc.hash}` : "The transaction failed.", rc.status !== 1);
  } catch (e) { log(e.shortMessage || e.message, true); }
}

// ---- wiring ----
$("load").onclick = async () => { if (await load() && account) $("who").innerHTML = `${short(account)} ${owners.includes(account) ? '<span class="ok">is an owner</span>' : '<span class="bad">is not an owner of this Safe</span>'}`; };
$("connect").onclick = connect;
$("action").onchange = () => { for (const k of ["cap", "swap", "custom"]) $("f-" + k).classList.toggle("hide", $("action").value !== k); };
$("prop").onclick = propose;
$("open").onclick = async () => { try { await show(decode($("req").value)); log(""); } catch (e) { log(e.shortMessage || e.message, true); } };
$("copy").onclick = async () => { try { await navigator.clipboard.writeText($("req").value); log("Request copied."); } catch { $("req").select(); log("Select the text and copy it yourself."); } };
$("sign").onclick = async () => { try { log("Check the signature request in MetaMask…"); await show(await signReq(current)); log("Signed."); } catch (e) { log(e.shortMessage || e.message, true); } };
$("exec").onclick = execute;
if (window.ethereum) ethereum.on?.("accountsChanged", () => { account = null; $("who").textContent = ""; });
if ($("safe").value) load();
})();
