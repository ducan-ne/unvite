#!/bin/sh
# Stage outside Cargo's Git package discovery so --git still builds the native CLI.
set -eu
cd "$(dirname "$0")"
version=$(sed -n 's/^version = "\(.*\)"$/\1/p' ../Cargo.toml)
test -n "$version"
dir=target/crate
mkdir -p "$dir/src"
cp src/main.rs "$dir/src/"
cp Cargo.lock ../LICENSE "$dir/"
sed "s/^version = .*/version = \"$version\"/" Cargo.toml.in > "$dir/Cargo.toml"
cd "$dir"
gh release view "v$version" --repo ducan-ne/unvite --json assets \
  --jq '.assets[] | select(.name == "unvite-aarch64-apple-darwin.bin" or .name == "unvite-x86_64-unknown-linux-gnu.bin") | [.digest, .name] | join("  ")' \
  | sed 's/^sha256://' | sort -k2 > checksums.txt
test "$(grep -Ec '^[0-9a-f]{64}  unvite-' checksums.txt)" -eq 2
cargo package --locked
