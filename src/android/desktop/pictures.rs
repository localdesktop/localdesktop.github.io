//! The pictures of apps and kinds of files: ours, and those of the icon themes in Linux.

use std::{
    collections::HashMap,
    fs,
    io::{BufRead, Seek},
    path::{Path, PathBuf},
    sync::{
        mpsc::{channel, Sender},
        Arc, Mutex, PoisonError,
    },
    thread,
};

use egui::{
    emath::GuiRounding, pos2, Align2, Color32, ColorImage, Context, FontId, Id, Painter, Rect,
    TextureHandle, TextureOptions, Vec2,
};
use image::{metadata::Orientation, DynamicImage, ImageDecoder, ImageReader};

use super::shell::{icons, theme};
use crate::{android::proot::account, core::config::arch_fs_root};

/// The colors of its tile from top to bottom, and what is on it. The blue ones become the accent.
const OURS: [(&str, [&str; 2], &str); 4] = [
    (
        "applications",
        ["#fcfcfd", "#d3d8de"],
        r##"<path d="M19 19h.01M32 19h.01M45 19h.01M19 32h.01M32 32h.01M45 32h.01M19 45h.01M32 45h.01M45 45h.01" stroke="#565e69" stroke-width="9" stroke-linecap="round"/>"##,
    ),
    (
        "files",
        ACCENT,
        r##"<path d="M13 21.5a4 4 0 0 1 4-4h9a4 4 0 0 1 2.8 1.1l3.2 2.9h15a4 4 0 0 1 4 4V40H13z" fill="#fff" opacity=".55"/><rect x="13" y="25.5" width="38" height="22" rx="4" fill="#fff"/>"##,
    ),
    (
        "settings",
        ["#a9b1ba", "#666f7a"],
        r##"<path d="M29.3 18.8L29.7 14.2L34.3 14.2L34.7 18.8L39.5 20.7L43 17.7L46.3 21L43.3 24.5L45.2 29.3L49.8 29.7L49.8 34.3L45.2 34.7L43.3 39.5L46.3 43L43 46.3L39.5 43.3L34.7 45.2L34.3 49.8L29.7 49.8L29.3 45.2L24.5 43.3L21 46.3L17.7 43L20.7 39.5L18.8 34.7L14.2 34.3L14.2 29.7L18.8 29.3L20.7 24.5L17.7 21L21 17.7L24.5 20.7zM25.5 32a6.5 6.5 0 1 0 13 0a6.5 6.5 0 1 0-13 0z" fill="#fff" stroke="#fff" stroke-width="2" stroke-linejoin="round"/>"##,
    ),
    (
        "terminal",
        ["#50565f", "#202328"],
        r##"<path d="M17.5 22.5l9.5 9-9.5 9M32 41.5h14.5" fill="none" stroke="#fff" stroke-width="4.5" stroke-linecap="round" stroke-linejoin="round"/>"##,
    ),
];
/// The name with our bear as its picture.
pub const OURSELVES: &str = "Local Desktop";
const ACCENT: [&str; 2] = ["#5aa9dc", "#2b6f9e"];
/// How much of its square the picture of an app covers: as much as those tiles, or a circle.
const COVERED: f32 = 0.887;

/// The themes to look in first. Apps bring their own pictures in the first one.
const THEMES: [&str; 3] = ["hicolor", "Adwaita", "breeze"];
const LAST_THEMES: [&str; 2] = ["HighContrast", "locolor"];

#[derive(Clone)]
enum Picture {
    Loading,
    Missing,
    Ready(TextureHandle),
}

/// The name of a picture and its size in pixels.
type Key = (String, u32);

/// Loaded in a thread of their own, so that nothing on the screen waits for them.
#[derive(Clone)]
struct Pictures {
    known: Arc<Mutex<HashMap<Key, Picture>>>,
    wanted: Sender<Key>,
}

impl Pictures {
    fn of(ctx: &Context) -> Self {
        ctx.data_mut(|data| {
            data.get_temp_mut_or_insert_with(Id::unique("pictures"), || Self::new(ctx.clone()))
                .clone()
        })
    }

