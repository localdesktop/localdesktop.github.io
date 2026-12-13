use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};

use super::config::Config;
use super::framework;
use super::pb::Pb;
use super::value::{self, fmt, parse_item, parse_reference, trim, Item, Ref, RefName, StrBuilder};
use super::xml::{self, Elem};

pub enum Value {
    Item(Item),
    Style { parent: Option<Ref>, entries: Vec<(Ref, Pending)> },
    Array(Vec<Item>),
    /// `(ResTable_map key, Plural.Arity, item)`.
    Plural(Vec<(u32, u64, Item)>),
}

/// A style item, raw until its attribute's format is known.
pub enum Pending {
    Item(Item),
    Raw(String),
}

pub struct Def {
    pub config: Config,
    pub value: Value,
    pub source: String,
}

pub struct File {
    pub path: String,
    pub src: PathBuf,
    pub xml: Option<Elem>,
}

pub struct Table {
    pub package: String,
    /// type, then entry name, then its values; ids follow this order.
    pub types: BTreeMap<String, BTreeMap<String, Vec<Def>>>,
    pub files: Vec<File>,
    ids: HashMap<(String, String), u32>,
}

const FILE_TYPES: &[&str] = &[
    "anim", "animator", "color", "drawable", "font", "interpolator", "layout", "menu", "mipmap", "navigation", "raw",
    "transition", "xml",
];

fn ignored(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    name.starts_with('.') || name.ends_with('~') || lower == "thumbs.db" || lower == "picasa.ini" || lower == "cvs"
}

fn sorted_dir(dir: &Path) -> Result<Vec<(String, PathBuf)>> {
    let mut out = vec![];
    for e in std::fs::read_dir(dir).with_context(|| format!("reading {}", dir.display()))? {
        let e = e?;
        let name = e.file_name().to_string_lossy().into_owned();
        if !ignored(&name) {
            out.push((name, e.path()));
        }
    }
    out.sort();
    Ok(out)
}

fn item_mask(ty: &str) -> Option<u32> {
    Some(match ty {
        "bool" => fmt::BOOLEAN,
        "color" | "drawable" => fmt::COLOR,
        "dimen" | "fraction" => fmt::FLOAT | fmt::FRACTION | fmt::DIMENSION,
        "integer" => fmt::INTEGER,
        "string" => fmt::STRING,
        _ => return None,
    })
}

fn parse_format(s: &str) -> Result<u32> {
    s.split('|').try_fold(0, |acc, f| {
        Ok(acc
            | match trim(f) {
                "reference" => fmt::REFERENCE,
                "string" => fmt::STRING,
                "integer" => fmt::INTEGER,
                "boolean" => fmt::BOOLEAN,
                "color" => fmt::COLOR,
                "float" => fmt::FLOAT,
                "dimension" => fmt::DIMENSION,
                "fraction" => fmt::FRACTION,
                _ => bail!("`{s}` is an invalid format"),
            })
    })
}

impl Table {
    pub fn load(res_dir: &Path, package: &str) -> Result<Table> {
        let mut t = Table { package: package.into(), types: BTreeMap::new(), files: vec![], ids: HashMap::new() };
        if !res_dir.exists() {
            return Ok(t);
        }
        for (dir_name, dir) in sorted_dir(res_dir)? {
            if !dir.is_dir() {
                continue;
            }
            let (ty, qualifiers) = dir_name.split_once('-').unwrap_or((&dir_name, ""));
            let config = Config::parse(qualifiers).with_context(|| format!("res/{dir_name}"))?;
            if ty != "values" && !FILE_TYPES.contains(&ty) {
                bail!("res/{dir_name}: unknown resource directory `{ty}`");
            }
            for (file_name, path) in sorted_dir(&dir)? {
                let source = format!("res/{dir_name}/{file_name}");
                let r = if ty == "values" {
                    t.load_values(&path, config, &source)
                } else {
                    t.load_file(ty, config, &file_name, path, source.clone())
                };
                r.with_context(|| source)?;
            }
        }
        Ok(t)
    }

    fn add(&mut self, ty: &str, name: &str, config: Config, value: Value, source: &str) -> Result<()> {
        if name.is_empty() {
            bail!("{ty} without a name");
        }
        let defs = self.types.entry(ty.into()).or_default().entry(name.into()).or_default();
        if let Some(d) = defs.iter().find(|d| d.config == config) {
            if !(matches!(d.value, Value::Item(Item::Id)) && matches!(value, Value::Item(Item::Id))) {
                bail!("duplicate value for {ty}/{name}, also defined in {}", d.source);
            }
            return Ok(());
        }
        defs.push(Def { config, value, source: source.into() });
        Ok(())
    }

