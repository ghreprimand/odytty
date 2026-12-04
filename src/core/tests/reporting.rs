// SPDX-License-Identifier: GPL-3.0-only
//! Terminal reporting-surface fixtures: DECRQM/DECRPM, XTWINOPS report-only
//! queries, Secondary DA, and XTVERSION.

use super::*;

#[test]
fn decrqm_reports_default_dec_mode_inventory() {
    let mut terminal = Terminal::new(10, 4);

    terminal.advance(b"\x1b[?1$p");
    terminal.advance(b"\x1b[?6$p");
    terminal.advance(b"\x1b[?7$p");
    terminal.advance(b"\x1b[?12$p");
    terminal.advance(b"\x1b[?25$p");
    terminal.advance(b"\x1b[?1006$p");
    terminal.advance(b"\x1b[?1007$p");
    terminal.advance(b"\x1b[?2026$p");
    terminal.advance(b"\x1b[?4242$p");

    assert_eq!(
        terminal.take_host_output(),
        b"\x1b[?1;2$y\
          \x1b[?6;2$y\
          \x1b[?7;1$y\
          \x1b[?12;1$y\
          \x1b[?25;1$y\
          \x1b[?1006;2$y\
          \x1b[?1007;1$y\
          \x1b[?2026;2$y\
          \x1b[?4242;0$y"
    );
}

#[test]
fn alternate_scroll_mode_defaults_on_and_toggles() {
    let mut terminal = Terminal::new(10, 4);

    // Default on (xterm parity), and not on the alternate screen yet.
    assert!(terminal.alternate_scroll_enabled());
    assert!(!terminal.on_alternate_screen());

    // DECRST 1007 disables it; DECSET 1007 re-enables.
    terminal.advance(b"\x1b[?1007l");
    assert!(!terminal.alternate_scroll_enabled());
    terminal.advance(b"\x1b[?1007h");
    assert!(terminal.alternate_scroll_enabled());

    // Entering/leaving the alternate screen is tracked, and the 1007 flag
    // survives the switch (it is a terminal mode, not buffer state).
    terminal.advance(b"\x1b[?1049h");
    assert!(terminal.on_alternate_screen());
    assert!(terminal.alternate_scroll_enabled());
    terminal.advance(b"\x1b[?1049l");
    assert!(!terminal.on_alternate_screen());
}

#[test]
fn decrqm_reports_live_dec_mode_state() {
    let mut terminal = Terminal::new(10, 4);

    terminal.advance(b"\x1b[?1h\x1b[?1$p");
    terminal.advance(b"\x1b[2;4r\x1b[?6h\x1b[?6$p");
    terminal.advance(b"\x1b[?7l\x1b[?7$p");
    terminal.advance(b"\x1b[?12l\x1b[?12$p");
    terminal.advance(b"\x1b[?25l\x1b[?25$p");
    terminal.advance(b"\x1b[?1002h\x1b[?1002$p");
    terminal.advance(b"\x1b[?1006h\x1b[?1006$p");
    terminal.advance(b"\x1b[?1004h\x1b[?1004$p");
    terminal.advance(b"\x1b[?2004h\x1b[?2004$p");
    terminal.advance(b"\x1b[?2026h\x1b[?2026$p");
    terminal.advance(b"\x1b[?80h\x1b[?80$p");

    assert_eq!(
        terminal.take_host_output(),
        b"\x1b[?1;1$y\
          \x1b[?6;1$y\
          \x1b[?7;2$y\
          \x1b[?12;2$y\
          \x1b[?25;2$y\
          \x1b[?1002;1$y\
          \x1b[?1006;1$y\
          \x1b[?1004;1$y\
          \x1b[?2004;1$y\
          \x1b[?2026;1$y\
          \x1b[?80;1$y"
    );
}

