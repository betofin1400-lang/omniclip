#!/usr/bin/env bash
# OmniClip uninstaller.
# Quita binarios + servicio systemd user. Preserva datos (~/.local/share/omniclip)
# y configuración (~/.config/omniclip) salvo que pases --purge.

set -euo pipefail

INSTALL_DIR="${OMNICLIP_INSTALL_DIR:-$HOME/.local/bin}"
CONFIG_DIR="${XDG_CONFIG_HOME:-$HOME/.config}/omniclip"
DATA_DIR="${XDG_DATA_HOME:-$HOME/.local/share}/omniclip"
SERVICE_FILE="$HOME/.config/systemd/user/omniclip-daemon.service"

PURGE=0
[ "${1:-}" = "--purge" ] && PURGE=1

c_blue="\033[0;34m"; c_green="\033[0;32m"; c_yellow="\033[1;33m"; c_reset="\033[0m"
msg()  { printf "${c_blue}==>${c_reset} %s\n" "$*"; }
ok()   { printf "${c_green} ✓${c_reset} %s\n" "$*"; }
warn() { printf "${c_yellow} !${c_reset} %s\n" "$*"; }

msg "Deteniendo procesos…"
pkill -f omniclip-daemon 2>/dev/null || true
pkill -f omniclip-popup 2>/dev/null || true

if command -v systemctl >/dev/null 2>&1 && [ -f "$SERVICE_FILE" ]; then
    msg "Deshabilitando servicio systemd user…"
    systemctl --user disable --now omniclip-daemon.service 2>/dev/null || true
    rm -f "$SERVICE_FILE"
    systemctl --user daemon-reload 2>/dev/null || true
    ok "Servicio eliminado"
fi

msg "Borrando binarios…"
rm -f "$INSTALL_DIR/omniclip-daemon" "$INSTALL_DIR/omniclip-popup"
ok "Binarios eliminados"

msg "Borrando .desktop e icono…"
DESKTOP_DIR="${XDG_DATA_HOME:-$HOME/.local/share}/applications"
ICON_DIR="${XDG_DATA_HOME:-$HOME/.local/share}/icons/hicolor/scalable/apps"
rm -f "$DESKTOP_DIR/omniclip.desktop" "$DESKTOP_DIR/omniclip-lector.desktop" "$ICON_DIR/omniclip.svg"
command -v update-desktop-database >/dev/null 2>&1 \
    && update-desktop-database "$DESKTOP_DIR" 2>/dev/null || true
ok "Entrada de launcher eliminada"

if [ "$PURGE" -eq 1 ]; then
    warn "Modo --purge: borrando datos y configuración…"
    rm -rf "$CONFIG_DIR" "$DATA_DIR"
    ok "Datos eliminados"
else
    msg "Se preservan datos y configuración:"
    echo "    $DATA_DIR"
    echo "    $CONFIG_DIR"
    echo "  Para borrarlos también: $0 --purge"
fi

ok "Desinstalación completa"
