#!/usr/bin/env bash
# Builds kwin_miau_liquid_glass.so in /tmp (~3s, 0 bytes used on /home!) against the
# exact installed KWin 6 headers and installs it into /usr/lib/qt6/plugins/kwin/effects/plugins/.
set -euo pipefail

SRC_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
BUILD_DIR="/tmp/miau-kwin-glass-build"
OUT_SO="$BUILD_DIR/miau_liquid_glass.so"
INSTALL_DIR="/usr/lib/qt6/plugins/kwin/effects/plugins"
STAMP_SYS="/usr/share/miau-shell/kwin-glass-version.txt"

KWIN_VER="$(kwin_wayland --version 2>/dev/null | awk '{print $2}' || echo unknown)"
echo "[miau-kwin-glass] Building for KWin $KWIN_VER ..."

rm -rf "$BUILD_DIR"
mkdir -p "$BUILD_DIR"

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
    -I"$SRC_DIR"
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
"$MOC" "${INC_FLAGS[@]}" --include /usr/include/KF6/KCoreAddons/kpluginfactory.h -DEffectPluginFactory_iid="\"org.kde.kwin.EffectPluginFactory${KWIN_PLUGIN_VER}\"" "$SRC_DIR/miau_liquid_glass.h" -o "$BUILD_DIR/moc_miau_liquid_glass.cpp"
"$MOC" "${INC_FLAGS[@]}" --include /usr/include/KF6/KCoreAddons/kpluginfactory.h -DEffectPluginFactory_iid="\"org.kde.kwin.EffectPluginFactory${KWIN_PLUGIN_VER}\"" "$SRC_DIR/miau_liquid_glass.cpp" -o "$BUILD_DIR/miau_liquid_glass.moc"

# 3. Compile shared library against exact installed libkwin.so
g++ -std=c++20 -O2 -fPIC -shared -fvisibility=hidden -fvisibility-inlines-hidden \
    "${INC_FLAGS[@]}" \
    "$SRC_DIR/miau_liquid_glass.cpp" \
    "$BUILD_DIR/moc_miau_liquid_glass.cpp" \
    -o "$OUT_SO" \
    -lkwin -lKF6CoreAddons -lKF6ConfigCore -lQt6Core -lQt6Gui -lepoxy

strip --strip-unneeded "$OUT_SO" || true
ls -lh "$OUT_SO"

if [[ "${1:-}" == "--build-only" ]]; then
    echo "[miau-kwin-glass] Build-only succeeded: $OUT_SO"
    exit 0
fi

# 4. Install (works directly when invoked by pacman hook as root, or via pkexec/sudo from user session)
if [[ "$EUID" -eq 0 ]]; then
    mkdir -p "$INSTALL_DIR" "$(dirname "$STAMP_SYS")"
    install -m 755 "$OUT_SO" "$INSTALL_DIR/miau_liquid_glass.so"
    printf '%s\n' "$KWIN_VER" > "$STAMP_SYS"
    rm -rf "$BUILD_DIR"
    echo "[miau-kwin-glass] Installed to $INSTALL_DIR/miau_liquid_glass.so (KWin $KWIN_VER)"

    # Reload effect in active user KWin session(s) and notify user if running under pacman hook
    for uid_dir in /run/user/[0-9]*; do
        uid="${uid_dir##*/}"
        user="$(id -nu "$uid" 2>/dev/null || true)"
        [[ -n "$user" && -S "$uid_dir/bus" ]] || continue
        sudo -u "$user" DBUS_SESSION_BUS_ADDRESS="unix:path=$uid_dir/bus" \
            qdbus6 org.kde.KWin /Effects unloadEffect miau_liquid_glass >/dev/null 2>&1 || true
        sudo -u "$user" DBUS_SESSION_BUS_ADDRESS="unix:path=$uid_dir/bus" \
            qdbus6 org.kde.KWin /Effects loadEffect miau_liquid_glass >/dev/null 2>&1 || true
        sudo -u "$user" DBUS_SESSION_BUS_ADDRESS="unix:path=$uid_dir/bus" \
            notify-send -a "MiauShell" "Liquid Glass GPU actualizado" \
            "Plugin nativo de KWin recompilado y activado para KWin $KWIN_VER." >/dev/null 2>&1 || true
    done
else
    echo "[miau-kwin-glass] Built $OUT_SO — installing with elevated privileges..."
    pkexec bash -c "mkdir -p '$INSTALL_DIR' '$(dirname "$STAMP_SYS")' && install -m 755 '$OUT_SO' '$INSTALL_DIR/miau_liquid_glass.so' && printf '%s\n' '$KWIN_VER' > '$STAMP_SYS'"
    rm -rf "$BUILD_DIR"
    qdbus6 org.kde.KWin /Effects unloadEffect miau_liquid_glass >/dev/null 2>&1 || true
    qdbus6 org.kde.KWin /Effects loadEffect miau_liquid_glass >/dev/null 2>&1 || true
    # Persist enabled state in kwinrc so KWin loads it automatically on every login!
    kwriteconfig6 --file kwinrc --group Plugins --key miau_liquid_glassEnabled true 2>/dev/null || true
    echo "[miau-kwin-glass] Installed and loaded into live KWin $KWIN_VER!"
fi
