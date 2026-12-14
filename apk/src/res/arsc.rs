use std::collections::HashMap;

use super::config::Config;
use super::table::{Pending, Table, Value};
use super::value::{Item, Span};

fn u16le(out: &mut Vec<u8>, v: u16) {
    out.extend_from_slice(&v.to_le_bytes());
}

fn u32le(out: &mut Vec<u8>, v: u32) {
    out.extend_from_slice(&v.to_le_bytes());
}

fn chunk(ty: u16, header: &[u8], body: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(8 + header.len() + body.len());
    u16le(&mut out, ty);
    u16le(&mut out, 8 + header.len() as u16);
    u32le(&mut out, (8 + header.len() + body.len()) as u32);
    out.extend_from_slice(header);
    out.extend_from_slice(body);
    out
}

fn len_prefix8(out: &mut Vec<u8>, n: usize) {
    if n > 0x7f {
        out.push(0x80 | (n >> 8) as u8);
    }
    out.push(n as u8);
}

/// UTF-8 with characters outside the BMP as two 3-byte surrogates, as aapt2 writes for older
/// platforms.
fn modified_utf8(s: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(s.len());
    for c in s.chars() {
        if (c as u32) < 0x10000 {
            out.extend_from_slice(c.encode_utf8(&mut [0; 4]).as_bytes());
        } else {
            for u in c.encode_utf16(&mut [0; 2]) {
                out.extend_from_slice(&[0xe0 | (*u >> 12) as u8, 0x80 | (*u >> 6 & 0x3f) as u8, 0x80 | (*u & 0x3f) as u8]);
            }
        }
    }
    out
}

/// `ResStringPool`; `styles[i]` holds the spans of `strings[i]` as `(name index, first, last)`.
pub fn string_pool(strings: &[String], styles: &[Vec<(u32, u32, u32)>], utf8: bool) -> Vec<u8> {
    let (mut offsets, mut data) = (vec![], vec![]);
    for s in strings {
        u32le(&mut offsets, data.len() as u32);
        let units = s.encode_utf16().count();
        if utf8 {
            let bytes = modified_utf8(s);
            len_prefix8(&mut data, units);
            len_prefix8(&mut data, bytes.len());
            data.extend_from_slice(&bytes);
            data.push(0);
        } else {
            if units > 0x7fff {
                u16le(&mut data, 0x8000 | (units >> 16) as u16);
            }
            u16le(&mut data, units as u16);
            s.encode_utf16().for_each(|u| u16le(&mut data, u));
            u16le(&mut data, 0);
        }
    }
    data.resize(data.len().next_multiple_of(4), 0);
    let mut style_data = vec![];
    for spans in styles {
        u32le(&mut offsets, style_data.len() as u32);
        for &(name, first, last) in spans {
            [name, first, last].iter().for_each(|v| u32le(&mut style_data, *v));
        }
        u32le(&mut style_data, u32::MAX);
    }
    if !styles.is_empty() {
        style_data.extend_from_slice(&[0xff; 8]);
    }
    let strings_start = 28 + offsets.len();
    let mut header = vec![];
    u32le(&mut header, strings.len() as u32);
    u32le(&mut header, styles.len() as u32);
    u32le(&mut header, if utf8 { 0x100 } else { 0 });
    u32le(&mut header, if strings.is_empty() { 0 } else { strings_start as u32 });
    u32le(&mut header, if styles.is_empty() { 0 } else { (strings_start + data.len()) as u32 });
    chunk(0x0001, &header, &[offsets, data, style_data].concat())
}

/// Collects strings into a pool: styled strings first, as the format requires.
#[derive(Default)]
pub struct Pool {
    styled: Vec<(String, Vec<Span>)>,
    plain: Vec<String>,
    index: HashMap<String, usize>,
}

impl Pool {
    pub fn add(&mut self, s: &str) {
        if !self.index.contains_key(s) {
            self.index.insert(s.into(), self.plain.len());
            self.plain.push(s.into());
        }
    }

    pub fn add_item(&mut self, i: &Item) {
        match i {
            Item::Str(s) | Item::File(s, _) => self.add(s),
            Item::Styled(s, spans) => {
                if !self.styled.iter().any(|(t, sp)| t == s && sp == spans) {
                    self.styled.push((s.clone(), spans.clone()));
                }
                spans.iter().for_each(|sp| self.add(&sp.tag));
            }
            _ => {}
        }
    }

    pub fn get(&self, s: &str) -> u32 {
        (self.styled.len() + self.index[s]) as u32
    }

    pub fn get_item(&self, i: &Item) -> u32 {
        match i {
            Item::Styled(s, spans) => self.styled.iter().position(|(t, sp)| t == s && sp == spans).unwrap() as u32,
            Item::Str(s) | Item::File(s, _) => self.get(s),
            _ => 0,
        }
    }

