// SPDX-License-Identifier: GPL-3.0-only
use super::*;

fn decode(units: &[u16]) -> String {
    String::from_utf16_lossy(units)
}

#[test]
fn one_shot_shell_command_scrubs_inherited_shell_integration_marker() {
    let builder = shell_command_builder("true");
    assert!(
        builder
            .env_remove_for_test()
            .iter()
            .any(|key| key == "ODYTTY_SHELL_INTEGRATION")
    );
}

#[test]
fn interior_nul_in_any_spawn_field_is_refused() {
    let clean = CommandBuilder::new("cmd.exe");
    assert!(reject_interior_nul(&clean).is_ok());
    let mut arg = CommandBuilder::new("cmd.exe");
    arg.arg("/C");
    arg.arg("echo a\0rest");
    let mut program = CommandBuilder::new("cmd\0.exe");
    program.arg("/C");
    let mut dir = CommandBuilder::new("cmd.exe");
    dir.current_dir("C:\\tmp\0x");
    let mut env_value = CommandBuilder::new("cmd.exe");
    env_value.env("ODYTTY_NUL_PROBE", "a\0b");
    for (name, command) in [
        ("argument", arg),
        ("program", program),
        ("working directory", dir),
        ("environment value", env_value),
    ] {
        let error = reject_interior_nul(&command).expect_err(name);
        assert!(error.to_string().contains(name), "{name}: {error}");
    }
}

#[test]
fn clamp_i16_caps_at_signed_max() {
    assert_eq!(clamp_i16(0), 0);
    assert_eq!(clamp_i16(80), 80);
    assert_eq!(clamp_i16(usize::MAX), i16::MAX);
}

/// Active process count inside a job, via the basic accounting query.
fn job_active_processes(job: &OwnedHandle) -> u32 {
    let mut info = JOBOBJECT_BASIC_ACCOUNTING_INFORMATION::default();
    // SAFETY: live owned job handle; the buffer is exactly the size the
    // requested information class writes.
    unsafe {
        QueryInformationJobObject(
            Some(HANDLE(job.as_raw_handle())),
            JobObjectBasicAccountingInformation,
            (&mut info as *mut JOBOBJECT_BASIC_ACCOUNTING_INFORMATION).cast::<c_void>(),
            size_of::<JOBOBJECT_BASIC_ACCOUNTING_INFORMATION>() as u32,
            None,
        )
        .expect("QueryInformationJobObject");
    }
    info.ActiveProcesses
}

#[test]
fn session_close_kills_the_whole_child_tree() {
    // regression: closing a session must kill the shell AND every
    // descendant it spawned. Pre-fix only the root shell was terminated -
    // the `ping` here would outlive the session by ~30 seconds.
    let session = PtySession::spawn_shell_command(
        Dimensions {
            rows: 24,
            columns: 80,
        },
        "ping -n 30 127.0.0.1",
    )
    .expect("spawn shell with lingering child");

    // Duplicate the job handle so the tree can be observed after the
    // session (and its own job handle) is gone.
    let job = duplicate_owned_handle(session.job.as_ref().expect("job object present"))
        .expect("duplicate job handle");

    // Wait for the tree to form: the shell plus its ping child.
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let active = job_active_processes(&job);
        if active >= 2 {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "child tree never formed (active={active})"
        );
        std::thread::sleep(Duration::from_millis(50));
    }

    // Close the session: kill → TerminateJobObject (whole tree), then the
    // session's job handle drops (kill-on-close backstop).
    drop(session);

    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let active = job_active_processes(&job);
        if active == 0 {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "child tree survived session close (active={active})"
        );
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[test]
fn polling_reports_a_genuine_exit_code_259_not_still_running() {
    // Exit code 259 collides with the STILL_ACTIVE sentinel.
    // sentinel, so `GetExitCodeProcess` alone cannot distinguish a child
    // that really exited 259 from a live one. A child that exits 259 must be
    // observed as exited with code 259. The child is an ordinary process, not
    // a pseudoconsole client: whether a pseudoconsole starts its shell in time
    // is a separate matter (a CI runner under load has killed a shell at
    // startup), and the exit-code reading under test does not depend on it.
    let comspec = std::env::var_os("SystemRoot")
        .map(|root| PathBuf::from(root).join("System32").join("cmd.exe"))
        .expect("SystemRoot is set on Windows");
    let mut child = std::process::Command::new(comspec)
        .args(["/D", "/C", "exit 259"])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .expect("spawn a process that exits 259");
    let handle = HANDLE(child.as_raw_handle());

    let deadline = Instant::now() + Duration::from_secs(15);
    let code = loop {
        // SAFETY: `child` owns a live process handle for the whole loop.
        match unsafe { poll_exit_code(handle) }.expect("poll child") {
            Some(code) => break code,
            None => {
                assert!(
                    Instant::now() < deadline,
                    "polling never observed the exit-259 child terminating"
                );
                std::thread::sleep(Duration::from_millis(20));
            }
        }
    };
    assert_eq!(
        code, 259,
        "a child that exits 259 must report exit code 259, not be treated as still running"
    );
    let _ = child.wait();
}

