#!/bin/sh
# Downloads the newest cmd release package for this host and installs it, when it is newer than the
# installed one (docs/SPEC.md §8, "Installing and updating"). Runs on its own: `cmd --update`
# fetches this file alone.
set -eu

usage() {
  cat <<'EOF'
Usage: update.sh [--bin-dir DIR] [--channel stable|nightly] [--force] [--no-link]

Downloads the newest cmd release for this host from GitHub and installs it into
DIR (default: $CMD_BIN_DIR, else ~/.local/bin) when it is newer than the
installed one.

  --bin-dir DIR      where to install
  --channel stable   newest release, or newest nightly while there is none (default)
  --channel nightly  newest release of any kind
  --force            install even when it is not newer
  --no-link          do not create the `command` link
EOF
}

fail() {
  echo "update.sh: $*" >&2
  exit 1
}

repo=${CMD_REPO:-Hawkynt/Cmd}
api=${CMD_RELEASES_API:-https://api.github.com/repos/$repo/releases?per_page=100}
download=${CMD_DOWNLOAD_URL:-https://github.com/$repo/releases/download}
bin_dir=${CMD_BIN_DIR:-$HOME/.local/bin}
channel=stable
force=0
link=1
while [ $# -gt 0 ]; do
  case $1 in
    --bin-dir)
      [ $# -ge 2 ] || { usage >&2; exit 2; }
      bin_dir=$2
      shift 2
      ;;
    --bin-dir=*) bin_dir=${1#*=}; shift ;;
    --channel)
      [ $# -ge 2 ] || { usage >&2; exit 2; }
      channel=$2
      shift 2
      ;;
    --channel=*) channel=${1#*=}; shift ;;
    --force) force=1; shift ;;
    --no-link) link=0; shift ;;
    -h | --help) usage; exit 0 ;;
    *) echo "update.sh: unknown option $1" >&2; usage >&2; exit 2 ;;
  esac
done
case $channel in
  stable | nightly) ;;
  *) fail "unknown channel $channel (stable, nightly)" ;;
esac

# The package of this host, named as the release workflow names it.
if [ -n "${CMD_PLATFORM:-}" ]; then
  platform=$CMD_PLATFORM
else
  case $(uname -s) in
    Linux) os=linux ;;
    Darwin) os=macos ;;
    *) os=$(uname -s | tr '[:upper:]' '[:lower:]') ;;
  esac
  case $(uname -m) in
    x86_64 | amd64) arch=x64 ;;
    arm64 | aarch64) arch=arm64 ;;
    *) arch=$(uname -m) ;;
  esac
  platform=$os-$arch
fi
case $platform in
  linux-x64 | macos-x64 | macos-arm64) ;;
  *) fail "No release package for $platform; build it with cmd --update-from-source." ;;
esac
asset=cmd-$platform.tar.gz

if command -v curl >/dev/null 2>&1; then
  fetch() { curl -fsSL -o "$2" "$1"; }
elif command -v wget >/dev/null 2>&1; then
  fetch() { wget -q -O "$2" "$1"; }
else
  fail "neither curl nor wget is installed."
fi

cache=${XDG_CACHE_HOME:-$HOME/.cache}/cmd
mkdir -p "$cache"
work=$(mktemp -d "$cache/update.XXXXXX")
staged=
trap 'rm -rf "$work"; [ -z "$staged" ] || rm -f "$staged"' EXIT

fetch "$api" "$work/releases.json" || fail "cannot read the release list ($api)."

# The API lists the newest release first. One line per field: "T tag", then "P true|false".
tag=$(tr ',' '\n' <"$work/releases.json" |
  sed -n -e 's/.*"tag_name": *"\([^"]*\)".*/T \1/p' \
    -e 's/.*"prerelease": *true.*/P true/p' \
    -e 's/.*"prerelease": *false.*/P false/p' |
  awk -v channel="$channel" '
    $1 == "T" { tag = $2 }
    $1 == "P" {
      if (newest == "") newest = tag
      if (stable == "" && $2 == "false") stable = tag
    }
    END { print (channel == "stable" && stable != "" ? stable : newest) }')
[ -n "$tag" ] || fail "there is no release yet."

release_date=$(printf '%s' "$tag" | tr -cd '0-9' | cut -c1-8)
installed_tag=none
installed_date=00000000
if [ -f "$bin_dir/.cmd-release" ]; then
  installed_tag=$(sed -n 's/^tag=//p' "$bin_dir/.cmd-release")
  installed_date=$(sed -n 's/^date=//p' "$bin_dir/.cmd-release")
fi
if [ "$force" = 0 ] && [ -x "$bin_dir/cmd" ] && [ "${release_date:-0}" -le "${installed_date:-0}" ]; then
  echo "cmd is up to date ($installed_tag)."
  exit 0
fi

echo "Downloading $asset of $tag ..."
fetch "$download/$tag/$asset" "$work/$asset" || fail "cannot download $asset of $tag."
mkdir "$work/package"
tar -xzf "$work/$asset" -C "$work/package"
"$work/package/cmd" --version >/dev/null 2>&1 || fail "the downloaded cmd does not run on this host."

# Copy beside the target, then rename: a running cmd can replace itself.
mkdir -p "$bin_dir"
staged="$bin_dir/.cmd.new.$$"
cp "$work/package/cmd" "$staged"
chmod 755 "$staged"
mv -f "$staged" "$bin_dir/cmd"
if [ "$link" = 1 ]; then ln -sf cmd "$bin_dir/command"; fi
printf 'tag=%s\ndate=%s\n' "$tag" "$release_date" >"$bin_dir/.cmd-release"

echo "Installed cmd ($tag) to $bin_dir/cmd"
case ":$PATH:" in
  *":$bin_dir:"*) ;;
  *) echo "Note: $bin_dir is not on PATH." ;;
esac
