#!/bin/sh
# kapture release script.
#
# Usage:
#   ./scripts/release.sh <version> [--dry-run]
#   ./scripts/release.sh --dry-run <version>
#
# Automates the version bump + checks + commit + tag + push steps of the
# release procedure (see .team/developer/notes.md). Watching the Actions
# run and the post-release upgrade/install tests remain manual.
#
# Examples:
#   ./scripts/release.sh --dry-run 1.1.0   # preview, change nothing
#   ./scripts/release.sh 1.1.0             # bump, check, commit, tag, push

set -eu

DRY_RUN=0
VERSION=""

for arg in "$@"; do
    case "$arg" in
        --dry-run)
            DRY_RUN=1
            ;;
        -h|--help)
            printf '%s\n' "Usage: $0 <version> [--dry-run]"
            exit 0
            ;;
        -*)
            printf '%s\n' "error: unknown option: $arg" >&2
            exit 2
            ;;
        *)
            if [ -n "$VERSION" ]; then
                printf '%s\n' "error: unexpected extra argument: $arg" >&2
                exit 2
            fi
            VERSION="$arg"
            ;;
    esac
done

if [ -z "$VERSION" ]; then
    printf '%s\n' "error: the target version is required (example: $0 1.1.0)" >&2
    exit 2
fi

# Run from the repository root regardless of the caller's directory.
SCRIPT_DIR=$(CDPATH='' cd -- "$(dirname -- "$0")" && pwd)
REPO_ROOT=$(dirname -- "$SCRIPT_DIR")
cd "$REPO_ROOT"

info() { printf '%s\n' "$*"; }
err() { printf '%s\n' "$*" >&2; }
fail() { err "error: $*"; exit 1; }

# Print a command, and execute it unless this is a dry run.
run() {
    printf '+ %s\n' "$*"
    if [ "$DRY_RUN" -eq 0 ]; then
        "$@"
    fi
}

# In dry-run mode, preflight problems are warnings; otherwise fatal.
preflight_fail() {
    if [ "$DRY_RUN" -eq 1 ]; then
        err "warning (dry-run): $*"
    else
        fail "$*"
    fi
}

valid_version() {
    _v="$1"
    _a=$(printf '%s' "$_v" | cut -d. -f1)
    _b=$(printf '%s' "$_v" | cut -d. -f2)
    _c=$(printf '%s' "$_v" | cut -d. -f3)
    for _part in "$_a" "$_b" "$_c"; do
        case "$_part" in
            ''|*[!0-9]*) return 1 ;;
        esac
    done
    # Reject extra dotted segments (f4 would differ from f3).
    [ "$(printf '%s' "$_v" | awk -F. '{print NF}')" = "3" ]
}

version_gt() {
    # True iff $1 > $2 (both already validated as X.Y.Z).
    _a1=$(printf '%s' "$1" | cut -d. -f1); _a2=$(printf '%s' "$1" | cut -d. -f2); _a3=$(printf '%s' "$1" | cut -d. -f3)
    _b1=$(printf '%s' "$2" | cut -d. -f1); _b2=$(printf '%s' "$2" | cut -d. -f2); _b3=$(printf '%s' "$2" | cut -d. -f3)
    [ "$_a1" -gt "$_b1" ] && return 0
    [ "$_a1" -lt "$_b1" ] && return 1
    [ "$_a2" -gt "$_b2" ] && return 0
    [ "$_a2" -lt "$_b2" ] && return 1
    [ "$_a3" -gt "$_b3" ]
}

# ---------------------------------------------------------------- preflight

branch=$(git branch --show-current)
[ "$branch" = "main" ] || preflight_fail "must be on main (currently: ${branch:-detached})"

if [ -n "$(git status --porcelain)" ]; then
    preflight_fail "working tree is dirty; commit or stash changes first"
fi

if [ "$DRY_RUN" -eq 0 ]; then
    git fetch --tags origin
else
    printf '%s\n' "+ git fetch --tags origin  # skipped in dry-run"
fi