#[test]
fn resize_after_pcon_close_is_a_clean_noop() {
    // regression: a resize arriving after the pseudoconsole has
    // been closed (the child-waiter does this asynchronously when the
    // shell self-exits) must be a clean Ok(()) no-op that never reaches
    // `ResizePseudoConsole` - pre-fix it called the kernel on a freed
    // HPCON (use-after-free inside conhost).
    let session = PtySession::spawn_default_shell(Dimensions {
        rows: 24,
        columns: 80,
    })
    .expect("spawn default shell");

    // A resize on the live handle reaches the kernel.
    session
        .resize(Dimensions {
            rows: 30,
            columns: 100,
        })
        .expect("live resize");
    assert_eq!(session.pcon.kernel_resizes.load(Ordering::Relaxed), 1);

    // Simulate the waiter's close (same code path: `PconShared::close_once`),
    // then resize again: Ok, and the kernel call count must NOT move.
    session.pcon.close_once();
    session
        .resize(Dimensions {
            rows: 24,
            columns: 80,
        })
        .expect("post-close resize must be a clean no-op");
    assert_eq!(
        session.pcon.kernel_resizes.load(Ordering::Relaxed),
        1,
        "post-close resize must not reach ResizePseudoConsole"
    );

    // Idempotence: a second close (kill/Drop will issue more) is a no-op.
    session.pcon.close_once();
}

// Do not loop ResizePseudoConsole without a reader draining the output pipe:
// conhost can block and leave close waiting on the resize lock. The test above
// pins resize-after-close without an undrained pressure loop.

#[test]
fn conpty_backend_reflows_without_repaint() {
    // Bundled OpenConsole 1.25 reflows its own buffer on ResizePseudoConsole
    // without repainting the viewport, so the backend reports
    // reflows_without_repaint() == true.
    let session = PtySession::spawn_default_shell(Dimensions {
        rows: 24,
        columns: 80,
    })
    .expect("spawn default shell");
    assert!(
        session.reflows_without_repaint(),
        "ConPTY backend must report no-repaint reflow on resize"
    );
}

