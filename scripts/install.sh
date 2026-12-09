#!/usr/bin/env bash
# OmniClip — installer for Linux (Wayland).
# Usage:
#   curl -fsSL https://raw.githubusercontent.com/betofin1400-lang/omniclip/main/scripts/install.sh | bash
# or:
#   ./scripts/install.sh              # desde el repo ya clonado

set -euo pipefail

REPO_URL="https://github.com/betofin1400-lang/omniclip.git"
INSTALL_DIR="${OMNICLIP_INSTALL_DIR:-$HOME/.local/bin}"
CONFIG_DIR="${XDG_CONFIG_HOME:-$HOME/.config}/omniclip"
DATA_DIR="${XDG_DATA_HOME:-$HOME/.local/share}/omniclip"
SRC_DIR="${OMNICLIP_SRC_DIR:-$HOME/.local/src/omniclip}"

# ---------- helpers ----------
c_blue="\033[0;34m"; c_green="\033[0;32m"; c_yellow="\033[1;33m"
c_red="\033[0;31m"; c_bold="\033[1m"; c_reset="\033[0m"
msg()  { printf "${c_blue}==>${c_reset} ${c_bold}%s${c_reset}\n" "$*"; }
ok()   { printf "${c_green} ✓${c_reset} %s\n" "$*"; }
warn() { printf "${c_yellow} !${c_reset} %s\n" "$*"; }
die()  { printf "${c_red} ✗${c_reset} %s\n" "$*" >&2; exit 1; }

# ---------- checks ----------
msg "Verificando requisitos…"

if [ -z "${WAYLAND_DISPLAY:-}" ] && [ -z "${XDG_SESSION_TYPE:-}" ]; then
    warn "No parece una sesión Wayland. OmniClip es Wayland-nativo."
fi

command -v git >/dev/null 2>&1    || die "git no está instalado."
command -v cargo >/dev/null 2>&1  || die "Rust/cargo no está instalado. Instálalo desde https://rustup.rs"
command -v wl-paste >/dev/null 2>&1 \
    || warn "wl-clipboard no está instalado — el daemon no podrá capturar el portapapeles. Instálalo con tu gestor de paquetes (wl-clipboard)."

# libxkbcommon-dev es requerido para compilar en algunas distros
if ! pkg-config --exists xkbcommon 2>/dev/null; then
    warn "libxkbcommon dev headers pueden faltar. En caso de error de compilación:"
    warn "  Fedora/Atomic: sudo rpm-ostree install --apply-live libxkbcommon-devel"
    warn "  Debian/Ubuntu: sudo apt install libxkbcommon-dev"
    warn "  Arch:          sudo pacman -S libxkbcommon"
fi

ok "Requisitos base OK"

# ---------- fetch source ----------
if [ -d "$SRC_DIR/.git" ]; then
    msg "Actualizando código en $SRC_DIR…"
    git -C "$SRC_DIR" fetch --depth=1 origin main
    git -C "$SRC_DIR" reset --hard origin/main
else
    msg "Clonando en $SRC_DIR…"
    mkdir -p "$(dirname "$SRC_DIR")"
    git clone --depth=1 "$REPO_URL" "$SRC_DIR"
fi

# ---------- build ----------
msg "Compilando (release)…"
( cd "$SRC_DIR" && cargo build --release --workspace )
ok "Build completado"

# ---------- install binaries ----------
msg "Instalando binarios en $INSTALL_DIR…"
mkdir -p "$INSTALL_DIR"
install -m 0755 "$SRC_DIR/target/release/omniclip-daemon" "$INSTALL_DIR/omniclip-daemon"
install -m 0755 "$SRC_DIR/target/release/omniclip-popup"  "$INSTALL_DIR/omniclip-popup"
ok "omniclip-daemon y omniclip-popup instalados"

