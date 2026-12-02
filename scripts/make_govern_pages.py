"""Make site/treasury/ and site/parameters/ from the governance page's shell (head styles, top bar,
footer and the shared chain library between /*ic:lib*/ and /*ic:endlib*/).

  python3 scripts/make_govern_pages.py && python3 scripts/sync_topbar.py
"""
import os
import re

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
gov = open(os.path.join(ROOT, "site/governance/index.html"), encoding="utf-8").read()

style = gov[gov.index("<style>"):gov.index("</style>") + len("</style>")]
topbar = gov[gov.index("<!-- ic:topbar -->"):gov.index("<!-- /ic:topbar -->") + len("<!-- /ic:topbar -->")]
footer = gov[gov.index("<!-- ic:footer -->"):gov.index("<!-- /ic:footer -->") + len("<!-- /ic:footer -->")]
lib = gov[gov.index("/*ic:lib*/"):gov.index("/*ic:endlib*/") + len("/*ic:endlib*/")]

EXTRA = """<style>
  .lvl { display: inline-block; font-size: 12.5px; border-radius: 10px; padding: 1px 9px; white-space: nowrap; border: 1px solid var(--line); color: var(--muted); }
  .lvl.p { color: #9fd0ff; border-color: #4a6d8f; }
  .lvl.x { color: var(--lamp); border-color: #8a6a35; }
  .lvl.r { color: #d6b3ff; border-color: #6b5590; }
  .lvl.c { color: var(--muted); }
  td.v { font-family: var(--mono); font-size: 14.5px; min-width: 150px; }
  td:first-child { min-width: 210px; }
  .levels { display: grid; grid-template-columns: repeat(auto-fit, minmax(240px, 1fr)); gap: 14px; }
  .levels .card { margin: 0; }
  .levels h3 { margin: 6px 0 6px; font: 600 17px/1.3 var(--sans); }
  .levels p { margin: 0; color: var(--muted); font-size: 15px; }
  .flow { display: grid; grid-template-columns: repeat(auto-fit, minmax(200px, 1fr)); gap: 14px; }
  .flow .card { margin: 0; }
  .flow b.big { display: block; }
</style>"""

COMMON_JS = r"""
  const testnet = new URLSearchParams(location.search).get("net") === "testnet";
  const RPCS = window.IctRpc ? IctRpc.list(testnet) : testnet ? ["wss://testnet-rpc.incentium.org"] : ["wss://rpc.incentium.org", "wss://rpc2.incentium.org"];
  if (window.IctRpc) IctRpc.refresh(testnet, RPCS);
  let rpcAt = 0, RPC = RPCS[0];
  const $ = (id) => document.getElementById(id);
  $("rpc-name").textContent = RPC;
  const K = IC.keys, D = IC.decode;
  const DAY = 7200;
  let ws, nextId = 1, pending = new Map(), busy = false, lastRun = 0;
  const call = (method, params) => new Promise((resolve, reject) => {
    const id = nextId++;
    pending.set(id, { resolve, reject });
    ws.send(JSON.stringify({ id, jsonrpc: "2.0", method, params }));
  });
  const get = (key) => call("state_getStorage", [key]);
  const esc = (s) => String(s).replace(/[&<>"']/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" }[c]));
  const ict = (x, d = 0) => IC.ict(x, d);
  const pct = (ppm, d = 1) => (ppm / 10000).toFixed(d).replace(/\.0+$/, "") + " %";
  const stat = (v, label) => `<div class="stat"><b>${v}</b><span>${label}</span></div>`;
  const u8 = (hex) => (hex ? new IC.Reader(hex).u8() : 0);
  const u32or = (hex, dflt) => (hex ? D.u32(hex) : dflt);
  async function safe(f, dflt = null) { try { return await f(); } catch (e) { return dflt; } }
  function connect() {
    try { ws = new WebSocket(RPC); } catch (e) { return down(); }
    let opened = false;
    ws.onopen = () => {
      opened = true;
      ws.send(JSON.stringify({ id: 0, jsonrpc: "2.0", method: "chain_subscribeNewHeads", params: [] }));
      refresh();
    };
    ws.onmessage = (m) => {
      const d = JSON.parse(m.data);
      if (d.id && pending.has(d.id)) {
        const p = pending.get(d.id); pending.delete(d.id);
        return d.error ? p.reject(d.error) : p.resolve(d.result);
      }
      if (d.params && d.params.result && d.params.result.number) refresh();
    };
    ws.onerror = down;
    ws.onclose = () => {
      for (const p of pending.values()) p.reject("closed"); pending.clear();
      if (!opened && RPCS.length > 1) {
        rpcAt = (rpcAt + 1) % RPCS.length; RPC = RPCS[rpcAt];
        $("rpc-name").textContent = RPC;
        return setTimeout(connect, rpcAt ? 1000 : 10000);
      }
      setTimeout(connect, 10000);
    };
  }
  function down() { $("status").textContent = "The chain cannot be reached right now. This page tries again every 10 seconds."; }
"""

