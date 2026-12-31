#!/bin/sh
set -eu

install_unvite() (
  case "$(uname -s)-$(uname -m)" in
    Darwin-arm64) target=aarch64-apple-darwin ;;
    Linux-x86_64) target=x86_64-unknown-linux-gnu ;;
    *) echo "No prebuilt binary for $(uname -sm). Build from source using Cargo." >&2; exit 1 ;;
  esac
  dir=${UNVITE_INSTALL_DIR:-"$HOME/.local/bin"}
  base=https://github.com/ducan-ne/unvite/releases
  if [ -n "${UNVITE_VERSION:-}" ]; then
    base="$base/download/v${UNVITE_VERSION#v}"
  else
    base="$base/latest/download"
  fi
  mkdir -p "$dir"
  tmp=$(mktemp -d "$dir/.unvite.XXXXXX")
  trap 'rm -rf "$tmp"' EXIT
  file="unvite-$target.bin"
  fetch() { curl -fsSL --proto '=https' --proto-redir '=https' --retry 3 "$base/$1" -o "$tmp/$1"; }
  fetch "$file"
  fetch "$file.sha256"
  expected=$(awk 'NR==1 {print $1}' "$tmp/$file.sha256")
  if command -v sha256sum >/dev/null; then
    actual=$(sha256sum < "$tmp/$file")
  else
    actual=$(shasum -a 256 < "$tmp/$file")
  fi
  if [ -z "$expected" ] || [ "${actual%% *}" != "$expected" ]; then
    echo "Checksum mismatch for $file" >&2
    exit 1
  fi
  chmod 755 "$tmp/$file"
  "$tmp/$file" --version
  mv -f "$tmp/$file" "$dir/unvite"
  echo "Installed $dir/unvite"
  case ":$PATH:" in
    *":$dir:"*) ;;
    *) printf 'Add this directory to your PATH: export PATH="%s:$PATH"\n' "$dir" ;;
  esac
)
install_unvite
