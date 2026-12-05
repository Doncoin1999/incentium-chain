# Vendored FIPS 204 (ML-DSA) in Incentium

This directory is a byte-for-byte copy of `vendor/fips204` from
[opentensor/subtensor](https://github.com/opentensor/subtensor), branch `release-487`
(commit `aff3463db`, 5 Nov 2026). Subtensor in turn vendors the published `fips204` 0.4.6
crate from <https://github.com/integritychain/fips204> (upstream commit
`8d456d989dce681233ef963d3c3306da8f76d7c7`). See `SUBTENSOR.md` for the changes Subtensor made:

- bounded rejection sampling during verification (fails closed instead of looping), and
- `PublicKey::verify_mu`, which lets the runtime stream a large transaction into the FIPS 204
  message representative instead of copying it.

Licenses: MIT OR Apache-2.0 (both files kept). Incentium makes no further changes here; the
Incentium-specific protocol (domains, account rule, transaction message) lives in
`primitives/pq-crypto`.

The NIST ACVP fixture `primitives/pq-crypto/tests/fixtures/nist-mldsa65.json` is the same
recorded subset; `cargo test -p incentium-pq-crypto --features signing` runs it.
