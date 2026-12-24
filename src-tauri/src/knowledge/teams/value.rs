//! What Chromium keeps in an IndexedDB: the keys that name databases and object stores, and the
//! values, JavaScript values as V8 writes them down (ValueSerializer, versions 13 to 16 look the
//! same for what Teams stores).

use super::store::{little, unpack, Cursor};

/// Deeper than anything Teams keeps; a damaged value must not overflow the stack.
const MAX_DEPTH: usize = 60;

/// What a record's key says it is.
#[derive(Debug, PartialEq)]
pub(super) enum Key {
    /// A database's name; the value is its id.
    Database(String),
    /// The value is the name of object store `store` of `database`.
    StoreName { database: u64, store: u64 },
    /// A record of an object store.
    Record { database: u64, store: u64 },
}

pub(super) fn key(bytes: &[u8]) -> Option<Key> {
    let mut at = Cursor::new(bytes);
    let sizes = usize::from(at.byte()?);
    let database = little(at.take((sizes >> 5) + 1)?) as u64;
    let store = little(at.take(((sizes >> 2) & 7) + 1)?) as u64;
    let index = little(at.take((sizes & 3) + 1)?) as u64;
    match (database, store, index) {
        (0, 0, 0) if at.byte()? == 201 => {
            let origin = at.size()?;
            at.take(origin.checked_mul(2)?)?;
            let name = at.size()?;
            Some(Key::Database(utf16_be(at.take(name.checked_mul(2)?)?)))
        }
        (1.., 0, 0) if at.byte()? == 50 => {
            let store = at.varint()?;
            (at.byte()? == 0).then_some(Key::StoreName { database, store })
        }
        (1.., 1.., 1) => Some(Key::Record { database, store }),
        _ => None,
    }
}

pub(super) fn utf16_be(bytes: &[u8]) -> String {
    let units = bytes.as_chunks::<2>().0.iter().map(|pair| u16::from_be_bytes(*pair));
    char::decode_utf16(units).map(|c| c.unwrap_or('\u{fffd}')).collect()
}

#[derive(Debug, Clone, PartialEq)]
pub(super) enum Js {
    Nothing,
    Bool(bool),
    Number(f64),
    Text(String),
    List(Vec<Js>),
    /// An object or a Map, in its own order.
    Object(Vec<(String, Js)>),
}

impl Js {
    pub fn get(&self, name: &str) -> &Js {
        match self {
            Js::Object(fields) => fields.iter().find(|(key, _)| key == name).map_or(&Js::Nothing, |(_, value)| value),
            _ => &Js::Nothing,
        }
    }

    pub fn text(&self) -> &str {
        match self {
            Js::Text(text) => text,
            _ => "",
        }
    }

    /// A number, or a text that is one (Teams has times as either).
    pub fn number(&self) -> Option<f64> {
        match self {
            Js::Number(number) => Some(*number),
            Js::Text(text) => text.parse().ok(),
            _ => None,
        }
    }

    pub fn values(&self) -> impl Iterator<Item = &Js> {
        let (fields, items) = match self {
            Js::Object(fields) => (&fields[..], &[][..]),
            Js::List(items) => (&[][..], &items[..]),
            _ => (&[][..], &[][..]),
        };
        fields.iter().map(|(_, value)| value).chain(items)
    }

    /// Anything but nothing, false, 0 and "".
    pub fn set(&self) -> bool {
        match self {
            Js::Nothing => false,
            Js::Bool(value) => *value,
            Js::Number(number) => *number != 0.0,
            Js::Text(text) => !text.is_empty(),
            Js::List(_) | Js::Object(_) => true,
        }
    }
}

/// A record's value. None: kept in a file of its own (a few big ones), or not understood.
pub(super) fn value(bytes: &[u8]) -> Option<Js> {
    let mut at = Cursor::new(bytes);
    at.varint()?; // the record's version
    // Chromium's wrapper: compressed (2), or in a file next to the database (1).
    let wrapped = at.rest();
    if let [0xff, 0x11, kind, packed @ ..] = wrapped {
        return match kind {
            2 => script_value(&unpack(packed)?),
            _ => None,
        };
    }
    script_value(wrapped)
}

