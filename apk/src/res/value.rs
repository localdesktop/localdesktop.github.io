use anyhow::{bail, Context, Result};

use super::framework::Attr;
use super::pb::Pb;

/// `ResTable_map` attribute format bits.
pub mod fmt {
    pub const ANY: u32 = 0xffff;
    pub const REFERENCE: u32 = 1 << 0;
    pub const STRING: u32 = 1 << 1;
    pub const INTEGER: u32 = 1 << 2;
    pub const BOOLEAN: u32 = 1 << 3;
    pub const COLOR: u32 = 1 << 4;
    pub const FLOAT: u32 = 1 << 5;
    pub const DIMENSION: u32 = 1 << 6;
    pub const FRACTION: u32 = 1 << 7;
    pub const ENUM: u32 = 1 << 16;
    pub const FLAGS: u32 = 1 << 17;
}

/// `Res_value` data types.
pub mod ty {
    pub const NULL: u8 = 0x00;
    pub const REFERENCE: u8 = 0x01;
    pub const ATTRIBUTE: u8 = 0x02;
    pub const STRING: u8 = 0x03;
    pub const FLOAT: u8 = 0x04;
    pub const DIMENSION: u8 = 0x05;
    pub const FRACTION: u8 = 0x06;
    pub const INT_DEC: u8 = 0x10;
    pub const INT_HEX: u8 = 0x11;
    pub const INT_BOOLEAN: u8 = 0x12;
    pub const COLOR_ARGB8: u8 = 0x1c;
    pub const COLOR_RGB8: u8 = 0x1d;
    pub const COLOR_ARGB4: u8 = 0x1e;
    pub const COLOR_RGB4: u8 = 0x1f;
}

pub const TYPES: &[&str] = &[
    "anim", "animator", "array", "attr", "bool", "color", "dimen", "drawable", "font", "fraction", "id", "integer",
    "interpolator", "layout", "menu", "mipmap", "navigation", "plurals", "raw", "string", "style", "transition", "xml",
];

#[derive(Clone, Debug, PartialEq)]
pub struct RefName {
    pub package: String,
    pub ty: String,
    pub name: String,
}

impl std::fmt::Display for RefName {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self.package.as_str() {
            "" => write!(f, "{}/{}", self.ty, self.name),
            p => write!(f, "{p}:{}/{}", self.ty, self.name),
        }
    }
}

/// `@type/name`, `?attr` or `@null` (no name). `id` is filled in when linking.
#[derive(Clone, Debug)]
pub struct Ref {
    pub attr: bool,
    pub name: Option<RefName>,
    pub id: u32,
}

#[derive(Clone, Debug)]
pub enum Item {
    Ref(Ref),
    Str(String),
    /// A file under `res/`, with its `FileReference.Type` (1 PNG, 3 proto XML, 0 other).
    File(String, u64),
    Prim(u8, u32),
}

impl Item {
    pub fn null() -> Item {
        Item::Ref(Ref { attr: false, name: None, id: 0 })
    }

    /// The `Res_value` type and data, strings resolved through `string`.
    pub fn res_value(&self, string: impl Fn(&str) -> u32) -> (u8, u32) {
        match self {
            Item::Ref(r) => (if r.attr { ty::ATTRIBUTE } else { ty::REFERENCE }, r.id),
            Item::Str(s) | Item::File(s, _) => (ty::STRING, string(s)),
            Item::Prim(t, d) => (*t, *d),
        }
    }

    /// The fields of an `aapt.pb.Item`.
    pub fn to_pb(&self, pb: &mut Pb) {
        match self {
            Item::Ref(r) => {
                pb.msg(1, |m| {
                    m.uint(1, r.attr as u64).uint(2, r.id as u64);
                    if let Some(n) = &r.name {
                        m.str(3, &n.to_string());
                    }
                });
            }
            Item::Str(s) => {
                pb.msg(2, |m| {
                    m.str(1, s);
                });
            }
            Item::File(path, kind) => {
                pb.msg(5, |m| {
                    m.str(1, path).uint(2, *kind);
                });
            }
            Item::Prim(t, d) => {
                let d = *d as u64;
                pb.msg(7, |m| {
                    match *t {
                        ty::NULL if d == 1 => m.msg(2, |_| {}),
                        ty::NULL => m.msg(1, |_| {}),
                        ty::FLOAT => m.fixed32_always(3, d as u32),
                        ty::DIMENSION => m.uint_always(13, d),
                        ty::FRACTION => m.uint_always(14, d),
                        ty::INT_DEC => m.uint_always(6, d as u32 as i32 as i64 as u64),
                        ty::INT_HEX => m.uint_always(7, d),
                        ty::INT_BOOLEAN => m.uint_always(8, (d != 0) as u64),
                        ty::COLOR_ARGB8 => m.uint_always(9, d),
                        ty::COLOR_RGB8 => m.uint_always(10, d),
                        ty::COLOR_ARGB4 => m.uint_always(11, d),
                        _ => m.uint_always(12, d),
                    };
                });
            }
        }
    }
}

