//! build_docs renders Local Desktop's offline PDF manuals, fully in Rust: Markdown is
//! converted to Typst markup and typeset by the embedded Typst compiler.
//!
//! cargo run --bin build_docs [-- user | developer | callgraph]
//!
//!   user       the user guide and the blog, in three page sizes in one PDF
//!   developer  README, all docs and the blog
//!   callgraph  the Developer Manual with a generated call graph of the code
//!
//! Without a word it builds the first two. The PDFs land in manuals/ (gitignored).

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{anyhow, bail, Context, Result};
use pulldown_cmark::{CodeBlockKind, Event, Options, Parser, Tag, TagEnd};
use regex::{Captures, Regex};
use typst_as_lib::{typst_kit_options::TypstKitFontOptions, TypstEngine};

const REPOSITORY: &str = "https://github.com/localdesktop/localdesktop.github.io";

/// The look of the website (gh-pages/src/css/custom.css) and of the app's setup screen.
const STYLE: &str = r##"
#let (ink, muted, dark, green, paper, soft, line, leaf) = (
  "#0f1c14", "#4f5b62", "#14201a", "#55e06c", "#f1f1f6", "#e4e6ee", "#c3c7d4", "#0a5f2a",
).map(rgb)
#let display = text.with(font: "Michroma", weight: 400, tracking: -.03em)
#let parts = counter("part")

#let lid(active: false, ..cells) = {
  show raw: it => it.text
  block(
    width: 100%, inset: (x: 1em, y: .8em), radius: (top: .45em), sticky: true,
    fill: if active { green } else { dark }, stroke: .1em + green,
    align(left, display(fill: if active { rgb("#06140c") } else { rgb("#f4fff6") }, grid(columns: (1fr, auto), ..cells))),
  )
}

#let cover(title, version, hint) = page(paper: "a4", margin: 0pt, fill: rgb("#cfd2dd"), footer: none, {
  set align(center)
  set block(spacing: 0pt)
  v(1fr)
  image("/assets/ui/bear.svg", width: 6.5cm)
  v(1cm)
  display(size: 32pt)[Local Desktop]
  v(.8cm)
  text(size: 22pt)[#title #version]
  v(1fr)
  if hint != [] {
    set text(size: 19pt)
    context for (i, it) in query(heading.where(level: 1)).enumerate() {
      let width = 21cm - 1.6cm - .8cm * (query(heading.where(level: 1)).len() - i)
      block(width: width, height: 1.55cm, link(it.location(), lid(it.body, str(it.location().page()))))
    }
    block(width: 21cm - 1.6cm, fill: paper, inset: 1.2cm, height: 5cm, hint)
  }
})

#let part(name) = {
  pagebreak(weak: true)
  parts.step()
  heading(level: 1, name)
  context {
    let chapters = selector(heading.where(level: 2)).after(here())
    let next = query(selector(heading.where(level: 1)).after(here())).at(0, default: none)
    show outline.entry: set block(spacing: .95em)
    outline(title: none, indent: 0pt, target: if next == none { chapters } else { chapters.before(next.location()) })
  }
  pagebreak()
}

// A page of the website: in this part if it is there, else in another one, else online.
#let go(to, body) = underline(text(fill: leaf, if not to.starts-with("/") { link(to, body) } else {
  context {
    let hits = query(label(to))
    let near = hits.filter(it => parts.at(it.location()) == parts.get())
    let hit = (near + hits).at(0, default: none)
    link(if hit == none { "https://localdesktop.github.io" + to } else { hit.location() }, body)
  }
}))

#let caption(alt) = text(size: .85em, fill: muted, alt)

// Not taller than a share of the page. In a list or a table, layout() only knows the height of the row.
#let fit(src, alt, width, share) = {
  let full = measure(image(src))
  image(src, alt: alt, width: calc.min(width, page.height * share * (full.width / full.height)))
}

#let shot(src, alt, boxed) = layout(size => {
  let width = calc.min(size.width, measure(image(src)).width)
  align(center, block(breakable: false, {
    box(clip: true, radius: .3em, stroke: if boxed { .12em + ink }, fit(src, alt, width, 47%))
    parbreak()
    caption(alt)
  }))
})

