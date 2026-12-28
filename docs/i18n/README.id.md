<p align="center"><img src="../logo.png" width="128" alt="Leopard"></p>

# Leopard

**Finder yang lebih baik untuk macOS, ditulis dengan Rust, dibuat untuk menyalin dengan cepat lewat jaringan, lengkap dengan server file amannya sendiri yang bisa Anda pasang di Internet dengan aman.**

[English](https://github.com/redorzo/leopard) · [Français](https://github.com/redorzo/leopard/blob/main/README.md) · [Español](https://github.com/redorzo/leopard/blob/main/docs/i18n/README.es.md) · [Deutsch](https://github.com/redorzo/leopard/blob/main/docs/i18n/README.de.md) · [Italiano](https://github.com/redorzo/leopard/blob/main/docs/i18n/README.it.md) · [Português](https://github.com/redorzo/leopard/blob/main/docs/i18n/README.pt-BR.md) · [Nederlands](https://github.com/redorzo/leopard/blob/main/docs/i18n/README.nl.md) · [Polski](https://github.com/redorzo/leopard/blob/main/docs/i18n/README.pl.md) · [Türkçe](https://github.com/redorzo/leopard/blob/main/docs/i18n/README.tr.md) · [Русский](https://github.com/redorzo/leopard/blob/main/docs/i18n/README.ru.md) · [Українська](https://github.com/redorzo/leopard/blob/main/docs/i18n/README.uk.md) · [العربية](https://github.com/redorzo/leopard/blob/main/docs/i18n/README.ar.md) · [हिन्दी](https://github.com/redorzo/leopard/blob/main/docs/i18n/README.hi.md) · **Bahasa Indonesia** · [Tiếng Việt](https://github.com/redorzo/leopard/blob/main/docs/i18n/README.vi.md) · [简体中文](https://github.com/redorzo/leopard/blob/main/docs/i18n/README.zh-CN.md) · [日本語](https://github.com/redorzo/leopard/blob/main/docs/i18n/README.ja.md) · [한국어](https://github.com/redorzo/leopard/blob/main/docs/i18n/README.ko.md)

> **Nama.** Leopard adalah nama proyek ini; **Ferrite** adalah nama protokol transfernya. Untuk saat ini, aplikasi, binary, dan crate Rust masih memakai nama Ferrite (`Ferrite.app`, `ferrite-server`, `ferrite`, `ferrite-*`), dan perintah di bawah memakai nama-nama tersebut.

<p align="center"><img src="../screenshot.png" width="900" alt="Leopard"></p>

Empat komponen berbagi mesin yang sama:

| | Apa | Di mana |
|---|---|---|
| **Ferrite.app** | Pengelola file dua panel untuk macOS, lokal maupun remote | `crates/ferrite-app` |
| **ferrite-server** | Server file QUIC + TLS 1.3, tanpa kata sandi, pengganti Samba | `crates/ferrite-server` |
| **ferrite** | Alat baris perintah: `ls`, `get`, `put`, `cp`… | `crates/ferrite-cli` |
| **Ferrite Photos** | Aplikasi iPhone dan Mac bergaya Instagram untuk menjelajahi kenangan Anda dari server | `apps/FerritePhotos` |

---

## Mulai cepat

Persyaratan: macOS 12 atau lebih baru, [Rust](https://rustup.rs) 1.85 atau lebih baru (edition 2024), Xcode command-line tools (`xcode-select --install`).

```bash
scripts/bundle-macos.sh
```

Skrip ini melakukan build dalam mode release (LTO) dan menghasilkan:

- `dist/Ferrite.app`: aplikasinya, ditandatangani ad-hoc, untuk diseret ke `/Applications`;
- `dist/ferrite-server`: server;
- `dist/ferrite`: CLI.

Untuk iterasi lebih cepat selama pengembangan: `PROFILE=debug scripts/bundle-macos.sh`, atau `cargo run -p ferrite-app`.

### Server dalam 3 perintah

Di mesin yang menyimpan file (Mac, NAS Linux, VPS…):

```bash
ferrite-server init --share photos=/Volumes/Data/Photos --share docs=/srv/docs
```

```bash
ferrite-server invite --user alice --share '*'
```

```bash
ferrite-server run
```

`invite` mencetak tautan `ferrite://host:7744?fp=…&invite=…` (dan kode QR untuk iPhone). Di Ferrite.app: **Se connecter…** (Hubungkan) → tempel tautannya. Tautan ini membawa fingerprint server, yang mengautentikasi server sejak koneksi pertama, dan undangan sekali pakai yang mendaftarkan kunci perangkat. Setelah itu tidak ada lagi yang perlu dilakukan: perangkat dikenali di setiap koneksi.

Anda juga bisa membuka aplikasi langsung di sebuah folder atau server, satu argumen per panel:

```bash
open -a Ferrite --args ~/Downloads "ferrite://nas.local/photos/2025"
```

---

## Aplikasi

Ferrite tampak seperti Finder: bilah samping (Favorit, Lokasi, server Ferrite), toolbar terpadu dengan tombol "lampu lalu lintas", ikon sistem asli (folder khusus, aplikasi, jenis file), nama terlokalisasi, kolom Nama / Tanggal Diubah / Ukuran / Jenis, bilah jalur dan bilah status, tampilan daftar atau ikon (⌘1 / ⌘2), tema terang atau gelap mengikuti sistem, serta warna aksen macOS. Antarmukanya saat ini berbahasa Prancis. Kelebihannya:

- **Dua panel** (bisa dimatikan): salin dengan F5, pindahkan dengan F6. Seret dan lepas antarpanel, ke bilah samping, atau dari Finder.
- **Lokal dan remote dalam satu antarmuka**: share di server dijelajahi seperti folder biasa. Salin dari Mac ke server, dari server ke Mac, pindahkan, ganti nama, hapus, buat folder.
- **Antrean transfer**: throughput langsung, sisa waktu, file yang dilewati, error terperinci, pembatalan. File identik yang sudah ada di tujuan dikenali dan dilewati.
- **Daftar instan**: `getattrlistbulk` (satu system call untuk ratusan entri), daftar tervirtualisasi (100,000 file tidak memperlambat tampilan), pengurutan alami ("foto 2" sebelum "foto 10").
- **Pencarian**: kolom pencarian di toolbar memfilter saat Anda mengetik; **Return** mencari di semua subfolder, secara lokal maupun di server. Ketik sebuah jalur (`/…` atau `~/…`) lalu tekan Return untuk langsung ke sana.
- **Quick Look** (Space), membuka file remote (diunduh ke cache, lalu dibuka), Tong Sampah untuk file lokal, volume dan drive eksternal di bilah samping.
- **Konflik**: "simpan keduanya" yang cerdas (file identik dilewati, yang lain diganti namanya menjadi "nama 2"), ganti, atau lewati. Bisa diatur di **Réglages** (Pengaturan), bersama paralelisme, kompresi, dan resume.

### Pintasan

| Tombol | Aksi |
|---|---|
| ↑ ↓, ⇞ ⇟, ↖ ↘ | Berpindah (⇧ untuk memperluas pilihan) |
| Return, ⌘↓ | Buka |
| ⌘↑, ⌫ | Folder induk |
| ⌘[ ⌘] | Mundur / maju |
| Tab | Ganti panel |
| Space | Quick Look |
| ⌘C ⌘X ⌘V, ⌥⌘V | Salin, potong, tempel, pindahkan ke sini |
| F5 / F6 | Salin / pindahkan ke panel lain |
| F2 | Ganti nama |
| ⇧⌘N | Folder baru |
| ⌘⌫ | Pindahkan ke Tong Sampah (hapus di server, dengan konfirmasi) |
| ⌘F, ⇧⌘G | Cari / buka folder |
| ⌘1 / ⌘2 | Tampilan ikon / tampilan daftar |
| ⌘R | Segarkan |
| ⇧⌘. | Tampilkan file tersembunyi |
| huruf | Lompat ke file yang diawali huruf tersebut |

Aksi yang sama tersedia di menu konteks (klik kanan) dan di menu "…" pada toolbar.

---

## Arsitektur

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

Antarmuka tidak pernah macet: semua yang menyentuh disk atau jaringan berjalan di runtime tokio terpisah dan kembali ke antarmuka lewat sebuah channel.

---

## Mengapa lebih cepat daripada Finder dan SMB

**Secara lokal**

- Salin di volume APFS yang sama: **kloning** (`clonefile`) alih-alih menyalin. Instan berapa pun ukurannya, dan tanpa satu byte tambahan pun di disk.
- Beberapa file disalin **secara paralel** (8 worker secara default): peningkatan besar di SSD dan untuk ribuan file kecil, sementara Finder kebanyakan menyalin satu per satu.
- Bagian kosong pada disk image dan mesin virtual tetap menjadi **hole** (sparse file) alih-alih ditulis.
- Pembacaan isi folder dengan satu system call batch (`getattrlistbulk`) alih-alih `readdir` yang diikuti satu `stat` per file.

**Lewat jaringan**

- **QUIC** (UDP): setiap file berjalan di stream-nya sendiri. Puluhan file dikirim bersamaan, sehingga latensi tersamarkan. Sebaliknya, SMB merangkai bolak-balik request/response: dengan ping 30 ms, performanya anjlok saat menangani banyak file kecil.
- Kontrol kongesti **BBR** dan window besar: throughput penuh bahkan lewat Wi-Fi, 4G, atau jarak jauh, tanpa anjlok begitu ada paket pertama yang hilang.
- Pengiriman UDP secara batch di macOS (`sendmsg_x`/`recvmsg_x`) untuk server dan CLI.
- Kompresi **zstd adaptif**: aktif untuk data yang bisa dikompresi (teks, log, kode), otomatis nonaktif untuk foto, video, dan arsip.
- **Transfer delta**: jika ada versi file tersebut di sisi lain (mesin virtual, database, katalog foto, arsip yang diedit…), hanya bagian yang berubah yang dikirim. Kedua sisi memotong file berdasarkan isinya (FastCDC), sehingga sisipan di awal file tidak menggeser semuanya. Otomatis mulai 4 MiB, untuk upload dan download, termasuk saat versi lama disimpan di samping versi baru.
- **RAM dan SSD sebagai buffer** di server: hingga 512 MB diterima lebih dulu saat disk sibuk, file besar yang diganti dipublikasikan tanpa menunggu disk, dan cache potongan file disimpan di SSD (lihat "Memasang server di Internet"). Pada NAS dengan hard disk, download delta 4.3 GB hanya membaca 0.4 GB yang berubah.
- **Resume** transfer yang terputus, dan pemeriksaan integritas **BLAKE3** untuk setiap file yang selesai.
- Penulisan ke file parsial tersembunyi, yang dipublikasikan dengan rename atomik: tidak akan pernah ada file setengah tersalin yang tampak seperti file asli.

Semua salinan identik bit demi bit: tidak ada mode lossy, sama sekali.

---

## Keamanan: mengapa ini bisa dipasang di Internet (dan Samba tidak)

| | Samba / SMB | Ferrite |
|---|---|---|
| Paparan | TCP 445 (+137-139), **jangan pernah** dibuka ke Internet | Satu port **UDP 7744** saja, dirancang untuk publik |
| Enkripsi | Opsional, tergantung versi dan konfigurasi | **TLS 1.3 wajib**, pertukaran kunci hibrida pasca-kuantum (X25519 + ML-KEM-768) |
| Identitas server | Jarang diperiksa | Sertifikat **di-pin dengan fingerprint**, yang disertakan dalam tautan undangan. Peringatan yang memblokir jika berubah |
| Autentikasi | Kata sandi (NTLM: serangan offline, relaying) | **Tanpa kata sandi**: satu kunci Ed25519 per perangkat, tanda tangan terikat ke kanal TLS (man-in-the-middle tidak bisa memutarnya ulang) |
| Menambah perangkat | Buat akun, kirim kata sandi | **Undangan** sekali pakai dengan masa berlaku, disimpan dalam bentuk hash |
| Brute force | Tidak ada secara default (tambahkan fail2ban) | Ban otomatis per IP (per /64 di IPv6), batas koneksi dan handshake per prefix, validasi alamat QUIC untuk mencegah spoofing dan amplifikasi |
| Isolasi | Symlink dan "wide links" tergantung konfigurasi | Setiap share adalah **sandbox** (`cap-std`): `..`, jalur absolut, dan tautan yang keluar dari share ditolak |
| Pencabutan | Ganti kata sandi | **Instan**, termasuk sesi yang sedang terbuka (`ferrite-server user revoke-key`) |
| Izin | Per share / ACL | Per pengguna dan per share, read-only atau read-write |
| Kode | C, riwayat panjang kerentanan kritis | Rust, protokol dan kriptografi dalam Rust (rustls, aws-lc-rs) |

Semuanya dicatat di log: koneksi, penolakan, ban, operasi tulis.

Jika perangkat yang tidak dikenal terhubung tanpa undangan, aplikasi menampilkan kunci publiknya agar bisa dikirim ke administrator, yang lalu mengotorisasinya dengan `ferrite-server user add`.

---

## Memasang server di Internet

1. **Port**: teruskan (forward) **port UDP 7744** di router Anda ke server (dengan IPv6, cukup buka firewall untuk port tersebut). Tidak ada port TCP yang perlu dibuka.
2. **Nama publik**: `ferrite-server init --public-host files.example.com`, atau `public_host = "…"` di `config.toml`, agar tautan undangan berisi alamat yang benar. Nama DNS dinamis sudah cukup.
3. **Di balik CGNAT** (umum di 4G dan pada beberapa penyedia fiber): gunakan Tailscale/WireGuard, atau VPS kecil.
4. **Periksa fingerprint**: `ferrite-server fingerprint` di server harus cocok dengan yang ditampilkan klien.

Pengaturan berguna di `~/.ferrite-server/config.toml`: `max_connections`, `max_connections_per_ip`, `max_auth_failures`, `ban_seconds`, `handshake_timeout_secs`, `require_address_validation`, `fsync`, `thumb_cache_mb`, `prepare_on_start`, `signature_cache_mb` (cache potongan file untuk transfer delta, default 1 GB, 0 untuk menonaktifkan), `signature_precompute_mb` (ukuran minimum agar file yang diterima dipotong lebih dulu, default 64 MB), `verify_writes` (membaca ulang file yang diterima dari disk, aktif secara default).

**RAM dan SSD sebagai buffer.** Letakkan folder server (`~/.ferrite-server`) di SSD, meskipun share berada di hard disk:

- **RAM**: file yang diterima ditulis ke memori dengan kecepatan jaringan sementara disk menyusul secara paralel. Di Linux, file besar yang menggantikan file lain dipublikasikan tanpa menunggu disk (jika tidak, ext4 akan menunggu sampai semuanya tertulis: 8 s untuk 2 GB di hard disk). Versi lama tetap tersembunyi di sampingnya sampai versi baru benar-benar ada di disk, dan sebuah journal di SSD mencatat setiap publikasi yang tertunda. Setelah listrik padam, setiap file yang diganti adalah versi baru yang sudah diverifikasi atau versi sebelumnya, tidak pernah campuran keduanya. Dengan `fsync = true`, server justru menunggu sampai setiap file ada di disk sebelum mengonfirmasi.
- **SSD**: potongan file besar (transfer delta) disimpan di sini, dihitung segera setelah file diterima, selagi masih di RAM. Upload delta berikutnya lalu tidak membaca apa pun dari hard disk, dan download delta hanya membaca bagian yang berubah darinya.

**Mesin tidak stabil atau tanpa memori ECC.** Ferrite dibuat untuk bertahan menghadapi server yang crash:

- **Resume otomatis**: jika server restart di tengah penyalinan (crash, listrik padam, update), klien menunggu hingga 15 menit sampai server kembali, terhubung ulang dengan fingerprint dan kunci yang sama, lalu melanjutkan setiap file dari titik berhentinya. Server yang diam terdeteksi dalam 30 s. Di aplikasi, aksi berikutnya otomatis terhubung ulang.
- **Error RAM**: setiap file yang diterima diperiksa end-to-end (BLAKE3). Di Linux, file juga dibaca ulang dari disk setelah ditulis (mulai 256 KiB, di latar belakang dengan prioritas rendah): bit RAM yang berubah sebelum penulisan terdeteksi, versi yang rusak disisihkan sebagai `name.ferrite-corrompu`, dan versi lama dikembalikan jika masih ada. Log server melaporkannya sebagai error.
- **Memori**: ukuran buffer disesuaikan dengan RAM yang benar-benar tersedia (mesin, atau batas systemd/Docker), alat thumbnail memiliki batas memori, dan tugas latar belakang dijeda saat memori bebas mesin turun di bawah 5%.
- **Watchdog**: dengan unit systemd yang disediakan, server yang macet di-restart setelah satu menit, server yang berhenti selalu di-restart, Ferrite tidak bisa memakai lebih dari setengah RAM, dan kernel mengorbankannya paling akhir saat memori habis.

Semua ini tidak menggantikan memori ECC pada server yang menyimpan data penting.

Mengelola server:

```
ferrite-server invite --user NAME --share photos:ro --ttl 7d --uses 2
ferrite-server invites | revoke-invite ID
ferrite-server user list | add | remove | revoke-key
ferrite-server share list | add | remove
ferrite-server fingerprint
```

### Menjalankan server saat boot

- **macOS**: `deploy/install-macos.sh` memasang dan menjalankan agen launchd `fr.ferrite.server` (restart otomatis, log di `~/.ferrite-server/ferrite-server.log`). `deploy/install-macos.sh --uninstall` menghapusnya. Untuk share di Dokumen, Foto, atau di drive eksternal, izinkan `ferrite-server` di **Pengaturan Sistem → Privasi & Keamanan → Akses Disk Penuh**.
- **Linux**: `deploy/ferrite-server.service`, unit systemd yang diperketat (pengguna khusus, sistem read-only, tanpa capabilities, pemfilteran system call) dengan restart sistematis, watchdog, dan batas memori. Petunjuknya ada di bagian atas file. Jangan lupa mencantumkan folder yang dibagikan di `ReadWritePaths`.

---

## CLI `ferrite`

```bash
ferrite connect "ferrite://nas.local:7744?fp=…&invite=…"   # koneksi pertama
ferrite ls ferrite://nas.local/photos/2025
ferrite get ferrite://nas.local/photos/2025 ~/Desktop/
ferrite put ~/Movies/holidays.mov ferrite://nas.local/photos/2025/
ferrite cp ~/big-folder /Volumes/Backup/                    # salin lokal paralel + kloning APFS
ferrite key                                                 # kunci publik perangkat ini
```

Aplikasi dan CLI berbagi identitas yang sama dan daftar server dikenal yang sama (`~/Library/Application Support/Ferrite`; variabel `FERRITE_CLIENT_DIR` memungkinkan Anda memakai folder lain).

---

## Ferrite Photos

Aplikasi iPhone dan Mac untuk menjelajahi foto dan video liburan Anda dari server, ala Instagram: feed per perjalanan, story "4 tahun lalu hari ini", penjelajahan per bulan, favorit, peta lokasi. Thumbnail dibuat dan di-cache oleh server; file asli hanya diunduh untuk video atau saat dibagikan.

Semuanya dijelaskan (untuk saat ini dalam bahasa Prancis) di [apps/FerritePhotos/README.md](https://github.com/redorzo/leopard/blob/main/apps/FerritePhotos/README.md).

---

## Pengujian

```bash
cargo test -p ferrite-core -p ferrite-net -p ferrite-server -p ferrite-app
```

Pengujian end-to-end (`crates/ferrite-server/tests/e2e.rs`) menjalankan server sungguhan dan memeriksa, antara lain: deteksi server palsu (spoofed), undangan sekali pakai, penolakan `..` dan symlink yang keluar dari share, transfer paralel ke dua arah, resume, share read-only, pencabutan instan, transfer delta ke dua arah, publikasi cepat, cache potongan, dan server yang di-restart di tengah penyalinan (upload dan download berlanjut sendiri, dengan progres yang tepat). Unit test memutar ulang setiap kemungkinan keadaan setelah listrik padam selama publikasi, serta penyisihan file yang rusak di disk.

---

## Keterbatasan saat ini dan rencana berikutnya

- **Tidak bisa di-mount di Finder**: Ferrite bukan sistem file. Aplikasi lain tidak bisa membuka file server secara langsung (Ferrite mengunduhnya ke cache terlebih dulu). Langkah berikutnya yang mungkin: ekstensi File Provider.
- **Tidak ada pemantauan langsung**: folder lokal diperbarui saat Anda kembali ke aplikasi, setelah setiap operasi, dan dengan ⌘R (belum ada FSEvents).
- **Penyalinan antarserver** belum didukung (lewat Mac).
- **Menyeret dari Ferrite ke Finder** belum didukung (arah sebaliknya berfungsi).
- Antarmuka saat ini hanya dalam bahasa Prancis.
- Belum ada klien grafis untuk Windows atau Linux (CLI dan server berjalan di Linux).
- Hanya tanda tangan ad-hoc: di Mac lain, buka aplikasi pertama kali dengan klik kanan → Buka, atau tandatangani dengan sertifikat Developer ID lalu lakukan notarisasi.

## Berkontribusi

Issue dan pull request sangat diterima. Jalankan pengujian di atas sebelum mengirim perubahan, dan jangan pernah meng-commit alamat IP, jalur, atau nama asli: gunakan `203.0.113.x`, `2001:db8::`, dan `alice` dalam contoh dan pengujian.

Terjemahan halaman ini mungkin tertinggal dari versi bahasa Inggris, yang menjadi acuan.

## Lisensi

[MIT](https://github.com/redorzo/leopard/blob/main/LICENSE).
