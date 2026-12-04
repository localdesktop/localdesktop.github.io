#!/bin/bash
# Build the AndroLomiri APK for one distro flavor (see flavors/).
#   scripts/build-flavor.sh <trixie|forky|canary|resolute> [--release]
# The APK lands in dist/AndroLomiri-<flavor>.apk. Flavors have different package names, so all
# three can be installed on one device.
set -euo pipefail
cd "$(dirname "$0")/.."

flavor=${1:?usage: $0 <flavor> [--release]}
shift || true
file=flavors/$flavor.toml
[ -f "$file" ] || { echo "Unknown flavor '$flavor'. Available: $(ls flavors | sed 's/\.toml//' | tr '\n' ' ')" >&2; exit 1; }

value() { sed -n "s/^$1 = \"\(.*\)\"/\1/p" "$file"; }
package=$(value package)
label=$(value label)

# Each flavor names its finished icon; the adaptive-icon layers are derived from it.
icon_source=$(value icon_source)
[ -f "$icon_source" ] || { echo "$file: icon_source '$icon_source' does not exist" >&2; exit 1; }
icon_dir=assets/generated-icons/$flavor
icon_background=$(python3 scripts/make-icons.py "$icon_source" "$icon_dir")

# manifest.yaml is what xbuild reads. Render it for this flavor and put the committed one back
# afterwards, so a build never leaves the working tree dirty.
backup=$(mktemp)
cp manifest.yaml "$backup"
trap 'cp "$backup" manifest.yaml; rm -f "$backup"' EXIT
sed -e "s|@PACKAGE@|$package|" -e "s|@LABEL@|$label|" \
    -e "s|@ICON_BACKGROUND@|$icon_background|" \
    -e "s|@ICON_MONOCHROME@|$icon_dir/icon-monochrome.png|" -e "s|@ICON@|$icon_dir/icon.png|" \
    manifest.template.yaml > manifest.yaml

tweak-tool/build.sh

profile=debug
for arg in "$@"; do [ "$arg" = --release ] && profile=release; done

ANDROLOMIRI_FLAVOR=$flavor x build --platform android --arch arm64 --format apk "$@"

mkdir -p dist
if [ "$profile" = release ]; then
    apk=$(ls target/x/release/android/gradle/app/build/outputs/apk/release/*.apk | head -n1)
else
    apk=target/x/debug/android/gradle/app/build/outputs/apk/debug/app-debug.apk
fi
cp "$apk" "dist/AndroLomiri-$flavor.apk"
echo "Built dist/AndroLomiri-$flavor.apk ($package)"
