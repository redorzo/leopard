<p align="center"><img src="../logo.png" width="128" alt="Leopard"></p>

# Leopard

**Um Finder melhor para macOS, escrito em Rust, feito para copiar rápido pela rede, com seu próprio servidor de arquivos seguro que você pode colocar na Internet com tranquilidade.**

[English](https://github.com/redorzo/leopard) · [Français](https://github.com/redorzo/leopard/blob/main/README.md) · [Español](https://github.com/redorzo/leopard/blob/main/docs/i18n/README.es.md) · [Deutsch](https://github.com/redorzo/leopard/blob/main/docs/i18n/README.de.md) · [Italiano](https://github.com/redorzo/leopard/blob/main/docs/i18n/README.it.md) · **Português** · [Nederlands](https://github.com/redorzo/leopard/blob/main/docs/i18n/README.nl.md) · [Polski](https://github.com/redorzo/leopard/blob/main/docs/i18n/README.pl.md) · [Türkçe](https://github.com/redorzo/leopard/blob/main/docs/i18n/README.tr.md) · [Русский](https://github.com/redorzo/leopard/blob/main/docs/i18n/README.ru.md) · [Українська](https://github.com/redorzo/leopard/blob/main/docs/i18n/README.uk.md) · [العربية](https://github.com/redorzo/leopard/blob/main/docs/i18n/README.ar.md) · [हिन्दी](https://github.com/redorzo/leopard/blob/main/docs/i18n/README.hi.md) · [Bahasa Indonesia](https://github.com/redorzo/leopard/blob/main/docs/i18n/README.id.md) · [Tiếng Việt](https://github.com/redorzo/leopard/blob/main/docs/i18n/README.vi.md) · [简体中文](https://github.com/redorzo/leopard/blob/main/docs/i18n/README.zh-CN.md) · [日本語](https://github.com/redorzo/leopard/blob/main/docs/i18n/README.ja.md) · [한국어](https://github.com/redorzo/leopard/blob/main/docs/i18n/README.ko.md)

> **Nome.** Leopard é o nome do projeto; **Ferrite** é o nome do seu protocolo de transferência. Por enquanto, o app, os binários e os crates Rust ainda levam o nome Ferrite (`Ferrite.app`, `ferrite-server`, `ferrite`, `ferrite-*`), e os comandos abaixo usam esses nomes.

<p align="center"><img src="../screenshot.png" width="900" alt="Leopard"></p>

Quatro componentes compartilham o mesmo motor:

| | O quê | Onde |
|---|---|---|
| **Ferrite.app** | Gerenciador de arquivos de painel duplo para macOS, local e remoto | `crates/ferrite-app` |
| **ferrite-server** | Servidor de arquivos QUIC + TLS 1.3, sem senhas, um substituto do Samba | `crates/ferrite-server` |
| **ferrite** | Ferramenta de linha de comando: `ls`, `get`, `put`, `cp`… | `crates/ferrite-cli` |
| **Ferrite Photos** | App para iPhone e Mac no estilo Instagram para navegar pelas suas lembranças a partir do servidor | `apps/FerritePhotos` |

---

## Início rápido

Requisitos: macOS 12 ou posterior, [Rust](https://rustup.rs) 1.85 ou posterior (edition 2024), ferramentas de linha de comando do Xcode (`xcode-select --install`).

```bash
scripts/bundle-macos.sh
```

Este script compila em modo release (LTO) e gera:

- `dist/Ferrite.app`: o app, com assinatura ad hoc, para arrastar para `/Applications`;
- `dist/ferrite-server`: o servidor;
- `dist/ferrite`: a CLI.

Para iterar mais rápido durante o desenvolvimento: `PROFILE=debug scripts/bundle-macos.sh`, ou `cargo run -p ferrite-app`.

### Um servidor em 3 comandos

Na máquina que guarda os arquivos (Mac, NAS Linux, VPS…):

```bash
ferrite-server init --share photos=/Volumes/Data/Photos --share docs=/srv/docs
```

```bash
ferrite-server invite --user alice --share '*'
```

```bash
ferrite-server run
```

`invite` exibe um link `ferrite://host:7744?fp=…&invite=…` (e um QR code para o iPhone). No Ferrite.app: **Se connecter…** (Conectar) → cole o link. O link traz a impressão digital do servidor, que autentica o servidor desde a primeiríssima conexão, e um convite de uso único que registra a chave do dispositivo. Depois disso não há mais nada a fazer: o dispositivo é reconhecido a cada conexão.

Você também pode abrir o app diretamente em uma pasta ou um servidor, um argumento por painel:

```bash
open -a Ferrite --args ~/Downloads "ferrite://nas.local/photos/2025"
```

---

## O app

O Ferrite se parece com o Finder: barra lateral (Favoritos, Localizações, servidores Ferrite), barra de ferramentas unificada com os botões de semáforo, ícones reais do sistema (pastas especiais, apps, tipos de arquivo), nomes localizados, colunas Nome / Data de Modificação / Tamanho / Tipo, barra de caminho e barra de status, visualização em lista ou em ícones (⌘1 / ⌘2), tema claro ou escuro seguindo o sistema, e a cor de destaque do macOS. A interface está atualmente em francês. O que ele faz a mais:

- **Painel duplo** (pode ser desativado): copiar é F5, mover é F6. Arrastar e soltar entre os painéis, na barra lateral ou a partir do Finder.
- **Local e remoto na mesma interface**: um compartilhamento do servidor é navegado como uma pasta. Copiar do Mac para o servidor, do servidor para o Mac, mover, renomear, apagar, criar pastas.
- **Fila de transferências**: taxa em tempo real, tempo restante, arquivos ignorados, erros detalhados, cancelamento. Arquivos idênticos já presentes no destino são reconhecidos e ignorados.
- **Listagem instantânea**: `getattrlistbulk` (uma única chamada de sistema para centenas de entradas), lista virtualizada (100.000 arquivos não deixam a exibição lenta), ordenação natural ("foto 2" antes de "foto 10").
- **Busca**: o campo de busca da barra de ferramentas filtra enquanto você digita; **Return** busca em todas as subpastas, localmente e no servidor. Digite um caminho (`/…` ou `~/…`) e pressione Return para ir direto até ele.
- **Quick Look** (Espaço), abertura de um arquivo remoto (baixado para o cache e depois aberto), Lixo para os arquivos locais, volumes e discos externos na barra lateral.
- **Conflitos**: "manter ambos" inteligente (arquivos idênticos são ignorados, os outros são renomeados para "nome 2"), substituir ou ignorar. Configurável em **Réglages** (Ajustes), junto com o paralelismo, a compressão e a retomada.

### Atalhos

| Tecla | Ação |
|---|---|
| ↑ ↓, ⇞ ⇟, ↖ ↘ | Mover (⇧ para estender a seleção) |
| Return, ⌘↓ | Abrir |
| ⌘↑, ⌫ | Pasta superior |
| ⌘[ ⌘] | Voltar / avançar |
| Tab | Trocar de painel |
| Espaço | Quick Look |
| ⌘C ⌘X ⌘V, ⌥⌘V | Copiar, recortar, colar, mover para cá |
| F5 / F6 | Copiar / mover para o outro painel |
| F2 | Renomear |
| ⇧⌘N | Nova pasta |
| ⌘⌫ | Mover para o Lixo (apagar em um servidor, com confirmação) |
| ⌘F, ⇧⌘G | Buscar / ir para a pasta |
| ⌘1 / ⌘2 | Visualização em ícones / em lista |
| ⌘R | Atualizar |
| ⇧⌘. | Mostrar arquivos ocultos |
| letras | Ir para o arquivo que começa com elas |

As mesmas ações estão no menu de contexto (clique direito) e no menu "…" da barra de ferramentas.

---

## Arquitetura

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

A interface nunca trava: tudo o que toca o disco ou a rede roda em um runtime tokio separado e volta para a interface por meio de um canal.

---

## Por que é mais rápido que o Finder e o SMB

**Localmente**

- Cópia no mesmo volume APFS: **clonagem** (`clonefile`) em vez de cópia. Instantânea seja qual for o tamanho, e nem um byte a mais no disco.
- Vários arquivos copiados **em paralelo** (8 workers por padrão): um ganho enorme em SSDs e com milhares de arquivos pequenos, onde o Finder copia quase sempre um após o outro.
- As regiões vazias de imagens de disco e de máquinas virtuais continuam sendo **buracos** (sparse files) em vez de serem gravadas.
- Listagem com uma única chamada de sistema em lote (`getattrlistbulk`) em vez de `readdir` seguido de um `stat` por arquivo.

**Pela rede**

- **QUIC** (UDP): cada arquivo trafega em seu próprio stream. Dezenas de arquivos estão em trânsito ao mesmo tempo, o que esconde a latência. Já o SMB encadeia idas e voltas de requisição/resposta: com ping de 30 ms ele despenca com muitos arquivos pequenos.
- Controle de congestionamento **BBR** e janelas grandes: vazão máxima mesmo em Wi-Fi, 4G ou longas distâncias, sem despencar no primeiro pacote perdido.
- Envios UDP em lote no macOS (`sendmsg_x`/`recvmsg_x`) para o servidor e a CLI.
- Compressão **zstd adaptativa**: ligada para o que comprime (texto, logs, código), desligada automaticamente para fotos, vídeos e arquivos compactados.
- **Transferência delta**: quando uma versão do arquivo já existe do outro lado (máquina virtual, banco de dados, catálogo de fotos, arquivo compactado editado…), só as partes alteradas trafegam. Os dois lados cortam o arquivo pelo conteúdo (FastCDC), então uma inserção no início não desloca tudo. Automática a partir de 4 MiB, em uploads e downloads, inclusive quando a versão antiga é mantida ao lado da nova.
- **RAM e SSD como buffers** no servidor: até 512 MB recebidos antecipadamente quando o disco está ocupado, arquivos grandes substituídos publicados sem esperar o disco, e um cache dos cortes de arquivos em um SSD (veja "Colocar o servidor na Internet"). Em um NAS com HDs, um download delta de 4,3 GB lê apenas os 0,4 GB que mudaram.
- **Retomada** de transferências interrompidas e verificação de integridade **BLAKE3** de cada arquivo completo.
- Gravação em um arquivo parcial oculto, publicado com uma renomeação atômica: nunca um arquivo copiado pela metade que pareça um arquivo de verdade.

Todas as cópias são exatas bit a bit: nunca há modo com perdas.

---

## Segurança: por que ele pode ir para a Internet (e o Samba não)

| | Samba / SMB | Ferrite |
|---|---|---|
| Exposição | TCP 445 (+137-139), que **nunca** devem ser abertas para a Internet | Uma única porta **UDP 7744**, projetada para ser pública |
| Criptografia | Opcional, dependendo da versão e da configuração | **TLS 1.3 obrigatório**, troca de chaves híbrida pós-quântica (X25519 + ML-KEM-768) |
| Identidade do servidor | Raramente verificada | Certificado **fixado pela impressão digital**, fornecido no link de convite. Alerta bloqueante se mudar |
| Autenticação | Senha (NTLM: ataques offline, relay) | **Sem senha**: uma chave Ed25519 por dispositivo, assinatura vinculada ao canal TLS (um man-in-the-middle não consegue reutilizá-la) |
| Adicionar um dispositivo | Criar uma conta, enviar uma senha | **Convite** de uso único, com validade, armazenado como hash |
| Força bruta | Nada por padrão (é preciso adicionar o fail2ban) | Banimento automático por IP (por /64 em IPv6), limites de conexões e de handshakes por prefixo, validação de endereço QUIC contra spoofing e amplificação |
| Confinamento | Links simbólicos e "wide links" conforme a configuração | Cada compartilhamento é uma **sandbox** (`cap-std`): `..`, caminhos absolutos e links que saem do compartilhamento são recusados |
| Revogação | Trocar a senha | **Instantânea**, sessões abertas incluídas (`ferrite-server user revoke-key`) |
| Permissões | Por compartilhamento / ACL | Por usuário e por compartilhamento, somente leitura ou leitura e gravação |
| Código | C, longo histórico de vulnerabilidades críticas | Rust, protocolo e criptografia em Rust (rustls, aws-lc-rs) |

Tudo é registrado: conexões, recusas, banimentos, operações de escrita.

Se um dispositivo desconhecido se conectar sem convite, o app mostra a chave pública dele para que ela possa ser enviada ao administrador, que o autoriza com `ferrite-server user add`.

---

## Colocar o servidor na Internet

1. **Porta**: redirecione a **porta UDP 7744** do seu roteador para o servidor (com IPv6, basta abrir o firewall para essa porta). Nenhuma porta TCP precisa ser aberta.
2. **Nome público**: `ferrite-server init --public-host files.example.com`, ou `public_host = "…"` em `config.toml`, para que os links de convite contenham o endereço certo. Um nome de DNS dinâmico é suficiente.
3. **Atrás de CGNAT** (comum em 4G e com alguns provedores de fibra): passe pelo Tailscale/WireGuard ou por uma VPS pequena.
4. **Confira a impressão digital**: `ferrite-server fingerprint` no servidor deve corresponder ao que o cliente mostra.

Configurações úteis em `~/.ferrite-server/config.toml`: `max_connections`, `max_connections_per_ip`, `max_auth_failures`, `ban_seconds`, `handshake_timeout_secs`, `require_address_validation`, `fsync`, `thumb_cache_mb`, `prepare_on_start`, `signature_cache_mb` (cache dos cortes de arquivos para a transferência delta, 1 GB por padrão, 0 para desativar), `signature_precompute_mb` (tamanho a partir do qual um arquivo recebido é cortado antecipadamente, 64 MB por padrão), `verify_writes` (relê do disco os arquivos recebidos, ativado por padrão).

**RAM e SSD como buffers.** Coloque a pasta do servidor (`~/.ferrite-server`) em um SSD, mesmo que os compartilhamentos fiquem em HDs:

- **RAM**: um arquivo recebido é gravado na memória na velocidade da rede enquanto o disco recupera o atraso em paralelo. No Linux, um arquivo grande que substitui outro é publicado sem esperar o disco (caso contrário, o ext4 esperaria até que tudo estivesse gravado: 8 s para 2 GB em um HD). A versão antiga fica oculta ao lado até que a nova esteja realmente no disco, e um journal no SSD registra cada publicação pendente. Após uma queda de energia, cada arquivo substituído é ou a nova versão verificada ou a anterior, nunca uma mistura. Com `fsync = true`, o servidor passa a esperar que cada arquivo esteja no disco antes de confirmar.
- **SSD**: os cortes dos arquivos grandes (transferência delta) ficam guardados ali, calculados logo após o recebimento, enquanto ainda estão na RAM. Assim, um novo upload delta não lê nada do HD, e um download delta lê dele apenas as partes alteradas.

**Máquina instável ou sem memória ECC.** O Ferrite foi feito para sobreviver a um servidor que trava:

- **Retomada automática**: se o servidor reiniciar no meio de uma cópia (travamento, queda de energia, atualização), o cliente espera até 15 minutos que ele volte, reconecta com a mesma impressão digital e a mesma chave e depois retoma cada arquivo de onde parou. Um servidor que fica em silêncio é detectado em até 30 s. No app, a próxima ação reconecta sozinha.
- **Erros de RAM**: cada arquivo recebido é verificado de ponta a ponta (BLAKE3). No Linux, ele também é relido do disco depois de gravado (a partir de 256 KiB, em segundo plano e com baixa prioridade): um bit de RAM que se inverteu antes da gravação é detectado, a versão danificada é separada como `name.ferrite-corrompu` e a versão antiga é restaurada quando ainda existe. O log do servidor registra isso como erro.
- **Memória**: os buffers são dimensionados conforme a RAM realmente disponível (da máquina, ou limite do systemd/Docker), as ferramentas de miniaturas têm um teto de memória e as tarefas em segundo plano pausam quando a máquina fica abaixo de 5% de memória livre.
- **Watchdog**: com a unit systemd fornecida, um servidor congelado é reiniciado após um minuto, um servidor parado é sempre reiniciado, o Ferrite não pode ocupar mais da metade da RAM e o kernel o sacrifica por último quando a memória acaba.

Nada disso substitui memória ECC em um servidor que guarda dados importantes.

Gerenciar o servidor:

```
ferrite-server invite --user NAME --share photos:ro --ttl 7d --uses 2
ferrite-server invites | revoke-invite ID
ferrite-server user list | add | remove | revoke-key
ferrite-server share list | add | remove
ferrite-server fingerprint
```

### Iniciar o servidor no boot

- **macOS**: `deploy/install-macos.sh` instala e inicia um agente launchd `fr.ferrite.server` (reinício automático, log em `~/.ferrite-server/ferrite-server.log`). `deploy/install-macos.sh --uninstall` o remove. Para compartilhamentos em Documentos, Fotos ou em um disco externo, autorize o `ferrite-server` em **Ajustes do Sistema → Privacidade e Segurança → Acesso Total ao Disco**.
- **Linux**: `deploy/ferrite-server.service`, uma unit systemd reforçada (usuário dedicado, sistema somente leitura, sem capabilities, filtragem de chamadas de sistema) com reinício sistemático, watchdog e teto de memória. As instruções estão no topo do arquivo. Lembre-se de listar as pastas compartilhadas em `ReadWritePaths`.

---

## A CLI `ferrite`

```bash
ferrite connect "ferrite://nas.local:7744?fp=…&invite=…"   # primeira conexão
ferrite ls ferrite://nas.local/photos/2025
ferrite get ferrite://nas.local/photos/2025 ~/Desktop/
ferrite put ~/Movies/holidays.mov ferrite://nas.local/photos/2025/
ferrite cp ~/big-folder /Volumes/Backup/                    # cópia local em paralelo + clonagem APFS
ferrite key                                                 # chave pública deste dispositivo
```

O app e a CLI compartilham a mesma identidade e os mesmos servidores conhecidos (`~/Library/Application Support/Ferrite`; a variável `FERRITE_CLIENT_DIR` permite usar outra pasta).

---

## Ferrite Photos

O app para iPhone e Mac para navegar pelas fotos e vídeos das suas férias a partir do servidor, no estilo Instagram: um feed por viagem, stories "há 4 anos, neste dia", navegação por mês, favoritos, um mapa dos lugares. As miniaturas são geradas e guardadas em cache pelo servidor; o original só é baixado para um vídeo ou um compartilhamento.

Tudo é explicado (por enquanto em francês) em [apps/FerritePhotos/README.md](https://github.com/redorzo/leopard/blob/main/apps/FerritePhotos/README.md).

---

## Testes

```bash
cargo test -p ferrite-core -p ferrite-net -p ferrite-server -p ferrite-app
```

Os testes end-to-end (`crates/ferrite-server/tests/e2e.rs`) iniciam um servidor real e verificam, entre outras coisas: a detecção de um servidor falsificado, os convites de uso único, a recusa de `..` e dos links simbólicos que saem de um compartilhamento, as transferências paralelas nos dois sentidos, a retomada, os compartilhamentos somente leitura, a revogação instantânea, a transferência delta nos dois sentidos, a publicação rápida, o cache de cortes e um servidor reiniciado no meio de uma cópia (upload e download retomam sozinhos, com progresso exato). Os testes unitários reproduzem todos os estados possíveis após uma queda de energia durante uma publicação, e a separação de um arquivo danificado no disco.

---

## Limites atuais e próximos passos

- **Sem montagem no Finder**: o Ferrite não é um sistema de arquivos. Outros apps não conseguem abrir diretamente um arquivo do servidor (o Ferrite primeiro o baixa para o cache). Um possível próximo passo: uma extensão File Provider.
- **Sem monitoramento em tempo real**: uma pasta local é atualizada quando você volta ao app, após cada operação e com ⌘R (ainda sem FSEvents).
- **Cópia de servidor para servidor** não é suportada (passe pelo Mac).
- **Arrastar do Ferrite para o Finder** não é suportado (o contrário funciona).
- Por enquanto a interface está só em francês.
- Sem cliente gráfico para Windows ou Linux (a CLI e o servidor rodam no Linux).
- Apenas assinatura ad hoc: em outro Mac, abra o app na primeira vez com clique direito → Abrir, ou assine-o com um certificado Developer ID e faça a notarização.

## Contribuindo

Issues e pull requests são bem-vindos. Rode os testes acima antes de enviar uma alteração, e nunca faça commit de endereços IP, caminhos ou nomes reais: use `203.0.113.x`, `2001:db8::` e `alice` em exemplos e testes.

As traduções desta página podem estar atrasadas em relação à versão em inglês, que é a referência.

## Licença

[MIT](https://github.com/redorzo/leopard/blob/main/LICENSE).
