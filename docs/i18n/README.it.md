<p align="center"><img src="../logo.png" width="128" alt="Leopard"></p>

# Leopard

**Un Finder migliore per macOS, scritto in Rust, pensato per copiare velocemente in rete, con un proprio file server sicuro che puoi mettere su Internet senza rischi.**

[English](https://github.com/redorzo/leopard) · [Français](https://github.com/redorzo/leopard/blob/main/README.md) · [Español](https://github.com/redorzo/leopard/blob/main/docs/i18n/README.es.md) · [Deutsch](https://github.com/redorzo/leopard/blob/main/docs/i18n/README.de.md) · **Italiano** · [Português](https://github.com/redorzo/leopard/blob/main/docs/i18n/README.pt-BR.md) · [Nederlands](https://github.com/redorzo/leopard/blob/main/docs/i18n/README.nl.md) · [Polski](https://github.com/redorzo/leopard/blob/main/docs/i18n/README.pl.md) · [Türkçe](https://github.com/redorzo/leopard/blob/main/docs/i18n/README.tr.md) · [Русский](https://github.com/redorzo/leopard/blob/main/docs/i18n/README.ru.md) · [Українська](https://github.com/redorzo/leopard/blob/main/docs/i18n/README.uk.md) · [العربية](https://github.com/redorzo/leopard/blob/main/docs/i18n/README.ar.md) · [हिन्दी](https://github.com/redorzo/leopard/blob/main/docs/i18n/README.hi.md) · [Bahasa Indonesia](https://github.com/redorzo/leopard/blob/main/docs/i18n/README.id.md) · [Tiếng Việt](https://github.com/redorzo/leopard/blob/main/docs/i18n/README.vi.md) · [简体中文](https://github.com/redorzo/leopard/blob/main/docs/i18n/README.zh-CN.md) · [日本語](https://github.com/redorzo/leopard/blob/main/docs/i18n/README.ja.md) · [한국어](https://github.com/redorzo/leopard/blob/main/docs/i18n/README.ko.md)

> **Nome.** Leopard è il nome del progetto; **Ferrite** è il nome del suo protocollo di trasferimento. Per ora l'app, i binari e i crate Rust portano ancora il nome Ferrite (`Ferrite.app`, `ferrite-server`, `ferrite`, `ferrite-*`) e i comandi qui sotto usano questi nomi.

<p align="center"><img src="../screenshot.png" width="900" alt="Leopard"></p>

Quattro componenti condividono lo stesso motore:

| | Cosa | Dove |
|---|---|---|
| **Ferrite.app** | File manager a doppio pannello per macOS, locale e remoto | `crates/ferrite-app` |
| **ferrite-server** | File server QUIC + TLS 1.3, senza password, un sostituto di Samba | `crates/ferrite-server` |
| **ferrite** | Strumento da riga di comando: `ls`, `get`, `put`, `cp`… | `crates/ferrite-cli` |
| **Ferrite Photos** | App per iPhone e Mac in stile Instagram per sfogliare i tuoi ricordi dal server | `apps/FerritePhotos` |

---

## Avvio rapido

Requisiti: macOS 12 o successivo, [Rust](https://rustup.rs) 1.85 o successivo (edition 2024), strumenti da riga di comando di Xcode (`xcode-select --install`).

```bash
scripts/bundle-macos.sh
```

Questo script compila in modalità release (LTO) e produce:

- `dist/Ferrite.app`: l'app, firmata ad hoc, da trascinare in `/Applications`;
- `dist/ferrite-server`: il server;
- `dist/ferrite`: la CLI.

Per iterare più velocemente durante lo sviluppo: `PROFILE=debug scripts/bundle-macos.sh`, oppure `cargo run -p ferrite-app`.

### Un server in 3 comandi

Sulla macchina che ospita i file (Mac, NAS Linux, VPS…):

```bash
ferrite-server init --share photos=/Volumes/Data/Photos --share docs=/srv/docs
```

```bash
ferrite-server invite --user alice --share '*'
```

```bash
ferrite-server run
```

`invite` stampa un link `ferrite://host:7744?fp=…&invite=…` (e un codice QR per l'iPhone). In Ferrite.app: **Se connecter…** (Connetti) → incolla il link. Il link contiene l'impronta digitale del server, che autentica il server fin dalla primissima connessione, e un invito monouso che registra la chiave del dispositivo. Dopodiché non c'è altro da fare: il dispositivo viene riconosciuto a ogni connessione.

Puoi anche aprire l'app direttamente su una cartella o un server, un argomento per pannello:

```bash
open -a Ferrite --args ~/Downloads "ferrite://nas.local/photos/2025"
```

---

## L'app

Ferrite somiglia al Finder: barra laterale (Preferiti, Posizioni, server Ferrite), barra degli strumenti unificata con i pulsanti a semaforo, vere icone di sistema (cartelle speciali, app, tipi di file), nomi localizzati, colonne Nome / Data di modifica / Dimensione / Tipo, barra del percorso e barra di stato, vista elenco o icone (⌘1 / ⌘2), tema chiaro o scuro che segue il sistema, e il colore di accento di macOS. Per ora l'interfaccia è in francese. Cosa fa in più:

- **Doppio pannello** (disattivabile): copiare è F5, spostare è F6. Trascina e rilascia tra i pannelli, sulla barra laterale o dal Finder.
- **Locale e remoto nella stessa interfaccia**: una condivisione del server si sfoglia come una cartella. Copia dal Mac al server, dal server al Mac, sposta, rinomina, elimina, crea cartelle.
- **Coda di trasferimento**: velocità in tempo reale, tempo rimanente, file saltati, errori dettagliati, annullamento. I file identici già presenti a destinazione vengono riconosciuti e saltati.
- **Elenco istantaneo**: `getattrlistbulk` (una sola chiamata di sistema per centinaia di voci), lista virtualizzata (100.000 file non rallentano la visualizzazione), ordinamento naturale ("foto 2" prima di "foto 10").
- **Ricerca**: il campo di ricerca della barra degli strumenti filtra mentre scrivi; **Return** cerca in tutte le sottocartelle, in locale e sul server. Digita un percorso (`/…` o `~/…`) e premi Return per andarci direttamente.
- **Quick Look** (Spazio), apertura di un file remoto (scaricato nella cache, poi aperto), Cestino per i file locali, volumi e dischi esterni nella barra laterale.
- **Conflitti**: "mantieni entrambi" intelligente (i file identici vengono saltati, gli altri rinominati "nome 2"), sostituisci o salta. Configurabile in **Réglages** (Impostazioni), insieme a parallelismo, compressione e ripresa.

### Scorciatoie

| Tasto | Azione |
|---|---|
| ↑ ↓, ⇞ ⇟, ↖ ↘ | Spostarsi (⇧ per estendere la selezione) |
| Return, ⌘↓ | Apri |
| ⌘↑, ⌫ | Cartella superiore |
| ⌘[ ⌘] | Indietro / avanti |
| Tab | Cambia pannello |
| Spazio | Quick Look |
| ⌘C ⌘X ⌘V, ⌥⌘V | Copia, taglia, incolla, sposta qui |
| F5 / F6 | Copia / sposta nell'altro pannello |
| F2 | Rinomina |
| ⇧⌘N | Nuova cartella |
| ⌘⌫ | Sposta nel Cestino (elimina su un server, con conferma) |
| ⌘F, ⇧⌘G | Cerca / vai alla cartella |
| ⌘1 / ⌘2 | Vista icone / vista elenco |
| ⌘R | Aggiorna |
| ⇧⌘. | Mostra file nascosti |
| lettere | Salta al file che inizia con quelle lettere |

Le stesse azioni si trovano nel menu contestuale (clic destro) e nel menu "…" della barra degli strumenti.

---

## Architettura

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

L'interfaccia non si blocca mai: tutto ciò che tocca il disco o la rete gira su un runtime tokio separato e torna all'interfaccia tramite un canale.

---

## Perché è più veloce del Finder e di SMB

**In locale**

- Copia sullo stesso volume APFS: **clonazione** (`clonefile`) invece della copia. Istantanea qualunque sia la dimensione, e nemmeno un byte in più su disco.
- Più file copiati **in parallelo** (8 worker di default): un guadagno enorme sugli SSD e con migliaia di file piccoli, dove il Finder copia per lo più un file dopo l'altro.
- Le regioni vuote delle immagini disco e delle macchine virtuali restano **buchi** (sparse file) invece di essere scritte.
- Elenco con una sola chiamata di sistema a blocchi (`getattrlistbulk`) invece di `readdir` seguito da uno `stat` per file.

**In rete**

- **QUIC** (UDP): ogni file viaggia sul proprio stream. Decine di file sono in volo contemporaneamente, il che nasconde la latenza. SMB invece concatena andate e ritorni richiesta/risposta: con un ping di 30 ms crolla con molti file piccoli.
- Controllo di congestione **BBR** e finestre ampie: throughput pieno anche su Wi-Fi, 4G o lunghe distanze, senza crollare al primo pacchetto perso.
- Invii UDP a blocchi su macOS (`sendmsg_x`/`recvmsg_x`) per il server e la CLI.
- Compressione **zstd adattiva**: attiva per ciò che si comprime (testo, log, codice), disattivata automaticamente per foto, video e archivi.
- **Trasferimento delta**: quando dall'altra parte esiste già una versione del file (macchina virtuale, database, catalogo di foto, archivio modificato…), viaggiano solo le sue parti modificate. Entrambi i lati suddividono il file in base al contenuto (FastCDC), quindi un'inserzione all'inizio non sposta tutto. Automatico a partire da 4 MiB, in upload e in download, anche quando la vecchia versione viene conservata accanto alla nuova.
- **RAM e SSD come buffer** sul server: fino a 512 MB ricevuti in anticipo quando il disco è occupato, file grandi sostituiti pubblicati senza attendere il disco, e una cache delle suddivisioni dei file su un SSD (vedi "Mettere il server su Internet"). Su un NAS con dischi rigidi, un download delta di 4,3 GB legge soltanto gli 0,4 GB che sono cambiati.
- **Ripresa** dei trasferimenti interrotti e verifica d'integrità **BLAKE3** di ogni file completo.
- Scrittura in un file parziale nascosto, pubblicato con una rinomina atomica: mai un file copiato a metà che sembri uno vero.

Tutte le copie sono identiche bit per bit: nessuna modalità con perdita, mai.

---

## Sicurezza: perché può stare su Internet (e Samba no)

| | Samba / SMB | Ferrite |
|---|---|---|
| Esposizione | TCP 445 (+137-139), da non aprire **mai** verso Internet | Una sola porta **UDP 7744**, progettata per essere pubblica |
| Cifratura | Facoltativa, a seconda della versione e della configurazione | **TLS 1.3 obbligatorio**, scambio di chiavi ibrido post-quantistico (X25519 + ML-KEM-768) |
| Identità del server | Raramente verificata | Certificato **vincolato all'impronta digitale** (pinning), fornito nel link di invito. Avviso bloccante se cambia |
| Autenticazione | Password (NTLM: attacchi offline, relay) | **Nessuna password**: una chiave Ed25519 per dispositivo, firma legata al canale TLS (un man-in-the-middle non può riutilizzarla) |
| Aggiunta di un dispositivo | Creare un account, inviare una password | **Invito** monouso, con scadenza, memorizzato come hash |
| Forza bruta | Niente di default (bisogna aggiungere fail2ban) | Ban automatico per IP (per /64 in IPv6), limiti di connessioni e di handshake per prefisso, validazione dell'indirizzo QUIC contro spoofing e amplificazione |
| Confinamento | Symlink e "wide links" a seconda della configurazione | Ogni condivisione è una **sandbox** (`cap-std`): `..`, percorsi assoluti e link che escono dalla condivisione vengono rifiutati |
| Revoca | Cambiare la password | **Immediata**, sessioni aperte comprese (`ferrite-server user revoke-key`) |
| Permessi | Per condivisione / ACL | Per utente e per condivisione, sola lettura o lettura-scrittura |
| Codice | C, lunga storia di vulnerabilità critiche | Rust, protocollo e crittografia in Rust (rustls, aws-lc-rs) |

Tutto viene registrato: connessioni, rifiuti, ban, operazioni di scrittura.

Se un dispositivo sconosciuto si connette senza invito, l'app mostra la sua chiave pubblica perché possa essere inviata all'amministratore, che lo autorizza con `ferrite-server user add`.

---

## Mettere il server su Internet

1. **Porta**: inoltra la **porta UDP 7744** del router verso il server (con IPv6 basta aprire il firewall per quella porta). Non serve aprire nessuna porta TCP.
2. **Nome pubblico**: `ferrite-server init --public-host files.example.com`, oppure `public_host = "…"` in `config.toml`, così che i link di invito contengano l'indirizzo giusto. Basta un nome DNS dinamico.
3. **Dietro CGNAT** (frequente in 4G e con alcuni operatori in fibra): passa per Tailscale/WireGuard, oppure per un piccolo VPS.
4. **Verifica l'impronta digitale**: `ferrite-server fingerprint` sul server deve corrispondere a quanto mostrato dal client.

Impostazioni utili in `~/.ferrite-server/config.toml`: `max_connections`, `max_connections_per_ip`, `max_auth_failures`, `ban_seconds`, `handshake_timeout_secs`, `require_address_validation`, `fsync`, `thumb_cache_mb`, `prepare_on_start`, `signature_cache_mb` (cache delle suddivisioni dei file per il trasferimento delta, 1 GB di default, 0 per disattivarla), `signature_precompute_mb` (dimensione a partire dalla quale un file ricevuto viene suddiviso in anticipo, 64 MB di default), `verify_writes` (rilegge dal disco i file ricevuti, attivo di default).

**RAM e SSD come buffer.** Metti la cartella del server (`~/.ferrite-server`) su un SSD, anche se le condivisioni stanno su dischi rigidi:

- **RAM**: un file ricevuto viene scritto in memoria alla velocità della rete mentre il disco recupera in parallelo. Su Linux, un file grande che ne sostituisce un altro viene pubblicato senza attendere il disco (altrimenti ext4 aspetterebbe che tutto sia scritto: 8 s per 2 GB su un disco rigido). La vecchia versione resta nascosta lì accanto finché la nuova non è davvero su disco, e un journal sull'SSD registra ogni pubblicazione in sospeso. Dopo un'interruzione di corrente, ogni file sostituito è o la nuova versione verificata o quella precedente, mai un miscuglio. Con `fsync = true`, il server attende invece che ogni file sia su disco prima di confermare.
- **SSD**: lì vengono conservate le suddivisioni dei file grandi (trasferimento delta), calcolate subito dopo la ricezione, mentre sono ancora in RAM. Un nuovo upload delta quindi non legge nulla dal disco rigido, e un download delta ne legge solo le parti modificate.

**Macchina instabile o senza memoria ECC.** Ferrite è fatto per sopravvivere a un server che va in crash:

- **Ripresa automatica**: se il server si riavvia nel mezzo di una copia (crash, interruzione di corrente, aggiornamento), il client aspetta fino a 15 minuti che torni, si riconnette con la stessa impronta digitale e la stessa chiave, poi riprende ogni file da dove si era fermato. Un server che smette di rispondere viene rilevato entro 30 s. Nell'app, l'azione successiva si riconnette da sola.
- **Errori di RAM**: ogni file ricevuto viene verificato end-to-end (BLAKE3). Su Linux viene anche riletto dal disco una volta scritto (a partire da 256 KiB, in background a bassa priorità): un bit di RAM che si è invertito prima della scrittura viene rilevato, la versione danneggiata viene messa da parte come `name.ferrite-corrompu` e la vecchia versione viene ripristinata se esiste ancora. Il log del server lo segnala come errore.
- **Memoria**: i buffer sono dimensionati in base alla RAM effettivamente disponibile (della macchina, o limite di systemd/Docker), gli strumenti per le miniature hanno un tetto di memoria e le attività in background si mettono in pausa quando la macchina scende sotto il 5% di memoria libera.
- **Watchdog**: con l'unità systemd fornita, un server bloccato viene riavviato dopo un minuto, un server arrestato viene sempre riavviato, Ferrite non può occupare più di metà della RAM e il kernel lo sacrifica per ultimo quando la memoria si esaurisce.

Niente di tutto questo sostituisce la memoria ECC su un server che contiene dati importanti.

Gestione del server:

```
ferrite-server invite --user NAME --share photos:ro --ttl 7d --uses 2
ferrite-server invites | revoke-invite ID
ferrite-server user list | add | remove | revoke-key
ferrite-server share list | add | remove
ferrite-server fingerprint
```

### Avviare il server all'avvio del sistema

- **macOS**: `deploy/install-macos.sh` installa e avvia un agente launchd `fr.ferrite.server` (riavvio automatico, log in `~/.ferrite-server/ferrite-server.log`). `deploy/install-macos.sh --uninstall` lo rimuove. Per condivisioni in Documenti, Foto o su un disco esterno, autorizza `ferrite-server` in **Impostazioni di Sistema → Privacy e sicurezza → Accesso completo al disco**.
- **Linux**: `deploy/ferrite-server.service`, un'unità systemd rafforzata (utente dedicato, sistema in sola lettura, nessuna capability, filtraggio delle chiamate di sistema) con riavvio sistematico, watchdog e tetto di memoria. Le istruzioni sono in cima al file. Ricorda di elencare le cartelle condivise in `ReadWritePaths`.

---

## La CLI `ferrite`

```bash
ferrite connect "ferrite://nas.local:7744?fp=…&invite=…"   # prima connessione
ferrite ls ferrite://nas.local/photos/2025
ferrite get ferrite://nas.local/photos/2025 ~/Desktop/
ferrite put ~/Movies/holidays.mov ferrite://nas.local/photos/2025/
ferrite cp ~/big-folder /Volumes/Backup/                    # copia locale in parallelo + clonazione APFS
ferrite key                                                 # chiave pubblica di questo dispositivo
```

L'app e la CLI condividono la stessa identità e gli stessi server conosciuti (`~/Library/Application Support/Ferrite`; la variabile `FERRITE_CLIENT_DIR` permette di usarne un'altra).

---

## Ferrite Photos

L'app per iPhone e Mac per sfogliare dal server le foto e i video delle vacanze, in stile Instagram: un feed per viaggio, storie "4 anni fa oggi", navigazione per mese, preferiti, una mappa dei luoghi. Le miniature sono generate e messe in cache dal server; l'originale viene scaricato solo per un video o una condivisione.

Tutto è spiegato (per ora in francese) in [apps/FerritePhotos/README.md](https://github.com/redorzo/leopard/blob/main/apps/FerritePhotos/README.md).

---

## Test

```bash
cargo test -p ferrite-core -p ferrite-net -p ferrite-server -p ferrite-app
```

I test end-to-end (`crates/ferrite-server/tests/e2e.rs`) avviano un vero server e verificano, tra le altre cose: il rilevamento di un server contraffatto, gli inviti monouso, il rifiuto di `..` e dei symlink che escono da una condivisione, i trasferimenti paralleli in entrambe le direzioni, la ripresa, le condivisioni in sola lettura, la revoca immediata, il trasferimento delta in entrambe le direzioni, la pubblicazione rapida, la cache delle suddivisioni e un server riavviato nel mezzo di una copia (upload e download riprendono da soli, con un avanzamento esatto). I test unitari riproducono ogni stato possibile dopo un'interruzione di corrente durante una pubblicazione, e la messa da parte di un file danneggiato su disco.

---

## Limiti attuali e prossimi passi

- **Nessun montaggio nel Finder**: Ferrite non è un file system. Le altre app non possono aprire direttamente un file del server (Ferrite prima lo scarica nella sua cache). Un possibile passo successivo: un'estensione File Provider.
- **Nessun monitoraggio in tempo reale**: una cartella locale si aggiorna quando torni all'app, dopo ogni operazione e con ⌘R (ancora niente FSEvents).
- **La copia da server a server** non è supportata (bisogna passare dal Mac).
- **Il trascinamento da Ferrite al Finder** non è supportato (il contrario funziona).
- Per ora l'interfaccia è solo in francese.
- Nessun client grafico per Windows o Linux (la CLI e il server girano su Linux).
- Solo firma ad hoc: su un altro Mac, apri l'app la prima volta con clic destro → Apri, oppure firmala con un certificato Developer ID e sottoponila a notarizzazione.

## Contribuire

Issue e pull request sono benvenute. Esegui i test qui sopra prima di inviare una modifica, e non fare mai commit di indirizzi IP, percorsi o nomi reali: usa `203.0.113.x`, `2001:db8::` e `alice` negli esempi e nei test.

Le traduzioni di questa pagina potrebbero essere in ritardo rispetto alla versione inglese, che fa da riferimento.

## Licenza

[MIT](https://github.com/redorzo/leopard/blob/main/LICENSE).