fn script_value(bytes: &[u8]) -> Option<Js> {
    let mut at = Cursor::new(bytes);
    // Blink's header with its version (and where its trailer is), then V8's with its own.
    if at.byte()? != 0xff {
        return None;
    }
    at.varint()?;
    if at.peek()? == 0xfe {
        at.take(13)?;
    }
    if at.peek()? == 0xff {
        at.byte()?;
        at.varint()?;
    }
    read(&mut at, 0)
}

fn read(at: &mut Cursor<'_>, depth: usize) -> Option<Js> {
    if depth > MAX_DEPTH {
        return None;
    }
    let tag = loop {
        match at.byte()? {
            0 => {} // padding
            b'?' => {
                at.varint()?;
            }
            tag => break tag,
        }
    };
    Some(match tag {
        b'_' | b'0' | b'-' => Js::Nothing,
        // An object that was written before: Teams' records have none in the fields read here.
        b'^' => {
            at.varint()?;
            Js::Nothing
        }
        b'T' | b'y' => Js::Bool(true),
        b'F' | b'x' => Js::Bool(false),
        b'I' => {
            let zigzag = at.varint()?;
            Js::Number(((zigzag >> 1) as i64 ^ -((zigzag & 1) as i64)) as f64)
        }
        b'U' => Js::Number(at.varint()? as f64),
        b'N' | b'D' | b'n' => Js::Number(f64::from_le_bytes(at.take(8)?.try_into().ok()?)),
        b'Z' | b'z' => {
            let bits = at.size()?;
            at.take((bits >> 1) & 0xff_ffff)?;
            Js::Nothing
        }
        b'"' => {
            let size = at.size()?;
            Js::Text(at.take(size)?.iter().map(|&byte| char::from(byte)).collect()) // Latin-1
        }
        b'S' => {
            let size = at.size()?;
            Js::Text(String::from_utf8_lossy(at.take(size)?).into_owned())
        }
        b'c' => {
            let size = at.size()?;
            let units = at.take(size)?.as_chunks::<2>().0.iter().map(|pair| u16::from_le_bytes(*pair));
            Js::Text(char::decode_utf16(units).map(|c| c.unwrap_or('\u{fffd}')).collect())
        }
        b's' => read(at, depth + 1)?,
        b'R' => {
            let pattern = read(at, depth + 1)?;
            at.varint()?;
            pattern
        }
        b'o' => Js::Object(fields(at, b'{', 1, depth)?),
        b';' => Js::Object(fields(at, b':', 1, depth)?),
        b'a' => {
            at.varint()?;
            Js::Object(fields(at, b'@', 2, depth)?)
        }
        b'A' => {
            let count = at.size()?;
            let mut items = Vec::new();
            for _ in 0..count {
                items.push(read(at, depth + 1)?);
            }
            fields(at, b'$', 2, depth)?;
            Js::List(items)
        }
        b'\'' => {
            let mut items = Vec::new();
            while !end(at, b',')? {
                items.push(read(at, depth + 1)?);
            }
            at.varint()?;
            Js::List(items)
        }
        b'B' => {
            let size = at.size()?;
            at.take(size)?;
            Js::Nothing
        }
        _ => return None, // Blink's own objects (files, keys): nothing that is read here
    })
}

/// Names and values up to `tag`, which has `counts` numbers after it.
fn fields(at: &mut Cursor<'_>, tag: u8, counts: usize, depth: usize) -> Option<Vec<(String, Js)>> {
    let mut fields = Vec::new();
    while !end(at, tag)? {
        let name = match read(at, depth + 1)? {
            Js::Text(name) => name,
            Js::Number(number) => number.to_string(),
            _ => String::new(),
        };
        fields.push((name, read(at, depth + 1)?));
    }
    for _ in 0..counts {
        at.varint()?;
    }
    Some(fields)
}