#[test]
fn conpty_resize_narrow_widen_and_continue_output_matches_cursor() {
    use crate::core::Terminal;
    use std::io::{Read, Write};
    use std::sync::{Arc, Mutex};

    let comspec = std::env::var_os("SystemRoot")
        .map(|root| PathBuf::from(root).join("System32").join("cmd.exe"))
        .expect("SystemRoot is set on Windows");
    let mut cmd = CommandBuilder::new(comspec);
    for arg in ["/D", "/K", "prompt $G "] {
        cmd.arg(arg);
    }

    let initial = Dimensions::new(134, 45);
    let session = PtySession::spawn_command(initial, cmd).expect("spawn cmd under bundled ConPTY");
    let mut reader = session.try_clone_reader().expect("clone ConPTY reader");
    let writer = Arc::new(Mutex::new(
        session.take_writer().expect("take ConPTY writer"),
    ));
    let terminal = Arc::new(Mutex::new(Terminal::new(initial.columns, initial.rows)));
    terminal
        .lock()
        .expect("terminal lock")
        .set_reflow_without_repaint(session.reflows_without_repaint());

    let reader_term = Arc::clone(&terminal);
    let reader_writer = Arc::clone(&writer);
    let reader_thread = std::thread::spawn(move || {
        let mut buf = [0u8; 4096];
        loop {
            match reader.read(&mut buf) {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    let reply = {
                        let mut term = reader_term.lock().expect("terminal lock");
                        term.advance(&buf[..n]);
                        term.take_host_output()
                    };
                    if !reply.is_empty()
                        && let Ok(mut w) = reader_writer.lock()
                    {
                        let _ = w.write_all(&reply);
                        let _ = w.flush();
                    }
                }
            }
        }
    });

    let visible_lines = |term: &Terminal| -> Vec<String> {
        let dims = term.screen().dimensions();
        (0..dims.rows)
            .map(|r| {
                (0..dims.columns)
                    .filter_map(|c| term.screen().cell(r, c).map(|cell| cell.ch))
                    .collect::<String>()
                    .trim_end()
                    .to_owned()
            })
            .collect()
    };

    let wait_for = |pred: &dyn Fn(&Terminal) -> bool, label: &str| {
        let deadline = Instant::now() + Duration::from_secs(15);
        loop {
            {
                let term = terminal.lock().expect("terminal lock");
                if pred(&term) {
                    return;
                }
            }
            assert!(
                Instant::now() < deadline,
                "timed out waiting for {label}; visible={:?}",
                visible_lines(&terminal.lock().expect("terminal lock"))
            );
            std::thread::sleep(Duration::from_millis(25));
        }
    };

    let send_bytes = |bytes: &[u8]| {
        let mut w = writer.lock().expect("writer lock");
        w.write_all(bytes).expect("write ConPTY input");
        w.flush().expect("flush ConPTY input");
    };

    // Wait for initial interactive prompt.
    wait_for(
        &|t| {
            let lines = visible_lines(t);
            let row = t.screen().cursor().row;
            lines.get(row).is_some_and(|l| l == ">")
        },
        "initial cmd prompt",
    );

    // Fill the screen and scroll lines into scrollback with 60 numbered lines.
    send_bytes(b"for /L %i in (1,1,60) do @echo LINE_%i\r");
    wait_for(
        &|t| {
            let lines = visible_lines(t);
            let cursor = t.screen().cursor();
            lines
                .iter()
                .position(|l| l == "LINE_60")
                .is_some_and(|idx| {
                    cursor.row > idx && lines.get(cursor.row).is_some_and(|l| l == ">")
                })
        },
        "60 numbered lines and following prompt",
    );

    // Emit the 90-column line.
    let long_line = format!("LONG_START_{}_END", "x".repeat(75));
    assert_eq!(long_line.len(), 90);
    send_bytes(format!("@echo {long_line}\r").as_bytes());
    wait_for(
        &|t| {
            let lines = visible_lines(t);
            let cursor = t.screen().cursor();
            lines
                .iter()
                .position(|l| l == &long_line)
                .is_some_and(|idx| {
                    cursor.row > idx && lines.get(cursor.row).is_some_and(|l| l == ">")
                })
        },
        "90-column output line and following prompt",
    );

    // Type unfinished text without CR so cmd.exe is in a live cooked read.
    let typed_prefix = "echo TYPED_UNFINISHED_";
    send_bytes(typed_prefix.as_bytes());
    wait_for(
        &|t| {
            let lines = visible_lines(t);
            let cursor = t.screen().cursor();
            lines
                .get(cursor.row)
                .is_some_and(|l| l.contains(typed_prefix))
        },
        "unfinished typed command on cursor row",
    );

    // Narrow 134x45 -> 72x40 (model first, then ConPTY, matching production).
    let narrow = Dimensions::new(72, 40);
    terminal
        .lock()
        .expect("terminal lock")
        .resize(narrow.columns, narrow.rows);
    session.resize(narrow).expect("narrow ConPTY");

    let head = long_line[..72].to_owned();
    let tail = long_line[72..].to_owned();
    wait_for(
        &|t| {
            let lines = visible_lines(t);
            lines
                .iter()
                .position(|l| l == &head)
                .is_some_and(|idx| lines.get(idx + 1).is_some_and(|l| l == &tail))
        },
        "narrowed 90-column line wrapped onto two consecutive rows",
    );

    // Widen 72x40 -> 134x45 (model first, then ConPTY).
    terminal
        .lock()
        .expect("terminal lock")
        .resize(initial.columns, initial.rows);
    session.resize(initial).expect("widen ConPTY");

    wait_for(
        &|t| {
            let lines = visible_lines(t);
            let cursor = t.screen().cursor();
            lines.iter().any(|l| l == &long_line)
                && lines
                    .get(cursor.row)
                    .is_some_and(|l| l.contains(typed_prefix))
        },
        "widened 90-column line rejoined and typed command on cursor row",
    );

    // Finish the command with CR and verify cooked-read redisplay + output.
    send_bytes(b"OK_AFTER_RESIZE\r");
    wait_for(
        &|t| {
            let lines = visible_lines(t);
            let cursor = t.screen().cursor();
            lines
                .iter()
                .position(|l| l == "TYPED_UNFINISHED_OK_AFTER_RESIZE")
                .is_some_and(|idx| {
                    cursor.row > idx && lines.get(cursor.row).is_some_and(|l| l == ">")
                })
        },
        "finished command output and following prompt",
    );

    {
        let term = terminal.lock().expect("terminal lock");
        let lines = visible_lines(&term);

        // The 90-column output line must appear intact (exact match) once.
        let long_matches: Vec<usize> = lines
            .iter()
            .enumerate()
            .filter_map(|(i, l)| (l == &long_line).then_some(i))
            .collect();
        assert_eq!(
            long_matches.len(),
            1,
            "90-col line must appear once after full-screen narrow+widen: {lines:?}"
        );

        // Visible numbered lines LINE_<n> must be consecutive with none erased.
        let numbered: Vec<(usize, u32)> = lines
            .iter()
            .enumerate()
            .filter_map(|(i, l)| {
                l.strip_prefix("LINE_")
                    .and_then(|s| s.parse::<u32>().ok())
                    .map(|n| (i, n))
            })
            .collect();
        assert!(
            numbered.len() >= 10,
            "expected numbered lines still visible above the 90-col line: {lines:?}"
        );
        for pair in numbered.windows(2) {
            assert_eq!(
                pair[1].0,
                pair[0].0 + 1,
                "numbered lines must occupy consecutive rows without gaps: {numbered:?}"
            );
            assert_eq!(
                pair[1].1,
                pair[0].1 + 1,
                "numbered lines must be consecutive with none erased: {numbered:?}"
            );
        }
        assert_eq!(
            numbered.last().map(|(_, n)| *n),
            Some(60),
            "LINE_60 must remain intact above the 90-col line: {numbered:?}"
        );

        // Finished command output appears once below the 90-col line, and the
        // prompt + cursor sit on the row below it.
        let out_matches: Vec<usize> = lines
            .iter()
            .enumerate()
            .filter_map(|(i, l)| (l == "TYPED_UNFINISHED_OK_AFTER_RESIZE").then_some(i))
            .collect();
        assert_eq!(
            out_matches.len(),
            1,
            "finished command output must appear once: {lines:?}"
        );
        assert!(
            out_matches[0] > long_matches[0],
            "finished command output must appear below the 90-col line: {lines:?}"
        );
        let cursor = term.screen().cursor();
        assert!(
            cursor.row > out_matches[0] && cursor.column >= 2,
            "cursor must sit at the prompt below output (got {cursor:?}): {lines:?}"
        );
    }

    send_bytes(b"exit\r");
    session.force_reader_eof();
    let _ = reader_thread.join();
    drop(session);
}

#[test]
fn default_shell_resolves_to_a_non_empty_program() {
    // On any normal Windows host the chain resolves to PowerShell (pwsh or
    // Windows PowerShell 5.1) or, failing both, cmd.exe - never empty.
    let shell = default_shell();
    assert!(!shell.program.is_empty());
}

