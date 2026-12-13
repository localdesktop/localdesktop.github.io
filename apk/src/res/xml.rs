use std::collections::{BTreeMap, BTreeSet, HashMap};

use anyhow::{bail, Context, Result};

use super::arsc::string_pool;
use super::framework;
use super::pb::Pb;
use super::value::{self, fmt, is_space, parse_reference, Item, Ref, StrBuilder};

pub const ANDROID: &str = "http://schemas.android.com/apk/res/android";
const TOOLS: &str = "http://schemas.android.com/tools";
const AAPT: &str = "http://schemas.android.com/aapt";
const ID_ATTR: u32 = 0x010100d0;

pub struct Attr {
    pub ns: String,
    pub name: String,
    pub raw: String,
    pub id: Option<u32>,
    pub value: Option<Item>,
    /// The string stored for an attribute without a typed value.
    pub text: String,
}

pub struct Elem {
    pub line: u32,
    pub ns: String,
    pub name: String,
    pub ns_decls: Vec<(String, String)>,
    pub attrs: Vec<Attr>,
    pub children: Vec<Node>,
}

pub enum Node {
    Elem(Elem),
    Text { raw: String, text: String, line: u32 },
}

pub fn parse(text: &str) -> Result<Elem> {
    let opts = roxmltree::ParsingOptions { allow_dtd: true, ..Default::default() };
    let doc = roxmltree::Document::parse_with_options(text, opts)?;
    elem(&doc, doc.root_element(), &[])
}

fn elem(doc: &roxmltree::Document, node: roxmltree::Node, outer: &[(String, String)]) -> Result<Elem> {
    let line = doc.text_pos_at(node.range().start).row;
    let tag = node.tag_name();
    if tag.namespace() == Some(AAPT) {
        bail!("line {line}: inline <aapt:{}> resources are not supported", tag.name());
    }
    let scope: Vec<(String, String)> = node
        .namespaces()
        .filter(|n| n.name() != Some("xml") && n.uri() != TOOLS)
        .map(|n| (n.name().unwrap_or_default().to_string(), n.uri().to_string()))
        .collect();
    let mut e = Elem {
        line,
        ns: tag.namespace().unwrap_or_default().into(),
        name: tag.name().into(),
        ns_decls: scope.iter().filter(|n| !outer.contains(n)).cloned().collect(),
        attrs: node
            .attributes()
            .filter(|a| a.namespace() != Some(TOOLS))
            .map(|a| Attr {
                ns: a.namespace().unwrap_or_default().into(),
                name: a.name().into(),
                raw: a.value().into(),
                id: None,
                value: None,
                text: String::new(),
            })
            .collect(),
        children: vec![],
    };
    for c in node.children() {
        if c.is_element() {
            e.children.push(Node::Elem(elem(doc, c, &scope)?));
        } else if let Some(t) = c.text().filter(|t| c.is_text() && !t.chars().all(is_space)) {
            let line = doc.text_pos_at(c.range().start).row;
            e.children.push(Node::Text { raw: t.into(), text: String::new(), line });
        }
    }
    Ok(e)
}

/// The names of `@+id/name` references.
pub fn new_ids(e: &Elem) -> Vec<String> {
    let mut out = vec![];
    fn walk(e: &Elem, out: &mut Vec<String>) {
        for a in &e.attrs {
            if let Some(Ref { create: true, name: Some(n), .. }) = parse_reference(&a.raw) {
                out.push(n.name);
            }
        }
        for c in &e.children {
            if let Node::Elem(c) = c {
                walk(c, out);
            }
        }
    }
    walk(e, &mut out);
    out
}

/// Sets an attribute, replacing an existing one.
pub fn set_attr(e: &mut Elem, ns: &str, name: &str, raw: &str) {
    e.attrs.retain(|a| !(a.ns == ns && a.name == name));
    let a = Attr { ns: ns.into(), name: name.into(), raw: raw.into(), id: None, value: None, text: String::new() };
    e.attrs.push(a);
}

