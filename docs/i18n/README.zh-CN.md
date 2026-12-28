<p align="center"><img src="../logo.png" width="128" alt="Leopard"></p>

# Leopard

**一个更好的 macOS Finder：用 Rust 编写，专为通过网络快速复制而打造，并自带一个可以放心暴露在公网上的安全文件服务器。**

[English](https://github.com/redorzo/leopard) · [Français](https://github.com/redorzo/leopard/blob/main/README.md) · [Español](https://github.com/redorzo/leopard/blob/main/docs/i18n/README.es.md) · [Deutsch](https://github.com/redorzo/leopard/blob/main/docs/i18n/README.de.md) · [Italiano](https://github.com/redorzo/leopard/blob/main/docs/i18n/README.it.md) · [Português](https://github.com/redorzo/leopard/blob/main/docs/i18n/README.pt-BR.md) · [Nederlands](https://github.com/redorzo/leopard/blob/main/docs/i18n/README.nl.md) · [Polski](https://github.com/redorzo/leopard/blob/main/docs/i18n/README.pl.md) · [Türkçe](https://github.com/redorzo/leopard/blob/main/docs/i18n/README.tr.md) · [Русский](https://github.com/redorzo/leopard/blob/main/docs/i18n/README.ru.md) · [Українська](https://github.com/redorzo/leopard/blob/main/docs/i18n/README.uk.md) · [العربية](https://github.com/redorzo/leopard/blob/main/docs/i18n/README.ar.md) · [हिन्दी](https://github.com/redorzo/leopard/blob/main/docs/i18n/README.hi.md) · [Bahasa Indonesia](https://github.com/redorzo/leopard/blob/main/docs/i18n/README.id.md) · [Tiếng Việt](https://github.com/redorzo/leopard/blob/main/docs/i18n/README.vi.md) · **简体中文** · [日本語](https://github.com/redorzo/leopard/blob/main/docs/i18n/README.ja.md) · [한국어](https://github.com/redorzo/leopard/blob/main/docs/i18n/README.ko.md)

> **名称说明。** Leopard 是项目的名称，**Ferrite** 是其传输协议的名称。目前，应用、二进制文件和 Rust crate 仍沿用 Ferrite 这个名字（`Ferrite.app`、`ferrite-server`、`ferrite`、`ferrite-*`），下文的命令也使用这些名称。

<p align="center"><img src="../screenshot.png" width="900" alt="Leopard"></p>

四个组件共用同一个引擎：

| | 是什么 | 位置 |
|---|---|---|
| **Ferrite.app** | macOS 双栏文件管理器，同时支持本地和远程 | `crates/ferrite-app` |
| **ferrite-server** | 基于 QUIC + TLS 1.3 的文件服务器，无需密码，可替代 Samba | `crates/ferrite-server` |
| **ferrite** | 命令行工具：`ls`、`get`、`put`、`cp`… | `crates/ferrite-cli` |
| **Ferrite Photos** | Instagram 风格的 iPhone 和 Mac 应用，用于浏览服务器上的回忆 | `apps/FerritePhotos` |

---

## 快速开始

环境要求：macOS 12 或更高版本，[Rust](https://rustup.rs) 1.85 或更高版本（edition 2024），Xcode 命令行工具（`xcode-select --install`）。

```bash
scripts/bundle-macos.sh
```

该脚本以 release 模式（LTO）构建，并生成：

- `dist/Ferrite.app`：应用本体，已做 ad-hoc 签名，拖入 `/Applications` 即可；
- `dist/ferrite-server`：服务器；
- `dist/ferrite`：CLI。

开发时如需更快地迭代：`PROFILE=debug scripts/bundle-macos.sh`，或 `cargo run -p ferrite-app`。

### 3 条命令搭建服务器

在存放文件的机器上（Mac、Linux NAS、VPS…）：

```bash
ferrite-server init --share photos=/Volumes/Data/Photos --share docs=/srv/docs
```

```bash
ferrite-server invite --user alice --share '*'
```

```bash
ferrite-server run
```

`invite` 会输出一个 `ferrite://host:7744?fp=…&invite=…` 链接（以及一个供 iPhone 扫描的二维码）。在 Ferrite.app 中：**Se connecter…**（连接）→ 粘贴链接。该链接包含服务器的指纹，从第一次连接起就能验证服务器的身份；还包含一个一次性邀请，用于注册该设备的密钥。之后无需任何操作：每次连接时设备都会被自动识别。

也可以让应用直接打开某个文件夹或服务器，每个参数对应一个面板：

```bash
open -a Ferrite --args ~/Downloads "ferrite://nas.local/photos/2025"
```

---

## 应用

Ferrite 的外观和 Finder 一样：侧边栏（个人收藏、位置、Ferrite 服务器）、带红绿灯按钮的统一工具栏、真实的系统图标（特殊文件夹、应用、文件类型）、本地化名称、名称 / 修改日期 / 大小 / 种类 列、路径栏和状态栏、列表或图标视图（⌘1 / ⌘2）、跟随系统的浅色或深色主题，以及 macOS 的强调色。界面目前为法语。在此之上，它还提供：

- **双栏**（可关闭）：复制用 F5，移动用 F6。支持在两栏之间、拖到侧边栏或从 Finder 拖放。
- **本地与远程统一在同一界面**：浏览服务器上的共享就像浏览普通文件夹一样。可以从 Mac 复制到服务器、从服务器复制到 Mac，也可以移动、重命名、删除、新建文件夹。
- **传输队列**：实时吞吐量、剩余时间、已跳过的文件、详细错误信息、取消。目标位置已存在的相同文件会被识别并跳过。
- **秒开目录**：`getattrlistbulk`（一次系统调用获取数百个条目）、虚拟化列表（100,000 个文件也不会拖慢显示）、自然排序（“photo 2” 排在 “photo 10” 之前）。
- **搜索**：工具栏搜索框随输入实时过滤；按 **Return** 会搜索所有子文件夹，本地和服务器上均可。输入路径（`/…` 或 `~/…`）后按 Return 可直接跳转过去。
- **Quick Look**（Space）、打开远程文件（先下载到缓存再打开）、本地文件可移到废纸篓、侧边栏中显示宗卷和外置驱动器。
- **冲突处理**：智能“保留两者”（相同文件直接跳过，其余文件重命名为“名称 2”）、替换或跳过。可在 **Réglages**（设置）中配置，同时还能设置并行度、压缩和断点续传。

### 快捷键

| 按键 | 操作 |
|---|---|
| ↑ ↓, ⇞ ⇟, ↖ ↘ | 移动（按住 ⇧ 扩展选择） |
| Return, ⌘↓ | 打开 |
| ⌘↑, ⌫ | 上级文件夹 |
| ⌘[ ⌘] | 后退 / 前进 |
| Tab | 切换面板 |
| Space | Quick Look |
| ⌘C ⌘X ⌘V, ⌥⌘V | 复制、剪切、粘贴、移动到此处 |
| F5 / F6 | 复制 / 移动到另一栏 |
| F2 | 重命名 |
| ⇧⌘N | 新建文件夹 |
| ⌘⌫ | 移到废纸篓（在服务器上为删除，需确认） |
| ⌘F, ⇧⌘G | 搜索 / 前往文件夹 |
| ⌘1 / ⌘2 | 图标视图 / 列表视图 |
| ⌘R | 刷新 |
| ⇧⌘. | 显示隐藏文件 |
| 字母 | 跳转到以这些字母开头的文件 |

同样的操作也可以在右键菜单（右键单击）和工具栏的“…”菜单中找到。

---

## 架构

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

界面永不阻塞：所有涉及磁盘或网络的操作都运行在独立的 tokio 运行时上，并通过 channel 将结果传回界面。

---

## 为什么比 Finder 和 SMB 更快

**本地**

- 在同一 APFS 宗卷内复制：用**克隆**（`clonefile`）代替复制。无论文件多大都瞬间完成，而且不会额外占用一个字节的磁盘空间。
- 多个文件**并行**复制（默认 8 个 worker）：在 SSD 上以及面对成千上万个小文件时提升巨大，而 Finder 在这种场景下基本是一个接一个地复制。
- 磁盘映像和虚拟机中的空白区域保留为**空洞**（稀疏文件），而不会被实际写入。
- 列目录只用一次批量系统调用（`getattrlistbulk`），而不是先 `readdir` 再对每个文件调用一次 `stat`。

**网络**

- **QUIC**（UDP）：每个文件走独立的 stream。数十个文件同时在途，从而掩盖延迟。而 SMB 则是一来一回地串行请求/响应：在 30 ms 的 ping 下，面对大量小文件时性能会断崖式下跌。
- **BBR** 拥塞控制和大窗口：即使在 Wi-Fi、4G 或远距离链路上也能跑满带宽，不会因为第一次丢包就崩掉。
- 在 macOS 上批量发送 UDP（`sendmsg_x`/`recvmsg_x`），服务器和 CLI 均已启用。
- **自适应 zstd** 压缩：对可压缩的内容（文本、日志、代码）开启，对照片、视频和归档文件自动关闭。
- **增量传输**（delta）：当对端已经有该文件的某个版本时（虚拟机、数据库、照片图库、修改过的归档文件…），只传输发生变化的部分。两端都按内容切分文件（FastCDC），因此在文件开头插入数据也不会导致后面的内容全部错位。从 4 MiB 起自动启用，上传和下载均适用，包括旧版本与新版本并存的情况。
- 服务器端以**内存和 SSD 作为缓冲**：磁盘繁忙时最多可预先接收 512 MB，替换大文件时无需等待磁盘即可发布，并在 SSD 上缓存文件切块结果（见“将服务器暴露到公网”）。在使用机械硬盘的 NAS 上，一次 4.3 GB 的增量下载只需读取发生变化的 0.4 GB。
- 中断传输的**断点续传**，以及对每个完整文件进行 **BLAKE3** 完整性校验。
- 先写入隐藏的临时文件，再通过原子重命名发布：绝不会出现一个复制了一半、看起来却像完整文件的文件。

所有复制都逐位精确：没有任何有损模式，永远不会有。

---

## 安全：为什么它可以暴露在公网上（而 Samba 不行）

| | Samba / SMB | Ferrite |
|---|---|---|
| 暴露面 | TCP 445（+137-139），**绝不能**对公网开放 | 仅一个 **UDP 7744** 端口，本就为公网暴露而设计 |
| 加密 | 可选，取决于版本和配置 | **强制 TLS 1.3**，混合后量子密钥交换（X25519 + ML-KEM-768） |
| 服务器身份 | 很少校验 | 证书**按指纹固定**（pinning），由邀请链接提供。一旦变化即阻断连接并告警 |
| 认证 | 密码（NTLM：离线破解、中继攻击） | **无密码**：每台设备一把 Ed25519 密钥，签名绑定到 TLS 通道（中间人无法重放） |
| 添加设备 | 创建账号、发送密码 | 一次性、会过期的**邀请**，以哈希形式存储 |
| 暴力破解 | 默认毫无防护（需另装 fail2ban） | 按 IP 自动封禁（IPv6 下按 /64），按前缀限制连接数和握手数，通过 QUIC 地址验证防御伪造和放大攻击 |
| 隔离 | 符号链接和 “wide links” 视配置而定 | 每个共享都是一个**沙箱**（`cap-std`）：`..`、绝对路径以及指向共享之外的链接一律拒绝 |
| 吊销 | 修改密码 | **即时生效**，已打开的会话也包括在内（`ferrite-server user revoke-key`） |
| 权限 | 按共享 / ACL | 按用户和按共享，只读或读写 |
| 代码 | C 语言，严重漏洞的历史由来已久 | Rust，协议和密码学实现也都是 Rust（rustls、aws-lc-rs） |

所有事件都会记录日志：连接、拒绝、封禁、写操作。

如果未知设备在没有邀请的情况下连接，应用会显示该设备的公钥，以便发给管理员，由管理员通过 `ferrite-server user add` 授权。

---

## 将服务器暴露到公网

1. **端口**：在路由器上将 **UDP 7744 端口**转发到服务器（使用 IPv6 时，只需在防火墙上放行该端口）。无需开放任何 TCP 端口。
2. **公网域名**：`ferrite-server init --public-host files.example.com`，或在 `config.toml` 中设置 `public_host = "…"`，让邀请链接包含正确的地址。用动态 DNS 域名就够了。
3. **位于 CGNAT 之后**（在 4G 和部分光纤宽带运营商中很常见）：通过 Tailscale/WireGuard 或一台小型 VPS 中转。
4. **核对指纹**：服务器上 `ferrite-server fingerprint` 的输出必须与客户端显示的一致。

`~/.ferrite-server/config.toml` 中常用的配置项：`max_connections`、`max_connections_per_ip`、`max_auth_failures`、`ban_seconds`、`handshake_timeout_secs`、`require_address_validation`、`fsync`、`thumb_cache_mb`、`prepare_on_start`、`signature_cache_mb`（增量传输用的文件切块缓存，默认 1 GB，设为 0 则禁用）、`signature_precompute_mb`（接收的文件达到该大小即提前切块，默认 64 MB）、`verify_writes`（从磁盘重新读取接收到的文件，默认开启）。

**内存和 SSD 作为缓冲。** 即使共享位于机械硬盘上，也请把服务器目录（`~/.ferrite-server`）放在 SSD 上：

- **内存**：接收的文件以网络速度写入内存，同时磁盘在后台并行追赶。在 Linux 上，替换另一个文件的大文件无需等待磁盘即可发布（否则 ext4 会等到全部写完：在机械硬盘上 2 GB 需要 8 s）。在新版本真正落盘之前，旧版本会隐藏保留在旁边，SSD 上的日志（journal）会记录每一次待完成的发布。断电后，每个被替换的文件要么是经过校验的新版本，要么是之前的版本，绝不会是两者的混合。若设置 `fsync = true`，服务器则会等每个文件落盘后再确认。
- **SSD**：大文件的切块结果（用于增量传输）保存在这里，在接收完成后、文件仍在内存中时立即计算。这样一来，新的增量上传无需从机械硬盘读取任何数据，增量下载也只从中读取发生变化的部分。

**机器不稳定或没有 ECC 内存。** Ferrite 的设计能够扛住服务器崩溃：

- **自动续传**：如果服务器在复制过程中重启（崩溃、断电、更新），客户端最多等待 15 分钟让它恢复，用同一指纹和同一密钥重新连接，然后从每个文件中断的位置继续。无响应的服务器会在 30 s 内被检测到。在应用中，下一次操作会自动重连。
- **内存错误**：每个接收的文件都会进行端到端校验（BLAKE3）。在 Linux 上，文件写入后还会从磁盘重新读取一遍（256 KiB 起，在后台以低优先级执行）：写入前发生的内存比特翻转会被检测出来，损坏的版本会被另存为 `name.ferrite-corrompu`，旧版本若仍存在则会被恢复。服务器日志会将其记录为错误。
- **内存占用**：缓冲区按实际可用的内存（整机，或 systemd/Docker 的限制）确定大小，缩略图工具设有内存上限，当机器空闲内存低于 5% 时后台任务会暂停。
- **看门狗**：使用随附的 systemd unit 时，卡死的服务器会在一分钟后被重启，停止的服务器总会被重新拉起，Ferrite 最多只能占用一半内存，并且在内存耗尽时内核会最后才牺牲它。

以上措施都无法替代存放重要数据的服务器上的 ECC 内存。

管理服务器：

```
ferrite-server invite --user NAME --share photos:ro --ttl 7d --uses 2
ferrite-server invites | revoke-invite ID
ferrite-server user list | add | remove | revoke-key
ferrite-server share list | add | remove
ferrite-server fingerprint
```

### 开机自动启动服务器

- **macOS**：`deploy/install-macos.sh` 会安装并启动一个 launchd agent `fr.ferrite.server`（自动重启，日志位于 `~/.ferrite-server/ferrite-server.log`）。`deploy/install-macos.sh --uninstall` 可将其移除。如果共享位于 Documents、Photos 或外置驱动器上，请在**系统设置 → 隐私与安全性 → 完全磁盘访问权限**中允许 `ferrite-server`。
- **Linux**：`deploy/ferrite-server.service`，一个经过加固的 systemd unit（专用用户、只读系统、无 capabilities、系统调用过滤），带有无条件重启、看门狗和内存上限。使用说明位于文件开头。记得在 `ReadWritePaths` 中列出要共享的文件夹。

---

## `ferrite` CLI

```bash
ferrite connect "ferrite://nas.local:7744?fp=…&invite=…"   # 首次连接
ferrite ls ferrite://nas.local/photos/2025
ferrite get ferrite://nas.local/photos/2025 ~/Desktop/
ferrite put ~/Movies/holidays.mov ferrite://nas.local/photos/2025/
ferrite cp ~/big-folder /Volumes/Backup/                    # 本地并行复制 + APFS 克隆
ferrite key                                                 # 本设备的公钥
```

应用和 CLI 共享同一个身份和同一份已知服务器列表（`~/Library/Application Support/Ferrite`；可通过 `FERRITE_CLIENT_DIR` 变量改用其他目录）。

---

## Ferrite Photos

一款 iPhone 和 Mac 应用，以 Instagram 的风格浏览服务器上的假期照片和视频：每次旅行一个信息流、“4 年前的今天”快拍、按月浏览、收藏、地点地图。缩略图由服务器生成并缓存；只有播放视频或分享时才会下载原始文件。

完整说明（目前仅有法语版）见 [apps/FerritePhotos/README.md](https://github.com/redorzo/leopard/blob/main/apps/FerritePhotos/README.md)。

---

## 测试

```bash
cargo test -p ferrite-core -p ferrite-net -p ferrite-server -p ferrite-app
```

端到端测试（`crates/ferrite-server/tests/e2e.rs`）会启动一个真实的服务器，检查的内容包括：识别伪造的服务器、一次性邀请、拒绝 `..` 和指向共享之外的符号链接、双向并行传输、断点续传、只读共享、即时吊销、双向增量传输、快速发布、切块缓存，以及服务器在复制中途重启（上传和下载都会自动续传，进度准确无误）。单元测试会重放发布过程中断电后所有可能出现的状态，以及将磁盘上已损坏的文件隔离出来的处理。

---

## 当前限制与后续计划

- **无法在 Finder 中挂载**：Ferrite 不是文件系统。其他应用无法直接打开服务器上的文件（Ferrite 会先将其下载到缓存）。可能的下一步：File Provider 扩展。
- **没有实时监听**：本地文件夹会在你回到应用时、每次操作之后以及按 ⌘R 时刷新（尚未接入 FSEvents）。
- 不支持**服务器到服务器的复制**（需经由 Mac 中转）。
- 不支持**从 Ferrite 拖到 Finder**（反方向可以）。
- 界面目前仅有法语。
- 没有 Windows 或 Linux 的图形客户端（CLI 和服务器可在 Linux 上运行）。
- 仅有 ad-hoc 签名：在另一台 Mac 上首次打开应用时，请右键单击 → 打开；或者使用 Developer ID 证书签名并进行公证（notarize）。

## 参与贡献

欢迎提交 issue 和 pull request。提交更改前请先运行上述测试，并且切勿提交真实的 IP 地址、路径或姓名：在示例和测试中请使用 `203.0.113.x`、`2001:db8::` 和 `alice`。

本页面的翻译可能落后于英文版，请以英文版为准。

## 许可证

[MIT](https://github.com/redorzo/leopard/blob/main/LICENSE)。
