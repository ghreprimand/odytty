// SPDX-License-Identifier: GPL-3.0-only
//! Native window + GPU surface (Linux-first, Wayland-native).
//!
//! This module owns the seam between the OS window/event loop, the GPU surface,
//! and the rest of OdyTTY. Its core pieces:
//!
//! - **Window lifecycle** - a `winit` window that opens and closes cleanly.
//! - **GPU surface bring-up** - a `wgpu` surface/device/queue that survives
//!   resize.
//! - **Glyph text rendering** - the `crate::text` atlas is uploaded to an
//!   `R8Unorm` texture and the `crate::grid` geometry is drawn as textured
//!   quads with the shared `cell.wgsl` pipeline, so the window shows readable
//!   monospaced text.
//!
//! The surface is cleared to the active theme's clear color before the cell
//! geometry is drawn over it. The theme (selected by `ODYTTY_THEME`, defaulting
//! to the plain baseline) also sets the default foreground/background used for
//! `Color::Default` cells. Themes are presentation-only: they never touch the
//! terminal core or cell attributes (see [`crate::theme`]).
//!
//! This is a full terminal, not a prototype: PTY output is rendered live and
//! keyboard input is encoded and written back to the PTY (via the shared
//! [`crate::input`] encoder), and the layer now carries the shipped feature set
//! -- panes/splits, workspaces, session attach/detach and the unified Session
//! Navigator, the connection manager, profile manager, theme builder, replay,
//! and the Odyssey visual treatments (bloom/CRT post-processing in `gpu/post.rs`,
//! cursor trail/streak, new-row fade, scroll and graphics animation). The
//! per-submodule doc comments below are the authoritative description of each
//! piece.
//!
//! ## Ownership split
//!
//! The native app keeps the owned terminal core (`crate::core`) separate from
//! windowing, GPU rendering, and the Odyssey visual layer:
//!
//! - **Event loop** - `winit` owns the OS window, input events, and resize.
//! - **GPU surface/device** - `wgpu` owns the surface, device, queue, and swap
//!   chain, presenting frames (including the post-processing passes) to the
//!   window.
//! - **Glyph atlas / text renderer** - a CPU-rasterized monospace glyph atlas
//!   (`crate::text`) uploaded to a `wgpu` texture; cells drawn as textured quads.
//! - **Grid presentation** - maps an owned-core `Snapshot` to positioned cell
//!   quads via `crate::grid`, with no terminal semantics in the renderer.
//!
//! ## Linux / Wayland
//!
//! `winit` compiles in both Wayland and X11 backends and selects Wayland at
//! runtime when `WAYLAND_DISPLAY` is set, so under Hyprland this is a native
//! Wayland surface (no XWayland). `wgpu` presents to that surface via its
//! default backends (Vulkan on Linux), so the GPU path is Wayland-native too.

mod about;
mod app;
mod automation;
// The attach client (Unix-domain socket transport to a detached session-host)
// is Unix-only; the attach overlay UI stays cross-platform with an empty list.
#[cfg(unix)]
mod attach;
mod bindings;
mod broadcast;
mod clipboard;
mod command_export;
mod connection_form;
mod connection_overlay;
mod context_menu_ui;
mod copy_mode;
mod cursor;
mod cvd_theme;
mod display_text;
mod event_waker;
mod file_drop;
mod float_layout;
mod font_picker;
mod gpu;
mod image_decode;
mod image_layer;
mod instance_lock;
mod key_event_diagnostics;
mod key_remap_ui;
mod layout;
#[cfg(target_os = "macos")]
mod macos_open_with;
mod merge_picker;
mod notifications;
mod onboarding;
mod open_with_overlay;
mod options;
mod output_recorder;
mod overlay;
mod palette_overlay;
pub(crate) mod panic_log;
mod paste_policy;
mod persistence;
mod profile_manager;
mod profile_picker;
mod pty;
mod pty_writer;
mod quick_terminal;
mod render_helpers;
mod replay_overlay;
mod resize;
mod save_dialog;
mod scrollback_export;
mod search_ui;
mod secure_input;
mod session;
mod session_attach_overlay;
mod session_navigator;
mod settings_panel;
mod shell_discovery;
mod texture_limits;
mod theme_builder;
mod theme_picker;
mod viewport;
mod watchdog;
/// Native Wayland external file drop (v0.15.0 C). Linux only: winit's
/// Wayland backend emits no drop event, so a second non-owning
/// `wl_data_device` on winit's display supplies it. X11/macOS/Windows keep
/// their existing winit drop paths.
#[cfg(target_os = "linux")]
mod wayland_file_drop;
mod window_icon;
mod window_owner;
mod workspace_picker;

