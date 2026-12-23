#!/usr/bin/env bash
# Build an x86_64 AppImage for OdyTTY.
#
# Usage:
#   dist/appimage/build-appimage.sh [version]
#
# If [version] is omitted it is read from Cargo.toml. The release binary is
# built if target/release/odytty is missing. The finished AppImage is written
# to the repository root under alias and version-pinned names, together with
# odytty-x86_64.AppImage.zsync for the alias.
#
# Tooling: linuxdeploy (plus its appimage output plugin) does the dependency
# bundling. linuxdeploy ships a default exclude list that deliberately leaves
# the graphics stack on the host - libvulkan, libGL, the X11/Wayland client
# libs, and glibc are NOT bundled - so the AppImage uses the host Mesa/Vulkan
# ICD rather than carrying a driver that would mismatch the user's GPU. That is
# the documented AppImage caveat: the host must provide a working Vulkan driver.
#
# dlopen'd libraries are invisible to linuxdeploy: it follows ELF NEEDED entries
# only, but winit loads the xkbcommon and X11 input/cursor libraries at runtime
# (xkbcommon-dl / x11-dl), so an AppImage built from ldd alone panics at startup
# on an X11 host that lacks libxkbcommon-x11 ("Library libxkbcommon-x11.so could
# not be loaded"). BUNDLED_DLOPEN_LIBS and X11_XKB_PAIR below are deployed
# explicitly; a missing one fails the build instead of shipping a bundle that
# dies on a minimal host.
# dist/appimage/smoke-test.sh audits the shipped binary's dlopen set against the
# same classification (bundled vs host-provided) and fails on any unclassified
# name, so a dependency bump that adds a dlopen'd library cannot slip through.
#
# No FUSE is required: APPIMAGE_EXTRACT_AND_RUN=1 makes the tools and the
# nested appimagetool self-extract instead of mounting, which is what CI needs.
#
# Local overrides must be byte-identical to the pinned release assets:
#   LINUXDEPLOY=/path/to/linuxdeploy-x86_64.AppImage
#   LINUXDEPLOY_PLUGIN_APPIMAGE=/path/to/linuxdeploy-plugin-appimage-x86_64.AppImage
set -euo pipefail

ARCH=x86_64
ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
cd "$ROOT"

VERSION="${1:-$(bash .github/scripts/manifest-version.sh)}"
if [ -z "$VERSION" ]; then
  echo "error: could not determine version" >&2
  exit 1
fi
echo "Building OdyTTY AppImage v$VERSION ($ARCH)"

BIN=target/release/odytty
if [ ! -x "$BIN" ]; then
  echo "==> building release binary"
  cargo build --release --locked
fi

WORK="$(mktemp -d)"
trap 'rm -rf "$WORK"' EXIT
APPDIR="$WORK/AppDir"
mkdir -p "$APPDIR/usr/share/metainfo" "$APPDIR/usr/share/icons/hicolor"

# Pre-seed AppDir with AppStream metadata and the full hicolor icon set so the
# AppImage carries proper desktop integration metadata, not just one icon.
cp dist/linux/io.unfinished_works.odytty.metainfo.xml \
  "$APPDIR/usr/share/metainfo/"
cp -a dist/icons/hicolor/. "$APPDIR/usr/share/icons/hicolor/"
# Licence and notice texts, including the bundled fonts' licences.
mkdir -p "$APPDIR/usr/share/licenses/odytty"
cp LICENSE NOTICE THIRD-PARTY-LICENSES "$APPDIR/usr/share/licenses/odytty/"
bash dist/install-font-licenses.sh "$APPDIR/usr/share/licenses/odytty/fonts"

# Verified immutable upstream release inputs. Do not substitute the mutable
# `continuous` channel: these checksums are the verification boundary before either
# downloaded AppImage receives execute permission.
LINUXDEPLOY_URL="https://github.com/linuxdeploy/linuxdeploy/releases/download/1-alpha-20251107-1/linuxdeploy-$ARCH.AppImage"
LINUXDEPLOY_SHA256="c20cd71e3a4e3b80c3483cef793cda3f4e990aca14014d23c544ca3ce1270b4d"
PLUGIN_URL="https://github.com/linuxdeploy/linuxdeploy-plugin-appimage/releases/download/1-alpha-20250213-1/linuxdeploy-plugin-appimage-$ARCH.AppImage"
PLUGIN_SHA256="992d502a248e14ab185448ddf6f6e7d25558cb84d4623c354c3af350c25fccb3"

