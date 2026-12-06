# Kvantesikre kontoer: implementering steg for steg (runtime 20)

Kort: runtime 20 legger til kvantesikre kontoer (ML-DSA-65 og Falcon-512). Hver eier velger selv:
ny kvantesikker konto, eller låse sin eksisterende konto til en kvantesikker nøkkel og beholde
adressen (`lock-call`). Testnettet først, så
mainnet med bryteren **av**, så påslag ved folkeavstemning. Vanlige kontoer og lommebøker berøres
ikke. Teknisk beskrivelse: [PQ-ACCOUNTS.md](PQ-ACCOUNTS.md). Brukerveiledning:
[PQ-WALLET-GUIDE.md](PQ-WALLET-GUIDE.md).

| Gren | Innhold | Brukes på |
| --- | --- | --- |
| `pq-testnet` | `testnet-spec18` + kvantesikre kontoer, spec 20 | testnet-serveren |
| `pq-mainnet` | mainnet runtime 19 (`bridge-mainnet-beta`) + kvantesikre kontoer, spec 20 | server A |

Alle kommandoene ligger i `scripts/upgrade-spec20-pq.sh`. Skriptet stopper og sier fra hvis noe
feiler; da sender du utskriften til Claude og gjør ingenting mer.

## Fase A – testnettet (testnet-serveren 85.190.108.120)

Kjør i `tmux`, fordi byggingen tar 30–60 minutter.

```bash
tmux new -s pq
cd ~/incentium-chain && git fetch origin pq-testnet && git show origin/pq-testnet:scripts/upgrade-spec20-pq.sh > ~/upgrade-spec20-pq.sh

# 1. Tester (NIST- og Falcon-vektorer, pallet, runtime, lommebokverktøy), wasm og lommebokverktøy
NET=testnet bash ~/upgrade-spec20-pq.sh build

# 2. Generalprøve på en kopi (Chopsticks-gaffel) av testnettet med den nye runtimen:
#    vanlige overføringer og Talisman-overføringer skal fortsatt virke, og en kvantesikker
#    overføring med ML-DSA-65 og med Falcon-512 skal gå gjennom.
NET=testnet bash ~/upgrade-spec20-pq.sh rehearse
#    Generalprøven låser også //Dave sin konto: vanlig signatur skal avvises, kvantesikker skal virke,
#    og et vanlig skript (substrate-interface) skal fortsatt kunne sende.
#    Se etter: REHEARSAL PASSED

# 3. Oppgrader testnettet (sudo set_code; spør før den sender)
NET=testnet bash ~/upgrade-spec20-pq.sh upgrade
#    Se etter: specVersion 20, blokker går fremover, "post-quantum transactions are OFF"

# 4. Slå på kvantesikre transaksjoner på testnettet (sudo)
NET=testnet bash ~/upgrade-spec20-pq.sh enable

# 5. Ekte prøve på testnettet: lager en ML-DSA-lommebok, du sender den 2 test-ICT, den sender 1 tilbake
NET=testnet bash ~/upgrade-spec20-pq.sh smoke
```

Får du ikke koden fra GitHub, bruk Forgejo:
`REMOTE=https://git.incentium.org/incentium/incentium-chain.git NET=testnet bash ~/upgrade-spec20-pq.sh build`.

### Sjekk etter oppgraderingen (de første dagene)

- explorer.incentium.org viser blokkene som før, og den kvantesikre overføringen med hendelsen
  `PqAccounts.Authorized`.
- Talisman: en vanlig overføring på testnettet går som før.
- MetaMask/eth-rpc på testnettet: en EVM-overføring virker, og eth-rpc-loggen viser ingen feil
  for blokken med den kvantesikre transaksjonen.
- Gebyret for en kvantesikker overføring er rundt 0,014 ICT (ML-DSA-65) eller 0,010 ICT
  (Falcon-512).

**Angre:** `python3 ~/pq_switch.py --url ws://127.0.0.1:9960 --key-file ~/incentium-testnet/secrets/operator.json off`
slår funksjonen av igjen. Saldoer blir liggende; kontoene kan brukes igjen når den slås på.

## Fase B – vekter (før mainnet slås på)

Ferdig 6. desember 2026. `bash ~/upgrade-spec20-pq.sh bench-build` på testnett-serveren, wasm-filen
kopiert til server A og målt der med `bash ~/upgrade-spec20-pq.sh bench`. Målt i wasm: ML-DSA-65
1,72 ms, Falcon-512 0,88 ms, låsing 0,49 ms. Vektene ligger i `pq-mainnet`; en kvantesikker
overføring koster da ca. 0,025 ICT (ML-DSA-65) eller 0,017 ICT (Falcon-512).

## Fase C – mainnet (bryteren forblir av)

Først når testnettet har gått uten feil en tid.

```bash
# På testnet-serveren (har Rust):
cd ~/incentium-chain && git fetch origin pq-mainnet && git show origin/pq-mainnet:scripts/upgrade-spec20-pq.sh > ~/upgrade-spec20-pq.sh
bash ~/upgrade-spec20-pq.sh build
bash ~/upgrade-spec20-pq.sh rehearse          # gaffel av mainnet; se etter REHEARSAL PASSED

# Kopier til server A (85.190.105.211):
scp ~/incentium-runtime-spec20-mainnet.wasm ~/upgrade_runtime_wasm.py ~/pq_switch.py ~/upgrade-spec20-pq.sh <bruker>@85.190.105.211:~/

# På server A:
bash ~/upgrade-spec20-pq.sh upgrade
#    Sammenlign sha256 med utskriften fra build. Se etter: specVersion 20, blokker går fremover,
#    "post-quantum transactions are OFF".
```

## Fase D – slå på mainnet

En styringsbeslutning. Mens sudo finnes (lanseringsperioden, til 1. januar 2027):

```bash
python3 ~/pq_switch.py --url ws://127.0.0.1:9946 --key-file ~/incentium-mainnet/secrets/operator.json on
```

Etter lanseringsperioden: lag folkeavstemningen på Root-sporet med kallet som skriptet skriver ut:

```bash
python3 ~/pq_switch.py --url wss://rpc.incentium.org --referendum on
```

Lagre `call data` som preimage og send inn folkeavstemningen på Root-sporet.

## Hva som er endret, og hva som ikke er det

- Nytt: pallet `PqAccounts` (indeks 47) med låsing av eksisterende kontoer, utvidelsesversjon 1
  for generelle transaksjoner, lommebokverktøyet `incentium-pq-wallet`, skript, dokumentasjon.
  Spec 20, `transaction_version` 4.
- Vanlige transaksjoner: de signerte bytene er uendret, men metadata får én ny utvidelse på null
  bytes (`RejectPqLocked`), slik som da EthSetOrigin kom i runtime 9. Generalprøven sjekker
  Talisman/Ledger-stil (metadata-hash på) og substrate-interface.
- Uendret: EVM-transaksjoner, broen, swappen.
- Miners og validatorer skal ikke låse kontoen neuron-programvaren signerer med ennå.
- Explorer-indekseren teller transaksjonene i en blokk med kvantesikre transaksjoner direkte, fordi
  substrate-interface ikke kan dekode dem; hendelsene vises som før. Oppdater indekseren på
  156.67.101.75 sammen med testnett-oppgraderingen.