pub fn is_space(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\n' | '\x0b' | '\x0c' | '\r')
}

pub fn trim(s: &str) -> &str {
    s.trim_matches(is_space)
}

/// Splits `[package:]type/entry`; the type is empty when there is no `/`.
fn split_name(s: &str) -> (&str, &str, &str) {
    let (package, rest) = match (s.find(':'), s.find('/')) {
        (Some(c), Some(sl)) if c < sl => (&s[..c], &s[c + 1..]),
        (Some(c), None) => (&s[..c], &s[c + 1..]),
        _ => ("", s),
    };
    match rest.split_once('/') {
        Some((t, e)) => (package, t, e),
        None => (package, "", rest),
    }
}

pub fn parse_reference(s: &str) -> Option<Ref> {
    let s = trim(s);
    if let Some(rest) = s.strip_prefix('@') {
        let (package, t, e) = split_name(rest);
        if !TYPES.contains(&t) || e.is_empty() {
            return None;
        }
        let name = RefName { package: package.into(), ty: t.into(), name: e.into() };
        return Some(Ref { attr: false, name: Some(name), id: 0 });
    }
    let rest = s.strip_prefix('?')?;
    let (package, t, e) = split_name(rest);
    if (!t.is_empty() && t != "attr") || e.is_empty() {
        return None;
    }
    let name = RefName { package: package.into(), ty: "attr".into(), name: e.into() };
    Some(Ref { attr: true, name: Some(name), id: 0 })
}

pub fn parse_null_or_empty(s: &str) -> Option<Item> {
    match trim(s) {
        "@null" => Some(Item::null()),
        "@empty" => Some(Item::Prim(ty::NULL, 1)),
        _ => None,
    }
}

pub fn parse_color(s: &str) -> Option<Item> {
    let hex = trim(s).strip_prefix('#')?;
    let digits: Vec<u32> = hex.chars().map(|c| c.to_digit(16)).collect::<Option<_>>()?;
    let n = |i: usize| digits[i] << 4 | digits[i];
    let (t, argb) = match digits.len() {
        3 => (ty::COLOR_RGB4, 0xff << 24 | n(0) << 16 | n(1) << 8 | n(2)),
        4 => (ty::COLOR_ARGB4, n(0) << 24 | n(1) << 16 | n(2) << 8 | n(3)),
        6 => (ty::COLOR_RGB8, 0xff00_0000 | u32::from_str_radix(hex, 16).ok()?),
        8 => (ty::COLOR_ARGB8, u32::from_str_radix(hex, 16).ok()?),
        _ => return None,
    };
    Some(Item::Prim(t, argb))
}

pub fn parse_bool(s: &str) -> Option<Item> {
    match trim(s) {
        "true" | "TRUE" | "True" => Some(Item::Prim(ty::INT_BOOLEAN, u32::MAX)),
        "false" | "FALSE" | "False" => Some(Item::Prim(ty::INT_BOOLEAN, 0)),
        _ => None,
    }
}

/// `ResTable::stringToInt`: decimal within `i32`, or unsigned `0x` hex within `u32`.
pub fn parse_int(s: &str) -> Option<Item> {
    let s = trim(s);
    let (neg, digits) = match s.strip_prefix('-') {
        Some(d) => (true, d),
        None => (false, s),
    };
    if !digits.starts_with(|c: char| c.is_ascii_digit()) {
        return None;
    }
    let (t, v) = if let Some(h) = digits.strip_prefix("0x") {
        if neg || h.is_empty() || !h.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        (ty::INT_HEX, i64::from_str_radix(h, 16).ok().filter(|v| *v <= u32::MAX as i64)?)
    } else {
        if !digits.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        let v: i64 = digits.parse().ok()?;
        if (neg && -v < i32::MIN as i64) || (!neg && v > i32::MAX as i64) {
            return None;
        }
        (ty::INT_DEC, v)
    };
    Some(Item::Prim(t, (if neg { -v } else { v }) as u32))
}

