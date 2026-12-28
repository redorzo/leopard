<p align="center"><img src="../logo.png" width="128" alt="Leopard"></p>

# Leopard

**Lepszy Finder dla macOS, napisany w Rust, stworzony do szybkiego kopiowania przez sieć, z własnym bezpiecznym serwerem plików, który można bez obaw wystawić do internetu.**

[English](https://github.com/redorzo/leopard) · [Français](https://github.com/redorzo/leopard/blob/main/README.md) · [Español](https://github.com/redorzo/leopard/blob/main/docs/i18n/README.es.md) · [Deutsch](https://github.com/redorzo/leopard/blob/main/docs/i18n/README.de.md) · [Italiano](https://github.com/redorzo/leopard/blob/main/docs/i18n/README.it.md) · [Português](https://github.com/redorzo/leopard/blob/main/docs/i18n/README.pt-BR.md) · [Nederlands](https://github.com/redorzo/leopard/blob/main/docs/i18n/README.nl.md) · **Polski** · [Türkçe](https://github.com/redorzo/leopard/blob/main/docs/i18n/README.tr.md) · [Русский](https://github.com/redorzo/leopard/blob/main/docs/i18n/README.ru.md) · [Українська](https://github.com/redorzo/leopard/blob/main/docs/i18n/README.uk.md) · [العربية](https://github.com/redorzo/leopard/blob/main/docs/i18n/README.ar.md) · [हिन्दी](https://github.com/redorzo/leopard/blob/main/docs/i18n/README.hi.md) · [Bahasa Indonesia](https://github.com/redorzo/leopard/blob/main/docs/i18n/README.id.md) · [Tiếng Việt](https://github.com/redorzo/leopard/blob/main/docs/i18n/README.vi.md) · [简体中文](https://github.com/redorzo/leopard/blob/main/docs/i18n/README.zh-CN.md) · [日本語](https://github.com/redorzo/leopard/blob/main/docs/i18n/README.ja.md) · [한국어](https://github.com/redorzo/leopard/blob/main/docs/i18n/README.ko.md)

> **Nazwa.** Leopard to nazwa projektu, a **Ferrite** to nazwa jego protokołu przesyłania. Na razie aplikacja, pliki binarne i crate'y Rusta nadal noszą nazwę Ferrite (`Ferrite.app`, `ferrite-server`, `ferrite`, `ferrite-*`), a poniższe polecenia używają tych nazw.

<p align="center"><img src="../screenshot.png" width="900" alt="Leopard"></p>

Cztery elementy korzystają z tego samego silnika:

| | Co | Gdzie |
|---|---|---|
| **Ferrite.app** | Dwupanelowy menedżer plików dla macOS, lokalnych i zdalnych | `crates/ferrite-app` |
| **ferrite-server** | Serwer plików na QUIC + TLS 1.3, bez haseł, zamiennik Samby | `crates/ferrite-server` |
| **ferrite** | Narzędzie wiersza poleceń: `ls`, `get`, `put`, `cp`… | `crates/ferrite-cli` |
| **Ferrite Photos** | Aplikacja na iPhone'a i Maca w stylu Instagrama do przeglądania wspomnień z serwera | `apps/FerritePhotos` |

---

## Szybki start

Wymagania: macOS 12 lub nowszy, [Rust](https://rustup.rs) 1.85 lub nowszy (edition 2024), narzędzia wiersza poleceń Xcode (`xcode-select --install`).

```bash
scripts/bundle-macos.sh
```

Ten skrypt buduje projekt w trybie release (LTO) i tworzy:

- `dist/Ferrite.app`: aplikację z podpisem ad hoc, do przeciągnięcia do `/Applications`;
- `dist/ferrite-server`: serwer;
- `dist/ferrite`: CLI.

Aby szybciej iterować podczas prac nad kodem: `PROFILE=debug scripts/bundle-macos.sh` lub `cargo run -p ferrite-app`.

### Serwer w 3 poleceniach

Na maszynie, na której znajdują się pliki (Mac, NAS z Linuksem, VPS…):

```bash
ferrite-server init --share photos=/Volumes/Data/Photos --share docs=/srv/docs
```

```bash
ferrite-server invite --user alice --share '*'
```

```bash
ferrite-server run
```

`invite` wyświetla link `ferrite://host:7744?fp=…&invite=…` (oraz kod QR dla iPhone'a). W Ferrite.app: **Se connecter…** (Połącz) → wklej link. Link zawiera odcisk palca serwera, który uwierzytelnia serwer już przy pierwszym połączeniu, oraz jednorazowe zaproszenie, które rejestruje klucz urządzenia. Potem nie trzeba już nic robić: urządzenie jest rozpoznawane przy każdym połączeniu.

Aplikację można też otworzyć od razu w folderze lub na serwerze, jeden argument na panel:

```bash
open -a Ferrite --args ~/Downloads "ferrite://nas.local/photos/2025"
```

---

## Aplikacja

Ferrite wygląda jak Finder: pasek boczny (Ulubione, Miejsca, serwery Ferrite), zunifikowany pasek narzędzi z przyciskami „sygnalizacji świetlnej”, prawdziwe ikony systemowe (foldery specjalne, aplikacje, typy plików), zlokalizowane nazwy, kolumny Nazwa / Data modyfikacji / Wielkość / Rodzaj, pasek ścieżki i pasek stanu, widok listy lub ikon (⌘1 / ⌘2), jasny lub ciemny motyw zgodny z systemem oraz kolor akcentu macOS. Interfejs jest obecnie po francusku. Co oferuje ponadto:

- **Dwa panele** (można je wyłączyć): kopiowanie to F5, przenoszenie to F6. Przeciąganie i upuszczanie między panelami, na pasek boczny lub z Findera.
- **Pliki lokalne i zdalne w tym samym interfejsie**: udział na serwerze przegląda się jak zwykły folder. Kopiowanie z Maca na serwer i z serwera na Maca, przenoszenie, zmiana nazwy, usuwanie, tworzenie folderów.
- **Kolejka transferów**: bieżąca przepustowość, pozostały czas, pominięte pliki, szczegółowe błędy, anulowanie. Identyczne pliki, które już są w miejscu docelowym, zostają rozpoznane i pominięte.
- **Natychmiastowe listowanie**: `getattrlistbulk` (jedno wywołanie systemowe na setki wpisów), zwirtualizowana lista (100 000 plików nie spowalnia wyświetlania), naturalne sortowanie („zdjęcie 2” przed „zdjęcie 10”).
- **Wyszukiwanie**: pole wyszukiwania na pasku narzędzi filtruje w trakcie pisania; **Return** przeszukuje wszystkie podfoldery, lokalnie i na serwerze. Wpisz ścieżkę (`/…` lub `~/…`) i naciśnij Return, aby przejść prosto do niej.
- **Quick Look** (Spacja), otwieranie zdalnego pliku (najpierw pobieranego do pamięci podręcznej, potem otwieranego), Kosz dla plików lokalnych, woluminy i dyski zewnętrzne na pasku bocznym.
- **Konflikty**: inteligentne „zachowaj oba” (identyczne pliki są pomijane, pozostałe dostają nazwę „nazwa 2”), zastąpienie lub pominięcie. Do skonfigurowania w **Réglages** (Ustawienia), razem z równoległością, kompresją i wznawianiem.

### Skróty klawiszowe

| Klawisz | Działanie |
|---|---|
| ↑ ↓, ⇞ ⇟, ↖ ↘ | Nawigacja (⇧, aby rozszerzyć zaznaczenie) |
| Return, ⌘↓ | Otwórz |
| ⌘↑, ⌫ | Folder nadrzędny |
| ⌘[ ⌘] | Wstecz / dalej |
| Tab | Przełącz panel |
| Spacja | Quick Look |
| ⌘C ⌘X ⌘V, ⌥⌘V | Kopiuj, wytnij, wklej, przenieś tutaj |
| F5 / F6 | Kopiuj / przenieś do drugiego panelu |
| F2 | Zmień nazwę |
| ⇧⌘N | Nowy folder |
| ⌘⌫ | Przenieś do Kosza (na serwerze: usuń, z potwierdzeniem) |
| ⌘F, ⇧⌘G | Szukaj / idź do folderu |
| ⌘1 / ⌘2 | Widok ikon / widok listy |
| ⌘R | Odśwież |
| ⇧⌘. | Pokaż ukryte pliki |
| litery | Przejdź do pliku, którego nazwa zaczyna się od nich |

Te same działania są dostępne w menu kontekstowym (prawy przycisk myszy) i w menu „…” na pasku narzędzi.

---

## Architektura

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

Interfejs nigdy się nie blokuje: wszystko, co dotyka dysku lub sieci, działa w osobnym runtime tokio i wraca do interfejsu przez kanał.

---

## Dlaczego jest szybszy niż Finder i SMB

**Lokalnie**

- Kopiowanie w obrębie tego samego woluminu APFS: **klonowanie** (`clonefile`) zamiast kopiowania. Natychmiastowe bez względu na rozmiar i bez ani jednego dodatkowego bajta na dysku.
- Kilka plików kopiowanych **równolegle** (domyślnie 8 workerów): ogromny zysk na dyskach SSD i przy tysiącach małych plików, gdzie Finder kopiuje przeważnie jeden po drugim.
- Puste obszary obrazów dysków i maszyn wirtualnych pozostają **dziurami** (sparse files), zamiast być zapisywane.
- Listowanie jednym zbiorczym wywołaniem systemowym (`getattrlistbulk`) zamiast `readdir`, po którym następuje osobny `stat` dla każdego pliku.

**Przez sieć**

- **QUIC** (UDP): każdy plik jest przesyłany własnym strumieniem. Dziesiątki plików są w drodze jednocześnie, co maskuje opóźnienia. SMB natomiast łączy w łańcuch kolejne cykle żądanie/odpowiedź: przy pingu 30 ms załamuje się przy wielu małych plikach.
- Kontrola przeciążenia **BBR** i duże okna: pełna przepustowość nawet przez Wi-Fi, 4G czy na duże odległości, bez załamania przy pierwszym utraconym pakiecie.
- Zbiorcze wysyłanie pakietów UDP na macOS (`sendmsg_x`/`recvmsg_x`) dla serwera i CLI.
- Kompresja **adaptacyjna zstd**: włączona dla tego, co się kompresuje (tekst, logi, kod), automatycznie wyłączana dla zdjęć, filmów i archiwów.
- **Transfer delta**: gdy po drugiej stronie istnieje już wersja pliku (maszyna wirtualna, baza danych, katalog zdjęć, edytowane archiwum…), przesyłane są tylko jego zmienione części. Obie strony dzielą plik według zawartości (FastCDC), więc wstawienie danych na początku nie przesuwa całej reszty. Automatycznie od 4 MiB, przy wysyłaniu i pobieraniu, również wtedy, gdy stara wersja jest przechowywana obok nowej.
- **RAM i SSD jako bufory** na serwerze: do 512 MB odbieranych z wyprzedzeniem, gdy dysk jest zajęty, duże zastępowane pliki publikowane bez czekania na dysk oraz pamięć podręczna podziałów plików na SSD (patrz „Wystawianie serwera do internetu”). Na NAS-ie z dyskami twardymi pobieranie delta pliku o rozmiarze 4,3 GB odczytuje tylko 0,4 GB, które się zmieniły.
- **Wznawianie** przerwanych transferów oraz sprawdzanie integralności każdego kompletnego pliku za pomocą **BLAKE3**.
- Zapis do ukrytego pliku częściowego, publikowanego atomowym rename: nigdy nie powstaje w połowie skopiowany plik, który wygląda jak prawdziwy.

Wszystkie kopie są identyczne co do bitu: nigdy żadnego trybu stratnego.

---

## Bezpieczeństwo: dlaczego może działać w internecie (a Samba nie)

| | Samba / SMB | Ferrite |
|---|---|---|
| Ekspozycja | TCP 445 (+137-139), **nigdy** nie otwierać do internetu | Jeden port **UDP 7744**, zaprojektowany jako publiczny |
| Szyfrowanie | Opcjonalne, zależnie od wersji i konfiguracji | **Obowiązkowe TLS 1.3**, hybrydowa postkwantowa wymiana kluczy (X25519 + ML-KEM-768) |
| Tożsamość serwera | Rzadko weryfikowana | Certyfikat **przypięty po odcisku palca**, przekazanym w linku z zaproszeniem. Blokujący alert, jeśli się zmieni |
| Uwierzytelnianie | Hasło (NTLM: ataki offline, relaying) | **Bez hasła**: jeden klucz Ed25519 na urządzenie, podpis powiązany z kanałem TLS (atakujący typu man-in-the-middle nie może go odtworzyć) |
| Dodanie urządzenia | Utworzenie konta, wysłanie hasła | Jednorazowe, wygasające **zaproszenie**, przechowywane jako hash |
| Brute force | Domyślnie nic (trzeba dodać fail2ban) | Automatyczne blokowanie per IP (per /64 w IPv6), limity połączeń i handshake'ów na prefiks, walidacja adresu QUIC chroniąca przed spoofingiem i amplifikacją |
| Izolacja | Symlinki i „wide links” zależnie od konfiguracji | Każdy udział to **sandbox** (`cap-std`): `..`, ścieżki bezwzględne i linki wychodzące poza udział są odrzucane |
| Odwołanie dostępu | Zmiana hasła | **Natychmiastowe**, łącznie z otwartymi sesjami (`ferrite-server user revoke-key`) |
| Uprawnienia | Na poziomie udziału / ACL | Na poziomie użytkownika i udziału, tylko do odczytu lub do odczytu i zapisu |
| Kod | C, długa historia krytycznych podatności | Rust, protokół i kryptografia w Rust (rustls, aws-lc-rs) |

Wszystko jest logowane: połączenia, odmowy, blokady, operacje zapisu.

Jeśli nieznane urządzenie połączy się bez zaproszenia, aplikacja pokazuje jego klucz publiczny, aby można go było wysłać administratorowi, który autoryzuje urządzenie poleceniem `ferrite-server user add`.

---

## Wystawianie serwera do internetu

1. **Port**: przekieruj na routerze **port UDP 7744** na serwer (w IPv6 wystarczy otworzyć ten port w zaporze). Nie trzeba otwierać żadnego portu TCP.
2. **Nazwa publiczna**: `ferrite-server init --public-host files.example.com` lub `public_host = "…"` w `config.toml`, aby linki z zaproszeniami zawierały właściwy adres. Wystarczy nazwa z dynamicznego DNS.
3. **Za CGNAT** (częste w 4G i u niektórych dostawców światłowodu): skorzystaj z Tailscale/WireGuard albo małego VPS-a.
4. **Sprawdź odcisk palca**: `ferrite-server fingerprint` na serwerze musi zgadzać się z tym, co pokazuje klient.

Przydatne ustawienia w `~/.ferrite-server/config.toml`: `max_connections`, `max_connections_per_ip`, `max_auth_failures`, `ban_seconds`, `handshake_timeout_secs`, `require_address_validation`, `fsync`, `thumb_cache_mb`, `prepare_on_start`, `signature_cache_mb` (pamięć podręczna podziałów plików dla transferu delta, domyślnie 1 GB, 0 wyłącza), `signature_precompute_mb` (rozmiar, od którego odebrany plik jest dzielony z wyprzedzeniem, domyślnie 64 MB), `verify_writes` (ponowny odczyt odebranych plików z dysku, domyślnie włączony).

**RAM i SSD jako bufory.** Umieść folder serwera (`~/.ferrite-server`) na SSD, nawet jeśli udziały znajdują się na dyskach twardych:

- **RAM**: odebrany plik jest zapisywany do pamięci z prędkością sieci, a dysk równolegle nadrabia zaległości. Na Linuksie duży plik, który zastępuje inny, jest publikowany bez czekania na dysk (ext4 czekałby w przeciwnym razie, aż wszystko zostanie zapisane: 8 s na 2 GB na dysku twardym). Stara wersja pozostaje ukryta obok, dopóki nowa naprawdę nie znajdzie się na dysku, a dziennik na SSD rejestruje każdą oczekującą publikację. Po zaniku zasilania każdy zastąpiony plik jest albo nową, zweryfikowaną wersją, albo poprzednią, nigdy mieszanką obu. Z `fsync = true` serwer zamiast tego czeka, aż każdy plik znajdzie się na dysku, zanim potwierdzi.
- **SSD**: przechowywane są tam podziały dużych plików (transfer delta), obliczane zaraz po odebraniu plików, gdy wciąż są w RAM. Nowe wysyłanie delta nie odczytuje wtedy niczego z dysku twardego, a pobieranie delta odczytuje z niego tylko zmienione części.

**Niestabilna maszyna lub brak pamięci ECC.** Ferrite zaprojektowano tak, by przetrwał awarie serwera:

- **Automatyczne wznawianie**: jeśli serwer zrestartuje się w trakcie kopiowania (awaria, zanik zasilania, aktualizacja), klient czeka do 15 minut na jego powrót, łączy się ponownie z tym samym odciskiem palca i tym samym kluczem, a następnie wznawia każdy plik od miejsca, w którym się zatrzymał. Serwer, który przestał odpowiadać, jest wykrywany w ciągu 30 s. W aplikacji następna akcja sama nawiązuje połączenie ponownie.
- **Błędy RAM**: każdy odebrany plik jest sprawdzany od początku do końca (BLAKE3). Na Linuksie po zapisaniu jest też ponownie odczytywany z dysku (od 256 KiB, w tle z niskim priorytetem): bit w RAM, który przestawił się przed zapisem, zostaje wykryty, uszkodzona wersja jest odkładana na bok jako `name.ferrite-corrompu`, a stara wersja jest przywracana, jeśli jeszcze istnieje. Log serwera zgłasza to jako błąd.
- **Pamięć**: bufory są dopasowane do faktycznie dostępnej pamięci RAM (maszyny lub limitu systemd/Docker), narzędzia do miniatur mają limit pamięci, a zadania w tle wstrzymują się, gdy na maszynie zostaje mniej niż 5% wolnej pamięci.
- **Watchdog**: z dostarczonym unitem systemd zawieszony serwer jest restartowany po minucie, zatrzymany serwer jest zawsze uruchamiany ponownie, Ferrite nie może zająć więcej niż połowy RAM, a jądro poświęca go jako ostatni, gdy kończy się pamięć.

Nic z tego nie zastępuje pamięci ECC w serwerze, który przechowuje ważne dane.

Zarządzanie serwerem:

```
ferrite-server invite --user NAME --share photos:ro --ttl 7d --uses 2
ferrite-server invites | revoke-invite ID
ferrite-server user list | add | remove | revoke-key
ferrite-server share list | add | remove
ferrite-server fingerprint
```

### Uruchamianie serwera przy starcie systemu

- **macOS**: `deploy/install-macos.sh` instaluje i uruchamia agenta launchd `fr.ferrite.server` (automatyczny restart, log w `~/.ferrite-server/ferrite-server.log`). `deploy/install-macos.sh --uninstall` go usuwa. W przypadku udziałów w Dokumentach, Zdjęciach lub na dysku zewnętrznym zezwól na dostęp dla `ferrite-server` w **Ustawienia systemowe → Prywatność i ochrona → Pełny dostęp do dysku**.
- **Linux**: `deploy/ferrite-server.service`, utwardzony unit systemd (dedykowany użytkownik, system tylko do odczytu, brak capabilities, filtrowanie wywołań systemowych) z systematycznym restartem, watchdogiem i limitem pamięci. Instrukcje znajdują się na początku pliku. Pamiętaj, aby wpisać udostępniane foldery w `ReadWritePaths`.

---

## CLI `ferrite`

```bash
ferrite connect "ferrite://nas.local:7744?fp=…&invite=…"   # pierwsze połączenie
ferrite ls ferrite://nas.local/photos/2025
ferrite get ferrite://nas.local/photos/2025 ~/Desktop/
ferrite put ~/Movies/holidays.mov ferrite://nas.local/photos/2025/
ferrite cp ~/big-folder /Volumes/Backup/                    # równoległa kopia lokalna + klonowanie APFS
ferrite key                                                 # klucz publiczny tego urządzenia
```

Aplikacja i CLI współdzielą tę samą tożsamość i te same znane serwery (`~/Library/Application Support/Ferrite`; zmienna `FERRITE_CLIENT_DIR` pozwala użyć innego katalogu).

---

## Ferrite Photos

Aplikacja na iPhone'a i Maca do przeglądania zdjęć i filmów z wakacji zapisanych na serwerze, w stylu Instagrama: feed dla każdej podróży, relacje „Tego dnia 4 lata temu”, przeglądanie według miesięcy, ulubione, mapa miejsc. Miniatury są generowane i buforowane przez serwer; oryginał jest pobierany tylko w przypadku filmu lub udostępniania.

Wszystko jest wyjaśnione (na razie po francusku) w [apps/FerritePhotos/README.md](https://github.com/redorzo/leopard/blob/main/apps/FerritePhotos/README.md).

---

## Testy

```bash
cargo test -p ferrite-core -p ferrite-net -p ferrite-server -p ferrite-app
```

Testy end-to-end (`crates/ferrite-server/tests/e2e.rs`) uruchamiają prawdziwy serwer i sprawdzają m.in.: wykrywanie podszywającego się serwera, jednorazowe zaproszenia, odrzucanie `..` i symlinków wychodzących poza udział, równoległe transfery w obu kierunkach, wznawianie, udziały tylko do odczytu, natychmiastowe odwołanie dostępu, transfer delta w obu kierunkach, szybką publikację, pamięć podręczną podziałów oraz serwer zrestartowany w trakcie kopiowania (wysyłanie i pobieranie wznawiają się same, z dokładnym postępem). Testy jednostkowe odtwarzają każdy możliwy stan po zaniku zasilania w trakcie publikacji, a także odkładanie na bok pliku uszkodzonego na dysku.

---

## Obecne ograniczenia i dalsze plany

- **Brak montowania w Finderze**: Ferrite nie jest systemem plików. Inne aplikacje nie mogą bezpośrednio otworzyć pliku z serwera (Ferrite najpierw pobiera go do swojej pamięci podręcznej). Możliwy następny krok: rozszerzenie File Provider.
- **Brak obserwowania zmian na żywo**: folder lokalny odświeża się po powrocie do aplikacji, po każdej operacji i za pomocą ⌘R (jeszcze bez FSEvents).
- **Kopiowanie z serwera na serwer** nie jest obsługiwane (trzeba przejść przez Maca).
- **Przeciąganie z Ferrite do Findera** nie jest obsługiwane (w drugą stronę działa).
- Interfejs jest na razie dostępny tylko po francusku.
- Brak graficznego klienta dla Windows i Linuksa (CLI i serwer działają na Linuksie).
- Tylko podpis ad hoc: na innym Macu otwórz aplikację za pierwszym razem przez prawy przycisk → Otwórz albo podpisz ją certyfikatem Developer ID i poddaj notaryzacji.

## Współtworzenie

Zgłoszenia (issues) i pull requesty są mile widziane. Przed wysłaniem zmiany uruchom powyższe testy i nigdy nie commituj prawdziwych adresów IP, ścieżek ani nazw: w przykładach i testach używaj `203.0.113.x`, `2001:db8::` i `alice`.

Tłumaczenia tej strony mogą nie nadążać za wersją angielską, która jest wersją referencyjną.

## Licencja

[MIT](https://github.com/redorzo/leopard/blob/main/LICENSE).