# --------------------------------------------------------------------------------------------- treasury
TREASURY_MAIN = """<main class="wrap">
  <h1>Treasury &amp; bounties</h1>
  <p class="lede">The community fund belongs to the network. It fills up by itself from issuance, and it is spent only when a public vote says so. No person, company or key can spend it alone. Everything on this page is read straight from the chain.</p>
  <span class="status" id="status">Connecting to the chain…</span>

  <h2>Now</h2>
  <div class="stats" id="stats"></div>

  <h2>Where the money comes from</h2>
  <div class="flow">
    <div class="card"><span class="note">From issuance</span><b class="big" id="in-share">…</b><p class="note">of the issuance SN0 keeps goes to the fund every block. <span id="in-day"></span></p></div>
    <div class="card"><span class="note">From the endpoint pot</span><b class="big">The rest</b><p class="note">Whatever the public RPC and archive pot does not pay out to endpoints that pass their checks comes back to the fund.</p></div>
    <div class="card"><span class="note">From subnet auctions</span><b class="big">50 %</b><p class="note">Half of what a buyer pays for a subnet slot goes to the treasury; the other half is burned.</p></div>
  </div>
  <p class="note">Unspent funds are never burned: they stay in the fund.</p>

  <h2>How it is spent</h2>
  <div class="card">
    <ol class="how">
      <li><b>Someone proposes a spend</b> as a referendum: who gets how much, and why.</li>
      <li><b>ICT holders vote</b> from their own wallets. Up to 1,000 ICT goes on the <i>Small spender</i> track (up to 3 days of voting); larger amounts go on the <i>Treasurer</i> track (up to 7 days).</li>
      <li><b>If it passes,</b> the chain pays it by itself, at the next daily payout. A payout that has to be claimed lapses back to the fund if nobody claims it within 30 days.</li>
    </ol>
    <p class="note">The rules for each track (deposits, timings and how much approval and support are needed) are on the <a href="/governance/">Referenda</a> page and the <a href="/parameters/">Parameters</a> page.</p>
  </div>

  <h2>Bounties</h2>
  <p class="note">A bounty sets aside an amount for a clear purpose. A curator, approved by vote, pays it out in parts as the work gets done, and governance can replace the curator at any time.</p>
  <div class="card scroll" id="bounties"><p class="note">Waiting for the chain…</p></div>
  <div class="card notice">
    <h3>Two bounties written into the launch</h3>
    <p><b>Marketing, 25,000 ICT</b> and <b>exchange listing, up to 50,000 ICT</b>. The runtime creates and approves both by itself in the block that ends the launch period (1 January 2027). Their curator is a 2-of-3 multisig disclosed in the whitepaper. What they pay out shows up here as it happens.</p>
  </div>

  <h2>Propose a spend</h2>
  <div class="card">
    <ol class="how">
      <li>Write down what the money is for, how much, and the receiving account. Share it with the community first.</li>
      <li>Submit a referendum on the right track with a small, returnable submission deposit. The command-line tool <a href="https://git.incentium.org/incentium/incentium-chain/src/branch/main/scripts/governance.py">governance.py</a> or <a id="apps-ref" href="https://polkadot.js.org/apps/?rpc=wss://rpc.incentium.org#/referenda">polkadot.js apps</a> can do it.</li>
      <li>Someone places the decision deposit, and the vote starts. Follow it on the <a href="/governance/">Referenda</a> page.</li>
    </ol>
  </div>
  <p class="note">Data from <code id="rpc-name">wss://rpc.incentium.org</code>, read from the chain's storage. Any Incentium node gives the same answers. Add <code>?net=testnet</code> to the address to see the testnet.</p>
</main>"""

