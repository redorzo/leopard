<p align="center"><img src="../logo.png" width="128" alt="Leopard"></p>

# Leopard

**Ein besserer Finder für macOS, geschrieben in Rust, gebaut für schnelles Kopieren über das Netzwerk, mit einem eigenen sicheren Dateiserver, den man bedenkenlos ins Internet stellen kann.**

[English](https://github.com/redorzo/leopard) · [Français](https://github.com/redorzo/leopard/blob/main/README.md) · [Español](https://github.com/redorzo/leopard/blob/main/docs/i18n/README.es.md) · **Deutsch** · [Italiano](https://github.com/redorzo/leopard/blob/main/docs/i18n/README.it.md) · [Português](https://github.com/redorzo/leopard/blob/main/docs/i18n/README.pt-BR.md) · [Nederlands](https://github.com/redorzo/leopard/blob/main/docs/i18n/README.nl.md) · [Polski](https://github.com/redorzo/leopard/blob/main/docs/i18n/README.pl.md) · [Türkçe](https://github.com/redorzo/leopard/blob/main/docs/i18n/README.tr.md) · [Русский](https://github.com/redorzo/leopard/blob/main/docs/i18n/README.ru.md) · [Українська](https://github.com/redorzo/leopard/blob/main/docs/i18n/README.uk.md) · [العربية](https://github.com/redorzo/leopard/blob/main/docs/i18n/README.ar.md) · [हिन्दी](https://github.com/redorzo/leopard/blob/main/docs/i18n/README.hi.md) · [Bahasa Indonesia](https://github.com/redorzo/leopard/blob/main/docs/i18n/README.id.md) · [Tiếng Việt](https://github.com/redorzo/leopard/blob/main/docs/i18n/README.vi.md) · [简体中文](https://github.com/redorzo/leopard/blob/main/docs/i18n/README.zh-CN.md) · [日本語](https://github.com/redorzo/leopard/blob/main/docs/i18n/README.ja.md) · [한국어](https://github.com/redorzo/leopard/blob/main/docs/i18n/README.ko.md)

> **Name.** Leopard ist der Name des Projekts, **Ferrite** der Name seines Übertragungsprotokolls. Vorerst tragen die App, die Binärdateien und die Rust-Crates noch den Namen Ferrite (`Ferrite.app`, `ferrite-server`, `ferrite`, `ferrite-*`); die folgenden Befehle verwenden diese Namen.

<p align="center"><img src="../screenshot.png" width="900" alt="Leopard"></p>

Vier Komponenten teilen sich dieselbe Engine:

| | Was | Wo |
|---|---|---|
| **Ferrite.app** | Dual-Pane-Dateimanager für macOS, lokal und entfernt | `crates/ferrite-app` |
| **ferrite-server** | Dateiserver mit QUIC + TLS 1.3, ohne Passwörter, ein Ersatz für Samba | `crates/ferrite-server` |
| **ferrite** | Kommandozeilenwerkzeug: `ls`, `get`, `put`, `cp`… | `crates/ferrite-cli` |
| **Ferrite Photos** | iPhone- und Mac-App im Instagram-Stil, um deine Erinnerungen vom Server zu durchstöbern | `apps/FerritePhotos` |

---

## Schnellstart

Voraussetzungen: macOS 12 oder neuer, [Rust](https://rustup.rs) 1.85 oder neuer (Edition 2024), Xcode-Befehlszeilentools (`xcode-select --install`).

```bash
scripts/bundle-macos.sh
```

Dieses Skript baut im Release-Modus (LTO) und erzeugt:

- `dist/Ferrite.app`: die App, ad-hoc-signiert, zum Ziehen nach `/Applications`;
- `dist/ferrite-server`: den Server;
- `dist/ferrite`: die CLI.

Für schnellere Iterationen während der Entwicklung: `PROFILE=debug scripts/bundle-macos.sh` oder `cargo run -p ferrite-app`.

### Ein Server in 3 Befehlen

Auf dem Rechner, auf dem die Dateien liegen (Mac, Linux-NAS, VPS…):

```bash
ferrite-server init --share photos=/Volumes/Data/Photos --share docs=/srv/docs
```

```bash
ferrite-server invite --user alice --share '*'
```

```bash
ferrite-server run
```

`invite` gibt einen Link `ferrite://host:7744?fp=…&invite=…` aus (und einen QR-Code fürs iPhone). In Ferrite.app: **Se connecter…** (Verbinden) → Link einfügen. Der Link enthält den Fingerprint des Servers, der den Server schon bei der allerersten Verbindung authentifiziert, und eine Einmal-Einladung, die den Schlüssel des Geräts registriert. Danach ist nichts mehr zu tun: Das Gerät wird bei jeder Verbindung wiedererkannt.

Du kannst die App auch direkt mit einem Ordner oder einem Server öffnen, ein Argument pro Bereich:

```bash
open -a Ferrite --args ~/Downloads "ferrite://nas.local/photos/2025"
```

---

## Die App

Ferrite sieht aus wie der Finder: Seitenleiste (Favoriten, Orte, Ferrite-Server), einheitliche Symbolleiste mit den Ampel-Buttons, echte Systemsymbole (spezielle Ordner, Apps, Dateitypen), lokalisierte Namen, Spalten Name / Änderungsdatum / Größe / Art, Pfadleiste und Statusleiste, Listen- oder Symbolansicht (⌘1 / ⌘2), helles oder dunkles Design passend zum System sowie die Akzentfarbe von macOS. Die Oberfläche ist derzeit auf Französisch. Was es darüber hinaus kann:

- **Zwei Bereiche** (abschaltbar): Kopieren ist F5, Verschieben ist F6. Drag & Drop zwischen den Bereichen, auf die Seitenleiste oder aus dem Finder.
- **Lokal und entfernt in derselben Oberfläche**: In einer Server-Freigabe navigiert man wie in einem Ordner. Vom Mac auf den Server kopieren, vom Server auf den Mac, verschieben, umbenennen, löschen, Ordner anlegen.
- **Übertragungswarteschlange**: Live-Durchsatz, Restzeit, übersprungene Dateien, detaillierte Fehler, Abbrechen. Identische Dateien, die am Ziel bereits vorhanden sind, werden erkannt und übersprungen.
- **Sofortige Auflistung**: `getattrlistbulk` (ein Systemaufruf für Hunderte von Einträgen), virtualisierte Liste (100.000 Dateien bremsen die Anzeige nicht aus), natürliche Sortierung („Foto 2“ vor „Foto 10“).
- **Suche**: Das Suchfeld in der Symbolleiste filtert während der Eingabe; **Return** durchsucht alle Unterordner, lokal und auf dem Server. Einen Pfad eingeben (`/…` oder `~/…`) und Return drücken, um direkt dorthin zu springen.
- **Quick Look** (Leertaste), Öffnen einer entfernten Datei (in den Cache geladen, dann geöffnet), Papierkorb für lokale Dateien, Volumes und externe Laufwerke in der Seitenleiste.
- **Konflikte**: intelligentes „Beide behalten“ (identische Dateien werden übersprungen, andere in „Name 2“ umbenannt), Ersetzen oder Überspringen. Einstellbar unter **Réglages** (Einstellungen), zusammen mit Parallelität, Kompression und Fortsetzen.

### Tastenkürzel

| Taste | Aktion |
|---|---|
| ↑ ↓, ⇞ ⇟, ↖ ↘ | Bewegen (⇧ erweitert die Auswahl) |
| Return, ⌘↓ | Öffnen |
| ⌘↑, ⌫ | Übergeordneter Ordner |
| ⌘[ ⌘] | Zurück / vorwärts |
| Tab | Bereich wechseln |
| Leertaste | Quick Look |
| ⌘C ⌘X ⌘V, ⌥⌘V | Kopieren, ausschneiden, einsetzen, hierher bewegen |
| F5 / F6 | In den anderen Bereich kopieren / verschieben |
| F2 | Umbenennen |
| ⇧⌘N | Neuer Ordner |
| ⌘⌫ | In den Papierkorb legen (auf einem Server löschen, mit Bestätigung) |
| ⌘F, ⇧⌘G | Suchen / Gehe zu Ordner |
| ⌘1 / ⌘2 | Symbolansicht / Listenansicht |
| ⌘R | Aktualisieren |
| ⇧⌘. | Versteckte Dateien anzeigen |
| Buchstaben | Zur Datei springen, die mit ihnen beginnt |

Dieselben Aktionen finden sich im Kontextmenü (Rechtsklick) und im Menü „…“ der Symbolleiste.

---

## Architektur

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

Die Oberfläche blockiert nie: Alles, was die Platte oder das Netzwerk berührt, läuft auf einer separaten tokio-Runtime und gelangt über einen Channel zurück zur Oberfläche.

---

## Warum es schneller ist als der Finder und SMB

**Lokal**

- Kopie auf demselben APFS-Volume: **Klonen** (`clonefile`) statt Kopieren. Sofort, unabhängig von der Größe, und kein einziges zusätzliches Byte auf der Platte.
- Mehrere Dateien werden **parallel** kopiert (standardmäßig 8 Worker): ein enormer Gewinn auf SSDs und bei Tausenden kleiner Dateien, wo der Finder meist eine nach der anderen kopiert.
- Leere Bereiche von Disk-Images und virtuellen Maschinen bleiben **Löcher** (Sparse-Dateien), statt geschrieben zu werden.
- Auflistung mit einem einzigen gebündelten Systemaufruf (`getattrlistbulk`) statt `readdir` gefolgt von einem `stat` pro Datei.

**Über das Netzwerk**

- **QUIC** (UDP): Jede Datei reist auf ihrem eigenen Stream. Dutzende Dateien sind gleichzeitig unterwegs, was die Latenz verbirgt. SMB dagegen reiht Anfrage/Antwort-Roundtrips aneinander: Bei 30 ms Ping bricht es mit vielen kleinen Dateien ein.
- **BBR**-Überlastkontrolle und große Fenster: voller Durchsatz auch über WLAN, 4G oder lange Distanzen, ohne beim ersten verlorenen Paket einzubrechen.
- Gebündeltes UDP-Senden unter macOS (`sendmsg_x`/`recvmsg_x`) für den Server und die CLI.
- **Adaptive zstd**-Kompression: an für das, was sich komprimieren lässt (Text, Logs, Code), automatisch aus für Fotos, Videos und Archive.
- **Delta-Übertragung**: Wenn auf der anderen Seite bereits eine Version der Datei existiert (virtuelle Maschine, Datenbank, Fotokatalog, bearbeitetes Archiv…), werden nur ihre geänderten Teile übertragen. Beide Seiten zerlegen die Datei anhand ihres Inhalts (FastCDC), sodass eine Einfügung am Anfang nicht alles verschiebt. Automatisch ab 4 MiB, für Uploads und Downloads, auch wenn die alte Version neben der neuen erhalten bleibt.
- **RAM und SSD als Puffer** auf dem Server: bis zu 512 MB werden im Voraus empfangen, wenn die Platte ausgelastet ist, große ersetzte Dateien werden veröffentlicht, ohne auf die Platte zu warten, und ein Cache der Dateizerlegungen liegt auf einer SSD (siehe „Den Server ins Internet stellen“). Auf einem NAS mit Festplatten liest ein Delta-Download von 4,3 GB nur die 0,4 GB, die sich geändert haben.
- **Fortsetzen** unterbrochener Übertragungen und **BLAKE3**-Integritätsprüfung jeder vollständigen Datei.
- Schreiben in eine versteckte Teildatei, die durch atomares Umbenennen veröffentlicht wird: niemals eine halb kopierte Datei, die wie eine echte aussieht.

Alle Kopien sind bitgenau: niemals ein verlustbehafteter Modus.

---

## Sicherheit: Warum es ins Internet darf (und Samba nicht)

| | Samba / SMB | Ferrite |
|---|---|---|
| Exposition | TCP 445 (+137-139), darf **niemals** zum Internet hin geöffnet werden | Ein einziger Port **UDP 7744**, dafür ausgelegt, öffentlich zu sein |
| Verschlüsselung | Optional, je nach Version und Konfiguration | **TLS 1.3 verpflichtend**, hybrider Post-Quanten-Schlüsselaustausch (X25519 + ML-KEM-768) |
| Serveridentität | Selten geprüft | Zertifikat **per Fingerprint gepinnt**, im Einladungslink mitgeliefert. Blockierende Warnung, wenn es sich ändert |
| Authentifizierung | Passwort (NTLM: Offline-Angriffe, Relaying) | **Kein Passwort**: ein Ed25519-Schlüssel pro Gerät, Signatur an den TLS-Kanal gebunden (ein Man-in-the-Middle kann sie nicht wiederverwenden) |
| Gerät hinzufügen | Konto anlegen, Passwort verschicken | Einmalige, ablaufende **Einladung**, gehasht gespeichert |
| Brute Force | Standardmäßig nichts (fail2ban nachrüsten) | Automatische Sperre pro IP (pro /64 bei IPv6), Verbindungs- und Handshake-Limits pro Präfix, QUIC-Adressvalidierung gegen Spoofing und Amplification |
| Abschottung | Symlinks und „wide links“ je nach Konfiguration | Jede Freigabe ist eine **Sandbox** (`cap-std`): `..`, absolute Pfade und Links, die die Freigabe verlassen, werden abgewiesen |
| Widerruf | Passwort ändern | **Sofort**, offene Sitzungen eingeschlossen (`ferrite-server user revoke-key`) |
| Berechtigungen | Pro Freigabe / ACL | Pro Benutzer und pro Freigabe, nur lesen oder lesen und schreiben |
| Code | C, lange Geschichte kritischer Sicherheitslücken | Rust, Protokoll und Kryptografie in Rust (rustls, aws-lc-rs) |

Alles wird protokolliert: Verbindungen, Abweisungen, Sperren, Schreibvorgänge.

Verbindet sich ein unbekanntes Gerät ohne Einladung, zeigt die App seinen öffentlichen Schlüssel an, damit er an den Administrator geschickt werden kann, der das Gerät mit `ferrite-server user add` autorisiert.

---

## Den Server ins Internet stellen

1. **Port**: Leite den **UDP-Port 7744** an deinem Router auf den Server weiter (bei IPv6 genügt es, die Firewall für diesen Port zu öffnen). Es muss kein TCP-Port geöffnet werden.
2. **Öffentlicher Name**: `ferrite-server init --public-host files.example.com` oder `public_host = "…"` in `config.toml`, damit die Einladungslinks die richtige Adresse enthalten. Ein DynDNS-Name genügt.
3. **Hinter CGNAT** (häufig bei 4G und bei manchen Glasfaseranbietern): über Tailscale/WireGuard oder einen kleinen VPS gehen.
4. **Fingerprint prüfen**: `ferrite-server fingerprint` auf dem Server muss mit dem übereinstimmen, was der Client anzeigt.

Nützliche Einstellungen in `~/.ferrite-server/config.toml`: `max_connections`, `max_connections_per_ip`, `max_auth_failures`, `ban_seconds`, `handshake_timeout_secs`, `require_address_validation`, `fsync`, `thumb_cache_mb`, `prepare_on_start`, `signature_cache_mb` (Cache der Dateizerlegungen für die Delta-Übertragung, standardmäßig 1 GB, 0 zum Deaktivieren), `signature_precompute_mb` (Größe, ab der eine empfangene Datei vorab zerlegt wird, standardmäßig 64 MB), `verify_writes` (liest empfangene Dateien erneut von der Platte, standardmäßig aktiv).

**RAM und SSD als Puffer.** Lege den Ordner des Servers (`~/.ferrite-server`) auf eine SSD, auch wenn die Freigaben auf Festplatten liegen:

- **RAM**: Eine empfangene Datei wird mit Netzwerkgeschwindigkeit in den Speicher geschrieben, während die Platte parallel aufholt. Unter Linux wird eine große Datei, die eine andere ersetzt, veröffentlicht, ohne auf die Platte zu warten (ext4 würde sonst warten, bis alles geschrieben ist: 8 s für 2 GB auf einer Festplatte). Die alte Version bleibt versteckt daneben liegen, bis die neue wirklich auf der Platte ist, und ein Journal auf der SSD verzeichnet jede ausstehende Veröffentlichung. Nach einem Stromausfall ist jede ersetzte Datei entweder die neue, geprüfte Version oder die vorherige, niemals eine Mischung. Mit `fsync = true` wartet der Server stattdessen, bis jede Datei auf der Platte ist, bevor er bestätigt.
- **SSD**: Dort werden die Zerlegungen großer Dateien (Delta-Übertragung) gespeichert, direkt nach dem Empfang berechnet, solange sie noch im RAM liegen. Ein neuer Delta-Upload liest dann nichts von der Festplatte, und ein Delta-Download liest von ihr nur die geänderten Teile.

**Instabiler Rechner oder kein ECC-Speicher.** Ferrite ist darauf ausgelegt, einen abstürzenden Server zu überstehen:

- **Automatisches Fortsetzen**: Startet der Server mitten in einer Kopie neu (Absturz, Stromausfall, Update), wartet der Client bis zu 15 Minuten auf seine Rückkehr, verbindet sich mit demselben Fingerprint und demselben Schlüssel neu und setzt dann jede Datei dort fort, wo sie unterbrochen wurde. Ein stummer Server wird innerhalb von 30 s erkannt. In der App verbindet die nächste Aktion von selbst neu.
- **RAM-Fehler**: Jede empfangene Datei wird Ende-zu-Ende geprüft (BLAKE3). Unter Linux wird sie nach dem Schreiben außerdem erneut von der Platte gelesen (ab 256 KiB, im Hintergrund mit niedriger Priorität): Ein RAM-Bit, das vor dem Schreiben gekippt ist, wird erkannt, die beschädigte Version wird als `name.ferrite-corrompu` beiseitegelegt und die alte Version wiederhergestellt, sofern sie noch existiert. Das Server-Log meldet dies als Fehler.
- **Speicher**: Puffer werden nach dem tatsächlich verfügbaren RAM bemessen (Rechner oder systemd-/Docker-Limit), die Werkzeuge für Vorschaubilder haben eine Speicherobergrenze, und Hintergrundaufgaben pausieren, wenn der Rechner unter 5 % freien Speicher fällt.
- **Watchdog**: Mit der mitgelieferten systemd-Unit wird ein eingefrorener Server nach einer Minute neu gestartet, ein gestoppter Server immer neu gestartet, Ferrite kann nicht mehr als die Hälfte des RAM belegen, und der Kernel opfert ihn als Letztes, wenn der Speicher ausgeht.

Nichts davon ersetzt ECC-Speicher auf einem Server, der wichtige Daten enthält.

Server verwalten:

```
ferrite-server invite --user NAME --share photos:ro --ttl 7d --uses 2
ferrite-server invites | revoke-invite ID
ferrite-server user list | add | remove | revoke-key
ferrite-server share list | add | remove
ferrite-server fingerprint
```

### Den Server beim Systemstart starten

- **macOS**: `deploy/install-macos.sh` installiert und startet einen launchd-Agenten `fr.ferrite.server` (automatischer Neustart, Log in `~/.ferrite-server/ferrite-server.log`). `deploy/install-macos.sh --uninstall` entfernt ihn. Für Freigaben in Dokumente, Fotos oder auf einem externen Laufwerk muss `ferrite-server` unter **Systemeinstellungen → Datenschutz & Sicherheit → Festplattenvollzugriff** erlaubt werden.
- **Linux**: `deploy/ferrite-server.service`, eine gehärtete systemd-Unit (eigener Benutzer, schreibgeschütztes System, keine Capabilities, Filterung von Systemaufrufen) mit konsequentem Neustart, Watchdog und Speicherobergrenze. Die Anleitung steht am Anfang der Datei. Denk daran, die freigegebenen Ordner in `ReadWritePaths` einzutragen.

---

## Die `ferrite`-CLI

```bash
ferrite connect "ferrite://nas.local:7744?fp=…&invite=…"   # erste Verbindung
ferrite ls ferrite://nas.local/photos/2025
ferrite get ferrite://nas.local/photos/2025 ~/Desktop/
ferrite put ~/Movies/holidays.mov ferrite://nas.local/photos/2025/
ferrite cp ~/big-folder /Volumes/Backup/                    # parallele lokale Kopie + APFS-Klonen
ferrite key                                                 # öffentlicher Schlüssel dieses Geräts
```

Die App und die CLI teilen sich dieselbe Identität und dieselben bekannten Server (`~/Library/Application Support/Ferrite`; mit der Variable `FERRITE_CLIENT_DIR` lässt sich ein anderer Ordner verwenden).

---

## Ferrite Photos

Die iPhone- und Mac-App, um deine Urlaubsfotos und -videos vom Server im Instagram-Stil zu durchstöbern: ein Feed pro Reise, Storys „heute vor 4 Jahren“, Navigation nach Monaten, Favoriten, eine Karte der Orte. Vorschaubilder werden vom Server erzeugt und zwischengespeichert; das Original wird nur für ein Video oder zum Teilen heruntergeladen.

Alles wird (vorerst auf Französisch) in [apps/FerritePhotos/README.md](https://github.com/redorzo/leopard/blob/main/apps/FerritePhotos/README.md) erklärt.

---

## Tests

```bash
cargo test -p ferrite-core -p ferrite-net -p ferrite-server -p ferrite-app
```

Die End-to-End-Tests (`crates/ferrite-server/tests/e2e.rs`) starten einen echten Server und prüfen unter anderem: die Erkennung eines gefälschten Servers, Einmal-Einladungen, die Abweisung von `..` und von Symlinks, die eine Freigabe verlassen, parallele Übertragungen in beide Richtungen, das Fortsetzen, schreibgeschützte Freigaben, den sofortigen Widerruf, die Delta-Übertragung in beide Richtungen, die schnelle Veröffentlichung, den Zerlegungs-Cache und einen Server, der mitten in einer Kopie neu gestartet wird (Upload und Download setzen von selbst fort, mit exaktem Fortschritt). Unit-Tests spielen jeden möglichen Zustand nach einem Stromausfall während einer Veröffentlichung durch, ebenso das Beiseitelegen einer auf der Platte beschädigten Datei.

---

## Aktuelle Grenzen und nächste Schritte

- **Kein Einhängen im Finder**: Ferrite ist kein Dateisystem. Andere Apps können eine Serverdatei nicht direkt öffnen (Ferrite lädt sie zuerst in seinen Cache). Ein möglicher nächster Schritt: eine File-Provider-Erweiterung.
- **Keine Live-Überwachung**: Ein lokaler Ordner wird aktualisiert, wenn du zur App zurückkehrst, nach jeder Operation und mit ⌘R (noch kein FSEvents).
- **Kopieren von Server zu Server** wird nicht unterstützt (Umweg über den Mac).
- **Ziehen von Ferrite in den Finder** wird nicht unterstützt (die umgekehrte Richtung funktioniert).
- Die Oberfläche ist vorerst nur auf Französisch.
- Kein grafischer Client für Windows oder Linux (die CLI und der Server laufen unter Linux).
- Nur Ad-hoc-Signatur: Auf einem anderen Mac die App beim ersten Mal per Rechtsklick → Öffnen starten, oder sie mit einem Developer-ID-Zertifikat signieren und notarisieren.

## Mitwirken

Issues und Pull Requests sind willkommen. Bitte führe die obigen Tests aus, bevor du eine Änderung einreichst, und committe niemals echte IP-Adressen, Pfade oder Namen: Verwende `203.0.113.x`, `2001:db8::` und `alice` in Beispielen und Tests.

Übersetzungen dieser Seite können der englischen Version hinterherhinken; maßgeblich ist die englische Version.

## Lizenz

[MIT](https://github.com/redorzo/leopard/blob/main/LICENSE).