#[cfg(test)]
mod gpu_tests;
#[cfg(test)]
mod image_batch_tests;
#[cfg(test)]
mod image_layer_tests;
#[cfg(test)]
mod image_session_cache_tests;
#[cfg(test)]
pub(in crate::native) mod test_support;
#[cfg(test)]
mod tests;

use std::sync::{Arc, Mutex};
use std::time::Instant;

use crate::core::{RgbColor, Terminal};
use crate::pty::PtySession;
use crate::settings::Settings;
use crate::text;

use winit::event_loop::{ControlFlow, EventLoop, EventLoopProxy};

pub use options::{NativeCommand, NativeError, NativeOptions};
pub(crate) use viewport::WindowPadding;

use app::App;
use pty::{PtyWriter, UserEvent, spawn_pty_pump};
use session::{
    Session, SessionToken, WorkspaceSet, apply_local_backend_caps, seed_initial_working_directory,
};

/// One visible image placement projected into a pixel-space rectangle and a UV
/// rectangle, exactly as the renderer projects it for a pane whose grid starts at
/// `origin` (`[0.0, 0.0]` for a lone pane). Hidden from the documentation: it
/// exists so the pixel-smoke suite composites with the production projection
/// instead of a copy of it.
#[doc(hidden)]
pub fn image_placement_rect_uv(
    placement: &crate::graphics::VisiblePlacement,
    image_width: u32,
    image_height: u32,
    cell: crate::atlas::CellSize,
    origin: [f32; 2],
) -> Option<([f32; 4], [f32; 4])> {
    image_layer::placement_quad_with_origin(placement, image_width, image_height, cell, origin)
        .map(|quad| (quad.rect, quad.uv))
}