    pub fn write(&self, utf8: bool) -> Vec<u8> {
        let strings: Vec<String> = self.styled.iter().map(|s| s.0.clone()).chain(self.plain.iter().cloned()).collect();
        let styles: Vec<Vec<(u32, u32, u32)>> = self
            .styled
            .iter()
            .map(|(_, spans)| spans.iter().map(|sp| (self.get(&sp.tag), sp.first, sp.last)).collect())
            .collect();
        string_pool(&strings, &styles, utf8)
    }
}

fn items(v: &Value) -> Vec<&Item> {
    match v {
        Value::Item(i) => vec![i],
        Value::Array(items) => items.iter().collect(),
        Value::Plural(items) => items.iter().map(|i| &i.2).collect(),
        Value::Style { entries, .. } => entries
            .iter()
            .filter_map(|e| match &e.1 {
                Pending::Item(i) => Some(i),
                Pending::Raw(_) => None,
            })
            .collect(),
    }
}

fn res_value(out: &mut Vec<u8>, i: &Item, pool: &Pool) {
    let (t, d) = i.res_value(&mut |i| pool.get_item(i));
    u16le(out, 8);
    out.push(0);
    out.push(t);
    u32le(out, d);
}

fn entry(out: &mut Vec<u8>, key: u32, v: &Value, pool: &Pool) {
    let map = |out: &mut Vec<u8>, parent: u32, maps: Vec<(u32, &Item)>| {
        u16le(out, 16);
        u16le(out, 1);
        u32le(out, key);
        u32le(out, parent);
        u32le(out, maps.len() as u32);
        for (name, i) in maps {
            u32le(out, name);
            res_value(out, i, pool);
        }
    };
    match v {
        Value::Item(i) => {
            u16le(out, 8);
            u16le(out, if matches!(i, Item::Id) { 4 } else { 0 });
            u32le(out, key);
            res_value(out, i, pool);
        }
        Value::Array(items) => map(out, 0, items.iter().enumerate().map(|(n, i)| (0x0100_0001 + n as u32, i)).collect()),
        Value::Plural(items) => map(out, 0, items.iter().map(|(k, _, i)| (*k, i)).collect()),
        Value::Style { parent, entries } => {
            let maps = entries
                .iter()
                .filter_map(|(k, v)| match v {
                    Pending::Item(i) => Some((k.id, i)),
                    Pending::Raw(_) => None,
                })
                .collect();
            map(out, parent.as_ref().map_or(0, |p| p.id), maps)
        }
    }
}

/// `resources.arsc` with one package, id 0x7f.
pub fn write(t: &Table) -> Vec<u8> {
    let mut values = Pool::default();
    let mut keys = Pool::default();
    for entries in t.types.values() {
        for (name, defs) in entries {
            keys.add(name);
            for d in defs {
                items(&d.value).into_iter().for_each(|i| values.add_item(i));
            }
        }
    }
    let types: Vec<String> = t.types.keys().cloned().collect();
    let type_pool = string_pool(&types, &[], false);
    let key_pool = keys.write(true);

    let mut body = [type_pool.as_slice(), &key_pool].concat();
    for (ti, entries) in t.types.values().enumerate() {
        let id = ti as u8 + 1;
        let mut configs: Vec<Config> = entries.values().flatten().map(|d| d.config).collect();
        configs.sort();
        configs.dedup();
        let mut spec = vec![];
        for defs in entries.values() {
            let mut flags = 0;
            for (i, a) in defs.iter().enumerate() {
                defs[i + 1..].iter().for_each(|b| flags |= a.config.diff(&b.config));
            }
            u32le(&mut spec, flags);
        }
        let mut header = vec![id, 0];
        u16le(&mut header, configs.len() as u16);
        u32le(&mut header, entries.len() as u32);
        body.extend(chunk(0x0202, &header, &spec));

        for config in &configs {
            let (mut offsets, mut data) = (vec![], vec![]);
            for (name, defs) in entries {
                match defs.iter().find(|d| d.config == *config) {
                    Some(d) => {
                        u32le(&mut offsets, data.len() as u32);
                        entry(&mut data, keys.get(name), &d.value, &values);
                    }
                    None => u32le(&mut offsets, u32::MAX),
                }
            }
            let mut header = vec![id, 0, 0, 0];
            u32le(&mut header, entries.len() as u32);
            u32le(&mut header, (84 + offsets.len()) as u32);
            header.extend_from_slice(&config.to_bin());
            body.extend(chunk(0x0201, &header, &[offsets, data].concat()));
        }
    }

    let mut header = vec![];
    u32le(&mut header, 0x7f);
    let mut name: Vec<u16> = t.package.encode_utf16().take(127).collect();
    name.resize(128, 0);
    name.iter().for_each(|u| u16le(&mut header, *u));
    u32le(&mut header, 288);
    u32le(&mut header, 0);
    u32le(&mut header, 288 + type_pool.len() as u32);
    u32le(&mut header, 0);
    u32le(&mut header, 0);
    let package = chunk(0x0200, &header, &body);

    let mut out = values.write(true);
    out.extend(package);
    chunk(0x0002, &1u32.to_le_bytes(), &out)
}
