#!/usr/bin/env bash
set -euo pipefail

# Descarga el binario compilado desde el último run exitoso de GitHub Actions.
# Requiere tener instalado `gh` (sudo pacman -S github-cli && gh auth login).

OUT_DIR="${1:-./dist-cloud}"
mkdir -p "$OUT_DIR"

echo "Buscando último build exitoso en GitHub Actions..."
RUN_ID=$(gh run list --workflow="build.yml" --status=success --limit=1 --json databaseId --jq '.[0].databaseId')

if [[ -z "${RUN_ID:-}" || "$RUN_ID" == "null" ]]; then
  echo "No se encontró ningún build exitoso todavía. Revisa con: gh run list"
  exit 1
fi

echo "Descargando artefacto del run #$RUN_ID..."
rm -f "$OUT_DIR/miau-shell" "$OUT_DIR/miau-shell-linux-x86_64.tar.gz"
gh run download "$RUN_ID" -n miau-shell-linux-x86_64 -D "$OUT_DIR"
tar -xzf "$OUT_DIR/miau-shell-linux-x86_64.tar.gz" -C "$OUT_DIR"
chmod +x "$OUT_DIR/miau-shell"

echo "Listo: $OUT_DIR/miau-shell"
echo "Ejecuta con: $OUT_DIR/miau-shell"