pub fn run_native(options: NativeOptions, settings: Settings) -> Result<(), NativeError> {
    panic_log::install_panic_hook();

    let (settings, startup_plan, startup_warnings) =
        app::profile_launch::resolve_startup_launch(&options, settings);
    for warning in startup_warnings {
        tracing::warn!(warning = %warning, "profile launch notice");
    }

    let event_loop = EventLoop::<UserEvent>::with_user_event()
        .build()
        .map_err(|err| NativeError::EventLoop(err.to_string()))?;
    event_loop.set_control_flow(ControlFlow::Wait);

    // Elect a single primary instance. The lock is held for the
    // whole process lifetime (this binding is never dropped until `run_native`
    // returns). Only the primary of a bare launch autosaves and restores the
    // workspace shape (see `claim_launch_shape_ownership` below); a
    // second concurrent window runs with `is_primary == false` and stays inert
    // on both, so two windows never race on `workspaces.json`.
    let instance_lock = instance_lock::PrimaryInstanceLock::acquire();
    let is_primary = instance_lock.is_some();
    // Optional update notifications: only the primary process schedules
    // automatic checks, and a finished worker wakes the loop through one
    // payload-free event. Installing these starts nothing.
    crate::update::runtime::set_primary(is_primary);
    let update_wake = event_loop.create_proxy();
    crate::update::runtime::install_waker(move || {
        let _ = update_wake.send_event(UserEvent::UpdateChanged);
    });

    // Select the presentation theme once via Settings and apply its default cell
    // colors process-wide before any rendering. This only
    // affects how Color::Default paints; the terminal core is unaware of it.
    // Publish the *effective* theme so a launch-time `cvd_mode` is honored
    // from the first frame. Off (the default) returns the authored theme
    // unchanged, so the plain path is byte-identical.
    let theme =
        cvd_theme::effective_theme(&settings.theme, settings.cvd_mode, settings.cvd_strength);
    text::set_default_colors(theme.foreground, theme.background);
    text::set_ansi_palette(&theme.palette);
    // Publish the minimum-contrast floor process-wide before the first
    // frame so a launch-time `ODYTTY_MIN_CONTRAST` is honored immediately; the
    // grid resolve seam reads it per cell. The reload path republishes it on
    // change. Passthrough at the default 1.0, so the plain path is unchanged.
    text::set_min_contrast(settings.effective_min_contrast());
    // Publish the synthetic-styles kill switch process-wide before the GPU
    // surface (and its glyph atlas) is built on resume, so a launch-time
    // `synthetic_styles = off` is honored from the first frame. The config
    // reload path republishes it on change (see `apply_reloadable_values`).
    crate::settings::set_synthetic_styles_enabled(settings.synthetic_styles);
    // Publish the RV2 geometric box-drawing switch before the atlas is built;
    // the reload path republishes it and the renderer rebuilds when it flips.
    crate::settings::set_geometric_boxdraw_enabled(settings.geometric_boxdraw);
    // Publish contextual shaping before the GPU renderer is created.
    crate::settings::set_ligatures_enabled(settings.ligatures);
    crate::settings::set_script_shaping_enabled(settings.script_shaping);
    crate::settings::set_ligature_ss01_enabled(settings.ligature_ss01);
    crate::settings::set_ligature_ss02_enabled(settings.ligature_ss02);
    // Publish the alternate-zero control before the body faces are loaded.
    crate::settings::set_font_zero_enabled(settings.font_zero);
    // Publish the RV6 symbol fallback knobs before the atlas is built; the
    // reload path republishes them and the renderer re-resolves/rebuilds when
    // either value changes.
    crate::settings::set_symbol_fallback_enabled(settings.symbol_fallback);
    crate::settings::set_symbol_font_path(settings.symbol_font.clone());
    // Publish the SYMMAP override map before the atlas is built; the reload path
    // republishes it and the renderer re-resolves/rebuilds when the map changes.
    crate::settings::set_symbol_map(settings.symbol_map.clone());
    // Shared terminal model, sized to the initial grid. The pump thread writes
    // to it; the UI thread snapshots from it.
    let local_hostname = crate::local_hostname::get();
    let mut model = Terminal::new(options.initial_grid.columns, options.initial_grid.rows);
    model.set_local_hostname(local_hostname.clone());
    seed_initial_working_directory(&mut model, options.working_directory.as_deref());
    seed_launch_session_model(&mut model, &settings);

    // Spawn the shell PTY before wrapping the model so the backend capabilities
    // can be applied to the model first. The spawn has no dependency on
    // `terminal`, so this ordering is safe; the reader/writer/pump wiring stays
    // below as before.
    // `initial_grid` is a placeholder until the window measures its real
    // grid, so the child is held until that first resize (Windows only; see
    // `crate::pty::spawn_held`).
    let session = crate::pty::spawn_held(|| {
        if let Some(command) = &options.command {
            PtySession::spawn_exec_from(
                options.initial_grid,
                command.program.clone(),
                command.args.clone(),
                options.working_directory.clone(),
                crate::cwd::DirectorySource::Explicit,
            )
        } else if let Some(plan) = startup_plan.as_ref() {
            crate::profiles::spawn_local_plan(options.initial_grid, plan)
        } else {
            PtySession::spawn_default_shell_in_with_settings(
                options.initial_grid,
                options.working_directory.clone(),
                crate::cwd::DirectorySource::Explicit,
                &settings,
            )
        }
    })
    .map_err(|err| NativeError::Pty(err.to_string()))?;
    // Defer resize cursor placement to the shell when the backend repaints
    // absolutely (ConPTY on Windows). Funneled through the same helper as the
    // split/new-tab path so the startup pane can't drift out of lockstep.
    apply_local_backend_caps(&mut model, &session);
    let terminal = Arc::new(Mutex::new(model));

    // The primary window's launch session holds the reserved token 0 (v0.15.0
    // D). There is exactly one primary launch per process, so token 0 is never
    // handed out by the process-wide allocator (which starts at 1); a sibling
    // window's launch session is minted through the live spawn path instead.
    // This keeps the single-window token sequence at 0, 1, 2, ... unchanged.
    let launch_token = SessionToken(0);

    // Start pumping the shell PTY output into the shared terminal.
    let reader = session
        .try_clone_reader()
        .map_err(|err| NativeError::Pty(err.to_string()))?;
    // One writer, shared: the pump thread sends host responses through it, and
    // the App sends encoded keystrokes through its clone.
    let writer: PtyWriter = Arc::new(Mutex::new(
        pty_writer::writer_shim(
            session
                .take_writer()
                .map_err(|err| NativeError::Pty(err.to_string()))?,
            launch_token,
        )
        .map_err(|err| NativeError::Pty(err.to_string()))?,
    ));

    // Windows only: a child that dies during its own initialization makes the
    // spawn return `Ok` yet would leave the pane blank (the failure is a
    // post-spawn loader/init exit, not a `CreateProcessW` error). The ConPTY
    // backend's child-waiter thread detects that abnormal-and-immediate exit,
    // records a diagnostic into this slot (and stderr), and closes the
    // pseudoconsole; the pump writes the slot into the pane on the resulting EOF.
    // This replaces the former synchronous 250 ms spawn-path wait, so a healthy
    // shell pays no startup tax. `None` on Unix (byte-identical).
    let diagnostic = session.pending_diagnostic_slot();

    let proxy = event_loop.create_proxy();
    // One recorder handle shared between the initial session's pump thread and
    // the session itself, so recorded frames (when `session_replay` is on) land
    // in the ring the App later scrubs. Disabled by default ⇒ no overhead.
    let recorder = output_recorder::RecorderHandle::new();
    let pump_thread = spawn_pty_pump(
        reader,
        writer.clone(),
        terminal.clone(),
        proxy.clone().into(),
        launch_token,
        recorder.clone(),
        diagnostic,
    )
    .map_err(|err| NativeError::Pty(err.to_string()))?;

    // Share the session: the App pushes window-size changes to it on resize,
    // and this function reaps the child on the way out.
    let session = Arc::new(Mutex::new(session));
    let mut session_set = WorkspaceSet::new(
        Session::new_local_with_recorder(
            launch_token,
            terminal,
            writer,
            session.clone(),
            Some(pump_thread),
            recorder,
        ),
        Some(proxy.into()),
    );
    session_set.set_local_hostname(local_hostname);

    // Phase 2 startup attach (opt-in; `None` leaves the launch byte-identical):
    // the window opened its normal initial local session above, and now also
    // attaches the requested detached session as a live tab and focuses it. The
    // initial local session is untouched, so the default path is unchanged.
    let attach_session = options.attach_session.clone();
    let bare_launch = options.bare_launch;
    // The question about update checks waits for a launch that is neither
    // running a command nor attaching to a session.
    let runs_command = options.command.is_some()
        || startup_plan
            .as_ref()
            .is_some_and(|plan| matches!(plan.spawn, crate::profiles::LocalSpawnKind::Exec(_)));
    let ordinary_launch = !runs_command && attach_session.is_none();
    let mut app = App::new_with_sessions(
        options,
        session_set,
        settings.clone(),
        crate::settings::SettingsReloader::for_current_process(Instant::now()),
    );
    if let Some(session_id) = attach_session {
        app.attach_launch_session(&session_id);
    }
    // Shape autosave and restore belong to the primary instance of a bare
    // `odytty` launch. Any CLI argument leaves `bare_launch`
    // false: the launch starts fresh and never writes the saved shape, so the
    // saved layout survives it. A secondary instance never restores or writes.
    let owns_shape = app.claim_launch_shape_ownership(is_primary, bare_launch);
    if is_primary {
        // Clear crash-orphaned atomic-write temporaries from the state and
        // layouts dirs before autosave begins (only the primary writes them).
        crate::native::persistence::sweep_stale_temp_files();
    }
    if owns_shape && settings.restore_workspaces {
        app.restore_workspaces_on_launch();
    }
    // A second concurrent window is silently inert on
    // restore/autosave (a live primary holds the instance lock). Surface that
    // once at startup when the user expects restore, so relaunching over a
    // still-running or wedged first window no longer reads as "restore failed".
    app.notice_secondary_instance_if_suppressed(is_primary);
    app.update_note_launch(ordinary_launch);
    // Run the app under the freeze watchdog - the
    // multi-window host notes input/redraw activity and mirrors a state
    // snapshot into the shared record, and a detached monitor thread logs the
    // state machine when work stays pending >10s with no presented frame. The
    // monitor holds only a weak reference, so it winds down with the loop.
    let watchdog_shared = watchdog::WatchdogShared::new();
    watchdog::spawn_monitor(&watchdog_shared);

    // v0.15.0 D: the process event handler is the multi-window host. The primary
    // window is window 0; the host services same-process New Window and
    // keyboard-merge requests by spawning/retiring sibling `App`s in-process.
    // The sibling factory captures the settings and a fresh event-loop proxy and
    // mints a DISJOINT token-base per sibling, returning `None` (dropping the
    // request) when a spawn fails or the base space is exhausted. With one
    // window the host reproduces the previous single-window run path exactly.
    let factory_settings = settings.clone();
    let factory_proxy = event_loop.create_proxy();
    let factory: app::SiblingFactory = Box::new(move |request| {
        let base = crate::native::window_owner::next_window_token_base()?;
        build_sibling_app(
            request,
            &factory_settings,
            factory_proxy.clone(),
            SessionToken(base),
        )
    });
    // Moving a tab or pane to a new window builds the window around the moved
    // sessions: no shell is spawned, only the window and the source window's
    // live settings.
    let adopt: app::AdoptFactory = Box::new(move |set, settings, provisional| {
        App::new_with_sessions_for_transfer(
            NativeOptions::from_settings(&settings),
            set,
            settings,
            crate::settings::SettingsReloader::for_current_process(Instant::now()),
            provisional,
        )
    });
    let mut host = app::MultiWindowHost::new(app, watchdog_shared, factory, adopt);
    // v0.15.0 A: give the host a proxy so a registered global shortcut can wake
    // the loop and deliver a summon from the backend's own thread. Installed
    // before configure so the first registration can use it.
    host.set_quick_summon_proxy(event_loop.create_proxy());
    host.set_automation_proxy(event_loop.create_proxy());
    // Runtime glyph fallback resolves on a worker thread; it wakes the loop so
    // every window rebuilds with the resolved faces.
    {
        let proxy = std::sync::Mutex::new(event_loop.create_proxy());
        crate::text::set_runtime_symbol_waker(move || {
            if let Ok(proxy) = proxy.lock() {
                let _ = proxy.send_event(UserEvent::GlyphFallbackResolved);
            }
        });
    }
    // v0.15.0 C: give the host a proxy the native Wayland file-drop listener
    // uses to deliver drops from its own thread. The listener itself is started
    // after readiness (never on the startup path) and only on the Wayland
    // backend; X11/macOS/Windows keep their existing winit drop events.
    #[cfg(target_os = "linux")]
    host.set_wayland_drop_proxy(event_loop.create_proxy());
    // v0.15.0 A: activate the quick-terminal lifecycle from settings. It is
    // OFF by default (opt-in), so this registers no global shortcut and creates
    // no dedicated window - startup readiness and the default window path are
    // unchanged. When enabled, the platform shortcut adapter reports its honest
    // capability; an unsupported environment (for example Wayland, where the
    // compositor owns global grabs) is logged as an actionable limitation
    // rather than failing silently. The global reduced-motion preference is
    // carried in so a summon reveal honors it.
    {
        use crate::native::quick_terminal::{
            MonitorPolicy, QuickTerminalAnimation, QuickTerminalEdge, QuickTerminalExtent,
        };
        let default_quick = crate::native::quick_terminal::QuickTerminalSettings::default();
        let profile = settings.quick_terminal_profile.trim();
        let quick_settings = crate::native::quick_terminal::QuickTerminalSettings {
            enabled: settings.quick_terminal,
            shortcut: settings.quick_terminal_shortcut.clone(),
            edge: QuickTerminalEdge::from_setting(&settings.quick_terminal_edge),
            coverage: QuickTerminalExtent::from_setting(
                &settings.quick_terminal_coverage,
                default_quick.coverage,
            ),
            span: QuickTerminalExtent::from_setting(
                &settings.quick_terminal_span,
                default_quick.span,
            ),
            monitor: MonitorPolicy::from_setting(&settings.quick_terminal_monitor),
            animation: QuickTerminalAnimation::from_setting(&settings.quick_terminal_animation),
            hide_on_focus_loss: settings.quick_terminal_hide_on_focus_loss,
            profile: if profile.is_empty() {
                None
            } else {
                Some(profile.to_owned())
            },
            reduced_motion: settings.reduced_motion,
        };
        // v0.15.0 A: STAGE the registration only - no OS grab runs here. The
        // blocking global-shortcut grab is dispatched by the host after the
        // first usable terminal exists (see
        // `MultiWindowHost::service_quick_registration`), so an enabled quick
        // terminal never delays startup. A disabled feature or a malformed
        // accelerator resolves statically here; a valid enabled shortcut defers
        // and its confirmed/failed outcome is logged when it lands.
        match host.stage_quick_terminal(quick_settings) {
            Ok(()) => {
                // Registration staged; the outcome is logged after readiness.
            }
            Err(crate::native::quick_terminal::ShortcutRegistration::Unavailable { reason }) => {
                // A malformed accelerator surfaces immediately; a disabled
                // feature is the silent default and carries a benign reason.
                if settings.quick_terminal {
                    tracing::warn!(%reason, "quick terminal global shortcut unavailable");
                }
            }
            Err(other) => {
                tracing::warn!(?other, "quick terminal registration could not be staged");
            }
        }
    }
    let run_result = event_loop
        .run_app(&mut host)
        .map_err(|err| NativeError::EventLoop(err.to_string()));

    // Unconditional shape save on a clean exit (shape owner
    // only, self-guarded, so never after a launch with arguments). Runs while the sessions are still live so per-pane cwds are
    // captured, and only when the loop exited cleanly so a startup failure never
    // clobbers a good snapshot. The host explicitly excludes its quick identity;
    // the selected App still self-guards on primary-instance ownership. Closing
    // the primary while siblings remain hands that ownership to the oldest
    // remaining ordinary window (`MultiWindowHost::remove_closed_window`), so
    // this save still finds an owner.
    if run_result.is_ok() {
        host.save_restorable_shape_on_exit();
    }
    let mut windows = host.into_windows();

    // Tear down every live window deterministically: kill + reap each shell,
    // which closes the PTY master and unblocks the pump thread's `read`, then
    // joins the thread. Each `App`'s session clone is dropped with it after
    // this; reaping the child is what EOFs the pump's reader, independent of
    // master drop order. A window retired by a merge is already gone from this
    // list, and its moved PTYs live on in the target window until that window
    // closes here.
    for app in &mut windows {
        app.close_all_sessions();
    }
    drop(instance_lock);

    run_result?;
    if let Some(err) = windows.first_mut().and_then(|app| app.startup_error.take()) {
        return Err(err);
    }
    Ok(())
}

