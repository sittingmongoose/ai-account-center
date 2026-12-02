//! Retained byte parity with the retired JavaScript name-section stripper.

use aac_xtask::ui::strip_names;

#[test]
fn strips_only_the_name_section() {
    // Recorded with stripNameSection from 65843fa6b. The name section has a
    // multi-byte LEB128 length and follows target_features and a standard section.
    let input = include_bytes!("fixtures/wasm-strip/input.wasm");
    let expected = include_bytes!("fixtures/wasm-strip/expected.wasm");
    assert_eq!(strip_names(input).expect("valid module"), expected);
    assert_eq!(strip_names(expected).expect("stripped module"), expected);
}

#[test]
fn rejects_invalid_or_truncated_modules() {
    assert!(strip_names(b"").is_err());
    assert!(strip_names(b"\0asm\x01\0\0\0\x01\x7f").is_err());
    assert!(strip_names(b"\0asm\x01\0\0\0\0\x02\x04n").is_err());
}