    /// Defines `@+id/name` unless it exists.
    pub fn add_id(&mut self, name: &str, source: &str) {
        let defs = self.types.entry("id".into()).or_default().entry(name.into()).or_default();
        if defs.is_empty() {
            defs.push(Def { config: Config::default(), value: Value::Item(Item::Id), source: source.into() });
        }
    }

    fn load_file(&mut self, ty: &str, config: Config, file_name: &str, src: PathBuf, path: String) -> Result<()> {
        let (name, ext) = file_name.split_once('.').unwrap_or((file_name, ""));
        if ext == "9.png" {
            bail!("nine-patch images are not supported");
        }
        let compile = ext == "xml" && ty != "raw";
        let xml = if compile {
            let text = std::fs::read_to_string(&src)?;
            let tree = xml::parse(&text)?;
            for id in xml::new_ids(&tree) {
                self.add_id(&id, &path);
            }
            Some(tree)
        } else {
            None
        };
        let kind = if compile { 3 } else if ext == "png" { 1 } else { 0 };
        self.add(ty, name, config, Value::Item(Item::File(path.clone(), kind)), &path)?;
        self.files.push(File { path, src, xml });
        Ok(())
    }

    fn load_values(&mut self, path: &Path, config: Config, source: &str) -> Result<()> {
        let text = std::fs::read_to_string(path)?;
        let opts = roxmltree::ParsingOptions { allow_dtd: true, ..Default::default() };
        let doc = roxmltree::Document::parse_with_options(&text, opts)?;
        let root = doc.root_element();
        if root.tag_name().name() != "resources" {
            bail!("root element must be <resources>");
        }
        for el in root.children().filter(|n| n.is_element()) {
            let line = doc.text_pos_at(el.range().start).row;
            self.load_value(el, config, source)
                .with_context(|| format!("line {line}: <{}>", el.tag_name().name()))?;
        }
        Ok(())
    }

    fn load_value(&mut self, el: roxmltree::Node, config: Config, source: &str) -> Result<()> {
        let tag = el.tag_name().name();
        if el.tag_name().namespace().is_some() || matches!(tag, "skip" | "eat-comment") {
            return Ok(());
        }
        if el.attribute("product").is_some_and(|p| p != "default") {
            return Ok(());
        }
        let name = el.attribute("name").unwrap_or_default();
        match tag {
            "string" | "bool" | "color" | "dimen" | "drawable" | "fraction" | "integer" => {
                let v = self.parse_xml(el, item_mask(tag).unwrap(), source)?;
                self.add(tag, name, config, Value::Item(v), source)
            }
            "item" | "id" => {
                let ty = if tag == "id" { "id" } else { el.attribute("type").context("<item> must have a 'type' attribute")? };
                if !value::TYPES.contains(&ty) {
                    bail!("unknown resource type `{ty}`");
                }
                let v = if ty == "id" {
                    let f = value::flatten(el)?;
                    match parse_reference(&f.raw) {
                        Some(r) => Item::Ref(r),
                        None if trim(&f.raw).is_empty() => Item::Id,
                        None => bail!("invalid id `{}`", f.raw),
                    }
                } else {
                    let mask = match el.attribute("format") {
                        Some(f) => parse_format(f)?,
                        None => item_mask(ty).unwrap_or(fmt::REFERENCE),
                    };
                    self.parse_xml(el, mask, source)?
                };
                self.add(ty, name, config, Value::Item(v), source)
            }
            "style" => {
                let parent = match el.attribute("parent") {
                    Some(p) => parse_style_parent(p)?,
                    None => name.rfind('.').map(|i| style_ref("", &name[..i])),
                };
                let mut entries = vec![];
                for item in el.children().filter(|n| n.is_element()) {
                    if item.tag_name().name() != "item" {
                        bail!("unexpected <{}> in <style>", item.tag_name().name());
                    }
                    let key = item.attribute("name").context("<item> must have a 'name' attribute")?;
                    let (private, key) = key.strip_prefix('*').map_or((false, key), |k| (true, k));
                    let (package, attr) = key.split_once(':').unwrap_or(("", key));
                    let name = RefName { package: package.into(), ty: "attr".into(), name: attr.into() };
                    let key = Ref { attr: false, name: Some(name), private, create: false, id: 0 };
                    let f = value::flatten(item)?;
                    let v = if !f.spans.is_empty() {
                        Pending::Item(Item::Styled(f.text, f.spans))
                    } else {
                        match parse_item(&f.raw, 0) {
                            Some(v) => Pending::Item(v),
                            None => Pending::Raw(trim(&f.raw).into()),
                        }
                    };
                    entries.push((key, v));
                }
                self.add("style", name, config, Value::Style { parent, entries }, source)
            }
            "string-array" | "integer-array" | "array" => {
                let mask = match (tag, el.attribute("format")) {
                    ("string-array", _) => fmt::STRING,
                    ("integer-array", _) => fmt::INTEGER,
                    (_, Some(f)) => parse_format(f)?,
                    _ => fmt::ANY,
                };
                let mut items = vec![];
                for item in el.children().filter(|n| n.is_element()) {
                    if item.tag_name().name() != "item" {
                        bail!("unexpected <{}> in <{tag}>", item.tag_name().name());
                    }
                    items.push(self.parse_xml(item, mask, source)?);
                }
                self.add("array", name, config, Value::Array(items), source)
            }
            "plurals" => {
                let mut items = vec![];
                for item in el.children().filter(|n| n.is_element()) {
                    let q = item.attribute("quantity").context("<item> in <plurals> must have a 'quantity' attribute")?;
                    let (key, arity) = match q {
                        "zero" => (0x0100_0005, 0),
                        "one" => (0x0100_0006, 1),
                        "two" => (0x0100_0007, 2),
                        "few" => (0x0100_0008, 3),
                        "many" => (0x0100_0009, 4),
                        "other" => (0x0100_0004, 5),
                        _ => bail!("invalid plural quantity `{q}`"),
                    };
                    if items.iter().any(|(_, a, _)| *a == arity) {
                        bail!("duplicate quantity `{q}`");
                    }
                    items.push((key, arity, self.parse_xml(item, fmt::STRING, source)?));
                }
                items.sort_by_key(|i| i.1);
                self.add("plurals", name, config, Value::Plural(items), source)
            }
            "attr" | "declare-styleable" | "public" | "public-group" | "staging-public-group" | "overlayable"
            | "macro" | "java-symbol" | "symbol" | "add-resource" => {
                bail!("<{tag}> is not supported")
            }
            _ => bail!("unknown resource element <{tag}>"),
        }
    }