#let steps(..shots) = layout(size => {
  let gap = 1.6em.to-absolute()
  let width = calc.min(13.5em.to-absolute(), size.width)
  let columns = calc.clamp(int((size.width + gap) / (width + gap)), 1, shots.pos().len())
  for row in shots.pos().chunks(columns) {
    align(center, grid(columns: (width,) * row.len(), column-gutter: gap,
      ..row.map(((src, alt)) => block(breakable: false, {
        box(clip: true, radius: .95em, stroke: .23em + ink, fit(src, alt, width, 68%))
        parbreak()
        caption(alt)
      }))
    ))
  }
})

#let note(kind, title, body) = block(
  width: 100%, inset: 1em, radius: .4em,
  fill: if kind == "danger" { rgb("#ffdcd6") } else if kind == "warning" { rgb("#ffeec9") } else { soft },
  {
    block(sticky: true, below: .7em, strong(if title == "" { upper(kind.first()) + kind.slice(1) } else { title }))
    body
  },
)

#set page(fill: paper, footer: context {
  let last(level) = query(selector(heading.where(level: level)).before(here())).at(-1, default: none)
  let (top, chapter) = (last(1), last(2))
  set text(size: .85em, fill: muted)
  grid(columns: (1fr, auto),
    if chapter != none and chapter.location().page() > top.location().page() { link(top.location(), chapter.body) },
    counter(page).display(),
  )
})
#set text(font: ("Saira", "DejaVu Sans Mono"), fill: ink)
#set par(leading: .72em, spacing: 1.15em)
#set list(indent: .3em, spacing: .8em)
#set enum(indent: .3em, spacing: .8em)
#set strong(delta: 200)
#show emph: set text(style: "normal", fill: muted)
#show quote.where(block: true): it => block(stroke: (left: .25em + green), inset: (left: 1em, y: .3em), it.body)

#show heading: it => block(above: 1.7em, below: 1em, sticky: true, text(weight: 600, size: 1.1em, it.body))
#show heading.where(level: 3): it => block(above: 2em, below: 1em, sticky: true, display(size: 1.15em, it.body))
#show heading.where(level: 2): it => { lid(it.body); v(.6em) }
#show heading.where(level: 1): it => { lid(active: true, it.body); v(.6em) }

#set table(
  stroke: (_, y) => (bottom: .07em + line),
  fill: (_, y) => if y == 0 { soft },
  inset: (x: .7em, y: .6em),
)
#show table.cell.where(y: 0): strong

// Code wraps between words, and inside a word only if it's long. Nothing is added that would be copied with it.
#let wrap(it, longest) = {
  show regex("\S+"): word => if word.text.len() <= longest { box(word) } else {
    show regex("\w[-/._=:,]+"): part => part + h(.01pt)
    word
  }
  it
}
#show raw.where(block: false): it => highlight(fill: rgb("#d9dbe4"), top-edge: .95em, bottom-edge: -.25em, wrap(it, 18))
#show raw.where(block: true): it => {
  show raw.line: line => if it.lang != none { line } else {
    set text(fill: rgb("#7d8f96")) if line.text.starts-with("#")
    wrap(line, 30)
  }
  block(width: 100%, inset: 1em, breakable: it.lines.len() > 15, radius: .4em, fill: rgb("#0c1417"), text(fill: rgb("#d6deeb"), it))
}
#set raw(theme: bytes("<plist version=\"1.0\"><dict><key>settings</key><array>" + (
  ("", "#d6deeb"), // the first one is for everything else
  ("comment", "#7d8f96"),
  ("keyword, storage", "#c792ea"),
  ("string", "#addb67"),
  ("constant", "#f78c6c"),
  ("entity.name.function, support.function, support.macro", "#82aaff"),
  ("entity.name, support.type", "#ffcb8b"),
).map(((scope, color)) => "<dict><key>scope</key><string>" + scope + "</string><key>settings</key><dict><key>foreground</key><string>" + color + "</string></dict></dict>").join() + "</array></dict></plist>"))
"##;

// ----------------------------------------------------------------------------
// Typst escaping
// ----------------------------------------------------------------------------

/// Escape a run of text for Typst *markup* context. Quotes stay, for Typst to curl, and
/// the non-breaking hyphen, which Saira doesn't have, becomes a normal one.
fn esc_markup(s: &str) -> String {
    let mut o = String::with_capacity(s.len());
    for c in s.replace('\u{2011}', "-").chars() {
        if c.is_ascii_punctuation() && !matches!(c, '\'' | '"') {
            o.push('\\');
        }
        o.push(c);
    }
    o
}

