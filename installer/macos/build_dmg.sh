#!/usr/bin/env bash
set -euo pipefail

# Builds LanAPP.app bundle and compressed .dmg on macOS.
# Usage: ./installer/macos/build_dmg.sh [binary_path] [version]
# Optional env vars: OUT_DIR, SIGN_IDENTITY

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/../.." && pwd)"

APP_NAME="LanAPP"
BIN_NAME="webhook_musicas"
BINARY_PATH="${1:-${REPO_ROOT}/target/release/${BIN_NAME}-universal}"
VERSION="${2:-0.1.2}"
OUT_DIR="${OUT_DIR:-${REPO_ROOT}/dist}"
SIGN_IDENTITY="${SIGN_IDENTITY:-}"

if [[ ! -f "${BINARY_PATH}" ]]; then
    FALLBACK_BIN="${REPO_ROOT}/target/release/${BIN_NAME}"
    if [[ -f "${FALLBACK_BIN}" ]]; then
        BINARY_PATH="${FALLBACK_BIN}"
    else
        echo "Error: binary not found at '${BINARY_PATH}' or '${FALLBACK_BIN}'." >&2
        exit 1
    fi
fi

if [[ ! -f "${SCRIPT_DIR}/Info.plist" ]]; then
    echo "Error: Info.plist not found at '${SCRIPT_DIR}/Info.plist'." >&2
    exit 1
fi

STAGE_DIR="$(mktemp -d)"
WORK_DIR="$(mktemp -d)"
trap 'rm -rf "${STAGE_DIR}" "${WORK_DIR}"' EXIT

mkdir -p "${OUT_DIR}"

APP_DIR="${STAGE_DIR}/${APP_NAME}.app"
CONTENTS_DIR="${APP_DIR}/Contents"
MACOS_DIR="${CONTENTS_DIR}/MacOS"
RESOURCES_DIR="${CONTENTS_DIR}/Resources"

mkdir -p "${MACOS_DIR}" "${RESOURCES_DIR}"

cp "${BINARY_PATH}" "${MACOS_DIR}/${BIN_NAME}"
chmod +x "${MACOS_DIR}/${BIN_NAME}"

cp "${SCRIPT_DIR}/Info.plist" "${CONTENTS_DIR}/Info.plist"

if command -v /usr/libexec/PlistBuddy >/dev/null 2>&1; then
    /usr/libexec/PlistBuddy -c "Set :CFBundleShortVersionString ${VERSION}" "${CONTENTS_DIR}/Info.plist"
    /usr/libexec/PlistBuddy -c "Set :CFBundleVersion ${VERSION}" "${CONTENTS_DIR}/Info.plist"
fi

# Bundle optional resources
for f in ".env.example" "README.md"; do
    if [[ -f "${REPO_ROOT}/${f}" ]]; then
        cp "${REPO_ROOT}/${f}" "${RESOURCES_DIR}/"
    fi
done

# Generate AppIcon.icns from app.ico if sips and iconutil are available
if [[ -f "${REPO_ROOT}/app.ico" ]] && command -v sips >/dev/null 2>&1 && command -v iconutil >/dev/null 2>&1; then
    ICONSET_DIR="${WORK_DIR}/AppIcon.iconset"
    mkdir -p "${ICONSET_DIR}"
    if sips -s format png "${REPO_ROOT}/app.ico" --out "${WORK_DIR}/icon_base.png" >/dev/null 2>&1; then
        for size in 16 32 128 256 512; do
            sips -z "${size}" "${size}" "${WORK_DIR}/icon_base.png" --out "${ICONSET_DIR}/icon_${size}x${size}.png" >/dev/null 2>&1 || true
            double=$((size * 2))
            sips -z "${double}" "${double}" "${WORK_DIR}/icon_base.png" --out "${ICONSET_DIR}/icon_${size}x${size}@2x.png" >/dev/null 2>&1 || true
        done
        iconutil -c icns "${ICONSET_DIR}" -o "${RESOURCES_DIR}/AppIcon.icns" >/dev/null 2>&1 || \
            echo "Warning: iconutil failed; continuing without AppIcon.icns." >&2
    fi
fi

# Optional code signing (unsigned by default)
if [[ -n "${SIGN_IDENTITY}" ]]; then
    echo "Signing ${APP_NAME}.app with identity: ${SIGN_IDENTITY}"
    codesign --force --deep --options runtime --timestamp --sign "${SIGN_IDENTITY}" "${APP_DIR}"
else
    echo "SIGN_IDENTITY not set; building unsigned ${APP_NAME}.app."
fi

ln -s /Applications "${STAGE_DIR}/Applications"

DMG_PATH="${OUT_DIR}/LanAPP-Downloader-${VERSION}-macos-universal.dmg"
rm -f "${DMG_PATH}"

if ! command -v hdiutil >/dev/null 2>&1; then
    echo "Error: hdiutil not found. This script must run on macOS." >&2
    exit 1
fi

hdiutil create \
    -volname "LanAPP Downloader" \
    -srcfolder "${STAGE_DIR}" \
    -ov \
    -format UDZO \
    "${DMG_PATH}"

if [[ -n "${SIGN_IDENTITY}" ]]; then
    codesign --force --timestamp --sign "${SIGN_IDENTITY}" "${DMG_PATH}"
fi

echo "Created DMG: ${DMG_PATH}"
