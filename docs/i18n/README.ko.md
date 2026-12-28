<p align="center"><img src="../logo.png" width="128" alt="Leopard"></p>

# Leopard

**Rust로 작성된 더 나은 macOS용 Finder. 네트워크를 통한 빠른 복사를 위해 만들어졌으며, 인터넷에 안전하게 공개할 수 있는 자체 보안 파일 서버를 갖추고 있습니다.**

[English](https://github.com/redorzo/leopard) · [Français](https://github.com/redorzo/leopard/blob/main/README.md) · [Español](https://github.com/redorzo/leopard/blob/main/docs/i18n/README.es.md) · [Deutsch](https://github.com/redorzo/leopard/blob/main/docs/i18n/README.de.md) · [Italiano](https://github.com/redorzo/leopard/blob/main/docs/i18n/README.it.md) · [Português](https://github.com/redorzo/leopard/blob/main/docs/i18n/README.pt-BR.md) · [Nederlands](https://github.com/redorzo/leopard/blob/main/docs/i18n/README.nl.md) · [Polski](https://github.com/redorzo/leopard/blob/main/docs/i18n/README.pl.md) · [Türkçe](https://github.com/redorzo/leopard/blob/main/docs/i18n/README.tr.md) · [Русский](https://github.com/redorzo/leopard/blob/main/docs/i18n/README.ru.md) · [Українська](https://github.com/redorzo/leopard/blob/main/docs/i18n/README.uk.md) · [العربية](https://github.com/redorzo/leopard/blob/main/docs/i18n/README.ar.md) · [हिन्दी](https://github.com/redorzo/leopard/blob/main/docs/i18n/README.hi.md) · [Bahasa Indonesia](https://github.com/redorzo/leopard/blob/main/docs/i18n/README.id.md) · [Tiếng Việt](https://github.com/redorzo/leopard/blob/main/docs/i18n/README.vi.md) · [简体中文](https://github.com/redorzo/leopard/blob/main/docs/i18n/README.zh-CN.md) · [日本語](https://github.com/redorzo/leopard/blob/main/docs/i18n/README.ja.md) · **한국어**

> **이름.** Leopard는 프로젝트의 이름이고, **Ferrite**는 그 전송 프로토콜의 이름입니다. 현재 앱, 바이너리, Rust 크레이트는 아직 Ferrite라는 이름을 쓰고 있으며 (`Ferrite.app`, `ferrite-server`, `ferrite`, `ferrite-*`), 아래 명령도 이 이름을 사용합니다.

<p align="center"><img src="../screenshot.png" width="900" alt="Leopard"></p>

네 가지 구성 요소가 같은 엔진을 공유합니다:

| | 무엇 | 위치 |
|---|---|---|
| **Ferrite.app** | macOS용 듀얼 패널 파일 관리자, 로컬과 원격 모두 지원 | `crates/ferrite-app` |
| **ferrite-server** | QUIC + TLS 1.3 파일 서버, 비밀번호 없음, Samba 대체 | `crates/ferrite-server` |
| **ferrite** | 명령줄 도구: `ls`, `get`, `put`, `cp`… | `crates/ferrite-cli` |
| **Ferrite Photos** | 서버에 있는 추억을 둘러보는 Instagram 스타일의 iPhone 및 Mac 앱 | `apps/FerritePhotos` |

---

## 빠른 시작

요구 사항: macOS 12 이상, [Rust](https://rustup.rs) 1.85 이상(edition 2024), Xcode 명령줄 도구(`xcode-select --install`).

```bash
scripts/bundle-macos.sh
```

이 스크립트는 릴리스 모드(LTO)로 빌드하며 다음을 생성합니다:

- `dist/Ferrite.app`: ad-hoc 서명된 앱, `/Applications`로 드래그하면 됩니다;
- `dist/ferrite-server`: 서버;
- `dist/ferrite`: CLI.

개발 중에 더 빠르게 반복하려면: `PROFILE=debug scripts/bundle-macos.sh` 또는 `cargo run -p ferrite-app`.

### 명령어 3개로 서버 띄우기

파일을 보관하는 머신(Mac, Linux NAS, VPS…)에서:

```bash
ferrite-server init --share photos=/Volumes/Data/Photos --share docs=/srv/docs
```

```bash
ferrite-server invite --user alice --share '*'
```

```bash
ferrite-server run
```

`invite`는 `ferrite://host:7744?fp=…&invite=…` 링크(와 iPhone용 QR 코드)를 출력합니다. Ferrite.app에서 **Se connecter…**(연결) → 링크를 붙여넣습니다. 링크에는 서버의 지문(fingerprint)이 담겨 있어 첫 연결부터 서버를 인증하며, 기기의 키를 등록하는 일회용 초대도 함께 들어 있습니다. 그 이후로는 아무것도 할 필요가 없습니다. 기기는 연결할 때마다 인식됩니다.

폴더나 서버를 지정해 앱을 바로 열 수도 있습니다. 패널당 인수 하나씩입니다:

```bash
open -a Ferrite --args ~/Downloads "ferrite://nas.local/photos/2025"
```

---

## 앱

Ferrite는 Finder처럼 생겼습니다: 사이드바(즐겨찾기, 위치, Ferrite 서버), 신호등 버튼이 있는 통합 툴바, 실제 시스템 아이콘(특수 폴더, 앱, 파일 유형), 현지화된 이름, 이름 / 수정일 / 크기 / 종류 열, 경로 막대와 상태 막대, 목록 또는 아이콘 보기(⌘1 / ⌘2), 시스템 설정을 따르는 라이트 또는 다크 테마, 그리고 macOS 강조 색상까지. 인터페이스는 현재 프랑스어입니다. 여기에 더해 다음 기능을 제공합니다:

- **듀얼 패널**(끌 수 있음): 복사는 F5, 이동은 F6. 패널 사이, 사이드바, 또는 Finder에서 드래그 앤 드롭할 수 있습니다.
- **로컬과 원격을 같은 인터페이스에서**: 서버의 공유 폴더를 일반 폴더처럼 탐색합니다. Mac에서 서버로, 서버에서 Mac으로 복사하고, 이동, 이름 변경, 삭제, 폴더 생성을 할 수 있습니다.
- **전송 대기열**: 실시간 처리량, 남은 시간, 건너뛴 파일, 상세한 오류, 취소. 대상 위치에 이미 있는 동일한 파일은 인식해서 건너뜁니다.
- **즉각적인 목록 표시**: `getattrlistbulk`(수백 개 항목을 시스템 호출 한 번으로), 가상화된 목록(파일 100,000개도 표시 속도가 느려지지 않음), 자연 정렬("photo 2"가 "photo 10"보다 앞).
- **검색**: 툴바의 검색 필드는 입력하는 즉시 필터링합니다. **Return**을 누르면 로컬과 서버 모두에서 모든 하위 폴더를 검색합니다. 경로(`/…` 또는 `~/…`)를 입력하고 Return을 누르면 그곳으로 바로 이동합니다.
- **Quick Look**(Space), 원격 파일 열기(캐시에 다운로드한 다음 열기), 로컬 파일용 휴지통, 사이드바의 볼륨과 외장 드라이브.
- **충돌 처리**: 똑똑한 "둘 다 유지"(동일한 파일은 건너뛰고, 나머지는 "이름 2"로 이름 변경), 교체, 또는 건너뛰기. 병렬 처리, 압축, 이어받기와 함께 **Réglages**(설정)에서 구성할 수 있습니다.

### 단축키

| 키 | 동작 |
|---|---|
| ↑ ↓, ⇞ ⇟, ↖ ↘ | 이동(⇧로 선택 확장) |
| Return, ⌘↓ | 열기 |
| ⌘↑, ⌫ | 상위 폴더 |
| ⌘[ ⌘] | 뒤로 / 앞으로 |
| Tab | 패널 전환 |
| Space | Quick Look |
| ⌘C ⌘X ⌘V, ⌥⌘V | 복사, 잘라내기, 붙여넣기, 여기로 이동 |
| F5 / F6 | 다른 패널로 복사 / 이동 |
| F2 | 이름 변경 |
| ⇧⌘N | 새 폴더 |
| ⌘⌫ | 휴지통으로 이동(서버에서는 확인 후 삭제) |
| ⌘F, ⇧⌘G | 검색 / 폴더로 이동 |
| ⌘1 / ⌘2 | 아이콘 보기 / 목록 보기 |
| ⌘R | 새로 고침 |
| ⇧⌘. | 숨김 파일 보기 |
| 문자 | 해당 문자로 시작하는 파일로 이동 |

같은 동작은 컨텍스트 메뉴(오른쪽 클릭)와 툴바의 "…" 메뉴에도 있습니다.

---

## 아키텍처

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

인터페이스는 절대 블로킹되지 않습니다: 디스크나 네트워크를 건드리는 모든 작업은 별도의 tokio 런타임에서 실행되고, 채널을 통해 인터페이스로 돌아옵니다.

---

## Finder와 SMB보다 빠른 이유

**로컬**

- 같은 APFS 볼륨 안에서의 복사: 복사 대신 **클론**(`clonefile`)을 사용합니다. 크기와 상관없이 즉시 끝나며, 디스크를 1바이트도 추가로 쓰지 않습니다.
- 여러 파일을 **병렬로** 복사(기본 워커 8개): SSD와 수천 개의 작은 파일에서 큰 이득이 있으며, 이런 경우 Finder는 대부분 하나씩 차례로 복사합니다.
- 디스크 이미지와 가상 머신의 빈 영역은 기록하지 않고 **홀**(sparse 파일)로 남겨 둡니다.
- `readdir` 후 파일마다 `stat`를 호출하는 대신, 배치 시스템 호출 한 번(`getattrlistbulk`)으로 목록을 가져옵니다.

**네트워크**

- **QUIC**(UDP): 각 파일이 독립된 스트림으로 전송됩니다. 수십 개의 파일이 동시에 전송되므로 지연 시간이 가려집니다. 반면 SMB는 요청/응답 왕복을 줄줄이 이어가기 때문에, ping 30 ms 환경에서 작은 파일이 많으면 성능이 무너집니다.
- **BBR** 혼잡 제어와 큰 윈도: Wi-Fi, 4G, 장거리 구간에서도 최대 처리량을 내며, 첫 패킷 손실에 무너지지 않습니다.
- 서버와 CLI는 macOS에서 배치 UDP 전송(`sendmsg_x`/`recvmsg_x`)을 사용합니다.
- **적응형 zstd** 압축: 압축이 잘 되는 데이터(텍스트, 로그, 코드)에는 켜고, 사진·동영상·아카이브에는 자동으로 끕니다.
- **델타 전송**: 파일의 어떤 버전이 이미 반대편에 있으면(가상 머신, 데이터베이스, 사진 카탈로그, 편집한 아카이브…) 변경된 부분만 전송됩니다. 양쪽 모두 내용 기준으로 파일을 자르므로(FastCDC), 앞부분에 데이터가 삽입되어도 뒤쪽 전체가 밀리지 않습니다. 4 MiB부터 자동으로 적용되며, 업로드와 다운로드 모두, 이전 버전을 새 버전 옆에 보관하는 경우에도 동작합니다.
- 서버에서 **RAM과 SSD를 버퍼로 활용**: 디스크가 바쁠 때 최대 512 MB까지 미리 수신하고, 교체되는 큰 파일은 디스크를 기다리지 않고 반영하며, SSD에 파일 청크 캐시를 둡니다("서버를 인터넷에 공개하기" 참고). 하드 디스크를 쓰는 NAS에서 4.3 GB 델타 다운로드는 변경된 0.4 GB만 읽습니다.
- 중단된 전송의 **이어받기**, 그리고 완료된 모든 파일에 대한 **BLAKE3** 무결성 검사.
- 숨겨진 임시 파일에 쓴 뒤 원자적 이름 변경으로 반영합니다: 복사가 절반만 된 파일이 진짜 파일처럼 보이는 일은 절대 없습니다.

모든 복사는 비트 단위로 정확합니다: 손실 모드는 어떤 경우에도 없습니다.

---

## 보안: 인터넷에 공개해도 되는 이유(Samba는 안 되는 이유)

| | Samba / SMB | Ferrite |
|---|---|---|
| 노출 | TCP 445(+137-139), 인터넷에 **절대** 열면 안 됨 | **UDP 7744** 포트 하나만, 공개를 전제로 설계 |
| 암호화 | 선택 사항, 버전과 설정에 따라 다름 | **TLS 1.3 필수**, 하이브리드 포스트 양자 키 교환(X25519 + ML-KEM-768) |
| 서버 신원 | 거의 확인하지 않음 | 인증서를 **지문으로 고정(pinning)**, 초대 링크로 제공. 바뀌면 연결을 차단하고 경고 |
| 인증 | 비밀번호(NTLM: 오프라인 공격, 릴레이 공격) | **비밀번호 없음**: 기기마다 Ed25519 키 하나, 서명이 TLS 채널에 바인딩됨(중간자가 재전송할 수 없음) |
| 기기 추가 | 계정 생성, 비밀번호 전달 | 일회용이며 만료되는 **초대**, 해시로 저장 |
| 무차별 대입 공격 | 기본적으로 대책 없음(fail2ban 추가 필요) | IP별 자동 차단(IPv6는 /64 단위), 프리픽스별 연결 수 및 핸드셰이크 수 상한, 스푸핑과 증폭 공격을 막는 QUIC 주소 검증 |
| 격리 | 심볼릭 링크와 "wide links"는 설정에 따라 다름 | 모든 공유는 **샌드박스**(`cap-std`): `..`, 절대 경로, 공유 밖으로 나가는 링크는 거부 |
| 폐기 | 비밀번호 변경 | **즉시**, 열려 있는 세션 포함(`ferrite-server user revoke-key`) |
| 권한 | 공유별 / ACL | 사용자별 및 공유별, 읽기 전용 또는 읽기-쓰기 |
| 코드 | C, 치명적 취약점의 오랜 역사 | Rust, 프로토콜과 암호화도 Rust(rustls, aws-lc-rs) |

연결, 거부, 차단, 쓰기 작업 등 모든 것이 로그로 기록됩니다.

알 수 없는 기기가 초대 없이 연결하면, 앱은 그 기기의 공개 키를 보여 주어 관리자에게 보낼 수 있게 하고, 관리자는 `ferrite-server user add`로 승인합니다.

---

## 서버를 인터넷에 공개하기

1. **포트**: 라우터에서 **UDP 7744 포트**를 서버로 포워딩합니다(IPv6에서는 방화벽에서 해당 포트만 열면 됩니다). TCP 포트는 열 필요가 없습니다.
2. **공개 이름**: `ferrite-server init --public-host files.example.com` 또는 `config.toml`의 `public_host = "…"`로 초대 링크에 올바른 주소가 들어가게 합니다. 동적 DNS 이름이면 충분합니다.
3. **CGNAT 뒤에 있는 경우**(4G와 일부 광랜 사업자에서 흔함): Tailscale/WireGuard 또는 작은 VPS를 거칩니다.
4. **지문 확인**: 서버의 `ferrite-server fingerprint` 결과가 클라이언트에 표시되는 값과 일치해야 합니다.

`~/.ferrite-server/config.toml`의 유용한 설정: `max_connections`, `max_connections_per_ip`, `max_auth_failures`, `ban_seconds`, `handshake_timeout_secs`, `require_address_validation`, `fsync`, `thumb_cache_mb`, `prepare_on_start`, `signature_cache_mb`(델타 전송용 파일 청크 캐시, 기본 1 GB, 0이면 비활성화), `signature_precompute_mb`(수신한 파일을 미리 청크로 자르기 시작하는 크기, 기본 64 MB), `verify_writes`(수신한 파일을 디스크에서 다시 읽음, 기본 활성화).

**RAM과 SSD를 버퍼로.** 공유가 하드 디스크에 있더라도 서버 폴더(`~/.ferrite-server`)는 SSD에 두세요:

- **RAM**: 수신한 파일은 네트워크 속도로 메모리에 기록되고, 그동안 디스크가 병렬로 따라잡습니다. Linux에서는 다른 파일을 교체하는 큰 파일이 디스크를 기다리지 않고 반영됩니다(그렇지 않으면 ext4는 모든 데이터가 기록될 때까지 기다립니다: 하드 디스크에서 2 GB에 8 s). 이전 버전은 새 버전이 실제로 디스크에 기록될 때까지 옆에 숨겨진 채로 남아 있으며, SSD의 저널이 대기 중인 모든 반영 작업을 기록합니다. 정전 후에도 교체된 각 파일은 검증된 새 버전이거나 이전 버전 중 하나이며, 둘이 섞이는 일은 없습니다. `fsync = true`로 설정하면 서버는 각 파일이 디스크에 기록될 때까지 기다린 후 확인 응답을 보냅니다.
- **SSD**: 큰 파일의 청크 정보(델타 전송용)가 여기에 저장되며, 수신 직후 아직 RAM에 있을 때 계산됩니다. 덕분에 새로운 델타 업로드는 하드 디스크에서 아무것도 읽지 않고, 델타 다운로드는 변경된 부분만 하드 디스크에서 읽습니다.

**불안정한 머신 또는 ECC 메모리가 없는 경우.** Ferrite는 서버가 크래시해도 견디도록 만들어졌습니다:

- **자동 이어받기**: 복사 도중 서버가 재시작되면(크래시, 정전, 업데이트), 클라이언트는 서버가 돌아올 때까지 최대 15분 기다렸다가 같은 지문과 같은 키로 다시 연결하고, 각 파일을 멈춘 지점부터 이어서 전송합니다. 응답 없는 서버는 30 s 이내에 감지됩니다. 앱에서는 다음 동작을 할 때 자동으로 다시 연결됩니다.
- **RAM 오류**: 수신한 모든 파일은 종단 간 검증(BLAKE3)을 거칩니다. Linux에서는 기록 후 디스크에서 다시 읽어 확인합니다(256 KiB부터, 백그라운드에서 낮은 우선순위로). 기록 전에 RAM 비트가 뒤집혔다면 감지되어, 손상된 버전은 `name.ferrite-corrompu`로 따로 보관되고, 이전 버전이 아직 남아 있으면 복원됩니다. 서버 로그에는 오류로 보고됩니다.
- **메모리**: 버퍼는 실제로 사용 가능한 RAM(머신 전체 또는 systemd/Docker 제한)에 맞춰 크기가 정해지고, 썸네일 도구에는 메모리 상한이 있으며, 머신의 여유 메모리가 5% 아래로 떨어지면 백그라운드 작업이 일시 중지됩니다.
- **워치독**: 함께 제공되는 systemd 유닛을 사용하면, 멈춘 서버는 1분 후 재시작되고, 중지된 서버는 항상 다시 시작되며, Ferrite는 RAM의 절반 이상을 차지할 수 없고, 메모리가 부족할 때 커널은 Ferrite를 가장 마지막에 희생시킵니다.

이 중 어떤 것도 중요한 데이터를 보관하는 서버의 ECC 메모리를 대신하지는 못합니다.

서버 관리:

```
ferrite-server invite --user NAME --share photos:ro --ttl 7d --uses 2
ferrite-server invites | revoke-invite ID
ferrite-server user list | add | remove | revoke-key
ferrite-server share list | add | remove
ferrite-server fingerprint
```

### 부팅 시 서버 시작하기

- **macOS**: `deploy/install-macos.sh`는 launchd 에이전트 `fr.ferrite.server`를 설치하고 시작합니다(자동 재시작, 로그는 `~/.ferrite-server/ferrite-server.log`). `deploy/install-macos.sh --uninstall`로 제거합니다. Documents, Photos 또는 외장 드라이브에 있는 공유의 경우, **시스템 설정 → 개인정보 보호 및 보안 → 전체 디스크 접근 권한**에서 `ferrite-server`를 허용하세요.
- **Linux**: `deploy/ferrite-server.service`는 강화된 systemd 유닛(전용 사용자, 읽기 전용 시스템, capability 없음, 시스템 호출 필터링)으로, 항상 재시작, 워치독, 메모리 상한을 갖추고 있습니다. 설명은 파일 맨 위에 있습니다. 공유 폴더를 `ReadWritePaths`에 나열하는 것을 잊지 마세요.

---

## `ferrite` CLI

```bash
ferrite connect "ferrite://nas.local:7744?fp=…&invite=…"   # 첫 연결
ferrite ls ferrite://nas.local/photos/2025
ferrite get ferrite://nas.local/photos/2025 ~/Desktop/
ferrite put ~/Movies/holidays.mov ferrite://nas.local/photos/2025/
ferrite cp ~/big-folder /Volumes/Backup/                    # 로컬 병렬 복사 + APFS 클론
ferrite key                                                 # 이 기기의 공개 키
```

앱과 CLI는 같은 신원과 같은 알려진 서버 목록을 공유합니다(`~/Library/Application Support/Ferrite`; `FERRITE_CLIENT_DIR` 변수로 다른 위치를 사용할 수 있습니다).

---

## Ferrite Photos

서버에 있는 휴가 사진과 동영상을 Instagram 스타일로 둘러보는 iPhone 및 Mac 앱입니다: 여행별 피드, "4년 전 오늘" 스토리, 월별 탐색, 즐겨찾기, 장소 지도. 썸네일은 서버가 생성하고 캐시하며, 원본은 동영상을 보거나 공유할 때만 다운로드됩니다.

모든 내용은 [apps/FerritePhotos/README.md](https://github.com/redorzo/leopard/blob/main/apps/FerritePhotos/README.md)에 설명되어 있습니다(현재는 프랑스어로만 제공).

---

## 테스트

```bash
cargo test -p ferrite-core -p ferrite-net -p ferrite-server -p ferrite-app
```

종단 간 테스트(`crates/ferrite-server/tests/e2e.rs`)는 실제 서버를 띄우고, 특히 다음을 검증합니다: 위장 서버 탐지, 일회용 초대, `..`와 공유 밖으로 나가는 심볼릭 링크 거부, 양방향 병렬 전송, 이어받기, 읽기 전용 공유, 즉시 폐기, 양방향 델타 전송, 빠른 반영, 청크 캐시, 그리고 복사 도중 재시작된 서버(업로드와 다운로드가 정확한 진행률과 함께 자동으로 재개됨). 단위 테스트는 반영 도중 정전이 일어난 뒤 가능한 모든 상태와, 디스크에서 손상된 파일을 따로 보관하는 동작을 재현합니다.

---

## 현재 한계와 다음 계획

- **Finder에 마운트 불가**: Ferrite는 파일 시스템이 아닙니다. 다른 앱은 서버의 파일을 직접 열 수 없습니다(Ferrite가 먼저 캐시에 다운로드합니다). 가능한 다음 단계: File Provider 확장.
- **실시간 감시 없음**: 로컬 폴더는 앱으로 돌아올 때, 각 작업 후, 그리고 ⌘R을 누를 때 새로 고쳐집니다(아직 FSEvents 미지원).
- **서버 간 복사**는 지원하지 않습니다(Mac을 거치세요).
- **Ferrite에서 Finder로 드래그**는 지원하지 않습니다(반대 방향은 됩니다).
- 인터페이스는 당분간 프랑스어만 지원합니다.
- Windows나 Linux용 GUI 클라이언트는 없습니다(CLI와 서버는 Linux에서 실행됩니다).
- ad-hoc 서명만 제공: 다른 Mac에서는 처음에 오른쪽 클릭 → 열기로 앱을 열거나, Developer ID 인증서로 서명하고 공증(notarization)을 받으세요.

## 기여하기

이슈와 풀 리퀘스트를 환영합니다. 변경 사항을 보내기 전에 위의 테스트를 실행해 주시고, 실제 IP 주소, 경로, 이름은 절대 커밋하지 마세요. 예제와 테스트에는 `203.0.113.x`, `2001:db8::`, `alice`를 사용하세요.

이 페이지의 번역은 기준이 되는 영어판보다 늦게 갱신될 수 있습니다.

## 라이선스

[MIT](https://github.com/redorzo/leopard/blob/main/LICENSE).