/// Escape a string for a Typst *string literal* ("...").
fn esc_string(s: &str) -> String {
    s.replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('\r', "")
}

// ----------------------------------------------------------------------------
// Markdown → Typst
// ----------------------------------------------------------------------------

struct MdToTypst<'a> {
    out: String,
    hshift: usize,
    /// Where the page is on the website, the start of its labels.
    page: String,
    base_dir: PathBuf,
    images: &'a mut Images,
    /// Language and text of the current code block
    code: Option<(String, String)>,
    /// Destination and alt text of the current image
    image: Option<(String, String)>,
    /// Text of the current heading
    heading: Option<String>,
    /// Phone screenshots that follow each other, to put side by side
    steps: String,
}

impl MdToTypst<'_> {
    fn push(&mut self, s: &str) {
        self.out.push_str(s);
    }

    fn convert(mut self, md: &str) -> String {
        for ev in Parser::new_ext(md, Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TABLES) {
            self.event(ev);
        }
        self.out
    }

    fn event(&mut self, ev: Event) {
        let in_steps = self.image.is_some()
            || match &ev {
                Event::Text(t) => t.trim().is_empty(),
                Event::SoftBreak | Event::Start(Tag::Image { .. }) => true,
                _ => false,
            };
        if !in_steps && !self.steps.is_empty() {
            let steps = std::mem::take(&mut self.steps);
            self.push(&format!("#steps({steps})"));
        }
        match ev {
            Event::Start(tag) => self.start(tag),
            Event::End(tag) => self.end(tag),
            Event::Text(t) | Event::Code(t) if self.image.is_some() => {
                self.image.as_mut().unwrap().1.push_str(&t)
            }
            Event::Text(t) if self.code.is_some() => self.code.as_mut().unwrap().1.push_str(&t),
            Event::Text(t) => {
                if let Some(heading) = self.heading.as_mut() {
                    heading.push_str(&t);
                }
                self.push(&esc_markup(&t));
            }
            Event::Code(t) => {
                if let Some(heading) = self.heading.as_mut() {
                    heading.push_str(&t);
                }
                self.push(&format!("#raw(\"{}\")", esc_string(&t)));
            }
            Event::SoftBreak => self.push(" "),
            Event::HardBreak => self.push(" \\ "),
            Event::Rule => self.push("\n#line(length: 100%, stroke: 1pt + line)\n\n"),
            Event::Html(html) | Event::InlineHtml(html) => match html.trim() {
                "<kbd>" => self.push("#strong["),
                "</kbd>" => self.push("]"),
                "<!--/note-->" => self.push("]\n\n"),
                html => {
                    if let Some(note) = html.strip_prefix("<!--note ") {
                        let (kind, title) = note.trim_end_matches("-->").split_once(' ').unwrap();
                        self.push(&format!("\n#note(\"{kind}\", \"{}\")[", esc_string(title)));
                    }
                }
            },
            _ => {}
        }
    }

    fn start(&mut self, tag: Tag) {
        match tag {
            Tag::Heading { level, .. } => {
                self.heading = Some(String::new());
                let level = level as usize + self.hshift;
                self.push(&format!("\n#heading(level: {level})["));
            }
            Tag::Strong => self.push("#strong["),
            Tag::Emphasis => self.push("#emph["),
            Tag::Strikethrough => self.push("#strike["),
            Tag::Link { dest_url, .. } => {
                let to = if dest_url.starts_with('#') {
                    format!("{}{dest_url}", self.page)
                } else if let Some(path) = dest_url.strip_prefix("./") {
                    format!("{REPOSITORY}/tree/main/{path}")
                } else {
                    dest_url.to_string()
                };
                self.push(&format!("#go(\"{}\")[", esc_string(&to)));
            }
            Tag::Image { dest_url, .. } => self.image = Some((dest_url.to_string(), String::new())),
            Tag::CodeBlock(kind) => {
                let lang = match kind {
                    CodeBlockKind::Fenced(l) => l.split(' ').next().unwrap_or("").to_string(),
                    CodeBlockKind::Indented => String::new(),
                };
                self.code = Some((lang, String::new()));
            }
            Tag::List(None) => self.push("\n#list("),
            Tag::List(Some(start)) => self.push(&format!("\n#enum(start: {start}, ")),
            Tag::Item | Tag::TableCell => self.push("["),
            Tag::BlockQuote(_) => self.push("\n#quote(block: true)["),
            Tag::Table(columns) => self.push(&format!("\n#table(columns: {}, ", columns.len())),
            Tag::TableHead => self.push("table.header("),
            _ => {}
        }
    }

    fn end(&mut self, tag: TagEnd) {
        match tag {
            TagEnd::Heading(_) => {
                let slug: String = self
                    .heading
                    .take()
                    .unwrap_or_default()
                    .trim()
                    .to_lowercase()
                    .chars()
                    .filter(|c| c.is_alphanumeric() || " -_".contains(*c))
                    .map(|c| if c == ' ' { '-' } else { c })
                    .collect();
                let label = if self.out.contains("#label(") {
                    format!("{}#{slug}", self.page)
                } else {
                    self.page.clone()
                };
                self.push(&format!("]#label(\"{label}\")\n\n"));
            }
            TagEnd::Paragraph => self.push("\n\n"),
            TagEnd::Strong | TagEnd::Emphasis | TagEnd::Strikethrough | TagEnd::Link => {
                self.push("]")
            }
            TagEnd::Image => {
                let (dest, alt) = self.image.take().unwrap();
                let text = esc_string(alt.trim());
                match self.images.embed(&self.base_dir, &dest) {
                    None => self.push(&format!("#go(\"{dest}\")[{}]", esc_markup(&alt))),
                    Some(src) if dest.ends_with("#step") => {
                        self.steps.push_str(&format!("(\"/{src}\", \"{text}\"), "))
                    }
                    Some(src) => {
                        let boxed = dest.ends_with("#boxed");
                        self.push(&format!("\n#shot(\"/{src}\", \"{text}\", {boxed})\n\n"));
                    }
                }
            }
            TagEnd::CodeBlock => {
                let (lang, code) = self.code.take().unwrap();
                if lang == "mermaid" {
                    self.push(&format!("\n#go(\"https://localdesktop.github.io{}\")[See the diagram on the website]\n\n", self.page));
                } else {
                    // Highlighted code can wrap anywhere, so not for commands.
                    let lang = match lang.as_str() {
                        "" | "bash" | "sh" | "text" => "none".to_string(),
                        lang => format!("\"{lang}\""),
                    };
                    let code = esc_string(code.trim_end());
                    self.push(&format!(
                        "\n#raw(\"{code}\", block: true, lang: {lang})\n\n"
                    ));
                }
            }
            TagEnd::List(_) | TagEnd::Table => self.push(")\n\n"),
            TagEnd::TableHead => self.push("), "),
            TagEnd::Item | TagEnd::TableCell => self.push("], "),
            TagEnd::BlockQuote(_) => self.push("]\n\n"),
            _ => {}
        }
    }
}

