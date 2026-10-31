// SPDX-License-Identifier: GPL-3.0-only
//! Real PowerShell prompt encoding on Windows.

#[test]
fn powershell_emits_encoded_unicode_directory() {
    use std::process::Command;
    let scratch = crate::test_dirs::ScratchDir::new("ps-osc7-");
    let cwd = scratch.path().join("literal-é");
    std::fs::create_dir(&cwd).unwrap();
    let snippet = crate::shell_integration::snippet_for_shell("powershell").unwrap();
    let script = format!(
        "[Console]::OutputEncoding = [System.Text.Encoding]::UTF8\n{snippet}\n[Console]::Write((prompt))\n"
    );
    let env = crate::test_dirs::ChildEnv::new();
    let mut command = Command::new("powershell.exe");
    command.args([
        "-NoLogo",
        "-NoProfile",
        "-NonInteractive",
        "-Command",
        &script,
    ]);
    command
        .envs(env.vars())
        .env_remove("ODYTTY_SHELL_INTEGRATION")
        .current_dir(&cwd);
    crate::native::app::win_spawn::apply_no_console_window(&mut command);
    let output = match command.output() {
        Ok(output) => output,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            eprintln!("ODYTTY_TEST_SKIP: powershell unavailable");
            return;
        }
        Err(error) => panic!("launch PowerShell: {error}"),
    };
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let text = String::from_utf8(output.stdout).unwrap();
    let marker = "\x1b]7;file:///";
    assert_eq!(text.matches(marker).count(), 1, "{text:?}");
    let encoded = text
        .split_once(marker)
        .unwrap()
        .1
        .split_once('\x07')
        .unwrap()
        .0
        .as_bytes();
    let mut decoded = Vec::new();
    let mut i = 0;
    while i < encoded.len() {
        if encoded[i] == b'%' {
            decoded.push(
                u8::from_str_radix(std::str::from_utf8(&encoded[i + 1..i + 3]).unwrap(), 16)
                    .unwrap(),
            );
            i += 3;
        } else {
            decoded.push(encoded[i]);
            i += 1;
        }
    }
    assert_eq!(
        String::from_utf8(decoded).unwrap(),
        cwd.to_string_lossy().replace('\\', "/")
    );
}