#[test]
fn one_shot_args_select_per_shell_flag_form() {
    // cmd.exe one-shot: `/C <command>`.
    assert_eq!(
        one_shot_args(OneShotShellKind::Cmd, "echo hi"),
        vec![OsString::from("/C"), OsString::from("echo hi")],
    );
    // PowerShell one-shot: `-NoProfile -Command <command>` (NOT `/C`).
    assert_eq!(
        one_shot_args(OneShotShellKind::PowerShell, "Get-ChildItem"),
        vec![
            OsString::from("-NoProfile"),
            OsString::from("-Command"),
            OsString::from("Get-ChildItem"),
        ],
    );
}

#[test]
fn find_on_path_uses_only_the_configured_absolute_directories() {
    let _env = crate::test_lock::test_env_lock();
    struct RestorePath(Option<OsString>);
    impl Drop for RestorePath {
        fn drop(&mut self) {
            // SAFETY: the shared environment lock outlives this guard.
            unsafe {
                match self.0.take() {
                    Some(value) => std::env::set_var("PATH", value),
                    None => std::env::remove_var("PATH"),
                }
            }
        }
    }
    let _restore = RestorePath(std::env::var_os("PATH"));
    let root = crate::test_dirs::ScratchDir::new("windows-path-");
    let probe = root.path().join("path-probe.exe");
    std::fs::write(&probe, b"fixture").expect("probe file");
    // SAFETY: the shared environment lock covers the redirect and restore.
    unsafe { std::env::set_var("PATH", root.path()) };
    assert_eq!(find_on_path("path-probe.exe"), Some(probe.into_os_string()));
    assert!(find_on_path("cmd.exe").is_none());
    assert!(resolve_windows_powershell().is_some());
}

#[test]
fn windows_powershell_5_1_resolves_by_absolute_path() {
    // Windows PowerShell 5.1 ships on every Windows install at its fixed
    // System32 location, so the absolute-path resolver must find it.
    assert!(resolve_windows_powershell().is_some());
}

#[test]
fn append_arg_quotes_only_when_needed() {
    // A separator-free token is emitted bare (so cmd.exe receives `/C`
    // verbatim), while tokens with spaces/tabs/quotes are quoted per the
    // CommandLineToArgvW rules.
    let mut simple = Vec::new();
    append_arg(&mut simple, OsStr::new("simple"));
    assert_eq!(decode(&simple), "simple");

    let mut switch = Vec::new();
    append_arg(&mut switch, OsStr::new("/C"));
    assert_eq!(decode(&switch), "/C");

    let mut spaced = Vec::new();
    append_arg(&mut spaced, OsStr::new("a b"));
    assert_eq!(decode(&spaced), "\"a b\"");

    // An embedded quote forces quoting and is escaped with a backslash.
    let mut quoted = Vec::new();
    append_arg(&mut quoted, OsStr::new("a\"b"));
    assert_eq!(decode(&quoted), "\"a\\\"b\"");

    // A separator-free path (even one ending in a backslash) is bare.
    let mut path = Vec::new();
    append_arg(&mut path, OsStr::new("C:\\Windows\\System32\\cmd.exe"));
    assert_eq!(decode(&path), "C:\\Windows\\System32\\cmd.exe");

    // An empty argument is still quoted so it is not swallowed.
    let mut empty = Vec::new();
    append_arg(&mut empty, OsStr::new(""));
    assert_eq!(decode(&empty), "\"\"");

    // A trailing backslash run inside a quoted arg is doubled before the
    // closing quote.
    let mut trailing = Vec::new();
    append_arg(&mut trailing, OsStr::new("a b\\"));
    assert_eq!(decode(&trailing), "\"a b\\\\\"");
}

#[test]
fn build_command_line_joins_program_and_args() {
    let mut command = CommandBuilder::new("cmd.exe");
    command.arg("/C");
    command.arg("echo hi");
    let line = build_command_line(&command);
    // NUL-terminated; strip it for the comparison.
    assert_eq!(line.last(), Some(&0));
    let text = decode(&line[..line.len() - 1]);
    // Program and the `/C` switch are bare; only the space-bearing
    // command string is quoted.
    assert_eq!(text, "cmd.exe /C \"echo hi\"");
}

#[test]
fn pty_writer_normalize_maps_pipe_closed_codes_to_broken_pipe() {
    // ERROR_BROKEN_PIPE (109): Rust already classifies this as `BrokenPipe`,
    // so it must pass through still classified as `BrokenPipe`.
    let broken = PtyWriter::normalize(io::Error::from_raw_os_error(ERROR_BROKEN_PIPE));
    assert_eq!(broken.kind(), io::ErrorKind::BrokenPipe);

    // ERROR_NO_DATA (232), "the pipe is being closed": Rust does NOT classify
    // it, so `normalize` is what must remap it to a canonical `BrokenPipe`.
    let no_data = PtyWriter::normalize(io::Error::from_raw_os_error(ERROR_NO_DATA));
    assert_eq!(no_data.kind(), io::ErrorKind::BrokenPipe);

    // An unrelated OS error is left untouched (kind and raw code preserved).
    let other = PtyWriter::normalize(io::Error::from_raw_os_error(2));
    assert_eq!(other.raw_os_error(), Some(2));
    assert_ne!(other.kind(), io::ErrorKind::BrokenPipe);
}

