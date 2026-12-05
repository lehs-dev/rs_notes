// SPDX-License-Identifier: GPL-3.0-or-later
//! Codec fixtures use only synthetic bodies/metadata.
use super::{manifests::*, note::NoteDocument, yaml};
use crate::{
    domain::{FolderId, FolderName, LibraryId, NoteId, Revision, Timestamp},
    error::ErrorCode,
};

const ID: &str = "3a0ac7e0-1a82-4ac0-926a-3f11e8203bbc";
const FOLDER: &str = "f693395a-fd2a-4a36-9a8d-fd8d39c33320";
const LIBRARY: &str = "751b5471-13df-4c96-bd19-8b1287facdb5";

fn id() -> NoteId {
    ID.parse().unwrap()
}
fn timestamp() -> Timestamp {
    "2026-12-05T00:00:00.000Z".parse().unwrap()
}
fn fixture(extra: &str, body: &str) -> String {
    format!(
        "---\nschema_version: 1\nid: \"{ID}\"\ncreated_at: \"2026-12-05T00:00:00.000Z\"\nupdated_at: \"2026-12-05T00:00:00.000Z\"\npinned: false\ntags: [\"one\"]\n{extra}---\n{body}"
    )
}

#[test]
fn note_exact_bom_crlf_and_unknown_metadata_survive() {
    let header = fixture(
        "future: {nested: [true, null, -42, \"true\", \"Tiếng Việt\"]}\n",
        "",
    )
    .replace('\n', "\r\n");
    let body = "\r\n# Tiếng Việt 😀\r\n\r\n---\n  tail  \r\n";
    let raw = format!("\u{feff}{header}{body}");
    let parsed = NoteDocument::parse(raw.as_bytes(), id()).unwrap();
    assert_eq!(parsed.body, body);
    assert_eq!(parsed.original(), raw.as_bytes());
    assert_eq!(parsed.revision, Revision::of_bytes(raw.as_bytes()));
    let changed = parsed.with_pinned(true).unwrap();
    assert_eq!(changed.body.as_bytes(), body.as_bytes());
    assert_eq!(changed.updated_at, parsed.updated_at);
    assert!(changed.pinned);
    assert_eq!(changed.tags, vec!["one"]);
    let old_extra =
        yaml::parse("future: {nested: [true, null, -42, \"true\", \"Tiếng Việt\"]}").unwrap();
    let out = std::str::from_utf8(changed.original()).unwrap();
    let meta = out
        .strip_prefix("---\n")
        .unwrap()
        .split_once("\n---\n")
        .unwrap()
        .0;
    assert!(yaml::parse(meta).unwrap().get("future") == old_extra.get("future"));
    assert_eq!(
        parsed.with_body(body, timestamp()).unwrap().original(),
        raw.as_bytes()
    );
}

#[test]
fn note_body_edit_is_independent_and_clock_regression_safe() {
    let parsed = NoteDocument::create(id(), timestamp(), "").unwrap();
    let earlier = "2026-12-04T00:00:00Z".parse().unwrap();
    let changed = parsed.with_body("\nnew\r\n", earlier).unwrap();
    assert_eq!(changed.created_at, parsed.created_at);
    assert_eq!(changed.updated_at, parsed.updated_at);
    assert_eq!(changed.body, "\nnew\r\n");
    assert_ne!(changed.revision, parsed.revision);
}

#[test]
fn malformed_metadata_cannot_be_normalized_into_managed_note() {
    for extra in [
        "pinned: true\n",
        "unknown: &a value\n",
        "unknown: *a\n",
        "unknown: !custom value\n",
        "unknown: {a: 1, a: 2}\n",
        "unknown: {<<: value}\n",
        "unknown: 3.5\n",
        "unknown: 999999999999999999999999999\n",
        "unknown: \"\\0\"\n",
        "unknown: {42: value}\n",
    ] {
        let raw = fixture(extra, "untouched");
        assert!(
            NoteDocument::parse(raw.as_bytes(), id()).is_err(),
            "{extra}"
        );
    }
    let deep = format!("unknown: {}0{}\n", "[".repeat(34), "]".repeat(34));
    assert!(NoteDocument::parse(fixture(&deep, "").as_bytes(), id()).is_err());
    let future = fixture("", "").replace("schema_version: 1", "schema_version: 2");
    assert!(
        matches!(NoteDocument::parse(future.as_bytes(), id()), Err(error) if error.code == ErrorCode::UnsupportedSchema)
    );
    assert!(
        matches!(NoteDocument::parse(b"# external", id()), Err(error) if error.code == ErrorCode::InvalidFormat)
    );
    assert!(NoteDocument::parse(b"---\n\xff\n---\n", id()).is_err());
    assert!(NoteDocument::parse(fixture("", "bad\0body").as_bytes(), id()).is_err());
    assert!(NoteDocument::parse(fixture("", "").as_bytes(), NoteId::generate().unwrap()).is_err());
}

#[test]
fn library_folder_and_trash_manifests_validate_identity_and_schema() {
    let library: LibraryId = LIBRARY.parse().unwrap();
    let folder: FolderId = FOLDER.parse().unwrap();
    let manifest = LibraryManifest::create(library, folder).unwrap();
    let parsed = LibraryManifest::parse(&manifest.bytes().unwrap()).unwrap();
    assert_eq!(parsed.id, library);
    assert_eq!(parsed.default_folder_id, folder);
    let original =
        FolderManifest::create(folder, FolderName::new("Notes").unwrap(), timestamp()).unwrap();
    let changed = original
        .renamed(FolderName::new("Tiếng Việt").unwrap())
        .unwrap();
    assert_eq!(changed.name.display(), "Tiếng Việt");
    assert_eq!(changed.created_at, original.created_at);
    assert!(
        FolderManifest::parse(&changed.bytes().unwrap(), FolderId::generate().unwrap()).is_err()
    );
    let trash = TrashManifest::create(
        id(),
        folder,
        timestamp(),
        &format!("folders/{folder}/{ID}.md"),
    )
    .unwrap();
    let parsed = TrashManifest::parse(&trash.bytes().unwrap(), id()).unwrap();
    assert_eq!(parsed.note_id, id());
    assert_eq!(parsed.original_folder_id, folder);
    assert_eq!(parsed.deleted_at, timestamp());
    assert_eq!(
        parsed.original_relative_path,
        format!("folders/{folder}/{ID}.md")
    );
    assert!(TrashManifest::create(id(), folder, timestamp(), "../external").is_err());
    assert!(LibraryManifest::parse(b"schema_version=2").is_err());
    assert!(LibraryManifest::parse(b"schema_version=1\nschema_version=1").is_err());
}

#[test]
fn yaml_string_escapes_preserve_types_and_exact_scalar_values() {
    let map = yaml::parse("a: [\"true\", true, null, -1, \"line\\r\\nnext\", \"\\u2028\"]\nb: {nested: \"quote\\\" slash\\\\\"}\n").unwrap();
    assert!(yaml::parse(&yaml::encode(&map).unwrap()).unwrap() == map);
}
