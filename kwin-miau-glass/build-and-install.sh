#!/usr/bin/env bash
# Builds the plugin in a private temp dir (~3s, 0 bytes used on /home!) against the
# exact installed KWin 6 headers and installs it into /usr/lib/qt6/plugins/kwin/effects/plugins/.
#
#   build-and-install.sh                      build, then install through pkexec
#   build-and-install.sh --build-only [DIR]   only build; copies the .so to DIR if given
#   build-and-install.sh --activate NAME      starts one that is already installed, now and in every session
#   build-and-install.sh --remove             takes it away from KWin and from the system, through pkexec
#
# Every build has its own name, miau_liquid_glass_<hash of its sources>. KWin never lets go of a
# library it has loaded, so a new one with the same name would not run until the next login; with
# another name it can take over at once.
#
# Installing also copies these sources to /usr/share/miau-shell/kwin-miau-glass (root-owned) and
# points the pacman hook there. The hook runs as root on every KWin update, so it must never
# execute anything a regular user can modify.
set -euo pipefail
umask 022

SRC_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
INSTALL_DIR="/usr/lib/qt6/plugins/kwin/effects/plugins"
STAMP_SYS="/usr/share/miau-shell/kwin-glass-version.txt"
SYS_SRC_DIR="/usr/share/miau-shell/kwin-miau-glass"
HOOK_DIR="/etc/pacman.d/hooks"