verify_and_enable() { # path expected-sha256 label
  local actual
  [ -f "$1" ] || { echo "error: missing $3 at $1" >&2; exit 1; }
  [ ! -L "$1" ] || { echo "error: refusing symlinked $3" >&2; exit 1; }
  actual="$(sha256sum "$1" | awk '{print $1}')"
  [ "$actual" = "$2" ] || {
    echo "error: $3 checksum mismatch" >&2
    exit 1
  }
  chmod 0755 "$1"
}

fetch_verified() { # url expected-sha256 dest label
  local tmp="$3.download"
  command -v curl >/dev/null 2>&1 || {
    echo "error: curl is required to fetch verified AppImage tooling" >&2
    exit 1
  }
  rm -f "$tmp"
  curl --fail --location --silent --show-error \
    --proto '=https' --proto-redir '=https' \
    -o "$tmp" "$1"
  verify_and_enable "$tmp" "$2" "$4"
  mv "$tmp" "$3"
}

LD="${LINUXDEPLOY:-$WORK/linuxdeploy-$ARCH.AppImage}"
if [ -n "${LINUXDEPLOY:-}" ]; then
  verify_and_enable "$LD" "$LINUXDEPLOY_SHA256" "linuxdeploy"
else
  echo "==> downloading pinned linuxdeploy"
  fetch_verified "$LINUXDEPLOY_URL" "$LINUXDEPLOY_SHA256" "$LD" "linuxdeploy"
fi

PLUGIN="${LINUXDEPLOY_PLUGIN_APPIMAGE:-$WORK/linuxdeploy-plugin-appimage-$ARCH.AppImage}"
if [ -n "${LINUXDEPLOY_PLUGIN_APPIMAGE:-}" ]; then
  verify_and_enable "$PLUGIN" "$PLUGIN_SHA256" "linuxdeploy appimage plugin"
else
  echo "==> downloading pinned linuxdeploy appimage plugin"
  fetch_verified "$PLUGIN_URL" "$PLUGIN_SHA256" "$PLUGIN" "linuxdeploy appimage plugin"
fi
export APPIMAGE_EXTRACT_AND_RUN=1
export VERSION
# Build under the durable alias: appimagetool writes that name into both the
# Filename and relative URL fields of its generated zsync control file.
export OUTPUT="odytty-$ARCH.AppImage"
export LDAI_OUTPUT="$OUTPUT"
export LDAI_UPDATE_INFORMATION="gh-releases-zsync|ghreprimand|odytty|latest|odytty-x86_64.AppImage.zsync"
# The pinned 1-alpha-20250213-1 plugin maps LDAI_UPDATE_INFORMATION to -u.
# Refuse stale outputs as evidence of successful generation.
rm -f "$OUTPUT" "$OUTPUT.zsync"

# Libraries the binary loads with dlopen at runtime that are bundled because
# the host may lack them. Keep both lists in sync with the classification in
# dist/appimage/smoke-test.sh (the smoke test fails if they diverge from what
# the binary actually loads). libXcursor and libXi can be mixed with a host
# libX11 of another release: each is a separate project that uses the stable
# libX11 interface, and libX11 is never bundled.
BUNDLED_DLOPEN_LIBS=(
  libXcursor.so.1
  libXi.so.6
)

# libxkbcommon and libxkbcommon-x11 are built from one source and share private
# structures, so a bundled libxkbcommon-x11 with a newer host libxkbcommon
# crashes at startup. They are deployed only as a pair, in usr/x11/lib, for an
# X11 start on a host without libxkbcommon-x11. Every other start uses the
# host's copies: a bundled libxkbcommon from this older release could fail to
# compile a newer compositor keymap on Wayland. dist/appimage/AppRun chooses.
X11_XKB_PAIR=(
  libxkbcommon.so.0
  libxkbcommon-x11.so.0
)