/// Types attribute values with the framework attribute formats and resolves references.
pub fn link(e: &mut Elem, resolve: &dyn Fn(&mut Ref) -> Result<()>) -> Result<()> {
    let line = e.line;
    for a in &mut e.attrs {
        let ctx = format!("line {line}: attribute {}{}", if a.ns == ANDROID { "android:" } else { "" }, a.name);
        if a.ns == ANDROID {
            let attr = framework::get().attr(&a.name).with_context(|| format!("{ctx}: not found"))?;
            a.id = Some(attr.id);
            a.value = value::parse_for_attr(&a.raw, attr);
            if a.value.is_none() && attr.format & fmt::STRING == 0 {
                bail!("{ctx}: `{}` is incompatible with its format", a.raw);
            }
        } else if a.ns == "http://schemas.android.com/apk/res-auto" || a.ns.starts_with("http://schemas.android.com/apk/res/") {
            bail!("{ctx}: custom attributes are not supported");
        } else {
            a.value = parse_reference(&a.raw).map(Item::Ref);
        }
        match &mut a.value {
            Some(Item::Ref(r)) => resolve(r).context(ctx)?,
            Some(_) => {}
            None => a.text = StrBuilder::process(&a.raw, true).context(ctx)?,
        }
    }
    e.attrs.sort_by(|a, b| match (a.id, b.id) {
        (Some(x), Some(y)) => x.cmp(&y),
        (Some(_), None) => std::cmp::Ordering::Less,
        (None, Some(_)) => std::cmp::Ordering::Greater,
        (None, None) => (&a.ns, &a.name).cmp(&(&b.ns, &b.name)),
    });
    for c in &mut e.children {
        match c {
            Node::Elem(c) => link(c, resolve)?,
            Node::Text { raw, text, .. } => {
                let mut t = value::trim(raw).to_string();
                if raw.starts_with(is_space) {
                    t.insert(0, ' ');
                }
                if raw.ends_with(is_space) {
                    t.push(' ');
                }
                *text = t;
            }
        }
    }
    Ok(())
}

struct Strings {
    ids: BTreeMap<u32, String>,
    plain: BTreeSet<String>,
}

impl Strings {
    fn collect(&mut self, e: &Elem) {
        for (p, u) in &e.ns_decls {
            self.plain.extend([p.clone(), u.clone()]);
        }
        if !e.ns.is_empty() {
            self.plain.insert(e.ns.clone());
        }
        self.plain.insert(e.name.clone());
        for a in &e.attrs {
            if !a.ns.is_empty() {
                self.plain.insert(a.ns.clone());
            }
            match a.id {
                Some(id) => {
                    self.ids.insert(id, a.name.clone());
                }
                None => {
                    self.plain.insert(a.name.clone());
                }
            }
            if a.value.is_none() {
                self.plain.insert(a.text.clone());
            }
        }
        for c in &e.children {
            match c {
                Node::Elem(c) => self.collect(c),
                Node::Text { text, .. } => {
                    self.plain.insert(text.clone());
                }
            }
        }
    }
}

struct Writer {
    out: Vec<u8>,
    index: HashMap<String, u32>,
    id_index: HashMap<u32, u32>,
}

impl Writer {
    fn u32(&mut self, v: u32) {
        self.out.extend_from_slice(&v.to_le_bytes());
    }

    fn u16(&mut self, v: u16) {
        self.out.extend_from_slice(&v.to_le_bytes());
    }

    fn s(&self, s: &str) -> u32 {
        self.index[s]
    }

    fn ns(&self, s: &str) -> u32 {
        if s.is_empty() {
            u32::MAX
        } else {
            self.s(s)
        }
    }

    fn node(&mut self, ty: u16, size: u32, line: u32) {
        self.u16(ty);
        self.u16(16);
        self.u32(size);
        self.u32(line);
        self.u32(u32::MAX);
    }

