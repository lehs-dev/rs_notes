// SPDX-License-Identifier: GPL-3.0-or-later
//! Read one bounded mapping via parser events, not an alias-expanding loader.
use super::{MAX_METADATA_BYTES, invalid};
use crate::error::CoreError;
use std::collections::BTreeMap;
use yaml_rust2::{
    Yaml,
    parser::{Event, Parser},
    scanner::TScalarStyle,
};

const MAX_DEPTH: usize = 32;
const MAX_EVENTS: usize = 32_768;

#[derive(Clone, PartialEq, Eq)]
pub(super) enum Value {
    String(String),
    Integer(i64),
    Boolean(bool),
    Null,
    Sequence(Vec<Value>),
    Mapping(BTreeMap<String, Value>),
}

pub(super) type Mapping = BTreeMap<String, Value>;

struct Reader<'a> {
    parser: Parser<std::str::Chars<'a>>,
    count: usize,
}

impl Reader<'_> {
    fn next(&mut self) -> Result<Event, CoreError> {
        self.count += 1;
        if self.count > MAX_EVENTS {
            return Err(invalid());
        }
        let (event, _) = self.parser.next_token().map_err(|_| invalid())?;
        Ok(event)
    }

    fn value(&mut self, event: Event, depth: usize) -> Result<Value, CoreError> {
        if depth > MAX_DEPTH {
            return Err(invalid());
        }
        match event {
            Event::Scalar(raw, style, 0, None) => scalar(raw, style),
            Event::SequenceStart(0, None) => {
                let mut values = Vec::new();
                loop {
                    let event = self.next()?;
                    if event == Event::SequenceEnd {
                        return Ok(Value::Sequence(values));
                    }
                    values.push(self.value(event, depth + 1)?);
                }
            }
            Event::MappingStart(0, None) => {
                let mut map = Mapping::new();
                loop {
                    let key = self.next()?;
                    if key == Event::MappingEnd {
                        return Ok(Value::Mapping(map));
                    }
                    let Event::Scalar(raw, style, 0, None) = key else {
                        return Err(invalid());
                    };
                    let Value::String(key) = scalar(raw, style)? else {
                        return Err(invalid());
                    };
                    if key == "<<" || map.contains_key(&key) {
                        return Err(invalid());
                    }
                    let event = self.next()?;
                    map.insert(key, self.value(event, depth + 1)?);
                }
            }
            // Alias, explicit tag, anchor, non-string key, unexpected event:
            // all fail before any persisted value can be rewritten.
            _ => Err(invalid()),
        }
    }
}

fn scalar(raw: String, style: TScalarStyle) -> Result<Value, CoreError> {
    if raw.contains('\0') {
        return Err(invalid());
    }
    if style != TScalarStyle::Plain {
        return Ok(Value::String(raw));
    }
    if raw.is_empty() {
        return Ok(Value::Null);
    }
    match Yaml::from_str(&raw) {
        Yaml::String(value) => {
            // Refuse integer-looking overflow instead of changing its type.
            let digits = raw.trim_start_matches(['+', '-']);
            if (!digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()))
                || digits.starts_with("0x")
                || digits.starts_with("0o")
            {
                Err(invalid())
            } else {
                Ok(Value::String(value))
            }
        }
        Yaml::Integer(value) => Ok(Value::Integer(value)),
        Yaml::Boolean(value) => Ok(Value::Boolean(value)),
        Yaml::Null => Ok(Value::Null),
        _ => Err(invalid()),
    }
}

pub(super) fn parse(text: &str) -> Result<Mapping, CoreError> {
    if text.len() > MAX_METADATA_BYTES {
        return Err(invalid());
    }
    let mut reader = Reader {
        parser: Parser::new(text.chars()),
        count: 0,
    };
    if reader.next()? != Event::StreamStart || reader.next()? != Event::DocumentStart {
        return Err(invalid());
    }
    let event = reader.next()?;
    let Value::Mapping(map) = reader.value(event, 0)? else {
        return Err(invalid());
    };
    if reader.next()? != Event::DocumentEnd || reader.next()? != Event::StreamEnd {
        return Err(invalid());
    }
    Ok(map)
}

fn quote(text: &str, out: &mut String) {
    use std::fmt::Write as _;
    out.push('"');
    for ch in text.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            ch if ch.is_control()
                || matches!(ch, '\u{85}' | '\u{2028}' | '\u{2029}' | '\u{feff}') =>
            {
                // String formatting cannot fail.
                let _ = write!(out, "\\u{:04X}", u32::from(ch));
            }
            ch => out.push(ch),
        }
    }
    out.push('"');
}

fn emit(value: &Value, out: &mut String) {
    match value {
        Value::String(value) => quote(value, out),
        Value::Integer(value) => out.push_str(&value.to_string()),
        Value::Boolean(value) => out.push_str(if *value { "true" } else { "false" }),
        Value::Null => out.push_str("null"),
        Value::Sequence(values) => {
            out.push('[');
            for (index, value) in values.iter().enumerate() {
                if index > 0 {
                    out.push_str(", ");
                }
                emit(value, out);
            }
            out.push(']');
        }
        Value::Mapping(values) => {
            out.push('{');
            for (index, (key, value)) in values.iter().enumerate() {
                if index > 0 {
                    out.push_str(", ");
                }
                quote(key, out);
                out.push_str(": ");
                emit(value, out);
            }
            out.push('}');
        }
    }
}

pub(super) fn encode(map: &Mapping) -> Result<String, CoreError> {
    let mut text = String::new();
    for (key, value) in map {
        quote(key, &mut text);
        text.push_str(": ");
        emit(value, &mut text);
        text.push('\n');
    }
    // Fail closed if normalized representation cannot preserve the entire
    // typed tree, including unknown metadata.
    if parse(&text)? != *map {
        return Err(invalid());
    }
    Ok(text)
}

pub(super) fn string(map: &Mapping, key: &str) -> Result<String, CoreError> {
    match map.get(key) {
        Some(Value::String(value)) => Ok(value.clone()),
        _ => Err(invalid()),
    }
}

pub(super) fn integer(map: &Mapping, key: &str) -> Option<i64> {
    match map.get(key) {
        Some(Value::Integer(value)) => Some(*value),
        _ => None,
    }
}
