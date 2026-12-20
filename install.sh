#!/bin/sh
# Builds cmd from this checkout and installs it (docs/SPEC.md §8, "Installing and updating").
set -eu

usage() {
  cat <<'EOF'
Usage: ./install.sh [--bin-dir DIR] [--no-link]

Builds cmd from this checkout (cargo build --release) and installs it into DIR
(default: $CMD_BIN_DIR, else ~/.local/bin), with a `command` link beside it for
the COMMAND.COM dialect.

  --bin-dir DIR  where to install
  --no-link      do not create the `command` link
EOF
}

bin_dir=${CMD_BIN_DIR:-$HOME/.local/bin}
link=1
while [ $# -gt 0 ]; do
  case $1 in
    --bin-dir)
      [ $# -ge 2 ] || { usage >&2; exit 2; }
      bin_dir=$2
      shift 2
      ;;
    --bin-dir=*) bin_dir=${1#*=}; shift ;;
    --no-link) link=0; shift ;;
    -h | --help) usage; exit 0 ;;
    *) echo "install.sh: unknown option $1" >&2; usage >&2; exit 2 ;;
  esac
done

root=$(cd "$(dirname "$0")" && pwd)
command -v cargo >/dev/null 2>&1 || {
  echo "install.sh: cargo is not installed (https://rustup.rs)." >&2
  exit 1
}

echo "Building cmd in $root ..."
(cd "$root" && cargo build --release --locked -p cmd)
built=${CARGO_TARGET_DIR:-$root/target}/release/cmd

if git -C "$root" rev-parse --git-dir >/dev/null 2>&1; then
  tag=source-$(git -C "$root" rev-parse --short HEAD)
  date=$(git -C "$root" log -1 --format=%cd --date=format:%Y%m%d)
else
  tag=source
  date=00000000
fi

# Copy beside the target, then rename: a running cmd can replace itself.
mkdir -p "$bin_dir"
staged="$bin_dir/.cmd.new.$$"
trap 'rm -f "$staged"' EXIT
cp "$built" "$staged"
chmod 755 "$staged"
mv -f "$staged" "$bin_dir/cmd"
if [ "$link" = 1 ]; then ln -sf cmd "$bin_dir/command"; fi
printf 'tag=%s\ndate=%s\n' "$tag" "$date" >"$bin_dir/.cmd-release"

echo "Installed cmd ($tag) to $bin_dir/cmd"
case ":$PATH:" in
  *":$bin_dir:"*) ;;
  *) echo "Note: $bin_dir is not on PATH." ;;
esac
