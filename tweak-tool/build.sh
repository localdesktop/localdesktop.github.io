#!/bin/bash
# Pack the Lomiri Tweak Tool into assets/lomiri-tweak-tool.tar.xz, laid out as it lands in the
# guest: the app in /opt/lomiri-tweak-tool, a launcher and a .desktop entry.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
stage=$(mktemp -d)
trap 'rm -rf "$stage"' EXIT

app=$stage/opt/lomiri-tweak-tool
mkdir -p "$app" "$stage/usr/local/bin" "$stage/usr/share/applications" "$stage/usr/share/icons/hicolor/scalable/apps"
cp -r "$here/lomiri_tweak_tool" "$here/qml" "$app/"
find "$app" -name __pycache__ -prune -exec rm -rf {} +
cp "$here/data/lomiri-tweak-tool.desktop" "$stage/usr/share/applications/"
cp "$here/data/lomiri-tweak-tool.svg" "$stage/usr/share/icons/hicolor/scalable/apps/"
cat > "$stage/usr/local/bin/lomiri-tweak-tool" <<'LAUNCHER'
#!/bin/sh
cd /opt/lomiri-tweak-tool && exec python3 -m lomiri_tweak_tool "$@"
LAUNCHER
chmod 755 "$stage/usr/local/bin/lomiri-tweak-tool"

tar -C "$stage" -cJf "$here/../assets/lomiri-tweak-tool.tar.xz" opt usr
echo "Wrote assets/lomiri-tweak-tool.tar.xz"