#[test]
fn describe_immediate_exit_decodes_known_codes_and_falls_back() {
    let dll_init = describe_immediate_exit(0xC0000142);
    assert!(dll_init.contains("0xC0000142"));
    assert!(dll_init.contains("STATUS_DLL_INIT_FAILED"));

    let dll_missing = describe_immediate_exit(0xC0000135);
    assert!(dll_missing.contains("STATUS_DLL_NOT_FOUND"));

    let entrypoint = describe_immediate_exit(0xC0000139);
    assert!(entrypoint.contains("STATUS_ENTRYPOINT_NOT_FOUND"));

    // An unknown code is still surfaced, just without a decoded NT name.
    let unknown = describe_immediate_exit(0x0000_0001);
    assert!(unknown.contains("0x00000001"));
    assert!(!unknown.contains("STATUS_"));
}

#[test]
fn env_name_cmp_folds_ascii_and_non_ascii_case() {
    let wide = |s: &str| -> Vec<u16> { s.encode_utf16().collect() };
    let eq = |a: &str, b: &str| env_name_cmp(&wide(a), &wide(b)) == std::cmp::Ordering::Equal;
    assert!(eq("Path", "PATH"));
    assert!(eq("term", "TERM"));
    assert!(eq("\u{e4}_FIXTURE", "\u{c4}_FIXTURE"));
    assert!(eq("\u{436}_FIXTURE", "\u{416}_FIXTURE"));
    // Different lengths and different names must not match.
    assert!(!eq("TERM", "TERMINAL"));
    assert!(!eq("FOO", "BAR"));
    // The portable model agrees with the system call on these names.
    for (a, b) in [
        ("Path", "PATH"),
        ("\u{e4}_FIXTURE", "\u{c4}_FIXTURE"),
        ("\u{436}", "\u{416}"),
        ("ALPHA", "beta"),
        ("\u{e4}X", "zeta"),
    ] {
        assert_eq!(
            env_name_cmp(&wide(a), &wide(b)),
            env_block::ordinal_ignore_case_model(&wide(a), &wide(b)),
            "{a} vs {b}"
        );
    }
}

#[test]
fn build_env_block_keeps_last_non_ascii_override_per_name() {
    // Two spellings of one non-ASCII name differing only in case are one
    // Windows variable: the block carries the later one only.
    let first = OsString::from("\u{c4}_ODYTTY_DUP_PROBE");
    let second = OsString::from("\u{e4}_ODYTTY_DUP_PROBE");
    let block = build_env_block(
        &[
            (first, OsString::from("first")),
            (second, OsString::from("second")),
        ],
        &[],
    );
    let entries: Vec<String> = block
        .split(|&unit| unit == 0)
        .filter(|entry| !entry.is_empty())
        .map(String::from_utf16_lossy)
        .filter(|entry| entry.contains("_ODYTTY_DUP_PROBE="))
        .collect();
    assert_eq!(entries, vec!["\u{e4}_ODYTTY_DUP_PROBE=second"]);
}

#[test]
fn build_env_block_replaces_override_and_is_nul_terminated() {
    // The override must REPLACE any inherited `TERM`, appearing exactly once,
    // and the block must end with the terminating NUL.
    let overrides = vec![(OsString::from("TERM"), OsString::from("xterm-256color"))];
    let block = build_env_block(&overrides, &[]);
    assert_eq!(block.last(), Some(&0));

    let mut entries: Vec<String> = Vec::new();
    let mut current: Vec<u16> = Vec::new();
    for &unit in &block {
        if unit == 0 {
            if current.is_empty() {
                break; // terminating double NUL
            }
            entries.push(String::from_utf16_lossy(&current));
            current.clear();
        } else {
            current.push(unit);
        }
    }
    let term_entries: Vec<&String> = entries
        .iter()
        .filter(|entry| entry.to_ascii_uppercase().starts_with("TERM="))
        .collect();
    assert_eq!(
        term_entries.len(),
        1,
        "TERM override must appear exactly once"
    );
    assert!(term_entries[0].eq_ignore_ascii_case("TERM=xterm-256color"));
}

#[test]
fn build_env_block_keeps_last_override_per_case_insensitive_name() {
    // The standard terminal environment sets TERM and a profile `env` entry
    // can set it again (here in another case, as Windows names are
    // case-insensitive). The block must carry exactly one TERM entry, holding
    // the later value, instead of both.
    let overrides = vec![
        (OsString::from("TERM"), OsString::from("xterm-256color")),
        (OsString::from("ODYTTY_DUP_PROBE"), OsString::from("first")),
        (OsString::from("term"), OsString::from("vt100")),
        (OsString::from("ODYTTY_DUP_PROBE"), OsString::from("second")),
    ];
    let block = build_env_block(&overrides, &[]);
    let mut entries: Vec<String> = Vec::new();
    let mut current: Vec<u16> = Vec::new();
    for &unit in &block {
        if unit == 0 {
            if current.is_empty() {
                break;
            }
            entries.push(String::from_utf16_lossy(&current));
            current.clear();
        } else {
            current.push(unit);
        }
    }
    let named = |name: &str| -> Vec<&String> {
        let prefix = format!("{name}=");
        entries
            .iter()
            .filter(|entry| entry.to_ascii_uppercase().starts_with(&prefix))
            .collect()
    };
    assert_eq!(named("TERM"), vec!["term=vt100"], "entries: {entries:?}");
    assert_eq!(
        named("ODYTTY_DUP_PROBE"),
        vec!["ODYTTY_DUP_PROBE=second"],
        "entries: {entries:?}"
    );
}