// ----------------------------------------------------------------------------
// Images
// ----------------------------------------------------------------------------

/// The pictures of a manual as JPEG, by path. SVG isn't here: Typst reads it from the repository.
#[derive(Default)]
struct Images(HashMap<String, Vec<u8>>);

impl Images {
    /// The path for `image()`, or None for a picture that's only online.
    fn embed(&mut self, base_dir: &Path, url: &str) -> Option<String> {
        if url.contains("://") {
            return None;
        }
        let url = url.split('#').next()?;
        let src = match url.strip_prefix('/') {
            Some(path) => repo_root().join("gh-pages/static").join(path),
            None => base_dir.join(url),
        };
        let name = src.strip_prefix(repo_root()).ok()?.display().to_string();
        if name.ends_with(".svg") {
            return Some(name);
        }
        let name = name + ".jpg";
        self.0
            .entry(name.clone())
            .or_insert_with(|| jpeg(&src).unwrap_or_else(|e| panic!("{}: {e}", src.display())));
        Some(name)
    }
}

fn jpeg(src: &Path) -> Result<Vec<u8>> {
    let mut img = image::open(src)?;
    if img.width().max(img.height()) > 1400 {
        img = img.resize(1400, 1400, image::imageops::FilterType::Lanczos3);
    }
    let paper = image::Rgba([0xf1, 0xf1, 0xf6, 0xff]);
    let mut flat = image::RgbaImage::from_pixel(img.width(), img.height(), paper);
    image::imageops::overlay(&mut flat, &img, 0, 0);
    let mut out = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 88)
        .encode_image(&image::DynamicImage::from(flat).to_rgb8())?;
    Ok(out)
}

