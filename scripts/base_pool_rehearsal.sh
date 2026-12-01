#!/usr/bin/env bash
# Rehearsal of "ICT to Base by the bridge, then a Uniswap v3 pool": testnet ICT on Base Sepolia
# (the Hyperlane synthetic token of the testnet warp route) paired with Circle's test USDC.
#
#   bash base_pool_rehearsal.sh status            balances of the test key on Base Sepolia
#   bash base_pool_rehearsal.sh bridge 20         send 20 test ICT from the Incentium testnet to Base Sepolia
#   bash base_pool_rehearsal.sh pool [price] [ict]  create the ICT/USDC pool (0.3 %) at <price> USDC per ICT
#                                                 and add full-range liquidity with <ict> ICT (default 0.5, 10)
#   bash base_pool_rehearsal.sh swap 1            swap 1 test USDC for ICT through the pool
#
# Uses the testnet deployer key in ~/evm-testkey.txt (never printed). Needs Base Sepolia ETH and test USDC
# on that key's address: https://faucet.circle.com (USDC) and a Base Sepolia ETH faucet.
set -euo pipefail
export PATH="$HOME/.foundry/bin:$HOME/hyperlane-cli/node_modules/.bin:$PATH"

RPC=${BASE_SEPOLIA_RPC:-https://sepolia.base.org}
USDC=0x036CbD53842c5426634e7929541eC2318f3dCF7e     # Circle test USDC, 6 decimals
ICT=0xb11ead252c103E41ab16240c15402FfE2bbDCbbC      # synthetic ICT of the testnet warp route, 18 decimals
FACTORY=0x4752ba5DBc23f44D87826276BF6Fd6b1C372aD24  # Uniswap v3 on Base Sepolia (developers.uniswap.org)
NPM=0x27F971cb582BF9E50F397e4d29a5C7A34f11faA2
ROUTER=0x94cC0AaC535CCDB3C01d6787D6413C739ae12bc4   # SwapRouter02
FEE=3000                                             # 0.3 %, tick spacing 60
PK=$(cat "$HOME/evm-testkey.txt")
ADDR=$(cast wallet address --private-key "$PK")

# Uniswap orders the pair by address: token0 is the lower one.
read -r T0 T1 < <(python3 -c "a,b='$USDC','$ICT'; print(*(sorted([a,b], key=lambda x:int(x,16))))")

bal() { cast call "$1" "balanceOf(address)(uint256)" "$2" --rpc-url "$RPC" | awk '{print $1}'; }
fmt() { python3 -c "print(f'{int($1)/10**$2:,.6f}')"; }
send() { cast send --rpc-url "$RPC" --private-key "$PK" "$@" >/dev/null; }

status() {
  echo "key           $ADDR"
  echo "ETH           $(cast balance "$ADDR" --ether --rpc-url "$RPC")"
  echo "test USDC     $(fmt "$(bal $USDC "$ADDR")" 6)"
  echo "test ICT      $(fmt "$(bal $ICT "$ADDR")" 18)"
  local pool; pool=$(cast call $FACTORY "getPool(address,address,uint24)(address)" "$T0" "$T1" $FEE --rpc-url "$RPC")
  echo "pool          $pool"
  if [ "$pool" != "0x0000000000000000000000000000000000000000" ]; then
    echo "pool USDC     $(fmt "$(bal $USDC "$pool")" 6)"
    echo "pool ICT      $(fmt "$(bal $ICT "$pool")" 18)"
    local sp; sp=$(cast call "$pool" "slot0()(uint160,int24,uint16,uint16,uint16,uint8,bool)" --rpc-url "$RPC" | head -1 | awk '{print $1}')
    python3 -c "
sp=int('$sp'); raw=(sp/2**96)**2            # token1 per token0, raw units
usdc0='$T0'.lower()=='$USDC'.lower()
ict_per_usdc = raw*1e6/1e18 if usdc0 else 1/(raw*1e18/1e6)
print(f'price         {1/ict_per_usdc:.6f} USDC per ICT')"
  fi
}

case "${1:-status}" in
  status) status ;;
  bridge)
    AMT=${2:?how many ICT}
    WEI=$(python3 -c "print(int(float('$AMT')*10**18))")
    HYP_KEY=$PK hyperlane warp send -w ICT/basesepolia-incentiumtestnet --origin incentiumtestnet \
      --destination basesepolia --amount "$WEI" --relay
    status ;;
  pool)
    PRICE=${2:-0.5}; LIQ_ICT=${3:-10}
    read -r SQRT A0 A1 < <(python3 - "$PRICE" "$LIQ_ICT" "$T0" "$USDC" <<'PY'
import sys
from decimal import Decimal, getcontext
getcontext().prec = 60
price, ict, t0, usdc = Decimal(sys.argv[1]), Decimal(sys.argv[2]), sys.argv[3].lower(), sys.argv[4].lower()
usdc_amt = int(ict * price * 10**6); ict_amt = int(ict * 10**18)
if t0 == usdc:   # token1/token0 = ICT raw per USDC raw
    raw = (Decimal(1) / price) * Decimal(10**18) / Decimal(10**6); a0, a1 = usdc_amt, ict_amt
else:            # token0 = ICT: USDC raw per ICT raw
    raw = price * Decimal(10**6) / Decimal(10**18); a0, a1 = ict_amt, usdc_amt
print(int(raw.sqrt() * Decimal(2**96)), a0, a1)
PY
)
    echo "creating the pool at $PRICE USDC per ICT (sqrtPriceX96 $SQRT)"
    send $NPM "createAndInitializePoolIfNecessary(address,address,uint24,uint160)" "$T0" "$T1" $FEE "$SQRT"
    send "$T0" "approve(address,uint256)" $NPM "$A0"
    send "$T1" "approve(address,uint256)" $NPM "$A1"
    DL=$(( $(date +%s) + 1200 ))
    echo "adding full-range liquidity: $A0 of token0, $A1 of token1"
    send $NPM "mint((address,address,uint24,int24,int24,uint256,uint256,uint256,uint256,address,uint256))" \
      "($T0,$T1,$FEE,-887220,887220,$A0,$A1,0,0,$ADDR,$DL)"
    status ;;
  swap)
    AMT=${2:-1}; IN=$(python3 -c "print(int(float('$AMT')*10**6))")
    send $USDC "approve(address,uint256)" $ROUTER "$IN"
    echo "swapping $AMT test USDC for ICT"
    send $ROUTER "exactInputSingle((address,address,uint24,address,uint256,uint256,uint160))" \
      "($USDC,$ICT,$FEE,$ADDR,$IN,0,0)"
    status ;;
  *) echo "usage: $0 status | bridge <ICT> | pool [price] [ict] | swap [usdc]"; exit 1 ;;
esac
