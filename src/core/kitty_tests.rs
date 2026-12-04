// SPDX-License-Identifier: GPL-3.0-only
use crate::graphics::{GraphicsProtocol, ImageStoreLimits};

use super::*;
use flate2::Compression;
use flate2::write::ZlibEncoder;
use std::io::Write;

fn b64(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for chunk in bytes.chunks(3) {
        let b0 = chunk[0];
        let b1 = *chunk.get(1).unwrap_or(&0);
        let b2 = *chunk.get(2).unwrap_or(&0);
        out.push(TABLE[(b0 >> 2) as usize] as char);
        out.push(TABLE[(((b0 & 0b0000_0011) << 4) | (b1 >> 4)) as usize] as char);
        if chunk.len() >= 2 {
            out.push(TABLE[(((b1 & 0b0000_1111) << 2) | (b2 >> 6)) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() == 3 {
            out.push(TABLE[(b2 & 0b0011_1111) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}

fn kitty_apc(control: &str, payload: &[u8]) -> Vec<u8> {
    format!("\x1b_G{control};{}\x1b\\", b64(payload)).into_bytes()
}

fn rgba_2x1() -> Vec<u8> {
    vec![255, 0, 0, 255, 0, 255, 0, 128]
}

fn png_rgba_2x1() -> Vec<u8> {
    let mut out = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut out, 2, 1);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header().unwrap();
        writer.write_image_data(&rgba_2x1()).unwrap();
    }
    out
}

fn png_header_with_large_dimensions(width: u32, height: u32) -> Vec<u8> {
    let mut out = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut out, width, height);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let _writer = encoder.write_header().unwrap();
    }
    out
}

#[test]
fn parses_control_and_payload_without_new_dependencies() {
    let (control, payload) =
        super::kitty::test_parse_apc(b"Gf=32,a=T,t=d,s=2,v=1,c=3,r=1,i=9,p=4;QUJD").expect("parse");

    assert_eq!(control.format, Some(32));
    assert_eq!(control.action, Some('T'));
    assert_eq!(control.transmission, Some('d'));
    assert_eq!(control.width, Some(2));
    assert_eq!(control.height, Some(1));
    assert_eq!(control.display_columns, Some(3));
    assert_eq!(control.display_rows, Some(1));
    assert_eq!(control.image_id, Some(9));
    assert_eq!(control.placement_id, Some(4));
    assert_eq!(control.image_number, None);
    assert_eq!(control.compression, None);
    assert_eq!(payload, b"QUJD");
}

#[test]
fn base64_decoder_accepts_padded_and_unpadded_payloads() {
    assert_eq!(
        super::kitty::test_decode_base64(b"TWFu", 16).unwrap(),
        b"Man"
    );
    assert_eq!(
        super::kitty::test_decode_base64(b"TWE=", 16).unwrap(),
        b"Ma"
    );
    assert_eq!(super::kitty::test_decode_base64(b"TQ==", 16).unwrap(), b"M");
}

#[test]
fn kitty_rgba_transmit_and_display_places_at_cursor_and_moves_past_it_by_default() {
    let mut t = Terminal::new(20, 4);
    t.advance(b"\x1b[2;4H");
    t.advance(&kitty_apc("f=32,a=T,t=d,s=2,v=1,c=2,r=1,i=42", &rgba_2x1()));

    let visible = t.visible_graphics(0);
    assert_eq!(visible.len(), 1);
    assert_eq!(visible[0].protocol, GraphicsProtocol::Kitty);
    assert_eq!(visible[0].row, 1);
    assert_eq!(visible[0].column, 3);
    assert_eq!(visible[0].display_columns, 2);
    assert_eq!(visible[0].display_rows, 1);
    // Default policy: right by the placement's columns, down by its rows less
    // one.
    assert_eq!(
        t.screen().cursor(),
        crate::core::Position { row: 1, column: 5 }
    );
    assert_eq!(t.take_host_output(), b"\x1b_Gi=42;OK\x1b\\");

    let image = t.graphics().store().get(visible[0].image_id).unwrap();
    assert_eq!(image.protocol_id, Some(42));
    assert_eq!(image.rgba, rgba_2x1());
}

#[test]
fn kitty_rgb_transmit_expands_to_opaque_rgba_without_display() {
    let mut t = Terminal::new(20, 4);
    t.advance(&kitty_apc("f=24,a=t,t=d,s=2,v=1,i=7", &[1, 2, 3, 4, 5, 6]));

    assert!(t.visible_graphics(0).is_empty());
    assert_eq!(t.graphics().store().len(), 1);
    let image = t
        .graphics()
        .store()
        .get(crate::graphics::StoredImageId(1))
        .unwrap();
    assert_eq!(image.rgba, vec![1, 2, 3, 255, 4, 5, 6, 255]);
    assert_eq!(t.take_host_output(), b"\x1b_Gi=7;OK\x1b\\");
}

#[test]
fn kitty_chunked_transmission_accumulates_until_final_chunk() {
    let mut t = Terminal::new(20, 4);
    let payload = rgba_2x1();
    let encoded = b64(&payload);
    let split = encoded.len() / 2;

    let first = format!(
        "\x1b_Gf=32,a=T,t=d,s=2,v=1,i=5,m=1;{}\x1b\\",
        &encoded[..split]
    );
    let second = format!("\x1b_Gm=0;{}\x1b\\", &encoded[split..]);
    t.advance(first.as_bytes());
    assert!(t.visible_graphics(0).is_empty());
    assert_eq!(t.take_host_output(), b"\x1b_Gi=5;OK\x1b\\");

    t.advance(second.as_bytes());
    assert_eq!(t.visible_graphics(0).len(), 1);
    assert_eq!(t.take_host_output(), b"\x1b_Gi=5;OK\x1b\\");
}

#[test]
fn named_transport_policy_does_not_change_direct_or_chunked_bytes() {
    fn run(enabled: bool) -> (Vec<u8>, Vec<u8>, Vec<u8>) {
        let mut terminal = Terminal::new(20, 4);
        terminal.set_kitty_named_transports_enabled(enabled);
        terminal.advance(&kitty_apc("f=32,a=T,t=d,s=2,v=1,i=71", &rgba_2x1()));
        let direct_response = terminal.take_host_output();

        let encoded = b64(&rgba_2x1());
        let split = encoded.len() / 2;
        let first = format!(
            "\x1b_Gf=32,a=t,t=d,s=2,v=1,i=72,m=1;{}\x1b\\",
            &encoded[..split]
        );
        let final_chunk = format!("\x1b_Gm=0;{}\x1b\\", &encoded[split..]);
        terminal.advance(first.as_bytes());
        terminal.advance(final_chunk.as_bytes());
        let chunked_response = terminal.take_host_output();
        let stored = terminal
            .graphics()
            .store()
            .get(crate::graphics::StoredImageId(2))
            .unwrap()
            .rgba
            .clone();
        (direct_response, chunked_response, stored)
    }

    assert_eq!(run(false), run(true));
}

/// Several intermediate `m=1` chunks assemble one image before the final
/// `m=0` chunk.
#[test]
fn kitty_chunked_transmission_accepts_many_intermediate_chunks() {
    let mut t = Terminal::new(20, 4);
    let payload = rgba_2x1();
    let encoded = b64(&payload);
    assert!(encoded.len() >= 4, "need at least 4 bytes to split 4 ways");
    let quarter = encoded.len() / 4;

    let first = format!(
        "\x1b_Gf=32,a=T,t=d,s=2,v=1,i=9,m=1;{}\x1b\\",
        &encoded[..quarter]
    );
    t.advance(first.as_bytes());
    assert_eq!(t.take_host_output(), b"\x1b_Gi=9;OK\x1b\\");

    // Two more INTERMEDIATE chunks - the shape the old code rejected.
    for part in [
        &encoded[quarter..2 * quarter],
        &encoded[2 * quarter..3 * quarter],
    ] {
        t.advance(format!("\x1b_Gm=1;{part}\x1b\\").as_bytes());
        assert!(t.visible_graphics(0).is_empty());
        let out = String::from_utf8(t.take_host_output()).unwrap();
        assert!(
            out.contains("OK"),
            "intermediate chunk must be accepted, got: {out:?}"
        );
    }

    t.advance(format!("\x1b_Gm=0;{}\x1b\\", &encoded[3 * quarter..]).as_bytes());
    assert_eq!(t.visible_graphics(0).len(), 1);
    let image = t
        .graphics()
        .store()
        .get(t.visible_graphics(0)[0].image_id)
        .unwrap();
    assert_eq!(image.rgba, rgba_2x1());
    assert_eq!(t.take_host_output(), b"\x1b_Gi=9;OK\x1b\\");
}

/// C3 budget: every intermediate-chunk append enforces the same
/// `MAX_PENDING_ENCODED_BYTES` cap the final-chunk merge does - a client
/// cannot grow the pending accumulation without bound one `m=1` chunk at a
/// time. Uses the private test seam to avoid feeding ~100 MB of base64
/// through the parser.
#[test]
fn kitty_intermediate_chunk_append_enforces_pending_budget() {
    const MAX: usize = 96 * 1024 * 1024; // MAX_PENDING_ENCODED_BYTES

    // Within budget: accepted.
    assert_eq!(
        super::kitty::test_intermediate_chunk_append(1024, 1024),
        None
    );
    // Exactly at the cap: still accepted (inclusive bound, matches the
    // final-merge check).
    assert_eq!(
        super::kitty::test_intermediate_chunk_append(MAX - 8, 8),
        None
    );
    // One byte over: rejected.
    assert_eq!(
        super::kitty::test_intermediate_chunk_append(MAX - 8, 9),
        Some("payload-too-large")
    );
}

#[test]
fn kitty_cursor_stays_put_when_c_flag_is_one() {
    let mut t = Terminal::new(20, 4);
    t.advance(&kitty_apc("f=32,a=T,t=d,s=2,v=1,r=2,C=1", &rgba_2x1()));

    assert_eq!(t.visible_graphics(0).len(), 1);
    assert_eq!(
        t.screen().cursor(),
        crate::core::Position { row: 0, column: 0 }
    );
}

#[test]
fn kitty_invalid_payload_returns_error_and_no_placement() {
    let mut t = Terminal::new(20, 4);
    t.advance(b"\x1b_Gf=32,a=T,t=d,s=2,v=1;!!!!\x1b\\");

    assert!(t.visible_graphics(0).is_empty());
    assert!(
        String::from_utf8(t.take_host_output())
            .unwrap()
            .contains("invalid-payload")
    );
}

#[test]
fn kitty_huge_declared_dimensions_error_without_overflow() {
    // s=v=4294967295: `pixel_count` fits u64 (u32::MAX² ≈ 1.844e19), but the
    // follow-on `pixels * 4` / `pixels * 3` byte-size multiplies exceed u64.
    // Regression: those were unchecked, panicking in debug builds (and wrapping
    // in release, spoofing the length check). Must map to payload-too-large.
    let mut t = Terminal::new(20, 4);
    t.advance(b"\x1b_Gf=32,a=t,t=d,s=4294967295,v=4294967295;AAAA\x1b\\");
    assert!(t.visible_graphics(0).is_empty());
    let out = String::from_utf8(t.take_host_output()).unwrap();
    assert!(out.contains("payload-too-large"), "f=32 response: {out:?}");

    // f=24 hits the `pixels * 3` sibling site the same way.
    t.advance(b"\x1b_Gf=24,a=t,t=d,s=4294967295,v=4294967295;AAAA\x1b\\");
    assert!(t.visible_graphics(0).is_empty());
    let out = String::from_utf8(t.take_host_output()).unwrap();
    assert!(out.contains("payload-too-large"), "f=24 response: {out:?}");
}

#[test]
fn kitty_png_transmit_and_display_decodes_to_rgba8() {
    let mut t = Terminal::new(20, 4);
    t.advance(&kitty_apc("f=100,a=T,t=d,s=2,v=1,i=11", &png_rgba_2x1()));

    let visible = t.visible_graphics(0);
    assert_eq!(visible.len(), 1);
    assert_eq!(visible[0].protocol, GraphicsProtocol::Kitty);
    assert_eq!(visible[0].display_columns, 1);
    assert_eq!(visible[0].display_rows, 1);
    let image = t.graphics().store().get(visible[0].image_id).unwrap();
    assert_eq!(image.protocol_id, Some(11));
    assert_eq!(image.width, 2);
    assert_eq!(image.height, 1);
    assert_eq!(image.rgba, rgba_2x1());
    assert_eq!(t.take_host_output(), b"\x1b_Gi=11;OK\x1b\\");
}

#[test]
fn kitty_png_chunked_transmission_accumulates_until_final_chunk() {
    let mut t = Terminal::new(20, 4);
    let encoded = b64(&png_rgba_2x1());
    let split = encoded.len() / 2;
    let first = format!("\x1b_Gf=100,a=T,t=d,i=12,m=1;{}\x1b\\", &encoded[..split]);
    let second = format!("\x1b_Gm=0;{}\x1b\\", &encoded[split..]);

    t.advance(first.as_bytes());
    assert!(t.visible_graphics(0).is_empty());
    assert_eq!(t.take_host_output(), b"\x1b_Gi=12;OK\x1b\\");

    t.advance(second.as_bytes());
    assert_eq!(t.visible_graphics(0).len(), 1);
    let image = t
        .graphics()
        .store()
        .get(t.visible_graphics(0)[0].image_id)
        .unwrap();
    assert_eq!(image.rgba, rgba_2x1());
    assert_eq!(t.take_host_output(), b"\x1b_Gi=12;OK\x1b\\");
}

#[test]
fn kitty_png_dimension_mismatch_returns_explicit_error() {
    let mut t = Terminal::new(20, 4);
    t.advance(&kitty_apc("f=100,a=T,t=d,s=3,v=1", &png_rgba_2x1()));

    assert!(t.visible_graphics(0).is_empty());
    assert!(
        String::from_utf8(t.take_host_output())
            .unwrap()
            .contains("dimension-mismatch")
    );
}

#[test]
fn kitty_malformed_png_returns_error_and_no_placement() {
    let mut t = Terminal::new(20, 4);
    t.advance(&kitty_apc("f=100,a=T,t=d", b"not a png"));

    assert!(t.visible_graphics(0).is_empty());
    assert!(
        String::from_utf8(t.take_host_output())
            .unwrap()
            .contains("invalid-payload")
    );
}

#[test]
fn kitty_png_header_rejects_oversized_dimensions_before_frame_decode() {
    let mut t = Terminal::new(20, 4);
    let limits = ImageStoreLimits {
        max_decoded_bytes: 1024,
        max_images: 4,
    };
    *t.graphics_mut() = crate::graphics::ImageScene::new(limits);

    t.advance(&kitty_apc(
        "f=100,a=T,t=d",
        &png_header_with_large_dimensions(10_000, 10_000),
    ));

    assert!(t.visible_graphics(0).is_empty());
    assert!(
        String::from_utf8(t.take_host_output())
            .unwrap()
            .contains("payload-too-large")
    );
}

#[test]
fn kitty_file_transmission_rejects_invalid_path() {
    // AAAA base64-decodes to three null bytes - rejected as an invalid path.
    let mut t = Terminal::new(20, 4);
    t.advance(b"\x1b_Gf=32,a=T,t=f,s=1,v=1;AAAA\x1b\\");

    assert!(t.visible_graphics(0).is_empty());
    let resp = String::from_utf8(t.take_host_output()).unwrap();
    assert!(
        resp.contains("EBADF") || resp.contains("EPERM") || resp.contains("EIO"),
        "transport error in response: {resp}"
    );
}

#[test]
fn kitty_truncated_payload_returns_error() {
    let mut t = Terminal::new(20, 4);
    t.advance(&kitty_apc("f=32,a=T,t=d,s=2,v=1", &[1, 2, 3, 4]));

    assert!(t.visible_graphics(0).is_empty());
    assert!(
        String::from_utf8(t.take_host_output())
            .unwrap()
            .contains("invalid-payload")
    );
}

#[test]
fn kitty_oversized_payload_is_rejected_by_store_cap() {
    let mut t = Terminal::new(20, 4);
    let limits = ImageStoreLimits {
        max_decoded_bytes: 4,
        max_images: 4,
    };
    *t.graphics_mut() = crate::graphics::ImageScene::new(limits);

    t.advance(&kitty_apc("f=32,a=T,t=d,s=2,v=1", &rgba_2x1()));

    assert!(t.visible_graphics(0).is_empty());
    assert!(
        String::from_utf8(t.take_host_output())
            .unwrap()
            .contains("payload-too-large")
    );
}

/// An error reply names the request it answers, as an OK reply does, so a
/// client with several commands in flight can match it. Every key the client
/// sent is echoed (`i=`, `I=`, `p=`); a request that named none keeps the bare
/// reply; `q=2` still silences the error.
#[test]
fn error_replies_name_the_request_they_answer() {
    let cases: &[(&str, &[u8], &[u8])] = &[
        (
            "image id",
            b"\x1b_Gf=32,a=T,s=1,v=1,i=31;A===\x1b\\",
            b"\x1b_Gi=31;invalid-payload\x1b\\",
        ),
        (
            "image number",
            b"\x1b_Gf=32,a=T,s=1,v=1,I=32;A===\x1b\\",
            b"\x1b_GI=32;invalid-payload\x1b\\",
        ),
        (
            "image id and placement id",
            b"\x1b_Gf=32,a=T,s=1,v=1,i=33,p=4;A===\x1b\\",
            b"\x1b_Gi=33,p=4;invalid-payload\x1b\\",
        ),
        (
            "image id, number and placement id",
            b"\x1b_Gf=32,a=T,s=1,v=1,i=1,I=2,p=3;AAAAAA==\x1b\\",
            b"\x1b_Gi=1,I=2,p=3;EINVAL:id-and-number\x1b\\",
        ),
        (
            "no keys at all keeps the bare reply",
            b"\x1b_Gf=32,a=T,s=1,v=1;A===\x1b\\",
            b"\x1b_G;invalid-payload\x1b\\",
        ),
        (
            "q=1 keeps errors",
            b"\x1b_Gf=32,a=T,s=1,v=1,i=34,q=1;A===\x1b\\",
            b"\x1b_Gi=34;invalid-payload\x1b\\",
        ),
        (
            "q=2 silences errors",
            b"\x1b_Gf=32,a=T,s=1,v=1,i=35,q=2;A===\x1b\\",
            b"",
        ),
    ];
    for (label, request, reply) in cases {
        let mut t = Terminal::new(20, 4);
        t.advance(request);
        assert_eq!(
            &t.take_host_output(),
            reply,
            "{label}: {}",
            String::from_utf8_lossy(request)
        );
    }
}

/// A continuation chunk carries none of the first chunk's keys, so its error
/// answers with the pending transfer's: the client matches it to the transfer
/// it started.
#[test]
fn a_failing_continuation_chunk_answers_with_the_first_chunks_keys() {
    let mut t = Terminal::new(20, 4);
    t.advance(b"\x1b_Gf=32,a=T,s=1,v=1,i=41,p=2,m=1;AAAA\x1b\\");
    assert_eq!(t.take_host_output(), b"\x1b_Gi=41,p=2;OK\x1b\\");
    t.advance(b"\x1b_Gm=0;A===\x1b\\");
    assert_eq!(
        t.take_host_output(),
        b"\x1b_Gi=41,p=2;invalid-payload\x1b\\"
    );
    assert!(t.visible_graphics(0).is_empty());
}

/// Each case carries a coherent 1x1 RGBA payload, so the control field named in
/// the case is the only thing wrong with it. A control key that does not parse
/// drops the whole command without a reply; the cases that do answer pin the
/// reply for their own defect.
#[test]
fn kitty_malformed_control_fields_are_refused_with_coherent_payloads() {
    const OK: &[u8] = b"\x1b_G;OK\x1b\\";
    let cases: &[(&str, &[u8], &[u8])] = &[
        ("key without a value", b"\x1b_Gf,a=T;AAAAAA==\x1b\\", b""),
        (
            "action of two characters",
            b"\x1b_Gf=32,a=TT,s=1,v=1;AAAAAA==\x1b\\",
            b"",
        ),
        (
            "non-numeric width",
            b"\x1b_Gf=32,a=T,s=x,v=1;AAAAAA==\x1b\\",
            b"",
        ),
        (
            "continuation without a pending transfer",
            b"\x1b_Gm=0;AAAAAA==\x1b\\",
            b"\x1b_G;unsupported-format\x1b\\",
        ),
        (
            "undecodable payload",
            b"\x1b_Gf=32,a=T,s=1,v=1;A===\x1b\\",
            b"\x1b_G;invalid-payload\x1b\\",
        ),
        (
            "an id and an image number together",
            b"\x1b_Gf=32,a=T,i=1,I=1,s=1,v=1;AAAAAA==\x1b\\",
            b"\x1b_Gi=1,I=1;EINVAL:id-and-number\x1b\\",
        ),
        (
            "first chunk of an unfinished transfer",
            b"\x1b_Gf=32,a=T,s=1,v=1,m=1;AAAAAA==\x1b\\",
            OK,
        ),
    ];
    for (label, case, reply) in cases {
        let mut t = Terminal::new(20, 4);
        t.advance(case);
        assert_eq!(&t.take_host_output(), reply, "{label}");
        assert!(t.visible_graphics(0).is_empty(), "{label}");
        assert_eq!(t.graphics().store().len(), 0, "{label}: nothing stored");
    }

    // The same payload and fields, with the defect removed, are accepted.
    let mut t = Terminal::new(20, 4);
    t.advance(b"\x1b_Gf=32,a=T,s=1,v=1;AAAAAA==\x1b\\");
    assert_eq!(t.take_host_output(), OK);
    assert_eq!(t.visible_graphics(0).len(), 1);
}

#[test]
fn kitty_quiet_two_suppresses_success_response() {
    let mut t = Terminal::new(20, 4);
    t.advance(&kitty_apc("f=32,a=T,t=d,s=2,v=1,q=2", &rgba_2x1()));

    assert_eq!(t.visible_graphics(0).len(), 1);
    assert!(t.take_host_output().is_empty());
}

#[test]
fn kitty_quiet_two_suppresses_error_response() {
    // C19: q=2 suppresses ERROR responses too (kitty spec), not just OK ones.
    let mut t = Terminal::new(20, 4);
    // invalid-payload error with q=2: no response bytes at all.
    t.advance(b"\x1b_Gf=32,a=T,t=d,s=2,v=1,q=2;!!!!\x1b\\");
    assert!(t.visible_graphics(0).is_empty());
    assert!(
        t.take_host_output().is_empty(),
        "q=2 must suppress the error response"
    );
}

#[test]
fn kitty_quiet_on_first_chunk_suppresses_error_on_later_chunk() {
    // C19: for chunked transmissions the quiet level rides on the FIRST
    // chunk's control data; an error surfaced by a later chunk (bad payload at
    // the final merge) must honor it.
    let mut t = Terminal::new(20, 4);
    t.advance(b"\x1b_Gf=32,a=T,t=d,s=2,v=1,q=2,m=1;AA\x1b\\");
    let _ = t.take_host_output(); // chunk ack (if any) is not under test
    t.advance(b"\x1b_Gm=0;!!!!\x1b\\"); // final chunk, undecodable payload
    assert!(t.visible_graphics(0).is_empty());
    assert!(
        t.take_host_output().is_empty(),
        "q=2 from the first chunk must suppress the final-chunk error"
    );
}

#[test]
fn kitty_quiet_one_still_reports_errors() {
    // C19 boundary: q=1 suppresses only OK responses - errors still report.
    let mut t = Terminal::new(20, 4);
    t.advance(b"\x1b_Gf=32,a=T,t=d,s=2,v=1,q=1;!!!!\x1b\\");
    let out = String::from_utf8(t.take_host_output()).unwrap();
    assert!(out.contains("invalid-payload"), "q=1 keeps errors: {out:?}");
}

#[test]
fn kitty_quiet_one_suppresses_success_response() {
    // Per the kitty spec q=1 suppresses SUCCESS responses (q=2 both).
    // The old code only suppressed at q=2, so every successful command
    // answered OK even when the client asked for quiet.
    let mut t = Terminal::new(20, 4);
    t.advance(&kitty_apc("f=32,a=T,t=d,s=2,v=1,q=1", &rgba_2x1()));

    assert_eq!(t.visible_graphics(0).len(), 1);
    assert!(
        t.take_host_output().is_empty(),
        "q=1 must suppress the OK response"
    );
}

#[test]
fn kitty_quiet_zero_reports_success_and_errors() {
    // Boundary pin: q=0 (or absent) keeps full response behavior.
    let mut t = Terminal::new(20, 4);
    t.advance(&kitty_apc("f=32,a=T,t=d,s=2,v=1,q=0", &rgba_2x1()));
    let out = String::from_utf8(t.take_host_output()).unwrap();
    assert!(out.contains("OK"), "q=0 keeps OK responses: {out:?}");

    t.advance(b"\x1b_Gf=32,a=T,t=d,s=2,v=1;!!!!\x1b\\");
    let out = String::from_utf8(t.take_host_output()).unwrap();
    assert!(
        out.contains("invalid-payload"),
        "no quiet keeps errors: {out:?}"
    );
}

#[test]
fn kitty_quiet_one_on_first_chunk_suppresses_chunk_acks_and_final_ok() {
    // Chunk acknowledgements are success responses; q=1 riding on the
    // first chunk must silence the intermediate acks AND the final OK, while
    // errors would still report (q=1 < 2).
    let mut t = Terminal::new(20, 4);
    let encoded = b64(&rgba_2x1());
    let (first, rest) = encoded.split_at(4);
    let (mid, last) = rest.split_at(4);
    t.advance(format!("\x1b_Gf=32,a=T,t=d,s=2,v=1,q=1,m=1;{first}\x1b\\").as_bytes());
    assert!(
        t.take_host_output().is_empty(),
        "q=1 must suppress the first-chunk ack"
    );
    t.advance(format!("\x1b_Gm=1;{mid}\x1b\\").as_bytes());
    assert!(
        t.take_host_output().is_empty(),
        "q=1 must suppress intermediate-chunk acks"
    );
    t.advance(format!("\x1b_Gm=0;{last}\x1b\\").as_bytes());
    assert_eq!(t.visible_graphics(0).len(), 1);
    assert!(
        t.take_host_output().is_empty(),
        "q=1 must suppress the final OK"
    );
}

#[test]
fn ris_clears_pending_kitty_chunks() {
    let mut t = Terminal::new(20, 4);
    let encoded = b64(&rgba_2x1());
    let first = format!("\x1b_Gf=32,a=T,t=d,s=2,v=1,m=1;{}\x1b\\", &encoded[..4]);
    t.advance(first.as_bytes());
    let _ = t.take_host_output();

    t.advance(b"\x1bc");
    let second = format!("\x1b_Gm=0;{}\x1b\\", &encoded[4..]);
    t.advance(second.as_bytes());

    assert!(t.visible_graphics(0).is_empty());
    assert!(
        String::from_utf8(t.take_host_output())
            .unwrap()
            .contains("unsupported-format")
    );
}

#[test]
fn kitty_alt_screen_placements_are_isolated() {
    let mut t = Terminal::new(20, 4);
    t.advance(&kitty_apc("f=32,a=T,t=d,s=2,v=1", &rgba_2x1()));
    assert_eq!(t.visible_graphics(0).len(), 1);

    t.advance(b"\x1b[?1049h");
    assert!(t.visible_graphics(0).is_empty());
    t.advance(&kitty_apc("f=32,a=T,t=d,s=2,v=1", &rgba_2x1()));
    assert_eq!(t.visible_graphics(0).len(), 1);

    t.advance(b"\x1b[?1049l");
    assert_eq!(t.visible_graphics(0).len(), 1);
}

// ---------------------------------------------------------------------------
// K3: placement surface: placement ids, z-index, source crop, cell scaling,
// pixel offset, and a=p display.
// ---------------------------------------------------------------------------

#[test]
fn parses_extended_placement_keys() {
    let (control, _payload) =
        super::kitty::test_parse_apc(b"Ga=T,f=32,s=2,v=1,x=1,y=2,w=3,h=4,X=5,Y=6,z=-7;QUJD")
            .expect("parse");
    assert_eq!(control.x, Some(1));
    assert_eq!(control.y, Some(2));
    assert_eq!(control.source_w, Some(3));
    assert_eq!(control.source_h, Some(4));
    assert_eq!(control.offset_x, Some(5));
    assert_eq!(control.offset_y, Some(6));
    assert_eq!(control.z_index, Some(-7));
}

#[test]
fn kitty_source_crop_recorded_on_placement() {
    let mut t = Terminal::new(20, 4);
    t.advance(&kitty_apc(
        "f=32,a=T,t=d,s=2,v=1,x=1,y=0,w=1,h=1,i=3",
        &rgba_2x1(),
    ));

    let visible = t.visible_graphics(0);
    assert_eq!(visible.len(), 1);
    assert_eq!(visible[0].source.x, 1);
    assert_eq!(visible[0].source.y, 0);
    assert_eq!(visible[0].source.width, 1);
    assert_eq!(visible[0].source.height, 1);
}

#[test]
fn kitty_pixel_offset_recorded_on_placement() {
    let mut t = Terminal::new(20, 4);
    t.advance(&kitty_apc("f=32,a=T,t=d,s=2,v=1,X=4,Y=7,i=3", &rgba_2x1()));

    let visible = t.visible_graphics(0);
    assert_eq!(visible.len(), 1);
    assert_eq!(visible[0].pixel_offset_x, 4);
    assert_eq!(visible[0].pixel_offset_y, 7);
}

#[test]
fn kitty_cell_scaling_uses_c_and_r() {
    let mut t = Terminal::new(20, 8);
    // Image is 2x1 px (default cell 8x16 -> 1x1), but c=4,r=2 forces the box.
    t.advance(&kitty_apc("f=32,a=T,t=d,s=2,v=1,c=4,r=2,i=3", &rgba_2x1()));

    let visible = t.visible_graphics(0);
    assert_eq!(visible.len(), 1);
    assert_eq!(visible[0].display_columns, 4);
    assert_eq!(visible[0].display_rows, 2);
}

#[test]
fn kitty_z_index_orders_negative_below_and_positive_above() {
    let mut t = Terminal::new(20, 4);
    // Same anchor, overlapping; z=5 transmitted first, z=-1 second.
    t.advance(&kitty_apc("f=32,a=T,t=d,s=2,v=1,i=1,z=5", &rgba_2x1()));
    t.advance(b"\x1b[1;1H");
    t.advance(&kitty_apc("f=32,a=T,t=d,s=2,v=1,i=2,z=-1", &rgba_2x1()));

    let visible = t.visible_graphics(0);
    assert_eq!(visible.len(), 2);
    // visible_placements sorts by (z_index, generation): negative first.
    assert_eq!(visible[0].z_index, -1);
    assert_eq!(visible[1].z_index, 5);
}

#[test]
fn kitty_same_placement_id_replaces_previous() {
    let mut t = Terminal::new(20, 4);
    t.advance(&kitty_apc("f=32,a=T,t=d,s=2,v=1,i=7,p=2", &rgba_2x1()));
    t.advance(b"\x1b[3;1H");
    t.advance(&kitty_apc("f=32,a=T,t=d,s=2,v=1,i=7,p=2", &rgba_2x1()));

    let visible = t.visible_graphics(0);
    assert_eq!(visible.len(), 1, "same (i,p) replaces, not appends");
    // The surviving placement is the second one (anchored at row 2).
    assert_eq!(visible[0].row, 2);
}

#[test]
fn kitty_distinct_placement_ids_coexist_for_one_image() {
    // Transmit once, then place twice: retransmitting under the same id
    // would replace the image and delete its placements.
    let mut t = Terminal::new(20, 4);
    t.advance(&kitty_apc("f=32,a=T,t=d,s=2,v=1,i=7,p=1", &rgba_2x1()));
    t.advance(b"\x1b[3;1H");
    t.advance(b"\x1b_Ga=p,i=7,p=2\x1b\\");

    assert_eq!(t.visible_graphics(0).len(), 2, "distinct p= coexist");
}

#[test]
fn kitty_display_existing_image_with_a_p() {
    let mut t = Terminal::new(20, 4);
    // Transmit only (no display), then display by protocol id with a=p.
    t.advance(&kitty_apc("f=32,a=t,t=d,s=2,v=1,i=9", &rgba_2x1()));
    assert!(t.visible_graphics(0).is_empty());
    assert_eq!(t.graphics().store().len(), 1);

    t.advance(b"\x1b[2;3H");
    t.advance(b"\x1b_Ga=p,i=9,p=1\x1b\\");

    let visible = t.visible_graphics(0);
    assert_eq!(visible.len(), 1, "a=p places the stored image");
    assert_eq!(visible[0].row, 1);
    assert_eq!(visible[0].column, 2);
    // No new image transmitted.
    assert_eq!(t.graphics().store().len(), 1);
    assert!(
        String::from_utf8(t.take_host_output())
            .unwrap()
            .contains("OK")
    );
}

#[test]
fn kitty_unnumbered_a_p_spam_stays_within_placement_cap() {
    let mut t = Terminal::new(20, 4);
    t.advance(&kitty_apc("f=32,a=t,t=d,s=2,v=1,i=9", &rgba_2x1()));

    let cap = crate::graphics::placement::MAX_IMAGE_PLACEMENTS_PER_BUFFER;
    for _ in 0..=cap {
        t.advance(b"\x1b_Ga=p,i=9\x1b\\");
    }

    assert_eq!(t.graphics().placements().len(), cap);
}

#[test]
fn kitty_display_unknown_image_with_a_p_errors() {
    let mut t = Terminal::new(20, 4);
    t.advance(b"\x1b_Ga=p,i=404,p=1\x1b\\");
    assert!(t.visible_graphics(0).is_empty());
    assert!(!t.take_host_output().is_empty());
}

#[test]
fn kitty_delete_by_image_id_with_placement_id_targets_protocol_id() {
    // Regression: delete d=i,p= must match the Kitty protocol placement id,
    // not the internal auto-increment PlacementId. Use p= values far from the
    // internal ids (which start at 1) so a coincidental match cannot pass.
    let mut t = Terminal::new(20, 6);
    t.advance(&kitty_apc("f=32,a=T,t=d,s=2,v=1,i=5,p=10", &rgba_2x1()));
    t.advance(b"\x1b[3;1H");
    t.advance(b"\x1b_Ga=p,i=5,p=20\x1b\\");
    assert_eq!(t.visible_graphics(0).len(), 2);

    // Delete only placement p=10 of image i=5.
    t.advance(b"\x1b_Ga=d,d=i,i=5,p=10\x1b\\");

    let visible = t.visible_graphics(0);
    assert_eq!(visible.len(), 1, "only the p=10 placement removed");
    assert_eq!(visible[0].row, 2, "p=20 placement (row 2) survives");
}

/// Animation actions (`a=f`, `a=a`, `a=c`) address an existing image, so with no
/// image transmitted they answer `ENOENT` rather than the old
/// "unsupported-action". Animation behavior itself lives in
/// `kitty_animation_tests`; this pins that the actions are dispatched at all,
/// and that an unknown action letter is still rejected as unsupported.
#[test]
fn kitty_animation_actions_are_dispatched_and_unknown_actions_are_not() {
    for action in ["a=f", "a=a", "a=c"] {
        let mut t = Terminal::new(20, 4);
        t.advance(&kitty_apc(
            &format!("f=32,{action},t=d,s=2,v=1,i=1"),
            &rgba_2x1(),
        ));
        assert!(t.visible_graphics(0).is_empty());
        let response = String::from_utf8(t.take_host_output()).unwrap();
        assert!(
            response.contains("ENOENT") || response.contains("malformed-control"),
            "animation action {action} reached its handler, got {response}"
        );
    }

    let mut t = Terminal::new(20, 4);
    t.advance(&kitty_apc("f=32,a=Z,t=d,s=2,v=1,i=1", &rgba_2x1()));
    assert!(
        String::from_utf8(t.take_host_output())
            .unwrap()
            .contains("unsupported-action"),
        "an unknown action letter is still rejected"
    );
}

#[test]
fn kitty_unicode_placeholder_key_creates_a_virtual_placement() {
    // U=1 makes the placement virtual: nothing is drawn at the cursor, and the
    // image waits for placeholder cells to name it. Full coverage of the
    // placeholder path lives in `placeholder_tests`.
    let mut t = Terminal::new(20, 4);
    t.advance(&kitty_apc(
        "f=32,a=T,t=d,s=2,v=1,i=1,U=1,c=2,r=1",
        &rgba_2x1(),
    ));
    assert!(t.visible_graphics(0).is_empty());
    assert!(t.graphics().placements().is_empty());
    assert_eq!(t.graphics().virtual_placements().len(), 1);
}

#[test]
fn kitty_unicode_placeholder_flag_other_than_one_places_normally() {
    // Only U=1 selects the virtual path; U=0 is the documented default and any
    // other value must not silently swallow the placement.
    let mut t = Terminal::new(20, 4);
    t.advance(&kitty_apc("f=32,a=T,t=d,s=2,v=1,i=1,U=0", &rgba_2x1()));
    assert_eq!(t.visible_graphics(0).len(), 1);
    assert!(t.graphics().virtual_placements().is_empty());
}

#[test]
fn kitty_eviction_removes_old_visible_placements() {
    let mut t = Terminal::new(20, 4);
    let limits = ImageStoreLimits {
        max_decoded_bytes: 1024,
        max_images: 1,
    };
    *t.graphics_mut() = crate::graphics::ImageScene::new(limits);

    t.advance(&kitty_apc("f=32,a=T,t=d,s=2,v=1,i=1", &rgba_2x1()));
    t.advance(&kitty_apc("f=32,a=T,t=d,s=2,v=1,i=2", &rgba_2x1()));

    assert_eq!(t.graphics().store().len(), 1);
    assert_eq!(t.visible_graphics(0).len(), 1);
    let image = t
        .graphics()
        .store()
        .get(t.visible_graphics(0)[0].image_id)
        .unwrap();
    assert_eq!(image.protocol_id, Some(2));
}

#[test]
fn kitty_display_rows_clamp_to_screen_like_columns() {
    // `r=` (and an extreme pixel height) clamps to the rows below the cursor,
    // mirroring the `c=` clamp: an attacker-chosen extent must not dwarf the
    // screen or feed unbounded values into downstream signed row arithmetic.
    let mut t = Terminal::new(20, 4);
    t.advance(b"\x1b[2;1H");
    t.advance(&kitty_apc(
        "f=32,a=T,t=d,s=2,v=1,c=2,r=9999999999999,i=61",
        &rgba_2x1(),
    ));

    let visible = t.visible_graphics(0);
    assert_eq!(visible.len(), 1);
    assert_eq!(
        visible[0].display_rows, 3,
        "rows clamp to the space below the cursor (4 rows, cursor on row 2)"
    );
}

#[test]
fn kitty_extreme_display_params_survive_and_stay_bounded() {
    // Both extents huge at the bottom-right corner: each clamps to 1 (the
    // remaining cell), placement succeeds, and cursor-movement mode c=1 with
    // a huge extent still lands inside the screen.
    let mut t = Terminal::new(6, 3);
    t.advance(b"\x1b[3;6H");
    t.advance(&kitty_apc(
        "f=32,a=T,t=d,s=2,v=1,c=9999999999999,r=9999999999999,C=0,i=62",
        &rgba_2x1(),
    ));
    let visible = t.visible_graphics(0);
    assert_eq!(visible.len(), 1);
    assert_eq!(visible[0].display_columns, 1);
    assert_eq!(visible[0].display_rows, 1);
    let cursor = t.screen().cursor();
    assert!(cursor.row < 3, "cursor stays on screen: {cursor:?}");
}

fn zlib(bytes: &[u8]) -> Vec<u8> {
    let mut encoder = ZlibEncoder::new(Vec::new(), Compression::fast());
    encoder.write_all(bytes).expect("zlib write");
    encoder.finish().expect("zlib finish")
}

fn zlib_zeros(len: usize) -> Vec<u8> {
    let mut encoder = ZlibEncoder::new(Vec::new(), Compression::fast());
    let chunk = [0u8; 256];
    let mut remaining = len;
    while remaining > 0 {
        let n = remaining.min(chunk.len());
        encoder.write_all(&chunk[..n]).expect("zlib zeros");
        remaining -= n;
    }
    encoder.finish().expect("zlib zeros finish")
}

fn host_text(terminal: &mut Terminal) -> String {
    String::from_utf8(terminal.take_host_output()).expect("host output is utf-8")
}

/// Payload compression (`o=z`) and image-number addressing (`I=`) are
/// transport-independent: they apply identically on every platform. The
/// Windows-unsupported shared-memory transport (`t=s`) is not exercised here
/// and stays unsupported.
#[test]
fn parses_image_number_and_compression_keys() {
    let (control, _) = super::kitty::test_parse_apc(b"Gf=32,a=T,o=z,I=13,i=9;QQ==").expect("parse");
    assert_eq!(control.compression, Some('z'));
    assert_eq!(control.image_number, Some(13));
    assert_eq!(control.image_id, Some(9));
}

#[test]
fn kitty_zlib_payload_renders_the_same_pixels_as_uncompressed() {
    let mut compressed = Terminal::new(20, 4);
    compressed.advance(&kitty_apc(
        "f=32,a=T,t=d,s=2,v=1,o=z,i=42",
        &zlib(&rgba_2x1()),
    ));
    let mut plain = Terminal::new(20, 4);
    plain.advance(&kitty_apc("f=32,a=T,t=d,s=2,v=1,i=42", &rgba_2x1()));

    assert!(
        host_text(&mut compressed).contains("OK"),
        "valid o=z must render, not be rejected as invalid-payload"
    );
    let placed = compressed.visible_graphics(0);
    assert_eq!(placed.len(), 1);
    let image = compressed
        .graphics()
        .store()
        .get(placed[0].image_id)
        .unwrap();
    assert_eq!(image.rgba, rgba_2x1());
    assert_eq!(
        image.rgba,
        plain
            .graphics()
            .store()
            .get(plain.visible_graphics(0)[0].image_id)
            .unwrap()
            .rgba
    );
}

#[test]
fn kitty_zlib_png_payload_renders() {
    let png = png_rgba_2x1();
    let mut t = Terminal::new(20, 4);
    t.advance(&kitty_apc("f=100,a=T,t=d,o=z,i=7", &zlib(&png)));

    assert!(host_text(&mut t).contains("OK"));
    let placed = t.visible_graphics(0);
    assert_eq!(placed.len(), 1);
    assert_eq!(
        t.graphics().store().get(placed[0].image_id).unwrap().rgba,
        rgba_2x1()
    );
}

#[test]
fn kitty_chunked_zlib_payload_assembles_then_inflates_once() {
    let encoded = b64(&zlib(&rgba_2x1()));
    let (first, second) = encoded.split_at(encoded.len() / 2);
    let mut t = Terminal::new(20, 4);
    t.advance(format!("\x1b_Gf=32,a=T,t=d,s=2,v=1,o=z,i=3,m=1;{first}\x1b\\").as_bytes());
    t.advance(format!("\x1b_Gm=0;{second}\x1b\\").as_bytes());

    assert!(host_text(&mut t).contains("OK"));
    assert_eq!(t.visible_graphics(0).len(), 1);
    assert_eq!(
        t.graphics()
            .store()
            .get(t.visible_graphics(0)[0].image_id)
            .unwrap()
            .rgba,
        rgba_2x1()
    );
}

#[test]
fn kitty_repeated_compression_markers_last_win_and_inflate_once() {
    let mut t = Terminal::new(20, 4);
    t.advance(&kitty_apc(
        "f=32,a=T,t=d,s=2,v=1,o=z,o=z,i=4",
        &zlib(&rgba_2x1()),
    ));
    assert!(host_text(&mut t).contains("OK"));
    assert_eq!(t.visible_graphics(0).len(), 1);
}

#[test]
fn kitty_double_compressed_payload_is_refused() {
    let nested = zlib(&zlib(&rgba_2x1()));
    let mut t = Terminal::new(20, 4);
    t.advance(&kitty_apc("f=32,a=T,t=d,s=2,v=1,o=z,i=5", &nested));
    let out = host_text(&mut t);
    assert!(
        out.contains("invalid-payload") || out.contains("EINVAL:compressed-payload"),
        "double-zlib must not render: {out:?}"
    );
    assert!(t.visible_graphics(0).is_empty());
    assert_eq!(t.graphics().store().len(), 0);
}

#[test]
fn kitty_truncated_zlib_stream_is_refused_without_a_placement() {
    let mut truncated = zlib(&rgba_2x1());
    truncated.pop();
    let mut t = Terminal::new(20, 4);
    t.advance(&kitty_apc("f=32,a=T,t=d,s=2,v=1,o=z,i=6", &truncated));
    let out = host_text(&mut t);
    assert!(
        out.contains("EINVAL:compressed-payload"),
        "truncated zlib must refuse at inflate, not allocate pixels: {out:?}"
    );
    assert!(t.visible_graphics(0).is_empty());
    assert_eq!(t.graphics().store().len(), 0);
}

#[test]
fn kitty_zlib_missing_trailer_is_refused_even_if_pixels_already_inflated() {
    // A cut-short zlib stream can produce every declared pixel before the
    // Adler-32 trailer arrives. Inflating with a reader that treats that as
    // clean EOF would answer OK. StreamEnd (terminating block + Adler-32)
    // is required; missing trailer is EINVAL:compressed-payload, store empty.
    let mut truncated = zlib(&rgba_2x1());
    assert!(
        truncated.len() > 4,
        "fixture must be large enough to drop a 4-byte trailer"
    );
    truncated.truncate(truncated.len() - 4);
    let mut t = Terminal::new(20, 4);
    t.advance(&kitty_apc("f=32,a=T,t=d,s=2,v=1,o=z,i=14", &truncated));
    let out = host_text(&mut t);
    assert!(
        out.contains("EINVAL:compressed-payload"),
        "missing zlib trailer must not render: {out:?}"
    );
    assert!(t.visible_graphics(0).is_empty());
    assert_eq!(t.graphics().store().len(), 0);
}

#[test]
fn kitty_zlib_header_with_garbage_body_is_refused() {
    let mut t = Terminal::new(20, 4);
    t.advance(&kitty_apc(
        "f=32,a=T,t=d,s=2,v=1,o=z,i=8",
        &[0x78, 0x9c, 0xff, 0x00, 0x01, 0x02],
    ));
    let out = host_text(&mut t);
    assert!(
        out.contains("EINVAL:compressed-payload"),
        "valid CMF/FLG plus junk must not inflate: {out:?}"
    );
    assert!(t.visible_graphics(0).is_empty());
    assert_eq!(t.graphics().store().len(), 0);
}

#[test]
fn kitty_empty_zlib_payload_is_refused() {
    let mut t = Terminal::new(20, 4);
    t.advance(&kitty_apc("f=32,a=T,t=d,s=2,v=1,o=z,i=9", &[]));
    let out = host_text(&mut t);
    assert!(
        out.contains("EINVAL:compressed-payload") || out.contains("invalid-payload"),
        "empty o=z payload must refuse: {out:?}"
    );
    assert!(t.visible_graphics(0).is_empty());
    assert_eq!(t.graphics().store().len(), 0);
}

#[test]
fn kitty_unknown_compression_scheme_is_refused_not_ignored() {
    let mut t = Terminal::new(20, 4);
    t.advance(&kitty_apc("f=32,a=T,t=d,s=2,v=1,o=x,i=10", &rgba_2x1()));
    let out = host_text(&mut t);
    assert!(
        out.contains("EINVAL:unsupported-compression"),
        "unknown o= must not fall through to the pixel decoder: {out:?}"
    );
    assert!(t.visible_graphics(0).is_empty());
    assert_eq!(t.graphics().store().len(), 0);
}

#[test]
fn kitty_hostile_ratio_zlib_is_refused_at_the_store_budget() {
    // Bound under test: decompress_payload inflates incrementally and refuses
    // output past ImageStoreLimits.max_decoded_bytes. A tiny store
    // makes the refusal observable without a 64 MiB fixture: 1024 zero bytes
    // compress to a handful of bytes, expand past 64, and must not land an
    // image. Pass is refusal + empty store, not merely no-panic.
    let mut t = Terminal::new(20, 4);
    *t.graphics_mut() = crate::graphics::ImageScene::new(ImageStoreLimits {
        max_decoded_bytes: 64,
        max_images: 4,
    });
    t.advance(&kitty_apc(
        "f=32,a=T,t=d,s=2,v=1,o=z,i=11",
        &zlib_zeros(1024),
    ));
    let out = host_text(&mut t);
    assert!(
        out.contains("EINVAL:compressed-payload"),
        "hostile-ratio inflate must reject at the store budget: {out:?}"
    );
    assert!(t.visible_graphics(0).is_empty());
    assert_eq!(t.graphics().store().len(), 0);
    assert_eq!(t.graphics().store().decoded_bytes(), 0);
}

#[test]
fn kitty_zlib_declared_size_mismatch_after_inflate_is_refused() {
    let mut t = Terminal::new(20, 4);
    t.advance(&kitty_apc(
        "f=32,a=T,t=d,s=3,v=1,o=z,i=12",
        &zlib(&rgba_2x1()),
    ));
    let out = host_text(&mut t);
    assert!(
        out.contains("invalid-payload"),
        "inflated length must still match s*v*bpp: {out:?}"
    );
    assert!(t.visible_graphics(0).is_empty());
    assert_eq!(t.graphics().store().len(), 0);
}

// ---------------------------------------------------------------------------
// Compression across the payload shapes that are not a single raw direct blob
// ---------------------------------------------------------------------------

/// A chunked transfer is compressed as one stream spanning every chunk, not as
/// a sequence of independently compressed chunks. Inflating per chunk would
/// find no valid header on the second one, so this pins that decompression
/// happens after reassembly.
#[test]
fn kitty_compressed_payload_survives_a_chunked_transfer() {
    let compressed = zlib(&rgba_2x1());
    let encoded = b64(&compressed);
    // Split the base64 text on a 4-character boundary, as the protocol requires
    // of every chunk but the last.
    let split = (encoded.len() / 2) / 4 * 4;
    let (head, tail) = encoded.split_at(split.max(4).min(encoded.len()));

    let mut t = Terminal::new(20, 4);
    t.advance(format!("\x1b_Gf=32,a=T,t=d,s=2,v=1,o=z,i=40,m=1;{head}\x1b\\").as_bytes());
    t.advance(format!("\x1b_Gm=0;{tail}\x1b\\").as_bytes());

    assert!(host_text(&mut t).contains("OK"));
    assert_eq!(t.visible_graphics(0).len(), 1);
    assert_eq!(
        t.graphics()
            .store()
            .get(t.visible_graphics(0)[0].image_id)
            .unwrap()
            .rgba,
        rgba_2x1()
    );
}

/// `o=z` is orthogonal to `f=`: the protocol allows compressing any format, so
/// a compressed PNG must inflate to the container and then decode normally.
#[test]
fn kitty_compressed_png_inflates_then_decodes() {
    let mut t = Terminal::new(20, 4);
    t.advance(&kitty_apc("f=100,a=T,t=d,o=z,i=41", &zlib(&png_rgba_2x1())));

    assert!(host_text(&mut t).contains("OK"));
    assert_eq!(t.visible_graphics(0).len(), 1);
    assert_eq!(
        t.graphics()
            .store()
            .get(t.visible_graphics(0)[0].image_id)
            .unwrap()
            .rgba,
        rgba_2x1()
    );
}

/// A query (`a=q`) must validate exactly what a transmission would accept. It
/// decodes on its own path, so it needs its own proof that the path
/// decompresses - and its own proof that validating stored nothing.
#[test]
fn kitty_query_validates_a_compressed_payload_without_storing_it() {
    let mut t = Terminal::new(20, 4);
    t.advance(&kitty_apc(
        "f=32,a=q,t=d,s=2,v=1,o=z,i=42",
        &zlib(&rgba_2x1()),
    ));

    let out = host_text(&mut t);
    assert!(
        out.contains("OK"),
        "compressed query must validate: {out:?}"
    );
    assert_eq!(t.graphics().store().len(), 0, "a query stores nothing");
}

/// The mirror of the case above: a query over a payload that does not inflate
/// must report the failure rather than answering OK for an image that could
/// never have been stored.
#[test]
fn kitty_query_reports_a_broken_compressed_payload() {
    let mut t = Terminal::new(20, 4);
    t.advance(&kitty_apc(
        "f=32,a=q,t=d,s=2,v=1,o=z,i=43",
        &[0x78, 0x9c, 0xff, 0xff],
    ));

    let out = host_text(&mut t);
    assert!(
        out.contains("EINVAL:compressed-payload"),
        "a query must not pass a payload a transmission would refuse: {out:?}"
    );
    assert_eq!(t.graphics().store().len(), 0);
}

// ---------------------------------------------------------------------------
// Terminal-assigned image ids for number-addressed transmissions
// ---------------------------------------------------------------------------

/// Extract `i=<id>` from a Kitty response.
fn reply_image_id(text: &str) -> u32 {
    let start = text.find("i=").expect("reply carries an image id") + 2;
    let digits: String = text[start..]
        .chars()
        .take_while(|c| c.is_ascii_digit())
        .collect();
    digits.parse().expect("image id is numeric")
}

/// The point of the id echo is that the client can stop using numbers: the
/// protocol tells clients to switch to `i=` once the terminal reports an id.
/// So the assertion that matters is not that some id appears, but that the
/// reported id addresses the very image the number addressed.
#[test]
fn kitty_number_only_transmission_reports_a_usable_image_id() {
    let mut t = Terminal::new(20, 4);
    t.advance(&kitty_apc("f=32,a=T,t=d,s=2,v=1,I=13,i=0", &rgba_2x1()));

    let out = host_text(&mut t);
    assert!(out.contains("I=13"), "number must be echoed back: {out:?}");
    let assigned = reply_image_id(&out);
    assert_ne!(assigned, 0, "zero is reserved for `no id`");

    let by_number = t
        .graphics()
        .find_by_image_number(13)
        .expect("image resolves by number");
    let by_id = t
        .graphics()
        .find_by_protocol_id(assigned)
        .expect("image resolves by the reported id");
    assert_eq!(
        by_number, by_id,
        "the reported id must address the same image the number does"
    );
}

/// F4 regression: an `a=T` transmission addressed only by number gets a
/// terminal-assigned id, and the placement it creates must carry that assigned
/// id so the client can delete it with `a=d,d=i,i=<assigned>`. Before the fix
/// the placement carried `None`, so `None != Some(assigned)` kept it forever
/// and the client could not delete what it had just drawn.
#[test]
fn kitty_number_only_placement_is_deletable_by_assigned_id() {
    let mut t = Terminal::new(20, 4);
    t.advance(&kitty_apc("f=32,a=T,s=2,v=1,I=13,i=0", &rgba_2x1()));
    let assigned = reply_image_id(&host_text(&mut t));
    assert_ne!(
        assigned, 0,
        "a number-addressed transmission is assigned an id"
    );
    assert_eq!(
        t.graphics().placements().len(),
        1,
        "a=T creates a real placement"
    );

    // Delete by the assigned id, as the protocol directs the client to do.
    t.advance(format!("\x1b_Ga=d,d=i,i={assigned}\x1b\\").as_bytes());
    assert!(
        t.graphics().placements().is_empty(),
        "the placement must be deletable by the terminal-assigned id"
    );
}

/// F4 regression: two different numbered images displayed under the same
/// placement id must produce two distinct placements. Before the fix both
/// carried `protocol_image_id = None`, so the second silently evicted the first
/// on the `(protocol_image_id, protocol_placement_id)` match.
#[test]
fn kitty_number_only_placements_do_not_collide_on_shared_placement_id() {
    let mut t = Terminal::new(20, 6);
    t.advance(&kitty_apc("f=32,a=T,s=2,v=1,I=13,i=0,p=7", &rgba_2x1()));
    let _ = host_text(&mut t);
    t.advance(b"\x1b[3;1H");
    t.advance(&kitty_apc("f=32,a=T,s=2,v=1,I=14,i=0,p=7", &rgba_2x1()));
    let _ = host_text(&mut t);
    assert_eq!(
        t.graphics().placements().len(),
        2,
        "distinct numbered images must not collide on a shared placement id"
    );
}

/// An assigned id must not silently alias an image the client already owns,
/// because the client would then find its own image replaced by one it never
/// asked the terminal to store there.
#[test]
fn kitty_assigned_ids_avoid_client_chosen_ids() {
    let mut t = Terminal::new(20, 4);
    t.advance(&kitty_apc("f=32,a=T,t=d,s=2,v=1,i=1", &rgba_2x1()));
    let _ = host_text(&mut t);
    t.advance(&kitty_apc("f=32,a=T,t=d,s=2,v=1,i=2", &rgba_2x1()));
    let _ = host_text(&mut t);

    t.advance(&kitty_apc("f=32,a=T,t=d,s=2,v=1,I=99", &rgba_2x1()));
    let assigned = reply_image_id(&host_text(&mut t));

    assert!(
        assigned != 1 && assigned != 2,
        "assigned id {assigned} collides with a client-chosen id"
    );
    // The images the client addressed by id must still be the ones it sent.
    for id in [1, 2] {
        assert!(
            t.graphics().find_by_protocol_id(id).is_some(),
            "client image i={id} must survive an assignment"
        );
    }
}

/// Numbers are explicitly not unique and a numbered transmission always creates
/// a new image, so two transmissions sharing a number must produce two distinct
/// images with two distinct ids - and the number must resolve to the newer.
#[test]
fn kitty_repeated_number_creates_a_second_image_and_resolves_newest() {
    let mut t = Terminal::new(20, 4);
    t.advance(&kitty_apc("f=32,a=T,t=d,s=2,v=1,I=5", &rgba_2x1()));
    let first = reply_image_id(&host_text(&mut t));
    t.advance(&kitty_apc(
        "f=32,a=T,t=d,s=2,v=1,I=5",
        &[1, 2, 3, 4, 5, 6, 7, 8],
    ));
    let second = reply_image_id(&host_text(&mut t));

    assert_ne!(first, second, "a repeated number must not reuse the id");
    let newest = t.graphics().find_by_image_number(5).expect("resolves");
    assert_eq!(
        t.graphics().store().get(newest).unwrap().rgba,
        vec![1, 2, 3, 4, 5, 6, 7, 8],
        "the number must resolve to the most recently transmitted image"
    );
}

#[test]
fn base64_decoder_reserve_obeys_the_decoded_limit() {
    let bytes = super::kitty::test_decode_base64(b"TQ==", 1).unwrap();
    assert_eq!(bytes, b"M");
    assert!(bytes.capacity() <= 1, "reserve must obey the decoded cap");
    assert!(super::kitty::test_decode_base64(b"TWE=", 1).is_err());
    assert!(super::kitty::test_decode_base64(b"TQ==", 0).is_err());
    assert!(super::kitty::test_decode_base64(b"", 0).unwrap().is_empty());
}

#[test]
fn base64_decoder_rejects_a_lone_trailing_sextet() {
    for payload in [b"A".as_slice(), b"TWFuA"] {
        assert!(super::kitty::test_decode_base64(payload, 16).is_err());
    }
}

#[test]
fn base64_decoder_rejects_nonzero_unused_tail_bits() {
    for payload in [b"TR".as_slice(), b"TR==", b"TWF", b"TWF="] {
        assert!(super::kitty::test_decode_base64(payload, 16).is_err());
    }
    for payload in [b"TQ".as_slice(), b"TQ=="] {
        assert_eq!(super::kitty::test_decode_base64(payload, 1).unwrap(), b"M");
    }
    for payload in [b"TWE".as_slice(), b"TWE="] {
        assert_eq!(super::kitty::test_decode_base64(payload, 2).unwrap(), b"Ma");
    }
}

#[test]
fn base64_decoder_rejects_padding_that_does_not_match_the_tail() {
    for payload in [b"=".as_slice(), b"==", b"TQ=", b"TWE==", b"TWFu="] {
        assert!(super::kitty::test_decode_base64(payload, 16).is_err());
    }
}

#[test]
fn kitty_raw_image_rejects_noncanonical_base64_tail_through_parser() {
    let mut control = Terminal::new(4, 2);
    control.advance(b"\x1b_Gf=32,a=T,t=d,s=1,v=1,i=1;/wAA/w==\x1b\\");
    assert_eq!(control.visible_graphics(0).len(), 1);
    let mut terminal = Terminal::new(4, 2);
    terminal.advance(b"\x1b_Gf=32,a=T,t=d,s=1,v=1,i=1;/wAA/x==\x1b\\");
    assert!(terminal.visible_graphics(0).is_empty());
    assert!(
        terminal
            .take_host_output()
            .windows(b"invalid-payload".len())
            .any(|s| s == b"invalid-payload")
    );
}

// Numbered images are deliberately distinct even when their number matches.
fn compatibility_numbered_pair(t: &mut Terminal) -> (u32, u32) {
    t.advance(&kitty_apc("a=T,f=32,s=2,v=1,I=7,p=10", &rgba_2x1()));
    let older = reply_image_id(&host_text(t));
    t.advance(b"\x1b[3;1H");
    t.advance(&kitty_apc(
        "a=T,f=32,s=2,v=1,I=7,p=10",
        &[1, 2, 3, 255, 4, 5, 6, 255],
    ));
    let newer = reply_image_id(&host_text(t));
    assert_ne!(older, newer);
    (older, newer)
}

#[test]
fn compatibility_number_display_uses_newest_image_and_replaces_placement() {
    let mut t = Terminal::new(20, 8);
    let (older, newer) = compatibility_numbered_pair(&mut t);
    let newest = t.graphics().find_by_protocol_id(newer).unwrap();
    let old = t.graphics().find_by_protocol_id(older).unwrap();
    t.advance(b"\x1b[5;2H\x1b_Ga=p,I=7,p=20\x1b\\");
    assert_eq!(t.take_host_output(), b"\x1b_GI=7,p=20;OK\x1b\\");
    let placements = t.graphics().placements();
    assert!(
        placements
            .iter()
            .any(|p| p.image_id == newest && p.protocol_placement_id == Some(20))
    );
    assert!(
        !placements
            .iter()
            .any(|p| p.image_id == old && p.protocol_placement_id == Some(20))
    );
    assert_eq!(
        t.graphics().store().get(newest).unwrap().rgba,
        [1, 2, 3, 255, 4, 5, 6, 255]
    );
    t.advance(b"\x1b[6;2H\x1b_Ga=p,I=7,p=20\x1b\\");
    assert_eq!(t.take_host_output(), b"\x1b_GI=7,p=20;OK\x1b\\");
    assert_eq!(
        t.graphics()
            .placements()
            .iter()
            .filter(|p| p.image_id == newest && p.protocol_placement_id == Some(20))
            .count(),
        1
    );
    assert!(
        t.visible_graphics(0)
            .iter()
            .any(|p| p.row == 5 && p.column == 1)
    );
}

#[test]
fn compatibility_number_delete_targets_newest_and_placement_id() {
    let mut t = Terminal::new(20, 8);
    let (older, newer) = compatibility_numbered_pair(&mut t);
    // Address the newer image by the id it was actually assigned.
    t.advance(format!("\x1b[5;1H\x1b_Ga=p,i={newer},p=20\x1b\\").as_bytes());
    assert_eq!(
        t.take_host_output(),
        format!("\x1b_Gi={newer},p=20;OK\x1b\\").as_bytes()
    );
    t.advance(b"\x1b_Ga=d,d=n,I=7,p=10\x1b\\");
    assert_eq!(t.take_host_output(), b"\x1b_GI=7,p=10;OK\x1b\\");
    let placements = t.graphics().placements();
    assert!(
        placements
            .iter()
            .any(|p| p.protocol_image_id == Some(older) && p.protocol_placement_id == Some(10))
    );
    assert!(
        !placements
            .iter()
            .any(|p| p.protocol_image_id == Some(newer) && p.protocol_placement_id == Some(10))
    );
    assert!(
        placements
            .iter()
            .any(|p| p.protocol_image_id == Some(newer) && p.protocol_placement_id == Some(20))
    );
    assert_eq!(t.graphics().store().len(), 2);
}

#[test]
fn compatibility_number_delete_free_falls_back_to_older_image() {
    let mut t = Terminal::new(20, 8);
    let (older, newer) = compatibility_numbered_pair(&mut t);
    t.advance(b"\x1b_Ga=d,d=N,I=7\x1b\\");
    assert_eq!(t.take_host_output(), b"\x1b_GI=7;OK\x1b\\");
    assert!(t.graphics().find_by_protocol_id(newer).is_none());
    let old = t.graphics().find_by_protocol_id(older).unwrap();
    assert_eq!(t.graphics().find_by_image_number(7), Some(old));
    assert_eq!(t.graphics().store().len(), 1);
    t.advance(b"\x1b_Ga=p,I=7,p=30\x1b\\");
    assert_eq!(t.take_host_output(), b"\x1b_GI=7,p=30;OK\x1b\\");
    assert!(
        t.graphics()
            .placements()
            .iter()
            .any(|p| p.image_id == old && p.protocol_placement_id == Some(30))
    );
}

#[test]
fn compatibility_number_missing_conflict_and_quiet_leave_images_unchanged() {
    let mut t = Terminal::new(20, 8);
    let (older, _) = compatibility_numbered_pair(&mut t);
    let before = t.graphics().placements().len();
    // A missing number fails exactly as a missing id does and places nothing.
    t.advance(b"\x1b_Ga=p,I=999\x1b\\");
    assert_eq!(t.take_host_output(), b"\x1b_GI=999;store-rejected\x1b\\");
    assert_eq!(t.graphics().placements().len(), before);
    t.advance(b"\x1b_Ga=p,i=999\x1b\\");
    assert_eq!(t.take_host_output(), b"\x1b_Gi=999;store-rejected\x1b\\");
    assert_eq!(t.graphics().placements().len(), before);
    // q=1 suppresses only success, so the failure is still reported.
    t.advance(b"\x1b_Ga=p,I=999,p=3,q=1\x1b\\");
    assert_eq!(
        t.take_host_output(),
        b"\x1b_GI=999,p=3;store-rejected\x1b\\"
    );
    assert_eq!(t.graphics().placements().len(), before);
    t.advance(format!("\x1b_Ga=p,i={older},I=7\x1b\\").as_bytes());
    assert_eq!(
        t.take_host_output(),
        format!("\x1b_Gi={older},I=7;EINVAL:id-and-number\x1b\\").as_bytes()
    );
    assert_eq!(t.graphics().placements().len(), before);
    t.advance(b"\x1b_Ga=p,I=999,q=2\x1b\\");
    assert!(t.take_host_output().is_empty());
    assert_eq!(t.graphics().placements().len(), before);
}

#[test]
fn compatibility_number_uppercase_delete_keeps_data_until_last_placement() {
    let mut t = Terminal::new(20, 8);
    let (_, newest) = compatibility_numbered_pair(&mut t);
    t.advance(format!("\x1b_Ga=p,i={newest},p=20\x1b\\").as_bytes());
    let _ = t.take_host_output();
    let bytes = t.graphics().store().decoded_bytes();
    t.advance(b"\x1b_Ga=d,d=N,I=7,p=10\x1b\\");
    assert_eq!(t.take_host_output(), b"\x1b_GI=7,p=10;OK\x1b\\");
    assert_eq!(t.graphics().store().decoded_bytes(), bytes);
    assert!(t.graphics().find_by_protocol_id(newest).is_some());
    t.advance(b"\x1b_Ga=d,d=N,I=7,p=20\x1b\\");
    assert_eq!(t.take_host_output(), b"\x1b_GI=7,p=20;OK\x1b\\");
    assert!(t.graphics().find_by_protocol_id(newest).is_none());
    assert_eq!(t.graphics().store().decoded_bytes(), bytes - 8);
}

#[test]
fn compatibility_number_delete_interrupts_pending_transmission() {
    let mut t = Terminal::new(20, 8);
    let (older, newer) = compatibility_numbered_pair(&mut t);
    let encoded = b64(&rgba_2x1());
    let (first, last) = encoded.split_at(4);
    t.advance(format!("\x1b_Ga=T,f=32,s=2,v=1,i=81,m=1;{first}\x1b\\").as_bytes());
    let _ = t.take_host_output();
    t.advance(b"\x1b_Ga=d,d=N,I=7\x1b\\");
    assert_eq!(t.take_host_output(), b"\x1b_GI=7;OK\x1b\\");
    assert!(t.graphics().find_by_protocol_id(newer).is_none());
    assert!(t.graphics().find_by_protocol_id(older).is_some());
    t.advance(format!("\x1b_Gm=0;{last}\x1b\\").as_bytes());
    assert!(t.graphics().find_by_protocol_id(81).is_none());
}

#[test]
fn compatibility_number_alt_screen_delete_and_reset() {
    let mut t = Terminal::new(20, 8);
    let (older, newer) = compatibility_numbered_pair(&mut t);
    t.advance(b"\x1b[?1049h\x1b_Ga=p,I=7,p=40\x1b\\");
    assert_eq!(t.take_host_output(), b"\x1b_GI=7,p=40;OK\x1b\\");
    assert_eq!(t.visible_graphics(0).len(), 1);
    t.advance(b"\x1b_Ga=d,d=n,I=7\x1b\\");
    assert_eq!(t.take_host_output(), b"\x1b_GI=7;OK\x1b\\");
    assert!(t.visible_graphics(0).is_empty());
    t.advance(b"\x1b[?1049l");
    assert_eq!(t.visible_graphics(0).len(), 2);
    assert!(t.graphics().find_by_protocol_id(older).is_some());
    assert!(t.graphics().find_by_protocol_id(newer).is_some());
    // RIS clears every placement but keeps stored image data, as for any
    // image; the number still resolves to the newest image afterwards.
    t.advance(b"\x1bc");
    assert!(t.graphics().placements().is_empty());
    assert!(t.visible_graphics(0).is_empty());
    assert_eq!(t.graphics().store().len(), 2);
    let newest = t.graphics().find_by_protocol_id(newer).unwrap();
    assert_eq!(t.graphics().find_by_image_number(7), Some(newest));
    t.advance(b"\x1b_Ga=p,I=7,p=41\x1b\\");
    assert_eq!(t.take_host_output(), b"\x1b_GI=7,p=41;OK\x1b\\");
    assert!(
        t.graphics()
            .placements()
            .iter()
            .all(|p| p.image_id == newest)
    );
}

#[test]
fn compatibility_number_delete_missing_or_absent_number_deletes_nothing() {
    let mut t = Terminal::new(20, 8);
    let _ = compatibility_numbered_pair(&mut t);
    let placements = t.graphics().placements().len();
    // An unknown number deletes nothing and answers OK, as `d=i` does for an
    // unknown id.
    t.advance(b"\x1b_Ga=d,d=N,I=999\x1b\\");
    assert_eq!(t.take_host_output(), b"\x1b_GI=999;OK\x1b\\");
    // Without a nonzero number there is nothing to address.
    t.advance(b"\x1b_Ga=d,d=n\x1b\\");
    assert_eq!(t.take_host_output(), b"\x1b_G;malformed-control\x1b\\");
    t.advance(b"\x1b_Ga=d,d=N,I=0\x1b\\");
    assert_eq!(t.take_host_output(), b"\x1b_GI=0;malformed-control\x1b\\");
    t.advance(b"\x1b_Ga=d,d=n,i=1,I=7\x1b\\");
    assert_eq!(
        t.take_host_output(),
        b"\x1b_Gi=1,I=7;EINVAL:id-and-number\x1b\\"
    );
    assert_eq!(t.graphics().placements().len(), placements);
    assert_eq!(t.graphics().store().len(), 2);
}

#[test]
fn compatibility_number_and_id_namespaces_are_independent() {
    let mut t = Terminal::new(20, 8);
    let (_, numbered) = compatibility_numbered_pair(&mut t);
    // An image whose explicit id equals the number is a different image.
    let explicit_id = numbered + 7;
    t.advance(&kitty_apc(
        &format!("a=t,f=32,s=2,v=1,i={explicit_id}"),
        &rgba_2x1(),
    ));
    let _ = t.take_host_output();
    t.advance(&kitty_apc("a=t,f=32,s=2,v=1,i=7", &rgba_2x1()));
    let _ = t.take_host_output();
    let by_id = t.graphics().find_by_protocol_id(7).unwrap();
    let newest = t.graphics().find_by_protocol_id(numbered).unwrap();
    assert_ne!(by_id, newest);
    t.advance(b"\x1b_Ga=p,I=7,p=50\x1b\\");
    assert_eq!(t.take_host_output(), b"\x1b_GI=7,p=50;OK\x1b\\");
    let placements = t.graphics().placements();
    assert!(
        placements
            .iter()
            .any(|p| p.image_id == newest && p.protocol_placement_id == Some(50))
    );
    assert!(!placements.iter().any(|p| p.image_id == by_id));
    // Deleting number 7 never touches the image whose id is 7.
    t.advance(b"\x1b_Ga=d,d=N,I=7\x1b\\");
    assert_eq!(t.take_host_output(), b"\x1b_GI=7;OK\x1b\\");
    assert!(t.graphics().find_by_protocol_id(7).is_some());
    assert!(t.graphics().find_by_protocol_id(numbered).is_none());
}

#[test]
fn compatibility_number_delete_removes_virtual_placement_of_newest_only() {
    let mut t = Terminal::new(20, 8);
    let (older, newer) = compatibility_numbered_pair(&mut t);
    for id in [older, newer] {
        t.advance(format!("\x1b_Ga=p,U=1,i={id},c=1,r=1,q=1\x1b\\").as_bytes());
    }
    let _ = t.take_host_output();
    let newest = t.graphics().find_by_protocol_id(newer).unwrap();
    let old = t.graphics().find_by_protocol_id(older).unwrap();
    assert_eq!(t.graphics().virtual_placements().len(), 2);
    t.advance(b"\x1b_Ga=d,d=n,I=7\x1b\\");
    assert_eq!(t.take_host_output(), b"\x1b_GI=7;OK\x1b\\");
    let virtuals = t.graphics().virtual_placements();
    assert_eq!(virtuals.len(), 1);
    assert_eq!(virtuals[0].image_id, old);
    assert!(t.graphics().store().get(newest).is_some());
}

#[test]
fn compatibility_zero_id_display_uses_number() {
    let mut t = Terminal::new(20, 8);
    let (_, newest) = compatibility_numbered_pair(&mut t);
    let target = t.graphics().find_by_protocol_id(newest).unwrap();
    t.advance(b"\x1b_Ga=p,i=0,I=7,p=91\x1b\\");
    assert_eq!(t.take_host_output(), b"\x1b_Gi=0,I=7,p=91;OK\x1b\\");
    assert!(
        t.graphics()
            .placements()
            .iter()
            .any(|p| p.image_id == target && p.protocol_placement_id == Some(91))
    );
}

#[test]
fn compatibility_zero_id_delete_is_absent() {
    for spec in ['i', 'I'] {
        let mut t = Terminal::new(20, 8);
        let _ = compatibility_numbered_pair(&mut t);
        let count = t.graphics().placements().len();
        t.advance(format!("\x1b_Ga=d,d={spec},i=0\x1b\\").as_bytes());
        assert_eq!(t.take_host_output(), b"\x1b_Gi=0;malformed-control\x1b\\");
        assert_eq!(t.graphics().placements().len(), count);
    }
}