#[test]
fn synchronized_output_mode_resets_on_decrst_ris_and_decstr() {
    let mut terminal = Terminal::new(10, 4);

    assert!(!terminal.synchronized_output_enabled());

    terminal.advance(b"\x1b[?2026h");
    assert!(terminal.synchronized_output_enabled());
    terminal.advance(b"\x1b[?2026l");
    assert!(!terminal.synchronized_output_enabled());

    terminal.advance(b"\x1b[?2026h\x1bc");
    assert!(!terminal.synchronized_output_enabled());

    terminal.advance(b"\x1b[?2026h\x1b[!p");
    assert!(!terminal.synchronized_output_enabled());
}

#[test]
fn decrqm_reports_ansi_known_and_unknown_modes() {
    let mut terminal = Terminal::new(10, 4);

    // IRM (mode 4) is implemented, so it reports its live reset state (2), not
    // the "permanently reset" (4) it used to claim. Mode 99 is unknown (0).
    terminal.advance(b"\x1b[4$p");
    terminal.advance(b"\x1b[99$p");
    assert_eq!(terminal.take_host_output(), b"\x1b[4;2$y\x1b[99;0$y");

    // After CSI 4 h, IRM reports set (1).
    terminal.advance(b"\x1b[4h\x1b[4$p");
    assert_eq!(terminal.take_host_output(), b"\x1b[4;1$y");
}

#[test]
fn decrqm_reports_alt_screen_and_saved_cursor_modes() {
    let mut terminal = Terminal::new(10, 4);

    terminal.advance(b"\x1b[?1048h\x1b[?1048$p");
    terminal.advance(b"\x1b[?1049h\x1b[?47$p\x1b[?1047$p\x1b[?1049$p\x1b[?1048$p");
    terminal.advance(b"\x1b[?1049l\x1b[?1049$p");

    assert_eq!(
        terminal.take_host_output(),
        b"\x1b[?1048;1$y\
          \x1b[?47;1$y\
          \x1b[?1047;1$y\
          \x1b[?1049;1$y\
          \x1b[?1048;2$y\
          \x1b[?1049;2$y"
    );
}

#[test]
fn decawm_can_disable_right_edge_wrap() {
    let mut terminal = Terminal::new(3, 2);

    terminal.advance(b"\x1b[?7labcde");

    assert_eq!(terminal.screen().plain_text(), "abe\n");
    assert_eq!(terminal.screen().cursor(), Position { row: 0, column: 2 });
}

#[test]
fn xtwinops_reports_text_pixels_cell_pixels_and_character_size() {
    let mut terminal = Terminal::new(10, 4);
    terminal.set_cell_metrics(9, 17);

    terminal.advance(b"\x1b[14t");
    terminal.advance(b"\x1b[16t");
    terminal.advance(b"\x1b[18t");

    assert_eq!(
        terminal.take_host_output(),
        b"\x1b[4;68;90t\x1b[6;17;9t\x1b[8;4;10t"
    );
}

#[test]
fn xtwinops_uses_headless_default_metrics_until_overridden() {
    let mut terminal = Terminal::new(10, 4);

    terminal.advance(b"\x1b[14t\x1b[16t");

    assert_eq!(terminal.take_host_output(), b"\x1b[4;64;80t\x1b[6;16;8t");
}

#[test]
fn xtwinops_manipulation_and_title_stack_ops_are_ignored() {
    let mut terminal = Terminal::new(10, 4);

    terminal.advance(b"\x1b]2;kept\x07\x1b[31mAB\r\nCD");
    let before = terminal.snapshot();
    terminal.advance(b"\x1b[1t\x1b[8;30;100t\x1b[22;0t\x1b[23;0t\x1b[24t");

    assert!(terminal.take_host_output().is_empty());
    assert_eq!(terminal.title(), Some("kept"));
    assert_eq!(terminal.snapshot(), before);
}

#[test]
fn responds_to_secondary_device_attributes() {
    let mut terminal = Terminal::new(10, 4);

    terminal.advance(b"\x1b[>c");

    // DA2 reports version inventory; graphics capability belongs to DA1.
    assert_eq!(terminal.take_host_output(), b"\x1b[>65;1;0c");
}

