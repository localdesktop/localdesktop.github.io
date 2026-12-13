use std::collections::{BTreeMap, HashMap};
use std::sync::OnceLock;

use anyhow::{bail, Context, Result};

use super::value::fmt;

const DATA: &str = include_str!("framework.txt");

pub struct Attr {
    pub id: u32,
    pub format: u32,
    pub symbols: Vec<(&'static str, u32)>,
}

pub struct Framework {
    ids: HashMap<(&'static str, &'static str), u32>,
    attrs: HashMap<&'static str, Attr>,
}

impl Framework {
    pub fn id(&self, ty: &str, name: &str) -> Option<u32> {
        if ty == "attr" {
            return self.attrs.get(name).map(|a| a.id);
        }
        self.ids.get(&(ty, name)).copied()
    }

    pub fn attr(&self, name: &str) -> Option<&Attr> {
        self.attrs.get(name)
    }
}

pub fn get() -> &'static Framework {
    static FW: OnceLock<Framework> = OnceLock::new();
    FW.get_or_init(|| parse(DATA).expect("framework.txt is malformed"))
}

fn parse(data: &'static str) -> Result<Framework> {
    let (mut ids, mut attrs) = (HashMap::new(), HashMap::new());
    let mut ty = "";
    for line in data.lines().filter(|l| !l.is_empty() && !l.starts_with('#')) {
        let mut it = line.split(' ');
        let (first, name) = (it.next().unwrap(), it.next());
        let Some(name) = name else {
            ty = first;
            continue;
        };
        let id = u32::from_str_radix(first, 16).with_context(|| format!("bad id in `{line}`"))?;
        if ty != "attr" {
            ids.insert((ty, name), id);
            continue;
        }
        let format = it.next().map_or(Ok(fmt::ANY), parse_format)?;
        let symbols = it
            .map(|s| {
                let (k, v) = s.split_once('=').context("bad symbol")?;
                Ok((k, u32::from_str_radix(v, 16)?))
            })
            .collect::<Result<_>>()?;
        attrs.insert(name, Attr { id, format, symbols });
    }
    Ok(Framework { ids, attrs })
}

fn parse_format(s: &str) -> Result<u32> {
    s.split('|').try_fold(0, |acc, f| {
        Ok(acc
            | match f {
                "any" => fmt::ANY,
                "reference" => fmt::REFERENCE,
                "string" => fmt::STRING,
                "integer" => fmt::INTEGER,
                "boolean" => fmt::BOOLEAN,
                "color" => fmt::COLOR,
                "float" => fmt::FLOAT,
                "dimension" => fmt::DIMENSION,
                "fraction" => fmt::FRACTION,
                "enum" => fmt::ENUM,
                "flags" => fmt::FLAGS,
                _ => bail!("unknown attribute format `{f}`"),
            })
    })
}

/// Turns `aapt2 dump resources android.jar` into `framework.txt`: the public resources, one type
/// header line followed by `<id> <name>` lines, attrs adding `<format> [<symbol>=<hex value>...]`.
pub fn gen(dump: &str) -> Result<String> {
    let mut types: BTreeMap<String, BTreeMap<u32, String>> = BTreeMap::new();
    let mut seen = std::collections::HashSet::new();
    let mut cur: Option<u32> = None;
    for line in dump.lines() {
        let t = line.trim();
        if let Some(rest) = t.strip_prefix("resource ") {
            cur = None;
            let mut it = rest.split_whitespace();
            let (Some(id), Some(name)) = (it.next(), it.next()) else { bail!("bad line `{t}`") };
            if !it.any(|w| w == "PUBLIC") {
                continue;
            }
            let id = u32::from_str_radix(id.trim_start_matches("0x"), 16)?;
            let (ty, name) = name.split_once('/').with_context(|| format!("bad name in `{t}`"))?;
            if !seen.insert((ty.to_string(), name.to_string())) {
                continue;
            }
            types.entry(ty.into()).or_default().insert(id, name.into());
            if ty == "attr" {
                cur = Some(id);
            }
        } else if let Some(id) = cur {
            let line = types.get_mut("attr").unwrap().get_mut(&id).unwrap();
            if let Some(f) = t.strip_prefix("() (attr) type=") {
                line.push(' ');
                line.push_str(f.split_whitespace().next().unwrap_or("any"));
            } else if let Some((name, value)) = t.split_once("(0x").and_then(|(n, r)| Some((n, r.split_once(")=0x")?.1))) {
                line.push_str(&format!(" {name}={:x}", u32::from_str_radix(value, 16)?));
            } else {
                cur = None;
            }
        }
    }
    if !types.contains_key("attr") {
        bail!("no public attrs found: is this the output of `aapt2 dump resources android.jar`?");
    }
    let mut out = String::from("# Generated from `aapt2 dump resources android.jar` by `cargo apk gen-framework`.\n");
    for (ty, entries) in types {
        out.push_str(&ty);
        out.push('\n');
        for (id, rest) in entries {
            out.push_str(&format!("{id:08x} {rest}\n"));
        }
    }
    Ok(out)
}
