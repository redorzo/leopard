<p align="center"><img src="../logo.png" width="128" alt="Leopard"></p>

# Leopard

**Un Finder mejor para macOS, escrito en Rust, pensado para copiar rápido por la red, con su propio servidor de archivos seguro que se puede exponer a Internet sin riesgo.**

[English](https://github.com/redorzo/leopard) · [Français](https://github.com/redorzo/leopard/blob/main/README.md) · **Español** · [Deutsch](https://github.com/redorzo/leopard/blob/main/docs/i18n/README.de.md) · [Italiano](https://github.com/redorzo/leopard/blob/main/docs/i18n/README.it.md) · [Português](https://github.com/redorzo/leopard/blob/main/docs/i18n/README.pt-BR.md) · [Nederlands](https://github.com/redorzo/leopard/blob/main/docs/i18n/README.nl.md) · [Polski](https://github.com/redorzo/leopard/blob/main/docs/i18n/README.pl.md) · [Türkçe](https://github.com/redorzo/leopard/blob/main/docs/i18n/README.tr.md) · [Русский](https://github.com/redorzo/leopard/blob/main/docs/i18n/README.ru.md) · [Українська](https://github.com/redorzo/leopard/blob/main/docs/i18n/README.uk.md) · [العربية](https://github.com/redorzo/leopard/blob/main/docs/i18n/README.ar.md) · [हिन्दी](https://github.com/redorzo/leopard/blob/main/docs/i18n/README.hi.md) · [Bahasa Indonesia](https://github.com/redorzo/leopard/blob/main/docs/i18n/README.id.md) · [Tiếng Việt](https://github.com/redorzo/leopard/blob/main/docs/i18n/README.vi.md) · [简体中文](https://github.com/redorzo/leopard/blob/main/docs/i18n/README.zh-CN.md) · [日本語](https://github.com/redorzo/leopard/blob/main/docs/i18n/README.ja.md) · [한국어](https://github.com/redorzo/leopard/blob/main/docs/i18n/README.ko.md)

> **Nombre.** Leopard es el nombre del proyecto; **Ferrite** es el nombre de su protocolo de transferencia. Por ahora, la app, los binarios y los crates de Rust siguen llevando el nombre Ferrite (`Ferrite.app`, `ferrite-server`, `ferrite`, `ferrite-*`), y los comandos de abajo usan esos nombres.

<p align="center"><img src="../screenshot.png" width="900" alt="Leopard"></p>

Cuatro piezas comparten el mismo motor:

| | Qué | Dónde |
|---|---|---|
| **Ferrite.app** | Gestor de archivos de doble panel para macOS, local y remoto | `crates/ferrite-app` |
| **ferrite-server** | Servidor de archivos QUIC + TLS 1.3, sin contraseñas, un sustituto de Samba | `crates/ferrite-server` |
| **ferrite** | Herramienta de línea de comandos: `ls`, `get`, `put`, `cp`… | `crates/ferrite-cli` |
| **Ferrite Photos** | App para iPhone y Mac al estilo Instagram para recorrer tus recuerdos desde el servidor | `apps/FerritePhotos` |

---

## Inicio rápido

Requisitos: macOS 12 o posterior, [Rust](https://rustup.rs) 1.85 o posterior (edition 2024), herramientas de línea de comandos de Xcode (`xcode-select --install`).

```bash
scripts/bundle-macos.sh
```

Este script compila en modo release (LTO) y genera:

- `dist/Ferrite.app`: la app, con firma ad hoc, para arrastrar a `/Applications`;
- `dist/ferrite-server`: el servidor;
- `dist/ferrite`: la CLI.

Para iterar más rápido durante el desarrollo: `PROFILE=debug scripts/bundle-macos.sh`, o `cargo run -p ferrite-app`.

### Un servidor en 3 comandos

En la máquina que tiene los archivos (Mac, NAS Linux, VPS…):

```bash
ferrite-server init --share photos=/Volumes/Data/Photos --share docs=/srv/docs
```

```bash
ferrite-server invite --user alice --share '*'
```

```bash
ferrite-server run
```

`invite` muestra un enlace `ferrite://host:7744?fp=…&invite=…` (y un código QR para el iPhone). En Ferrite.app: **Se connecter…** (Conectar) → pega el enlace. El enlace lleva la huella digital del servidor, que autentica al servidor desde la primera conexión, y una invitación de un solo uso que registra la clave del dispositivo. Después no hay nada más que hacer: el dispositivo se reconoce en cada conexión.

También puedes abrir la app directamente en una carpeta o un servidor, un argumento por panel:

```bash
open -a Ferrite --args ~/Downloads "ferrite://nas.local/photos/2025"
```

---

## La app

Ferrite se parece al Finder: barra lateral (Favoritos, Ubicaciones, servidores Ferrite), barra de herramientas unificada con los botones de semáforo, iconos reales del sistema (carpetas especiales, apps, tipos de archivo), nombres localizados, columnas Nombre / Fecha de modificación / Tamaño / Clase, barra de ruta y barra de estado, vista de lista o de iconos (⌘1 / ⌘2), tema claro u oscuro según el sistema, y el color de acento de macOS. Por ahora la interfaz está en francés. Lo que añade:

- **Doble panel** (desactivable): copiar es F5, mover es F6. Arrastrar y soltar entre paneles, sobre la barra lateral o desde el Finder.
- **Local y remoto en la misma interfaz**: un recurso compartido del servidor se recorre como una carpeta. Copiar del Mac al servidor, del servidor al Mac, mover, renombrar, eliminar, crear carpetas.
- **Cola de transferencias**: velocidad en directo, tiempo restante, archivos omitidos, errores detallados, cancelación. Los archivos idénticos ya presentes en el destino se reconocen y se omiten.
- **Listado instantáneo**: `getattrlistbulk` (una sola llamada al sistema para cientos de entradas), lista virtualizada (100.000 archivos no ralentizan la visualización), orden natural ("foto 2" antes que "foto 10").
- **Búsqueda**: el campo de búsqueda de la barra de herramientas filtra mientras escribes; **Return** busca en todas las subcarpetas, en local y en el servidor. Escribe una ruta (`/…` o `~/…`) y pulsa Return para ir directamente allí.
- **Quick Look** (Espacio), apertura de un archivo remoto (se descarga a la caché y luego se abre), Papelera para los archivos locales, volúmenes y discos externos en la barra lateral.
- **Conflictos**: "mantener ambos" inteligente (los archivos idénticos se omiten, los demás se renombran "nombre 2"), reemplazar u omitir. Configurable en **Réglages** (Ajustes), junto con el paralelismo, la compresión y la reanudación.

### Atajos

| Tecla | Acción |
|---|---|
| ↑ ↓, ⇞ ⇟, ↖ ↘ | Moverse (⇧ para ampliar la selección) |
| Return, ⌘↓ | Abrir |
| ⌘↑, ⌫ | Carpeta superior |
| ⌘[ ⌘] | Atrás / adelante |
| Tab | Cambiar de panel |
| Espacio | Quick Look |
| ⌘C ⌘X ⌘V, ⌥⌘V | Copiar, cortar, pegar, mover aquí |
| F5 / F6 | Copiar / mover al otro panel |
| F2 | Renombrar |
| ⇧⌘N | Nueva carpeta |
| ⌘⌫ | Trasladar a la Papelera (eliminar en un servidor, con confirmación) |
| ⌘F, ⇧⌘G | Buscar / ir a la carpeta |
| ⌘1 / ⌘2 | Vista de iconos / vista de lista |
| ⌘R | Actualizar |
| ⇧⌘. | Mostrar archivos ocultos |
| letras | Saltar al archivo que empieza por ellas |

Las mismas acciones están en el menú contextual (clic derecho) y en el menú "…" de la barra de herramientas.

---

## Arquitectura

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

La interfaz nunca se bloquea: todo lo que toca el disco o la red se ejecuta en un runtime de tokio aparte y vuelve a la interfaz a través de un canal.

---

## Por qué es más rápido que el Finder y SMB

**En local**

- Copia en el mismo volumen APFS: **clonado** (`clonefile`) en lugar de copia. Instantáneo sea cual sea el tamaño, y ni un byte más en disco.
- Varios archivos copiados **en paralelo** (8 workers por defecto): una ganancia enorme en SSD y con miles de archivos pequeños, donde el Finder copia casi siempre uno tras otro.
- Las regiones vacías de las imágenes de disco y las máquinas virtuales siguen siendo **huecos** (sparse files) en lugar de escribirse.
- Listado con una sola llamada al sistema por lotes (`getattrlistbulk`) en lugar de `readdir` seguido de un `stat` por archivo.

**Por la red**

- **QUIC** (UDP): cada archivo viaja por su propio stream. Decenas de archivos están en vuelo a la vez, lo que oculta la latencia. SMB, en cambio, encadena idas y vueltas de petición/respuesta: con un ping de 30 ms se hunde con muchos archivos pequeños.
- Control de congestión **BBR** y ventanas grandes: rendimiento máximo incluso en Wi-Fi, 4G o a larga distancia, sin hundirse al primer paquete perdido.
- Envíos UDP por lotes en macOS (`sendmsg_x`/`recvmsg_x`) para el servidor y la CLI.
- Compresión **zstd adaptativa**: activada para lo que se comprime (texto, logs, código), desactivada automáticamente para fotos, vídeos y archivos comprimidos.
- **Transferencia delta**: cuando ya existe una versión del archivo en el otro lado (máquina virtual, base de datos, catálogo de fotos, archivo comprimido editado…), solo viajan sus partes modificadas. Ambos lados cortan el archivo según su contenido (FastCDC), así que una inserción al principio no lo desplaza todo. Automática a partir de 4 MiB, en subidas y descargas, incluso cuando la versión antigua se conserva junto a la nueva.
- **RAM y SSD como búferes** en el servidor: hasta 512 MB recibidos por adelantado cuando el disco está ocupado, archivos grandes reemplazados publicados sin esperar al disco, y una caché de cortes de archivos en un SSD (ver "Poner el servidor en Internet"). En un NAS con discos duros, una descarga delta de 4,3 GB lee solo los 0,4 GB que han cambiado.
- **Reanudación** de las transferencias interrumpidas y verificación de integridad **BLAKE3** de cada archivo completo.
- Escritura en un archivo parcial oculto, publicado con un renombrado atómico: nunca un archivo a medio copiar que parezca uno de verdad.

Todas las copias son exactas bit a bit: sin modo con pérdida, nunca.

---

## Seguridad: por qué puede ir en Internet (y Samba no)

| | Samba / SMB | Ferrite |
|---|---|---|
| Exposición | TCP 445 (+137-139), que **nunca** deben abrirse a Internet | Un único puerto **UDP 7744**, diseñado para ser público |
| Cifrado | Opcional, según la versión y la configuración | **TLS 1.3 obligatorio**, intercambio de claves híbrido poscuántico (X25519 + ML-KEM-768) |
| Identidad del servidor | Rara vez se comprueba | Certificado **fijado por huella digital**, incluido en el enlace de invitación. Alerta bloqueante si cambia |
| Autenticación | Contraseña (NTLM: ataques sin conexión, relay) | **Sin contraseña**: una clave Ed25519 por dispositivo, firma vinculada al canal TLS (un atacante intermedio no puede reutilizarla) |
| Añadir un dispositivo | Crear una cuenta, enviar una contraseña | **Invitación** de un solo uso, con caducidad, almacenada como hash |
| Fuerza bruta | Nada por defecto (hay que añadir fail2ban) | Bloqueo automático por IP (por /64 en IPv6), límites de conexiones y de handshakes por prefijo, validación de dirección QUIC contra la suplantación (spoofing) y la amplificación |
| Aislamiento | Enlaces simbólicos y "wide links" según la configuración | Cada recurso compartido es un **sandbox** (`cap-std`): se rechazan `..`, las rutas absolutas y los enlaces que salen del recurso compartido |
| Revocación | Cambiar la contraseña | **Instantánea**, sesiones abiertas incluidas (`ferrite-server user revoke-key`) |
| Permisos | Por recurso compartido / ACL | Por usuario y por recurso compartido, solo lectura o lectura y escritura |
| Código | C, largo historial de vulnerabilidades críticas | Rust, protocolo y criptografía en Rust (rustls, aws-lc-rs) |

Todo queda registrado: conexiones, rechazos, bloqueos, operaciones de escritura.

Si un dispositivo desconocido se conecta sin invitación, la app muestra su clave pública para poder enviársela al administrador, que lo autoriza con `ferrite-server user add`.

---

## Poner el servidor en Internet

1. **Puerto**: redirige el **puerto UDP 7744** de tu router al servidor (con IPv6, basta con abrir el cortafuegos para ese puerto). No hace falta abrir ningún puerto TCP.
2. **Nombre público**: `ferrite-server init --public-host files.example.com`, o `public_host = "…"` en `config.toml`, para que los enlaces de invitación contengan la dirección correcta. Basta con un nombre de DNS dinámico.
3. **Detrás de CGNAT** (habitual en 4G y con algunos proveedores de fibra): pasa por Tailscale/WireGuard o por un VPS pequeño.
4. **Comprueba la huella digital**: `ferrite-server fingerprint` en el servidor debe coincidir con lo que muestra el cliente.

Ajustes útiles en `~/.ferrite-server/config.toml`: `max_connections`, `max_connections_per_ip`, `max_auth_failures`, `ban_seconds`, `handshake_timeout_secs`, `require_address_validation`, `fsync`, `thumb_cache_mb`, `prepare_on_start`, `signature_cache_mb` (caché de cortes de archivos para la transferencia delta, 1 GB por defecto, 0 para desactivarla), `signature_precompute_mb` (tamaño a partir del cual un archivo recibido se corta por adelantado, 64 MB por defecto), `verify_writes` (vuelve a leer desde el disco los archivos recibidos, activado por defecto).

**RAM y SSD como búferes.** Pon la carpeta del servidor (`~/.ferrite-server`) en un SSD, aunque los recursos compartidos estén en discos duros:

- **RAM**: un archivo recibido se escribe en memoria a la velocidad de la red mientras el disco se pone al día en paralelo. En Linux, un archivo grande que reemplaza a otro se publica sin esperar al disco (de lo contrario, ext4 esperaría a que todo estuviera escrito: 8 s para 2 GB en un disco duro). La versión antigua permanece oculta a su lado hasta que la nueva está realmente en disco, y un journal en el SSD registra cada publicación pendiente. Tras un corte de luz, cada archivo reemplazado es o bien la nueva versión verificada o bien la anterior, nunca una mezcla. Con `fsync = true`, el servidor espera en cambio a que cada archivo esté en disco antes de confirmar.
- **SSD**: allí se guardan los cortes de los archivos grandes (transferencia delta), calculados justo después de recibirlos, mientras siguen en RAM. Así, una nueva subida delta no lee nada del disco duro, y una descarga delta solo lee de él las partes modificadas.

**Máquina inestable o sin memoria ECC.** Ferrite está hecho para sobrevivir a un servidor que se cuelga:

- **Reanudación automática**: si el servidor se reinicia en mitad de una copia (cuelgue, corte de luz, actualización), el cliente espera hasta 15 minutos a que vuelva, se reconecta con la misma huella digital y la misma clave, y luego reanuda cada archivo donde se quedó. Un servidor que deja de responder se detecta en 30 s. En la app, la siguiente acción vuelve a conectar sola.
- **Errores de RAM**: cada archivo recibido se verifica de extremo a extremo (BLAKE3). En Linux, además, se vuelve a leer desde el disco una vez escrito (a partir de 256 KiB, en segundo plano y con baja prioridad): se detecta un bit de RAM que haya cambiado antes de la escritura, la versión dañada se aparta como `name.ferrite-corrompu` y se restaura la versión antigua si todavía existe. El log del servidor lo notifica como error.
- **Memoria**: los búferes se dimensionan según la RAM realmente disponible (de la máquina, o el límite de systemd/Docker), las herramientas de miniaturas tienen un tope de memoria y las tareas en segundo plano se pausan cuando la máquina baja del 5 % de memoria libre.
- **Watchdog**: con la unidad systemd incluida, un servidor congelado se reinicia al cabo de un minuto, un servidor detenido siempre se reinicia, Ferrite no puede ocupar más de la mitad de la RAM y el kernel lo sacrifica en último lugar cuando se agota la memoria.

Nada de esto sustituye a la memoria ECC en un servidor que guarda datos importantes.

Gestión del servidor:

```
ferrite-server invite --user NAME --share photos:ro --ttl 7d --uses 2
ferrite-server invites | revoke-invite ID
ferrite-server user list | add | remove | revoke-key
ferrite-server share list | add | remove
ferrite-server fingerprint
```

### Arrancar el servidor al inicio

- **macOS**: `deploy/install-macos.sh` instala y arranca un agente launchd `fr.ferrite.server` (reinicio automático, log en `~/.ferrite-server/ferrite-server.log`). `deploy/install-macos.sh --uninstall` lo elimina. Para recursos compartidos en Documentos, Fotos o en un disco externo, autoriza `ferrite-server` en **Ajustes del Sistema → Privacidad y seguridad → Acceso total al disco**.
- **Linux**: `deploy/ferrite-server.service`, una unidad systemd reforzada (usuario dedicado, sistema de solo lectura, sin capabilities, filtrado de llamadas al sistema) con reinicio sistemático, watchdog y tope de memoria. Las instrucciones están al principio del archivo. No olvides listar las carpetas compartidas en `ReadWritePaths`.

---

## La CLI `ferrite`

```bash
ferrite connect "ferrite://nas.local:7744?fp=…&invite=…"   # primera conexión
ferrite ls ferrite://nas.local/photos/2025
ferrite get ferrite://nas.local/photos/2025 ~/Desktop/
ferrite put ~/Movies/holidays.mov ferrite://nas.local/photos/2025/
ferrite cp ~/big-folder /Volumes/Backup/                    # copia local en paralelo + clonado APFS
ferrite key                                                 # clave pública de este dispositivo
```

La app y la CLI comparten la misma identidad y los mismos servidores conocidos (`~/Library/Application Support/Ferrite`; la variable `FERRITE_CLIENT_DIR` permite usar otra carpeta).

---

## Ferrite Photos

La app para iPhone y Mac para recorrer desde el servidor las fotos y los vídeos de tus vacaciones, al estilo Instagram: un feed por viaje, historias "hace 4 años, tal día como hoy", navegación por meses, favoritos, un mapa de lugares. El servidor genera las miniaturas y las guarda en caché; el original solo se descarga para un vídeo o para compartirlo.

Todo está explicado (por ahora en francés) en [apps/FerritePhotos/README.md](https://github.com/redorzo/leopard/blob/main/apps/FerritePhotos/README.md).

---

## Pruebas

```bash
cargo test -p ferrite-core -p ferrite-net -p ferrite-server -p ferrite-app
```

Las pruebas end-to-end (`crates/ferrite-server/tests/e2e.rs`) arrancan un servidor real y comprueban, entre otras cosas: la detección de un servidor suplantado, las invitaciones de un solo uso, el rechazo de `..` y de los enlaces simbólicos que salen de un recurso compartido, las transferencias en paralelo en ambos sentidos, la reanudación, los recursos compartidos de solo lectura, la revocación instantánea, la transferencia delta en ambos sentidos, la publicación rápida, la caché de cortes y un servidor reiniciado en mitad de una copia (la subida y la descarga se reanudan solas, con un progreso exacto). Las pruebas unitarias reproducen todos los estados posibles tras un corte de luz durante una publicación, así como el apartado de un archivo dañado en disco.

---

## Límites actuales y próximos pasos

- **Sin montaje en el Finder**: Ferrite no es un sistema de archivos. Las demás apps no pueden abrir directamente un archivo del servidor (Ferrite primero lo descarga a su caché). Un posible siguiente paso: una extensión File Provider.
- **Sin vigilancia en directo**: una carpeta local se actualiza al volver a la app, tras cada operación y con ⌘R (todavía sin FSEvents).
- **La copia de servidor a servidor** no está soportada (hay que pasar por el Mac).
- **Arrastrar de Ferrite al Finder** no está soportado (en el otro sentido funciona).
- Por ahora la interfaz solo está en francés.
- Sin cliente gráfico para Windows ni Linux (la CLI y el servidor funcionan en Linux).
- Solo firma ad hoc: en otro Mac, abre la app la primera vez con clic derecho → Abrir, o fírmala con un certificado Developer ID y notarízala.

## Contribuir

Las issues y las pull requests son bienvenidas. Ejecuta las pruebas anteriores antes de enviar un cambio, y nunca hagas commit de direcciones IP, rutas ni nombres reales: usa `203.0.113.x`, `2001:db8::` y `alice` en los ejemplos y las pruebas.

Las traducciones de esta página pueden ir por detrás de la versión en inglés, que es la de referencia.

## Licencia

[MIT](https://github.com/redorzo/leopard/blob/main/LICENSE).