// ----------------------------------------------------------------------------
// Source cleaning (frontmatter, admonitions, emoji)
// ----------------------------------------------------------------------------

/// The page as Markdown for `MdToTypst`, with its title as the first heading.
fn clean_markdown(path: &Path) -> Result<String> {
    let raw = fs::read_to_string(path).with_context(|| format!("read {}", path.display()))?;
    let (title, body) = split_frontmatter(&raw);

    let mut out = title.map_or(String::new(), |title| format!("# {title}\n\n"));
    if path.parent().is_some_and(|dir| dir.ends_with("blog")) {
        let name = path.file_name().unwrap().to_string_lossy();
        out.push_str(&format!("*{}*\n\n", &name[..10]));
    }
    let img = Regex::new(r#"<img\s[^>]*src="([^"]+)"[^>]*alt="([^"]*)"[^>]*>"#).unwrap();
    out.push_str(&img.replace_all(&body, "![$2]($1#step)"));

    // A code block, which stays as it is, or a ::: line, or emoji.
    let special = Regex::new(
        r"(?ms)^ *```.*?^ *```$|^( *):::(\w*) *\[?(.*?)\]?$| ?[\u{1F000}-\u{1FAFF}\u{2300}-\u{23FF}\u{2600}-\u{27BF}\u{2B00}-\u{2BFF}\u{FE0F}\u{200D}]+",
    )
    .unwrap();
    let out = special.replace_all(&out, |found: &Captures| match found.get(2) {
        None if found[0].ends_with("```") => found[0].to_string(),
        None => String::new(),
        Some(kind) if kind.is_empty() => format!("\n{}<!--/note-->\n\n", &found[1]),
        Some(kind) => format!(
            "\n{}<!--note {} {}-->\n\n",
            &found[1],
            kind.as_str(),
            &found[3]
        ),
    });
    Ok(out.into_owned())
}

fn split_frontmatter(text: &str) -> (Option<String>, String) {
    if let Some(rest) = text.strip_prefix("---") {
        if let Some(end) = rest.find("\n---") {
            let fm = &rest[..end];
            let body = rest[end + 4..].trim_start_matches('\n').to_string();
            let title = fm.lines().find_map(|l| {
                l.strip_prefix("title:")
                    .map(|t| t.trim().trim_matches(['"', '\'']).to_string())
            });
            return (title, body);
        }
    }
    (None, text.to_string())
}

fn repo_root() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR"))
}

// ----------------------------------------------------------------------------
// Call graph, Rust source aware
// ----------------------------------------------------------------------------

mod rustsrc {
    //! Walks a lexical, intra-crate call graph.

    use std::collections::HashMap;
    use std::fs;

    use anyhow::{Context, Result};
    use regex::{Captures, Regex};

    use super::{esc_markup, esc_string, files, repo_root};

    /// The source with spaces for comments, strings and chars, so that every brace and
    /// name left in it is code. Offsets stay the same.
    fn blank(src: &str) -> String {
        Regex::new(
            r###"(?s)//[^\n]*|/\*.*?\*/|b?r"[^"]*"|b?r#".*?"#|b?r##".*?"##|b?"(?:[^"\\]|\\.)*"|'(?:[^'\\]|\\.[^']*)'"###,
        )
        .unwrap()
        .replace_all(src, |found: &Captures| -> String {
            let blank = |b| if b == b'\n' { '\n' } else { ' ' };
            found[0].bytes().map(blank).collect()
        })
        .into_owned()
    }

    /// Index just past the `}` closing the first `{` at or after `start`, in blanked code.
    fn match_body(code: &str, start: usize) -> Option<usize> {
        let mut depth = 0;
        for (i, b) in code.bytes().enumerate().skip(start) {
            if b == b'{' {
                depth += 1;
            } else if b == b'}' {
                depth -= 1;
                if depth == 0 {
                    return Some(i + 1);
                }
            }
        }
        None
    }