# ---------- warn if not in PATH ----------
case ":$PATH:" in
    *":$INSTALL_DIR:"*) ;;
    *) warn "$INSTALL_DIR no está en tu PATH. Añade a ~/.bashrc o ~/.zshrc:"
       warn "    export PATH=\"\$HOME/.local/bin:\$PATH\""
       ;;
esac

# ---------- dirs ----------
mkdir -p "$CONFIG_DIR" "$DATA_DIR/vault" "$DATA_DIR/images"
ok "Directorios de datos creados"

# ---------- .desktop + icon (aparecer en launchers como fuzzel/wofi/rofi) ----------
DESKTOP_DIR="${XDG_DATA_HOME:-$HOME/.local/share}/applications"
ICON_DIR="${XDG_DATA_HOME:-$HOME/.local/share}/icons/hicolor/scalable/apps"
mkdir -p "$DESKTOP_DIR" "$ICON_DIR"
install -m 0644 "$SRC_DIR/packaging/omniclip.desktop" "$DESKTOP_DIR/omniclip.desktop"
# Lector de markdown (`omniclip-popup --open`): aparece en «Abrir con» para
# text/markdown, pero NO se marca como predeterminado; eso se decide aparte
# (`xdg-mime default omniclip-lector.desktop text/markdown`).
install -m 0644 "$SRC_DIR/packaging/omniclip-lector.desktop" "$DESKTOP_DIR/omniclip-lector.desktop"
install -m 0644 "$SRC_DIR/packaging/omniclip.svg" "$ICON_DIR/omniclip.svg"
if command -v update-desktop-database >/dev/null 2>&1; then
    update-desktop-database "$DESKTOP_DIR" 2>/dev/null || true
fi
if command -v gtk-update-icon-cache >/dev/null 2>&1; then
    gtk-update-icon-cache -t -f "${XDG_DATA_HOME:-$HOME/.local/share}/icons/hicolor" 2>/dev/null || true
fi
ok "Registrado en launchers (fuzzel/wofi/rofi/etc.)"

# ---------- systemd user service (opcional) ----------
if command -v systemctl >/dev/null 2>&1; then
    SERVICE_DIR="$HOME/.config/systemd/user"
    mkdir -p "$SERVICE_DIR"
    cat > "$SERVICE_DIR/omniclip-daemon.service" <<EOF
[Unit]
Description=OmniClip clipboard + vault daemon
After=graphical-session.target

[Service]
ExecStart=$INSTALL_DIR/omniclip-daemon
Restart=on-failure
RestartSec=3

[Install]
WantedBy=default.target
EOF
    ok "Servicio systemd user creado en $SERVICE_DIR/omniclip-daemon.service"
    echo
    echo "  Para que el daemon arranque automáticamente:"
    echo "      systemctl --user daemon-reload"
    echo "      systemctl --user enable --now omniclip-daemon.service"
    echo
fi

# ---------- compositor hint ----------
msg "Configuración del compositor"
echo
echo "  Añade un atajo para lanzar el popup en tu compositor. Ejemplos:"
echo
echo "  ${c_bold}Niri${c_reset}  (~/.config/niri/config.kdl):"
echo "      binds { Mod+V { spawn \"$INSTALL_DIR/omniclip-popup\"; } }"
echo
echo "  ${c_bold}Sway${c_reset}  (~/.config/sway/config):"
echo "      bindsym \$mod+v exec $INSTALL_DIR/omniclip-popup"
echo
echo "  ${c_bold}Hyprland${c_reset}  (~/.config/hypr/hyprland.conf):"
echo "      bind = SUPER, V, exec, $INSTALL_DIR/omniclip-popup"
echo

msg "Instalación completa 🎉"
echo
echo "  Prueba ahora:"
echo "      $INSTALL_DIR/omniclip-daemon &"
echo "      $INSTALL_DIR/omniclip-popup"
echo
echo "  Para desinstalar:  $SRC_DIR/scripts/uninstall.sh"