#[test]
fn build_env_block_is_case_insensitively_sorted() {
    // the block `CreateProcessW` receives
    // must be sorted case-insensitively by name. Appending the TERM*
    // overrides at the end (the old behavior) left the block unsorted; every
    // adjacent pair must now be in non-decreasing key order.
    let overrides = vec![
        (OsString::from("TERM"), OsString::from("xterm-256color")),
        (OsString::from("COLORTERM"), OsString::from("truecolor")),
        (OsString::from("ZZZ_ODYTTY_SORT"), OsString::from("1")),
        (OsString::from("AAA_ODYTTY_SORT"), OsString::from("1")),
    ];
    let block = build_env_block(&overrides, &[]);

    // Split the double-NUL-terminated block into raw key slices.
    let mut keys: Vec<Vec<u16>> = Vec::new();
    let mut current: Vec<u16> = Vec::new();
    for &unit in &block {
        if unit == 0 {
            if current.is_empty() {
                break;
            }
            keys.push(env_block::env_entry_key(&current).to_vec());
            current.clear();
        } else {
            current.push(unit);
        }
    }

    // Every adjacent pair is in non-decreasing case-insensitive order.
    for pair in keys.windows(2) {
        assert_ne!(
            env_name_cmp(&pair[0], &pair[1]),
            std::cmp::Ordering::Greater,
            "env block is not case-insensitively sorted"
        );
    }

    // The sentinel overrides landed in position (AAA before ZZZ), proving
    // they were inserted in sorted order, not appended.
    let lower = |k: &[u16]| String::from_utf16_lossy(k).to_ascii_lowercase();
    let aaa = keys.iter().position(|k| lower(k) == "aaa_odytty_sort");
    let zzz = keys.iter().position(|k| lower(k) == "zzz_odytty_sort");
    assert!(aaa.is_some() && zzz.is_some(), "overrides must be present");
    assert!(aaa < zzz, "AAA override must sort before ZZZ override");
}

#[test]
fn build_env_block_scrubs_removed_inherited_variable() {
    // Nested-launch scrub (Windows half): a variable inherited from this
    // process (as an outer integrated odytty would leak
    // ODYTTY_SHELL_INTEGRATION) must be ABSENT from the child block when
    // named in `removals`. Uses a uniquely named marker so the case-
    // insensitive drop is provable without depending on ambient env.
    // Hold the crate-wide env lock: concurrent `set_var`/`remove_var` from
    // another test is undefined behavior regardless of the variable name,
    // so every env-mutating test serializes on this one guard.
    let _env_guard = crate::test_lock::test_env_lock();
    let marker = format!("ODYTTY_SCRUB_PROBE_{}", std::process::id());
    // SAFETY: the shared env guard above serializes this window against
    // every other env-mutating test; the marker name is unique to this
    // process so no other test observes it.
    unsafe {
        std::env::set_var(&marker, "leaked");
    }

    let split_keys = |block: &[u16]| -> Vec<String> {
        let mut keys = Vec::new();
        let mut current: Vec<u16> = Vec::new();
        for &unit in block {
            if unit == 0 {
                if current.is_empty() {
                    break;
                }
                keys.push(
                    String::from_utf16_lossy(env_block::env_entry_key(&current))
                        .to_ascii_uppercase(),
                );
                current.clear();
            } else {
                current.push(unit);
            }
        }
        keys
    };

    // Without a removal the inherited marker is present (proves the probe).
    let present = split_keys(&build_env_block(&[], &[]));
    assert!(
        present.iter().any(|k| k == &marker.to_ascii_uppercase()),
        "probe marker must be inherited into the base block"
    );

    // Naming it in `removals` (case-insensitively) drops it entirely.
    let scrubbed = split_keys(&build_env_block(
        &[],
        &[OsString::from(marker.to_ascii_lowercase())],
    ));
    assert!(
        scrubbed.iter().all(|k| k != &marker.to_ascii_uppercase()),
        "removed variable must not survive into the child block"
    );

    // SAFETY: same single-threaded window; undo the marker.
    unsafe {
        std::env::remove_var(&marker);
    }
}

#[test]
fn find_exe_in_dirs_requires_absolute_existing_file() {
    // an empty PATH segment and any relative
    // entry must be skipped so a `pwsh.exe` planted in the process working
    // directory cannot be resolved. Only an absolute existing file matches.
    let scratch = crate::test_dirs::ScratchDir::new("windows-exe-dirs-");
    let tmp = scratch.path().to_owned();
    let exe = "odytty_d6_probe.exe";
    std::fs::write(tmp.join(exe), b"x").expect("write probe");

    // An empty segment (skipped) followed by the real absolute dir resolves
    // to the absolute file.
    let dirs = vec![PathBuf::new(), tmp.clone()];
    let found = find_exe_in_dirs(dirs, exe);
    assert_eq!(found.as_deref(), Some(tmp.join(exe).as_os_str()));

    // A relative directory entry is rejected even if a same-named file
    // exists under it, because the joined candidate is not absolute.
    let rel = PathBuf::from("some_relative_dir");
    assert!(find_exe_in_dirs(vec![rel], exe).is_none());

    // A lone empty segment resolves nothing.
    assert!(find_exe_in_dirs(vec![PathBuf::new()], exe).is_none());
}