/// Resolve the launch settings + optional local spawn plan for a sibling
/// window. When `request.profile` names a profile, its effective settings and
/// spawn plan are resolved through the profile catalog (one bounded local read,
/// only for the profile case); resolver warnings are logged. Otherwise the input
/// settings pass through unchanged with no plan, so a default New Window is
/// unaffected and no catalog scan occurs.
fn resolve_sibling_launch(
    request: &app::NewWindowRequest,
    settings: &Settings,
) -> (Settings, Option<crate::profiles::LocalLaunchPlan>) {
    let Some(name) = request
        .profile
        .as_deref()
        .map(str::trim)
        .filter(|name| !name.is_empty())
    else {
        return (settings.clone(), None);
    };
    let catalog = app::profile_launch::load_profile_catalog();
    let cli = crate::profiles::LaunchCliOverrides {
        profile_name: Some(name.to_owned()),
        ..Default::default()
    };
    let effective = app::profile_launch::resolve_effective_launch(
        &catalog,
        &cli,
        &crate::profiles::RestoredLaunchOverrides::default(),
    );
    for warning in &effective.warnings {
        tracing::warn!(warning = %warning, "quick terminal profile launch notice");
    }
    let plan = crate::profiles::LocalLaunchPlan::from_effective(&effective);
    (effective.settings, Some(plan))
}