    /// aapt2's `ResourceParser::ParseXml` without raw strings.
    fn parse_xml(&mut self, el: roxmltree::Node, mask: u32, source: &str) -> Result<Item> {
        let f = value::flatten(el)?;
        if !f.spans.is_empty() {
            return Ok(Item::Styled(f.text, f.spans));
        }
        if let Some(v) = parse_item(&f.raw, mask) {
            if let Item::Ref(Ref { create: true, name: Some(n), .. }) = &v {
                self.add_id(&n.name.clone(), source);
            }
            return Ok(v);
        }
        if mask & fmt::STRING != 0 {
            return Ok(Item::Str(f.text));
        }
        if trim(&f.raw).is_empty() {
            return Ok(Item::null());
        }
        bail!("invalid value `{}`", trim(&f.raw))
    }

    /// Assigns ids (types and entries in name order) and links every value.
    pub fn finish(&mut self) -> Result<()> {
        for (t, (ty, entries)) in self.types.iter().enumerate() {
            for (e, name) in entries.keys().enumerate() {
                self.ids.insert((ty.clone(), name.clone()), 0x7f00_0000 | ((t as u32 + 1) << 16) | e as u32);
            }
        }
        let mut types = std::mem::take(&mut self.types);
        let r = (|| {
            for (ty, entries) in &mut types {
                for (name, defs) in entries {
                    for d in defs {
                        self.link(&mut d.value).with_context(|| format!("{}: {ty}/{name}", d.source))?;
                    }
                }
            }
            Ok(())
        })();
        self.types = types;
        r
    }

    fn link(&self, v: &mut Value) -> Result<()> {
        match v {
            Value::Item(i) => self.link_item(i),
            Value::Array(items) => items.iter_mut().try_for_each(|i| self.link_item(i)),
            Value::Plural(items) => items.iter_mut().try_for_each(|i| self.link_item(&mut i.2)),
            Value::Style { parent, entries } => {
                if let Some(p) = parent {
                    self.resolve(p)?;
                }
                for (key, val) in entries.iter_mut() {
                    self.resolve(key)?;
                    let n = key.name.as_ref().unwrap();
                    let attr = framework::get().attr(&n.name).filter(|_| n.package == "android");
                    let attr = attr.with_context(|| format!("style attribute `{n}` not found"))?;
                    if let Pending::Raw(raw) = val {
                        let item = match value::parse_for_attr(raw, attr) {
                            Some(i) => i,
                            None if attr.format & fmt::STRING != 0 => Item::Str(StrBuilder::process(raw, false)?),
                            None => bail!("`{raw}` is incompatible with attribute `{n}`"),
                        };
                        *val = Pending::Item(item);
                    }
                    if let Pending::Item(i) = val {
                        self.link_item(i)?;
                    }
                }
                entries.sort_by_key(|e| e.0.id);
                Ok(())
            }
        }
    }