# Resolve a soname to the build host's file path (linuxdeploy --library takes a
# path). A missing library is a build error, never a silent omission.
resolve_soname() {
  local soname="$1" path
  path="$( { /sbin/ldconfig -p 2>/dev/null || ldconfig -p 2>/dev/null; } |
    awk -v n="$soname" '$1 == n && /x86-64/ { print $NF; exit }')"
  if [ -z "$path" ] || [ ! -f "$path" ]; then
    echo "error: cannot find $soname on the build host (install its runtime package)" >&2
    exit 1
  fi
  # Return the soname-named path unresolved: linuxdeploy deploys a symlinked
  # path under that name, while the resolved real file would land as
  # libfoo.so.N.M.P and dlopen("libfoo.so.N") would not find it.
  printf '%s\n' "$path"
}

# linuxdeploy also deploys what each library needs. For libxkbcommon-x11 that
# includes libxcb-xkb, which is wanted, and libxkbcommon, which must not reach
# usr/lib; the pair is moved into place after this step.
LIBRARY_ARGS=(--exclude-library libxkbcommon.so.0)
for soname in "${BUNDLED_DLOPEN_LIBS[@]}" libxkbcommon-x11.so.0; do
  LIBRARY_ARGS+=(--library "$(resolve_soname "$soname")")
done

echo "==> bundling with linuxdeploy"
"$LD" --appimage-extract-and-run \
  --appdir "$APPDIR" \
  --executable "$BIN" \
  "${LIBRARY_ARGS[@]}" \
  --desktop-file dist/linux/io.unfinished_works.odytty.desktop \
  --icon-file dist/icons/hicolor/256x256/apps/io.unfinished_works.odytty.png

# Lay out the X11 fallback: the same binary under usr/x11/bin, whose
# $ORIGIN/../lib is usr/x11/lib. That directory holds the xkbcommon pair and
# links to everything else in usr/lib. The hard link adds no size.
X11_LIB="$APPDIR/usr/x11/lib"
mkdir -p "$APPDIR/usr/x11/bin" "$X11_LIB"
ln "$APPDIR/usr/bin/odytty" "$APPDIR/usr/x11/bin/odytty"
mv "$APPDIR/usr/lib/libxkbcommon-x11.so.0" "$X11_LIB/"
XKB_CORE="$(resolve_soname libxkbcommon.so.0)"
install -m 0644 "$XKB_CORE" "$X11_LIB/libxkbcommon.so.0"
for lib in "$APPDIR"/usr/lib/*.so*; do
  ln -s "../../lib/${lib##*/}" "$X11_LIB/${lib##*/}"
done
# linuxdeploy leaves AppRun as a symlink to the binary; remove it first so that
# the copy does not write through the link.
rm -f "$APPDIR/AppRun"
install -m 0755 dist/appimage/AppRun "$APPDIR/AppRun"

# Each explicitly deployed library must have landed in the AppDir under its
# soname (linuxdeploy renames nothing, but verify rather than assume), and
# neither half of the xkbcommon pair may be where the default start finds it.
for soname in "${BUNDLED_DLOPEN_LIBS[@]}"; do
  if [ ! -e "$APPDIR/usr/lib/$soname" ]; then
    echo "error: $soname was not bundled into the AppDir" >&2
    exit 1
  fi
done
for soname in "${X11_XKB_PAIR[@]}"; do
  if [ ! -f "$X11_LIB/$soname" ]; then
    echo "error: $soname was not bundled into usr/x11/lib" >&2
    exit 1
  fi
  if [ -e "$APPDIR/usr/lib/$soname" ]; then
    echo "error: $soname is in usr/lib; it must be in usr/x11/lib only" >&2
    exit 1
  fi
done

# Run the output plugin directly, after the layout above. It needs zsyncmake
# from the host to write the .zsync file.
echo "==> building the AppImage"
"$PLUGIN" --appimage-extract-and-run --appdir "$APPDIR"

# The plugin writes OUTPUT into the cwd (repo root).
if [ ! -f "$OUTPUT" ]; then
  echo "error: expected $OUTPUT was not produced" >&2
  exit 1
fi
chmod +x "$OUTPUT"
PINNED="odytty-$VERSION-$ARCH.AppImage"
cp "$OUTPUT" "$PINNED"
python3 scripts/appimage-update.py "$OUTPUT" "$OUTPUT.zsync" "$PINNED"
echo "==> built $OUTPUT, $PINNED, and $OUTPUT.zsync"
ls -lh "$OUTPUT" "$PINNED" "$OUTPUT.zsync"