/// Build a same-process sibling window's [`App`] for a New Window request
/// (v0.15.0 D), mirroring `run_native`'s primary launch: spawn a default shell
/// in the inherited working directory, wire the PTY pump to the shared event
/// loop, and construct the window's `WorkspaceSet` and `App`. Returns `None` on
/// any spawn/pump failure so the owner drops the request rather than crashing
/// the requesting window (the pre-v0.15.0 log-and-drop New Window policy).
///
/// The sibling's launch session is seeded at `base_token`, a disjoint token
/// range base from `window_owner::next_window_token_base`, so its tokens never
/// collide with another window's and the keyboard merge can move whole
/// workspaces between windows without re-keying a live pump. The surface itself
/// is created later by the owner (`App::on_resumed`) when the event loop is in
/// scope; this builds only the model/session/pump.
///
/// A New Window is a fresh settings-derived default window (matching the
/// historical re-exec New Window behavior), not a clone of the primary's CLI
/// options: it never restores workspaces, attaches a session, or re-runs a
/// launch command. Only the working directory is inherited.
fn build_sibling_app(
    request: app::NewWindowRequest,
    settings: &Settings,
    proxy: EventLoopProxy<UserEvent>,
    base_token: SessionToken,
) -> Option<App> {
    // v0.15.0 A: when the request names a launch profile (the quick terminal
    // launches its configured profile), resolve that profile's effective
    // settings + local spawn plan once here. A default New Window names no
    // profile, so `plan` stays `None` and the path is byte-identical to before.
    // The bounded catalog read only happens for the profile case (at most once
    // for the quick window's first summon), never on the startup path.
    let (resolved_settings, plan) = resolve_sibling_launch(&request, settings);
    let settings: &Settings = &resolved_settings;

    let mut options = NativeOptions::from_settings(settings);
    options.working_directory = request.cwd.as_deref().map(std::path::PathBuf::from);

    let local_hostname = crate::local_hostname::get();
    let mut model = Terminal::new(options.initial_grid.columns, options.initial_grid.rows);
    model.set_local_hostname(local_hostname.clone());
    seed_initial_working_directory(&mut model, options.working_directory.as_deref());
    seed_launch_session_model(&mut model, settings);

    // Held until the new window's first surface-derived resize, like the
    // primary window's launch session.
    let spawned = crate::pty::spawn_held(|| match plan.as_ref() {
        Some(plan) => crate::profiles::spawn_local_plan(options.initial_grid, plan),
        None => PtySession::spawn_default_shell_in_with_settings(
            options.initial_grid,
            options.working_directory.clone(),
            crate::cwd::DirectorySource::Derived,
            settings,
        ),
    });
    let session = match spawned {
        Ok(session) => session,
        Err(err) => {
            tracing::error!(error = %err, "sibling window shell spawn failed; dropping New Window");
            return None;
        }
    };
    apply_local_backend_caps(&mut model, &session);
    let terminal = Arc::new(Mutex::new(model));

    let reader = match session.try_clone_reader() {
        Ok(reader) => reader,
        Err(err) => {
            tracing::error!(error = %err, "sibling window reader clone failed; dropping New Window");
            return None;
        }
    };
    let raw_writer = match session.take_writer() {
        Ok(writer) => writer,
        Err(err) => {
            tracing::error!(error = %err, "sibling window writer take failed; dropping New Window");
            return None;
        }
    };
    let writer: PtyWriter = match pty_writer::writer_shim(raw_writer, base_token) {
        Ok(shim) => Arc::new(Mutex::new(shim)),
        Err(err) => {
            tracing::error!(error = %err, "sibling window writer shim failed; dropping New Window");
            return None;
        }
    };
    let diagnostic = session.pending_diagnostic_slot();
    let recorder = output_recorder::RecorderHandle::new();
    let pump_thread = match spawn_pty_pump(
        reader,
        writer.clone(),
        terminal.clone(),
        proxy.clone().into(),
        base_token,
        recorder.clone(),
        diagnostic,
    ) {
        Ok(handle) => handle,
        Err(err) => {
            tracing::error!(error = %err, "sibling window pump spawn failed; dropping New Window");
            return None;
        }
    };

    let session = Arc::new(Mutex::new(session));
    let mut session_set = WorkspaceSet::new(
        Session::new_local_with_recorder(
            base_token,
            terminal,
            writer,
            session,
            Some(pump_thread),
            recorder,
        ),
        Some(proxy.into()),
    );
    session_set.set_local_hostname(local_hostname);

    // A sibling window is always a secondary instance: it never restores or
    // autosaves the workspace shape (the primary holds the instance lock), so it
    // is constructed inert on both without touching `set_primary_instance`
    // (which defaults to non-primary).
    let suppress = request.suppress_character;
    let mut app = App::new_with_sessions(
        options,
        session_set,
        settings.clone(),
        crate::settings::SettingsReloader::for_current_process(Instant::now()),
    );
    app.inherit_consumed_chord(suppress);
    Some(app)
}