    fn new(ctx: Context) -> Self {
        let known = Arc::new(Mutex::new(HashMap::new()));
        let (wanted, queue) = channel::<Key>();
        let found = known.clone();
        thread::spawn(move || {
            while let Ok(first) = queue.recv() {
                let folders = folders();
                for (name, pixels) in std::iter::once(first).chain(queue.try_iter()) {
                    let picture = match load(&folders, &name, pixels) {
                        Some(image) => {
                            Picture::Ready(ctx.load_texture(&name, image, TextureOptions::LINEAR))
                        }
                        None => Picture::Missing,
                    };
                    let mut found = found.lock().unwrap_or_else(PoisonError::into_inner);
                    found.insert((name, pixels), picture);
                    ctx.request_repaint();
                }
            }
        });
        Self { known, wanted }
    }

    /// While it is loading, the same one in another size, if there is any.
    fn get(&self, name: &str, pixels: u32) -> Picture {
        let mut known = self.known.lock().unwrap_or_else(PoisonError::into_inner);
        let key = (name.to_string(), pixels);
        match known.get(&key) {
            Some(Picture::Loading) => {}
            Some(picture) => return picture.clone(),
            None => {
                known.insert(key.clone(), Picture::Loading);
                let _ = self.wanted.send(key);
            }
        }
        let mut others = known.iter().filter(|(key, _)| key.0 == name);
        let other = others.find(|it| !matches!(it.1, Picture::Loading));
        other.map_or(Picture::Loading, |it| it.1.clone())
    }
}

fn find(ctx: &Context, name: &str, size: f32) -> Picture {
    if let Some((_, colors, symbol)) = OURS.iter().find(|it| it.0 == name) {
        return Picture::Ready(tile(ctx, name, *colors, symbol, size));
    }
    let pixels = (size * ctx.pixels_per_point()).round().max(1.0) as u32;
    Pictures::of(ctx).get(name, pixels)
}

/// The ground that our pictures have in common, with light on its upper edge and a shadow below.
fn tile(
    ctx: &Context,
    name: &str,
    [top, bottom]: [&str; 2],
    symbol: &str,
    size: f32,
) -> TextureHandle {
    let draw = || {
        format!(
            r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 64 64"><linearGradient id="a" x2="0" y2="1"><stop stop-color="{top}"/><stop offset="1" stop-color="{bottom}"/></linearGradient><linearGradient id="b" x2="0" y2=".6"><stop stop-color="#fff" stop-opacity=".45"/><stop offset="1" stop-color="#fff" stop-opacity="0"/></linearGradient><rect x="3" y="4" width="58" height="58" rx="13" opacity=".3"/><rect x="3" y="3" width="58" height="58" rx="13" fill="url(#a)"/><rect x="3.5" y="3.5" width="57" height="57" rx="12.5" fill="none" stroke="url(#b)"/>{symbol}</svg>"##
        )
    };
    icons::tinted(ctx, name, draw, size)
}

/// The picture of an app, if there is one and it is loaded.
pub fn get(ctx: &Context, name: &str, size: f32) -> Option<TextureHandle> {
    match find(ctx, name, size) {
        Picture::Ready(texture) => Some(texture),
        _ => None,
    }
}

/// Load a picture before it is needed.
pub fn prepare(ctx: &Context, name: &str, size: f32) {
    find(ctx, name, size);
}

