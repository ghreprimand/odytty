# Release notes

Published release: **v0.17.7**.

A short guide to what each OdyTTY release adds or improves for everyday use.
For the detailed development history, see the [devlog](../../DEVLOG.md).

| Release | Highlights |
| --- | --- |
| [v0.17.7](0.17.7.md) | Starts on Windows PCs without the Visual C++ runtime, asks everyone once about update checks, a How to update button on the update notice, an AUR package that builds with stock settings, a shorter README and corrected guides. |
| [v0.17.6](0.17.6.md) | Optional update notifications off by default, a running-font query, DECXCPR replies, Kitty image numbers on display and delete, refusal of partial Kitty file and shared-memory reads, whole soft-wrapped URL and path opening, macOS file-open confirmation, and session host and Windows console runtime diagnostics. |
| [v0.17.5](0.17.5.md) | Cluster ownership and font shaping beyond the tuned script groups, joining scripts beyond Arabic including fallback faces, right-to-left paragraphs and alternate-screen bidi display, wide-owner block cursors, ASCII and Grantha fallback, macOS color keycaps, Windows transparency, the bundled Windows ConPTY runtime for Sixel, color emoji in layered replay previews, the macOS child locale, image extent consistency, X11 tab release, startup ambiguous width and detached launches. |
| [v0.17.0](0.17.0.md) | International text ownership, script shaping, optional bidi display, alternate zero, SVG color glyphs and legacy symbols. |
| [v0.16.1](0.16.1.md) | AppImage update information and the companion zsync asset for AppImage update tools such as AppImageUpdate. |
| [v0.16.0](0.16.0.md) | Read-only panes, guarded broadcast input, macOS secure keyboard input, moving tabs and panes between windows, stacked and floating layouts, scrollback export, an Ambiguous width preference, and a Windows first-command placement fix. |
| [v0.15.8](0.15.8.md) | On macOS, an untouched window's idle CPU returns to about zero. A per-tick event-loop proxy clone had been re-waking the macOS run loop since v0.15.0. |
| [v0.15.7](0.15.7.md) | Wayland windows no longer stall after a hidden workspace, and merging the primary window keeps workspace autosave. |
| [v0.15.6](0.15.6.md) | Long cursor moves glide without pausing again, and overflowing right-click menus scroll predictably. |
| [v0.15.5](0.15.5.md) | Maintained font parsing with unchanged text rendering, Wayland repaint recovery, and an idle CPU fix. |
| [v0.15.0](0.15.0.md) | A dedicated quick terminal, owner-scoped local automation and control CLI, confirm-first external file drop, keyboard-first window merge, and the Electric Blue theme. |
| [v0.14.0](0.14.0.md) | Named profiles, external palette following, Session Navigator, and targeted hardening. |
| [v0.13.0](0.13.0.md) | Risky-paste previews, command-output actions, and completion and progress monitoring. |
| [v0.12.2](0.12.2.md) | Correct cursor controls for multiline progress redraws. |
| [v0.12.1](0.12.1.md) | Isolate reused SSH connections by effective destination. |
| [v0.12.0](0.12.0.md) | Lower memory use, graphics compatibility, and build provenance. |
| [v0.11.1](0.11.1.md) | Theme Builder back navigation and a steadier editing layout. |
| [v0.11.0](0.11.0.md) | Inline graphics, color-vector emoji, theme capture, and signed checksums. |
| [v0.10.0](0.10.0.md) | Resize and zoom feedback, input correctness, and reliability improvements. |

These summaries cover v0.10.0 onward, including intervening patch releases.
Earlier releases remain available in the full release history and devlog.

The v0.14.0 tag contains stale README/TODO release-status text. The
[v0.14.0 documentation correction](0.14.0.md#documentation-correction) records
the discrepancy; the published tag and archive remain unchanged.

[Install and update](../install.md) | [All published releases](https://github.com/ghreprimand/odytty/releases)
