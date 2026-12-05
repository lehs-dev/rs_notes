// SPDX-License-Identifier: GPL-3.0-or-later
//! Managed Markdown v1. No-op reads retain original bytes; metadata rewrites
//! normalize YAML only and retain all unknown values. Filename is authority
//! for expected identity, not permission to adopt an arbitrary external file.

use super::{MAX_METADATA_BYTES, invalid, schema, utf8, yaml};
use crate::domain::{NoteId, Revision, Timestamp, validate_body};
use crate::error::{CoreError, ErrorCode};
use crate::storage::failure;
use yaml::{Mapping, Value};

pub(crate) struct NoteDocument {
    original: Vec<u8>,
    metadata: Mapping,
    pub(crate) id: NoteId,
    pub(crate) created_at: Timestamp,
    pub(crate) updated_at: Timestamp,
    pub(crate) pinned: bool,
    pub(crate) tags: Vec<String>,
    pub(crate) body: String,
    pub(crate) revision: Revision,
}

fn delimiter(line: &str) -> bool {
    line.strip_suffix('\n')
        .and_then(|line| Some(line.strip_suffix('\r').unwrap_or(line)))
        == Some("---")
}

fn split(text: &str) -> Result<(&str, &str), CoreError> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut lines = text.split_inclusive('\n');
    let first = lines.next().ok_or_else(invalid)?;
    if !delimiter(first) {
        return Err(failure(ErrorCode::InvalidFormat));
    }
    let mut offset = first.len();
    for line in lines {
        if offset - first.len() > MAX_METADATA_BYTES {
            return Err(invalid());
        }
        if delimiter(line) {
            return Ok((&text[first.len()..offset], &text[offset + line.len()..]));
        }
        offset += line.len();
    }
    Err(invalid())
}

impl NoteDocument {
    pub(crate) fn parse(bytes: &[u8], expected: NoteId) -> Result<Self, CoreError> {
        let (metadata, body) = split(utf8(bytes)?)?;
        let metadata = yaml::parse(metadata)?;
        schema(yaml::integer(&metadata, "schema_version"))?;
        let id = yaml::string(&metadata, "id")?
            .parse::<NoteId>()
            .map_err(|_| invalid())?;
        if id != expected {
            return Err(failure(ErrorCode::WrongLocation));
        }
        let created_at = yaml::string(&metadata, "created_at")?
            .parse::<Timestamp>()
            .map_err(|_| invalid())?;
        let updated_at = yaml::string(&metadata, "updated_at")?
            .parse::<Timestamp>()
            .map_err(|_| invalid())?;
        let pinned = match metadata.get("pinned") {
            Some(Value::Boolean(value)) => *value,
            _ => return Err(invalid()),
        };
        let Some(Value::Sequence(values)) = metadata.get("tags") else {
            return Err(invalid());
        };
        let tags = values
            .iter()
            .map(|value| {
                if let Value::String(value) = value {
                    if !value.is_empty() && !value.chars().any(char::is_control) {
                        return Ok(value.clone());
                    }
                }
                Err(invalid())
            })
            .collect::<Result<Vec<_>, _>>()?;
        validate_body(body)?;
        Ok(Self {
            original: bytes.to_vec(),
            metadata,
            id,
            created_at,
            updated_at,
            pinned,
            tags,
            body: body.to_owned(),
            revision: Revision::of_bytes(bytes),
        })
    }

    pub(crate) fn original(&self) -> &[u8] {
        &self.original
    }

    pub(crate) fn create(id: NoteId, timestamp: Timestamp, body: &str) -> Result<Self, CoreError> {
        validate_body(body)?;
        let metadata = Mapping::from([
            ("schema_version".into(), Value::Integer(1)),
            ("id".into(), Value::String(id.to_string())),
            ("created_at".into(), Value::String(timestamp.to_rfc3339())),
            ("updated_at".into(), Value::String(timestamp.to_rfc3339())),
            ("pinned".into(), Value::Boolean(false)),
            ("tags".into(), Value::Sequence(Vec::new())),
        ]);
        Self::rewrite(metadata, id, body)
    }

    fn rewrite(metadata: Mapping, id: NoteId, body: &str) -> Result<Self, CoreError> {
        let header = yaml::encode(&metadata)?;
        let bytes = format!("---\n{header}---\n{body}").into_bytes();
        let parsed = Self::parse(&bytes, id)?;
        if parsed.metadata != metadata || parsed.body != body {
            return Err(invalid());
        }
        Ok(parsed)
    }

    /// Timestamp changes only for committed body changes. Metadata no-op
    /// and body no-op retain the complete original byte sequence.
    pub(crate) fn with_body(&self, body: &str, now: Timestamp) -> Result<Self, CoreError> {
        validate_body(body)?;
        if body == self.body {
            return Self::parse(&self.original, self.id);
        }
        let mut metadata = self.metadata.clone();
        metadata.insert(
            "updated_at".into(),
            Value::String(now.nondecreasing(self.updated_at).to_rfc3339()),
        );
        Self::rewrite(metadata, self.id, body)
    }

    pub(crate) fn with_pinned(&self, pinned: bool) -> Result<Self, CoreError> {
        if pinned == self.pinned {
            return Self::parse(&self.original, self.id);
        }
        let mut metadata = self.metadata.clone();
        metadata.insert("pinned".into(), Value::Boolean(pinned));
        Self::rewrite(metadata, self.id, &self.body)
    }
}