    fn link_item(&self, i: &mut Item) -> Result<()> {
        match i {
            Item::Ref(r) => self.resolve(r),
            _ => Ok(()),
        }
    }

    /// Fills in the id of a reference to an app or framework resource.
    pub fn resolve(&self, r: &mut Ref) -> Result<()> {
        let Some(n) = &r.name else { return Ok(()) };
        r.id = match n.package.as_str() {
            "android" => framework::get()
                .id(&n.ty, &n.name)
                .with_context(|| format!("`{n}` is not a public framework resource"))?,
            p if p.is_empty() || p == self.package => {
                *self.ids.get(&(n.ty.clone(), n.name.clone())).with_context(|| format!("resource `{n}` not found"))?
            }
            p => bail!("unknown package `{p}` in `{n}`"),
        };
        Ok(())
    }

    /// `aapt.pb.ResourceTable`.
    pub fn to_pb(&self) -> Vec<u8> {
        let mut pb = Pb::default();
        pb.msg(2, |p| {
            p.msg(1, |i| {
                i.uint(1, 0x7f);
            })
            .str(2, &self.package);
            for (t, (ty, entries)) in self.types.iter().enumerate() {
                p.msg(3, |tp| {
                    tp.msg(1, |i| {
                        i.uint(1, t as u64 + 1);
                    })
                    .str(2, ty);
                    for (e, (name, defs)) in entries.iter().enumerate() {
                        tp.msg(3, |ep| {
                            ep.msg(1, |i| {
                                i.uint(1, e as u64);
                            })
                            .str(2, name);
                            for d in defs {
                                ep.msg(6, |cv| {
                                    cv.msg(1, |c| d.config.to_pb(c)).msg(2, |v| value_pb(&d.value, v));
                                });
                            }
                        });
                    }
                });
            }
        });
        pb.0
    }
}

fn style_ref(package: &str, name: &str) -> Ref {
    let name = RefName { package: package.into(), ty: "style".into(), name: name.into() };
    Ref { attr: false, name: Some(name), private: false, create: false, id: 0 }
}

/// aapt2's `ParseStyleParentReference`: `@android:style/X`, `android:X`, `@style/X` or `X`.
fn parse_style_parent(s: &str) -> Result<Option<Ref>> {
    let s = trim(s);
    if s.is_empty() {
        return Ok(None);
    }
    let lead = s.starts_with('@') || s.starts_with('?');
    let rest = if lead { &s[1..] } else { s };
    let (private, rest) = rest.strip_prefix('*').map_or((false, rest), |r| (true, r));
    let (package, rest) = match rest.split_once(':') {
        Some((p, r)) if !p.contains('/') => (p, r),
        _ => ("", rest),
    };
    let entry = match rest.split_once('/') {
        Some(("style", e)) if lead || !package.is_empty() => e,
        Some(_) => bail!("invalid parent reference `{s}`"),
        None => rest,
    };
    let mut r = style_ref(package, entry);
    r.private = private;
    Ok(Some(r))
}

fn value_pb(v: &Value, pb: &mut Pb) {
    match v {
        Value::Item(i) => {
            pb.uint(3, matches!(i, Item::Id) as u64).msg(4, |m| i.to_pb(m));
        }
        Value::Style { parent, entries } => {
            pb.msg(5, |c| {
                c.msg(2, |s| {
                    if let Some(p) = parent {
                        s.msg(1, |m| value::ref_pb(p, m));
                    }
                    for (key, val) in entries {
                        s.msg(3, |e| {
                            e.msg(3, |m| value::ref_pb(key, m));
                            if let Pending::Item(i) = val {
                                e.msg(4, |m| i.to_pb(m));
                            }
                        });
                    }
                });
            });
        }
        Value::Array(items) => {
            pb.msg(5, |c| {
                c.msg(4, |a| {
                    for i in items {
                        a.msg(1, |e| {
                            e.msg(3, |m| i.to_pb(m));
                        });
                    }
                });
            });
        }
        Value::Plural(items) => {
            pb.msg(5, |c| {
                c.msg(5, |p| {
                    for (_, arity, i) in items {
                        p.msg(1, |e| {
                            e.uint(3, *arity).msg(4, |m| i.to_pb(m));
                        });
                    }
                });
            });
        }
    }
}