TREASURY_JS = r"""
(() => {
  if (typeof document === "undefined") return;
""" + COMMON_JS + r"""
  $("apps-ref").href = "https://polkadot.js.org/apps/?rpc=" + RPC + "#/referenda";
  const fund = new Uint8Array(32); fund.set(new TextEncoder().encode("modlict/fund"));
  async function refresh() {
    if (busy || Date.now() - lastRun < 30000) return;
    busy = true; lastRun = Date.now();
    try {
      const now = D.u32(await get(K.storageKey("System", "Number")));
      const treasury = D.accountFree(await get(K.storageKey("System", "Account", K.blake2_128concat(fund))));
      const fundShare = u32or(await get(K.storageKey("Emission", "FundShare")), 100000);
      const bpShare = u32or(await get(K.storageKey("Emission", "ValidatorShare")), 20000);
      const epShare = u32or(await get(K.storageKey("Emission", "EndpointShare")), 0);
      const halvings = u8(await get(K.storageKey("Emission", "Halvings")));
      const keep = Math.max(0, fundShare - bpShare - epShare);
      const perDay = (7200n * 1000000000n >> BigInt(halvings)) * BigInt(keep) / 1000000n;
      const launchDone = D.bool(await get(K.storageKey("Launch", "Done")));
      const spends = await safe(async () => D.u32(await get(K.storageKey("Treasury", "SpendCount"))), 0);
      const proposals = await safe(async () => D.u32(await get(K.storageKey("Treasury", "ProposalCount"))), 0);
      const bc = D.u32(await get(K.storageKey("Bounties", "BountyCount")));
      const rows = []; let active = 0;
      for (let i = 0; i < bc; i++) {
        const key = K.twox64concat(K.u32le(i));
        const b = await get(K.storageKey("Bounties", "Bounties", key));
        if (!b) continue;
        const d = D.text(await get(K.storageKey("Bounties", "BountyDescriptions", key)));
        const x = D.bounty(b);
        if (x.status !== "Proposed") active++;
        rows.push(`<tr><td>${i}</td><td>${esc(d)}</td><td class="num">${ict(x.value)}</td><td>${esc(x.status)}</td></tr>`);
      }
      $("status").innerHTML = `<b>${ict(treasury)} ICT</b> in the fund at block ${now.toLocaleString()}`;
      $("stats").innerHTML = [
        stat(ict(treasury), "ICT in the fund"),
        stat(`≈ ${ict(perDay)}`, "ICT a day in from issuance, today"),
        stat(pct(keep), "of SN0's issuance the fund keeps"),
        stat(spends + proposals, "treasury spends so far"),
        stat(active, "active bounties"),
      ].join("");
      $("in-share").textContent = pct(keep);
      $("in-day").textContent = `Today that is about ${ict(perDay)} ICT a day. SN0's ${pct(fundShare)} share for the fund also pays the block producers (${pct(bpShare)}) and the public RPC and archive nodes (up to ${pct(epShare)}); the fund keeps the rest.`;
      $("bounties").innerHTML = rows.length
        ? `<table><tr><th>#</th><th>Bounty</th><th class="num">ICT</th><th>Status</th></tr>${rows.join("")}</table>`
        : `<p class="note">${launchDone ? "No bounties yet." : "No bounties yet. The marketing and listing bounties are created when the launch period ends on 1 January 2027."}</p>`;
    } catch (e) {
      $("status").textContent = "Could not read the treasury from the chain right now.";
    } finally { busy = false; }
  }
  connect();
})();
"""