    /// Walk back over contiguous attribute / doc-comment lines above `decl`.
    fn expand_back(src: &str, decl: usize) -> usize {
        let mut start = src[..decl].rfind('\n').map_or(0, |i| i + 1);
        while start > 0 {
            let above = src[..start - 1].rfind('\n').map_or(0, |i| i + 1);
            let line = src[above..start].trim();
            if !line.starts_with("#[") && !line.starts_with("///") {
                break;
            }
            start = above;
        }
        start
    }

    struct Seed {
        label: &'static str,
        file: &'static str,
        func: &'static str,
        roots: &'static [&'static str],
        max_depth: usize,
    }

    const SEEDS: &[Seed] = &[
        Seed {
            label: "android_main: the one entry point",
            file: "src/android/main.rs",
            func: "android_main",
            roots: &["src/android", "src/core"],
            max_depth: 4,
        },
        Seed {
            label: "build: the cargo apk build path",
            file: "apk/src/main.rs",
            func: "build",
            roots: &["apk/src"],
            max_depth: 3,
        },
    ];

    const MAX_NODES: usize = 60;

    struct Def {
        name: String,
        owner: Option<String>,
        file: String,
        text: String,
        /// What's between the braces, blanked
        body: String,
    }

    type Index = HashMap<String, Vec<Def>>;

    fn owner_from_header(header: &str) -> Option<String> {
        // strip one level of generics
        let header = Regex::new(r"<[^<>]*>").unwrap().replace_all(header, "");
        let owner = Regex::new(r"^(?:.* for |impl|trait)\W*([A-Za-z_]\w*)").unwrap();
        Some(owner.captures(&header)?[1].to_string())
    }

    fn build_index(roots: &[&str]) -> Result<Index> {
        let mut index = Index::new();
        let impl_re = Regex::new(r"\b(?:impl|trait)\b[^\n{;]*").unwrap();
        let fn_re = Regex::new(r"\bfn\s+([A-Za-z_]\w*)[^{;]*\{").unwrap();
        for path in files(roots, "rs")? {
            let src = fs::read_to_string(&path)?;
            let code = blank(&src);
            let owners: Vec<_> = impl_re
                .find_iter(&code)
                .filter_map(|m| {
                    Some((
                        m.start()..match_body(&code, m.start())?,
                        owner_from_header(m.as_str()),
                    ))
                })
                .collect();
            for found in fn_re.captures_iter(&code) {
                let decl = found.get(0).unwrap();
                let Some(end) = match_body(&code, decl.start()) else {
                    continue;
                };
                let owner = owners
                    .iter()
                    .rfind(|(range, _)| range.contains(&decl.start()));
                index.entry(found[1].to_string()).or_default().push(Def {
                    name: found[1].to_string(),
                    owner: owner.and_then(|(_, owner)| owner.clone()),
                    file: path.strip_prefix(repo_root())?.display().to_string(),
                    text: src[expand_back(&src, decl.start())..end].to_string(),
                    body: code[decl.end()..end].to_string(),
                });
            }
        }
        Ok(index)
    }

    fn resolve<'a>(
        name: &str,
        owner: Option<&str>,
        caller: &Def,
        index: &'a Index,
    ) -> Option<&'a Def> {
        let candidates = index.get(name)?;
        let owner = match owner {
            Some("Self") => caller.owner.as_deref(),
            owner => owner,
        };
        candidates
            .iter()
            .find(|d| owner.is_some() && d.owner.as_deref() == owner)
            .or_else(|| candidates.iter().find(|d| d.file == caller.file))
            .or_else(|| candidates.first())
    }

    fn display(d: &Def) -> String {
        match &d.owner {
            Some(o) => format!("{o}::{}", d.name),
            None => d.name.clone(),
        }
    }

    /// Emit the entire call-graph section as Typst markup.
    pub fn callgraph_typst() -> Result<String> {
        let mut out = String::new();
        for seed in SEEDS {
            let index = build_index(seed.roots)?;
            let root = index
                .get(seed.func)
                .and_then(|v| v.iter().find(|d| d.file == seed.file))
                .with_context(|| format!("`fn {}` not found in {}", seed.func, seed.file))?;
            let mut order = Vec::new();
            walk(root, 0, None, seed.max_depth, &index, &mut order);

            out.push_str(&format!(
                "#pagebreak(weak: true)\n== {}\n\n",
                esc_markup(seed.label)
            ));
            out.push_str(&format!(
                "#emph[Auto-generated by walking the call graph from #raw(\"{}\") to depth {} over {}. Lexical and intra-crate: trait/dyn dispatch is invisible, same-name methods are resolved heuristically, external calls omitted. {} functions reached{}.]\n\n",
                esc_string(&display(root)),
                seed.max_depth,
                esc_markup(&seed.roots.join(", ")),
                order.len(),
                if order.len() == MAX_NODES { ", stopped at the node cap" } else { "" }
            ));
            for (def, depth, caller) in order {
                let crumb = match caller {
                    None => "entry point".to_string(),
                    Some(c) => format!("depth {depth}, called by {}", display(c)),
                };
                out.push_str(&format!(
                    "#heading(level: 3, outlined: false)[#raw(\"{}\")]\n\n",
                    esc_string(&display(def))
                ));
                out.push_str(&format!(
                    "#emph[{}] · #raw(\"{}\")\n\n",
                    esc_markup(&crumb),
                    esc_string(&def.file)
                ));
                out.push_str(&format!(
                    "#raw(\"{}\", block: true, lang: \"rust\")\n\n",
                    esc_string(def.text.trim_end())
                ));
            }
        }
        Ok(out)
    }

    /// Depth first, every function once, with its depth and its first caller.
    fn walk<'a>(
        def: &'a Def,
        depth: usize,
        caller: Option<&'a Def>,
        max_depth: usize,
        index: &'a Index,
        order: &mut Vec<(&'a Def, usize, Option<&'a Def>)>,
    ) {
        if order.len() == MAX_NODES || order.iter().any(|(seen, ..)| std::ptr::eq(*seen, def)) {
            return;
        }
        order.push((def, depth, caller));
        if depth == max_depth {
            return;
        }
        let call =
            Regex::new(r"(?:(\w+)\s*::\s*)?([A-Za-z_]\w*)\s*(?:::\s*<[^>]*>)?\s*\(").unwrap();
        for found in call.captures_iter(&def.body) {
            let owner = found.get(1).map(|m| m.as_str());
            if let Some(callee) = resolve(&found[2], owner, def, index) {
                walk(callee, depth + 1, Some(def), max_depth, index, order);
            }
        }
    }
}

