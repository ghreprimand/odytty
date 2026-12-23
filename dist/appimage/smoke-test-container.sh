#!/bin/sh
# Runs inside a clean Ubuntu container (release workflow):
#
#   docker run --rm -v "$PWD:/w:ro" ubuntu:<release> \
#     sh /w/dist/appimage/smoke-test-container.sh <run|run-host-xkb> \
#     /w/odytty-<version>-x86_64.AppImage
#
# Installs only Xvfb, a software Vulkan driver (lavapipe), and the libraries the
# AppImage deliberately leaves to the host (see HOST_PROVIDED in smoke-test.sh).
# It installs libxkbcommon0 (the core library every desktop has) but no Xcursor
# or XInput package, so the AppImage can only start by using the copies it
# bundles. libxkbcommon-x11 is installed for run-host-xkb and left out for run.
# smoke-test.sh refuses to start if the host does not match the mode.
#
# Use an Ubuntu release newer than the build host as well as the build host's
# own: a bundled library that does not match the host's libxkbcommon starts
# normally on the release it was built on and crashes on a newer one.
set -eu
mode="$1"
case "$mode" in
  run) xkb_x11="" ;;
  run-host-xkb) xkb_x11="libxkbcommon-x11-0" ;;
  *) echo "unknown mode: $mode" >&2; exit 2 ;;
esac
export DEBIAN_FRONTEND=noninteractive
apt-get update -qq
apt-get install -y -qq --no-install-recommends \
  xvfb xauth libx11-6 libxkbcommon0 libfontconfig1 libfreetype6 libvulkan1 \
  mesa-vulkan-drivers ca-certificates $xkb_x11 >/dev/null
exec bash /w/dist/appimage/smoke-test.sh "$mode" "$2"
