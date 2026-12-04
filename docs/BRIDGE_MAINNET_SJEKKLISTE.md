# ICT-broen til Base: sjekkliste for åpning på mainnet (Beta)

Bestemt 3. desember 2026:

| | |
|---|---|
| Eier av broen | `0x01C65ac8CD7D32336b54dfEEFCC8b485607741Da` (ict-swap.com), nøkkelen aldri på en server; flyttes til en 2-av-3 Safe innen 30 dager, og før taket heves over 25 000 |
| Tak | 25 000 ICT per døgn hver vei |
| Validatorer | tre, alle drevet av deg, på hver sin server: server A, 156.67.101.75 og server C. 2 av 3 må signere |
| Retur fra Base | Hyperlanes egne validatorer for Base (3 av 5: Abacus Works, Zee Prime, Substance Labs, Luganodes, Enigma) |
| Vakt (guardian) og relayer | server C |
| Varsling | e-post til mail@incentium.org |
| Merking | «Beta: still being tested» |

Skriptet `scripts/bridge/bridge_mainnet.sh` gjør jobben. Kjør hvert steg i rekkefølge, og les det skriptet skriver
før du går videre. Stopper et steg med `error:`, ikke prøv å omgå det: send meg det som står (aldri en nøkkel).
Nøkler vises aldri på skjermen. De ligger i `~/bridge-mainnet/keys` på server C med tilgang bare for deg.

Tidsbruk: omtrent 2–3 timer i alt, det meste venting.

---

## Fase 0: forberedelser (du, før du starter)

1. **DNS hos Njalla:** A-record `evm-bridge.incentium.org` → `94.72.107.58` (server C).
   Og `bridge.ict-swap.com` → samme server som `bridge-testnet.incentium.org` i dag.
2. **Tre lagringsbøtter, én per validator**, der signaturene legges ut offentlig. Velg én av to:
   - **Google Cloud Storage** (console.cloud.google.com): tre bøtter med offentlig lesetilgang («allUsers»,
     rollen «Storage Object Viewer»), og tre tjenestekontoer som hver har rollen «Storage Object Admin» på bare sin
     egen bøtte. Last ned en JSON-nøkkel per tjenestekonto og kopier den til riktig server. Brukes med
     `validator-setup.sh gcs`.
   - **Amazon S3** (aws.amazon.com): tre bøtter med offentlig lesetilgang og en IAM-bruker per bøtte som bare kan
     skrive til sin egen. Brukes med `validator-setup.sh s3`.
   Nøkler skrives bare inn på serveren, aldri i en chat. Koster noen øre i måneden.
3. **E-postkonto som sender varsler**, for eksempel `bridge@incentium.org` hos e-postleverandøren din: du trenger
   SMTP-server, port, brukernavn og passord.
4. **Eier-lommeboka** `0x01C6…41Da`: på en Ledger, eller i en MetaMask som bare brukes til dette.
5. **Hent skriptene** på server C, server A og 156.67.101.75 (grenen med denne filen), eller kopier
   `scripts/bridge/` dit.
6. **eth-rpc på server C:** kopier `~/bin/eth-rpc` fra testnett-serveren til `~/bin/eth-rpc` på server C
   (samme binærfil som kjører evm.incentium.org; se `docs/EVM.md`, avsnitt eth-rpc).

## Fase 1: kjernen på Incentium (server C)

```bash
cd ~/incentium-chain/scripts/bridge
bash bridge_mainnet.sh setup              # Foundry, Hyperlane CLI 45.2.0 og Docker; sjekker begge kjedene
bash bridge_mainnet.sh archive-rpc        # viser portene; kjør igjen med mainnet-nodens port, f.eks.:
bash bridge_mainnet.sh archive-rpc 9944   # egen eth-rpc for broen som husker ~1 år (sjekker at det er mainnet)
bash bridge_mainnet.sh keys               # lager deployer-, relayer- og vaktnøkkel, viser hva du skal sende
```

**Send nå (det eneste du betaler):**
- **30 ICT** på Incentium mainnet til deployerens 5…-adresse som `keys` viser (fra Talisman, SubWallet eller Nova)
- **0,007 ETH** på Base til deployerens 0x-adresse (fra MetaMask, nettverk Base)

Det som blir til overs, blir liggende på deployer-nøkkelen (`balances` viser det).

```bash
bash bridge_mainnet.sh balances           # vent til begge beløpene vises
bash bridge_mainnet.sh core               # Hyperlane-kjernen på Incentium, eier = 0x01C6…; ca. 5–10 min
bash bridge_mainnet.sh agent-config       # skriver ~/bridge-mainnet/agent-config.json
```

