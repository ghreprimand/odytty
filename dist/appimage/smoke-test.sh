#!/usr/bin/env bash
# Smoke tests for a built OdyTTY AppImage.
#
# Usage:
#   dist/appimage/smoke-test.sh audit <AppImage>
#   dist/appimage/smoke-test.sh run   <AppImage>
#   dist/appimage/smoke-test.sh run-host-xkb <AppImage>
#
# `--version` exits before any windowing code, so it cannot see a library that
# the binary loads with dlopen at startup (winit loads xkbcommon-x11, Xlib,
# Xcursor, and XInput at runtime; linuxdeploy follows ELF NEEDED entries only).
# These modes close that gap:
#
#   audit  Extracts the AppImage and lists every shared-library name the shipped
#          binary can load. Each name must be classified below as bundled (and
#          then must exist in the AppImage), part of the xkbcommon pair, or
#          provided by the host. An unclassified name fails: a dependency bump
#          that adds a dlopen'd library has to be decided on purpose. Also
#          checks that a Wayland start picks the host's libxkbcommon. Needs no
#          display and no GPU.
#
#   run    Starts the AppImage under Xvfb with an X11-only environment and
#          requires the process to still be alive after a few seconds, with both
#          xkbcommon libraries loaded from the AppImage. Run it on a host that
#          lacks every bundled library and libxkbcommon-x11 (the release
#          workflow uses clean Ubuntu containers with only xvfb, a software
#          Vulkan driver, and the host-provided libraries below). It refuses
#          to start otherwise, so a pass cannot come from the host's copy.
#
#   run-host-xkb  The same on a host that has libxkbcommon-x11: both xkbcommon
#          libraries must then come from the host.
#
# All modes extract with the AppImage's own `--appimage-extract`, so no FUSE
# is needed.
set -euo pipefail

# Loaded with dlopen and shipped inside the AppImage. Must match
# BUNDLED_DLOPEN_LIBS in build-appimage.sh.
BUNDLED=(
  libXcursor.so.1
  libXi.so.6
)

# Always loaded from one release: both from the host, or both from usr/x11/lib
# on an X11 host without libxkbcommon-x11 (see AppRun). Must match X11_XKB_PAIR
# in build-appimage.sh.
X11_PAIR=(
  libxkbcommon.so.0
  libxkbcommon-x11.so.0
)

# Provided by the host on purpose: glibc and the compiler runtime; the display
# server client libraries (X11/xcb and Wayland) of whichever session is in use;
# the graphics loaders (the driver stack must match the user's GPU); fontconfig
# and freetype (on the linuxdeploy exclude list); and libdbus, which only the
# native file-dialog portal path loads and which fails soft when absent.
HOST_PROVIDED=(
  libc.so.6
  libm.so.6
  libgcc_s.so.1
  libX11.so.6
  libX11-xcb.so.1
  libxcb.so.1
  libwayland-client.so.0
  libwayland-egl.so.1
  libvulkan.so.1
  libEGL.so.1
  libfontconfig.so.1
  libfreetype.so.6
  libdbus-1.so.3
)

die() { echo "FAIL: $*" >&2; exit 1; }

in_list() { # name list...
  local needle="$1" item
  shift
  for item in "$@"; do [ "$item" = "$needle" ] && return 0; done
  return 1
}

mode="${1:-}"
image="${2:-}"
if [ -z "$mode" ] || [ -z "$image" ]; then
  die "usage: $0 audit|run|run-host-xkb <AppImage>"
fi
[ -f "$image" ] || die "missing AppImage: $image"

WORK="$(mktemp -d)"
trap 'kill ${APP_PID:-} ${XVFB_PID:-} 2>/dev/null || true; rm -rf "$WORK"' EXIT
cp "$image" "$WORK/odytty.AppImage"
chmod +x "$WORK/odytty.AppImage"
(cd "$WORK" && ./odytty.AppImage --appimage-extract >/dev/null)
ROOT="$WORK/squashfs-root"
BIN="$ROOT/usr/bin/odytty"
[ -x "$BIN" ] || die "no usr/bin/odytty in the extracted AppImage"

