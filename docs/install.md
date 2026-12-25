# Installing OdyTTY

OdyTTY ships as a versioned release. Each release provides:

- a git tag (`vX.Y.Z`) and source tarball;
- a GitHub Release entry with `SHA256SUMS` for every artifact and, from
  v0.11.0 onward, a Minisign signature over that manifest;
- native Linux **`.deb` and `.rpm`** packages via a one-line installer, a portable **standalone tarball**, and an x86_64 **AppImage** as a no-install fallback;
- an **AUR** package (`odytty`) for Arch-family systems;
- a prebuilt **macOS** `.app` zip for Apple Silicon (ad-hoc signed) plus a Homebrew tap;
- an unsigned Windows x86_64 portable **zip**;
- source-build instructions for every platform;
- a desktop entry, AppStream metadata, and icon installed into Freedesktop
  locations.

Pick by system: on Linux the one-line installer picks a native `.deb` or `.rpm`
for you (with the AppImage as a no-install single-file fallback and the AUR
package on Arch-family systems), Homebrew on macOS, Scoop (or a direct zip
download) on Windows. To compile OdyTTY yourself on any platform, follow
[Build From Source](#build-from-source-1).

## Contents

- [Release Artifact Names And Checksums](#release-artifact-names-and-checksums)
  - [Verify a signed release download](#verify-a-signed-release-download)
  - [Verify build provenance](#verify-build-provenance)
  - [What signing does and does not cover](#what-signing-does-and-does-not-cover)
- [Update Notifications](#update-notifications)
- [Linux](#linux)
  - [Installer and verified manual download](#installer-and-verified-manual-download)
  - [.deb (Debian, Ubuntu, Mint, Pop)](#deb-debian-ubuntu-mint-pop)
  - [.rpm (Fedora, RHEL, best-effort)](#rpm-fedora-rhel-best-effort)
  - [Binary tarball (portable prebuilt)](#binary-tarball-portable-prebuilt)
  - [AppImage (x86_64)](#appimage-x86_64)
  - [Arch Linux (AUR)](#arch-linux-aur)
  - [Updating](#updating)
- [macOS (Apple Silicon)](#macos-apple-silicon)
  - [Homebrew (recommended)](#homebrew-recommended)
  - [Updating](#updating-1)
  - [Direct .app zip download](#direct-app-zip-download)
  - [Build from source](#build-from-source)
  - [Signed / notarized builds](#signed--notarized-builds)
- [Windows](#windows)
  - [Scoop](#scoop)
  - [Portable zip](#portable-zip)
  - [Windows scope](#windows-scope)
  - [Updating](#updating-2)
- [Build From Source](#build-from-source-1)
  - [Install the build tools](#install-the-build-tools)
  - [Get the source](#get-the-source)
  - [Build the binary](#build-the-binary)
  - [Install what you built](#install-what-you-built)
  - [User-Local Install](#user-local-install)
  - [System Install](#system-install)
  - [Update a source build](#update-a-source-build)
  - [Generic Versioned User Install](#generic-versioned-user-install)
  - [Build A Pacman Package From Source](#build-a-pacman-package-from-source)
- [Command-Line Surface](#command-line-surface)
- [Configuration Files](#configuration-files)
- [What The Desktop Entry Does](#what-the-desktop-entry-does)
- [Terminfo](#terminfo)
- [Default Terminal](#default-terminal)
  - [LFS Or Other Manual Systems](#lfs-or-other-manual-systems)
  - [`xdg-terminal-exec`](#xdg-terminal-exec)
  - [Debian-Style `x-terminal-emulator`](#debian-style-x-terminal-emulator)
  - [macOS](#macos)
- [Troubleshooting](#troubleshooting)
  - [Slow rendering / software adapter](#slow-rendering--software-adapter)
  - [No Vulkan adapter, accelerated GL, and virtual machines](#no-vulkan-adapter-accelerated-gl-and-virtual-machines)

## Release Artifact Names And Checksums

Packaged downloads are published under a stable always-latest alias and a
version-pinned copy:

| Always-latest alias | Version-pinned copy |
| --- | --- |
| `odytty-amd64.deb` | `odytty-<version>-amd64.deb` |
| `odytty-x86_64.rpm` | `odytty-<version>-x86_64.rpm` |
| `odytty-linux-x86_64.tar.gz` | `odytty-<version>-linux-x86_64.tar.gz` |
| `odytty-x86_64.AppImage` | `odytty-<version>-x86_64.AppImage` |
| `odytty-macos-arm64.zip` | `odytty-<version>-macos-arm64.zip` |
| `odytty-windows-x86_64.zip` | `odytty-<version>-windows-x86_64.zip` |
| `odytty.tar.gz` | `odytty-<version>.tar.gz` |
| none | `odytty-<version>-install.sh` |

Each alias and its version-pinned twin are byte-identical and therefore have
matching hashes in `SHA256SUMS`. Durable links should use the aliases under
`releases/latest/download/`; pinned names are for selecting one specific
release.

### Verify a signed release download

Releases from v0.11.0 onward include `SHA256SUMS.minisig`. Verify that signature
before using `SHA256SUMS`, then check the downloaded artifact against the
authenticated manifest. The public key is
[`docs/keys/odytty-release.pub`](keys/odytty-release.pub); its comment contains
the key identifier published with signed release notes. Releases before v0.11.0
have checksums but no release-key signature.

On Debian or Ubuntu, install Minisign and verify a Linux download like this:

```sh
sudo apt install minisign &&
curl -fLO https://github.com/ghreprimand/odytty/releases/latest/download/odytty-x86_64.AppImage &&
curl -fLO https://github.com/ghreprimand/odytty/releases/latest/download/SHA256SUMS &&
curl -fLO https://github.com/ghreprimand/odytty/releases/latest/download/SHA256SUMS.minisig &&
minisign -Vm SHA256SUMS -x SHA256SUMS.minisig -P 'RWQcOPw3PisdAGt2Q2IF7W6P1sgyPs2b9rQvFJohmLC8/w+qJt+aXEev' &&
awk '$2 == "odytty-x86_64.AppImage"' SHA256SUMS | sha256sum -c -
```

Other Linux distributions can install Minisign through their package manager;
the verification commands are the same. Substitute the chosen artifact name in
both the first download command and the `awk` checksum selector. Stop if either
Minisign or the checksum command fails.

On macOS, install Minisign with Homebrew, then verify the direct app download:

```sh
brew install minisign &&
curl -fLO https://github.com/ghreprimand/odytty/releases/latest/download/odytty-macos-arm64.zip &&
curl -fLO https://github.com/ghreprimand/odytty/releases/latest/download/SHA256SUMS &&
curl -fLO https://github.com/ghreprimand/odytty/releases/latest/download/SHA256SUMS.minisig &&
minisign -Vm SHA256SUMS -x SHA256SUMS.minisig -P 'RWQcOPw3PisdAGt2Q2IF7W6P1sgyPs2b9rQvFJohmLC8/w+qJt+aXEev' &&
awk '$2 == "odytty-macos-arm64.zip"' SHA256SUMS | shasum -a 256 -c -
```

On Windows, install Minisign with `scoop install minisign` or
`choco install minisign`, then use PowerShell:

```powershell
$ErrorActionPreference = 'Stop'
Invoke-WebRequest https://github.com/ghreprimand/odytty/releases/latest/download/odytty-windows-x86_64.zip -OutFile odytty-windows-x86_64.zip
Invoke-WebRequest https://github.com/ghreprimand/odytty/releases/latest/download/SHA256SUMS -OutFile SHA256SUMS
Invoke-WebRequest https://github.com/ghreprimand/odytty/releases/latest/download/SHA256SUMS.minisig -OutFile SHA256SUMS.minisig
minisign -Vm SHA256SUMS -x SHA256SUMS.minisig -P 'RWQcOPw3PisdAGt2Q2IF7W6P1sgyPs2b9rQvFJohmLC8/w+qJt+aXEev'
if ($LASTEXITCODE -ne 0) { throw 'Signature verification failed' }
$match = Select-String -Path SHA256SUMS -Pattern '  odytty-windows-x86_64\.zip$'
if ($null -eq $match) { throw 'Artifact is missing from SHA256SUMS' }
$expected = ($match.Line -split '\s+')[0].ToLowerInvariant()
$actual = (Get-FileHash odytty-windows-x86_64.zip -Algorithm SHA256).Hash.ToLowerInvariant()
if ($actual -ne $expected) { throw 'SHA-256 mismatch; do not run this download' }
```

### Verify build provenance

Releases from v0.12.0 onward also carry a GitHub build provenance attestation,
which binds each artifact's digest to the workflow, repository, and commit that
produced it. It is additive to the Minisign signature above, not a replacement:
the signature says who vouched for the manifest, the attestation says where the
bytes were built.

There is nothing extra to download. Attestations are stored by GitHub against
the repository and looked up by the artifact's digest, so verification is an
online query. It needs the GitHub CLI, version 2.97.0 or newer, on any platform.
Older releases contain known attestation-verification bypasses and must not be
used for this check:

```sh
gh attestation verify odytty-x86_64.AppImage --repo ghreprimand/odytty
```

Substitute the artifact you downloaded. The always-latest alias and its
version-pinned twin are byte-identical, so either name verifies against the same
attestation, exactly as they share a hash in `SHA256SUMS`. Use
`odytty-x86_64.AppImage` or the Linux tarball/package name on Linux,
`odytty-macos-arm64.zip` on macOS, and `odytty-windows-x86_64.zip` in
PowerShell on Windows; the command syntax is otherwise identical.

To also require that the attestation came from this project's release workflow
and not merely from somewhere in the repository, add:

```sh
gh attestation verify odytty-x86_64.AppImage \
  --repo ghreprimand/odytty \
  --signer-workflow ghreprimand/odytty/.github/workflows/release.yml
```

Stop if verification fails. Releases before v0.12.0 have no attestation, and
`gh attestation verify` correctly reports that rather than passing.

### What signing does and does not cover

Neither the checksum-manifest signature nor the provenance attestation replaces
operating-system code signing, and you will still see a warning on first launch:

- **macOS:** the app is ad-hoc signed, not Developer ID signed or notarized.
  Gatekeeper refuses a downloaded copy on first launch. Clear the quarantine
  attribute as shown in [Direct .app zip download](#direct-app-zip-download).
  Or try to open the app once, then open System Settings, Privacy & Security,
  and choose Open Anyway. On macOS 14 and earlier, right-click the app and
  choose Open. The Homebrew cask clears the attribute for you.
- **Windows:** the executable has no Authenticode signature. SmartScreen shows
  an unknown-publisher warning; choose "More info" and then "Run anyway".
- **Linux:** no platform signing authority is involved, so the manifest
  signature and the attestation are the whole trust chain.

The canonical platform-signing boundary and its cost rationale are recorded in
[the release guide](release.md#platform-code-signing-boundary). Verifying the
manifest signature and the attestation establishes that a download is the
artifact this project built; it does not suppress operating-system warnings.

## Update Notifications

OdyTTY can tell you when a newer release exists. This is off by default.
OdyTTY asks once whether to turn it on, also after an update from an earlier
version. You can turn it on or off at any time in
Settings, Updates, or press Check for updates there. When enabled, OdyTTY
automatically asks api.github.com for the public latest-release record at most
once a day. Manual checks work with automatic checks off and have a 30-second
cooldown. The request carries a fixed name (`OdyTTY-update-check`) and no user or
device identifier of its own, and no cookies are stored. GitHub sees the network address and timing; a proxy or network
operator on the path can see the host. The notice offers How to update, View release
and Skip this version, and Settings, Updates keeps all three available. OdyTTY
never downloads or installs an update. How to update shows the steps for your
copy, with a button that copies the command, when OdyTTY can tell how it was
installed: AppImage, Scoop, Homebrew, or the project's `.deb`, `.rpm` or AUR
package from v0.17.7 or later. Otherwise it points to this guide. A package
source can lag a release by a short time.

Proxies are read from the `HTTPS_PROXY`, `HTTP_PROXY`, `ALL_PROXY` and
`NO_PROXY` environment variables only; a program started from a desktop
launcher may not see variables set in a shell profile. Networks that inspect
TLS with their own certificate make the check fail quietly.
`ODYTTY_UPDATE_CHECKS_ENABLED` overrides the configuration file.

## Linux

Linux is the primary platform. OdyTTY prefers a Vulkan
adapter, but accelerated OpenGL/GLES also works and software rendering remains
a slow last resort. Wayland is the primary display target. X11 works through the
current `winit` and GPU stack, with some window-manager-dependent behavior for
borderless windows and OS theme detection.

Indic, Southeast Asian, Hebrew and Arabic text needs an installed font that
covers those scripts, such as the distribution's Noto packages; OdyTTY finds it
through fontconfig.

<a id="version-pinned-installer-recommended"></a>

### Installer and verified manual download

Install or update with one command - the same command does both, in any shell
(bash, zsh, or fish):

```sh
curl -fsSL https://raw.githubusercontent.com/ghreprimand/odytty/master/dist/install.sh | bash
```

The script chooses a native `.deb` when apt-get is available, a native `.rpm` on
dnf or other rpm systems, or the portable binary tarball otherwise (including a system
that has dpkg but not apt-get), and authenticates
`SHA256SUMS` with the pinned release key before installing. Verification is
automatic: if `minisign` is missing the script installs it from your package
manager (`pacman`, `apt`, `dnf`, or `zypper`) first. Two systems need another
step: see [Ubuntu 22.04](#ubuntu-2204) and [openSUSE](#opensuse) below. Append ` -s -- --dry-run` to
preview the plan, or ` -s -- --insecure-skip-signature` to skip verification.

**Prefer to review the installer before running it?** Download, verify, and run
it yourself. This is a Bash block (in fish or another shell, run `bash` first):

```sh
bash <<'ODYTTY_UPDATE'
set -euo pipefail
command -v minisign >/dev/null || { echo 'Install minisign first, then rerun this block.' >&2; exit 1; }
workdir=$(mktemp -d)
trap 'rm -rf "$workdir"' EXIT
cd "$workdir"
release=$(curl -fsSL -o /dev/null -w '%{url_effective}' https://github.com/ghreprimand/odytty/releases/latest)
version=${release##*/v}
[[ "$version" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || { echo 'Could not resolve the latest release.' >&2; exit 1; }
base="https://github.com/ghreprimand/odytty/releases/download/v${version}"
curl -fLO "${base}/odytty-${version}-install.sh"
curl -fLO "${base}/SHA256SUMS"
curl -fLO "${base}/SHA256SUMS.minisig"
minisign -Vm SHA256SUMS -x SHA256SUMS.minisig -P 'RWQcOPw3PisdAGt2Q2IF7W6P1sgyPs2b9rQvFJohmLC8/w+qJt+aXEev'
awk -v file="odytty-${version}-install.sh" '$2 == file' SHA256SUMS | sha256sum -c -
bash "odytty-${version}-install.sh"
ODYTTY_UPDATE
```

The script chooses the same install route as the one-line install above. It
authenticates `SHA256SUMS.minisig` against its pinned copy of
[`odytty-release.pub`](keys/odytty-release.pub) before accepting an artifact
hash. System package managers need root, so the script uses `sudo` when
you are not already root; the tarball path falls back to a per-user `~/.local`
install when no `sudo` is available. To preview the installation, add
`--dry-run` to the final `bash "odytty-${version}-install.sh"` line inside the
block before pasting it. This downloads and verifies the installer, then prints
the plan without downloading or installing packages.

The one-line command executes an unauthenticated script fetched from mutable
`master` over HTTPS. The script's subsequent signature check authenticates the
release manifest, but cannot authenticate the code already executing. Use the
manual block above to verify the versioned installer before execution. A
versioned installer is stamped when the release is built, so it downloads the
packages and the signed `SHA256SUMS` of the release it was published with, not
the latest release; the one-line form installs the latest release. A versioned
installer published before the stamping was added installs the latest release.
To install a particular package version by hand, use that release's
`releases/download/vX.Y.Z/` URLs and matching signed manifest directly.

It is Linux x86_64 only: on macOS it prints the Homebrew command and on Windows
the Scoop command instead of installing. Other Linux architectures require a
source build; the AppImage is also x86_64.

The direct-download examples below require `minisign` to be installed. Each
authenticates the checksum manifest, then checks the exact artifact entry before
installing. A missing entry fails verification even if other downloaded files
match the manifest.
Stop if any command fails.

#### Ubuntu 22.04

Ubuntu 22.04 has no `minisign` package, so the installer stops with "minisign is
required" and installs nothing. Install the official Minisign build once, then
run the install command again:

```sh
curl -fLO https://github.com/jedisct1/minisign/releases/download/0.12/minisign-0.12-linux.tar.gz &&
echo '9a599b48ba6eb7b1e80f12f36b94ceca7c00b7a5173c95c3efc88d9822957e73  minisign-0.12-linux.tar.gz' | sha256sum -c - &&
tar -xzf minisign-0.12-linux.tar.gz &&
sudo install -Dm755 minisign-linux/x86_64/minisign /usr/local/bin/minisign
```

Ubuntu 24.04 and later have the package, and need no extra step.

#### openSUSE

The `.rpm` does not install on openSUSE, because its dependencies have Fedora
package names: Leap stops at `libxkbcommon` and Tumbleweed at `freetype`. The
one-line installer uses the same package, so it stops there too. Install the
needed packages, then follow
[Binary tarball](#binary-tarball-portable-prebuilt), which also covers updates:

```sh
sudo zypper install minisign fontconfig
```

### .deb (Debian, Ubuntu, Mint, Pop)

Download the always-latest `.deb` alias and its checksums, verify, and install
with apt so dependencies resolve:

```sh
curl -fLO https://github.com/ghreprimand/odytty/releases/latest/download/odytty-amd64.deb &&
curl -fLO https://github.com/ghreprimand/odytty/releases/latest/download/SHA256SUMS &&
curl -fLO https://github.com/ghreprimand/odytty/releases/latest/download/SHA256SUMS.minisig &&
minisign -Vm SHA256SUMS -x SHA256SUMS.minisig -P 'RWQcOPw3PisdAGt2Q2IF7W6P1sgyPs2b9rQvFJohmLC8/w+qJt+aXEev' &&
awk '$2 == "odytty-amd64.deb"' SHA256SUMS | sha256sum -c - &&
sudo apt install ./odytty-amd64.deb
```

The package installs the binary, desktop entry, AppStream metadata, and icons
under dpkg ownership. OdyTTY does not publish an apt repository, so update by
re-running the download-and-install above or the one-line installer.

<a id="rpm-fedora-rhel-opensuse-best-effort"></a>

### .rpm (Fedora, RHEL, best-effort)

Download the always-latest `.rpm` alias, verify, and install with dnf:

```sh
curl -fLO https://github.com/ghreprimand/odytty/releases/latest/download/odytty-x86_64.rpm &&
curl -fLO https://github.com/ghreprimand/odytty/releases/latest/download/SHA256SUMS &&
curl -fLO https://github.com/ghreprimand/odytty/releases/latest/download/SHA256SUMS.minisig &&
minisign -Vm SHA256SUMS -x SHA256SUMS.minisig -P 'RWQcOPw3PisdAGt2Q2IF7W6P1sgyPs2b9rQvFJohmLC8/w+qJt+aXEev' &&
awk '$2 == "odytty-x86_64.rpm"' SHA256SUMS | sha256sum -c - &&
sudo dnf install ./odytty-x86_64.rpm
```

Like the AppImage, the `.rpm` is a best-effort artifact: it is cross-built on
Ubuntu and its metadata is validated in CI, but it is not tested on every RPM
distribution. Its declared dependencies use Fedora package names, and plain
`rpm` resolves none, so a host without dnf may need to install the libraries
itself. The one-line installer uses dnf, or `rpm -Uvh` on a system without dnf
or zypper. If the package does not install cleanly on your system, use the
binary tarball or build from source. It does not install on openSUSE: use the
binary tarball there, as shown in [openSUSE](#opensuse).

### Binary tarball (portable prebuilt)

The `odytty-linux-x86_64.tar.gz` is a prebuilt binary plus desktop-integration
files and a bundled `install.sh`, for systems where a native package does not
fit. Download, verify, extract, and run the bundled installer:

```sh
curl -fLO https://github.com/ghreprimand/odytty/releases/latest/download/odytty-linux-x86_64.tar.gz &&
curl -fLO https://github.com/ghreprimand/odytty/releases/latest/download/SHA256SUMS &&
curl -fLO https://github.com/ghreprimand/odytty/releases/latest/download/SHA256SUMS.minisig &&
minisign -Vm SHA256SUMS -x SHA256SUMS.minisig -P 'RWQcOPw3PisdAGt2Q2IF7W6P1sgyPs2b9rQvFJohmLC8/w+qJt+aXEev' &&
awk '$2 == "odytty-linux-x86_64.tar.gz"' SHA256SUMS | sha256sum -c - &&
tar -xzf odytty-linux-x86_64.tar.gz &&
cd odytty-*-linux-x86_64 &&
./install.sh
```

The bundled `install.sh` copies the binary and desktop files into a prefix,
puts `LICENSE`, `NOTICE`, `THIRD-PARTY-LICENSES` and the bundled fonts'
licences under `PREFIX/share/licenses/odytty`, and refreshes the desktop and
icon caches when those tools are present. `PREFIX` defaults to `~/.local` for a
no-root per-user install (make sure `~/.local/bin` is on your `PATH`); run
`sudo env PREFIX=/usr/local ./install.sh` for a system-wide install (`sudo`
drops a `PREFIX` assigned before it). Remove a previous install, licence texts
included, with `./install.sh --uninstall` from the extracted tarball (honoring
the same `PREFIX`).
Both install and uninstall refuse destinations under `/usr`, except
`/usr/local`. GNU `realpath` checks the prefix, binary directory and every data
destination directory before changing files, including nested icon and font
licence directories. This also refuses `PREFIX=/` on merged-`/usr` systems
and symlink aliases inside an otherwise allowed prefix. There is no override:
use apt, dnf, rpm, pacman or an AUR helper to manage a package installation.
In an allowed prefix, uninstall removes the binary,
desktop files, named licence texts and bundled font licences, and leaves other
licence files and nonempty licence directories in place. Use a separate prefix
for the tarball rather than sharing it with another installation.

The tarball binary bundles no libraries, so the host must provide what OdyTTY
loads at runtime: the Vulkan loader (`libvulkan.so.1`) with a driver, Fontconfig
and FreeType, and `libxkbcommon`. On an X11 session it also needs
`libxkbcommon-x11`, `libX11`, `libXcursor`, and `libXi`; on a Wayland session it
needs `libwayland-client`. The `.deb`, `.rpm`, and AUR packages declare the
Vulkan, text, and xkbcommon packages (including `libxkbcommon-x11`) and leave
the display-server client libraries to the desktop that already provides them.
OdyTTY loads the xkbcommon and X11 libraries when the window opens, so a missing
one stops startup at that point with a library-load error instead of appearing
at install time.

### AppImage (x86_64)

Download the always-latest AppImage alias and checksum file, verify it, mark it
executable, and run it:

```sh
curl -fLO https://github.com/ghreprimand/odytty/releases/latest/download/odytty-x86_64.AppImage &&
curl -fLO https://github.com/ghreprimand/odytty/releases/latest/download/SHA256SUMS &&
curl -fLO https://github.com/ghreprimand/odytty/releases/latest/download/SHA256SUMS.minisig &&
minisign -Vm SHA256SUMS -x SHA256SUMS.minisig -P 'RWQcOPw3PisdAGt2Q2IF7W6P1sgyPs2b9rQvFJohmLC8/w+qJt+aXEev' &&
awk '$2 == "odytty-x86_64.AppImage"' SHA256SUMS | sha256sum -c - &&
chmod +x odytty-x86_64.AppImage &&
./odytty-x86_64.AppImage
```

The executable bit is required because browsers normally omit it. Without
`chmod +x`, the file may open in an archive viewer or fail with
"permission denied".

The AppImage bundles OdyTTY's own dependencies, including the libraries it loads
at runtime on X11 (`libXcursor` and `libXi`), so it starts on a minimal X11
host. It does **not** bundle the graphics driver or the session libraries: it
uses the host's Vulkan ICD or accelerated OpenGL/GLES stack, the same graphics
requirement as a source build, plus the host's `libxkbcommon`, `libX11` or
`libwayland-client`, Fontconfig, and FreeType.

`libxkbcommon` and `libxkbcommon-x11` must come from the same release. On X11
the AppImage uses the host's copies of both when the host has
`libxkbcommon-x11`; otherwise it uses its own copies of both. On Wayland it
always uses the host's `libxkbcommon`, because an older copy can fail on a newer
compositor keymap. AppImages from v0.16.0 through v0.17.5 combined their own
`libxkbcommon-x11` with the host's `libxkbcommon` and can crash at startup on
X11 when the host's copy is newer. Update to v0.17.6 or later, or use another
package.

The release workflow starts the AppImage under Xvfb in clean containers of the
build release and of a newer one, with and without the host's
`libxkbcommon-x11`, and audits every library name in the binary against the
bundled and host-provided lists. The AppImage is built on the oldest supported
Ubuntu LTS for a wide glibc floor. This is a best-effort artifact; if GPU initialization
fails, see [No Vulkan adapter, accelerated GL, and virtual
machines](#no-vulkan-adapter-accelerated-gl-and-virtual-machines).

From v0.16.1 onward, the AppImage embeds update information for the latest
GitHub release, with a companion `odytty-x86_64.AppImage.zsync` asset. Tools
such as [AppImageUpdate](https://github.com/AppImageCommunity/AppImageUpdate)
can use it to check for and download updates.
Version 0.16.0 and earlier contain no update information: replace those files
manually once to move to an update-capable version. OdyTTY itself performs no
automatic update check unless the optional update notification is on; that
check fetches only release metadata and never downloads or installs an update
(see [Update Notifications](#update-notifications)). Before running an updated file, verify its entry in
the signed `SHA256SUMS`; the zsync SHA-1 is transfer integrity, not release
authentication.

To integrate it into menus, tools like [Gear Lever][gearlever] or
`appimaged` register the bundled desktop entry and icon. The AppImage can be
built locally with `dist/appimage/build-appimage.sh`.

[gearlever]: https://github.com/mijorus/gearlever

### Arch Linux (AUR)

Install the `odytty` package with an AUR helper:

```sh
paru -S odytty      # or: yay -S odytty
```

No AUR helper yet? `paru` and `yay` are themselves AUR packages, so a fresh
Arch install does not ship them. Use the manual `makepkg` route below, which
needs no helper; installing a helper is optional (see below).

Or install manually (no AUR helper needed):

```sh
sudo pacman -S --needed base-devel git
git clone https://aur.archlinux.org/odytty.git
cd odytty
makepkg -si
```

A helper is optional; it just makes future updates a single command. To
install `paru` once:

```sh
sudo pacman -S --needed base-devel git
git clone https://aur.archlinux.org/paru.git
cd paru
makepkg -si
```

After that, `paru -S odytty` installs OdyTTY and `paru -Syu` handles updates.
(`yay` installs the same way from `https://aur.archlinux.org/yay.git`.)

The package builds from the release source tarball and installs the binary,
desktop entry, AppStream metadata, and icons under pacman ownership. The
first install compiles from source (pulling in `cargo`/`rust`), so it takes a
few minutes. The `odytty` AUR package is maintained by the project and
auto-published on each release: the release pipeline pushes the updated package
to the AUR as part of publishing a new version, so it tracks the GitHub releases
closely. AUR packages are not vetted by Arch, so inspect the PKGBUILD before
installing; AUR helpers show it by default.

To pick up the very latest immediately regardless of the AUR package's state,
build from the release source tarball directly (the PKGBUILD template and its
publish runbook live in `dist/aur/`), or use the always-latest download links
below.

### Updating

OdyTTY can also tell you when a newer release exists; see
[Update Notifications](#update-notifications).

Use the same method that installed OdyTTY. The stable download aliases always
point at the newest release.

**One-line installer.** Run the same command again. It installs the latest
release over the old one:

```sh
curl -fsSL https://raw.githubusercontent.com/ghreprimand/odytty/master/dist/install.sh | bash
```

**Verified installer.** Paste the whole verified block from
[Installer and verified manual download](#installer-and-verified-manual-download)
again. It looks up the latest release, authenticates that release's installer,
and runs it.

**Direct `.deb`.** OdyTTY does not publish an apt repository, so `apt upgrade`
cannot discover a new release. Repeat the verified download and install:

```sh
curl -fLO https://github.com/ghreprimand/odytty/releases/latest/download/odytty-amd64.deb &&
curl -fLO https://github.com/ghreprimand/odytty/releases/latest/download/SHA256SUMS &&
curl -fLO https://github.com/ghreprimand/odytty/releases/latest/download/SHA256SUMS.minisig &&
minisign -Vm SHA256SUMS -x SHA256SUMS.minisig -P 'RWQcOPw3PisdAGt2Q2IF7W6P1sgyPs2b9rQvFJohmLC8/w+qJt+aXEev' &&
awk '$2 == "odytty-amd64.deb"' SHA256SUMS | sha256sum -c - &&
sudo apt install ./odytty-amd64.deb
```

**Direct `.rpm`.** OdyTTY does not publish a dnf repository. Repeat the
verified download and install:

```sh
curl -fLO https://github.com/ghreprimand/odytty/releases/latest/download/odytty-x86_64.rpm &&
curl -fLO https://github.com/ghreprimand/odytty/releases/latest/download/SHA256SUMS &&
curl -fLO https://github.com/ghreprimand/odytty/releases/latest/download/SHA256SUMS.minisig &&
minisign -Vm SHA256SUMS -x SHA256SUMS.minisig -P 'RWQcOPw3PisdAGt2Q2IF7W6P1sgyPs2b9rQvFJohmLC8/w+qJt+aXEev' &&
awk '$2 == "odytty-x86_64.rpm"' SHA256SUMS | sha256sum -c - &&
sudo dnf install ./odytty-x86_64.rpm
```

**AUR.** An AUR helper updates OdyTTY during the normal system upgrade:

```sh
paru -Syu
# or: yay -Syu
```

A manual AUR checkout updates in place:

```sh
cd odytty
git pull --ff-only
makepkg -si
```

**Binary tarball.** Download and verify the always-latest tarball, extract it
into a new directory, and run the bundled installer with the same `PREFIX` used
originally. Its default remains `~/.local`:

```sh
curl -fLO https://github.com/ghreprimand/odytty/releases/latest/download/odytty-linux-x86_64.tar.gz &&
curl -fLO https://github.com/ghreprimand/odytty/releases/latest/download/SHA256SUMS &&
curl -fLO https://github.com/ghreprimand/odytty/releases/latest/download/SHA256SUMS.minisig &&
minisign -Vm SHA256SUMS -x SHA256SUMS.minisig -P 'RWQcOPw3PisdAGt2Q2IF7W6P1sgyPs2b9rQvFJohmLC8/w+qJt+aXEev' &&
awk '$2 == "odytty-linux-x86_64.tar.gz"' SHA256SUMS | sha256sum -c - &&
tar -xzf odytty-linux-x86_64.tar.gz &&
cd odytty-*-linux-x86_64 &&
./install.sh
```

For a previous system-wide install, use the same system prefix again:

```sh
sudo env PREFIX=/usr/local ./install.sh
```

**AppImage.** Replace the old file with the always-latest alias, verify it, and
restore the executable bit:

```sh
curl -fLO https://github.com/ghreprimand/odytty/releases/latest/download/odytty-x86_64.AppImage &&
curl -fLO https://github.com/ghreprimand/odytty/releases/latest/download/SHA256SUMS &&
curl -fLO https://github.com/ghreprimand/odytty/releases/latest/download/SHA256SUMS.minisig &&
minisign -Vm SHA256SUMS -x SHA256SUMS.minisig -P 'RWQcOPw3PisdAGt2Q2IF7W6P1sgyPs2b9rQvFJohmLC8/w+qJt+aXEev' &&
awk '$2 == "odytty-x86_64.AppImage"' SHA256SUMS | sha256sum -c - &&
chmod +x odytty-x86_64.AppImage
```

**Source build.** See [Update a source build](#update-a-source-build).

## macOS (Apple Silicon)

macOS builds and passes the full test suite on every push, and the release
ships a prebuilt `OdyTTY.app` for Apple Silicon (arm64). The binary is
**ad-hoc code-signed** in CI (`codesign -s -`), which needs no Apple Developer
account and no notarization - enough for the app to launch, but not an Apple
Developer identity. There is no `.dmg` and no Gatekeeper-approved signature yet.

A Dock or Finder launch may supply no POSIX locale. On macOS, when `LANG`,
`LC_ALL` and `LC_CTYPE` are all unset, new child processes receive
`LANG=<AppleLocale>.UTF-8` if that locale is installed under `/usr/share/locale`,
or `LANG=en_US.UTF-8` otherwise. Preference modifiers such as `@calendar=gregorian`
and script subtags such as `-Hans` are removed before the locale lookup.
Inherited and profile locale settings are
preserved, including explicitly empty values. This applies to tabs, panes,
quick terminal, session-host shells and the local SSH client; remote locale
forwarding remains the SSH configuration. Linux inherits its desktop-session
locale unchanged. Windows uses its ConPTY Unicode console path without this
POSIX locale default.

### Homebrew (recommended)

The Homebrew tap installs the prebuilt app and performs the disclosed quarantine
removal described below. Install it in two steps:

1. Add the tap and install the cask:

   ```sh
   brew tap ghreprimand/odytty
   brew install --cask odytty
   ```

2. If the install stops with `Refusing to load cask ... from untrusted tap`,
   trust the tap once and re-run the install:

   ```sh
   brew trust ghreprimand/odytty
   ```

   Use `brew trust --cask ghreprimand/odytty/odytty` to trust just this cask.
   This is a one-time per-machine trust.

The **cask** installs the prebuilt, ad-hoc-signed `OdyTTY.app` into
`/Applications`:

- The app is ad-hoc signed but not notarized, so macOS quarantines the download
  and Gatekeeper would otherwise block the first launch.
- To spare you a manual step, the cask automatically clears the
  `com.apple.quarantine` attribute during install (the same
  `xattr -dr com.apple.quarantine` you would otherwise run by hand), so
  `brew install --cask` and `brew upgrade` launch cleanly.
- This removes a macOS Gatekeeper safeguard on an ad-hoc-signed, un-notarized
  app; the cask's install-time caveats disclose it in the terminal. Notarization
  through the Apple Developer Program (deferred) is the only way to avoid needing
  that flag-clear at all.
- Because the app lands in `/Applications`, it appears in Launchpad and Spotlight
  and can be dragged to the Dock to pin it, with no separate launcher step. (The
  source formula below installs only the `odytty` CLI on your PATH, with no GUI
  launcher.)

Prefer to compile locally instead? Use the **source formula**, which builds
from the release tarball with your own toolchain:

```sh
brew install ghreprimand/odytty/odytty
```

Per release there is nothing to do on your side: CI bumps the tap's cask to
each new version automatically shortly after the release publishes, so
`brew upgrade` picks it up.

### Updating

OdyTTY can also tell you when a newer release exists; see
[Update Notifications](#update-notifications).

**Cask (recommended):** refresh to the newest release. `brew update` refreshes the tap first so a just-published version is visible:

```sh
brew update
brew upgrade --cask odytty
```

**Source formula:** if you installed the formula instead of the cask:

```sh
brew update
brew upgrade odytty
```

**Direct zip:** quit OdyTTY, delete the old app with the command below, then
repeat the [direct download](#direct-app-zip-download). The old app has to go
first because `mv` does not replace an existing app folder:

```sh
rm -rf /Applications/OdyTTY.app
```

**Source build:** see [Update a source build](#update-a-source-build).

The scoped commands update only OdyTTY; a plain `brew upgrade` refreshes
everything Homebrew manages.

### Direct .app zip download

If you download the `.app` zip straight from the GitHub Release instead of
using Homebrew, browser downloads normally carry a quarantine attribute and the
app is not notarized. Install Minisign first (`brew install minisign`), verify
the signed manifest and checksum, unzip, move the app into place, then clear the
quarantine flag if present:

```sh
curl -fL -o odytty-macos-arm64.zip https://github.com/ghreprimand/odytty/releases/latest/download/odytty-macos-arm64.zip &&
curl -fL -o SHA256SUMS https://github.com/ghreprimand/odytty/releases/latest/download/SHA256SUMS &&
curl -fLO https://github.com/ghreprimand/odytty/releases/latest/download/SHA256SUMS.minisig &&
minisign -Vm SHA256SUMS -x SHA256SUMS.minisig -P 'RWQcOPw3PisdAGt2Q2IF7W6P1sgyPs2b9rQvFJohmLC8/w+qJt+aXEev' &&
awk '$2 == "odytty-macos-arm64.zip"' SHA256SUMS | shasum -a 256 -c - &&
unzip odytty-macos-arm64.zip &&
mv OdyTTY.app /Applications/ &&
xattr -dr com.apple.quarantine /Applications/OdyTTY.app
```

The `xattr -dr com.apple.quarantine` step is the one-time stopgap that lets an
ad-hoc-signed app past Gatekeeper without notarization. The Homebrew cask runs
the same quarantine-clearing step in `postflight_steps`, which requires
Homebrew 7.0 or newer. Homebrew normally auto-updates. This manual step is
only needed for a direct (non-brew) zip download.

### Build from source

The shortest source build is the Homebrew formula, which also works on Intel
Macs. It downloads the release source, compiles it, and installs the `odytty`
command without an app icon:

```sh
brew install ghreprimand/odytty/odytty
```

To build by hand, first
[install the build tools](#install-the-build-tools) (Rust 1.96 or later and the
Xcode Command Line Tools) and [get the source](#get-the-source). Both Apple
Silicon and Intel are supported through the target Cargo selects natively. From
the source directory:

```sh
cargo build --release --locked
./target/release/odytty
```

A locally compiled binary is not quarantined. To assemble a double-clickable
`OdyTTY.app`, run:

```sh
version=$(./target/release/odytty --version | awk '{print $2}')
mkdir -p dist/build
cp target/release/odytty dist/build/odytty
bash dist/macos/make-app.sh "$version"
rm -rf /Applications/OdyTTY.app
cp -R dist/build/OdyTTY.app /Applications/
```

To run the source build as `odytty` from any shell:

```sh
mkdir -p "$HOME/.local/bin"
ln -sfn "$PWD/target/release/odytty" "$HOME/.local/bin/odytty"
```

Make sure `$HOME/.local/bin` is on `PATH`. The packaged release workflow also
ad-hoc signs its app bundle; a local source build does not need that packaging
step to run.

### Signed / notarized builds

A signed, notarized `.dmg` (no `xattr` stopgap, no first-run friction on any
download path) requires enrollment in the Apple Developer Program. That is
deferred to if/when the project opts into that program; until then the ad-hoc
signature plus Homebrew's quarantine strip is the account-free path.

## Windows

The Windows build runs the full terminal and is exercised on a Windows CI leg
on every push; platform polish can trail Linux. Bug reports for the Windows build are especially welcome;
[open an issue](https://github.com/ghreprimand/odytty/issues) with your Windows
version and a short repro.

The Windows release is an unsigned portable `odytty.exe` inside
`odytty-windows-x86_64.zip`. There is no installer; default configuration lives
under `%APPDATA%\odytty\`. Explicit exports can use a destination you choose. Scoop is
the recommended install path because it puts `odytty` on your PATH, adds a
Start-menu entry, and verifies the download checksum; you can also download the
zip directly.

### Scoop

[Scoop](https://scoop.sh) is a per-user package manager for Windows (no admin
rights). If you don't already have it, install it once in PowerShell:

```powershell
Set-ExecutionPolicy -ExecutionPolicy RemoteSigned -Scope CurrentUser
Invoke-RestMethod -Uri https://get.scoop.sh | Invoke-Expression
```

Scoop needs Git to add a bucket. Install it once if you do not have it:

```powershell
scoop install git
```

Then add the in-repo bucket and install:

```powershell
scoop bucket add odytty https://github.com/ghreprimand/odytty
scoop install odytty
```

After install:

- Scoop creates a shim under `~\scoop\shims` (on your PATH) so `odytty` launches
  from any shell, and adds an **OdyTTY** Start-menu entry.
- The bucket manifest is `bucket/odytty.json`: it pins the release URL and hash,
  which is what `scoop update odytty` reads.
- From your side there is nothing to do per release: CI bumps the manifest to
  each new version automatically shortly after the release publishes, so
  `scoop update odytty` picks up new versions on its own once that bump lands.

### Portable zip

Install Minisign with `scoop install minisign` first. Download the always-latest
zip alias and signed manifest, authenticate them, and run the executable:

```powershell
$ErrorActionPreference = 'Stop'
Invoke-WebRequest https://github.com/ghreprimand/odytty/releases/latest/download/odytty-windows-x86_64.zip -OutFile odytty-windows-x86_64.zip
Invoke-WebRequest https://github.com/ghreprimand/odytty/releases/latest/download/SHA256SUMS -OutFile SHA256SUMS
Invoke-WebRequest https://github.com/ghreprimand/odytty/releases/latest/download/SHA256SUMS.minisig -OutFile SHA256SUMS.minisig
minisign -Vm SHA256SUMS -x SHA256SUMS.minisig -P 'RWQcOPw3PisdAGt2Q2IF7W6P1sgyPs2b9rQvFJohmLC8/w+qJt+aXEev'
if ($LASTEXITCODE -ne 0) { throw 'Signature verification failed' }
$match = Select-String -Path SHA256SUMS -Pattern '  odytty-windows-x86_64\.zip$'
if ($null -eq $match) { throw 'Artifact is missing from SHA256SUMS' }
$expected = ($match.Line -split '\s+')[0].ToLowerInvariant()
$actual = (Get-FileHash odytty-windows-x86_64.zip -Algorithm SHA256).Hash.ToLowerInvariant()
if ($actual -ne $expected) { throw 'SHA-256 mismatch; do not run this download' }
Expand-Archive odytty-windows-x86_64.zip -DestinationPath .\odytty
.\odytty\odytty.exe
```

The block refuses an invalid signature, a missing manifest entry, or a checksum
mismatch before extraction and execution.

Because OdyTTY is not code-signed yet, the first launch may raise a blue
"Windows protected your PC" SmartScreen dialog naming an unknown publisher:

- This is expected for unsigned open-source software and can appear however you
  install it; a package manager removes the browser-download friction but does
  not, on its own, guarantee the first-run prompt won't show.
- Click **More info**, then **Run anyway**.
- To clear the "downloaded from the internet" mark up front instead, run
  `Unblock-File .\odytty\odytty.exe` before launching.
- Windows binaries are not code-signed; see
  [the release guide](release.md#platform-code-signing-boundary) for the
  signing boundary.

OdyTTY can't yet be set as the Windows *default terminal* (the app Windows hands
console programs to when launched from Explorer or another program) - that needs
the Windows default-terminal handoff protocol, which OdyTTY doesn't implement
yet. Launch it directly instead: from the Start menu, by typing `odytty`, or
from a pinned shortcut. Detached/resumable session hosting is Unix-only in this
release; the Windows build opens local ConPTY-backed tabs and panes.

### Bundled Windows console runtime

Windows PTYs use Microsoft.Windows.Console.ConPTY 1.25.260930003 from the
fixed package directory `runtime/conpty/1.25.260930003/` beside the executable.
It contains `conpty.dll`, `x64/OpenConsole.exe` and `arm64/OpenConsole.exe`;
both companions are required by the publisher's native-host layout. Full
publisher license texts and the binary inventory are under `licenses/conpty/`.

The native files are checked against embedded sizes and SHA256 hashes offline
before the first PTY is created. Missing, altered or incomplete runtime files
produce a reinstall error; there is no silent system-provider fallback.
The files stay open against replacement while OdyTTY runs. Close all sessions
before replacing the complete package folder. Preserve the directory layout
and keep each native runtime file path below 1024 UTF-16 code units, including
the absolute Windows path prefix. The loader rejects paths that exceed its
bounded path-observation buffers. `--help` and `--version` do not require a PTY.

Windows 10 remains an intended platform. The publisher states Windows build
17763 or later for this runtime; that is not a verified minimum build for
OdyTTY. The current oldest-version and ARM64-host execution coverage remains
unavailable. Native image rendering, IME and GPU acceptance require separate
device checks; a transport/core regression does not establish those results.

### Windows scope

The Windows build carries the full rendering, theme, effect, and inline-graphics
stack. It opens local ConPTY-backed tabs and panes, stores persistent
configuration under `%APPDATA%\odytty\`, discovers host fonts in
`%WINDIR%\Fonts` and `%LOCALAPPDATA%\Microsoft\Windows\Fonts`, opens and reveals
files through Explorer, and runs SSH connections inside local
pseudoconsole-backed tabs.

Detached and resumable session hosting, detached SSH, and headless
`--interactive` mode remain Unix-only. The full Open With application list is
not available on Windows, and command-palette shell history currently degrades
to empty. Hostname discovery uses `GetComputerNameExW`. Interactive behavior is
covered by historical Windows device passes, blocking Windows CI, and the
[v0.15.0 acceptance record](acceptance/v0.15.0.md). That evidence does not
cover every ConPTY application, IME, GPU, or Windows hardware configuration.

### Updating

OdyTTY can also tell you when a newer release exists; see
[Update Notifications](#update-notifications).

**Scoop (recommended):** refresh to the newest release. `scoop update` refreshes the bucket first so a just-published version is visible:

```powershell
scoop update
scoop update odytty
```

Run them as two commands: Windows PowerShell 5.1 does not accept `&&` between
commands.

**Portable zip:**

1. Close every OdyTTY window.
2. Rename or delete the old `odytty` folder.
3. Run the [portable zip](#portable-zip) block again. It downloads the latest
   zip, checks its signature and hash, and extracts the complete folder.

Always replace the whole folder. `runtime/` and `licenses/` must stay beside
`odytty.exe`, so copying only the executable is not enough. Settings are kept,
because they live in `%APPDATA%\odytty\`.

**Source build:** see [Update a source build](#update-a-source-build).

## Build From Source

Follow these steps in order: install the build tools, get the source, build it,
then install the result. The first build compiles every dependency, so it takes
several minutes.

### Install the build tools

Every platform needs **Rust 1.96 or later** and a **C compiler**. The C compiler
builds `ring`, the cryptography library behind the optional update check.

1. Install the packages for your platform.

   Debian or Ubuntu:

   ```sh
   sudo apt install build-essential curl git pkg-config libfontconfig1-dev libfreetype6-dev
   ```

   Fedora:

   ```sh
   sudo dnf install gcc curl git pkgconf-pkg-config fontconfig-devel freetype-devel
   ```

   Arch:

   ```sh
   sudo pacman -S --needed base-devel curl git fontconfig freetype2
   ```

   macOS (the Xcode Command Line Tools contain the compiler and Git):

   ```sh
   xcode-select --install
   ```

   Windows: install [Git](https://git-scm.com/downloads/win) and the
   [Visual Studio Build Tools](https://visualstudio.microsoft.com/downloads/)
   with the **Desktop development with C++** workload. The
   [Windows runtime step](#prepare-the-windows-console-runtime) also needs
   PowerShell 7.4 or later and .NET SDK 10.0.100.

2. Install Rust with [rustup](https://rustup.rs). On Windows, download and run
   `rustup-init.exe` from that page. On Linux and macOS:

   ```sh
   curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh
   ```

3. Open a new terminal so that it finds `cargo`.

The source tree pins Rust 1.96.0, and rustup downloads that version by itself
on the first build. A distribution's own Rust package works if it is 1.96 or
later.

On Linux, FreeType, Fontconfig, and `pkg-config` are needed because the Wayland
title-bar text backend links those two libraries. macOS and Windows need no
other libraries. A build without the update check
(`cargo build --release --locked --no-default-features --features bundled-symbols-font`)
does not compile `ring`.

### Get the source

**With Git** (the easiest to update). This checks out the latest release:

```sh
git clone https://github.com/ghreprimand/odytty.git
cd odytty
git checkout "$(git describe --tags --abbrev=0 --match 'v*' origin/master)"
```

Leave out the last line to build the development version instead. The `git
checkout` line needs a Unix shell or PowerShell.

**As a signed release archive.** Install Minisign as described in
[signed download verification](#verify-a-signed-release-download), then download
and authenticate the always-latest source archive on Linux:

```sh
workdir=$(mktemp -d "${TMPDIR:-/tmp}/odytty-install.XXXXXX") &&
cd "$workdir" &&
curl -fLO https://github.com/ghreprimand/odytty/releases/latest/download/odytty.tar.gz &&
curl -fLO https://github.com/ghreprimand/odytty/releases/latest/download/SHA256SUMS &&
curl -fLO https://github.com/ghreprimand/odytty/releases/latest/download/SHA256SUMS.minisig &&
minisign -Vm SHA256SUMS -x SHA256SUMS.minisig -P 'RWQcOPw3PisdAGt2Q2IF7W6P1sgyPs2b9rQvFJohmLC8/w+qJt+aXEev' &&
grep " odytty.tar.gz$" SHA256SUMS | sha256sum -c - &&
tar -xf odytty.tar.gz &&
cd odytty-*/
```

On macOS, use
`grep " odytty.tar.gz$" SHA256SUMS | shasum -a 256 -c - &&` for the verification
line.

### Build the binary

On Windows, first set this in the same PowerShell window. It puts the C runtime
inside `odytty.exe`, so that it starts on a PC without the Visual C++ runtime:

```powershell
$env:RUSTFLAGS = '-C target-feature=+crt-static'
```

On every platform, from the source directory:

```sh
cargo build --release --locked
```

The result is `target/release/odytty` (`odytty.exe` on Windows). On Linux and
macOS you can try it before installing it:

```sh
./target/release/odytty
```

`cargo run --release` builds and starts it in one step.

<a id="prepare-the-windows-console-runtime"></a>

**Windows only:** OdyTTY does not open a terminal until the Microsoft console
runtime is beside `odytty.exe`. Run both scripts from PowerShell 7.4 or later:

```powershell
./scripts/conpty-runtime/Prepare.ps1 -Destination ./target/verified-conpty
./scripts/conpty-runtime/Stage.ps1 -Runtime ./target/verified-conpty -Destination @('./target/release', './target/debug', './target/debug/deps')
```

Preparation downloads the fixed Microsoft package and checks its NuGet author
signature and native Authenticode publisher, timestamps and certificate chains
online. It requires a fresh destination and fails on verification errors. A
failed native certificate chain reports the member, the certificate role and
the chain status flags. If the only current chain error is an expired
timestamp leaf, preparation verifies the embedded time stamp against the
binary signature and checks the timestamp chain at that authenticated time.
Current online revocation and trust checks still apply. Reuse the verified
directory for staging and remove old staged runtime folders only after closing
processes that use them.
`cargo build` itself does not download native executables. `cargo install`
users must stage beside the installed executable as well. The shipped Windows
zip already contains these files. End users do not need PowerShell 7, .NET or
online verification to launch it.

### Install what you built

| Platform | Next step |
| --- | --- |
| Linux, for you only | [User-Local Install](#user-local-install) |
| Linux, for every user | [System Install](#system-install) |
| macOS | Make `OdyTTY.app`, or link the command, as shown in [macOS: Build from source](#build-from-source) |
| Windows | Run `target\release\odytty.exe` in place, or copy it together with the staged `runtime\` folder to a folder of your choice |

Then check the installed version:

```sh
odytty --version
```

### User-Local Install

This installs for the current user on any Linux system, without `sudo`:

```sh
install -Dm755 target/release/odytty "$HOME/.local/bin/odytty"
install -Dm644 dist/linux/io.unfinished_works.odytty.desktop \
  "$HOME/.local/share/applications/io.unfinished_works.odytty.desktop"
install -Dm644 dist/linux/io.unfinished_works.odytty.metainfo.xml \
  "$HOME/.local/share/metainfo/io.unfinished_works.odytty.metainfo.xml"
install -d "$HOME/.local/share/icons/hicolor"
cp -a dist/icons/hicolor/* "$HOME/.local/share/icons/hicolor/"
update-desktop-database "$HOME/.local/share/applications" 2>/dev/null || true
gtk-update-icon-cache "$HOME/.local/share/icons/hicolor" 2>/dev/null || true
```

After this, `odytty` should work from a shell and OdyTTY should appear in app
launchers that read Freedesktop desktop entries. If the shell cannot find
`odytty`, add `~/.local/bin` to your `PATH` and open a new terminal.

### System Install

For a non-packaged Linux install for every user:

```sh
sudo install -Dm755 target/release/odytty /usr/bin/odytty
sudo install -Dm644 dist/linux/io.unfinished_works.odytty.desktop \
  /usr/share/applications/io.unfinished_works.odytty.desktop
sudo install -Dm644 dist/linux/io.unfinished_works.odytty.metainfo.xml \
  /usr/share/metainfo/io.unfinished_works.odytty.metainfo.xml
sudo install -d /usr/share/icons/hicolor
sudo cp -a dist/icons/hicolor/* /usr/share/icons/hicolor/
sudo update-desktop-database /usr/share/applications 2>/dev/null || true
sudo gtk-update-icon-cache /usr/share/icons/hicolor 2>/dev/null || true
```

Prefer a real package for machines where installed-file ownership matters.

### Update a source build

1. Get the newer source. In a Git checkout:

   ```sh
   git fetch --tags origin
   git checkout "$(git describe --tags --abbrev=0 --match 'v*' origin/master)"
   ```

   If you follow the development version, run `git pull --ff-only` instead. A
   release archive is a fixed snapshot, so download and verify the newest
   [source archive](#get-the-source) into a new directory.

2. Build it. On Windows, first set `$env:RUSTFLAGS` as in
   [Build the binary](#build-the-binary):

   ```sh
   cargo build --release --locked
   ```

3. Close OdyTTY, then repeat the same install step you used before:
   [user-local](#user-local-install), [system](#system-install), or
   [macOS](#build-from-source). A command linked into `~/.local/bin` on macOS
   needs no second step.
   On Windows, run the
   [console runtime step](#prepare-the-windows-console-runtime) again when a
   release changes the runtime version, and replace the complete copied folder.

### Generic Versioned User Install

This is an alternative to [User-Local Install](#user-local-install) that keeps
older builds for a rollback. On any Linux system, a user can keep versioned
OdyTTY builds without root by installing each release under a versioned
directory and pointing `~/.local/bin/odytty` at the selected version:

```sh
cargo build --release --locked
version=$(./target/release/odytty --version | awk '{print $2}')
install -Dm755 target/release/odytty \
  "$HOME/.local/opt/odytty/$version/bin/odytty"
install -d "$HOME/.local/bin"
ln -sfn "$HOME/.local/opt/odytty/$version/bin/odytty" \
  "$HOME/.local/bin/odytty"
install -Dm644 dist/linux/io.unfinished_works.odytty.desktop \
  "$HOME/.local/share/applications/io.unfinished_works.odytty.desktop"
install -Dm644 dist/linux/io.unfinished_works.odytty.metainfo.xml \
  "$HOME/.local/share/metainfo/io.unfinished_works.odytty.metainfo.xml"
install -d "$HOME/.local/share/icons/hicolor"
cp -a dist/icons/hicolor/* "$HOME/.local/share/icons/hicolor/"
update-desktop-database "$HOME/.local/share/applications" 2>/dev/null || true
gtk-update-icon-cache "$HOME/.local/share/icons/hicolor" 2>/dev/null || true
odytty --version
```

To roll back, repoint the symlink to an older directory under
`~/.local/opt/odytty/`.

<a id="odysseylfs-versioned-install"></a>

### Build A Pacman Package From Source

On any system that uses pacman, you can build OdyTTY as a package from your own
PKGBUILD. Pacman then owns the files, so the install has a version and can be
updated and removed cleanly. On Arch Linux, the [AUR package](#arch-linux-aur)
already does this.

Replace `X.Y.Z` with the release version. Download and verify `odytty.tar.gz` as
in [Get the source](#get-the-source), and save it as `odytty-X.Y.Z.tar.gz` in the
same folder as this PKGBUILD, for example `~/pkgbuilds/odytty`.

Example PKGBUILD:

```bash
# Maintainer: Unfinished Works <maintainers@odytty.unfinished-works.com>
pkgname=odytty
pkgver=X.Y.Z
pkgrel=1
pkgdesc="GPU-rendered terminal with a retro look, 145 themes and in-app settings"
arch=('x86_64')
url="https://github.com/ghreprimand/odytty"
license=('GPL-3.0-only')
depends=(
    'fontconfig'
    'freetype2'
    'vulkan-icd-loader'
    'libxkbcommon'
    'libxkbcommon-x11'
    'hicolor-icon-theme'
)
makedepends=('cargo')
options=('!lto')
source=("${pkgname}-${pkgver}.tar.gz")
sha256sums=('SKIP')

build() {
    cd "${pkgname}-${pkgver}"
    cargo build --release --locked
}

package() {
    cd "${pkgname}-${pkgver}"

    install -Dm755 target/release/odytty "$pkgdir/usr/bin/odytty"
    install -Dm644 dist/linux/io.unfinished_works.odytty.desktop \
        "$pkgdir/usr/share/applications/io.unfinished_works.odytty.desktop"
    install -Dm644 dist/linux/io.unfinished_works.odytty.metainfo.xml \
        "$pkgdir/usr/share/metainfo/io.unfinished_works.odytty.metainfo.xml"
    install -d "$pkgdir/usr/share/icons"
    cp -a dist/icons/hicolor "$pkgdir/usr/share/icons/"
    install -Dm644 README.md "$pkgdir/usr/share/doc/$pkgname/README.md"
    install -Dm644 docs/install.md "$pkgdir/usr/share/doc/$pkgname/install.md"
    install -Dm644 NOTICE "$pkgdir/usr/share/doc/$pkgname/NOTICE"
    install -Dm644 THIRD-PARTY-LICENSES \
        "$pkgdir/usr/share/doc/$pkgname/THIRD-PARTY-LICENSES"
    install -Dm644 LICENSE "$pkgdir/usr/share/licenses/$pkgname/LICENSE"
    bash dist/install-font-licenses.sh \
        "$pkgdir/usr/share/licenses/$pkgname/fonts"
}
```

`options=('!lto')` is needed when `makepkg.conf` enables `lto`. From v0.17.6 the
build compiles the C code of the `ring` crate, and Rust cannot link those
objects when GCC writes them as LTO bytecode.

Build and install:

```sh
cd ~/pkgbuilds/odytty
makepkg -si
```

Verify pacman ownership and version tracking:

```sh
pacman -Qi odytty
pacman -Qo /usr/bin/odytty \
  /usr/share/applications/io.unfinished_works.odytty.desktop
odytty --show-config
odytty --version
```

Use `pkgrel=1` for the first packaging revision of a source release. If the
source does not change but the PKGBUILD does, keep `pkgver` at the source
version and bump `pkgrel`.

## Command-Line Surface

Plain `odytty` opens the native terminal with your default shell. To run a
command directly inside OdyTTY:

```sh
odytty -e btop
odytty --working-directory /tmp -e sh -lc 'pwd; exec "$SHELL"'
odytty --title Monitor -e btop
odytty --app-id com.example.Monitor -e btop
odytty --class=com.example.Monitor -e btop
odytty --hold -e sh -lc 'exit 7'
```

Theming, fonts, and configuration are primarily driven by OdyTTY's in-app menus
(the settings panel, theme/font pickers, and the `Ctrl+Shift+P` command palette),
which change things live with a preview. These introspection commands are the
scriptable alternative - they print a snapshot and exit, which is handy for
verifying an install, automation, or wiring launchers:

```sh
odytty --version        # print the installed version
odytty --list-themes    # list built-in themes
odytty --list-fonts     # list discoverable font files, marking monospace rows
odytty --show-config    # print the effective configuration
odytty --core-smoke     # print a parser/core smoke transcript
```

`--list-themes` prints the 145 built-in themes as stable
`name`/`appearance`/`family` rows. `--list-fonts` prints discoverable
system font files. `--show-config` prints the stable effective-config subset,
including `symbol_fallback` and the resolved `symbol_font_source` fallback
chain. See [the settings authority](runtime-knobs.md) for every key, default,
range, and environment variable.

On Linux, `--app-id` and `--class` are equivalent launch options. Both accept
space and equals forms. The value overrides only that window's Wayland
`app_id` and X11 `WM_CLASS` class; the X11 instance remains `odytty`. Without
either option, the window keeps `io.unfinished_works.odytty`, and an override
does not rename the installed desktop entry, icon, or `StartupWMClass`.

`--hold`, `--hold=true`, and `--hold=false` control the initial local command
and default to false. A held exit remains visible with its numeric exit status,
or an explicit unknown/possible-signal result, until the next keypress closes
the exited pane. Later sessions do not inherit hold, and a dropped remote
session's reconnect prompt retains precedence. The
[launch CLI reference](runtime-knobs.md#launch-cli) gives the full lifecycle
behavior.

On Unix, OdyTTY also hosts detached sessions that outlive the window:

```sh
odytty new --detached -e btop              # start a detached session, prints id=<id>
odytty new --app-id=com.example.Monitor    # parsed but not persisted
odytty list                                # list live detached sessions
odytty attach                              # reattach the only live session (or list choices)
odytty attach <id>                         # reattach a specific session in a native window
odytty attach --diagnostic <id>            # print one status line without attaching
```

For launcher compatibility, `odytty new` accepts both `--app-id` / `--class`
aliases in space and equals forms. Detached creation has no window, so the value
is not written into host metadata and does not affect a later
`odytty attach`, which uses the packaged default identity.

On non-macOS Unix systems, detached sessions require `XDG_RUNTIME_DIR` to be set;
their owner-private sockets live under `$XDG_RUNTIME_DIR/odytty/`. macOS falls
back to its per-user temporary directory. The
[detached-session CLI reference](runtime-knobs.md#detached-session-cli) covers
metadata-only listings, reattachment, snapshot streaming, failure behavior,
bounded scrollback, socket privacy, and the idle timeout.

## Configuration Files

OdyTTY reads an optional config file at one of these platform locations:

```text
Windows: %APPDATA%\odytty\odytty.conf
Unix:   $XDG_CONFIG_HOME/odytty/odytty.conf
```

On Unix it falls back to `$HOME/.config/odytty/odytty.conf` when
`XDG_CONFIG_HOME` is unset. User themes are loaded from the theme directory
alongside it:

```text
Windows: %APPDATA%\odytty\themes
Unix:   $XDG_CONFIG_HOME/odytty/themes
```

The file is line-based `key = value`; environment variables set at startup
override matching keys. See [`docs/runtime-knobs.md`](runtime-knobs.md) for every key, default, and
range, [`docs/keybindings.md`](keybindings.md) for the keyboard reference, and
[`docs/accessibility.md`](accessibility.md) for color-vision-deficiency modes, the minimum-contrast
floor, and the bell.

## What The Desktop Entry Does

`dist/linux/io.unfinished_works.odytty.desktop` registers OdyTTY as a GUI
application in the `System` and `TerminalEmulator` categories:

```ini
Exec=odytty
Terminal=false
Categories=System;TerminalEmulator;
X-TerminalArgExec=-e
X-TerminalArgDir=--working-directory=
X-TerminalArgTitle=--title=
X-TerminalArgAppId=--app-id=
X-TerminalArgHold=--hold
```

The entry uses the OdyTTY icon name. Packages should install the SVG and PNG
assets under the hicolor icon theme, for example:

```text
/usr/share/icons/hicolor/scalable/apps/io.unfinished_works.odytty.svg
/usr/share/icons/hicolor/256x256/apps/io.unfinished_works.odytty.png
```

`dist/linux/io.unfinished_works.odytty.metainfo.xml` gives AppStream-aware
tools a stable application id, license, summary, homepage, bug tracker, and
release version. It belongs in:

```text
/usr/share/metainfo/io.unfinished_works.odytty.metainfo.xml
```

## Terminfo

OdyTTY runs child shells with:

```text
TERM=xterm-256color
COLORTERM=truecolor
TERM_PROGRAM=odytty
TERM_PROGRAM_VERSION=<installed version>
```

This contract enables truecolor and program detection while keeping the
widely-installed xterm terminfo entry for local shells, remote SSH hosts, and
`sudo` environments. Do not package an OdyTTY-specific terminfo entry until the
binary also starts using that `TERM` value and the release documents remote-host
setup.

## Default Terminal

Linux does not have one universal default-terminal mechanism. App launchers,
file managers, desktop environments, and scripts use different conventions.

### LFS Or Other Manual Systems

On a Linux From Scratch-style system, app launcher registration usually means
installing the binary and `.desktop` file as shown above. To make shell scripts
that respect `$TERMINAL` choose OdyTTY:

```sh
export TERMINAL=odytty
```

Put that in the environment setup used by the desktop session, not only an
interactive shell startup file, if graphical applications need to see it.

For a keyboard shortcut such as `Ctrl+Alt+T`, configure the shortcut in the
desktop environment or window manager to run:

```sh
odytty
```

### `xdg-terminal-exec`

Some systems use the proposed `xdg-terminal-exec` default-terminal mechanism.
That system selects terminal emulators from installed desktop entries and a
preference file such as:

```text
$HOME/.config/xdg-terminals.list
```

The desktop entry advertises OdyTTY's command execution arguments:

```ini
X-TerminalArgExec=-e
X-TerminalArgDir=--working-directory=
X-TerminalArgTitle=--title=
X-TerminalArgAppId=--app-id=
X-TerminalArgHold=--hold
```

`xdg-terminal-exec` can therefore translate an application-id request to
`--app-id=<value>` and a keep-open request to `--hold`, alongside command,
directory, and title requests. The app-id flag changes only that Linux window's
Wayland `app_id` / X11 `WM_CLASS` class; it does not rename the installed
desktop entry, icon, or `StartupWMClass`. With no application-id request, the
window retains `io.unfinished_works.odytty`. Hold is off by default and applies
only to the launched window's initial local command.

Then a user can prefer OdyTTY with:

```sh
printf 'io.unfinished_works.odytty.desktop\n' > "$HOME/.config/xdg-terminals.list"
```

### Debian-Style `x-terminal-emulator`

Debian-family systems often use `update-alternatives` for
`x-terminal-emulator`. A package can register OdyTTY as an alternative:

```sh
sudo update-alternatives --install \
  /usr/bin/x-terminal-emulator x-terminal-emulator /usr/bin/odytty 50
sudo update-alternatives --config x-terminal-emulator
```

On systems without `update-alternatives`, this mechanism does not exist unless
the distribution or local system owner installs it.

### macOS

macOS has no OS-level "default terminal" setting. Unlike the default browser
or mail app, macOS exposes no system preference to replace Terminal.app as the
terminal other applications hand console programs off to; Terminal.app remains
the system default. Launch OdyTTY directly instead - from **Launchpad**, from
**Spotlight** (⌘-Space, type "OdyTTY"), or from a **Dock** icon. A Homebrew
cask install places `OdyTTY.app` in `/Applications`, so it appears in Launchpad
and Spotlight automatically and can be dragged to the Dock to pin it.

Windows likewise cannot yet be set as the system default terminal - the
Windows section above explains why (the default-terminal handoff protocol is
not implemented). Launch it directly there too.

## Troubleshooting

### Slow rendering / software adapter

OdyTTY renders on the GPU through `wgpu` (Vulkan on Linux, Metal on macOS,
Direct3D 12 on Windows, GL as a fallback). If the terminal feels very slow even
with all visual effects turned off, the most common cause is that no hardware
GPU adapter was available and the graphics stack silently fell back to a
**software rasterizer**, which does all rendering on the CPU.

**How to check which adapter is in use.** Two ways report the same information:

- The **About panel** (open the command palette with `Ctrl+Shift+P` and select
  *About*, or the settings panel's About tab) shows the active renderer's
  adapter name, backend, and device class.
- On startup OdyTTY logs one line naming the adapter, backend, and device
  class, e.g. `odytty: GPU adapter: llvmpipe (LLVM 17.0.6, 256 bits) (Vulkan,
  Cpu)`. It goes to the rotated log (`~/.local/state/odytty/odytty.log` on
  Linux) and to stderr when that is visible, so the adapter identity survives
  even when a launcher discards stderr. Accelerated GL reads a real renderer
  with backend `Gl` (for example a name containing `virgl` inside a VM); a
  software adapter reads `llvmpipe` or `lavapipe`, and OdyTTY adds a warning:
  `odytty: WARNING: rendering in software (...); expect low performance`.

**What a software adapter means.** Names such as **llvmpipe** or **lavapipe**
(Mesa's software renderers), **SwiftShader** (Google's software renderer), or a
device class of **Cpu** indicate CPU-only rendering. On Windows, **Microsoft
Basic Render Driver** (WARP) is the equivalent software fallback. Software
rendering works correctly but is far slower than a real GPU - especially on
older hardware.

**Common fixes.**

- **Linux:** install the Vulkan driver for your GPU. On Debian/Ubuntu that is
  `mesa-vulkan-drivers` (plus `vulkan-tools` for `vulkaninfo`); on Arch it is
  `vulkan-icd-loader` together with the vendor package (`vulkan-radeon`,
  `vulkan-intel`, or `nvidia-utils`). Verify with `vulkaninfo | head` - if it
  reports only llvmpipe, the hardware ICD is still missing. Over remote/SSH or
  in a VM without GPU passthrough, software rendering may be the only option.
- **Windows:** install the latest GPU vendor driver (NVIDIA/AMD/Intel). WARP is
  usually selected only when no hardware driver is present, e.g. in a bare VM or
  a fresh install before drivers are added.
- **macOS:** Metal is always hardware-backed on supported machines; a software
  adapter here is unusual and typically indicates a virtualized environment.

GL windows share one presentation device and retain separate surfaces. A GPU
device loss pauses the attached GL windows until OdyTTY is restarted; an ordinary
window close does not retire the shared device.

### No Vulkan adapter, accelerated GL, and virtual machines

On Linux OdyTTY prefers a Vulkan adapter but does not require one:

- When no Vulkan adapter is present it selects accelerated OpenGL/GLES (Mesa)
  instead of failing to start; a CPU software rasterizer (llvmpipe or lavapipe)
  is the last resort and is slow.
- The accelerated backends are tried first and OpenGL is reached on a second
  attempt, so a machine with a working Vulkan driver never initializes the GL
  stack it will not draw through. This is a startup-cost decision only: GL
  remains a fully supported path, and a machine that needs it lands on it
  automatically, including when the first attempt finds nothing better than a
  software rasterizer.
- Accelerated GL is a real GPU path: the About panel and the startup log show
  backend `Gl` with a hardware renderer name.
- On this path text is drawn in grayscale rather than subpixel (accelerated GL
  has no dual-source blending) and a few effects may be unavailable; that is
  expected, not a fault.

**Virtual machines.** In a guest, OdyTTY needs either a Vulkan adapter or an
accelerated GL stack:

- If the guest exposes accelerated GL (virgl or virtio-gpu with a render node)
  OdyTTY uses it and runs on the GPU.
- If the guest has neither, it falls back to software rendering, which works but
  is slow.
- To exercise the Vulkan path in a guest without passthrough, install Mesa's
  software Vulkan (on Arch, `sudo pacman -S vulkan-swrast` provides lavapipe);
  note that is still CPU rendering and slow.
- For hardware acceleration, enable virgl (GL) or Venus (Vulkan) in the
  hypervisor.

**Forcing a backend.** Standard `wgpu` environment overrides are honored, so a
backend can be forced for debugging with `WGPU_BACKEND=gl` or
`WGPU_BACKEND=vulkan`. An explicit request is used exactly as given: the staged
bring-up above is skipped entirely, so a forced backend that cannot produce an
adapter fails visibly instead of quietly succeeding through another one.
