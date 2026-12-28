<p align="center"><img src="../logo.png" width="128" alt="Leopard"></p>

# Leopard

**Rust で書かれた、macOS のためのより良い Finder。ネットワーク越しの高速コピーのために作られ、インターネットに安全に公開できる独自のセキュアなファイルサーバーを備えています。**

[English](https://github.com/redorzo/leopard) · [Français](https://github.com/redorzo/leopard/blob/main/README.md) · [Español](https://github.com/redorzo/leopard/blob/main/docs/i18n/README.es.md) · [Deutsch](https://github.com/redorzo/leopard/blob/main/docs/i18n/README.de.md) · [Italiano](https://github.com/redorzo/leopard/blob/main/docs/i18n/README.it.md) · [Português](https://github.com/redorzo/leopard/blob/main/docs/i18n/README.pt-BR.md) · [Nederlands](https://github.com/redorzo/leopard/blob/main/docs/i18n/README.nl.md) · [Polski](https://github.com/redorzo/leopard/blob/main/docs/i18n/README.pl.md) · [Türkçe](https://github.com/redorzo/leopard/blob/main/docs/i18n/README.tr.md) · [Русский](https://github.com/redorzo/leopard/blob/main/docs/i18n/README.ru.md) · [Українська](https://github.com/redorzo/leopard/blob/main/docs/i18n/README.uk.md) · [العربية](https://github.com/redorzo/leopard/blob/main/docs/i18n/README.ar.md) · [हिन्दी](https://github.com/redorzo/leopard/blob/main/docs/i18n/README.hi.md) · [Bahasa Indonesia](https://github.com/redorzo/leopard/blob/main/docs/i18n/README.id.md) · [Tiếng Việt](https://github.com/redorzo/leopard/blob/main/docs/i18n/README.vi.md) · [简体中文](https://github.com/redorzo/leopard/blob/main/docs/i18n/README.zh-CN.md) · **日本語** · [한국어](https://github.com/redorzo/leopard/blob/main/docs/i18n/README.ko.md)

> **名前について。** Leopard はプロジェクトの名前で、**Ferrite** はその転送プロトコルの名前です。現時点では、アプリ、バイナリ、Rust クレートはまだ Ferrite という名前のままです（`Ferrite.app`、`ferrite-server`、`ferrite`、`ferrite-*`）。以下のコマンドもこれらの名前を使います。

<p align="center"><img src="../screenshot.png" width="900" alt="Leopard"></p>

4 つのコンポーネントが同じエンジンを共有しています：

| | 内容 | 場所 |
|---|---|---|
| **Ferrite.app** | macOS 向けの 2 ペイン型ファイルマネージャー（ローカルとリモートに対応） | `crates/ferrite-app` |
| **ferrite-server** | QUIC + TLS 1.3 のファイルサーバー。パスワード不要で、Samba の代わりになる | `crates/ferrite-server` |
| **ferrite** | コマンドラインツール：`ls`、`get`、`put`、`cp`… | `crates/ferrite-cli` |
| **Ferrite Photos** | サーバー上の思い出を閲覧できる、Instagram 風の iPhone / Mac アプリ | `apps/FerritePhotos` |

---

## クイックスタート

必要環境：macOS 12 以降、[Rust](https://rustup.rs) 1.85 以降（edition 2024）、Xcode コマンドラインツール（`xcode-select --install`）。

```bash
scripts/bundle-macos.sh
```

このスクリプトはリリースモード（LTO）でビルドし、以下を生成します：

- `dist/Ferrite.app`：アプリ本体（ad-hoc 署名済み）。`/Applications` にドラッグして使います
- `dist/ferrite-server`：サーバー
- `dist/ferrite`：CLI

開発中にもっと速くイテレーションしたい場合は、`PROFILE=debug scripts/bundle-macos.sh` または `cargo run -p ferrite-app` を使います。

### 3 つのコマンドでサーバーを立てる

ファイルを置いているマシン（Mac、Linux NAS、VPS…）で：

```bash
ferrite-server init --share photos=/Volumes/Data/Photos --share docs=/srv/docs
```

```bash
ferrite-server invite --user alice --share '*'
```

```bash
ferrite-server run
```

`invite` は `ferrite://host:7744?fp=…&invite=…` 形式のリンク（と iPhone 用の QR コード）を出力します。Ferrite.app で **Se connecter…**（接続）→ リンクを貼り付けます。リンクにはサーバーのフィンガープリントが含まれており、最初の接続からサーバーを認証できます。さらに、デバイスの鍵を登録するための使い捨ての招待も含まれています。あとは何もする必要はありません。デバイスは接続のたびに認識されます。

フォルダやサーバーを指定してアプリを直接開くこともできます（ペインごとに引数を 1 つ）：

```bash
open -a Ferrite --args ~/Downloads "ferrite://nas.local/photos/2025"
```

---

## アプリ

Ferrite の見た目は Finder とそっくりです。サイドバー（よく使う項目、場所、Ferrite サーバー）、信号機ボタン付きの統合ツールバー、本物のシステムアイコン（特殊フォルダ、アプリ、ファイルの種類）、ローカライズされた名前、名前 / 変更日 / サイズ / 種類 の列、パスバーとステータスバー、リスト表示またはアイコン表示（⌘1 / ⌘2）、システムに追従するライト / ダークテーマ、そして macOS のアクセントカラー。UI は現在フランス語です。そのうえで、次のことができます：

- **2 ペイン**（オフにもできます）：コピーは F5、移動は F6。ペイン間、サイドバー、あるいは Finder からドラッグ＆ドロップできます。
- **ローカルとリモートを同じ UI で**：サーバーの共有はフォルダと同じように閲覧できます。Mac からサーバーへ、サーバーから Mac へのコピー、移動、名前変更、削除、フォルダ作成が可能です。
- **転送キュー**：リアルタイムのスループット、残り時間、スキップしたファイル、詳細なエラー、キャンセル。転送先にすでにある同一ファイルは検出されてスキップされます。
- **一瞬で一覧表示**：`getattrlistbulk`（数百エントリを 1 回のシステムコールで取得）、仮想化リスト（100,000 ファイルでも表示が遅くならない）、自然順ソート（"photo 2" が "photo 10" より前に来る）。
- **検索**：ツールバーの検索フィールドは入力に合わせてその場で絞り込みます。**Return** を押すと、ローカルでもサーバー上でもすべてのサブフォルダを検索します。パス（`/…` または `~/…`）を入力して Return を押すと、そこへ直接移動します。
- **Quick Look**（Space）、リモートファイルを開く（キャッシュにダウンロードしてから開く）、ローカルファイルはゴミ箱へ、サイドバーにボリュームと外付けドライブを表示。
- **競合の処理**：スマートな「両方とも残す」（同一ファイルはスキップし、それ以外は「名前 2」にリネーム）、置き換え、スキップ。**Réglages**（設定）で、並列数、圧縮、レジュームとあわせて設定できます。

### ショートカット

| キー | 操作 |
|---|---|
| ↑ ↓, ⇞ ⇟, ↖ ↘ | 移動（⇧ で選択範囲を拡張） |
| Return, ⌘↓ | 開く |
| ⌘↑, ⌫ | 親フォルダ |
| ⌘[ ⌘] | 戻る / 進む |
| Tab | ペインを切り替え |
| Space | Quick Look |
| ⌘C ⌘X ⌘V, ⌥⌘V | コピー、カット、ペースト、ここに移動 |
| F5 / F6 | もう一方のペインへコピー / 移動 |
| F2 | 名前を変更 |
| ⇧⌘N | 新規フォルダ |
| ⌘⌫ | ゴミ箱に入れる（サーバー上では確認のうえ削除） |
| ⌘F, ⇧⌘G | 検索 / フォルダへ移動 |
| ⌘1 / ⌘2 | アイコン表示 / リスト表示 |
| ⌘R | 再読み込み |
| ⇧⌘. | 隠しファイルを表示 |
| 文字キー | その文字で始まるファイルへジャンプ |

同じ操作はコンテキストメニュー（右クリック）とツールバーの「…」メニューにもあります。

---

## アーキテクチャ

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

UI は決してブロックしません。ディスクやネットワークに触れる処理はすべて別の tokio ランタイムで実行され、チャネル経由で UI に結果が戻ります。

---

## Finder や SMB より速い理由

**ローカル**

- 同じ APFS ボリューム内でのコピー：コピーではなく**クローン**（`clonefile`）を使います。サイズに関係なく一瞬で終わり、ディスクを 1 バイトも余分に消費しません。
- 複数のファイルを**並列**でコピー（デフォルトで 8 ワーカー）：SSD や数千個の小さなファイルで大きな効果があります。こうした場面で Finder はほぼ 1 つずつ順番にコピーします。
- ディスクイメージや仮想マシンの空き領域は書き込まず、**ホール**（スパースファイル）のまま残します。
- 一覧の取得はバッチ化された 1 回のシステムコール（`getattrlistbulk`）で行い、`readdir` のあとにファイルごとに `stat` を呼ぶことはしません。

**ネットワーク越し**

- **QUIC**（UDP）：各ファイルが独立したストリームで転送されます。数十のファイルが同時に送受信されるため、レイテンシが隠蔽されます。一方 SMB はリクエスト/レスポンスの往復を順番に繰り返すため、ping が 30 ms あると小さなファイルが多いときに性能が崩壊します。
- **BBR** 輻輳制御と大きなウィンドウ：Wi-Fi、4G、長距離回線でもフルスループットを出し、最初のパケットロスで失速することはありません。
- サーバーと CLI では、macOS でバッチ化された UDP 送信（`sendmsg_x`/`recvmsg_x`）を使用。
- **適応型 zstd** 圧縮：圧縮が効くもの（テキスト、ログ、コード）ではオンにし、写真・動画・アーカイブでは自動的にオフにします。
- **差分転送**：ファイルのいずれかのバージョンが相手側にすでにある場合（仮想マシン、データベース、写真カタログ、編集したアーカイブ…）、変更された部分だけが転送されます。両側がコンテンツに基づいてファイルを分割する（FastCDC）ため、先頭にデータを挿入してもその後ろがすべてずれることはありません。4 MiB 以上で自動的に有効になり、アップロードにもダウンロードにも、古いバージョンを新しいバージョンの横に残す場合にも適用されます。
- サーバー側で **RAM と SSD をバッファとして利用**：ディスクがビジーなときは最大 512 MB を先行して受信し、置き換えられる大きなファイルはディスクを待たずに公開し、SSD 上にファイル分割結果のキャッシュを持ちます（「サーバーをインターネットに公開する」を参照）。HDD を積んだ NAS では、4.3 GB の差分ダウンロードで読み込むのは変更された 0.4 GB だけです。
- 中断された転送の**レジューム**と、完了したすべてのファイルに対する **BLAKE3** での整合性チェック。
- 隠し一時ファイルに書き込み、アトミックなリネームで公開します。コピー途中のファイルが完成したファイルのように見えることは決してありません。

すべてのコピーはビット単位で完全に一致します。非可逆モードは一切ありません。

---

## セキュリティ：インターネットに公開できる理由（Samba にはできない理由）

| | Samba / SMB | Ferrite |
|---|---|---|
| 公開範囲 | TCP 445（+137-139）。インターネットに**決して**開放してはならない | **UDP 7744** ポート 1 つだけ。公開を前提に設計 |
| 暗号化 | オプション。バージョンと設定次第 | **TLS 1.3 必須**、ハイブリッド耐量子鍵交換（X25519 + ML-KEM-768） |
| サーバーの身元確認 | ほとんど検証されない | 証明書を**フィンガープリントでピン留め**し、招待リンクで配布。変わった場合は接続をブロックして警告 |
| 認証 | パスワード（NTLM：オフライン攻撃、リレー攻撃） | **パスワードなし**：デバイスごとに Ed25519 鍵を 1 つ。署名は TLS チャネルにバインドされる（中間者はリプレイできない） |
| デバイスの追加 | アカウントを作成し、パスワードを送る | 使い捨てで有効期限付きの**招待**。ハッシュ化して保存 |
| ブルートフォース | デフォルトでは対策なし（fail2ban を追加する） | IP 単位の自動 BAN（IPv6 では /64 単位）、プレフィックスごとの接続数・ハンドシェイク数の上限、なりすましと増幅攻撃を防ぐ QUIC アドレス検証 |
| 隔離 | シンボリックリンクと "wide links" は設定次第 | 各共有は**サンドボックス**（`cap-std`）：`..`、絶対パス、共有の外へ出るリンクは拒否 |
| 失効 | パスワードを変更 | **即時**、開いているセッションも含む（`ferrite-server user revoke-key`） |
| 権限 | 共有単位 / ACL | ユーザー単位かつ共有単位で、読み取り専用または読み書き |
| コード | C。深刻な脆弱性の長い歴史 | Rust。プロトコルも暗号も Rust（rustls、aws-lc-rs） |

接続、拒否、BAN、書き込み操作など、すべてがログに記録されます。

未知のデバイスが招待なしで接続してきた場合、アプリはその公開鍵を表示します。それを管理者に送ると、管理者は `ferrite-server user add` で許可できます。

---

## サーバーをインターネットに公開する

1. **ポート**：ルーターで **UDP 7744 番ポート**をサーバーへ転送します（IPv6 の場合は、ファイアウォールでそのポートを開けるだけです）。TCP ポートを開ける必要はありません。
2. **公開ホスト名**：`ferrite-server init --public-host files.example.com`、または `config.toml` に `public_host = "…"` を設定して、招待リンクに正しいアドレスが入るようにします。ダイナミック DNS のホスト名で十分です。
3. **CGNAT 配下の場合**（4G や一部の光回線事業者でよくあります）：Tailscale/WireGuard、または小さな VPS を経由します。
4. **フィンガープリントの確認**：サーバー上の `ferrite-server fingerprint` の出力が、クライアントに表示されるものと一致している必要があります。

`~/.ferrite-server/config.toml` の便利な設定：`max_connections`、`max_connections_per_ip`、`max_auth_failures`、`ban_seconds`、`handshake_timeout_secs`、`require_address_validation`、`fsync`、`thumb_cache_mb`、`prepare_on_start`、`signature_cache_mb`（差分転送用のファイル分割結果キャッシュ。デフォルト 1 GB、0 で無効）、`signature_precompute_mb`（受信したファイルを事前に分割するサイズのしきい値。デフォルト 64 MB）、`verify_writes`（受信したファイルをディスクから読み直す。デフォルトでオン）。

**RAM と SSD をバッファとして利用。** 共有が HDD 上にある場合でも、サーバーのフォルダ（`~/.ferrite-server`）は SSD に置いてください：

- **RAM**：受信したファイルはネットワーク速度でメモリに書き込まれ、その間にディスクが並行して追いつきます。Linux では、別のファイルを置き換える大きなファイルはディスクを待たずに公開されます（そうしないと ext4 はすべて書き終わるまで待ちます：HDD で 2 GB に 8 s）。新しいバージョンが実際にディスクに書き込まれるまで、古いバージョンは隠れたまま横に残り、SSD 上のジャーナルが保留中の公開をすべて記録します。停電後も、置き換えられた各ファイルは検証済みの新しいバージョンか以前のバージョンのどちらかであり、両者が混ざることはありません。`fsync = true` にすると、サーバーは各ファイルがディスクに書き込まれるまで待ってから確認応答を返します。
- **SSD**：大きなファイルの分割結果（差分転送用）はここに保存されます。受信直後、まだ RAM 上にあるうちに計算されます。これにより、新たな差分アップロードでは HDD から何も読まず、差分ダウンロードでは変更部分だけを HDD から読みます。

**不安定なマシン、または ECC メモリなしの環境。** Ferrite はサーバーがクラッシュしても耐えられるように作られています：

- **自動レジューム**：コピーの途中でサーバーが再起動した場合（クラッシュ、停電、アップデート）、クライアントはサーバーの復帰を最大 15 分待ち、同じフィンガープリントと同じ鍵で再接続して、各ファイルを中断した位置から再開します。応答しないサーバーは 30 s 以内に検出されます。アプリでは、次の操作時に自動的に再接続します。
- **RAM エラー**：受信したすべてのファイルはエンドツーエンドで検証されます（BLAKE3）。Linux では、書き込み後にディスクからもう一度読み直します（256 KiB 以上、バックグラウンドで低優先度）。書き込み前に RAM のビットが反転していれば検出され、破損したバージョンは `name.ferrite-corrompu` として退避され、古いバージョンがまだあれば元に戻されます。サーバーログにはエラーとして記録されます。
- **メモリ**：バッファは実際に使える RAM（マシン全体、または systemd/Docker の制限）に合わせてサイズが決まり、サムネイル生成ツールにはメモリ上限があり、マシンの空きメモリが 5% を下回るとバックグラウンドタスクは一時停止します。
- **ウォッチドッグ**：付属の systemd ユニットを使うと、フリーズしたサーバーは 1 分後に再起動され、停止したサーバーは必ず再起動されます。Ferrite が RAM の半分を超えて使うことはできず、メモリが尽きたときにカーネルが Ferrite を犠牲にするのは最後になります。

これらはいずれも、重要なデータを保持するサーバーにおける ECC メモリの代わりにはなりません。

サーバーの管理：

```
ferrite-server invite --user NAME --share photos:ro --ttl 7d --uses 2
ferrite-server invites | revoke-invite ID
ferrite-server user list | add | remove | revoke-key
ferrite-server share list | add | remove
ferrite-server fingerprint
```

### 起動時にサーバーを開始する

- **macOS**：`deploy/install-macos.sh` が launchd エージェント `fr.ferrite.server` をインストールして起動します（自動再起動、ログは `~/.ferrite-server/ferrite-server.log`）。`deploy/install-macos.sh --uninstall` で削除できます。Documents、Photos、または外付けドライブ上の共有については、**システム設定 → プライバシーとセキュリティ → フルディスクアクセス** で `ferrite-server` を許可してください。
- **Linux**：`deploy/ferrite-server.service` は、ハードニング済みの systemd ユニット（専用ユーザー、読み取り専用のシステム、ケーパビリティなし、システムコールのフィルタリング）で、常時再起動、ウォッチドッグ、メモリ上限を備えています。手順はファイルの先頭に書かれています。共有するフォルダを `ReadWritePaths` に列挙するのを忘れないでください。

---

## `ferrite` CLI

```bash
ferrite connect "ferrite://nas.local:7744?fp=…&invite=…"   # 初回接続
ferrite ls ferrite://nas.local/photos/2025
ferrite get ferrite://nas.local/photos/2025 ~/Desktop/
ferrite put ~/Movies/holidays.mov ferrite://nas.local/photos/2025/
ferrite cp ~/big-folder /Volumes/Backup/                    # ローカル並列コピー + APFS クローン
ferrite key                                                 # このデバイスの公開鍵
```

アプリと CLI は同じアイデンティティと同じ既知のサーバーを共有します（`~/Library/Application Support/Ferrite`。`FERRITE_CLIENT_DIR` 変数で別のディレクトリを使えます）。

---

## Ferrite Photos

サーバー上にある休暇の写真や動画を Instagram 風に閲覧できる iPhone / Mac アプリです。旅行ごとのフィード、「4 年前の今日」のストーリーズ、月ごとの閲覧、お気に入り、場所のマップ。サムネイルはサーバーが生成してキャッシュし、オリジナルは動画を見るときと共有するときにだけダウンロードされます。

詳しい説明は [apps/FerritePhotos/README.md](https://github.com/redorzo/leopard/blob/main/apps/FerritePhotos/README.md) にあります（現時点ではフランス語のみ）。

---

## テスト

```bash
cargo test -p ferrite-core -p ferrite-net -p ferrite-server -p ferrite-app
```

エンドツーエンドテスト（`crates/ferrite-server/tests/e2e.rs`）は本物のサーバーを起動し、特に次の点を検証します：なりすましサーバーの検出、使い捨て招待、`..` と共有の外へ出るシンボリックリンクの拒否、双方向の並列転送、レジューム、読み取り専用の共有、即時失効、双方向の差分転送、高速な公開、分割結果キャッシュ、そしてコピーの途中で再起動されたサーバー（アップロードもダウンロードも自動的に再開し、進捗も正確）。ユニットテストでは、公開中に停電した後に起こりうるすべての状態と、ディスク上で破損したファイルの退避を再現します。

---

## 現在の制限と今後の予定

- **Finder にマウントできない**：Ferrite はファイルシステムではありません。他のアプリはサーバー上のファイルを直接開けません（Ferrite がまずキャッシュにダウンロードします）。考えられる次のステップは File Provider 拡張です。
- **リアルタイム監視なし**：ローカルフォルダは、アプリに戻ったとき、各操作の後、⌘R を押したときに更新されます（FSEvents にはまだ未対応）。
- **サーバー間のコピー**には対応していません（Mac を経由してください）。
- **Ferrite から Finder へのドラッグ**には対応していません（逆方向は動作します）。
- UI は今のところフランス語のみです。
- Windows や Linux 向けの GUI クライアントはありません（CLI とサーバーは Linux で動作します）。
- ad-hoc 署名のみ：別の Mac では、初回は右クリック → 開く でアプリを開くか、Developer ID 証明書で署名して公証（notarize）してください。

## コントリビュート

Issue や Pull Request を歓迎します。変更を送る前に上記のテストを実行してください。また、実在の IP アドレス、パス、名前は絶対にコミットしないでください。例やテストでは `203.0.113.x`、`2001:db8::`、`alice` を使ってください。

このページの翻訳は、基準となる英語版より遅れている場合があります。

## ライセンス

[MIT](https://github.com/redorzo/leopard/blob/main/LICENSE)。
