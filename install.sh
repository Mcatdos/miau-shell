#!/usr/bin/env bash
# Instala miau-shell desde su última versión publicada, en tu carpeta personal.
#
#   curl -fsSL https://raw.githubusercontent.com/Mcatdos/miau-shell/main/install.sh | bash
#
# Opciones (después de `bash -s --`):
#   --sustituir   sin preguntar: abre con la sesión en lugar del escritorio de Plasma
#   --probar      sin preguntar: solo la instala
#   --quitar      la desinstala y devuelve Plasma (tu configuración se queda)
set -euo pipefail

REPO="Mcatdos/miau-shell"
PACKAGE="miau-shell-linux-x86_64.tar.gz"
HOME_DIR="${XDG_DATA_HOME:-$HOME/.local/share}/miau-shell"
BIN="$HOME/.local/bin/miau-shell"

say() { printf '\033[1;36m::\033[0m %s\n' "$*"; }
die() { printf '\033[1;31m::\033[0m %s\n' "$*" >&2; exit 1; }

main() {
    local mode="${1:-}"
    [[ $EUID -ne 0 ]] || die "Córrelo con tu usuario, sin sudo."

    if [[ "$mode" == "--quitar" ]]; then
        [[ -x "$BIN" ]] && "$BIN" --devolver-plasma || true
        systemctl --user stop miau-shell.service 2>/dev/null || true
        rm -f "$BIN" "${XDG_CONFIG_HOME:-$HOME/.config}/systemd/user/miau-shell.service"
        rm -rf "$HOME_DIR"
        systemctl --user daemon-reload || true
        systemctl --user start plasma-plasmashell.service 2>/dev/null || true
        say "Listo. Tu configuración sigue en ~/.config/miau-shell."
        return
    fi

    [[ "$(uname -m)" == x86_64 ]] || die "Solo hay versión para x86_64."
    command -v curl >/dev/null || die "Falta curl."

    # Lo que necesita para abrir
    if command -v pacman >/dev/null; then
        local missing=() p
        for p in gtk4 gtk4-layer-shell; do
            pacman -Qq "$p" >/dev/null 2>&1 || missing+=("$p")
        done
        if ((${#missing[@]})); then
            say "Faltan: ${missing[*]}"
            sudo pacman -S --needed "${missing[@]}" </dev/tty
        fi
    else
        say "Esta versión está hecha en Arch: en otro sistema puede no abrir. Necesita gtk4 y gtk4-layer-shell."
    fi

    local tmp
    tmp="$(mktemp -d)"
    # shellcheck disable=SC2064
    trap "rm -rf '$tmp'" EXIT
    say "Descargando la última versión…"
    local url="https://github.com/$REPO/releases/latest/download/$PACKAGE"
    curl -fL --proto '=https' --progress-bar -o "$tmp/$PACKAGE" "$url" || die "No pude descargarla."
    curl -fsSL --proto '=https' -o "$tmp/$PACKAGE.sha256" "$url.sha256" || die "No pude descargar la comprobación."
    (cd "$tmp" && sha256sum --quiet -c "$PACKAGE.sha256") || die "La descarga llegó dañada: no instalé nada."

    mkdir -p "$HOME_DIR" "$(dirname "$BIN")" "$tmp/nueva"
    tar -xzf "$tmp/$PACKAGE" -C "$tmp/nueva" --no-same-owner
    "$tmp/nueva/miau-shell" --version || die "No arranca en este equipo. Actualiza el sistema e inténtalo otra vez."
    # Un paso: la que esté abierta sigue hasta que se reinicie
    mv -f "$tmp/nueva/miau-shell" "$HOME_DIR/miau-shell.nueva"
    mv -f "$HOME_DIR/miau-shell.nueva" "$HOME_DIR/miau-shell"
    rm -rf "$HOME_DIR/kwin-miau-glass"
    mv "$tmp/nueva/kwin-miau-glass" "$HOME_DIR/"
    ln -sfn "$HOME_DIR/miau-shell" "$BIN"
    say "Instalada en $HOME_DIR"

    if [[ -z "$mode" ]] && { : </dev/tty; } 2>/dev/null; then
        echo
        echo "¿Cómo quieres usarla?"
        echo "  1) En lugar del escritorio de Plasma: abre con tu sesión y Plasma se queda apagado"
        echo "     (no se desinstala nada; se devuelve en Ajustes → miau-shell)"
        echo "  2) Solo instalarla, y decidir después"
        read -rp "Elige 1 o 2: " answer </dev/tty
        [[ "$answer" == 1 ]] && mode="--sustituir" || mode="--probar"
    fi
    if [[ "$mode" == "--sustituir" ]]; then
        "$BIN" --sustituir-plasma
    else
        say "Para abrirla: $BIN"
    fi
    if command -v kwin_wayland >/dev/null; then
        say "El cristal con refracción necesita un efecto de KWin. Se instala en Ajustes → Cristal, con tu contraseña."
    fi
}

main "$@"
