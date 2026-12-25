#!/usr/bin/env bash
# Installe Ferrite Server comme service launchd de l'utilisateur courant.
#
#   deploy/install-macos.sh [chemin/vers/ferrite-server]
#
# Le serveur doit avoir été initialisé avant (ferrite-server init --share …).
# Désinstallation : deploy/install-macos.sh --uninstall
set -euo pipefail

LABEL="fr.ferrite.server"
PLIST="$HOME/Library/LaunchAgents/$LABEL.plist"
DOMAIN="gui/$(id -u)"
HERE="$(cd "$(dirname "$0")" && pwd)"

if [ "${1:-}" = "--uninstall" ]; then
  launchctl bootout "$DOMAIN/$LABEL" 2>/dev/null || true
  rm -f "$PLIST"
  echo "✔ Service $LABEL retiré (les données et la configuration sont conservées)."
  exit 0
fi

BIN="${1:-}"
if [ -z "$BIN" ]; then
  for c in "$HERE/../dist/ferrite-server" "$HERE/../target/release/ferrite-server" "$(command -v ferrite-server 2>/dev/null || true)"; do
    if [ -n "$c" ] && [ -x "$c" ]; then BIN="$c"; break; fi
  done
fi
[ -n "$BIN" ] && [ -x "$BIN" ] || { echo "ferrite-server introuvable : passez son chemin en argument." >&2; exit 1; }
BIN="$(cd "$(dirname "$BIN")" && pwd)/$(basename "$BIN")"

DIR="${FERRITE_DIR:-$HOME/.ferrite-server}"
[ -f "$DIR/config.toml" ] || { echo "Aucune configuration dans $DIR : lancez d'abord « $BIN init --share NOM=CHEMIN »." >&2; exit 1; }

# Les chemins sont insérés dans un XML : on refuse les caractères à échapper.
case "$BIN$DIR" in *[\&\<\>\|]*) echo "Chemin contenant & < > ou | : éditez le plist à la main." >&2; exit 1;; esac

mkdir -p "$(dirname "$PLIST")"
sed -e "s|__BIN__|$BIN|g" -e "s|__DIR__|$DIR|g" "$HERE/fr.ferrite.server.plist" > "$PLIST.tmp"
plutil -lint "$PLIST.tmp" >/dev/null
mv "$PLIST.tmp" "$PLIST"

launchctl bootout "$DOMAIN/$LABEL" 2>/dev/null || true
launchctl bootstrap "$DOMAIN" "$PLIST"
launchctl enable "$DOMAIN/$LABEL"

echo "✔ Ferrite Server installé et démarré ($LABEL)"
echo "  binaire : $BIN"
echo "  données : $DIR"
echo "  journal : $DIR/ferrite-server.log"
echo "  état    : launchctl print $DOMAIN/$LABEL | grep state"
echo
echo "Pensez à autoriser ferrite-server dans Réglages Système → Confidentialité"
echo "et sécurité → Accès complet au disque si vos partages sont dans Documents,"
echo "Bureau, Photos ou sur un disque externe."