/// The first of these pictures of an app that there is, by their names in the icon theme or their
/// paths. Without any, the first letter of its name.
pub fn paint(painter: &Painter, pictures: &[&str], name: &str, rect: Rect) {
    let rect = rect.round_to_pixels(painter.pixels_per_point());
    let all = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
    for picture in pictures {
        match find(painter.ctx(), picture, rect.width()) {
            Picture::Ready(texture) => {
                painter.image(texture.id(), rect, all, Color32::WHITE);
                return;
            }
            Picture::Loading => return,
            Picture::Missing => {}
        }
    }
    let tile = tile(painter.ctx(), "tile", ACCENT, "", rect.width());
    painter.image(tile.id(), rect, all, Color32::WHITE);
    if name == OURSELVES {
        let rect = rect.shrink(rect.width() * 0.15);
        let bear = icons::bear(painter.ctx(), rect.width());
        painter.image(bear.id(), rect, all, theme::LIGHT);
        return;
    }
    let letter = name.chars().find(|it| it.is_alphanumeric());
    painter.text(
        rect.center(),
        Align2::CENTER_CENTER,
        letter.unwrap_or('?').to_uppercase(),
        FontId {
            size: rect.width() * 0.42,
            ..theme::bold_font()
        },
        theme::LIGHT,
    );
}

/// Look again for those that weren't there.
pub fn retry(ctx: &Context) {
    let known = Pictures::of(ctx).known;
    let mut known = known.lock().unwrap_or_else(PoisonError::into_inner);
    known.retain(|_, it| !matches!(it, Picture::Missing));
}

/// Where a file of Linux is for us. Its last part may be a link, whose absolute target only makes
/// sense in Linux.
pub fn host_path(path: &str) -> PathBuf {
    let in_root = |path: &Path| match path.strip_prefix("/") {
        Ok(inner) if !path.starts_with(arch_fs_root()) => Path::new(arch_fs_root()).join(inner),
        _ => path.to_path_buf(),
    };
    let mut path = in_root(Path::new(path));
    for _ in 0..10 {
        let Ok(target) = fs::read_link(&path) else {
            break;
        };
        path = in_root(&path.with_file_name("").join(target));
    }
    path
}

/// A folder with pictures of one size.
struct Folder {
    path: PathBuf,
    theme: usize,
    /// In pixels, or none if they are meant for any.
    size: Option<u32>,
}

fn folders() -> Vec<Folder> {
    let subfolders = |path: &Path| -> Vec<PathBuf> {
        let entries = fs::read_dir(path).into_iter().flatten().flatten();
        let mut folders: Vec<_> = entries
            .map(|it| it.path())
            .filter(|it| it.is_dir())
            .collect();
        folders.sort();
        folders
    };
    let name = |path: &Path| {
        path.file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned()
    };
    let home = account::current().map(|it| it.home).unwrap_or_default();
    let mut themes = subfolders(&host_path(&format!("{home}/.local/share/icons")));
    themes.extend(subfolders(&host_path("/usr/share/icons")));
    themes.sort_by_key(|theme| {
        let name = name(theme);
        let first = THEMES.iter().position(|it| *it == name);
        (LAST_THEMES.contains(&&*name), first.unwrap_or(THEMES.len()))
    });

    let mut all = Vec::new();
    for (index, theme) in themes.iter().enumerate() {
        // Such as `48x48@2x/apps` or `apps@2x/48`.
        for outer in subfolders(theme) {
            for path in subfolders(&outer) {
                let number = |text: &str| {
                    let end = text.find(|it: char| !it.is_ascii_digit());
                    text[..end.unwrap_or(text.len())].parse::<u32>().ok()
                };
                let (outer, inner) = (name(&outer), name(&path));
                let scale = [&outer, &inner]
                    .iter()
                    .find_map(|it| number(it.split_once('@')?.1));
                let size = number(&outer).or(number(&inner));
                all.push(Folder {
                    path,
                    theme: index,
                    size: size.map(|it| it * scale.unwrap_or(1)),
                });
            }
        }
    }
    all
}

/// The first of these that there is, now.
pub fn find_first(names: &[&str], pixels: u32) -> Option<ColorImage> {
    let folders = folders();
    names.iter().find_map(|it| load(&folders, it, pixels))
}