counts=$(git rev-list --left-right --count HEAD...origin/main 2>/dev/null || printf '0 0')
ahead=$(printf '%s' "$counts" | awk '{print $1}')
behind=$(printf '%s' "$counts" | awk '{print $2}')
[ "$behind" = "0" ] || preflight_fail "main is behind origin/main by $behind; run 'git pull' first"
[ "$ahead" = "0" ] || preflight_fail "main is ahead of origin/main by $ahead; push main first"

current_version=$(grep -m1 '^version = ' Cargo.toml | cut -d'"' -f2)
valid_version "$VERSION" || fail "target version '$VERSION' is not X.Y.Z (digits and dots only)"
valid_version "$current_version" || fail "cannot parse current version from Cargo.toml ('$current_version')"
version_gt "$VERSION" "$current_version" \
    || fail "target version $VERSION is not greater than current version $current_version"

if git rev-parse -q --verify "refs/tags/v$VERSION" >/dev/null 2>&1; then
    preflight_fail "tag v$VERSION already exists locally"
fi
if [ "$DRY_RUN" -eq 0 ]; then
    if [ -n "$(git ls-remote --tags origin "refs/tags/v$VERSION")" ]; then
        fail "tag v$VERSION already exists on origin"
    fi
fi

# ------------------------------------------------------------ preview + ask

last_tag=$(git describe --tags --abbrev=0 --match 'v*' 2>/dev/null || true)
info ""
info "Release v$VERSION (current: $current_version)"
if [ -n "$last_tag" ]; then
    info "Commits since $last_tag:"
    git log --oneline "$last_tag..HEAD" | sed 's/^/  /'
else
    info "Commits in this release (no previous tag found):"
    git log --oneline | sed 's/^/  /'
fi
info ""
info "Files to update: Cargo.toml, Cargo.lock, install.sh, README.md"

if [ "$DRY_RUN" -eq 1 ]; then
    info "(dry-run: skipping confirmation prompt)"
else
    printf 'Type yes to release v%s: ' "$VERSION"
    read -r answer
    [ "$answer" = "yes" ] || fail "aborted"
fi

# --------------------------------------------------------------------- bump

info ""
info "Updating version strings to $VERSION..."
if [ "$DRY_RUN" -eq 1 ]; then
    printf '+ sed -i "s/^version = .*/version = \\"%s\\"/" Cargo.toml\n' "$VERSION"
    printf '+ sed -i "s/KAPTURE_VERSION:-.../KAPTURE_VERSION:-%s/" install.sh\n' "$VERSION"
    printf '+ sed -i "s|raw.githubusercontent.com/radvil/kapture/v%s/install.sh|raw.githubusercontent.com/radvil/kapture/v%s/install.sh|g" README.md\n' "$current_version" "$VERSION"
else
    sed -i "s/^version = \".*\"/version = \"$VERSION\"/" Cargo.toml
    sed -i "s/KAPTURE_VERSION:-[0-9.]*/KAPTURE_VERSION:-$VERSION/" install.sh
    sed -i "s|raw.githubusercontent.com/radvil/kapture/v${current_version}/install.sh|raw.githubusercontent.com/radvil/kapture/v${VERSION}/install.sh|g" README.md
fi

# -------------------------------------------------------------------- checks

run cargo build --workspace
run cargo fmt --all -- --check
run cargo clippy --workspace --all-targets -- -D warnings
run cargo build --workspace --release --locked

if [ "$DRY_RUN" -eq 0 ]; then
    built_version=$(./target/release/kapture --version | awk '{print $2}')
    [ "$built_version" = "$VERSION" ] \
        || fail "built binary reports version '$built_version', expected '$VERSION'"
    info "Built binary version OK ($built_version)"
fi

# ---------------------------------------------------------------- publishing

run git add Cargo.toml Cargo.lock install.sh README.md
run git commit -m "chore: bump version to $VERSION"
run git push origin main
run git tag -a "v$VERSION" -m "v$VERSION"
run git push origin "v$VERSION"

info ""
if [ "$DRY_RUN" -eq 1 ]; then
    info "Dry run complete; nothing was changed."
else
    info "Tagged v$VERSION and pushed. Watch the Actions Release workflow,"
    info "then verify the release assets and test 'kapture upgrade' / the curl"
    info "installer (see .team/developer/notes.md)."
fi