#[test]
fn startup_failure_reported_only_for_unrequested_abnormal_immediate_exit() {
    // a genuine loader/DLL-init failure
    // (abnormal, immediate, not requested) is reported; a deliberate
    // teardown (kill/Drop force-terminates with KILL_EXIT_CODE) within the
    // window is NOT - closing a fresh tab must not trip the "could not start
    // a usable shell" diagnostic.
    let quick = Duration::from_millis(10);
    let late = STARTUP_FAILURE_WINDOW + Duration::from_millis(1);
    assert!(should_report_startup_failure(0xC000_0142, quick, false));
    assert!(!should_report_startup_failure(0xC000_0142, quick, true));
    assert!(!should_report_startup_failure(KILL_EXIT_CODE, quick, true));
    assert!(!should_report_startup_failure(0, quick, false));
    assert!(!should_report_startup_failure(
        STILL_ACTIVE_CODE,
        quick,
        false
    ));
    assert!(!should_report_startup_failure(1, late, false));
}

#[test]
fn pcon_teardown_flag_defaults_false_and_latches() {
    // The teardown latch starts clear and stays set once requested.
    let pcon = PconShared::new(0);
    assert!(!pcon.is_teardown_requested());
    pcon.request_teardown();
    assert!(pcon.is_teardown_requested());
}

#[test]
fn spawn_held_scopes_the_hold_to_its_closure() {
    let dims = Dimensions {
        rows: 24,
        columns: 80,
    };
    assert!(!crate::pty::hold_start_requested());
    let held = crate::pty::spawn_held(|| {
        assert!(crate::pty::hold_start_requested());
        PtySession::spawn_shell_command(dims, "exit 0")
    })
    .expect("held spawn");
    assert!(
        !crate::pty::hold_start_requested(),
        "restored after the closure"
    );
    assert!(held.start_is_held());
    let ordinary = PtySession::spawn_shell_command(dims, "exit 0").expect("ordinary spawn");
    assert!(!ordinary.start_is_held(), "an ordinary spawn runs at once");
    held.start_held();
    assert!(!held.start_is_held());
    held.start_held();
}

#[test]
fn killing_a_held_child_ends_it_without_starting_it() {
    let mut session = crate::pty::spawn_held(|| {
        PtySession::spawn_shell_command(
            Dimensions {
                rows: 24,
                columns: 80,
            },
            "ping -n 30 127.0.0.1",
        )
    })
    .expect("held spawn");
    assert!(session.start_is_held());
    let held = session.held.as_ref().expect("held start").clone();
    assert_eq!(held.outcome(), StartOutcome::NotStarted);
    let start = Instant::now();
    session.kill().expect("kill held child");
    let _ = session.wait().expect("reap held child");
    assert_eq!(held.outcome(), StartOutcome::NotStarted);
    assert!(start.elapsed() < Duration::from_secs(5), "kill never waits");
}

#[test]
fn duplicated_pipe_handles_outlive_each_original_handle() {
    use std::io::{Read, Write};
    // SAFETY: create_pipe returns two independently owned live pipe handles.
    let (read, write) = unsafe { create_pipe() }.expect("pipe");
    let mut reader = duplicate(&read).expect("duplicate reader");
    let writer = duplicate_owned_handle(&write).expect("duplicate writer");
    drop(read);
    drop(write);
    let mut writer = File::from(writer);
    writer
        .write_all(b"independent")
        .expect("write after originals close");
    drop(writer);
    let mut bytes = Vec::new();
    reader
        .read_to_end(&mut bytes)
        .expect("read until duplicate writer closes");
    assert_eq!(bytes, b"independent");
}

