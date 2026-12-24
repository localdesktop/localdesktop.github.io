use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};

use super::config::Config;
use super::framework;
use super::pb::Pb;
use super::value::{trim, unescape, Item, Ref};
use super::xml::{self, Elem};

pub struct Def {
    pub config: Config,
    /// An `Item::Str` or an `Item::File`.
    pub value: Item,
    source: String,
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
    "anim", "animator", "color", "drawable", "font", "interpolator", "layout", "menu", "mipmap", "navigation",
    "transition", "xml",
];

fn sorted_dir(dir: &Path) -> Result<Vec<(String, PathBuf)>> {
    let mut out = vec![];
    for e in std::fs::read_dir(dir).with_context(|| format!("reading {}", dir.display()))? {
        let e = e?;
        let name = e.file_name().to_string_lossy().into_owned();
        // .DS_Store, editor backups.
        if !name.starts_with('.') && !name.ends_with('~') {
            out.push((name, e.path()));
        }
    }
    out.sort();
    Ok(out)
}

impl Table {
    pub fn load(res_dir: &Path, package: &str) -> Result<Table> {
        let mut t = Table { package: package.into(), types: BTreeMap::new(), files: vec![], ids: HashMap::new() };
        for (dir_name, dir) in sorted_dir(res_dir)? {
            let (ty, qualifiers) = dir_name.split_once('-').unwrap_or((&dir_name, ""));
            let config = Config::parse(qualifiers).with_context(|| format!("res/{dir_name}"))?;
            if ty != "values" && !FILE_TYPES.contains(&ty) {
                bail!("res/{dir_name}: the resource directory `{ty}` is not supported");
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
        for (i, (ty, entries)) in t.types.iter().enumerate() {
            for (e, name) in entries.keys().enumerate() {
                t.ids.insert((ty.clone(), name.clone()), 0x7f00_0000 | ((i as u32 + 1) << 16) | e as u32);
            }
        }
        Ok(t)
    }

    fn add(&mut self, ty: &str, name: &str, config: Config, value: Item, source: &str) -> Result<()> {
        let defs = self.types.entry(ty.into()).or_default().entry(name.into()).or_default();
        if let Some(d) = defs.iter().find(|d| d.config == config) {
            bail!("duplicate value for {ty}/{name}, also defined in {}", d.source);
        }
        defs.push(Def { config, value, source: source.into() });
        Ok(())
    }

    fn load_file(&mut self, ty: &str, config: Config, file_name: &str, src: PathBuf, path: String) -> Result<()> {
        let (name, ext) = file_name.split_once('.').unwrap_or((file_name, ""));
        let (kind, xml) = match ext {
            "9.png" => bail!("nine-patch images are not supported"),
            "xml" => (3, Some(xml::parse(&std::fs::read_to_string(&src)?)?)),
            "png" => (1, None),
            _ => (0, None),
        };
        self.add(ty, name, config, Item::File(path.clone(), kind), &path)?;
        self.files.push(File { path, src, xml });
        Ok(())
    }

    fn load_values(&mut self, path: &Path, config: Config, source: &str) -> Result<()> {
        let text = std::fs::read_to_string(path)?;
        let doc = roxmltree::Document::parse(&text)?;
        for el in doc.root_element().children().filter(|n| n.is_element()) {
            let line = doc.text_pos_at(el.range().start).row;
            self.load_string(el, config, source).with_context(|| format!("line {line}"))?;
        }
        Ok(())
    }

    fn load_string(&mut self, el: roxmltree::Node, config: Config, source: &str) -> Result<()> {
        let tag = el.tag_name().name();
        if tag != "string" || el.children().any(|c| c.is_element()) {
            bail!("<{tag}>: only <string> resources without markup are supported");
        }
        let name = el.attribute("name").context("<string> without a name")?;
        let raw: String = el.children().filter(|c| c.is_text()).filter_map(|c| c.text()).collect();
        let raw = trim(&raw);
        if raw.starts_with(['@', '?']) {
            bail!("references in strings are not supported (write \\{raw} for the text itself)");
        }
        self.add("string", name, config, Item::Str(unescape(raw, false)?), source)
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
                                    cv.msg(1, |c| d.config.to_pb(c)).msg(2, |v| {
                                        v.msg(4, |m| d.value.to_pb(m));
                                    });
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
