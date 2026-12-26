#!/bin/sh
# kapture installer.
#
# bash / sh:
#   curl -fsSL https://raw.githubusercontent.com/radvil/kapture/v1.0.0/install.sh | bash
# fish:
#   curl -fsSL https://raw.githubusercontent.com/radvil/kapture/v1.0.0/install.sh | bash
#
# Downloads the pinned release tarball, verifies its SHA-256 checksum,
# installs kapture + kapture-helper (root-owned) to /usr/local/bin,
# installs bash and fish shell completions for the current user, and
# runs `kapture doctor` as a post-install check.
#
# Overrides (mainly for testing):
#   KAPTURE_VERSION=<version>     release version without the leading "v"
#   KAPTURE_BASE_URL=<url>        release download base URL
#   KAPTURE_INSTALL_DIR=<dir>     binary install directory (default /usr/local/bin)

set -eu

REPO="radvil/kapture"
VERSION="${1:-${KAPTURE_VERSION:-1.1.0}}"
INSTALL_DIR="${KAPTURE_INSTALL_DIR:-/usr/local/bin}"
ASSET="kapture-${VERSION}-x86_64-unknown-linux-musl"
BASE_URL="${KAPTURE_BASE_URL:-https://github.com/${REPO}/releases/download/v${VERSION}}"

info() { printf '%s\n' "$*"; }
err() { printf '%s\n' "$*" >&2; }

fail() {
    err "error: $*"
    exit 1
}

command -v curl >/dev/null 2>&1 || fail "curl is required but was not found in PATH"
command -v tar >/dev/null 2>&1 || fail "tar is required but was not found in PATH"

if command -v sha256sum >/dev/null 2>&1; then
    HASH_CMD="sha256sum"
elif command -v shasum >/dev/null 2>&1; then
    HASH_CMD="shasum -a 256"
else
    fail "sha256sum or shasum is required but was not found in PATH"
fi

[ "$(uname -s)" = "Linux" ] || fail "kapture releases are Linux-only (found: $(uname -s))"
[ "$(uname -m)" = "x86_64" ] || fail "only x86_64 builds are published (found: $(uname -m))"

work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT INT TERM

info "Downloading kapture v${VERSION} (${ASSET})..."
curl -fsSL -o "$work/${ASSET}.tar.gz" "${BASE_URL}/${ASSET}.tar.gz"
curl -fsSL -o "$work/${ASSET}.tar.gz.sha256" "${BASE_URL}/${ASSET}.tar.gz.sha256"

info "Verifying checksum..."
(cd "$work" && $HASH_CMD -c "${ASSET}.tar.gz.sha256" >/dev/null) \
    || fail "checksum verification failed; refusing to install"

info "Extracting..."
mkdir -p "$work/extract"
tar -xzf "$work/${ASSET}.tar.gz" -C "$work/extract"
src="$work/extract/$ASSET"
[ -f "$src/kapture" ] || fail "release tarball does not contain kapture"
[ -f "$src/kapture-helper" ] || fail "release tarball does not contain kapture-helper"

# Install a file as root-owned when the destination directory is not
# writable by the current user (the normal /usr/local/bin case); fall back
# to a plain install for user-writable directories (tests/overrides).
install_file() {
    _src="$1"
    _dst="$2"
    _mode="$3"
    mkdir -p "$(dirname "$_dst")" 2>/dev/null || sudo mkdir -p "$(dirname "$_dst")"
    if [ -w "$(dirname "$_dst")" ]; then
        install -m "$_mode" "$_src" "$_dst"
    else
        sudo install -o root -g root -m "$_mode" "$_src" "$_dst"
    fi
}

info "Installing binaries to ${INSTALL_DIR} (helper is root-owned)..."
install_file "$src/kapture" "${INSTALL_DIR}/kapture" 0755
install_file "$src/kapture-helper" "${INSTALL_DIR}/kapture-helper" 0755

doc_dir="$(dirname "$INSTALL_DIR")/share/doc/kapture"
install_file "$src/LICENSE-MIT" "${doc_dir}/LICENSE-MIT" 0644
install_file "$src/LICENSE-APACHE" "${doc_dir}/LICENSE-APACHE" 0644

# Shell completions for the invoking user: both bash and fish, regardless
# of the shell running this script.
[ -n "${HOME:-}" ] || fail "HOME is not set; cannot install shell completions"
data_home="${XDG_DATA_HOME:-$HOME/.local/share}"
config_home="${XDG_CONFIG_HOME:-$HOME/.config}"
bash_completion_dir="${data_home}/bash-completion/completions"
fish_completion_dir="${config_home}/fish/completions"
mkdir -p "$bash_completion_dir" "$fish_completion_dir"
info "Installing bash completion to ${bash_completion_dir}/kapture..."
"${INSTALL_DIR}/kapture" completions bash >"${bash_completion_dir}/kapture"
info "Installing fish completion to ${fish_completion_dir}/kapture.fish..."
"${INSTALL_DIR}/kapture" completions fish >"${fish_completion_dir}/kapture.fish"

hash -r 2>/dev/null || true

info ""
info "Installed: $("${INSTALL_DIR}/kapture" --version)"
info "Running post-install check (kapture doctor)..."
"${INSTALL_DIR}/kapture" doctor || true
info ""
info "Done. If 'kapture' is not found, open a new shell or check that ${INSTALL_DIR} is on your PATH."
