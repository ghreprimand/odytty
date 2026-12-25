# OdyTTY

Published release: **v0.17.7**.

**A GPU-rendered terminal with a retro look, 145 themes, and settings in its own menus.**

[Website](https://odytty.unfinished-works.com) |
[Latest release](https://github.com/ghreprimand/odytty/releases/latest) |
[Release notes](docs/releases/README.md) |
[Documentation](docs/README.md) |
[Issues](https://github.com/ghreprimand/odytty/issues)

![OdyTTY rendering a colorized git graph, project tree, and truecolor gradients under the default theme with bloom](assets/demo.png)

## What It Is

OdyTTY is a terminal for Linux, macOS, and Windows. It runs your usual shell and
draws text, images, and effects on the graphics card. It is pre-1.0 software, and
Linux is the main platform.

- **Tabs, split panes, and workspaces**, with layouts you can save and reopen.
- **145 built-in themes**, backgrounds, transparency, and optional CRT and bloom.
- **Settings inside the app**, with a live preview and a command palette.
- **Images, color emoji, ligatures, and many scripts.**
- **Remote work:** an SSH connection manager, and sessions that outlive the
  window on Linux and macOS.
- **Accessibility and privacy:** contrast, color-vision, and motion controls. No
  account and no telemetry. An optional check for new releases is off until you
  turn it on; it asks api.github.com at most once a day and never downloads or
  installs an update. [What the check sends](docs/features.md#update-notifications).

## Install

### Linux

For Debian, Ubuntu 24.04 or later, Fedora, and other 64-bit Intel or AMD systems.
Paste this into a terminal:

```sh
curl -fsSL https://raw.githubusercontent.com/ghreprimand/odytty/master/dist/install.sh | bash
```

It may ask for your password. It verifies the signed release before installing
it, but not the script itself. To check the script first, use the
[verified install](docs/install.md#installer-and-verified-manual-download).
On [Ubuntu 22.04](docs/install.md#ubuntu-2204) or
[openSUSE](docs/install.md#opensuse), follow the linked steps instead. Other
choices: [`.deb`, `.rpm`, tarball, or AppImage](docs/install.md#linux).

### Arch Linux

Install the `odytty` package from the AUR with your AUR helper:

```sh
paru -S odytty
```

With `yay`, run `yay -S odytty`. No helper? Follow the
[manual AUR steps](docs/install.md#arch-linux-aur).

### macOS

For Apple Silicon Macs, with [Homebrew](https://brew.sh) 7.0 or newer. Run these
one at a time:

```sh
brew tap ghreprimand/odytty
```

```sh
brew install --cask odytty
```

If Homebrew refuses an "untrusted tap", run `brew trust ghreprimand/odytty`, then
repeat the second command. The app is not notarized by Apple, so the installer
[clears the macOS download flag](docs/install.md#homebrew-recommended) for you.
On an Intel Mac, [build from source](docs/install.md#build-from-source).

### Windows

For 64-bit Windows. In PowerShell, with [Scoop](docs/install.md#scoop)
installed, run these one at a time:

```powershell
scoop install git
```

```powershell
scoop bucket add odytty https://github.com/ghreprimand/odytty
```

```powershell
scoop install odytty
```

The app is unsigned. If Windows shows "Windows protected your PC", choose **More
info**, then **Run anyway**. If you use the
[portable zip](docs/install.md#portable-zip) instead, keep the whole folder:
`runtime` and `licenses` must stay beside `odytty.exe`.

### Build From Source

The [source build guide](docs/install.md#build-from-source-1) covers every
platform, from the build tools to an installed app.

## Update

Use the method you installed with. Your settings are kept.

**Linux command:** run the same command again.

```sh
curl -fsSL https://raw.githubusercontent.com/ghreprimand/odytty/master/dist/install.sh | bash
```

**Arch Linux:** update your system, which includes OdyTTY (or `yay -Syu`).

```sh
paru -Syu
```

**macOS with Homebrew:**

```sh
brew update
```

```sh
brew upgrade --cask odytty
```

**Windows with Scoop:** close OdyTTY first.

```powershell
scoop update
```

```powershell
scoop update odytty
```

**Anything else:** see the steps for a
[`.deb`, `.rpm`, tarball, or AppImage](docs/install.md#updating), the
[macOS zip](docs/install.md#updating-1), the
[Windows zip](docs/install.md#updating-2), or a
[source build](docs/install.md#update-a-source-build).

## First Steps

Open OdyTTY from your app menu, or run `odytty`. The keys are the same on every
platform; on a Mac, use Control, not Command.

| To do this | Press |
| --- | --- |
| Open Settings | `Ctrl+Shift+,` |
| Open the command palette | `Ctrl+Shift+P` |
| Choose a theme | `Ctrl+Shift+H` |
| Copy, paste | `Ctrl+Shift+C`, `Ctrl+Shift+V` |

## Learn More

- [Install and update guide](docs/install.md), with troubleshooting
- [Feature guide](docs/features.md), with
  [platform support and known gaps](docs/features.md#platform-support-and-known-gaps)
- [Settings guide](docs/settings-guide.md) and
  [full settings reference](docs/runtime-knobs.md)
- [Keyboard shortcuts](docs/keybindings.md) and
  [accessibility](docs/accessibility.md)
- [All documentation](docs/README.md), including design and test records
- [Current work](TODO.md) and the [roadmap](docs/full-build-roadmap.md)

## Contributing, Security, And License

Contributions are welcome: start with [CONTRIBUTING.md](CONTRIBUTING.md). Report
security problems privately, as described in
[SECURITY.md](SECURITY.md#reporting-a-vulnerability).

OdyTTY is licensed under **GPL-3.0-only**; see [LICENSE](LICENSE).
Copyright (C) 2026 Unfinished Works and the OdyTTY contributors. The OdyTTY name
and branding are separate from the source license; see [NOTICE](NOTICE).