/// A held child that no resize releases starts after the armed limit, and
/// only once armed: an unarmed held child is not started by the waiter.
#[test]
fn a_held_child_starts_on_its_own_only_after_the_fallback_is_armed() {
    let dims = Dimensions {
        rows: 24,
        columns: 80,
    };
    let armed = crate::pty::spawn_held(|| PtySession::spawn_shell_command(dims, "exit 0"))
        .expect("held spawn");
    let mut unarmed =
        crate::pty::spawn_held(|| PtySession::spawn_shell_command(dims, "ping -n 30 127.0.0.1"))
            .expect("held spawn");
    assert!(!armed.held_start_fallback_is_armed());

    armed.arm_held_start_fallback_after(Duration::from_millis(100));
    assert!(armed.held_start_fallback_is_armed());
    let deadline = Instant::now() + Duration::from_secs(10);
    while armed.start_is_held() {
        assert!(
            Instant::now() < deadline,
            "the armed fallback never released it"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    let _ = armed
        .read_to_end()
        .expect("the released child runs to its exit");

    // Well past the armed sibling's limit, the unarmed child is still held.
    std::thread::sleep(Duration::from_millis(500));
    assert!(unarmed.start_is_held(), "an unarmed child is never started");
    unarmed.kill().expect("kill held child");
    let _ = unarmed.wait().expect("reap held child");
}

/// A successful release publishes the start time; a second release is a no-op.
#[test]
fn releasing_a_held_child_records_when_it_started() {
    let dims = Dimensions {
        rows: 24,
        columns: 80,
    };
    let session = crate::pty::spawn_held(|| PtySession::spawn_shell_command(dims, "exit 0"))
        .expect("held spawn");
    let held = session.held.as_ref().expect("held start").clone();
    assert_eq!(held.outcome(), StartOutcome::NotStarted);
    let before = Instant::now();
    assert!(held.release().expect("resume"));
    assert!(matches!(held.outcome(), StartOutcome::Started(at) if at >= before));
    assert!(!held.release().expect("second release"), "single winner");
    let _ = session.read_to_end().expect("child exits");
}

/// The startup-failure window counts from the resume of a held child, so an
/// immediate failure after a long hold is still reported; a failed resume
/// reports itself rather than the termination that followed.
#[test]
fn startup_reports_measure_a_held_child_from_its_resume() {
    let long_ago = Instant::now()
        .checked_sub(Duration::from_secs(10))
        .expect("monotonic clock far enough from its origin");
    let failure = Some(0xC000_0142);

    let resumed_now = StartOutcome::Started(Instant::now());
    assert!(startup_report(&resumed_now, long_ago, failure, false).is_some());
    assert!(startup_report(&resumed_now, long_ago, failure, true).is_none());
    assert!(startup_report(&resumed_now, long_ago, Some(0), false).is_none());

    let resumed_long_ago = StartOutcome::Started(long_ago);
    assert!(startup_report(&resumed_long_ago, long_ago, failure, false).is_none());

    assert!(startup_report(&StartOutcome::NotStarted, long_ago, failure, false).is_none());
    assert!(startup_report(&StartOutcome::NotStarted, Instant::now(), failure, false).is_some());

    let failed = StartOutcome::ResumeFailed("Access is denied.".to_owned());
    let line = startup_report(&failed, long_ago, Some(KILL_EXIT_CODE), false)
        .expect("a failed resume is reported");
    assert!(line.contains("could not be started"), "{line:?}");
    assert!(line.contains("Access is denied."), "{line:?}");
    assert!(startup_report(&failed, long_ago, None, false).is_some());
    assert!(
        startup_report(&failed, long_ago, Some(KILL_EXIT_CODE), true).is_none(),
        "a close during the failed start is not reported"
    );
}

/// The bounded wait `Drop` relies on reports a running child as not exited and
/// a killed one as exited, without blocking on the live one.
#[test]
fn the_bounded_wait_reports_running_then_exited() {
    let dims = Dimensions {
        rows: 24,
        columns: 80,
    };
    let mut session =
        PtySession::spawn_shell_command(dims, "ping -n 30 127.0.0.1").expect("long-running child");
    assert!(!session.wait_timeout(0), "a running child has not exited");
    session.kill().expect("kill the child");
    assert!(
        session.wait_timeout(10_000),
        "a killed child is reaped within the wait"
    );
}

/// The default interpreter's last resort is an absolute path, and a bare
/// program name that exists on `PATH` is pinned to its absolute file.
#[test]
fn bare_program_names_are_pinned_to_absolute_files() {
    let shell = default_shell();
    assert!(
        Path::new(&shell.program).is_absolute(),
        "{:?}",
        shell.program
    );
    let mut command = CommandBuilder::new("cmd");
    pin_bare_program(&mut command).expect("cmd is in System32");
    let pinned = PathBuf::from(command.program());
    assert!(pinned.is_absolute(), "{pinned:?}");
    assert!(pinned.is_file(), "{pinned:?}");
    // A directory part is the caller's own path and is kept as given.
    let mut given = CommandBuilder::new(r".\tool.exe");
    pin_bare_program(&mut given).expect("a path is not looked up");
    assert_eq!(given.program(), &OsString::from(r".\tool.exe"));
}

/// A bare name found in none of the safe directories is refused before any
/// pseudoconsole exists, never handed to `CreateProcessW` to search the launch
/// directory.
#[test]
fn an_unresolved_bare_program_is_refused_before_the_spawn() {
    let name = "definitely-not-a-real-binary-xyz";
    let mut missing = CommandBuilder::new(name);
    let error = pin_bare_program(&mut missing).expect_err("not found anywhere safe");
    assert!(error.to_string().contains(name), "{error}");
    assert_eq!(missing.program(), &OsString::from(name));
    let dims = Dimensions {
        rows: 24,
        columns: 80,
    };
    let spawned = PtySession::spawn_command(dims, CommandBuilder::new(name));
    let error = spawned.err().expect("the spawn is refused");
    assert!(error.to_string().contains(name), "{error}");
}

/// A relative, empty or drive-relative `ProgramFiles` or `SystemRoot` never
/// yields a candidate under the launch directory: the file check is not even
/// asked about it, whatever the file system holds.
#[test]
fn derived_shell_roots_must_be_drive_absolute() {
    let asked = std::cell::RefCell::new(Vec::new());
    let accept_all = |path: &Path| {
        asked.borrow_mut().push(path.to_path_buf());
        true
    };
    for unusable in ["", "Program Files", r".\Program Files", r"\PF", "C:PF"] {
        assert_eq!(
            pwsh_from_program_files(Some(OsString::from(unusable)), accept_all),
            None,
            "{unusable:?}"
        );
    }
    assert!(asked.borrow().is_empty(), "{:?}", asked.borrow());
    assert_eq!(pwsh_from_program_files(None, accept_all), None);

    for unusable in ["", "Windows", r".\Windows", r"\Windows", "C:Windows"] {
        let found = powershell_from_system_root(Some(OsString::from(unusable)), accept_all)
            .expect("the default Windows directory is used instead");
        assert_eq!(
            PathBuf::from(found),
            PathBuf::from(r"C:\Windows\System32\WindowsPowerShell\v1.0\powershell.exe"),
            "{unusable:?}"
        );
    }
    for path in asked.borrow().iter() {
        assert!(path.is_absolute(), "{path:?}");
    }

    let found = pwsh_from_program_files(Some(OsString::from(r"D:\Apps")), accept_all)
        .expect("a drive-absolute root is used");
    assert_eq!(
        PathBuf::from(found),
        PathBuf::from(r"D:\Apps\PowerShell\7\pwsh.exe")
    );
}
