#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")"
root=$(realpath ../..)
out="$root/dist"
arch=$(dpkg --print-architecture)
version=${WD_VERSION:-$(awk '/^version:/ {split($2,v,/[+]/); print v[1]}' ../../app/pubspec.yaml)}
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
pkg="$work/pkg"
app="$work/AppDir"
for file in "$1/world_desktop" "$1/wd-doctor" "$1"/lib/*.so*; do
    links=$(ldd "$file")
    if grep -F 'not found' <<< "$links"; then exit 1; fi
done
mkdir -p "$pkg/opt" "$pkg/usr/bin" "$pkg/DEBIAN" "$out"
cp -a "$1" "$pkg/opt/world-desktop"
install -m755 launch "$pkg/opt/world-desktop/launch"
ln -s /opt/world-desktop/launch "$pkg/usr/bin/world-desktop"
ln -s /opt/world-desktop/wd-doctor "$pkg/usr/bin/wd-doctor"
install -Dm644 world-desktop.desktop "$pkg/usr/share/applications/world-desktop.desktop"
icon="$pkg/usr/share/pixmaps/world-desktop.png"
brand="$root/assets/branding"
install -Dm644 "$brand/512.png" "$icon"
theme="$pkg/usr/share/icons/hicolor"
for size in 16 24 32 48 64 128 256 512; do
    install -Dm644 "$brand/$size.png" "$theme/${size}x$size/apps/world-desktop.png"
done
install -Dm644 "$brand/world_desktop_icon.svg" "$theme/scalable/apps/world-desktop.svg"
# GTK's Wayland app ID must be a valid dotted GApplication ID.
alias=io.github.teri_farti.WorldDesktop.desktop
sed '/^Type=/a NoDisplay=true' world-desktop.desktop > "$pkg/usr/share/applications/$alias"
install -Dm644 world-desktop.service "$pkg/usr/lib/systemd/user/world-desktop.service"
install -Dm644 ../../drivers/linux-seat/worlddesktop.slice "$pkg/usr/lib/systemd/system/worlddesktop.slice"
install -Dm644 99-world-desktop-uinput.rules "$pkg/usr/lib/udev/rules.d/99-world-desktop-uinput.rules"
install -Dm644 ../../drivers/linux-seat/guest@.service.example "$pkg/usr/share/doc/world-desktop/guest@.service.example"
install -Dm644 ../../drivers/linux-seat/seat.env.example "$pkg/usr/share/doc/world-desktop/seat.env.example"
install -m755 postinst "$pkg/DEBIAN/postinst"
echo uinput > "$work/modules.conf"
install -Dm644 "$work/modules.conf" "$pkg/usr/lib/modules-load.d/world-desktop.conf"
mkdir "$work/debian"
cat > "$work/debian/control" <<'EOF'
Source: world-desktop
Section: net
Priority: optional
Maintainer: World Desktop <build@localhost>

Package: world-desktop
Architecture: any
Description: World Desktop host and client
EOF
deps=$(cd "$work" && dpkg-shlibdeps -O -l"$pkg/opt/world-desktop/lib" -xworld-desktop \
    "$1/world_desktop" "$1/wd-doctor" "$1/lib/libwd_ffi.so" --ignore-missing-info)
runtime="ffmpeg zenity udev kmod passwd libsecret-tools pipewire-bin pulseaudio-utils dbus-daemon gstreamer1.0-tools gstreamer1.0-plugins-base gstreamer1.0-plugins-good gstreamer1.0-pipewire python3-xlib xwayland grim adb"
optional="pipewire-pulse wireplumber sway weston gamescope gnome-keyring mesa-va-drivers vainfo"
cat > "$pkg/DEBIAN/control" <<EOF
Package: world-desktop
Version: $version
Architecture: $arch
Maintainer: World Desktop <build@localhost>
Depends: ${deps#shlibs:Depends=}, ${runtime// /, }
Recommends: ${optional// /, }
Description: World Desktop host and client
EOF
dpkg-deb --root-owner-group --build "$pkg" "$out/world-desktop-${version}-$arch.deb"

mkdir -p "$app/usr"
cp -a "$pkg/opt/world-desktop" "$app/usr/bin"
# Reuse the runner's actual library package names for this architecture.
{
    printf '%s\n' ${runtime} ${optional}
    echo "${deps#shlibs:Depends=}" | tr ',' '\n' | awk '{print $1}'
} | sort -u > "$app/usr/bin/packages.txt"
ln -s launch "$app/usr/bin/world-desktop"
cp world-desktop.desktop "$icon" "$app/"
cp "$icon" "$app/.DirIcon"
mkdir -p "$app/usr/share"
cp -a "$pkg/usr/share/icons" "$pkg/usr/share/applications" --target-directory="$app/usr/share"
ln -s usr/bin/launch "$app/AppRun"
export VERSION="$version"
export ARCH=$(uname -m) APPIMAGE_EXTRACT_AND_RUN=1
appimagetool "$app" "$out/WorldDesktop-$version-$arch.AppImage"