// ----------------------------------------------------------------------------
// Document assembly
// ----------------------------------------------------------------------------

/// The files with this extension in these folders and the ones inside them, by path.
fn files(dirs: &[&str], ext: &str) -> Result<Vec<PathBuf>> {
    let mut found = Vec::new();
    let mut folders: Vec<_> = dirs.iter().map(|dir| repo_root().join(dir)).collect();
    while let Some(folder) = folders.pop() {
        for entry in fs::read_dir(&folder).with_context(|| folder.display().to_string())? {
            let path = entry?.path();
            if path.is_dir() {
                folders.push(path);
            } else if path.extension().is_some_and(|e| e == ext) {
                found.push(path);
            }
        }
    }
    found.sort();
    Ok(found)
}

/// Where a page is on the website: /docs/user/getting-started, /blog/2026/02/28/anyone-can-code
fn site_path(file: &Path) -> String {
    let path = file.strip_prefix(repo_root().join("gh-pages"));
    let path = format!(
        "/{}",
        path.unwrap_or(Path::new("readme"))
            .with_extension("")
            .display()
    );
    let path = Regex::new(r"(\d{4})-(\d\d)-(\d\d)-")
        .unwrap()
        .replace(&path, "$1/$2/$3/");
    Regex::new(r"/\d\d-")
        .unwrap()
        .replace(&path, "/")
        .into_owned()
}

/// Every file as a chapter (`hshift` 1) or a section (2), starting on a new page.
fn typst(files: &[PathBuf], hshift: usize, images: &mut Images) -> Result<String> {
    let mut out = String::new();
    for file in files {
        out.push_str(&markdown(&clean_markdown(file)?, file, hshift, images));
    }
    Ok(out)
}

fn markdown(md: &str, file: &Path, hshift: usize, images: &mut Images) -> String {
    let converter = MdToTypst {
        out: String::new(),
        hshift,
        page: site_path(file),
        base_dir: file.parent().unwrap().to_path_buf(),
        images,
        code: None,
        image: None,
        heading: None,
        steps: String::new(),
    };
    converter.convert(md) + "\n#pagebreak(weak: true)\n"
}