#[test]
fn tertiary_device_attributes_are_unimplemented_and_silent() {
    let mut terminal = Terminal::new(10, 4);
    terminal.advance(b"\x1b[=c");
    terminal.advance(b"\x1b[=0c");
    assert!(
        terminal.take_host_output().is_empty(),
        "DA3 has no implementation, so it must not invent a reply"
    );
}

#[test]
fn private_marked_da1_does_not_share_the_primary_reply() {
    let mut terminal = Terminal::new(10, 4);
    terminal.advance(b"\x1b[?c");
    assert!(
        terminal.take_host_output().is_empty(),
        "CSI ? c is not primary DA; only empty intermediates answer DA1"
    );
}

#[test]
fn responds_to_xtversion() {
    let mut terminal = Terminal::new(10, 4);
    let expected = format!("\x1bP>|OdyTTY {}\x1b\\", env!("CARGO_PKG_VERSION")).into_bytes();

    terminal.advance(b"\x1b[>0q");
    terminal.advance(b"\x1b[>1q");

    assert_eq!(terminal.take_host_output(), expected);
}

#[test]
fn xtgettcap_reports_known_and_unknown_capabilities() {
    let mut terminal = Terminal::new(10, 4);

    terminal.advance(b"\x1bP+q544e;436f;524742;5858\x1b\\");

    assert_eq!(
        terminal.take_host_output(),
        b"\x1bP1+r544e=787465726d2d323536636f6c6f72\x1b\\\
          \x1bP1+r436f=323536\x1b\\\
          \x1bP1+r524742=31\x1b\\\
          \x1bP0+r\x1b\\"
    );
}

#[test]
fn xtgettcap_does_not_advertise_sixel() {
    // Sixel autodetection for chafa/w3m/timg/Neovim plugins is DA1 bit 4, not
    // a termcap name. XTGETTCAP stays a conservative truth set; `sixel` is
    // unknown here so a DA1 change cannot silently fork a second claim.
    let mut terminal = Terminal::new(10, 4);
    terminal.advance(b"\x1bP+q736978656c\x1b\\");
    assert_eq!(terminal.take_host_output(), b"\x1bP0+r\x1b\\");
}

#[test]
fn xtgettcap_reports_function_key_and_backspace_encodings() {
    let mut terminal = Terminal::new(10, 4);

    // kf1;kf5;kf12;kbs in ASCII hex.
    terminal.advance(b"\x1bP+q6b6631;6b6635;6b663132;6b6273\x1b\\");

    // Values are the unmodified legacy encodings the input encoder produces:
    // kf1=\x1bOP kf5=\x1b[15~ kf12=\x1b[24~ kbs=\x7f.
    assert_eq!(
        terminal.take_host_output(),
        b"\x1bP1+r6b6631=1b4f50\x1b\\\
          \x1bP1+r6b6635=1b5b31357e\x1b\\\
          \x1bP1+r6b663132=1b5b32347e\x1b\\\
          \x1bP1+r6b6273=7f\x1b\\"
    );
}

#[test]
fn xtgettcap_ignores_malformed_hex_names() {
    let mut terminal = Terminal::new(10, 4);

    terminal.advance(b"\x1bP+q544;zzzz;544e\x1b\\");

    assert_eq!(
        terminal.take_host_output(),
        b"\x1bP1+r544e=787465726d2d323536636f6c6f72\x1b\\"
    );
}

#[test]
fn decrqss_reports_sgr_with_extended_underline_color() {
    let mut terminal = Terminal::new(10, 4);

    terminal.advance(b"\x1b[1;3;4:5;5;7;9;38:2::10:20:30;48;5;42;58:5:77m");
    terminal.advance(b"\x1bP$qm\x1b\\");

    assert_eq!(
        terminal.take_host_output(),
        b"\x1bP1$r1;3;4:5;5;7;9;38:2::10:20:30;48:5:42;58:5:77m\x1b\\"
    );
}

