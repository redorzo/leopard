<p align="center"><img src="../logo.png" width="128" alt="Leopard"></p>

# Leopard

**Een betere Finder voor macOS, geschreven in Rust, gebouwd om snel over het netwerk te kopiëren, met een eigen beveiligde bestandsserver die je veilig op het internet kunt zetten.**

[English](https://github.com/redorzo/leopard) · [Français](https://github.com/redorzo/leopard/blob/main/README.md) · [Español](https://github.com/redorzo/leopard/blob/main/docs/i18n/README.es.md) · [Deutsch](https://github.com/redorzo/leopard/blob/main/docs/i18n/README.de.md) · [Italiano](https://github.com/redorzo/leopard/blob/main/docs/i18n/README.it.md) · [Português](https://github.com/redorzo/leopard/blob/main/docs/i18n/README.pt-BR.md) · **Nederlands** · [Polski](https://github.com/redorzo/leopard/blob/main/docs/i18n/README.pl.md) · [Türkçe](https://github.com/redorzo/leopard/blob/main/docs/i18n/README.tr.md) · [Русский](https://github.com/redorzo/leopard/blob/main/docs/i18n/README.ru.md) · [Українська](https://github.com/redorzo/leopard/blob/main/docs/i18n/README.uk.md) · [العربية](https://github.com/redorzo/leopard/blob/main/docs/i18n/README.ar.md) · [हिन्दी](https://github.com/redorzo/leopard/blob/main/docs/i18n/README.hi.md) · [Bahasa Indonesia](https://github.com/redorzo/leopard/blob/main/docs/i18n/README.id.md) · [Tiếng Việt](https://github.com/redorzo/leopard/blob/main/docs/i18n/README.vi.md) · [简体中文](https://github.com/redorzo/leopard/blob/main/docs/i18n/README.zh-CN.md) · [日本語](https://github.com/redorzo/leopard/blob/main/docs/i18n/README.ja.md) · [한국어](https://github.com/redorzo/leopard/blob/main/docs/i18n/README.ko.md)

> **Naam.** Leopard is de naam van het project; **Ferrite** is de naam van het overdrachtsprotocol. Voorlopig dragen de app, de binaries en de Rust-crates nog de naam Ferrite (`Ferrite.app`, `ferrite-server`, `ferrite`, `ferrite-*`), en de commando's hieronder gebruiken die namen.

<p align="center"><img src="../screenshot.png" width="900" alt="Leopard"></p>

Vier onderdelen delen dezelfde engine:

| | Wat | Waar |
|---|---|---|
| **Ferrite.app** | Dual-pane bestandsbeheerder voor macOS, lokaal en op afstand | `crates/ferrite-app` |
| **ferrite-server** | Bestandsserver op QUIC + TLS 1.3, zonder wachtwoorden, vervanger van Samba | `crates/ferrite-server` |
| **ferrite** | Opdrachtregeltool: `ls`, `get`, `put`, `cp`… | `crates/ferrite-cli` |
| **Ferrite Photos** | iPhone- en Mac-app in Instagram-stijl om door je herinneringen op de server te bladeren | `apps/FerritePhotos` |

---

## Snel aan de slag

Vereisten: macOS 12 of later, [Rust](https://rustup.rs) 1.85 of later (edition 2024), Xcode command-line tools (`xcode-select --install`).

```bash
scripts/bundle-macos.sh
```

Dit script bouwt in release-modus (LTO) en levert op:

- `dist/Ferrite.app`: de app, ad-hoc ondertekend, om naar `/Applications` te slepen;
- `dist/ferrite-server`: de server;
- `dist/ferrite`: de CLI.

Om tijdens de ontwikkeling sneller te itereren: `PROFILE=debug scripts/bundle-macos.sh`, of `cargo run -p ferrite-app`.

### Een server in 3 commando's

Op de machine waar de bestanden staan (Mac, Linux-NAS, VPS…):

```bash
ferrite-server init --share photos=/Volumes/Data/Photos --share docs=/srv/docs
```

```bash
ferrite-server invite --user alice --share '*'
```

```bash
ferrite-server run
```

`invite` toont een link `ferrite://host:7744?fp=…&invite=…` (en een QR-code voor de iPhone). In Ferrite.app: **Se connecter…** (Verbinden) → plak de link. De link bevat de vingerafdruk van de server, die de server al vanaf de allereerste verbinding authenticeert, en een uitnodiging voor eenmalig gebruik die de sleutel van het apparaat registreert. Daarna hoef je niets meer te doen: het apparaat wordt bij elke verbinding herkend.

Je kunt de app ook direct op een map of een server openen, één argument per paneel:

```bash
open -a Ferrite --args ~/Downloads "ferrite://nas.local/photos/2025"
```

---

## De app

Ferrite ziet eruit als de Finder: zijbalk (Favorieten, Locaties, Ferrite-servers), geïntegreerde knoppenbalk met de verkeerslichtknoppen, echte systeemsymbolen (speciale mappen, apps, bestandstypen), gelokaliseerde namen, kolommen Naam / Gewijzigd op / Grootte / Soort, padbalk en statusbalk, lijst- of symboolweergave (⌘1 / ⌘2), licht of donker thema dat het systeem volgt, en de accentkleur van macOS. De interface is momenteel in het Frans. Wat het daarbovenop doet:

- **Twee panelen** (uit te schakelen): kopiëren is F5, verplaatsen is F6. Slepen en neerzetten tussen panelen, naar de zijbalk of vanuit de Finder.
- **Lokaal en op afstand in dezelfde interface**: een share op een server doorblader je als een gewone map. Kopieer van de Mac naar de server en van de server naar de Mac, verplaats, wijzig namen, verwijder, maak mappen aan.
- **Overdrachtswachtrij**: actuele doorvoersnelheid, resterende tijd, overgeslagen bestanden, gedetailleerde foutmeldingen, annuleren. Identieke bestanden die al op de bestemming staan, worden herkend en overgeslagen.
- **Mappen direct weergegeven**: `getattrlistbulk` (één systeemaanroep voor honderden items), gevirtualiseerde lijst (100.000 bestanden vertragen de weergave niet), natuurlijke sortering ("foto 2" vóór "foto 10").
- **Zoeken**: het zoekveld in de knoppenbalk filtert terwijl je typt; **Return** doorzoekt alle submappen, lokaal en op de server. Typ een pad (`/…` of `~/…`) en druk op Return om er direct naartoe te gaan.
- **Quick Look** (Spatie), een bestand op afstand openen (eerst naar de cache gedownload, daarna geopend), Prullenmand voor lokale bestanden, volumes en externe schijven in de zijbalk.
- **Conflicten**: slim "beide behouden" (identieke bestanden worden overgeslagen, andere krijgen de naam "naam 2"), vervangen of overslaan. Instelbaar in **Réglages** (Instellingen), samen met parallellisme, compressie en hervatten.

### Sneltoetsen

| Toets | Actie |
|---|---|
| ↑ ↓, ⇞ ⇟, ↖ ↘ | Navigeren (⇧ om de selectie uit te breiden) |
| Return, ⌘↓ | Openen |
| ⌘↑, ⌫ | Bovenliggende map |
| ⌘[ ⌘] | Terug / vooruit |
| Tab | Ander paneel |
| Spatie | Quick Look |
| ⌘C ⌘X ⌘V, ⌥⌘V | Kopiëren, knippen, plakken, hierheen verplaatsen |
| F5 / F6 | Kopiëren / verplaatsen naar het andere paneel |
| F2 | Naam wijzigen |
| ⇧⌘N | Nieuwe map |
| ⌘⌫ | Verplaatsen naar Prullenmand (verwijderen op een server, met bevestiging) |
| ⌘F, ⇧⌘G | Zoeken / ga naar map |
| ⌘1 / ⌘2 | Symboolweergave / lijstweergave |
| ⌘R | Vernieuwen |
| ⇧⌘. | Verborgen bestanden tonen |
| letters | Naar het bestand springen dat met die letters begint |

Dezelfde acties vind je in het contextmenu (rechtsklik) en in het menu "…" van de knoppenbalk.

---

## Architectuur

```
crates/
  ferrite-core    Local engine: getattrlistbulk listing, parallel copy (APFS clonefile,
                  copyfile, sparse files), atomic writes, shared progress
  ferrite-net     Protocol: QUIC (quinn) + TLS 1.3 (rustls), Ed25519 identity, invitations,
                  parallel transfers, adaptive zstd, resume, BLAKE3 verification
  ferrite-server  Server: sandboxed shares (cap-std), users and devices,
                  anti-bruteforce, audit log, photo/video index and thumbnails
  ferrite-cli     The "ferrite" binary
  ferrite-app     Ferrite.app (egui/eframe, GPU rendering with wgpu, tokio runtime)
  ferrite-ffi     C bridge for the Swift app Ferrite Photos
apps/FerritePhotos  SwiftUI app for iPhone and Mac
deploy/            launchd (macOS) and systemd (Linux) services
scripts/           Building Ferrite.app
```

De interface blokkeert nooit: alles wat de schijf of het netwerk aanraakt, draait op een aparte tokio-runtime en komt via een channel terug naar de interface.

---

## Waarom het sneller is dan de Finder en SMB

**Lokaal**

- Kopiëren binnen hetzelfde APFS-volume: **klonen** (`clonefile`) in plaats van kopiëren. Direct klaar, ongeacht de grootte, en geen enkele extra byte op de schijf.
- Meerdere bestanden worden **parallel** gekopieerd (standaard 8 workers): een enorme winst op SSD's en bij duizenden kleine bestanden, waar de Finder grotendeels het ene na het andere kopieert.
- Lege gebieden van schijfkopieën en virtuele machines blijven **gaten** (sparse files) in plaats van te worden weggeschreven.
- Mappen uitlezen met één gebundelde systeemaanroep (`getattrlistbulk`) in plaats van `readdir` gevolgd door één `stat` per bestand.

**Over het netwerk**

- **QUIC** (UDP): elk bestand reist over een eigen stream. Tientallen bestanden zijn tegelijk onderweg, wat de latency verbergt. SMB daarentegen rijgt request/response-rondes aan elkaar: bij een ping van 30 ms stort het in met veel kleine bestanden.
- **BBR**-congestiecontrole en grote vensters: volle doorvoer, zelfs over wifi, 4G of lange afstanden, zonder in te storten bij het eerste verloren pakket.
- Gebundeld verzenden van UDP-pakketten op macOS (`sendmsg_x`/`recvmsg_x`) voor de server en de CLI.
- **Adaptieve zstd**-compressie: aan voor wat goed comprimeert (tekst, logs, code), automatisch uit voor foto's, video's en archieven.
- **Delta-overdracht**: als er aan de andere kant al een versie van het bestand bestaat (virtuele machine, database, fotocatalogus, bewerkt archief…), gaan alleen de gewijzigde delen over de lijn. Beide kanten knippen het bestand op basis van de inhoud (FastCDC), zodat een invoeging aan het begin niet alles verschuift. Automatisch vanaf 4 MiB, voor uploads en downloads, ook wanneer de oude versie naast de nieuwe wordt bewaard.
- **RAM en SSD als buffer** op de server: tot 512 MB vooruit ontvangen wanneer de schijf bezet is, grote vervangen bestanden publiceren zonder op de schijf te wachten, en een cache van bestandsopdelingen op een SSD (zie "De server op het internet zetten"). Op een NAS met harde schijven leest een delta-download van 4,3 GB alleen de 0,4 GB die is gewijzigd.
- **Hervatten** van onderbroken overdrachten, en **BLAKE3**-integriteitscontrole van elk volledig bestand.
- Schrijven naar een verborgen deelbestand, dat met een atomaire rename wordt gepubliceerd: nooit een half gekopieerd bestand dat eruitziet als een echt bestand.

Alle kopieën zijn bit-exact: nooit een lossy modus.

---

## Beveiliging: waarom het op het internet kan (en Samba niet)

| | Samba / SMB | Ferrite |
|---|---|---|
| Blootstelling | TCP 445 (+137-139), **nooit** openzetten naar het internet | Eén enkele **UDP 7744**-poort, ontworpen om publiek te zijn |
| Versleuteling | Optioneel, afhankelijk van versie en configuratie | **Verplichte TLS 1.3**, hybride post-quantum sleuteluitwisseling (X25519 + ML-KEM-768) |
| Identiteit van de server | Zelden gecontroleerd | Certificaat **vastgepind op vingerafdruk**, meegeleverd in de uitnodigingslink. Blokkerende waarschuwing als die verandert |
| Authenticatie | Wachtwoord (NTLM: offline aanvallen, relaying) | **Geen wachtwoord**: één Ed25519-sleutel per apparaat, handtekening gebonden aan het TLS-kanaal (een man-in-the-middle kan die niet opnieuw afspelen) |
| Een apparaat toevoegen | Een account aanmaken, een wachtwoord versturen | **Uitnodiging** voor eenmalig gebruik met vervaldatum, gehasht opgeslagen |
| Brute force | Standaard niets (fail2ban toevoegen) | Automatische ban per IP (per /64 bij IPv6), limieten op verbindingen en handshakes per prefix, QUIC-adresvalidatie tegen spoofing en amplificatie |
| Afscherming | Symlinks en "wide links", afhankelijk van configuratie | Elke share is een **sandbox** (`cap-std`): `..`, absolute paden en links die buiten de share wijzen, worden geweigerd |
| Intrekking | Het wachtwoord wijzigen | **Direct**, ook voor open sessies (`ferrite-server user revoke-key`) |
| Rechten | Per share / ACL | Per gebruiker en per share, alleen-lezen of lezen-schrijven |
| Code | C, lange geschiedenis van kritieke kwetsbaarheden | Rust, protocol en cryptografie in Rust (rustls, aws-lc-rs) |

Alles wordt gelogd: verbindingen, weigeringen, bans, schrijfbewerkingen.

Als een onbekend apparaat zonder uitnodiging verbinding maakt, toont de app de publieke sleutel ervan, zodat die naar de beheerder kan worden gestuurd, die het apparaat autoriseert met `ferrite-server user add`.

---

## De server op het internet zetten

1. **Poort**: stuur **UDP-poort 7744** op je router door naar de server (bij IPv6 volstaat het om die poort in de firewall te openen). Er hoeft geen enkele TCP-poort open.
2. **Publieke naam**: `ferrite-server init --public-host files.example.com`, of `public_host = "…"` in `config.toml`, zodat uitnodigingslinks het juiste adres bevatten. Een dynamische DNS-naam volstaat.
3. **Achter CGNAT** (gebruikelijk bij 4G en bij sommige glasvezelproviders): ga via Tailscale/WireGuard, of via een kleine VPS.
4. **Controleer de vingerafdruk**: `ferrite-server fingerprint` op de server moet overeenkomen met wat de client toont.

Nuttige instellingen in `~/.ferrite-server/config.toml`: `max_connections`, `max_connections_per_ip`, `max_auth_failures`, `ban_seconds`, `handshake_timeout_secs`, `require_address_validation`, `fsync`, `thumb_cache_mb`, `prepare_on_start`, `signature_cache_mb` (cache van bestandsopdelingen voor delta-overdracht, standaard 1 GB, 0 om uit te schakelen), `signature_precompute_mb` (grootte vanaf welke een ontvangen bestand vooraf wordt opgedeeld, standaard 64 MB), `verify_writes` (leest ontvangen bestanden opnieuw van de schijf, standaard aan).

**RAM en SSD als buffer.** Zet de map van de server (`~/.ferrite-server`) op een SSD, ook als de shares op harde schijven staan:

- **RAM**: een ontvangen bestand wordt op netwerksnelheid naar het geheugen geschreven terwijl de schijf parallel bijbeent. Op Linux wordt een groot bestand dat een ander vervangt, gepubliceerd zonder op de schijf te wachten (ext4 zou anders wachten tot alles is geschreven: 8 s voor 2 GB op een harde schijf). De oude versie blijft er verborgen naast staan totdat de nieuwe echt op de schijf staat, en een journaal op de SSD registreert elke openstaande publicatie. Na een stroomstoring is elk vervangen bestand ofwel de nieuwe, geverifieerde versie, ofwel de vorige, nooit een mengsel van beide. Met `fsync = true` wacht de server in plaats daarvan tot elk bestand op de schijf staat voordat hij bevestigt.
- **SSD**: de opdelingen van grote bestanden (delta-overdracht) worden daar bewaard; ze worden direct na ontvangst berekend, terwijl de bestanden nog in het RAM staan. Een nieuwe delta-upload leest dan niets van de harde schijf, en een delta-download leest er alleen de gewijzigde delen van.

**Instabiele machine of geen ECC-geheugen.** Ferrite is gebouwd om een crashende server te overleven:

- **Automatisch hervatten**: als de server midden in een kopie herstart (crash, stroomstoring, update), wacht de client tot 15 minuten tot hij terug is, maakt opnieuw verbinding met dezelfde vingerafdruk en dezelfde sleutel, en hervat dan elk bestand waar het was gestopt. Een server die niets meer van zich laat horen, wordt binnen 30 s gedetecteerd. In de app maakt de volgende actie vanzelf opnieuw verbinding.
- **RAM-fouten**: elk ontvangen bestand wordt end-to-end gecontroleerd (BLAKE3). Op Linux wordt het na het schrijven bovendien opnieuw van de schijf gelezen (vanaf 256 KiB, op de achtergrond met lage prioriteit): een bit in het RAM dat vóór het schrijven is omgeklapt, wordt gedetecteerd, de beschadigde versie wordt apart gezet als `name.ferrite-corrompu` en de oude versie wordt teruggezet als die nog bestaat. Het serverlog meldt dit als fout.
- **Geheugen**: buffers worden afgestemd op het werkelijk beschikbare RAM (van de machine, of de limiet van systemd/Docker), de tools voor thumbnails hebben een geheugenlimiet en achtergrondtaken pauzeren wanneer de machine onder 5% vrij geheugen zakt.
- **Watchdog**: met de meegeleverde systemd-unit wordt een vastgelopen server na één minuut herstart, wordt een gestopte server altijd herstart, kan Ferrite niet meer dan de helft van het RAM innemen en offert de kernel hem als laatste op wanneer het geheugen opraakt.

Niets hiervan vervangt ECC-geheugen op een server met belangrijke gegevens.

De server beheren:

```
ferrite-server invite --user NAME --share photos:ro --ttl 7d --uses 2
ferrite-server invites | revoke-invite ID
ferrite-server user list | add | remove | revoke-key
ferrite-server share list | add | remove
ferrite-server fingerprint
```

### De server automatisch starten bij het opstarten

- **macOS**: `deploy/install-macos.sh` installeert en start een launchd-agent `fr.ferrite.server` (automatische herstart, log in `~/.ferrite-server/ferrite-server.log`). `deploy/install-macos.sh --uninstall` verwijdert hem weer. Voor shares in Documenten, Foto's of op een externe schijf: sta `ferrite-server` toe in **Systeeminstellingen → Privacy en beveiliging → Volledige schijftoegang**.
- **Linux**: `deploy/ferrite-server.service`, een geharde systemd-unit (eigen gebruiker, alleen-lezen systeem, geen capabilities, filtering van systeemaanroepen) met systematische herstart, watchdog en geheugenlimiet. De instructies staan bovenaan het bestand. Vergeet niet de gedeelde mappen op te nemen in `ReadWritePaths`.

---

## De `ferrite`-CLI

```bash
ferrite connect "ferrite://nas.local:7744?fp=…&invite=…"   # eerste verbinding
ferrite ls ferrite://nas.local/photos/2025
ferrite get ferrite://nas.local/photos/2025 ~/Desktop/
ferrite put ~/Movies/holidays.mov ferrite://nas.local/photos/2025/
ferrite cp ~/big-folder /Volumes/Backup/                    # parallelle lokale kopie + APFS-klonen
ferrite key                                                 # publieke sleutel van dit apparaat
```

De app en de CLI delen dezelfde identiteit en dezelfde bekende servers (`~/Library/Application Support/Ferrite`; met de variabele `FERRITE_CLIENT_DIR` kun je een andere map gebruiken).

---

## Ferrite Photos

De iPhone- en Mac-app om in Instagram-stijl door je vakantiefoto's en -video's op de server te bladeren: een feed per reis, stories "vandaag 4 jaar geleden", bladeren per maand, favorieten, een kaart met plaatsen. Thumbnails worden door de server gegenereerd en gecachet; het origineel wordt alleen gedownload voor een video of om te delen.

Alles wordt uitgelegd (voorlopig in het Frans) in [apps/FerritePhotos/README.md](https://github.com/redorzo/leopard/blob/main/apps/FerritePhotos/README.md).

---

## Tests

```bash
cargo test -p ferrite-core -p ferrite-net -p ferrite-server -p ferrite-app
```

De end-to-end-tests (`crates/ferrite-server/tests/e2e.rs`) starten een echte server en controleren onder meer: detectie van een vervalste server, uitnodigingen voor eenmalig gebruik, weigering van `..` en van symlinks die buiten een share wijzen, parallelle overdrachten in beide richtingen, hervatten, alleen-lezen shares, directe intrekking, delta-overdracht in beide richtingen, snelle publicatie, de cache van opdelingen, en een server die midden in een kopie herstart (upload en download hervatten vanzelf, met exacte voortgang). Unittests spelen elke mogelijke toestand na een stroomstoring tijdens een publicatie opnieuw af, evenals het apart zetten van een bestand dat op de schijf beschadigd is geraakt.

---

## Huidige beperkingen en wat er nog komt

- **Geen koppeling in de Finder**: Ferrite is geen bestandssysteem. Andere apps kunnen een bestand op de server niet rechtstreeks openen (Ferrite downloadt het eerst naar zijn cache). Een mogelijke volgende stap: een File Provider-extensie.
- **Geen live bewaking**: een lokale map wordt vernieuwd wanneer je terugkeert naar de app, na elke bewerking en met ⌘R (nog geen FSEvents).
- **Kopiëren van server naar server** wordt niet ondersteund (ga via de Mac).
- **Slepen van Ferrite naar de Finder** wordt niet ondersteund (andersom werkt het wel).
- De interface is voorlopig alleen in het Frans.
- Geen grafische client voor Windows of Linux (de CLI en de server draaien wel op Linux).
- Alleen ad-hoc-ondertekening: open de app op een andere Mac de eerste keer via rechtsklik → Open, of onderteken hem met een Developer ID-certificaat en laat hem notariseren.

## Bijdragen

Issues en pull requests zijn welkom. Voer de bovenstaande tests uit voordat je een wijziging instuurt, en commit nooit echte IP-adressen, paden of namen: gebruik `203.0.113.x`, `2001:db8::` en `alice` in voorbeelden en tests.

Vertalingen van deze pagina kunnen achterlopen op de Engelse versie, die de referentie is.

## Licentie

[MIT](https://github.com/redorzo/leopard/blob/main/LICENSE).
