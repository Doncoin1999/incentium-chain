// Checks the arithmetic on incentium.org/mine/calculator against the SN0 rules (spec Section 5:
// work units T x Q x A x G, two thirds of the subnet pot to miners). Run: node scripts/test_mining_calculator.js
const fs = require("fs");
const path = require("path");
const assert = require("assert");

const page = fs.readFileSync(path.join(__dirname, "..", "site", "mine", "calculator", "index.html"), "utf8");
const lib = page.slice(page.indexOf("/*ic:lib*/"), page.indexOf("/*ic:endlib*/"));
const IC = new Function(lib + "\nreturn IC;")();
const close = (a, b, eps = 1e-6) => assert.ok(Math.abs(a - b) <= eps * Math.max(1, Math.abs(b)), `${a} != ${b}`);

// 7,200 ICT a day, 10 % to the fund, two thirds of the rest to miners.
close(IC.protocolPotPerDay(), 7200 * 0.9 * 0.666667);

// Equal G and equal uptime: a new miner among 3 gets a quarter of the pot.
close(IC.estimate(4320, 3 * 0.15, 0.15, 24), 1080);
// Half the hours: half the work units.
close(IC.estimate(4320, 3 * 0.15, 0.15, 12), 4320 * 0.075 / (0.45 + 0.075));
// No other miners: the whole pot. No hours: nothing.
close(IC.estimate(1000, 0, 1, 24), 1000);
assert.strictEqual(IC.estimate(1000, 5, 1, 0), 0);

// Sum of G: miners on a model that is not open count as the entry model.
const models = { "0": { name: "Qwen3.5-2B", g_ppm: 150000, status: "Open" }, "1": { name: "Qwen3.5-9B", g_ppm: 1000000, status: "Proposed" },
                 "2": { name: "Qwen3.5-27B", g_ppm: 3000000, status: "Open" } };
close(IC.gTotal({ "0": 4, "1": 2, "2": 1 }, models), 4 * 0.15 + 2 * 0.15 + 3);

// A computer runs its best open model at or below what it can hold.
assert.strictEqual(IC.runnable(models, 1), 0);
assert.strictEqual(IC.runnable(models, 2), 2);
assert.strictEqual(IC.runnable(models, 3), 2);

// /api/mining with a complete day of payouts: the measured pot is used.
const U = 1e9;
const net = IC.network({ models, registered: { "0": 3 }, miners_registered: 3, in_launch: true,
  windows: { "1d": { complete: true, days: 1, paid_total: String(3888 * U), miners_paid: 3,
                     by_model: { "0": { median: String(1296 * U) } } } } }, null);
assert.ok(net.measured && net.inLaunch);
close(net.pot, 3888); close(net.gOthers, 0.45); close(net.median, 1296);
// Before /api/mining exists: the miner count from /api/stats, the protocol pot, the genesis model list.
const old = IC.network(null, { miners: 3, launch: { in_launch: false } });
assert.ok(!old.measured && !old.inLaunch && old.miners === 3);
close(old.pot, IC.protocolPotPerDay()); close(old.gOthers, 0.45);
assert.strictEqual(old.models["0"].name, "Qwen3.5-2B");

// Money: 10 ICT a day at $0.50, 100 W for 24 h at $0.25/kWh.
const m = IC.money(10, 0.5, 100, 24, 0.25);
close(m.monthIct, 300); close(m.usd, 150); close(m.power, 18); close(m.net, 132); close(m.breakEven, 0.06);

// Slipstream slot0 price. sqrtPriceX96 for 0.5 USDC per ICT with ICT (18 decimals) as token0 and
// USDC (6 decimals) as token1: raw price = 0.5 * 10^(6-18).
const sqrt = BigInt(Math.round(Math.sqrt(0.5e-12) * 2 ** 96));
close(IC.poolPrice("0x" + sqrt.toString(16), 18, 6, true), 0.5, 1e-9);
// The same pool seen from the other side.
const inv = BigInt(Math.round(Math.sqrt(1 / 0.5e-12) * 2 ** 96));
close(IC.poolPrice("0x" + inv.toString(16), 6, 18, false), 0.5, 1e-9);
assert.strictEqual(IC.word("0x" + "00".repeat(31) + "2a" + "ff".repeat(32), 0), "0x" + "00".repeat(31) + "2a");

console.log("mining calculator: all checks passed");
