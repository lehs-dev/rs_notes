// SPDX-License-Identifier: GPL-3.0-or-later
//! CORE-002 pure-domain fixtures.
use notes_core::api::*;
use notes_core::editor::ByteRange;

#[test]
fn distinct_ids_canonicalize_and_order_by_bytes() {
    let a: NoteId = "A0000000-0000-4000-8000-000000000000".parse().unwrap();
    let b: NoteId = "b0000000-0000-4000-8000-000000000000".parse().unwrap();
    assert!(a < b);
    assert_eq!(a.to_string(), "a0000000-0000-4000-8000-000000000000");
    assert!("invalid".parse::<FolderId>().is_err());
    assert!(
        "00000000-0000-0000-0000-000000000000"
            .parse::<NoteId>()
            .is_err()
    );
    let generated = RecoveryId::generate().unwrap();
    assert_eq!(generated.as_bytes()[6] >> 4, 4);
    assert_eq!(generated.as_bytes()[8] >> 6, 2);
}

#[test]
fn exact_bytes_sha256_known_vector() {
    assert_eq!(
        Revision::of_bytes(b"abc").as_bytes(),
        &[
            0xba, 0x78, 0x16, 0xbf, 0x8f, 0x01, 0xcf, 0xea, 0x41, 0x41, 0x40, 0xde, 0x5d, 0xae,
            0x22, 0x23, 0xb0, 0x03, 0x61, 0xa3, 0x96, 0x17, 0x7a, 0x9c, 0xb4, 0x10, 0xff, 0x61,
            0xf2, 0x00, 0x15, 0xad,
        ]
    );
    assert_ne!(Revision::of_bytes(b"x\n"), Revision::of_bytes(b"x\r\n"));
}

#[test]
fn counters_never_wrap() {
    assert_eq!(DraftGeneration::new(9).checked_next().unwrap().get(), 10);
    assert_eq!(
        DraftGeneration::new(u64::MAX).checked_next(),
        Err(ValidationError::CounterExhausted)
    );
    assert!(LibraryEpoch::new(u64::MAX).checked_next().is_err());
    assert!(RequestId::new(u64::MAX).checked_next().is_err());
    assert!(CatalogGeneration::new(u64::MAX).checked_next().is_err());
    assert!(QueryGeneration::new(u64::MAX).checked_next().is_err());
    assert!(ProjectionGeneration::new(u64::MAX).checked_next().is_err());
}

#[test]
fn names_normalize_and_casefold_without_accent_folding() {
    let a = FolderName::new("  Tie\u{302}\u{301}ng Việt  ").unwrap();
    let b = FolderName::new("TIẾNG VIỆT").unwrap();
    assert_eq!(a.display(), "Tiếng Việt");
    assert_eq!(a.collision_key(), b.collision_key());
    assert_ne!(
        b.collision_key(),
        FolderName::new("Tieng Viet").unwrap().collision_key()
    );
    assert_eq!(
        FolderName::new("Straße").unwrap().collision_key(),
        FolderName::new("STRASSE").unwrap().collision_key()
    );
    for bad in [
        "", "  ", ".", "..", "a/b", "a\\b", "a\0b", "\tname", "name\n",
    ] {
        assert!(FolderName::new(bad).is_err());
    }
    assert!(FolderName::new(&"é".repeat(128)).is_err());
    assert!(FolderName::new(&"x".repeat(255)).is_ok());
}

#[test]
fn utc_offset_parsing_and_millisecond_format() {
    let t: Timestamp = "2026-01-01T07:00:00.123+07:00".parse().unwrap();
    assert_eq!(t.to_rfc3339(), "2026-01-01T00:00:00.123Z");
    assert!("not a timestamp".parse::<Timestamp>().is_err());
    assert!("2026-02-30T00:00:00Z".parse::<Timestamp>().is_err());
    assert_eq!(
        "1969-12-31T23:59:59.999Z"
            .parse::<Timestamp>()
            .unwrap()
            .to_rfc3339(),
        "1969-12-31T23:59:59.999Z"
    );
    assert_eq!(
        "2026-01-01T00:01:00+07:00"
            .parse::<Timestamp>()
            .unwrap()
            .to_rfc3339(),
        "2025-12-31T17:01:00.000Z"
    );
}

#[test]
fn body_and_range_validation_preserve_source() {
    let body = "Tiếng Việt\r\n😀";
    assert!(validate_body(body).is_ok());
    assert!(validate_body("").is_ok());
    assert!(validate_body("x\0").is_err());
    assert!(
        ByteRange {
            start: 0,
            end: body.len()
        }
        .is_valid_for(body)
    );
    assert!(
        !ByteRange {
            start: 0,
            end: body.len() - 1
        }
        .is_valid_for(body)
    );
    assert!(!ByteRange { start: 3, end: 2 }.is_valid_for(body));
}

#[test]
fn typed_errors_preserve_effect_and_never_log_raw_io_text() {
    let e = CoreError::from_io(&std::io::Error::other("secret note text"), Effect::Unknown);
    assert_eq!(e.code, ErrorCode::OutcomeUncertain);
    assert_eq!(e.effect, Effect::Unknown);
    assert!(!format!("{e:?} {e}").contains("secret note text"));
    let e = CoreError::unavailable(Capability::SaveBody);
    assert_eq!(e.code, ErrorCode::CapabilityUnavailable);
    assert_eq!(e.effect, Effect::NoChange);
    assert_eq!(e.context.capability, Some(Capability::SaveBody));
    assert_eq!(e.recovery, RecoveryHint::None);
    assert_eq!(CapabilitySet::default().iter().count(), 0);
}
