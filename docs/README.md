# OdyTTY Documentation

[Project overview](../README.md) | [Website](https://odytty.unfinished-works.com)

This index groups current guides, design contracts, and historical evidence.
Documents in the source tree may describe unreleased changes; use the matching
tag for shipped behavior and the [release index](releases/README.md) for current
publication status and corrections.

[Documentation maintenance policy](documentation-policy.md) defines these scopes
and the checks used during release preparation.

## Start Here

- [Release notes](releases/README.md) - concise highlights for each release,
  including patch releases from v0.10.0 onward.
- [Install guide](install.md) - setup, updates, checksums, source builds, and
  troubleshooting.
- [Feature reference](features.md) - terminal behavior and native workflows.
- [Paste safety](features.md#paste-safety) - exact warning triggers, dialog
  choices, shell-controlled bracketed-paste behavior, and cancellation rules.
- [Settings guide](settings-guide.md) - shipped defaults and useful opt-ins.
- [Runtime reference](runtime-knobs.md) - every setting and command-line
  surface.

## Use And Customize

- [Named profiles](profiles.md) - reusable launch contexts, the Profile Manager,
  defaults, precedence, launch surfaces, and switching.
- [Annotated config](odytty.conf.example) - a commented configuration starting
  point.
- [Keybindings](keybindings.md) - shortcuts and rebinding.
- [Buttons](buttons.md) - the program-defined clickable-output protocol.
- [Accessibility](accessibility.md) - readability and motion controls.
- [Notifications](notifications.md) - bounded OSC progress, completion, and
  pane-monitor policy.
- [Diagnostics](diagnostics.md) - logs, recovery, and support information.

## Visual System

- [Themes](themes.md)
- [Effects](effects.md)
- [Graphics](graphics.md)
- [Shaping roadmap](shaping-roadmap.md)
- [Visual architecture](visual-architecture.md)
- [HiDPI validation](hidpi-validation.md)

Together these cover the renderer, visual effects, inline media, themes, and
scaling behavior.

## Architecture And Design

- [Product specification](../SPEC.md)
- [Interactive paths design](interactive-paths-design.md)
- [Panes and sessions design](panes-and-sessions-design.md)
- [Session attach launcher design](session-attach-launcher-design.md)
- [v0.13.0 foundation contract](v0.13.0-foundation.md)
- [v0.14.0 profiles foundation](v0.14.0-profiles-foundation.md)
- [v0.14.0 session navigator](v0.14.0-session-navigator.md)
- [v0.14.0 external palette following](v0.14.0-external-palette.md)
- [v0.15.0 ownership and platform contracts](v0.15.0-foundation.md)

## Stabilization And Evidence

- [Pre-1.0 acceptance contract](pre-1.0-acceptance.md)
- [External security review closure](security-review-2026-09.md)
- [Stabilization and release-channel policy](stabilization-policy.md)
- [Historical stabilization baseline](stabilization-baseline.md)
- [v0.10.0 baseline](v0.10.0-baseline.md)
- [Coverage evidence](coverage-evidence.md)
- [Mutation-testing policy](mutation-testing.md)
- [Manual-validation matrix](manual-validation.md)
- [v0.15.0 platform acceptance record](acceptance/v0.15.0.md)
- [Real-application smoke matrix](compatibility/real-application-smoke.md)
- [Compatibility corpus and regression intake](compatibility/corpus.md)
- [External daily-driver protocol](external-daily-driver.md) (draft, not started)
- [Parser and graphics fuzzing guide](../fuzz/parser_graphics/README.md)
- [Native decomposition record](native-decomposition.md)
- [Comparative benchmark protocol](benchmark-protocol.md)
- [Internal regression measurement protocol](internal-benchmark-protocol.md)
- [Benchmark harness and operator guide](../scripts/bench-protocol/README.md)
- [Comparative benchmark apparatus statement](benchmark-apparatus.md)
- [Comparative benchmark results: W6 idle and software endpoints](benchmark-results.md)
- [Memory model, measurement, and target](memory.md)
- [Terminal threat model](threat-model.md)
- [Pinned vttest methodology and results](compatibility/vttest.md)
- [Dynamic-analysis lanes](dynamic-analysis.md)

These documents distinguish reproducible evidence and executed results from
unsupported, skipped, deferred, and unmeasured surfaces. The compatibility
corpus turns conformance, real-application, differential, parser, and fuzz
findings into permanent regressions; the vttest runner, fuzzing, and mutation
testing cover conformance and hostile paths. None of this replaces wider
third-party soak exposure.

## Packaging And Release

- [Packaging guide](../PACKAGING.md)
- [Release guide](release.md)
- [AUR runbook](../dist/aur/README.md)
- [Homebrew runbook](../dist/homebrew/README.md)

## History And Roadmap

- [Current work](../TODO.md)
- [Development log index and monthly archives](../DEVLOG.md)
- [Full build roadmap](full-build-roadmap.md)
- [Idle-wakeups investigation](idle-wakeups-investigation.md)

## Contributing And Security

- [Contributing](../CONTRIBUTING.md)
- [Security policy](../SECURITY.md)
- [License](../LICENSE)
- [Branding notice](../NOTICE)