Legg `~/bridge-mainnet/agent-config.json` ut som **https://ict-swap.com/bridge/agent-config.json**
(validatorene laster den ned derfra).

## Fase 2: de tre validatorene

**På hver av de tre serverne** (server A, 156.67.101.75, server C):

```bash
curl -fsSLO https://ict-swap.com/bridge/validator-setup.sh
bash validator-setup.sh init     # lager validatornøkkelen, skriver ut adressen. Ta backup av nøkkelfila offline.
bash validator-setup.sh gcs      # Google: bøttenavn og stien til DENNE serverens JSON-nøkkel
                                 # (eller: bash validator-setup.sh s3   for Amazon S3)
```

**På server C**, med de tre adressene fra `init`:

```bash
bash bridge_mainnet.sh validators <adresse server A> <adresse 156.67.101.75> <adresse server C>
bash bridge_mainnet.sh fund      # 1 ICT til hver validator, ICT og ETH til relayer og vakt
```

**På hver av de tre serverne:**

```bash
bash validator-setup.sh start
bash validator-setup.sh status
```

**På server C:**

```bash
bash bridge_mainnet.sh announced  # må vise tre gs://- (eller s3://-) adresser før du går videre
```

## Fase 3: broen, relayer og vakt (server C)

```bash
bash bridge_mainnet.sh deploy            # broen, tak 25 000; ca. 10 min. Kontrollerer alt etterpå:
                                         # hver linje må si "ok". Står det FAIL: stopp og send meg utskriften.
bash bridge_mainnet.sh base-rpc          # Base-RPC med API-nøkkel (Alchemy e.l., gratisnivå); lagres med tilgang bare for deg
bash bridge_mainnet.sh relayer           # starter relayeren
bash bridge_mainnet.sh guardian mail     # SMTP-kontoen for varsler (passordet vises ikke og lagres med tilgang bare for deg)
bash bridge_mainnet.sh guardian mail-test   # sjekk at e-posten kom fram til mail@incentium.org (se også søppelpost)
bash bridge_mainnet.sh guardian install  # vakten som tjeneste; installeres bare hvis første sjekk er ok
bash bridge_mainnet.sh test              # 1 ICT til Base og tilbake + pauseøvelse; 10–20 min
bash bridge_mainnet.sh status
```

`test` bruker deployerens egne ICT, ikke dine. Den skal ende med «round trip ok».

## Fase 4: åpne (Beta)

1. **Bro-appen:** på serveren for `bridge.ict-swap.com`:
   `bash ui/setup-bridge-ui.sh mainnet bridge.ict-swap.com <INC_ROUTER> <BASE_ROUTER> 25000`
   (router-adressene står i `~/bridge-mainnet/state.env` på server C).
2. **ict-swap.com:** `bash bridge_mainnet.sh links` skriver linjene til `swap/web/links.js`. Lim dem inn og
   publiser siden. Da forsvinner «opens soon», og knappen «Open the bridge (Beta)» og ICT-adressen på Base vises.
3. **Dokumentene:** whitepaper og teknisk spesifikasjon oppdateres samme dag (bro-raden og kapittel 14),
   så de ikke lover revisjon og folkeavstemning før åpning.
4. Valgfritt: en gratis healthchecks.io-sjekk med e-post til mail@incentium.org varsler deg hvis server C eller vakten
   stopper helt (`guardian mail` spør etter lenken).

## Etterpå

- **Innen 30 dager:** lag Safe-er (Base: app.safe.global; Incentium: `mainnet_safe.sh`) og flytt eierskapet.
  `bash bridge_mainnet.sh owner-commands` viser de nøyaktige kommandoene; de kjøres på din egen maskin med eier-lommeboka.
- **Heve taket:** samme sted. Først etter at eierskapet er flyttet til Safe hvis det skal over 25 000.
- **Får du e-post om «INVARIANT BROKEN»:** broen er satt på pause. Ikke opphev pausen før årsaken er funnet.
  `bash bridge_mainnet.sh unpause` når den er funnet.
- **Får du e-post om «settings changed» som du ikke har gjort selv:** eier-nøkkelen er i bruk av noen andre.
  Flytt eierskapet med en gang.
- **Poolen (ICT/USDC på Uniswap):** egen beslutning når broen har gått noen dager: gebyrnivå (1 % anbefalt) og
  hvor mye ICT og USDC som legges inn.