/// At the end `tag`: it is taken.
fn end(at: &mut Cursor<'_>, tag: u8) -> Option<bool> {
    while at.peek()? == 0 {
        at.byte()?;
    }
    let ended = at.peek()? == tag;
    if ended {
        at.byte()?;
    }
    Some(ended)
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use crate::knowledge::teams::store::tests::varint;

    /// As V8 writes it, with Blink's header and the record's version before it.
    pub fn written(value: &Js, v8: u8) -> Vec<u8> {
        let mut out = vec![1, 0xff, 21, 0xfe];
        out.extend([0; 12]);
        out.extend([0xff, v8]);
        write(value, &mut out);
        out
    }

    fn write(value: &Js, out: &mut Vec<u8>) {
        match value {
            Js::Nothing => out.push(b'_'),
            Js::Bool(value) => out.push(if *value { b'T' } else { b'F' }),
            Js::Number(number) => {
                out.push(b'N');
                out.extend(number.to_le_bytes());
            }
            Js::Text(text) if text.is_ascii() => {
                out.push(b'"');
                out.extend(varint(text.len()));
                out.extend(text.bytes());
            }
            Js::Text(text) => {
                let units: Vec<u8> = text.encode_utf16().flat_map(u16::to_le_bytes).collect();
                out.push(0); // padding, as V8 aligns these
                out.push(b'c');
                out.extend(varint(units.len()));
                out.extend(units);
            }
            Js::List(items) => {
                out.push(b'A');
                out.extend(varint(items.len()));
                items.iter().for_each(|item| write(item, out));
                out.extend([b'$', 0]);
                out.extend(varint(items.len()));
            }
            Js::Object(fields) => {
                out.push(b'o');
                for (name, value) in fields {
                    write(&Js::Text(name.clone()), out);
                    write(value, out);
                }
                out.push(b'{');
                out.extend(varint(fields.len()));
            }
        }
    }

    pub fn object(fields: &[(&str, Js)]) -> Js {
        Js::Object(fields.iter().map(|(name, value)| (name.to_string(), value.clone())).collect())
    }

    pub fn text(text: &str) -> Js {
        Js::Text(text.into())
    }

    #[test]
    fn values_of_both_versions_are_read() {
        let kept = object(&[
            ("id", text("19:x")),
            ("名前", text("設計😀")),
            ("list", Js::List(vec![Js::Number(1.5), Js::Nothing, Js::Bool(true)])),
        ]);
        for v8 in [15, 16] {
            assert_eq!(value(&written(&kept, v8)).as_ref(), Some(&kept));
        }
        let bytes = written(&kept, 16);
        // Compressed: here as one literal.
        let body = &bytes[1..];
        let packed = [vec![1, 0xff, 0x11, 2], varint(body.len()), vec![(60 << 2), body.len() as u8 - 1], body.to_vec()].concat();
        assert_eq!(value(&packed), Some(kept));
        assert_eq!(value(&[1, 0xff, 0x11, 1, 5]), None); // in a file of its own
        // Cut off anywhere, it is nothing, and no panic.
        for cut in 0..bytes.len() {
            assert_eq!(value(&bytes[..cut]), None);
        }
        // Nested without an end.
        let deep = [&bytes[..18], &[b'A', 1].repeat(100_000)[..]].concat();
        assert_eq!(value(&deep), None);
    }

    #[test]
    fn small_numbers_are_zigzag() {
        let number = |tail: &[u8]| value(&[&[1, 0xff, 20, 0xff, 15], tail].concat());
        assert_eq!(number(&[b'I', 5]), Some(Js::Number(-3.0)));
        assert_eq!(number(&[b'I', 6]), Some(Js::Number(3.0)));
        assert_eq!(number(&[b'U', 0x80, 1]), Some(Js::Number(128.0)));
    }
}