# Installs a built plugin plus root-owned sources and the pacman hook. Needs root.
install_system_files() {
    local so="$1" ver="$2" name="$3"
    install -d -m 755 "$INSTALL_DIR" "$(dirname "$STAMP_SYS")"
    install -m 755 "$so" "$INSTALL_DIR/$name.so"
    # Only one may stay: at login KWin would load them all, one glass on top of another
    find "$INSTALL_DIR" -maxdepth 1 -type f -name 'miau_liquid_glass*.so' ! -name "$name.so" -delete
    printf '%s\n' "$ver" > "$STAMP_SYS"

    if [[ "$SRC_DIR" != "$SYS_SRC_DIR" ]]; then
        rm -rf "$SYS_SRC_DIR"
        install -d -o root -g root -m 755 "$SYS_SRC_DIR" "$SYS_SRC_DIR/shaders"
        install -o root -g root -m 755 "$SRC_DIR/build-and-install.sh" "$SYS_SRC_DIR/"
        install -o root -g root -m 644 "$SRC_DIR"/{metadata.json,miau_glass_shm.h,miau_liquid_glass.h,miau_liquid_glass.cpp,miau-kwin-glass.hook} "$SYS_SRC_DIR/"
        install -o root -g root -m 644 "$SRC_DIR"/shaders/* "$SYS_SRC_DIR/shaders/"
        if [[ -d /etc/pacman.d ]]; then
            install -D -o root -g root -m 644 "$SRC_DIR/miau-kwin-glass.hook" "$HOOK_DIR/miau-kwin-glass.hook"
        fi
    fi
}

# Internal step: re-executed by pkexec from the user path below.
if [[ "${1:-}" == "--install-built" ]]; then
    [[ "$EUID" -eq 0 && $# -eq 4 && "$4" =~ ^miau_liquid_glass_[0-9a-f]{8}$ ]] || { echo "--install-built SO VERSION NAME needs root" >&2; exit 1; }
    install_system_files "$2" "$3" "$4"
    exit 0
fi

# Internal step of --remove, as root.
if [[ "${1:-}" == "--remove-files" ]]; then
    [[ "$EUID" -eq 0 ]] || { echo "--remove-files needs root" >&2; exit 1; }
    find "$INSTALL_DIR" -maxdepth 1 -type f -name 'miau_liquid_glass*.so' -delete
    rm -f "$HOOK_DIR/miau-kwin-glass.hook"
    rm -rf /usr/share/miau-shell
    exit 0
fi

KWIN_VER="$(kwin_wayland --version 2>/dev/null | awk '{print $2}' || true)"
[[ "$KWIN_VER" =~ ^[0-9]+(\.[0-9]+)*$ ]] || KWIN_VER="unknown"
# The compositor that is running right now. After a KWin package update it is still the OLD one,
# and loading a plugin built for the new version into it is not safe.
running_kwin_version() {
    qdbus6 org.kde.KWin /KWin supportInformation 2>/dev/null | awk '/^KWin version:/ {print $3; exit}'
}

kwin_effects() {
    qdbus6 org.kde.KWin /Effects "org.kde.kwin.Effects.$1" "${@:2}" 2>/dev/null
}

# Puts the new version in the place of whichever is running, and says how it went.
activate_for_session() {
    local old
    if [[ "$(running_kwin_version)" == "$KWIN_VER" ]]; then
        for old in $(kwin_effects loadedEffects | grep '^miau_liquid_glass'); do
            [[ "$old" == "$NAME" ]] || kwin_effects unloadEffect "$old" || true
        done
        kwin_effects loadEffect "$NAME" >/dev/null || true
        if [[ "$(kwin_effects isEffectLoaded "$NAME")" == true ]]; then
            echo "Plugin nativo de KWin recompilado y activado para KWin $KWIN_VER."
            return
        fi
    fi
    echo "Plugin instalado para KWin $KWIN_VER. Cierra sesión y vuelve a entrar para usar la versión nueva."
}

# In every session from now on, and in this one
start_using() {
    kwriteconfig6 --file kwinrc --group Plugins --key "${NAME}Enabled" --type bool true 2>/dev/null || true
    echo "[miau-kwin-glass] $(activate_for_session)"
}

if [[ "${1:-}" == "--activate" ]]; then
    NAME="${2:-}"
    [[ "$NAME" =~ ^miau_liquid_glass_[0-9a-f]{8}$ && -f "$INSTALL_DIR/$NAME.so" ]] || { echo "No está instalado: $NAME" >&2; exit 1; }
    start_using
    exit 0
fi

if [[ "${1:-}" == "--remove" ]]; then
    for so in "$INSTALL_DIR"/miau_liquid_glass*.so; do
        [[ -e "$so" ]] || continue
        old="$(basename "$so" .so)"
        kwin_effects unloadEffect "$old" || true
        kwriteconfig6 --file kwinrc --group Plugins --key "${old}Enabled" --delete 2>/dev/null || true
    done
    pkexec bash "$SRC_DIR/build-and-install.sh" --remove-files
    exit 0
fi

echo "[miau-kwin-glass] Building for KWin $KWIN_VER ..."

# Private, unpredictable directory (0700): nobody can pre-create it or swap files inside it.
BUILD_DIR="$(mktemp -d "${TMPDIR:-/tmp}/miau-kwin-glass.XXXXXXXX")"
trap 'rm -rf "$BUILD_DIR"' EXIT

NAME="miau_liquid_glass_$(cd "$SRC_DIR" && { cat metadata.json ./*.h ./*.cpp shaders/*; echo "$KWIN_VER"; } | sha256sum | cut -c1-8)"
OUT_SO="$BUILD_DIR/$NAME.so"
CODE="$BUILD_DIR/code"
mkdir "$CODE"
cp "$SRC_DIR"/{miau_glass_shm.h,miau_liquid_glass.h,miau_liquid_glass.cpp} "$CODE/"
sed "s/\"Id\": \"miau_liquid_glass\"/\"Id\": \"$NAME\"/" "$SRC_DIR/metadata.json" > "$CODE/metadata.json"
grep -q "\"$NAME\"" "$CODE/metadata.json"

# 1. Embed GLSL shaders into a single generated C++ header
python3 - "$SRC_DIR/shaders" "$BUILD_DIR/miau_shaders_gen.h" <<'PY'
import sys, pathlib
sdir = pathlib.Path(sys.argv[1])
out = pathlib.Path(sys.argv[2])
files = [
    ("kQuadVertSrc", "quad.vert"),
    ("kKawaseDownFragSrc", "kawase_down.frag"),
    ("kKawaseUpFragSrc", "kawase_up.frag"),
    ("kLiquidGlassFragSrc", "liquid_glass.frag"),
]
lines = ["#pragma once\n"]
for sym, fname in files:
    src = (sdir / fname).read_text(encoding="utf-8")
    lines.append(f'static const char {sym}[] = R"MIAU_GLSL({src})MIAU_GLSL";\n')
out.write_text("".join(lines), encoding="utf-8")
PY

# 2. Run Qt6 moc on header and cpp (for KWIN_EFFECT_FACTORY_SUPPORTED_ENABLED + Q_OBJECT)
MOC="/usr/lib/qt6/moc"
[ -x "$MOC" ] || MOC="$(command -v moc)"

INC_FLAGS=(
    -I"$CODE"
    -I"$BUILD_DIR"
    -I/usr/include/kwin
    -I/usr/include/qt6
    -I/usr/include/qt6/QtCore
    -I/usr/include/qt6/QtGui
    -I/usr/include/qt6/QtWidgets
    -I/usr/include/qt6/QtQml
    -I/usr/include/qt6/QtQmlIntegration
    -I/usr/include/qt6/QtQuick
    -I/usr/include/KF6/KCoreAddons
    -I/usr/include/KF6/KConfig
    -I/usr/include/KF6/KConfigCore
    -I/usr/include/KF6/KWindowSystem
)

KWIN_PLUGIN_VER="$(grep -oP 'KWIN_PLUGIN_VERSION_STRING\s+"\K[^"]+' /usr/include/kwin/config-kwin.h 2>/dev/null || echo "$KWIN_VER")"
"$MOC" "${INC_FLAGS[@]}" --include /usr/include/KF6/KCoreAddons/kpluginfactory.h -DEffectPluginFactory_iid="\"org.kde.kwin.EffectPluginFactory${KWIN_PLUGIN_VER}\"" "$CODE/miau_liquid_glass.h" -o "$BUILD_DIR/moc_miau_liquid_glass.cpp"
"$MOC" "${INC_FLAGS[@]}" --include /usr/include/KF6/KCoreAddons/kpluginfactory.h -DEffectPluginFactory_iid="\"org.kde.kwin.EffectPluginFactory${KWIN_PLUGIN_VER}\"" "$CODE/miau_liquid_glass.cpp" -o "$BUILD_DIR/miau_liquid_glass.moc"

# 3. Compile shared library against exact installed libkwin.so
g++ -std=c++20 -O2 -fPIC -shared -fvisibility=hidden -fvisibility-inlines-hidden \
    "${INC_FLAGS[@]}" \
    "$CODE/miau_liquid_glass.cpp" \
    "$BUILD_DIR/moc_miau_liquid_glass.cpp" \
    -o "$OUT_SO" \
    -lkwin -lKF6CoreAddons -lKF6ConfigCore -lQt6Core -lQt6Gui -lepoxy

strip --strip-unneeded "$OUT_SO" || true
ls -lh "$OUT_SO"

if [[ "${1:-}" == "--build-only" ]]; then
    if [[ -n "${2:-}" ]]; then
        install -D -m 755 "$OUT_SO" "$2/$NAME.so"
        OUT_SO="$2/$NAME.so"
    fi
    echo "[miau-kwin-glass] Build-only succeeded: $OUT_SO"
    exit 0
fi

# 4. Install (works directly when invoked by pacman hook as root, or via pkexec from user session)
if [[ "$EUID" -eq 0 ]]; then
    install_system_files "$OUT_SO" "$KWIN_VER" "$NAME"
    echo "[miau-kwin-glass] Installed to $INSTALL_DIR/$NAME.so (KWin $KWIN_VER)"

    # Tell every logged-in user, running as that user on their own session bus
    for uid_dir in /run/user/[0-9]*; do
        uid="${uid_dir##*/}"
        user="$(id -nu "$uid" 2>/dev/null || true)"
        [[ -n "$user" && -S "$uid_dir/bus" ]] || continue
        runuser -u "$user" -- env DBUS_SESSION_BUS_ADDRESS="unix:path=$uid_dir/bus" KWIN_VER="$KWIN_VER" NAME="$NAME" \
            bash -c "$(declare -f running_kwin_version kwin_effects activate_for_session)"'
                notify-send -a "MiauShell" "Liquid Glass GPU actualizado" "$(activate_for_session)"
            ' >/dev/null 2>&1 || true
    done
else
    echo "[miau-kwin-glass] Built $OUT_SO — installing with elevated privileges..."
    pkexec bash "$SRC_DIR/build-and-install.sh" --install-built "$OUT_SO" "$KWIN_VER" "$NAME"
    start_using
fi
