use std::collections::HashMap;

use super::config::Config;
use super::table::Table;
use super::value::Item;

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

/// `ResStringPool`, without styled strings.
pub fn string_pool(strings: &[String], utf8: bool) -> Vec<u8> {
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
    let strings_start = 28 + offsets.len();
    let mut header = vec![];
    u32le(&mut header, strings.len() as u32);
    u32le(&mut header, 0);
    u32le(&mut header, if utf8 { 0x100 } else { 0 });
    u32le(&mut header, if strings.is_empty() { 0 } else { strings_start as u32 });
    u32le(&mut header, 0);
    chunk(0x0001, &header, &[offsets, data].concat())
}

/// Collects the distinct strings of a pool.
#[derive(Default)]
struct Pool {
    strings: Vec<String>,
    index: HashMap<String, u32>,
}

impl Pool {
    fn add(&mut self, s: &str) {
        if !self.index.contains_key(s) {
            self.index.insert(s.into(), self.strings.len() as u32);
            self.strings.push(s.into());
        }
    }
}

fn entry(out: &mut Vec<u8>, key: u32, value: &Item, pool: &Pool) {
    u16le(out, 8);
    u16le(out, 0);
    u32le(out, key);
    let (ty, data) = value.res_value(|s| pool.index[s]);
    u16le(out, 8);
    out.push(0);
    out.push(ty);
    u32le(out, data);
}

/// `resources.arsc` with one package, id 0x7f.
pub fn write(t: &Table) -> Vec<u8> {
    let mut values = Pool::default();
    let mut keys = Pool::default();
    for entries in t.types.values() {
        for (name, defs) in entries {
            keys.add(name);
            for d in defs {
                if let Item::Str(s) | Item::File(s, _) = &d.value {
                    values.add(s);
                }
            }
        }
    }
    let types: Vec<String> = t.types.keys().cloned().collect();
    let type_pool = string_pool(&types, false);
    let key_pool = string_pool(&keys.strings, true);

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
                        entry(&mut data, keys.index[name], &d.value, &values);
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

    let mut out = string_pool(&values.strings, true);
    out.extend(package);
    chunk(0x0002, &1u32.to_le_bytes(), &out)
}