fn load(folders: &[Folder], name: &str, pixels: u32) -> Option<ColorImage> {
    if name.starts_with('/') {
        return read(&host_path(name), pixels);
    }
    let name = ["png", "svg", "xpm"]
        .iter()
        .find_map(|it| name.strip_suffix(it)?.strip_suffix('.'))
        .unwrap_or(name);
    // See `read`.
    let wanted = pixels * 5 / 4;
    let mut found = Vec::new();
    for Folder { path, theme, size } in folders {
        for extension in ["svg", "png"] {
            let path = path.join(format!("{name}.{extension}"));
            if path.symlink_metadata().is_ok() {
                let size = size.unwrap_or(wanted);
                // Better too large than too small.
                let fit = (size < wanted, size.abs_diff(wanted));
                found.push(((*theme, extension == "png", fit), path));
            }
        }
    }
    found.sort();
    let pixmaps = ["svg", "png"].map(|it| host_path(&format!("/usr/share/pixmaps/{name}.{it}")));
    let mut paths = found.into_iter().map(|(_, path)| path).chain(pixmaps);
    paths.find_map(|path| read(&host_path(path.to_str()?), pixels))
}

/// Different pictures leave different parts of their square empty. This makes them equally large.
fn read(path: &Path, pixels: u32) -> Option<ColorImage> {
    let first = draw(path, pixels)?;
    let square = square(&first)?;
    // Drawn at the size it will have, it is sharp.
    let larger = (pixels * pixels) as f32 / square.width();
    let image = draw(path, larger.round() as u32)?;
    let square = square * (image.width() as f32 / first.width() as f32);
    let side = square.width().round() as usize;
    let mut even = ColorImage::filled([side; 2], Color32::TRANSPARENT);
    let (left, top) = (square.left().round() as i32, square.top().round() as i32);
    for (index, color) in image.pixels().iter().enumerate() {
        let x = (index % image.width()) as i32 - left;
        let y = (index / image.width()) as i32 - top;
        let inside = 0..side as i32;
        if inside.contains(&x) && inside.contains(&y) {
            even[(x as usize, y as usize)] = *color;
        }
    }
    Some(even)
}

/// Around what can be seen of a picture, so large that it covers `COVERED` of it. None if it only
/// has parts that we can't draw, such as a photo in an SVG picture.
fn square(image: &ColorImage) -> Option<Rect> {
    let mut seen = Rect::NOTHING;
    let mut area: f32 = 0.0;
    for (index, color) in image.pixels().iter().enumerate() {
        if color.a() > 127 {
            let (x, y) = (index % image.width(), index / image.width());
            seen |= Rect::from_min_size(pos2(x as f32, y as f32), Vec2::splat(1.0));
            area += 1.0;
        }
    }
    // Its edges are smooth, and the smallest ones stay small.
    let side = (seen.size().max_elem() + 2.0).max(area.sqrt() / COVERED);
    let side = side.max(image.width() as f32 / 2.0);
    (area > 0.0).then(|| Rect::from_center_size(seen.center(), Vec2::splat(side)))
}

/// Any picture, no larger than this.
pub fn draw(path: &Path, pixels: u32) -> Option<ColorImage> {
    let reader = ImageReader::open(path).ok()?.with_guessed_format().ok()?;
    if reader.format().is_none() {
        return icons::rasterize(&fs::read(path).ok()?, pixels);
    }
    decode(reader, pixels)
}

/// The same for one that needn't be in a file.
pub fn decode(reader: ImageReader<impl BufRead + Seek>, pixels: u32) -> Option<ColorImage> {
    let mut decoder = reader.into_decoder().ok()?;
    let turned = decoder.orientation().unwrap_or(Orientation::NoTransforms);
    let mut image = DynamicImage::from_decoder(decoder).ok()?;
    if image.color().has_alpha() {
        let mut seen = image.into_rgba8();
        // Or colors that can't be seen would mix into the edges.
        for it in seen.pixels_mut() {
            let [red, green, blue, alpha] = it.0;
            it.0 = Color32::from_rgba_unmultiplied(red, green, blue, alpha).to_array();
        }
        image = seen.into();
    }
    let mut image = match image.width().max(image.height()) > pixels {
        true => image.thumbnail(pixels, pixels),
        false => image,
    };
    image.apply_orientation(turned);
    let size = [image.width() as usize, image.height() as usize];
    Some(ColorImage::from_rgba_premultiplied(size, &image.to_rgba8()))
}