# --------------------------------------------------------------------------------------------- parameters
PARAMS_MAIN = """<main class="wrap">
  <h1>Parameters</h1>
  <p class="lede">These are the rules the network runs by, with today's values read straight from the chain. Next to each one: what it takes to change it. No person can change any of them alone.</p>
  <span class="status" id="status">Connecting to the chain…</span>

  <h2>Three levels of change</h2>
  <div class="levels">
    <div class="card"><span class="lvl p">Parameters track</span><h3>Settings from a fixed list</h3><p>A referendum: 7 days of voting, at least 60 % approval at the end, then 1 day before it takes effect. Only the settings on this list, each within its pallet's own limits.</p></div>
    <div class="card"><span class="lvl x">Protected track</span><h3>Rules that protect everyone</h3><p>A referendum with at least 75 % approval, then 30 days before it takes effect, so anyone who disagrees has time to react.</p></div>
    <div class="card"><span class="lvl r">Root track</span><h3>Everything else</h3><p>A runtime upgrade decided by referendum: 7 days of voting, at least 75 % approval at the end, then 7 days before it takes effect.</p></div>
  </div>

  <h2>Coin and issuance</h2>
  <div class="card scroll"><table id="t-coin"></table></div>

  <h2>Who gets the issuance</h2>
  <div class="card scroll"><table id="t-split"></table></div>

  <h2>Subnets</h2>
  <div class="card scroll"><table id="t-subnets"></table></div>

  <h2>Block producers and public nodes</h2>
  <div class="card scroll"><table id="t-nodes"></table></div>

  <h2>Treasury</h2>
  <div class="card scroll"><table id="t-treasury"></table></div>

  <h2>Voting tracks</h2>
  <div class="card scroll">
    <table>
      <tr><th>Track</th><th>What it can do</th><th class="num">Decision deposit</th><th>Timing</th><th>Needed to pass</th></tr>
      <tr><td>Root</td><td>Anything, including runtime upgrades</td><td class="num">100 ICT</td><td>1 day preparing, up to 7 days deciding, 1 day confirming, takes effect 7 days later</td><td>Approval 100 % → 75 %; support 50 % → 5 %</td></tr>
      <tr><td>Protected</td><td>Protected rules only (SN0's floor)</td><td class="num">100 ICT</td><td>1 day preparing, up to 7 days deciding, 1 day confirming, takes effect 30 days later</td><td>Approval 100 % → 75 %; support 50 % → 5 %</td></tr>
      <tr><td>Parameters</td><td>Settings from the fixed list on this page</td><td class="num">50 ICT</td><td>1 day preparing, up to 7 days deciding, 1 day confirming, takes effect 1 day later</td><td>Approval 100 % → 60 %; support 30 % → 3 %</td></tr>
      <tr><td>Treasurer</td><td>Spend from the fund, any amount</td><td class="num">10 ICT</td><td>1 day preparing, up to 7 days deciding, 1 day confirming, takes effect 1 day later</td><td>Approval 100 % → 50 %; support 25 % → 2 %</td></tr>
      <tr><td>Small spender</td><td>Spend up to 1,000 ICT</td><td class="num">1 ICT</td><td>4 hours preparing, up to 3 days deciding, 6 hours confirming, takes effect 1 day later</td><td>Approval 100 % → 50 %; support 10 % → 1 %</td></tr>
      <tr><td>Emergency</td><td>Only authorize a runtime upgrade that fixes a bug</td><td class="num">1,000 ICT</td><td>1 hour preparing, up to 2 days deciding, 3 hours confirming, takes effect 1 hour later</td><td>Approval 100 % → 90 %; support 50 % → 20 %</td></tr>
    </table>
    <p class="note">Approval is the share of aye votes; support is the aye votes as a share of all ICT. Both thresholds fall in a straight line over the decision period. Votes can be locked for longer to weigh more (conviction). Changing the tracks themselves takes the Root track.</p>
  </div>
  <p class="note">Data from <code id="rpc-name">wss://rpc.incentium.org</code>, runtime <span id="ver">…</span>. Values marked <span class="lvl c">in code</span> are fixed in the runtime and change only with a runtime upgrade (Root track). Add <code>?net=testnet</code> to the address to see the testnet.</p>
</main>"""

