<p align="center"><img src="../logo.png" width="128" alt="Leopard"></p>

# Leopard

**macOS için daha iyi bir Finder: Rust ile yazıldı, ağ üzerinden hızlı kopyalamak için tasarlandı ve internete güvenle açabileceğiniz kendi güvenli dosya sunucusuyla birlikte geliyor.**

[English](https://github.com/redorzo/leopard) · [Français](https://github.com/redorzo/leopard/blob/main/README.md) · [Español](https://github.com/redorzo/leopard/blob/main/docs/i18n/README.es.md) · [Deutsch](https://github.com/redorzo/leopard/blob/main/docs/i18n/README.de.md) · [Italiano](https://github.com/redorzo/leopard/blob/main/docs/i18n/README.it.md) · [Português](https://github.com/redorzo/leopard/blob/main/docs/i18n/README.pt-BR.md) · [Nederlands](https://github.com/redorzo/leopard/blob/main/docs/i18n/README.nl.md) · [Polski](https://github.com/redorzo/leopard/blob/main/docs/i18n/README.pl.md) · **Türkçe** · [Русский](https://github.com/redorzo/leopard/blob/main/docs/i18n/README.ru.md) · [Українська](https://github.com/redorzo/leopard/blob/main/docs/i18n/README.uk.md) · [العربية](https://github.com/redorzo/leopard/blob/main/docs/i18n/README.ar.md) · [हिन्दी](https://github.com/redorzo/leopard/blob/main/docs/i18n/README.hi.md) · [Bahasa Indonesia](https://github.com/redorzo/leopard/blob/main/docs/i18n/README.id.md) · [Tiếng Việt](https://github.com/redorzo/leopard/blob/main/docs/i18n/README.vi.md) · [简体中文](https://github.com/redorzo/leopard/blob/main/docs/i18n/README.zh-CN.md) · [日本語](https://github.com/redorzo/leopard/blob/main/docs/i18n/README.ja.md) · [한국어](https://github.com/redorzo/leopard/blob/main/docs/i18n/README.ko.md)

> **Ad.** Leopard projenin adı, **Ferrite** ise aktarım protokolünün adıdır. Şimdilik uygulama, ikili dosyalar ve Rust crate'leri hâlâ Ferrite adını taşıyor (`Ferrite.app`, `ferrite-server`, `ferrite`, `ferrite-*`) ve aşağıdaki komutlar bu adları kullanıyor.

<p align="center"><img src="../screenshot.png" width="900" alt="Leopard"></p>

Aynı motoru paylaşan dört bileşen var:

| | Ne | Nerede |
|---|---|---|
| **Ferrite.app** | macOS için yerel ve uzak dosyaları yöneten çift panelli dosya yöneticisi | `crates/ferrite-app` |
| **ferrite-server** | QUIC + TLS 1.3 dosya sunucusu, parolasız, Samba'nın yerine geçer | `crates/ferrite-server` |
| **ferrite** | Komut satırı aracı: `ls`, `get`, `put`, `cp`… | `crates/ferrite-cli` |
| **Ferrite Photos** | Sunucudaki anılarınıza göz atmak için Instagram tarzı iPhone ve Mac uygulaması | `apps/FerritePhotos` |

---

## Hızlı başlangıç

Gereksinimler: macOS 12 veya üstü, [Rust](https://rustup.rs) 1.85 veya üstü (edition 2024), Xcode komut satırı araçları (`xcode-select --install`).

```bash
scripts/bundle-macos.sh
```

Bu betik release modunda (LTO) derleme yapar ve şunları üretir:

- `dist/Ferrite.app`: ad-hoc imzalı uygulama, `/Applications` klasörüne sürüklenmeye hazır;
- `dist/ferrite-server`: sunucu;
- `dist/ferrite`: CLI.

Geliştirme sırasında daha hızlı yinelemek için: `PROFILE=debug scripts/bundle-macos.sh` veya `cargo run -p ferrite-app`.

### 3 komutta bir sunucu

Dosyaların bulunduğu makinede (Mac, Linux NAS, VPS…):

```bash
ferrite-server init --share photos=/Volumes/Data/Photos --share docs=/srv/docs
```

```bash
ferrite-server invite --user alice --share '*'
```

```bash
ferrite-server run
```

`invite`, bir `ferrite://host:7744?fp=…&invite=…` bağlantısı (ve iPhone için bir QR kodu) yazdırır. Ferrite.app'te: **Se connecter…** (Bağlan) → bağlantıyı yapıştırın. Bağlantı, sunucuyu daha ilk bağlantıdan itibaren doğrulayan sunucu parmak izini ve cihazın anahtarını kaydeden tek kullanımlık bir daveti taşır. Sonrasında yapacak başka bir şey yoktur: cihaz her bağlantıda tanınır.

Uygulamayı doğrudan bir klasörde veya bir sunucuda da açabilirsiniz, panel başına bir argümanla:

```bash
open -a Ferrite --args ~/Downloads "ferrite://nas.local/photos/2025"
```

---

## Uygulama

Ferrite, Finder'a benzer: kenar çubuğu (Sık Kullanılanlar, Konumlar, Ferrite sunucuları), trafik ışıklarıyla birleşik araç çubuğu, gerçek sistem simgeleri (özel klasörler, uygulamalar, dosya türleri), yerelleştirilmiş adlar, Ad / Değiştirilme Tarihi / Boyut / Tür sütunları, yol çubuğu ve durum çubuğu, liste veya simge görünümü (⌘1 / ⌘2), sistemi izleyen açık veya koyu tema ve macOS vurgu rengi. Arayüz şu anda Fransızca. Bunlara ek olarak sundukları:

- **Çift panel** (kapatılabilir): kopyalama F5, taşıma F6. Paneller arasında, kenar çubuğuna veya Finder'dan sürükle-bırak.
- **Yerel ve uzak dosyalar aynı arayüzde**: bir sunucu paylaşımında tıpkı bir klasördeymiş gibi gezinilir. Mac'ten sunucuya ve sunucudan Mac'e kopyalama, taşıma, yeniden adlandırma, silme, klasör oluşturma.
- **Aktarım kuyruğu**: anlık aktarım hızı, kalan süre, atlanan dosyalar, ayrıntılı hatalar, iptal. Hedefte zaten bulunan aynı dosyalar tanınır ve atlanır.
- **Anında listeleme**: `getattrlistbulk` (yüzlerce girdi için tek bir sistem çağrısı), sanallaştırılmış liste (100.000 dosya görüntülemeyi yavaşlatmaz), doğal sıralama ("fotoğraf 2", "fotoğraf 10"dan önce gelir).
- **Arama**: araç çubuğundaki arama alanı siz yazdıkça filtreler; **Return** tüm alt klasörlerde, hem yerelde hem sunucuda arar. Bir yol yazın (`/…` veya `~/…`) ve doğrudan oraya gitmek için Return'e basın.
- **Quick Look** (Boşluk), uzak bir dosyayı açma (önce önbelleğe indirilir, sonra açılır), yerel dosyalar için Çöp Sepeti, kenar çubuğunda birimler ve harici diskler.
- **Çakışmalar**: akıllı "ikisini de sakla" (aynı dosyalar atlanır, diğerleri "ad 2" olarak yeniden adlandırılır), değiştir veya atla. Paralellik, sıkıştırma ve devam ettirme ile birlikte **Réglages** (Ayarlar) bölümünden yapılandırılabilir.

### Klavye kısayolları

| Tuş | Eylem |
|---|---|
| ↑ ↓, ⇞ ⇟, ↖ ↘ | Gezinme (seçimi genişletmek için ⇧) |
| Return, ⌘↓ | Aç |
| ⌘↑, ⌫ | Üst klasör |
| ⌘[ ⌘] | Geri / ileri |
| Tab | Panel değiştir |
| Boşluk | Quick Look |
| ⌘C ⌘X ⌘V, ⌥⌘V | Kopyala, kes, yapıştır, buraya taşı |
| F5 / F6 | Diğer panele kopyala / taşı |
| F2 | Yeniden adlandır |
| ⇧⌘N | Yeni klasör |
| ⌘⌫ | Çöp Sepeti'ne taşı (sunucuda onay isteyerek siler) |
| ⌘F, ⇧⌘G | Ara / klasöre git |
| ⌘1 / ⌘2 | Simge görünümü / liste görünümü |
| ⌘R | Yenile |
| ⇧⌘. | Gizli dosyaları göster |
| harfler | Bu harflerle başlayan dosyaya atla |

Aynı eylemler bağlam menüsünde (sağ tık) ve araç çubuğundaki "…" menüsünde de bulunur.

---

## Mimari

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

Arayüz hiçbir zaman donmaz: diske veya ağa dokunan her şey ayrı bir tokio runtime'ında çalışır ve sonuç arayüze bir kanal üzerinden geri döner.

---

## Neden Finder'dan ve SMB'den daha hızlı

**Yerelde**

- Aynı APFS birimi içinde kopyalama: kopyalamak yerine **klonlama** (`clonefile`). Boyut ne olursa olsun anında ve diskte tek bir fazladan bayt bile kullanmadan.
- Birden fazla dosya **paralel** kopyalanır (varsayılan olarak 8 worker): SSD'lerde ve binlerce küçük dosyada büyük kazanç; Finder ise bu durumda dosyaları çoğunlukla birbiri ardına kopyalar.
- Disk görüntülerinin ve sanal makinelerin boş bölgeleri yazılmak yerine **delik** (sparse files) olarak kalır.
- `readdir` ve ardından her dosya için ayrı bir `stat` yerine tek bir toplu sistem çağrısıyla (`getattrlistbulk`) listeleme.

**Ağ üzerinden**

- **QUIC** (UDP): her dosya kendi stream'inde taşınır. Aynı anda düzinelerce dosya yoldadır ve bu da gecikmeyi gizler. SMB ise istek/yanıt gidiş-dönüşlerini art arda zincirler: 30 ms ping'de çok sayıda küçük dosyayla çöker.
- **BBR** tıkanıklık kontrolü ve büyük pencereler: Wi-Fi, 4G veya uzun mesafelerde bile tam aktarım hızı, ilk kayıp pakette çökmeden.
- macOS'ta sunucu ve CLI için toplu UDP gönderimleri (`sendmsg_x`/`recvmsg_x`).
- **Uyarlanabilir zstd** sıkıştırma: sıkışabilen içerik için açık (metin, loglar, kod), fotoğraflar, videolar ve arşivler için otomatik olarak kapalı.
- **Delta aktarım**: dosyanın bir sürümü karşı tarafta zaten varsa (sanal makine, veritabanı, fotoğraf kataloğu, düzenlenmiş arşiv…), yalnızca değişen kısımları aktarılır. İki taraf da dosyayı içeriğe göre böler (FastCDC), böylece başa yapılan bir ekleme her şeyi kaydırmaz. 4 MiB'tan itibaren otomatik; yüklemelerde ve indirmelerde, eski sürüm yenisinin yanında tutulduğunda bile.
- Sunucuda **tampon olarak RAM ve SSD**: disk meşgulken 512 MB'a kadar veriyi önceden alma, değiştirilen büyük dosyaları diski beklemeden yayımlama ve bir SSD üzerinde dosya bölümleme önbelleği (bkz. "Sunucuyu internete açmak"). Sabit diskli bir NAS'ta 4,3 GB'lık bir delta indirmesi yalnızca değişen 0,4 GB'ı okur.
- Kesintiye uğrayan aktarımların **devam ettirilmesi** ve tamamlanan her dosyanın **BLAKE3** ile bütünlük denetimi.
- Gizli bir kısmi dosyaya yazma ve atomik bir yeniden adlandırma ile yayımlama: gerçek bir dosya gibi görünen yarım kopyalanmış bir dosya asla oluşmaz.

Tüm kopyalar bit düzeyinde birebirdir: kayıplı mod hiçbir zaman yok.

---

## Güvenlik: neden internete açılabilir (Samba ise açılamaz)

| | Samba / SMB | Ferrite |
|---|---|---|
| Dışa açıklık | TCP 445 (+137-139), internete **asla** açılmamalı | Tek bir **UDP 7744** portu, herkese açık olacak şekilde tasarlandı |
| Şifreleme | İsteğe bağlı, sürüme ve yapılandırmaya göre | **Zorunlu TLS 1.3**, hibrit kuantum sonrası anahtar değişimi (X25519 + ML-KEM-768) |
| Sunucu kimliği | Nadiren doğrulanır | Sertifika **parmak izine sabitlenir**, parmak izi davet bağlantısında sağlanır. Değişirse engelleyici uyarı |
| Kimlik doğrulama | Parola (NTLM: çevrimdışı saldırılar, relay) | **Parola yok**: cihaz başına bir Ed25519 anahtarı, TLS kanalına bağlı imza (ortadaki adam onu tekrar oynatamaz) |
| Cihaz ekleme | Hesap oluşturmak, parola göndermek | Tek kullanımlık, süresi dolan, hash'lenmiş olarak saklanan **davet** |
| Brute force | Varsayılan olarak hiçbir şey (fail2ban eklenmeli) | IP başına otomatik yasaklama (IPv6'da /64 başına), önek başına bağlantı ve handshake sınırları, spoofing'e ve amplifikasyona karşı QUIC adres doğrulaması |
| Yalıtım | Yapılandırmaya göre symlink'ler ve "wide links" | Her paylaşım bir **sandbox**'tır (`cap-std`): `..`, mutlak yollar ve paylaşımın dışına çıkan bağlantılar reddedilir |
| İptal | Parolayı değiştirmek | **Anında**, açık oturumlar dahil (`ferrite-server user revoke-key`) |
| İzinler | Paylaşım başına / ACL | Kullanıcı ve paylaşım başına, salt okunur veya okuma-yazma |
| Kod | C, uzun bir kritik güvenlik açıkları geçmişi | Rust, protokol ve kriptografi Rust ile (rustls, aws-lc-rs) |

Her şey loglanır: bağlantılar, retler, yasaklamalar, yazma işlemleri.

Bilinmeyen bir cihaz davet olmadan bağlanırsa uygulama onun açık anahtarını gösterir; böylece anahtar yöneticiye gönderilebilir, yönetici de cihazı `ferrite-server user add` ile yetkilendirir.

---

## Sunucuyu internete açmak

1. **Port**: yönlendiricinizde **UDP 7744 portunu** sunucuya yönlendirin (IPv6'da güvenlik duvarında bu portu açmanız yeterlidir). Hiçbir TCP portunun açılması gerekmez.
2. **Herkese açık ad**: davet bağlantılarının doğru adresi içermesi için `ferrite-server init --public-host files.example.com` ya da `config.toml` içinde `public_host = "…"`. Dinamik DNS adı yeterlidir.
3. **CGNAT arkasında** (4G'de ve bazı fiber sağlayıcılarında yaygın): Tailscale/WireGuard veya küçük bir VPS üzerinden geçin.
4. **Parmak izini kontrol edin**: sunucudaki `ferrite-server fingerprint` çıktısı istemcinin gösterdiğiyle eşleşmelidir.

`~/.ferrite-server/config.toml` içindeki yararlı ayarlar: `max_connections`, `max_connections_per_ip`, `max_auth_failures`, `ban_seconds`, `handshake_timeout_secs`, `require_address_validation`, `fsync`, `thumb_cache_mb`, `prepare_on_start`, `signature_cache_mb` (delta aktarım için dosya bölümleme önbelleği, varsayılan 1 GB, devre dışı bırakmak için 0), `signature_precompute_mb` (alınan bir dosyanın önceden bölünmeye başladığı boyut, varsayılan 64 MB), `verify_writes` (alınan dosyaları diskten yeniden okur, varsayılan olarak açık).

**Tampon olarak RAM ve SSD.** Paylaşımlar sabit disklerde dursa bile sunucunun klasörünü (`~/.ferrite-server`) bir SSD'ye koyun:

- **RAM**: alınan bir dosya ağ hızında belleğe yazılır, disk ise paralel olarak arayı kapatır. Linux'ta başka bir dosyanın yerini alan büyük bir dosya diski beklemeden yayımlanır (aksi halde ext4 her şey yazılana kadar beklerdi: sabit diskte 2 GB için 8 s). Eski sürüm, yenisi gerçekten diske yazılana kadar onun yanında gizli kalır ve SSD'deki bir günlük bekleyen her yayımlamayı kaydeder. Bir elektrik kesintisinden sonra, değiştirilen her dosya ya doğrulanmış yeni sürümdür ya da önceki sürüm; asla ikisinin karışımı değildir. `fsync = true` ile sunucu bunun yerine onaylamadan önce her dosyanın diske yazılmasını bekler.
- **SSD**: büyük dosyaların bölümlemeleri (delta aktarım) burada tutulur; bunlar dosyalar alındıktan hemen sonra, hâlâ RAM'deyken hesaplanır. Böylece yeni bir delta yüklemesi sabit diskten hiçbir şey okumaz, bir delta indirmesi de oradan yalnızca değişen kısımları okur.

**Kararsız makine veya ECC bellek yok.** Ferrite, çöken bir sunucudan sağ çıkacak şekilde tasarlandı:

- **Otomatik devam**: sunucu bir kopyalamanın ortasında yeniden başlarsa (çökme, elektrik kesintisi, güncelleme), istemci geri gelmesi için 15 dakikaya kadar bekler, aynı parmak izi ve aynı anahtarla yeniden bağlanır, ardından her dosyaya kaldığı yerden devam eder. Yanıt vermeyen bir sunucu 30 s içinde algılanır. Uygulamada bir sonraki eylem kendiliğinden yeniden bağlanır.
- **RAM hataları**: alınan her dosya uçtan uca denetlenir (BLAKE3). Linux'ta dosya yazıldıktan sonra diskten bir kez daha okunur (256 KiB'tan itibaren, arka planda düşük öncelikle): yazmadan önce RAM'de değişen bir bit algılanır, hasarlı sürüm `name.ferrite-corrompu` olarak kenara ayrılır ve eski sürüm hâlâ mevcutsa geri konur. Sunucu logu bunu hata olarak bildirir.
- **Bellek**: tamponlar gerçekten kullanılabilir RAM'e göre boyutlandırılır (makinenin RAM'i ya da systemd/Docker sınırı), küçük resim araçlarının bir bellek sınırı vardır ve makinedeki boş bellek %5'in altına düştüğünde arka plan görevleri duraklar.
- **Watchdog**: sağlanan systemd unit'iyle donmuş bir sunucu bir dakika sonra yeniden başlatılır, durmuş bir sunucu her zaman yeniden başlatılır, Ferrite RAM'in yarısından fazlasını kullanamaz ve bellek tükendiğinde çekirdek onu en son feda eder.

Bunların hiçbiri, önemli veriler barındıran bir sunucuda ECC belleğin yerini tutmaz.

Sunucuyu yönetmek:

```
ferrite-server invite --user NAME --share photos:ro --ttl 7d --uses 2
ferrite-server invites | revoke-invite ID
ferrite-server user list | add | remove | revoke-key
ferrite-server share list | add | remove
ferrite-server fingerprint
```

### Sunucuyu açılışta başlatmak

- **macOS**: `deploy/install-macos.sh`, `fr.ferrite.server` adlı bir launchd ajanını kurar ve başlatır (otomatik yeniden başlatma, log `~/.ferrite-server/ferrite-server.log` içinde). `deploy/install-macos.sh --uninstall` onu kaldırır. Belgeler, Fotoğraflar klasörlerindeki veya harici bir diskteki paylaşımlar için **Sistem Ayarları → Gizlilik ve Güvenlik → Tam Disk Erişimi** bölümünden `ferrite-server`'a izin verin.
- **Linux**: `deploy/ferrite-server.service`, sistematik yeniden başlatma, watchdog ve bellek sınırı içeren, sağlamlaştırılmış bir systemd unit'idir (ayrı bir kullanıcı, salt okunur sistem, capability yok, sistem çağrısı filtreleme). Talimatlar dosyanın başındadır. Paylaşılan klasörleri `ReadWritePaths` içinde listelemeyi unutmayın.

---

## `ferrite` CLI

```bash
ferrite connect "ferrite://nas.local:7744?fp=…&invite=…"   # ilk bağlantı
ferrite ls ferrite://nas.local/photos/2025
ferrite get ferrite://nas.local/photos/2025 ~/Desktop/
ferrite put ~/Movies/holidays.mov ferrite://nas.local/photos/2025/
ferrite cp ~/big-folder /Volumes/Backup/                    # paralel yerel kopyalama + APFS klonlama
ferrite key                                                 # bu cihazın açık anahtarı
```

Uygulama ve CLI aynı kimliği ve aynı bilinen sunucuları paylaşır (`~/Library/Application Support/Ferrite`; `FERRITE_CLIENT_DIR` değişkeni başka bir dizin kullanmanızı sağlar).

---

## Ferrite Photos

Sunucudaki tatil fotoğraflarınıza ve videolarınıza Instagram tarzında göz atmak için iPhone ve Mac uygulaması: her gezi için bir akış, "4 yıl önce bugün" hikâyeleri, aylara göre gezinme, favoriler, bir yerler haritası. Küçük resimler sunucu tarafından oluşturulur ve önbelleğe alınır; orijinal yalnızca bir video için veya paylaşım yapılırken indirilir.

Her şey (şimdilik Fransızca olarak) [apps/FerritePhotos/README.md](https://github.com/redorzo/leopard/blob/main/apps/FerritePhotos/README.md) dosyasında açıklanmıştır.

---

## Testler

```bash
cargo test -p ferrite-core -p ferrite-net -p ferrite-server -p ferrite-app
```

Uçtan uca testler (`crates/ferrite-server/tests/e2e.rs`) gerçek bir sunucu başlatır ve diğerlerinin yanı sıra şunları denetler: sahte bir sunucunun algılanması, tek kullanımlık davetler, `..` ifadesinin ve paylaşımın dışına çıkan symlink'lerin reddedilmesi, her iki yönde paralel aktarımlar, devam ettirme, salt okunur paylaşımlar, anında iptal, her iki yönde delta aktarım, hızlı yayımlama, bölümleme önbelleği ve bir kopyalamanın ortasında yeniden başlatılan bir sunucu (yükleme ve indirme, kesin ilerleme bilgisiyle kendiliğinden devam eder). Birim testleri, bir yayımlama sırasında yaşanan elektrik kesintisinden sonraki olası her durumu ve diskte hasar görmüş bir dosyanın kenara ayrılmasını yeniden oynatır.

---

## Mevcut sınırlamalar ve sırada ne var

- **Finder'da bağlama yok**: Ferrite bir dosya sistemi değildir. Diğer uygulamalar sunucudaki bir dosyayı doğrudan açamaz (Ferrite onu önce kendi önbelleğine indirir). Olası bir sonraki adım: bir File Provider uzantısı.
- **Canlı izleme yok**: yerel bir klasör, uygulamaya geri döndüğünüzde, her işlemden sonra ve ⌘R ile yenilenir (henüz FSEvents yok).
- **Sunucudan sunucuya kopyalama** desteklenmiyor (Mac üzerinden geçin).
- **Ferrite'tan Finder'a sürükleme** desteklenmiyor (ters yönde çalışır).
- Arayüz şimdilik yalnızca Fransızca.
- Grafik arayüzlü bir Windows veya Linux istemcisi yok (CLI ve sunucu Linux'ta çalışır).
- Yalnızca ad-hoc imzalama: başka bir Mac'te uygulamayı ilk seferde sağ tık → Aç ile açın ya da bir Developer ID sertifikasıyla imzalayıp noter onayından geçirin.

## Katkıda bulunma

Issue'lar ve pull request'ler memnuniyetle karşılanır. Bir değişiklik göndermeden önce lütfen yukarıdaki testleri çalıştırın ve asla gerçek IP adreslerini, yolları veya adları commit etmeyin: örneklerde ve testlerde `203.0.113.x`, `2001:db8::` ve `alice` kullanın.

Bu sayfanın çevirileri, referans olan İngilizce sürümün gerisinde kalabilir.

## Lisans

[MIT](https://github.com/redorzo/leopard/blob/main/LICENSE).
