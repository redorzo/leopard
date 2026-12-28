<p align="center"><img src="../logo.png" width="128" alt="Leopard"></p>

# Leopard

**Một Finder tốt hơn cho macOS, viết bằng Rust, được xây dựng để sao chép nhanh qua mạng, kèm máy chủ tệp bảo mật riêng mà bạn có thể yên tâm đưa lên Internet.**

[English](https://github.com/redorzo/leopard) · [Français](https://github.com/redorzo/leopard/blob/main/README.md) · [Español](https://github.com/redorzo/leopard/blob/main/docs/i18n/README.es.md) · [Deutsch](https://github.com/redorzo/leopard/blob/main/docs/i18n/README.de.md) · [Italiano](https://github.com/redorzo/leopard/blob/main/docs/i18n/README.it.md) · [Português](https://github.com/redorzo/leopard/blob/main/docs/i18n/README.pt-BR.md) · [Nederlands](https://github.com/redorzo/leopard/blob/main/docs/i18n/README.nl.md) · [Polski](https://github.com/redorzo/leopard/blob/main/docs/i18n/README.pl.md) · [Türkçe](https://github.com/redorzo/leopard/blob/main/docs/i18n/README.tr.md) · [Русский](https://github.com/redorzo/leopard/blob/main/docs/i18n/README.ru.md) · [Українська](https://github.com/redorzo/leopard/blob/main/docs/i18n/README.uk.md) · [العربية](https://github.com/redorzo/leopard/blob/main/docs/i18n/README.ar.md) · [हिन्दी](https://github.com/redorzo/leopard/blob/main/docs/i18n/README.hi.md) · [Bahasa Indonesia](https://github.com/redorzo/leopard/blob/main/docs/i18n/README.id.md) · **Tiếng Việt** · [简体中文](https://github.com/redorzo/leopard/blob/main/docs/i18n/README.zh-CN.md) · [日本語](https://github.com/redorzo/leopard/blob/main/docs/i18n/README.ja.md) · [한국어](https://github.com/redorzo/leopard/blob/main/docs/i18n/README.ko.md)

> **Tên gọi.** Leopard là tên của dự án; **Ferrite** là tên giao thức truyền tải của nó. Hiện tại, ứng dụng, các tệp nhị phân và các crate Rust vẫn mang tên Ferrite (`Ferrite.app`, `ferrite-server`, `ferrite`, `ferrite-*`), và các lệnh bên dưới dùng những tên này.

<p align="center"><img src="../screenshot.png" width="900" alt="Leopard"></p>

Bốn thành phần dùng chung một engine:

| | Là gì | Ở đâu |
|---|---|---|
| **Ferrite.app** | Trình quản lý tệp hai ngăn cho macOS, cục bộ và từ xa | `crates/ferrite-app` |
| **ferrite-server** | Máy chủ tệp QUIC + TLS 1.3, không cần mật khẩu, thay thế cho Samba | `crates/ferrite-server` |
| **ferrite** | Công cụ dòng lệnh: `ls`, `get`, `put`, `cp`… | `crates/ferrite-cli` |
| **Ferrite Photos** | Ứng dụng iPhone và Mac theo phong cách Instagram để xem lại kỷ niệm của bạn từ máy chủ | `apps/FerritePhotos` |

---

## Bắt đầu nhanh

Yêu cầu: macOS 12 trở lên, [Rust](https://rustup.rs) 1.85 trở lên (edition 2024), Xcode command-line tools (`xcode-select --install`).

```bash
scripts/bundle-macos.sh
```

Script này build ở chế độ release (LTO) và tạo ra:

- `dist/Ferrite.app`: ứng dụng, đã ký ad-hoc, chỉ cần kéo vào `/Applications`;
- `dist/ferrite-server`: máy chủ;
- `dist/ferrite`: CLI.

Để lặp nhanh hơn trong lúc phát triển: `PROFILE=debug scripts/bundle-macos.sh`, hoặc `cargo run -p ferrite-app`.

### Một máy chủ chỉ với 3 lệnh

Trên máy chứa các tệp (Mac, NAS Linux, VPS…):

```bash
ferrite-server init --share photos=/Volumes/Data/Photos --share docs=/srv/docs
```

```bash
ferrite-server invite --user alice --share '*'
```

```bash
ferrite-server run
```

`invite` in ra một liên kết `ferrite://host:7744?fp=…&invite=…` (và một mã QR cho iPhone). Trong Ferrite.app: **Se connecter…** (Kết nối) → dán liên kết. Liên kết mang theo dấu vân tay (fingerprint) của máy chủ, giúp xác thực máy chủ ngay từ lần kết nối đầu tiên, cùng một lời mời dùng một lần để đăng ký khóa của thiết bị. Sau đó không cần làm gì thêm: thiết bị được nhận diện ở mọi lần kết nối.

Bạn cũng có thể mở ứng dụng thẳng vào một thư mục hoặc một máy chủ, mỗi đối số cho một ngăn:

```bash
open -a Ferrite --args ~/Downloads "ferrite://nas.local/photos/2025"
```

---

## Ứng dụng

Ferrite trông giống Finder: thanh bên (Mục ưa thích, Vị trí, máy chủ Ferrite), thanh công cụ hợp nhất cùng ba nút "đèn giao thông", biểu tượng hệ thống thật (thư mục đặc biệt, ứng dụng, loại tệp), tên được bản địa hóa, các cột Tên / Ngày sửa đổi / Kích thước / Loại, thanh đường dẫn và thanh trạng thái, chế độ xem danh sách hoặc biểu tượng (⌘1 / ⌘2), giao diện sáng hoặc tối theo hệ thống, và màu nhấn của macOS. Giao diện hiện bằng tiếng Pháp. Những gì nó làm thêm:

- **Hai ngăn** (có thể tắt): sao chép là F5, di chuyển là F6. Kéo thả giữa các ngăn, vào thanh bên, hoặc từ Finder.
- **Cục bộ và từ xa trong cùng một giao diện**: thư mục chia sẻ trên máy chủ được duyệt như một thư mục thông thường. Sao chép từ Mac lên máy chủ, từ máy chủ về Mac, di chuyển, đổi tên, xóa, tạo thư mục.
- **Hàng đợi truyền tải**: thông lượng theo thời gian thực, thời gian còn lại, tệp bị bỏ qua, lỗi chi tiết, hủy. Các tệp giống hệt đã có ở đích được nhận diện và bỏ qua.
- **Liệt kê tức thì**: `getattrlistbulk` (một lời gọi hệ thống cho hàng trăm mục), danh sách ảo hóa (100,000 tệp không làm chậm việc hiển thị), sắp xếp tự nhiên ("photo 2" đứng trước "photo 10").
- **Tìm kiếm**: ô tìm kiếm trên thanh công cụ lọc ngay khi bạn gõ; **Return** tìm trong tất cả thư mục con, cả cục bộ lẫn trên máy chủ. Gõ một đường dẫn (`/…` hoặc `~/…`) rồi nhấn Return để đi thẳng tới đó.
- **Quick Look** (Space), mở tệp từ xa (tải về bộ nhớ đệm rồi mở), Thùng rác cho tệp cục bộ, các volume và ổ đĩa ngoài trên thanh bên.
- **Xung đột**: "giữ cả hai" thông minh (tệp giống hệt được bỏ qua, các tệp khác được đổi tên thành "tên 2"), thay thế, hoặc bỏ qua. Có thể cấu hình trong **Réglages** (Cài đặt), cùng với mức độ song song, nén và tiếp tục truyền.

### Phím tắt

| Phím | Thao tác |
|---|---|
| ↑ ↓, ⇞ ⇟, ↖ ↘ | Di chuyển (⇧ để mở rộng vùng chọn) |
| Return, ⌘↓ | Mở |
| ⌘↑, ⌫ | Thư mục cha |
| ⌘[ ⌘] | Lùi / tiến |
| Tab | Chuyển ngăn |
| Space | Quick Look |
| ⌘C ⌘X ⌘V, ⌥⌘V | Sao chép, cắt, dán, di chuyển đến đây |
| F5 / F6 | Sao chép / di chuyển sang ngăn kia |
| F2 | Đổi tên |
| ⇧⌘N | Thư mục mới |
| ⌘⌫ | Chuyển vào Thùng rác (xóa trên máy chủ, có xác nhận) |
| ⌘F, ⇧⌘G | Tìm kiếm / đi tới thư mục |
| ⌘1 / ⌘2 | Xem dạng biểu tượng / xem dạng danh sách |
| ⌘R | Làm mới |
| ⇧⌘. | Hiện tệp ẩn |
| chữ cái | Nhảy tới tệp bắt đầu bằng các chữ đó |

Các thao tác này cũng có trong menu ngữ cảnh (nhấp chuột phải) và trong menu "…" của thanh công cụ.

---

## Kiến trúc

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

Giao diện không bao giờ bị chặn: mọi thao tác động đến ổ đĩa hoặc mạng đều chạy trên một runtime tokio riêng và gửi kết quả về giao diện qua một channel.

---

## Vì sao nhanh hơn Finder và SMB

**Cục bộ**

- Sao chép trên cùng một volume APFS: **nhân bản** (`clonefile`) thay vì sao chép. Tức thì bất kể kích thước, và không tốn thêm một byte nào trên ổ đĩa.
- Nhiều tệp được sao chép **song song** (mặc định 8 worker): lợi ích rất lớn trên SSD và với hàng nghìn tệp nhỏ, trường hợp mà Finder chủ yếu sao chép lần lượt từng tệp.
- Các vùng trống của ảnh đĩa và máy ảo được giữ nguyên là **lỗ** (sparse file) thay vì bị ghi ra.
- Liệt kê bằng một lời gọi hệ thống theo lô (`getattrlistbulk`) thay vì `readdir` rồi gọi `stat` cho từng tệp.

**Qua mạng**

- **QUIC** (UDP): mỗi tệp đi trên một stream riêng. Hàng chục tệp được truyền cùng lúc, nhờ đó che đi độ trễ. Ngược lại, SMB nối tiếp từng lượt yêu cầu/phản hồi: với ping 30 ms, hiệu năng sụp đổ khi có nhiều tệp nhỏ.
- Điều khiển tắc nghẽn **BBR** và cửa sổ lớn: đạt trọn thông lượng ngay cả trên Wi-Fi, 4G hay khoảng cách xa, không sụp đổ ngay ở gói tin bị mất đầu tiên.
- Gửi UDP theo lô trên macOS (`sendmsg_x`/`recvmsg_x`) cho máy chủ và CLI.
- Nén **zstd thích ứng**: bật cho những gì nén được (văn bản, log, mã nguồn), tự động tắt cho ảnh, video và tệp nén lưu trữ.
- **Truyền delta**: khi một phiên bản của tệp đã tồn tại ở phía bên kia (máy ảo, cơ sở dữ liệu, thư viện ảnh, tệp lưu trữ đã chỉnh sửa…), chỉ những phần thay đổi được truyền đi. Cả hai phía cắt tệp theo nội dung (FastCDC), nên việc chèn thêm dữ liệu ở đầu tệp không làm lệch toàn bộ phần sau. Tự động từ 4 MiB, cho cả tải lên và tải xuống, kể cả khi phiên bản cũ được giữ lại cạnh phiên bản mới.
- **RAM và SSD làm bộ đệm** trên máy chủ: nhận trước tới 512 MB khi ổ đĩa bận, các tệp lớn bị thay thế được công bố mà không cần chờ ổ đĩa, và một bộ nhớ đệm kết quả cắt tệp trên SSD (xem "Đưa máy chủ lên Internet"). Trên một NAS dùng ổ cứng HDD, một lần tải xuống delta 4.3 GB chỉ đọc 0.4 GB đã thay đổi.
- **Tiếp tục** các lần truyền bị gián đoạn, và kiểm tra toàn vẹn **BLAKE3** cho từng tệp hoàn chỉnh.
- Ghi vào một tệp tạm ẩn, rồi công bố bằng một thao tác đổi tên nguyên tử: không bao giờ có tệp sao chép dở trông như tệp thật.

Mọi bản sao đều chính xác đến từng bit: không có chế độ mất dữ liệu nào, không bao giờ.

---

## Bảo mật: vì sao có thể đưa lên Internet (còn Samba thì không)

| | Samba / SMB | Ferrite |
|---|---|---|
| Phơi lộ | TCP 445 (+137-139), **tuyệt đối không** được mở ra Internet | Một cổng **UDP 7744** duy nhất, được thiết kế để công khai |
| Mã hóa | Tùy chọn, tùy phiên bản và cấu hình | **TLS 1.3 bắt buộc**, trao đổi khóa lai hậu lượng tử (X25519 + ML-KEM-768) |
| Danh tính máy chủ | Hiếm khi được kiểm tra | Chứng chỉ **được ghim theo dấu vân tay**, cung cấp trong liên kết mời. Cảnh báo chặn kết nối nếu nó thay đổi |
| Xác thực | Mật khẩu (NTLM: tấn công ngoại tuyến, tấn công relay) | **Không mật khẩu**: mỗi thiết bị một khóa Ed25519, chữ ký gắn với kênh TLS (kẻ tấn công trung gian không thể phát lại) |
| Thêm thiết bị | Tạo tài khoản, gửi mật khẩu | **Lời mời** dùng một lần, có thời hạn, được lưu dưới dạng băm |
| Brute force | Mặc định không có gì (phải thêm fail2ban) | Tự động cấm theo IP (theo /64 với IPv6), giới hạn số kết nối và handshake theo prefix, xác thực địa chỉ QUIC chống giả mạo và khuếch đại |
| Cô lập | Symlink và "wide links" tùy cấu hình | Mỗi thư mục chia sẻ là một **sandbox** (`cap-std`): `..`, đường dẫn tuyệt đối và liên kết trỏ ra ngoài thư mục chia sẻ đều bị từ chối |
| Thu hồi | Đổi mật khẩu | **Tức thì**, kể cả các phiên đang mở (`ferrite-server user revoke-key`) |
| Phân quyền | Theo thư mục chia sẻ / ACL | Theo người dùng và theo thư mục chia sẻ, chỉ đọc hoặc đọc-ghi |
| Mã nguồn | C, lịch sử dài các lỗ hổng nghiêm trọng | Rust, giao thức và mật mã đều bằng Rust (rustls, aws-lc-rs) |

Mọi thứ đều được ghi log: kết nối, từ chối, lệnh cấm, thao tác ghi.

Nếu một thiết bị lạ kết nối mà không có lời mời, ứng dụng sẽ hiển thị khóa công khai của thiết bị đó để gửi cho quản trị viên, người sẽ cấp quyền bằng `ferrite-server user add`.

---

## Đưa máy chủ lên Internet

1. **Cổng**: chuyển tiếp **cổng UDP 7744** trên router về máy chủ (với IPv6, chỉ cần mở tường lửa cho cổng đó). Không cần mở bất kỳ cổng TCP nào.
2. **Tên công khai**: `ferrite-server init --public-host files.example.com`, hoặc `public_host = "…"` trong `config.toml`, để liên kết mời chứa đúng địa chỉ. Một tên DNS động là đủ.
3. **Nằm sau CGNAT** (phổ biến với 4G và một số nhà cung cấp cáp quang): đi qua Tailscale/WireGuard, hoặc một VPS nhỏ.
4. **Kiểm tra dấu vân tay**: `ferrite-server fingerprint` trên máy chủ phải khớp với những gì client hiển thị.

Các thiết lập hữu ích trong `~/.ferrite-server/config.toml`: `max_connections`, `max_connections_per_ip`, `max_auth_failures`, `ban_seconds`, `handshake_timeout_secs`, `require_address_validation`, `fsync`, `thumb_cache_mb`, `prepare_on_start`, `signature_cache_mb` (bộ nhớ đệm kết quả cắt tệp cho truyền delta, mặc định 1 GB, đặt 0 để tắt), `signature_precompute_mb` (kích thước mà từ đó một tệp nhận được sẽ được cắt trước, mặc định 64 MB), `verify_writes` (đọc lại các tệp đã nhận từ ổ đĩa, bật theo mặc định).

**RAM và SSD làm bộ đệm.** Đặt thư mục của máy chủ (`~/.ferrite-server`) trên SSD, kể cả khi các thư mục chia sẻ nằm trên ổ cứng HDD:

- **RAM**: tệp nhận được được ghi vào bộ nhớ với tốc độ mạng trong khi ổ đĩa song song bắt kịp. Trên Linux, một tệp lớn thay thế tệp khác được công bố mà không cần chờ ổ đĩa (nếu không, ext4 sẽ đợi đến khi mọi thứ được ghi xong: 8 s cho 2 GB trên ổ cứng HDD). Phiên bản cũ vẫn được giữ ẩn bên cạnh cho đến khi phiên bản mới thực sự nằm trên ổ đĩa, và một journal trên SSD ghi lại mọi lần công bố đang chờ. Sau khi mất điện, mỗi tệp bị thay thế hoặc là phiên bản mới đã được kiểm tra, hoặc là phiên bản trước đó, không bao giờ là sự pha trộn giữa hai bản. Với `fsync = true`, máy chủ sẽ chờ đến khi từng tệp nằm trên ổ đĩa rồi mới xác nhận.
- **SSD**: kết quả cắt của các tệp lớn (truyền delta) được lưu ở đó, được tính ngay sau khi nhận, khi tệp vẫn còn trong RAM. Nhờ vậy, một lần tải lên delta mới không đọc gì từ ổ cứng HDD, và một lần tải xuống delta chỉ đọc các phần đã thay đổi từ đó.

**Máy không ổn định hoặc không có bộ nhớ ECC.** Ferrite được xây dựng để chịu được một máy chủ bị sập:

- **Tự động tiếp tục**: nếu máy chủ khởi động lại giữa lúc đang sao chép (sập, mất điện, cập nhật), client chờ tối đa 15 phút để máy chủ quay lại, kết nối lại với cùng dấu vân tay và cùng khóa, rồi tiếp tục từng tệp tại chỗ đã dừng. Một máy chủ không phản hồi sẽ được phát hiện trong vòng 30 s. Trong ứng dụng, thao tác tiếp theo sẽ tự kết nối lại.
- **Lỗi RAM**: mọi tệp nhận được đều được kiểm tra đầu cuối (BLAKE3). Trên Linux, tệp còn được đọc lại từ ổ đĩa sau khi ghi (từ 256 KiB, chạy nền với độ ưu tiên thấp): một bit RAM bị lật trước khi ghi sẽ được phát hiện, phiên bản hỏng được để riêng dưới tên `name.ferrite-corrompu` và phiên bản cũ được khôi phục nếu nó vẫn còn. Log của máy chủ ghi nhận đây là một lỗi.
- **Bộ nhớ**: các bộ đệm được định cỡ theo lượng RAM thực sự khả dụng (của máy, hoặc giới hạn systemd/Docker), các công cụ tạo thumbnail có giới hạn bộ nhớ, và các tác vụ nền tạm dừng khi bộ nhớ trống của máy xuống dưới 5%.
- **Watchdog**: với unit systemd được cung cấp sẵn, một máy chủ bị treo sẽ được khởi động lại sau một phút, một máy chủ đã dừng luôn được khởi động lại, Ferrite không thể chiếm quá một nửa RAM và kernel sẽ hy sinh nó sau cùng khi hết bộ nhớ.

Không biện pháp nào ở trên thay thế được bộ nhớ ECC trên một máy chủ chứa dữ liệu quan trọng.

Quản lý máy chủ:

```
ferrite-server invite --user NAME --share photos:ro --ttl 7d --uses 2
ferrite-server invites | revoke-invite ID
ferrite-server user list | add | remove | revoke-key
ferrite-server share list | add | remove
ferrite-server fingerprint
```

### Khởi động máy chủ cùng hệ thống

- **macOS**: `deploy/install-macos.sh` cài đặt và khởi chạy một launchd agent `fr.ferrite.server` (tự động khởi động lại, log tại `~/.ferrite-server/ferrite-server.log`). `deploy/install-macos.sh --uninstall` gỡ bỏ nó. Với các thư mục chia sẻ nằm trong Documents, Photos hoặc trên ổ đĩa ngoài, hãy cho phép `ferrite-server` trong **Cài đặt hệ thống → Quyền riêng tư & Bảo mật → Truy cập toàn bộ ổ đĩa**.
- **Linux**: `deploy/ferrite-server.service`, một unit systemd đã được gia cố (người dùng riêng, hệ thống chỉ đọc, không có capability, lọc lời gọi hệ thống) với cơ chế luôn khởi động lại, watchdog và giới hạn bộ nhớ. Hướng dẫn nằm ở đầu tệp. Nhớ liệt kê các thư mục chia sẻ trong `ReadWritePaths`.

---

## CLI `ferrite`

```bash
ferrite connect "ferrite://nas.local:7744?fp=…&invite=…"   # kết nối lần đầu
ferrite ls ferrite://nas.local/photos/2025
ferrite get ferrite://nas.local/photos/2025 ~/Desktop/
ferrite put ~/Movies/holidays.mov ferrite://nas.local/photos/2025/
ferrite cp ~/big-folder /Volumes/Backup/                    # sao chép cục bộ song song + nhân bản APFS
ferrite key                                                 # khóa công khai của thiết bị này
```

Ứng dụng và CLI dùng chung một danh tính và cùng danh sách máy chủ đã biết (`~/Library/Application Support/Ferrite`; biến `FERRITE_CLIENT_DIR` cho phép dùng một thư mục khác).

---

## Ferrite Photos

Ứng dụng iPhone và Mac để xem ảnh và video kỳ nghỉ của bạn từ máy chủ, theo phong cách Instagram: một bảng tin cho mỗi chuyến đi, stories "4 năm trước vào ngày này", duyệt theo tháng, mục yêu thích, bản đồ các địa điểm. Thumbnail được máy chủ tạo và lưu đệm; bản gốc chỉ được tải về khi xem video hoặc chia sẻ.

Mọi thứ được giải thích (hiện tại bằng tiếng Pháp) trong [apps/FerritePhotos/README.md](https://github.com/redorzo/leopard/blob/main/apps/FerritePhotos/README.md).

---

## Kiểm thử

```bash
cargo test -p ferrite-core -p ferrite-net -p ferrite-server -p ferrite-app
```

Các bài kiểm thử end-to-end (`crates/ferrite-server/tests/e2e.rs`) khởi chạy một máy chủ thật và kiểm tra, cùng nhiều thứ khác: phát hiện máy chủ giả mạo, lời mời dùng một lần, từ chối `..` và symlink trỏ ra ngoài thư mục chia sẻ, truyền song song theo cả hai chiều, tiếp tục truyền, thư mục chia sẻ chỉ đọc, thu hồi tức thì, truyền delta theo cả hai chiều, công bố nhanh, bộ nhớ đệm kết quả cắt tệp, và một máy chủ khởi động lại giữa lúc đang sao chép (tải lên và tải xuống tự tiếp tục, với tiến độ chính xác). Các unit test phát lại mọi trạng thái có thể xảy ra sau khi mất điện trong lúc công bố, cũng như việc để riêng một tệp bị hỏng trên ổ đĩa.

---

## Giới hạn hiện tại và hướng phát triển

- **Không mount được trong Finder**: Ferrite không phải là một hệ thống tệp. Các ứng dụng khác không thể mở trực tiếp tệp trên máy chủ (Ferrite tải nó về bộ nhớ đệm trước). Một bước tiếp theo khả dĩ: extension File Provider.
- **Không theo dõi thay đổi theo thời gian thực**: thư mục cục bộ được làm mới khi bạn quay lại ứng dụng, sau mỗi thao tác và khi nhấn ⌘R (chưa dùng FSEvents).
- **Sao chép từ máy chủ sang máy chủ** chưa được hỗ trợ (hãy đi qua Mac).
- **Kéo từ Ferrite sang Finder** chưa được hỗ trợ (chiều ngược lại thì được).
- Giao diện hiện chỉ có tiếng Pháp.
- Chưa có client đồ họa cho Windows hay Linux (CLI và máy chủ chạy được trên Linux).
- Chỉ ký ad-hoc: trên một máy Mac khác, hãy mở ứng dụng lần đầu bằng nhấp chuột phải → Mở, hoặc ký bằng chứng chỉ Developer ID và notarize ứng dụng.

## Đóng góp

Issue và pull request luôn được hoan nghênh. Vui lòng chạy các bài kiểm thử ở trên trước khi gửi thay đổi, và tuyệt đối không commit địa chỉ IP, đường dẫn hay tên thật: hãy dùng `203.0.113.x`, `2001:db8::` và `alice` trong ví dụ và bài kiểm thử.

Bản dịch của trang này có thể chậm hơn bản tiếng Anh, vốn là bản tham chiếu.

## Giấy phép

[MIT](https://github.com/redorzo/leopard/blob/main/LICENSE).
