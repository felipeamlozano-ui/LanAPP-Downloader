#!/usr/bin/env bash
set -euo pipefail

# Builds Linux .deb (via dpkg-deb) and optional .AppImage (via appimagetool if available).
# Usage: ./installer/linux/build_appimage.sh [binary_path] [version]
# Optional env vars: OUT_DIR, APPIMAGETOOL

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/../.." && pwd)"

PKG_NAME="lanapp-downloader"
BIN_NAME="webhook_musicas"
BINARY_PATH="${1:-${REPO_ROOT}/target/release/${BIN_NAME}}"
VERSION="${2:-0.1.2}"
OUT_DIR="${OUT_DIR:-${REPO_ROOT}/dist}"
APPIMAGETOOL="${APPIMAGETOOL:-}"

if [[ ! -f "${BINARY_PATH}" ]]; then
    echo "Error: binary not found at '${BINARY_PATH}'." >&2
    exit 1
fi

if [[ ! -f "${SCRIPT_DIR}/lanapp.desktop" ]]; then
    echo "Error: desktop entry not found at '${SCRIPT_DIR}/lanapp.desktop'." >&2
    exit 1
fi

UNAME_ARCH="$(uname -m)"
case "${UNAME_ARCH}" in
    x86_64)
        DEB_ARCH="amd64"
        APPIMAGE_ARCH="x86_64"
        ;;
    aarch64|arm64)
        DEB_ARCH="arm64"
        APPIMAGE_ARCH="aarch64"
        ;;
    *)
        DEB_ARCH="${UNAME_ARCH}"
        APPIMAGE_ARCH="${UNAME_ARCH}"
        ;;
esac

STAGE_DIR="$(mktemp -d)"
trap 'rm -rf "${STAGE_DIR}"' EXIT

mkdir -p "${OUT_DIR}"

# Optional PNG icon extraction from app.ico
ICON_PNG=""
if [[ -f "${REPO_ROOT}/installer/linux/lanapp.png" ]]; then
    ICON_PNG="${REPO_ROOT}/installer/linux/lanapp.png"
elif [[ -f "${REPO_ROOT}/app.ico" ]]; then
    CANDIDATE_PNG="${STAGE_DIR}/lanapp.png"
    if command -v magick >/dev/null 2>&1; then
        magick "${REPO_ROOT}/app.ico[0]" -resize 256x256 "${CANDIDATE_PNG}" >/dev/null 2>&1 && ICON_PNG="${CANDIDATE_PNG}" || true
    elif command -v convert >/dev/null 2>&1; then
        convert "${REPO_ROOT}/app.ico[0]" -resize 256x256 "${CANDIDATE_PNG}" >/dev/null 2>&1 && ICON_PNG="${CANDIDATE_PNG}" || true
    fi
fi

# ---------------------------------------------------------------------------
# 1. Build .deb package via dpkg-deb
# ---------------------------------------------------------------------------
if command -v dpkg-deb >/dev/null 2>&1; then
    DEB_DIR="${STAGE_DIR}/${PKG_NAME}_${VERSION}_${DEB_ARCH}"
    mkdir -p "${DEB_DIR}/DEBIAN"
    mkdir -p "${DEB_DIR}/usr/bin"
    mkdir -p "${DEB_DIR}/usr/share/applications"
    mkdir -p "${DEB_DIR}/usr/share/doc/${PKG_NAME}"

    install -m 0755 "${BINARY_PATH}" "${DEB_DIR}/usr/bin/${BIN_NAME}"
    install -m 0644 "${SCRIPT_DIR}/lanapp.desktop" "${DEB_DIR}/usr/share/applications/lanapp.desktop"

    if [[ -n "${ICON_PNG}" && -f "${ICON_PNG}" ]]; then
        mkdir -p "${DEB_DIR}/usr/share/icons/hicolor/256x256/apps"
        install -m 0644 "${ICON_PNG}" "${DEB_DIR}/usr/share/icons/hicolor/256x256/apps/lanapp.png"
    fi

    if [[ -f "${REPO_ROOT}/README.md" ]]; then
        install -m 0644 "${REPO_ROOT}/README.md" "${DEB_DIR}/usr/share/doc/${PKG_NAME}/README.md"
    fi

    cat > "${DEB_DIR}/DEBIAN/control" <<EOF
Package: ${PKG_NAME}
Version: ${VERSION}
Section: net
Priority: optional
Architecture: ${DEB_ARCH}
Maintainer: LanAPP <noreply@lanapp.local>
Depends: libwebkit2gtk-4.1-0 | libwebkit2gtk-4.0-37, libayatana-appindicator3-1, libgtk-3-0
Description: LanAPP Downloader
 Captura, fila e download de músicas e vídeos (MP3/MP4).
EOF

    DEB_PATH="${OUT_DIR}/${PKG_NAME}_${VERSION}_${DEB_ARCH}.deb"
    rm -f "${DEB_PATH}"
    if dpkg-deb --help 2>&1 | grep -q -- '--root-owner-group'; then
        dpkg-deb --build --root-owner-group "${DEB_DIR}" "${DEB_PATH}"
    else
        dpkg-deb --build "${DEB_DIR}" "${DEB_PATH}"
    fi
    echo "Created DEB: ${DEB_PATH}"
else
    echo "Warning: dpkg-deb not found; skipping .deb build." >&2
fi

# ---------------------------------------------------------------------------
# 2. Build .AppImage via appimagetool (if available)
# ---------------------------------------------------------------------------
if [[ -z "${APPIMAGETOOL}" ]]; then
    if command -v appimagetool >/dev/null 2>&1; then
        APPIMAGETOOL="$(command -v appimagetool)"
    fi
fi

if [[ -n "${APPIMAGETOOL}" && -x "${APPIMAGETOOL}" ]]; then
    APPDIR="${STAGE_DIR}/LanAPP.AppDir"
    mkdir -p "${APPDIR}/usr/bin"
    mkdir -p "${APPDIR}/usr/share/applications"
    mkdir -p "${APPDIR}/usr/share/icons/hicolor/256x256/apps"

    install -m 0755 "${BINARY_PATH}" "${APPDIR}/usr/bin/${BIN_NAME}"
    install -m 0644 "${SCRIPT_DIR}/lanapp.desktop" "${APPDIR}/usr/share/applications/lanapp.desktop"
    install -m 0644 "${SCRIPT_DIR}/lanapp.desktop" "${APPDIR}/lanapp.desktop"

    if [[ -n "${ICON_PNG}" && -f "${ICON_PNG}" ]]; then
        install -m 0644 "${ICON_PNG}" "${APPDIR}/usr/share/icons/hicolor/256x256/apps/lanapp.png"
        install -m 0644 "${ICON_PNG}" "${APPDIR}/lanapp.png"
    else
        echo "Warning: no PNG icon available; AppImage may fail if appimagetool requires lanapp.png." >&2
    fi

    cat > "${APPDIR}/AppRun" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail
HERE="$(dirname "$(readlink -f "$0")")"
exec "${HERE}/usr/bin/webhook_musicas" "$@"
EOF
    chmod 0755 "${APPDIR}/AppRun"

    APPIMAGE_PATH="${OUT_DIR}/LanAPP-Downloader-${VERSION}-${APPIMAGE_ARCH}.AppImage"
    rm -f "${APPIMAGE_PATH}"
    ARCH="${APPIMAGE_ARCH}" "${APPIMAGETOOL}" "${APPDIR}" "${APPIMAGE_PATH}"
    echo "Created AppImage: ${APPIMAGE_PATH}"
else
    echo "appimagetool not found; skipping .AppImage build."
fi
