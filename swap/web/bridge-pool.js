// Shared by /bridge/ and /pool/: fills in the links from /links.js, the deposit-address tool and the
// "add network" buttons. Empty links show "opens soon".
(function () {
  "use strict";
  var L = window.ICT_LINKS || {};
  var $ = function (id) { return document.getElementById(id); };
  var esc = function (s) { return String(s == null ? "" : s).replace(/[&<>"']/g, function (c) { return { "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" }[c]; }); };
  document.querySelectorAll(".cap").forEach(function (e) { if (L.capPerDay) e.textContent = L.capPerDay; });
  var isPool = location.pathname.indexOf("/pool") === 0;

  var hero = $("hero");
  if (hero) {
    var h = "";
    if (isPool) {
      h = L.pool ? '<a class="big" href="' + esc(L.pool) + '" target="_blank" rel="noopener">Trade ICT on Aero</a>'
                 : '<span class="soon"><b>The pool has not been opened yet.</b> This page explains how it will work; the link appears here when it is live.</span>';
      if (L.poolLiquidity) h += '<a class="alt" href="' + esc(L.poolLiquidity) + '" target="_blank" rel="noopener">Add liquidity</a>';
      if (L.poolChart) h += '<a class="alt" href="' + esc(L.poolChart) + '" rel="noopener">Price chart</a>';
      h += '<a class="alt" href="/bridge/">Get ICT onto Base</a>';
    } else {
      h = L.bridge ? '<a class="big" href="' + esc(L.bridge) + '" rel="noopener">Open the bridge (Beta)</a>'
                   : '<span class="soon"><b>The bridge opens soon.</b> You can practise on the test network now with free test ICT.</span>';
      if (L.testnetBridge) h += '<a class="alt" href="' + esc(L.testnetBridge) + '" rel="noopener">Practise on testnet</a>';
    }
    hero.innerHTML = h;
  }

  var tok = $("tok");
  if (tok) {
    tok.innerHTML = L.ictOnBase
      ? '<b>ICT on Base:</b> <span class="mono">' + esc(L.ictOnBase) + '</span> <button class="copy" data-copy="' + esc(L.ictOnBase) + '">Copy</button><br><span class="muted">Symbol ICT, 18 decimals.</span>'
      : '<b>ICT on Base:</b> the address is published here when the bridge opens.' +
        (L.testnetIctOnBase ? '<br><span class="muted">Testnet (Base Sepolia): <span class="mono">' + esc(L.testnetIctOnBase) + '</span></span>' : "");
  }
  var fi = $("f-ict"), fp = $("f-pool");
  if (fi) fi.innerHTML = L.ictOnBase ? '<span class="mono">' + esc(L.ictOnBase) + '</span> <button class="copy" data-copy="' + esc(L.ictOnBase) + '">Copy</button>' : "published when the bridge opens";
  if (fp) fp.innerHTML = L.pool ? '<a href="' + esc(L.pool) + '" target="_blank" rel="noopener">Trade on Aero</a>' + (L.poolLiquidity ? ' · <a href="' + esc(L.poolLiquidity) + '" target="_blank" rel="noopener">Pool on Aero</a>' : "") : "not opened yet";
  document.addEventListener("click", function (e) {
    var b = e.target.closest && e.target.closest("button[data-copy]");
    if (!b) return;
    navigator.clipboard.writeText(b.getAttribute("data-copy")).then(function () { b.textContent = "Copied"; }, function () {});
  });

  // Add networks to MetaMask.
  function addChain(p, btn) {
    if (!window.ethereum) { alertBox(btn, "No browser wallet found. Install MetaMask first."); return; }
    window.ethereum.request({ method: "wallet_addEthereumChain", params: [p] })
      .then(function () { btn.textContent = "Added ✓"; }, function (e) { alertBox(btn, (e && e.message) || "Not added."); });
  }
  function alertBox(btn, t) { btn.title = t; btn.textContent = "Not added"; }
  var ai = $("add-inc"), ab = $("add-base");
  if (ai) ai.onclick = function () { addChain({ chainId: "0x6898c", chainName: "Incentium", nativeCurrency: { name: "Incentium", symbol: "ICT", decimals: 18 }, rpcUrls: ["https://evm.incentium.org"] }, ai); };
  if (ab) ab.onclick = function () { addChain({ chainId: "0x2105", chainName: "Base", nativeCurrency: { name: "Ether", symbol: "ETH", decimals: 18 }, rpcUrls: ["https://mainnet.base.org"], blockExplorerUrls: ["https://basescan.org"] }, ab); };

  // Deposit address: a MetaMask (0x) account's native Incentium account is the 20 bytes followed by
  // twelve 0xEE bytes; ICT sent there from a 5… wallet shows up in MetaMask.
  var go = $("eth-go");
  if (go) go.onclick = function () {
    var out = $("eth-out"), msg = $("eth-msg"), v = $("eth-in").value.trim();
    out.hidden = true; msg.textContent = ""; msg.className = "msg";
    if (!/^0x[0-9a-fA-F]{40}$/.test(v)) { msg.textContent = "That is not a 0x address (0x followed by 40 characters)."; msg.className = "msg bad"; return; }
    if (!window.Polka) { msg.textContent = "The page could not load its address tool. Reload and try again."; msg.className = "msg bad"; return; }
    var acc = new Uint8Array(32).fill(0xee); acc.set(window.Polka.hexToU8a(v), 0);
    var ss58 = window.Polka.encodeAddress(acc, 42);
    out.innerHTML = "<b>Your deposit address on Incentium:</b><br><span class=\"mono\">" + esc(ss58) + "</span> <button class=\"copy\" data-copy=\"" + esc(ss58) + "\">Copy</button>" +
      "<br><span class=\"muted\">Send ICT here from Talisman, SubWallet or Nova. It belongs to your MetaMask account " + esc(v.slice(0, 6) + "…" + v.slice(-4)) + ". Send 1 ICT first.</span>";
    out.hidden = false;
  };
})();
