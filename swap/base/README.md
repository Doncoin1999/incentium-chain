# IncentiumSwap (Base)

USDC side of ICT <-> USDC atomic swaps (Incentium Swap Technical Specification v0.1, Section 6).
No owner, no upgrade; a pause guardian can stop new orders, reservations and locks, never
claims, refunds or cancellations.

    forge install foundry-rs/forge-std --no-git   # once; lib/ is not committed
    forge test

Fixed in this version: no fee, no order size limit (the 100 / 1,000 / 5,000 ICT caps were
removed on 30 Nov 2026), at most 16 fills and 3 open reservations per order, order lifetime up
to 24 h, reservation 19 h, lock up to 12 h, minimum fill 5 USDC.

Hashes are SHA-256 of a 32-byte secret, the same on both chains (test vector in the tests).