    fn elem(&mut self, e: &Elem) {
        for (p, u) in &e.ns_decls {
            self.node(0x0100, 24, e.line);
            self.u32(self.s(p));
            self.u32(self.s(u));
        }
        self.node(0x0102, 36 + 20 * e.attrs.len() as u32, e.line);
        self.u32(self.ns(&e.ns));
        self.u32(self.s(&e.name));
        self.u16(20);
        self.u16(20);
        self.u16(e.attrs.len() as u16);
        let index = |f: &dyn Fn(&Attr) -> bool| e.attrs.iter().position(f).map_or(0, |i| i as u16 + 1);
        self.u16(index(&|a| a.id == Some(ID_ATTR)));
        self.u16(index(&|a| a.ns.is_empty() && a.name == "class"));
        self.u16(index(&|a| a.ns.is_empty() && a.name == "style"));
        for a in &e.attrs {
            self.u32(self.ns(&a.ns));
            self.u32(match a.id {
                Some(id) => self.id_index[&id],
                None => self.s(&a.name),
            });
            let (raw, t, d) = match &a.value {
                Some(i) => {
                    let (t, d) = i.res_value(&mut |_| unreachable!());
                    (u32::MAX, t, d)
                }
                None => (self.s(&a.text), value::ty::STRING, self.s(&a.text)),
            };
            self.u32(raw);
            self.u16(8);
            self.out.extend_from_slice(&[0, t]);
            self.u32(d);
        }
        for c in &e.children {
            match c {
                Node::Elem(c) => self.elem(c),
                Node::Text { text, line, .. } => {
                    self.node(0x0104, 28, *line);
                    self.u32(self.s(text));
                    self.out.extend_from_slice(&[0; 8]);
                }
            }
        }
        self.node(0x0103, 24, e.line);
        self.u32(self.ns(&e.ns));
        self.u32(self.s(&e.name));
        for (p, u) in e.ns_decls.iter().rev() {
            self.node(0x0101, 24, e.line);
            self.u32(self.s(p));
            self.u32(self.s(u));
        }
    }
}

/// Binary XML (`ResXMLTree`) of a linked tree.
pub fn to_axml(root: &Elem, utf16: bool) -> Vec<u8> {
    let mut strings = Strings { ids: BTreeMap::new(), plain: BTreeSet::new() };
    strings.collect(root);
    let all: Vec<String> = strings.ids.values().chain(&strings.plain).cloned().collect();
    let n = strings.ids.len() as u32;
    let mut w = Writer {
        out: vec![],
        index: strings.plain.iter().enumerate().map(|(i, s)| (s.clone(), n + i as u32)).collect(),
        id_index: strings.ids.keys().enumerate().map(|(i, id)| (*id, i as u32)).collect(),
    };
    w.out.extend(string_pool(&all, &[], !utf16));
    w.u16(0x0180);
    w.u16(8);
    w.u32(8 + 4 * n);
    strings.ids.keys().for_each(|id| w.u32(*id));
    w.elem(root);
    let mut out = vec![];
    out.extend_from_slice(&3u16.to_le_bytes());
    out.extend_from_slice(&8u16.to_le_bytes());
    out.extend_from_slice(&(8 + w.out.len() as u32).to_le_bytes());
    out.extend(w.out);
    out
}

fn elem_pb(e: &Elem, pb: &mut Pb) {
    let line = |pb: &mut Pb, field, line: u32| {
        pb.msg(field, |s| {
            s.uint(1, line as u64);
        });
    };
    pb.msg(1, |x| {
        for (p, u) in &e.ns_decls {
            x.msg(1, |n| {
                n.str(1, p).str(2, u);
                line(n, 3, e.line);
            });
        }
        x.str(2, &e.ns).str(3, &e.name);
        for a in &e.attrs {
            x.msg(4, |m| {
                m.str(1, &a.ns).str(2, &a.name).str(3, &a.raw);
                line(m, 4, e.line);
                m.uint(5, a.id.unwrap_or(0) as u64);
                if let Some(i) = &a.value {
                    m.msg(6, |m| i.to_pb(m));
                }
            });
        }
        for c in &e.children {
            x.msg(5, |m| match c {
                Node::Elem(c) => elem_pb(c, m),
                Node::Text { raw, line: l, .. } => {
                    m.str(2, raw);
                    line(m, 3, *l);
                }
            });
        }
    });
    line(pb, 3, e.line);
}

/// Protobuf `aapt.pb.XmlNode` of a linked tree.
pub fn to_pb(root: &Elem) -> Vec<u8> {
    let mut pb = Pb::default();
    elem_pb(root, &mut pb);
    pb.0
}