#[test]
fn decrqss_reports_cursor_style_and_scroll_region() {
    let mut terminal = Terminal::new(10, 6);

    terminal.advance(b"\x1b[5 q\x1bP$q q\x1b\\");
    terminal.advance(b"\x1b[2;5r\x1bP$qr\x1b\\");

    assert_eq!(
        terminal.take_host_output(),
        b"\x1bP1$r5 q\x1b\\\x1bP1$r2;5r\x1b\\"
    );
}

#[test]
fn decrqss_reports_decsca() {
    let mut terminal = Terminal::new(10, 4);

    terminal.advance(b"\x1bP$q\"q\x1b\\");
    terminal.advance(b"\x1b[1\"q\x1bP$q\"q\x1b\\");

    assert_eq!(
        terminal.take_host_output(),
        b"\x1bP1$r0\"q\x1b\\\x1bP1$r1\"q\x1b\\"
    );
}

#[test]
fn decrqss_rejects_unknown_selectors() {
    let mut terminal = Terminal::new(10, 4);

    terminal.advance(b"\x1bP$qx\x1b\\");

    assert_eq!(terminal.take_host_output(), b"\x1bP0$r\x1b\\");
}

#[test]
fn decrqss_reports_the_reset_sgr_state_as_a_single_zero() {
    // With no attributes set the collected parameter list is empty, and the
    // report must substitute the explicit reset parameter rather than send an
    // empty body. The non-empty case is covered by the extended-underline test.
    let mut terminal = Terminal::new(10, 4);

    terminal.advance(b"\x1bP$qm\x1b\\");
    assert_eq!(terminal.take_host_output(), b"\x1bP1$r0m\x1b\\");

    // Setting and then clearing every attribute returns to the same report.
    terminal.advance(b"\x1b[1;4;7;38;5;9m");
    terminal.advance(b"\x1bP$qm\x1b\\");
    assert_eq!(terminal.take_host_output(), b"\x1bP1$r1;4;7;91m\x1b\\");

    terminal.advance(b"\x1b[0m");
    terminal.advance(b"\x1bP$qm\x1b\\");
    assert_eq!(
        terminal.take_host_output(),
        b"\x1bP1$r0m\x1b\\",
        "a reset returns the report to the empty-parameter form"
    );
}

#[test]
fn odytty_font_query_reports_live_family_and_logical_pixels() {
    let mut terminal = Terminal::new(10, 4);
    terminal.set_font_report("Victor Mono", 20.0);
    terminal.advance(
        b"\x1bP+q6f64797474792d666f6e742d66616d696c79;6f64797474792d666f6e742d73697a652d7078\x1b\\",
    );
    assert_eq!(
        terminal.take_host_output(),
        b"\x1bP1+r6f64797474792d666f6e742d66616d696c79=566963746f72204d6f6e6f\x1b\\\
          \x1bP1+r6f64797474792d666f6e742d73697a652d7078=3230\x1b\\"
    );
}

#[test]
fn odytty_font_query_refuses_unavailable_or_invalid_metadata() {
    const QUERY: &[u8] = b"\x1bP+q6f64797474792d666f6e742d66616d696c79\x1b\\";
    let mut terminal = Terminal::new(10, 4);
    for (family, size) in [
        ("", 20.0),
        ("bad\u{1b}name", 20.0),
        ("Victor Mono", f32::NAN),
        ("Victor Mono", 0.0),
    ] {
        terminal.set_font_report(family, size);
        terminal.advance(QUERY);
        assert_eq!(terminal.take_host_output(), b"\x1bP0+r\x1b\\");
    }
    terminal.set_font_report("Victor Mono", 20.0);
    terminal.clear_font_report();
    terminal.advance(QUERY);
    assert_eq!(terminal.take_host_output(), b"\x1bP0+r\x1b\\");
}
