// SPDX-License-Identifier: GPL-3.0-or-later
//! Strict TOML v1 manifest parsing and round-trip preservation. Unknown
//! values are retained; unsupported schemas are never rewritten.
use super::{MAX_METADATA_BYTES, invalid, schema, utf8};
use crate::domain::{FolderId, FolderName, LibraryId, NoteId, Timestamp};
use crate::error::{CoreError, ErrorCode};
use crate::storage::failure;
use toml::{Table, Value};

pub(super) fn table(bytes: &[u8]) -> Result<Table, CoreError> {
    if bytes.len() > MAX_METADATA_BYTES {
        return Err(invalid());
    }
    let text = utf8(bytes)?;
    let table = text
        .strip_prefix('\u{feff}')
        .unwrap_or(text)
        .parse::<Table>()
        .map_err(|_| invalid())?;
    schema(table.get("schema_version").and_then(Value::as_integer))?;
    Ok(table)
}

pub(super) fn encode(table: &Table) -> Result<Vec<u8>, CoreError> {
    let text = toml::to_string(table).map_err(|_| invalid())?;
    let bytes = text.into_bytes();
    if self::table(&bytes)? != *table {
        return Err(invalid());
    }
    Ok(bytes)
}

pub(super) fn string<'a>(table: &'a Table, key: &str) -> Result<&'a str, CoreError> {
    table
        .get(key)
        .and_then(Value::as_str)
        .filter(|value| !value.contains('\0'))
        .ok_or_else(invalid)
}

fn base() -> Table {
    Table::from_iter([("schema_version".into(), Value::Integer(1))])
}

pub(crate) struct LibraryManifest {
    pub(crate) id: LibraryId,
    pub(crate) default_folder_id: FolderId,
    values: Table,
}

impl LibraryManifest {
    pub(crate) fn parse(bytes: &[u8]) -> Result<Self, CoreError> {
        let values = table(bytes)?;
        let id = string(&values, "id")?.parse().map_err(|_| invalid())?;
        let default_folder_id = string(&values, "default_folder_id")?
            .parse()
            .map_err(|_| invalid())?;
        Ok(Self {
            id,
            default_folder_id,
            values,
        })
    }

    pub(crate) fn create(id: LibraryId, default_folder_id: FolderId) -> Result<Self, CoreError> {
        let mut values = base();
        values.insert("id".into(), Value::String(id.to_string()));
        values.insert(
            "default_folder_id".into(),
            Value::String(default_folder_id.to_string()),
        );
        Self::parse(&encode(&values)?)
    }

    pub(crate) fn bytes(&self) -> Result<Vec<u8>, CoreError> {
        encode(&self.values)
    }
}

pub(crate) struct FolderManifest {
    pub(crate) id: FolderId,
    pub(crate) name: FolderName,
    pub(crate) created_at: Timestamp,
    values: Table,
}

impl FolderManifest {
    pub(crate) fn parse(bytes: &[u8], expected: FolderId) -> Result<Self, CoreError> {
        let values = table(bytes)?;
        let id = string(&values, "id")?
            .parse::<FolderId>()
            .map_err(|_| invalid())?;
        if id != expected {
            return Err(failure(ErrorCode::WrongLocation));
        }
        let raw_name = string(&values, "name")?;
        let name = FolderName::new(raw_name)?;
        let created_at = string(&values, "created_at")?
            .parse()
            .map_err(|_| invalid())?;
        Ok(Self {
            id,
            name,
            created_at,
            values,
        })
    }

    pub(crate) fn create(
        id: FolderId,
        name: FolderName,
        created_at: Timestamp,
    ) -> Result<Self, CoreError> {
        let mut values = base();
        values.insert("id".into(), Value::String(id.to_string()));
        values.insert("name".into(), Value::String(name.display().to_owned()));
        values.insert("created_at".into(), Value::String(created_at.to_rfc3339()));
        Self::parse(&encode(&values)?, id)
    }

    pub(crate) fn renamed(&self, name: FolderName) -> Result<Self, CoreError> {
        let mut values = self.values.clone();
        values.insert("name".into(), Value::String(name.display().to_owned()));
        Self::parse(&encode(&values)?, self.id)
    }

    pub(crate) fn bytes(&self) -> Result<Vec<u8>, CoreError> {
        encode(&self.values)
    }
}

pub(crate) struct TrashManifest {
    pub(crate) note_id: NoteId,
    pub(crate) original_folder_id: FolderId,
    pub(crate) deleted_at: Timestamp,
    pub(crate) original_relative_path: String,
    values: Table,
}

fn validate_relative(path: &str) -> Result<(), CoreError> {
    if path.is_empty()
        || path.split('/').any(|component| {
            component.is_empty() || matches!(component, "." | "..") || component.contains('\0')
        })
    {
        return Err(failure(ErrorCode::InvalidPath));
    }
    Ok(())
}

impl TrashManifest {
    pub(crate) fn parse(bytes: &[u8], expected: NoteId) -> Result<Self, CoreError> {
        let values = table(bytes)?;
        let note_id = string(&values, "note_id")?
            .parse::<NoteId>()
            .map_err(|_| invalid())?;
        if note_id != expected {
            return Err(failure(ErrorCode::WrongLocation));
        }
        let original_folder_id = string(&values, "original_folder_id")?
            .parse()
            .map_err(|_| invalid())?;
        let deleted_at = string(&values, "deleted_at")?
            .parse()
            .map_err(|_| invalid())?;
        let original_relative_path = string(&values, "original_relative_path")?.to_owned();
        validate_relative(&original_relative_path)?;
        Ok(Self {
            note_id,
            original_folder_id,
            deleted_at,
            original_relative_path,
            values,
        })
    }

    pub(crate) fn create(
        note_id: NoteId,
        folder: FolderId,
        deleted_at: Timestamp,
        path: &str,
    ) -> Result<Self, CoreError> {
        validate_relative(path)?;
        let mut values = base();
        values.insert("note_id".into(), Value::String(note_id.to_string()));
        values.insert(
            "original_folder_id".into(),
            Value::String(folder.to_string()),
        );
        values.insert("deleted_at".into(), Value::String(deleted_at.to_rfc3339()));
        values.insert("original_relative_path".into(), Value::String(path.into()));
        Self::parse(&encode(&values)?, note_id)
    }

    pub(crate) fn bytes(&self) -> Result<Vec<u8>, CoreError> {
        encode(&self.values)
    }
}