/// `ResTable::stringToFloat`: a float, a dimension (`px`, `dp`, `sp`...) or a fraction (`%`, `%p`).
pub fn parse_float(s: &str) -> Option<Item> {
    let s = trim(s);
    let b = s.as_bytes();
    if !matches!(b.first()?, b'0'..=b'9' | b'.' | b'-' | b'+') {
        return None;
    }
    let mut i = usize::from(b[0] == b'-' || b[0] == b'+');
    let digits = |i: &mut usize| {
        let start = *i;
        while *i < b.len() && b[*i].is_ascii_digit() {
            *i += 1;
        }
        *i - start
    };
    let mut n = digits(&mut i);
    if i < b.len() && b[i] == b'.' {
        i += 1;
        n += digits(&mut i);
    }
    if n == 0 {
        return None;
    }
    if i < b.len() && (b[i] == b'e' || b[i] == b'E') {
        let mut j = i + 1;
        if j < b.len() && (b[j] == b'-' || b[j] == b'+') {
            j += 1;
        }
        if digits(&mut j) > 0 {
            i = j;
        }
    }
    let f: f32 = s[..i].parse().ok()?;
    let (t, unit, scale) = match &s[i..] {
        "" => return Some(Item::Prim(ty::FLOAT, f.to_bits())),
        "px" => (ty::DIMENSION, 0, 1.0),
        "dip" | "dp" => (ty::DIMENSION, 1, 1.0),
        "sp" => (ty::DIMENSION, 2, 1.0),
        "pt" => (ty::DIMENSION, 3, 1.0),
        "in" => (ty::DIMENSION, 4, 1.0),
        "mm" => (ty::DIMENSION, 5, 1.0),
        "%" => (ty::FRACTION, 0, 1.0f32 / 100.0),
        "%p" => (ty::FRACTION, 1, 1.0f32 / 100.0),
        _ => return None,
    };
    let f = f * scale;
    let bits = (f.abs() * (1u32 << 23) as f32 + 0.5) as u64;
    let (radix, shift) = if bits & 0x7fffff == 0 {
        (0, 23)
    } else if bits & 0xffff_ffff_ff80_0000 == 0 {
        (3, 0)
    } else if bits & 0xffff_ffff_8000_0000 == 0 {
        (2, 8)
    } else if bits & 0xffff_ff80_0000_0000 == 0 {
        (1, 16)
    } else {
        (0, 23)
    };
    let mut mantissa = ((bits >> shift) & 0xffffff) as i32;
    if f < 0.0 {
        mantissa = (-mantissa) & 0xffffff;
    }
    Some(Item::Prim(t, unit | radix << 4 | (mantissa as u32) << 8))
}

/// aapt2's `TryParseItemForAttribute`.
pub fn parse_for_attr(s: &str, attr: &Attr) -> Option<Item> {
    let mask = attr.format;
    if let Some(v) = parse_null_or_empty(s) {
        return Some(v);
    }
    if let Some(r) = parse_reference(s) {
        return Some(Item::Ref(r));
    }
    if mask & fmt::COLOR != 0 {
        if let Some(v) = parse_color(s) {
            return Some(v);
        }
    }
    if mask & fmt::BOOLEAN != 0 {
        if let Some(v) = parse_bool(s) {
            return Some(v);
        }
    }
    if mask & fmt::INTEGER != 0 {
        if let Some(v) = parse_int(s) {
            return Some(v);
        }
    }
    if mask & (fmt::FLOAT | fmt::DIMENSION | fmt::FRACTION) != 0 {
        if let Some(Item::Prim(t, d)) = parse_float(s) {
            let bit = match t {
                ty::FLOAT => fmt::FLOAT,
                ty::DIMENSION => fmt::DIMENSION,
                _ => fmt::FRACTION,
            };
            if mask & bit != 0 {
                return Some(Item::Prim(t, d));
            }
        }
    }
    if mask & fmt::ENUM != 0 {
        let t = trim(s);
        if let Some((_, v)) = attr.symbols.iter().find(|(n, _)| *n == t) {
            return Some(Item::Prim(ty::INT_DEC, *v));
        }
    }
    if mask & fmt::FLAGS != 0 {
        let mut flags = 0;
        if !trim(s).is_empty() {
            for part in s.split('|') {
                let part = trim(part);
                flags |= attr.symbols.iter().find(|(n, _)| *n == part)?.1;
            }
        }
        return Some(Item::Prim(ty::INT_HEX, flags));
    }
    None
}

/// aapt2's `StringBuilder`: resolves `\` escapes and, unless preserving spaces, `"` quoting and
/// whitespace collapsing.
pub fn unescape(s: &str, preserve: bool) -> Result<String> {
    let (mut quote, mut last_space) = (false, false);
    let mut text = String::new();
    let mut it = s.chars();
    while let Some(c) = it.next() {
        if !preserve && !quote && is_space(c) {
            if !last_space {
                text.push(' ');
                last_space = true;
            }
            continue;
        }
        last_space = false;
        match c {
            '\\' => match it.next() {
                Some('t') => text.push('\t'),
                Some('n') => text.push('\n'),
                Some('u') => {
                    let v = (0..4).try_fold(0, |v, _| Some(v << 4 | it.next()?.to_digit(16)?));
                    let v = v.with_context(|| format!("invalid unicode escape sequence in string \"{s}\""))?;
                    text.push(char::from_u32(v).unwrap_or('\u{fffd}'));
                }
                Some(e) => text.push(e),
                None => {}
            },
            '"' if !preserve => quote = !quote,
            '\'' if !preserve && !quote => bail!("unescaped apostrophe in string \"{s}\""),
            c => text.push(c),
        }
    }
    Ok(text)
}