/// The user guide and the blog.
fn user_text(images: &mut Images) -> Result<String> {
    let docs = files(&["gh-pages/docs/user"], "md")?;
    let mut posts = files(&["gh-pages/blog"], "md")?;
    posts.reverse(); // newest first
    Ok(typst(&docs, 1, images)? + "#heading(level: 2)[News]\n" + &typst(&posts, 2, images)?)
}

// All equally wide, since PDF readers use one zoom for the whole document.
const A4: &str =
    "#set page(paper: \"a4\", margin: (x: 2.4cm, y: 2.2cm))\n#set text(size: 10.5pt)\n";
const FOLDABLE: &str = "#set page(width: 210mm, height: 242mm, margin: (x: 14.5mm, top: 13mm, bottom: 21mm))\n#set text(size: 14.5pt)\n";
const PHONE: &str = "#set page(width: 210mm, height: 455mm, margin: (x: 13mm, top: 14.5mm, bottom: 32mm))\n#set text(size: 26pt)\n";

fn user_manual() -> Result<()> {
    let mut images = Images::default();
    let text = user_text(&mut images)?;
    let sizes = format!(
        "{A4}#part[Desktop and tablet]{text}\
         {FOLDABLE}#part[Foldable]{text}\
         {PHONE}#part[Phone]{text}"
    );
    render("User Manual", "", &sizes, images)
}

fn developer_manual(callgraph: bool) -> Result<()> {
    let mut images = Images::default();
    let docs = files(&["gh-pages/docs/developer"], "md")?;
    let readme = typst(&[repo_root().join("README.md")], 1, &mut images)?;
    let docs = typst(&docs, 1, &mut images)?;
    let user = user_text(&mut images)?;
    let code = if callgraph {
        format!("#part[Code]{}", rustsrc::callgraph_typst()?)
    } else {
        String::new()
    };
    let hint = "Everything on localdesktop.github.io, and a walk through the code.";
    let parts = format!(
        "{A4}#part[Readme]{readme}#part[Developer manual]{docs}{code}#part[User manual]{user}"
    );
    render("Developer Manual", hint, &parts, images)
}

fn render(title: &str, hint: &str, parts: &str, images: Images) -> Result<()> {
    let version = env!("CARGO_PKG_VERSION");
    let source = format!(
        "{STYLE}#set document(title: \"Local Desktop {title}\")\n#cover[{title}][v{version}][{hint}]\n{parts}"
    );
    // Keep the generated Typst for debugging.
    fs::create_dir_all(repo_root().join("build/docs"))?;
    fs::write(repo_root().join("build/docs/last.typ"), &source)?;

    let ui = repo_root().join("assets/ui");
    let fonts = ["michroma.ttf", "saira-regular.ttf", "saira-semibold.ttf"]
        .iter()
        .map(|font| fs::read(ui.join(font)))
        .collect::<std::io::Result<Vec<_>>>()?;
    let engine = TypstEngine::builder()
        .main_file(source)
        .fonts(fonts)
        .search_fonts_with(TypstKitFontOptions::new().include_system_fonts(false))
        .with_static_file_resolver(
            images
                .0
                .iter()
                .map(|(path, bytes)| (path.as_str(), bytes.clone())),
        )
        .with_file_system_resolver(repo_root())
        .build();
    let doc = engine
        .compile()
        .output
        .map_err(|e| anyhow!("typst compile: {e:?}"))?;
    let pdf = typst_pdf::pdf(&doc, &Default::default()).map_err(|e| anyhow!("pdf: {e:?}"))?;

    let name = format!("Local-Desktop-v{version}-{}.pdf", title.replace(' ', "-"));
    let out = repo_root().join("manuals").join(name);
    fs::create_dir_all(repo_root().join("manuals"))?;
    fs::write(&out, &pdf)?;
    println!("Wrote {} ({} KB)", out.display(), pdf.len() / 1024);
    Ok(())
}

fn main() -> Result<()> {
    match std::env::args().nth(1).as_deref() {
        None => {
            user_manual()?;
            developer_manual(false)
        }
        Some("user") => user_manual(),
        Some("developer") => developer_manual(false),
        Some("callgraph") => developer_manual(true),
        Some(other) => bail!("Unknown manual {other}: pick user, developer or callgraph"),
    }
}
