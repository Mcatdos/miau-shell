#!/usr/bin/env bash
# Baja el instalador de miau-shell y lo abre. Es lo mismo que bajarlo a mano de la página de versiones.
#
#   curl -fsSL https://raw.githubusercontent.com/Mcatdos/miau-shell/main/install.sh | bash
#
# Sin opciones abre su ventana. Sin ventana (después de `bash -s --`):
#   --sustituir   en lugar del escritorio de Plasma, con todo
#   --probar      solo la instala
#   --quitar      la desinstala y devuelve Plasma (tu configuración se queda)
set -euo pipefail

main() {
    local tmp
    [[ $EUID -ne 0 ]] || { echo "Córrelo con tu usuario, sin sudo." >&2; exit 1; }
    tmp="$(mktemp -d)"
    # shellcheck disable=SC2064
    trap "rm -rf '$tmp'" EXIT
    curl -fL --proto '=https' --progress-bar -o "$tmp/miau-instalador" \
        https://github.com/Mcatdos/miau-shell/releases/latest/download/miau-instalador || { echo "No pude descargarlo." >&2; exit 1; }
    chmod +x "$tmp/miau-instalador"
    if { : </dev/tty; } 2>/dev/null; then
        "$tmp/miau-instalador" "$@" </dev/tty
    else
        "$tmp/miau-instalador" "$@"
    fi
}

main "$@"