audit() {
  local names name missing=0 unknown=0 stub
  # Versioned sonames only: the unversioned names are fallbacks of the same
  # libraries and never the only way to load one. The length bound keeps the
  # match from swallowing the long run of Xlib symbol names that sits next to
  # one of the names in the read-only data.
  names="$(grep -a -o -E 'lib[A-Za-z0-9_+-]{1,40}\.so(\.[0-9]+)+' "$BIN" | sort -u)"
  [ -n "$names" ] || die "found no library names in the binary (audit is broken)"
  echo "library names in the binary:"
  while IFS= read -r name; do
    if in_list "$name" "${BUNDLED[@]}"; then
      if [ -e "$ROOT/usr/lib/$name" ]; then
        echo "  bundled   $name"
      else
        echo "  MISSING   $name (classified as bundled but absent from the AppImage)"
        missing=1
      fi
    elif in_list "$name" "${X11_PAIR[@]}"; then
      echo "  pair      $name"
    elif in_list "$name" "${HOST_PROVIDED[@]}"; then
      echo "  host      $name"
    else
      echo "  UNKNOWN   $name"
      unknown=1
    fi
  done <<<"$names"
  for name in "${X11_PAIR[@]}"; do
    [ ! -e "$ROOT/usr/lib/$name" ] || die "$name is in usr/lib, where it would mix with the host's half of the pair"
    [ -f "$ROOT/usr/x11/lib/$name" ] || die "$name is missing from usr/x11/lib"
  done
  cmp -s "$BIN" "$ROOT/usr/x11/bin/odytty" || die "usr/x11/bin/odytty is not the same binary as usr/bin/odytty"
  # Every bundled library must also be something the binary actually loads, so
  # a stale entry cannot hide behind a passing audit.
  for name in "${BUNDLED[@]}" "${X11_PAIR[@]}"; do
    grep -a -q -F "$name" "$BIN" || die "$name is classified as bundled but the binary never loads it; update the lists"
  done
  [ "$unknown" = 0 ] || die "unclassified library names above: bundle them or add them to HOST_PROVIDED with a reason (here and in build-appimage.sh)"
  [ "$missing" = 0 ] || die "bundled libraries are missing from the AppImage"
  # A Wayland start must never pick the bundled pair, whatever the host has.
  stub="$WORK/stub"
  mkdir -p "$stub/usr/bin" "$stub/usr/x11/bin"
  cp "$ROOT/AppRun" "$stub/AppRun"
  printf '#!/bin/sh\necho host\n' >"$stub/usr/bin/odytty"
  printf '#!/bin/sh\necho bundled\n' >"$stub/usr/x11/bin/odytty"
  chmod +x "$stub/usr/bin/odytty" "$stub/usr/x11/bin/odytty"
  [ "$(env -u WAYLAND_SOCKET DISPLAY=:97 WAYLAND_DISPLAY=wayland-0 "$stub/AppRun")" = host ] ||
    die "a Wayland start does not use the host's libxkbcommon"
  echo "PASS: dlopen audit"
}

host_provides() { # soname
  { /sbin/ldconfig -p 2>/dev/null || ldconfig -p 2>/dev/null; } |
    awk -v n="$1" '$1 == n { f = 1 } END { exit !f }'
}

run() { # bundled|host: where both xkbcommon libraries must come from
  local pair="$1" name found=0 status path
  for name in "${BUNDLED[@]}"; do
    if host_provides "$name"; then
      echo "host provides $name" >&2
      found=1
    fi
  done
  [ "$found" = 0 ] || die "the host provides bundled libraries, so this run would not prove the bundle; use a clean host or container"
  if [ "$pair" = host ]; then
    host_provides libxkbcommon-x11.so.0 || die "run-host-xkb needs a host with libxkbcommon-x11"
  elif host_provides libxkbcommon-x11.so.0; then
    die "run needs a host without libxkbcommon-x11; use run-host-xkb"
  fi
  command -v Xvfb >/dev/null 2>&1 || die "Xvfb is required for the run modes"

  export DISPLAY=:97
  export HOME="$WORK/home" XDG_RUNTIME_DIR="$WORK/xdg"
  mkdir -p "$HOME" "$XDG_RUNTIME_DIR"
  chmod 700 "$XDG_RUNTIME_DIR"
  unset WAYLAND_DISPLAY WAYLAND_SOCKET
  Xvfb "$DISPLAY" -screen 0 1280x800x24 >"$WORK/xvfb.log" 2>&1 &
  XVFB_PID=$!
  sleep 2
  kill -0 "$XVFB_PID" 2>/dev/null || die "Xvfb did not start: $(cat "$WORK/xvfb.log")"

  # A healthy start is still running after the wait. Any earlier exit is a
  # startup failure; the output is printed either way.
  "$ROOT/AppRun" >"$WORK/run.log" 2>&1 &
  APP_PID=$!
  sleep 12
  if kill -0 "$APP_PID" 2>/dev/null; then
    status=running
    cat "/proc/$APP_PID/maps" >"$WORK/maps"
    tr '\0' '\n' <"/proc/$APP_PID/environ" >"$WORK/environ"
    kill "$APP_PID" 2>/dev/null || true
    wait "$APP_PID" 2>/dev/null || true
  else
    status=0
    wait "$APP_PID" || status=$?
  fi
  APP_PID=
  grep -v '^ *[0-9]*: ' "$WORK/run.log" | head -n 30 || true
  [ "$status" = running ] || die "the AppImage exited early with status $status instead of staying up"
  if grep -q -E 'could not be loaded|PANIC' "$WORK/run.log"; then
    die "the run log reports a missing library or a panic"
  fi

  # Both xkbcommon libraries must be loaded, and from the same place.
  for name in "${X11_PAIR[@]}"; do
    path="$(awk -v n="/${name%.so.*}.so." 'index($6, n) { print $6; exit }' "$WORK/maps")"
    echo "loaded: ${path:-$name NOT LOADED}"
    case "$pair:$path" in
      *:) die "$name was not loaded" ;;
      "bundled:$ROOT/usr/x11/lib/"*) ;;
      "host:$ROOT/"*) die "$name came from the AppImage instead of the host" ;;
      host:*) ;;
      *) die "$name did not come from the bundled pair" ;;
    esac
  done
  # Shells inherit this environment.
  if grep -E '^LD_' "$WORK/environ"; then
    die "the AppImage sets loader variables that would leak into shells"
  fi
  echo "PASS: AppImage stayed up under X11 with the $pair xkbcommon pair"
}

case "$mode" in
  audit) audit ;;
  run) run bundled ;;
  run-host-xkb) run host ;;
  *) die "unknown mode: $mode" ;;
esac