PARAMS_JS = r"""
(() => {
  if (typeof document === "undefined") return;
""" + COMMON_JS + r"""
  const L = { p: '<span class="lvl p">Parameters</span>', x: '<span class="lvl x">Protected</span>', r: '<span class="lvl r">Root</span>', c: '<span class="lvl c">in code</span> <span class="lvl r">Root</span>' };
  const row = (name, val, how, note) => `<tr><td>${name}${note ? `<small>${note}</small>` : ""}</td><td class="v">${val}</td><td>${how}</td></tr>`;
  const head = '<tr><th>Rule</th><th>Value now</th><th>Changed by</th></tr>';
  const days = (blocks) => { const d = blocks / DAY; return (Number.isInteger(d) ? d : d.toFixed(1)) + " days"; };
  const NA = "—";
  async function refresh() {
    if (busy || Date.now() - lastRun < 30000) return;
    busy = true; lastRun = Date.now();
    try {
      const now = D.u32(await get(K.storageKey("System", "Number")));
      const ver = await call("state_getRuntimeVersion", []);
      $("ver").textContent = ver.specVersion;
      const issued = D.u128(await get(K.storageKey("Emission", "TotalIssued")));
      const halvings = u8(await get(K.storageKey("Emission", "Halvings")));
      const fundShare = u32or(await get(K.storageKey("Emission", "FundShare")), 100000);
      const bpShare = u32or(await get(K.storageKey("Emission", "ValidatorShare")), 20000);
      const epShare = u32or(await get(K.storageKey("Emission", "EndpointShare")), 0);
      const floor = u32or(await get(K.storageKey("Consensus", "Sn0FloorPpm")), 500000);
      const auction = await safe(async () => D.auction(await call("state_call", ["SubnetRegistryApi_auction", "0x"])));
      const bp = await safe(async () => D.bpOverview(await call("state_call", ["BlockProducersApi_overview", "0x"])));
      const ep = await safe(async () => {
        const h = await get(K.storageKey("Endpoints", "CurrentParams"));
        if (!h) return { deposit: 100n * IC.UNIT, minScore: 90, capPpm: 100000 };
        const r = new IC.Reader(h); return { deposit: r.u128(), minScore: r.u8(), capPpm: r.u32() };
      });
      const reqReturn = u32or(await safe(() => get(K.storageKey("SubnetPools", "RequiredReturnPpm"))), 200000);
      const bonus = u32or(await safe(() => get(K.storageKey("SubnetPools", "NextBonusPpm"))), 500000);
      const perDay = 7200n * IC.UNIT >> BigInt(halvings);
      const sn0Rest = 1000000 - fundShare;

      $("status").innerHTML = `Runtime <b>${ver.specVersion}</b> at block ${now.toLocaleString()}`;
      $("t-coin").innerHTML = head + [
        row("Maximum supply", "21,000,000 ICT", L.c, "Never more ICT than this, ever."),
        row("Issuance today", `${ict(perDay)} ICT a day`, L.c, `7,200 ICT a day at the start, halving about every four years. Halvings so far: ${halvings}.`),
        row("Issued so far", `${ict(issued)} ICT`, "", "Read from the chain; grows every block."),
        row("Allocation to investors or the team", "none", L.c, "Every ICT is mined or earned. 100 ICT at genesis paid the first fees."),
      ].join("");
      $("t-split").innerHTML = head + [
        row("SN0's minimum share of all issuance", pct(floor), L.x, "As subnets open, SN0 never drops below this."),
        row("Fund's share of SN0's issuance", pct(fundShare), L.p, "Pays the block producers and the public nodes below; the community fund keeps the rest."),
        row("&nbsp;&nbsp;of which: block producers", pct(bpShare), L.p, "Plus all transaction fees."),
        row("&nbsp;&nbsp;of which: public RPC and archive nodes", epShare ? `up to ${pct(epShare)}` : "0 % (not switched on yet)", L.p, "Paid only to endpoints that pass their health checks."),
        row("&nbsp;&nbsp;of which: the community fund keeps", pct(Math.max(0, fundShare - bpShare - epShare)), L.p),
        row("SN0 miners and validators", `${pct(sn0Rest)} of SN0's issuance`, L.c, "Split by the SN0 rules: miners 2/3, validators 1/3."),
        row("Each new subnet", "miners 50 % · validators and stakers 38 % · owner 12 %", L.c),
      ].join("");
      $("t-subnets").innerHTML = head + [
        row("When Subnet 1 can open", "day 180 · 300 active miners · admin key gone and 3 referenda passed · Alpha live", L.c, "All four must hold; then it opens by itself. Progress on the Subnets page."),
        row("Number of subnet slots", auction ? `${auction.subnetCount} of ${auction.maxSubnets} used` : NA, L.p, "Rises by itself on an automatic ladder; governance can also raise it."),
        row("Time between new subnets", auction ? days(auction.minSpacing) : NA, L.p, "Never under 30 days."),
        row("Auction start price", auction ? `${ict(auction.startPrice)} ICT` : NA, L.c, "Subnet 1 starts at 50,000 ICT; later slots at 4 × the previous sale. Falls 25 % a day."),
        row("Auction floor", auction ? `${ict(auction.floor)} ICT` : NA, L.c, "1,000 ICT for SN1, lower for later slots."),
        row("Alpha pool: required return", pct(reqReturn, 0), L.p, "Used to set a new pool's start price."),
        row("Alpha bonus to participants", pct(bonus, 0) + " of daily Alpha", L.p, "The rest goes to the pool."),
      ].join("");
      $("t-nodes").innerHTML = head + [
        row("Block producer slots", bp ? String(bp.slots) : NA, L.p, bp ? `${bp.elected} elected now, ${bp.candidates} candidates.` : ""),
        row("Minimum bond to produce blocks", bp ? `${ict(bp.minValidatorBond)} ICT` : NA, L.p),
        row("Minimum to nominate", bp ? `${ict(bp.minNominatorBond)} ICT` : NA, L.p),
        row("Public endpoint deposit", ep ? `${ict(ep.deposit)} ICT` : NA, L.p, "Held while an RPC or archive endpoint is registered."),
        row("Endpoint health score for pay", ep ? `${ep.minScore} %` : NA, L.p),
        row("Most one owner can get from the endpoint pot", ep ? `${pct(ep.capPpm, 0)} a day` : NA, L.p),
      ].join("");
      $("t-treasury").innerHTML = head + [
        row("Burn of unspent funds", "0 %", L.c, "Nothing is burned; unspent funds stay in the fund."),
        row("Spend period", "1 day", L.c, "Approved spends are paid out once a day."),
        row("Time to claim a payout", "30 days", L.c),
        row("Small spends", "up to 1,000 ICT", L.c, "Faster track with lower thresholds."),
      ].join("");
    } catch (e) {
      $("status").textContent = "Could not read the parameters from the chain right now.";
    } finally { busy = false; }
  }
  connect();
})();
"""


def page(slug, title, desc, main, js):
    out = f"""<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>{title} · Incentium</title>
<link rel="icon" type="image/svg+xml" href="/brand/incentium-logo-white-on-black.svg">
<meta name="description" content="{desc}">
{style}
{EXTRA}
<script src="/assets/rpc.js"></script>
</head>
<body data-site="{slug}">
{topbar}
{main}
{footer}
<script>
{lib}
{js}
</script>
</body>
</html>
"""
    d = os.path.join(ROOT, "site", slug)
    os.makedirs(d, exist_ok=True)
    open(os.path.join(d, "index.html"), "w", encoding="utf-8").write(out)
    print("wrote site/%s/index.html" % slug)


page("treasury", "Treasury & bounties",
     "The Incentium community fund: what it holds, where the money comes from, how it is spent by vote, and its bounties, read straight from the chain.",
     TREASURY_MAIN, TREASURY_JS)
page("parameters", "Parameters",
     "The rules Incentium runs by, with today's values read from the chain, and what it takes to change each one.",
     PARAMS_MAIN, PARAMS_JS)
