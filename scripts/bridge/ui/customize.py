#!/usr/bin/env python3
"""Turn a checkout of hyperlane-warp-ui-template (commit 916fd4a, the last before the
Universal Router Engine, which only knows routes in Hyperlane's own registry) into the ICT bridge page.

  python3 customize.py <warp-ui dir> --net testnet --inc-router 0x.. --base-router 0x.. --cap 5

Only our route is shown (whitelist []), only EVM wallets, ICT branding in teal, and a status card
that says plainly: open with caps, full audit pending.
"""
import argparse
import os
import re
import shutil

HERE = os.path.dirname(os.path.abspath(__file__))

NETS = {
    "testnet": dict(inc="incentiumtestnet", inc_name="Incentium Testnet", chain_id=20261118,
                    inc_rpc="https://evm-testnet.incentium.org", base="basesepolia",
                    base_name="Base Sepolia", is_testnet=True),
    "mainnet": dict(inc="incentium", inc_name="Incentium", chain_id=428428,
                    inc_rpc="https://evm.incentium.org", base="base", base_name="Base",
                    is_testnet=False),
}

TEAL = {25: "#D6EEF0", 50: "#C4E6E9", 100: "#9FD6DB", 200: "#74C2C9", 300: "#4AAEB7", 400: "#2595A0",
        500: "#0E7C86", 600: "#0C6C75", 700: "#0A5B63", 800: "#084B52", 900: "#063B40"}


def sub(path, old, new, count=1):
    s = open(path).read()
    if old not in s:
        raise SystemExit(f"{path}: pattern not found: {old[:60]!r}")
    open(path, "w").write(s.replace(old, new, count))


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("dir")
    ap.add_argument("--net", choices=NETS, required=True)
    ap.add_argument("--inc-router", required=True)
    ap.add_argument("--base-router", required=True)
    ap.add_argument("--cap", required=True, help="ICT per 24 h each way, as shown to users")
    a = ap.parse_args()
    n = NETS[a.net]
    d = a.dir
    c = lambda *p: os.path.join(d, *p)  # noqa: E731

    # chain metadata for Incentium (Base comes from the published registry)
    open(c("src/consts/chains.yaml"), "w").write(f"""---
{n['inc']}:
  chainId: {n['chain_id']}
  domainId: {n['chain_id']}
  name: {n['inc']}
  displayName: {n['inc_name']}
  protocol: ethereum
  isTestnet: {str(n['is_testnet']).lower()}
  rpcUrls:
    - http: {n['inc_rpc']}
  nativeToken:
    name: Incentium
    symbol: ICT
    decimals: 18
  blocks:
    confirmations: 1
    estimateBlockTime: 6
    reorgPeriod: 2
  logoURI: /ict-logo.svg
""")

    # our route only
    open(c("src/consts/warpRoutes.yaml"), "w").write(f"""---
tokens:
  - chainName: {n['inc']}
    standard: EvmHypNative
    decimals: 18
    symbol: ICT
    name: Incentium
    addressOrDenom: "{a.inc_router}"
    logoURI: /ict-logo.svg
    connections:
      - token: ethereum|{n['base']}|{a.base_router}
  - chainName: {n['base']}
    standard: EvmHypSynthetic
    decimals: 18
    symbol: ICT
    name: Incentium
    addressOrDenom: "{a.base_router}"
    logoURI: /ict-logo.svg
    connections:
      - token: ethereum|{n['inc']}|{a.inc_router}
options: {{}}
""")
    sub(c("src/consts/warpRouteWhitelist.ts"),
        "export const warpRouteWhitelist: Array<string> | null = null;",
        "export const warpRouteWhitelist: Array<string> | null = []; // ICT bridge: only the route in warpRoutes.yaml")

    cfg = c("src/consts/config.ts")
    s = open(cfg).read()
    s = s.replace("defaultOriginToken: 'ethereum-USDC'", f"defaultOriginToken: '{n['inc']}-ICT'")
    s = s.replace("defaultDestinationToken: 'base-USDC'", f"defaultDestinationToken: '{n['base']}-ICT'")
    s = re.sub(r"walletProtocols: \[[^\]]*\]", "walletProtocols: [ProtocolType.Ethereum]", s, count=1)
    s = re.sub(r"featuredChains: \[[^\]]*\]", f"featuredChains: ['{n['inc']}', '{n['base']}']", s, count=1)
    s = re.sub(r"featuredTokens: \[[^\]]*\]", f"featuredTokens: ['{n['inc']}-ICT', '{n['base']}-ICT']", s,
               count=1, flags=re.S)
    open(cfg, "w").write(s)

    app = c("src/consts/app.ts")
    sub(app, "export const APP_NAME = 'Hyperlane Warp UI Template';", "export const APP_NAME = 'ICT Bridge';")
    sub(app, "export const APP_DESCRIPTION = 'A DApp for Hyperlane Warp Route transfers';",
        "export const APP_DESCRIPTION = 'Move ICT between Incentium and Base (Hyperlane warp route)';")
    sub(app, "export const APP_URL = 'hyperlane-warp-template.vercel.app';",
        f"export const APP_URL = '{'bridge-testnet.incentium.org' if n['is_testnet'] else 'bridge.ict-swap.com'}';")

    # teal instead of purple
    tw = c("tailwind.config.js")
    s = open(tw).read()
    m = re.search(r"primary: \{\s*25: '#E2C4FC'.*?\n\s*\},", s, re.S)
    if not m:
        raise SystemExit("tailwind primary palette not found")
    pal = "primary: {\n" + "".join(f"          {k}: '{v}',\n" for k, v in TEAL.items()) + "        },"
    s = s[:m.start()] + pal + s[m.end():]
    open(tw, "w").write(s)

    # status card
    tip = c("src/components/tip/TipCard.tsx")
    sub(tip, "Bridge Tokens with Hyperlane Warp Routes!",
        "Testnet rehearsal: test ICT only" if n["is_testnet"] else "Open with caps; full audit pending")
    sub(tip, """Warp Routes make it easy to permissionlessly take your tokens interchain. Fork this template
        to get started!""",
        f"""Moves ICT between {n['inc_name']} and {n['base_name']}. At most {a.cap} ICT per 24 hours can cross
        in each direction; larger transfers wait until the limit allows them. Messages from Incentium
        need 2 of 3 independent validators; a guardian pauses the bridge if the books ever disagree.
        The configuration has had a short review, not a full audit: use small amounts.""")
    sub(tip, "href={links.github}", "href=\"https://incentium.org/trade-evm/\"")

    # logos
    for f in ("app-logo.svg", "app-name.svg", "app-title.svg"):
        shutil.copy(os.path.join(HERE, f), c("src/images/logos", f))
    shutil.copy(os.path.join(HERE, "app-logo.svg"), c("public", "ict-logo.svg"))
    print(f"customized {d} for {a.net}: {n['inc']} {a.inc_router} <-> {n['base']} {a.base_router}, cap {a.cap}")


if __name__ == "__main__":
    main()