fn rgb(color: (u8, u8, u8)) -> RgbColor {
    RgbColor::new(color.0, color.1, color.2)
}

/// Seed a freshly constructed launch-session `Terminal` with every
/// settings-derived per-session default: base colors and palette (from the
/// effective theme, CVD-adjusted), OSC 52 read policy, kitty named transports,
/// the scrollback cap, host cursor defaults, the East Asian Ambiguous width
/// policy, and the button-protocol gates.
///
/// This is the ONE seeding path for the first session in a window. New tabs,
/// panes, and attaches receive the same defaults through
/// `initialize_session_with`; the launch session is built ahead of that path,
/// and the headless test harness (`test_support::headless_app_with_writer`)
/// builds its terminal through this same function - so a per-session default
/// added to the launch path is automatically exercised by every headless test,
/// and the two construction paths cannot drift. The button gate previously
/// bypassed this coupling and shipped a launch-pane-only regression; keep any
/// future per-session gate inside this helper.
///
/// The effective theme is derived here (not passed in) so both callers resolve
/// it identically; at the default CVD settings the authored theme is returned
/// unchanged, so this stays byte-identical with the previous inline seeding.
pub(in crate::native) fn seed_launch_session_model(model: &mut Terminal, settings: &Settings) {
    let theme =
        cvd_theme::effective_theme(&settings.theme, settings.cvd_mode, settings.cvd_strength);
    model.set_base_colors(
        rgb(theme.foreground),
        rgb(theme.background),
        rgb(if settings.themed_ui_roles {
            theme.cursor
        } else {
            theme.foreground
        }),
    );
    // Seed the base 16 ANSI palette so OSC 4 queries report the theme's
    // colors rather than the hardcoded xterm table.
    model.set_base_palette(theme.palette.map(rgb));
    model.set_osc52_read_enabled(settings.osc52_read);
    model.set_kitty_named_transports_enabled(settings.kitty_named_transports);
    // Bound scrollback memory from the start so the very first session is capped
    // before any output streams in (`0` = unbounded). See SCROLLBACK-CAP.
    model.set_scrollback_limit(settings.scrollback_limit());
    // Apply the host default cursor shape/blink policy from settings before any
    // output. An application's DECSCUSR can still override this at runtime; RIS/
    // DECSTR return to it. Presentation policy only - the grid contents are
    // unaffected.
    model.set_cursor_defaults(settings.cursor_style, settings.cursor_blink.enabled());
    // Button protocol gates (docs/buttons.md). Turning the default-on master
    // off restores the byte-identical plain path. Sub-gates ride the same
    // master.
    model.set_buttons_enabled(settings.buttons);
    model.set_buttons_iterm_compat(settings.buttons_iterm_compat);
    model.set_buttons_sticky(settings.buttons_sticky);
    // East Asian Ambiguous width policy. A profile launch arrives with the
    // profile already merged into `settings`, so this is the effective value.
    model.set_ambiguous_wide(settings.ambiguous_width.is_wide());
}

/// Lock a `Mutex`, recovering the guard if a previous holder panicked while
/// holding it (P0-3 defense-in-depth).
///
/// The shared terminal model's invariants survive a poisoned panic: the panics
/// this guards against live in scanner / paint / title code that reads the grid
/// or appends bytes without leaving it half-mutated, so taking the inner guard
/// is safe. In the running app the panic hook (`panic_log::install_panic_hook`)
/// aborts on every panic, so no thread unwinds past a held lock and none is
/// poisoned; recovery matters in tests and in any process that does not
/// install that hook, where a poisoned lock would otherwise turn the next
/// pointer, paint, or title event into a second panic. Byte-identical on the
/// happy path: the recovery closure runs only when the lock is already
/// poisoned.
pub(crate) fn lock_recover<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}
