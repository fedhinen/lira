#!/bin/sh
# Uso: scripts/bundle.sh <bin>   (lira | lira-rec)
# Arma target/bundle/<Nombre>.app con Info.plist y lo firma ad-hoc.
set -eu
bin="${1:?uso: scripts/bundle.sh <bin>}"
root="$(cd "$(dirname "$0")/.." && pwd)"
case "$bin" in
  lira) name="Lira"; id="dev.lira.app" ;;
  *) name="$bin"; id="dev.lira.${bin#lira-}" ;;
esac
version="$(sed -n 's/^version = "\(.*\)"/\1/p' "$root/Cargo.toml" | head -1)"

cargo build --release --manifest-path "$root/Cargo.toml" --bin "$bin"

app="$root/target/bundle/$name.app"
rm -rf "$app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp "$root/bundle/Lira.icns" "$app/Contents/Resources/Lira.icns"
cp "$root/target/release/$bin" "$app/Contents/MacOS/$bin"
sed -e "s/__ID__/$id/" -e "s/__NAME__/$name/" -e "s/__EXE__/$bin/" -e "s/__VERSION__/$version/g" \
  "$root/bundle/Info.plist" > "$app/Contents/Info.plist"
codesign --force --sign - "$app"
echo "$app"
