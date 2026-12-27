//! The symbols on buttons and in menus.

use egui::{
    emath::GuiRounding, vec2, Color32, ColorImage, Context, Id, Image, Pos2, Rect, TextureHandle,
    TextureOptions, Ui,
};
use resvg::{
    tiny_skia::{Pixmap, Transform},
    usvg::{Options, Resolvers, Tree},
};

use super::theme;

/// The Mac's window buttons: a circle, and what goes on it. How wide the lines are, and the shape.
const MAC_BUTTON: &[(&str, f32, &str)] = &[
    ("circle", 0.0, "M12 0a12 12 0 1 0 0 24 12 12 0 0 0 0-24z"),
    ("close", 3.4, "M7.8 7.8l8.4 8.4M16.2 7.8l-8.4 8.4"),
    ("minus", 3.4, "M7 12h10"),
    ("maximize", 1.6, "M7.5 14V7.5H14zM16.5 10v6.5H10z"),
    ("restore", 1.6, "M10.8 5.3v5.5H5.3zM13.2 18.7v-5.5h5.5z"),
];

/// Lines in a square of 24 units.
const SYMBOLS: &[(&str, &str)] = &[
    ("close", "M6 6l12 12M18 6L6 18"),
    ("back", "M15 5l-7 7 7 7"),
    ("forward", "M9 5l7 7-7 7"),
    ("up", "M12 19V5M5 12l7-7 7 7"),
    ("down", "M6 9l6 6 6-6"),
    ("chevron up", "M6 15l6-6 6 6"),
    ("check", "M5 12.5l4.5 4.5L19 7"),
    ("minus", "M5 12h14"),
    ("maximize", "M5 5h14v14H5z"),
    ("restore", "M4 9h11v11H4zM9 9V4h11v11h-5"),
    ("plus", "M12 5v14M5 12h14"),
    ("search", "M11 4a7 7 0 1 0 0 14 7 7 0 0 0 0-14zM16 16l4.5 4.5"),
    ("more", "M5 11.5v1M4.5 12h1M12 11.5v1M11.5 12h1M19 11.5v1M18.5 12h1"),
    ("volume", "M4 9.5v5h3.5L12 19V5L7.5 9.5zM15.5 9a4 4 0 0 1 0 6M18 6.5a8 8 0 0 1 0 11"),
    ("muted", "M4 9.5v5h3.5L12 19V5L7.5 9.5zM16 9.5l5 5M21 9.5l-5 5"),
    ("wifi", "M2.5 9.5a14 14 0 0 1 19 0M6 13a9 9 0 0 1 12 0M9.3 16.4a4.2 4.2 0 0 1 5.4 0M12 20h.01"),
    ("offline", "M3 3l18 18M8 11.6A9 9 0 0 0 6 13M2.5 9.5A14 14 0 0 1 6 7.2M11 6.1a14 14 0 0 1 10.5 3.4M9.3 16.4a4.2 4.2 0 0 1 5.4 0M12 20h.01"),
    ("mobile", "M4 20v-3M9.3 20v-7M14.7 20V9M20 20V4"),
    ("bluetooth", "M7 7.5l10 9-5 4.5V3l5 4.5-10 9"),
    ("eject", "M5 14l7-8 7 8zM5 18.5h14"),
    ("printer", "M7 9V4h10v5M7 16H4V9h16v7h-3M7 13.5h10V20H7z"),
    ("lock", "M5 11h14v9H5zM8 11V8a4 4 0 0 1 8 0v3"),
    ("clock", "M12 3a9 9 0 1 0 0 18 9 9 0 0 0 0-18zM12 7.5V12l3 2"),
    ("cable", "M9 3v5M15 3v5M6 8h12v4a6 6 0 0 1-12 0zM12 18v3"),
    ("battery", "M2.5 7h16v10h-16zM21.5 11v2"),
    ("bell", "M6 16V10.5a6 6 0 0 1 12 0V16l1.5 2h-15zM10 21h4"),
    ("keyboard", "M3 6h18v12H3zM7 10h.01M11 10h.01M15 10h.01M18 10h.01M7 14h.01M10.5 14h6"),
    ("display", "M3 5h18v11H3zM8 20h8M12 16v4"),
    ("moon", "M20 14.5A8.5 8.5 0 0 1 9.5 4a8.5 8.5 0 1 0 10.5 10.5z"),
    ("settings", "M4 7h9M17 7h3M15 4.5v5M4 17h3M11 17h9M9 14.5v5"),
    ("home", "M4 11.5L12 4l8 7.5M6 10v10h12V10"),
    ("folder", "M3 6h6l2 2.5h10V19H3z"),
    ("file", "M6 3h8l4 4v14H6zM14 3v4h4"),
    ("terminal", "M5 7l5 5-5 5M12.5 17H19"),
    ("trash", "M4 7h16M9 7V4h6v3M6.5 7l1 13h9l1-13"),
    ("copy", "M9 9h11v11H9zM15 9V4H4v11h5"),
    ("cut", "M6 9a3 3 0 1 0 0-6 3 3 0 0 0 0 6zM6 21a3 3 0 1 0 0-6 3 3 0 0 0 0 6zM8.3 8l11.7 11M20 5L8.3 16"),
    ("paste", "M8 5H5v16h14V5h-3M8.5 3h7v4h-7z"),
    ("pin", "M9 3.5h6M10 3.5v6l-3.5 4.5h11L14 9.5v-6M12 14v7"),
    ("pinned", "M9 3.5h6M10 3.5v6l-3.5 4.5h11L14 9.5v-6M12 14v7M11.3 4v9M12.7 4v9M8.5 12.6h7M9.5 11.2h5"),
    ("rename", "M4 20h4L19 9l-4-4L4 16z"),
    ("download", "M12 4v11M7 10.5l5 5 5-5M4 20h16"),
    ("picture", "M3 5h18v14H3zM3 16l5-5 4 4 3-3 6 6M15.5 9h.01"),
    ("music", "M9 18V5l11-2v13M9 18a2.5 2.5 0 1 1-5 0 2.5 2.5 0 0 1 5 0zM20 16a2.5 2.5 0 1 1-5 0 2.5 2.5 0 0 1 5 0z"),
    ("microphone", "M12 3a3 3 0 0 0-3 3v5a3 3 0 0 0 6 0V6a3 3 0 0 0-3-3zM5.5 11a6.5 6.5 0 0 0 13 0M12 17.5V21M8.5 21h7"),
    ("video", "M3 6h12v12H3zM15 10.5l6-3.5v10l-6-3.5z"),
    ("user", "M12 12a4 4 0 1 0 0-8 4 4 0 0 0 0 8zM4 21a8 8 0 0 1 16 0"),
    ("info", "M12 3a9 9 0 1 0 0 18 9 9 0 0 0 0-18zM12 11v5.5M12 7.5h.01"),
    ("open", "M14 4h6v6M20 4l-9 9M18 14v6H4V6h6"),
    ("share", "M12 15V3M7.5 7.5L12 3l4.5 4.5M8 11H5v10h14V11h-3"),
    ("print", "M7 9V4h10v5M7 17H4V9h16v8h-3M7 14h10v6H7z"),
    ("sidebar", "M3 5h18v14H3zM9.5 5v14"),
    ("grid", "M4 4h6v6H4zM14 4h6v6h-6zM4 14h6v6H4zM14 14h6v6h-6z"),
    ("list", "M9 6h11M9 12h11M9 18h11M4.5 6h.01M4.5 12h.01M4.5 18h.01"),
    ("text", "M6 6h12M6 10h12M6 14h12M6 18h7"),
    ("code", "M8 7l-5 5 5 5M16 7l5 5-5 5M13.5 5l-3 14"),
    ("archive", "M4 9h16v11H4zM6 5h12l2 4H4zM10 13h4"),
    ("pdf", "M3 16V8h2.2a2.3 2.3 0 0 1 0 4.6H3M10 8v8h1.3a4 4 0 0 0 0-8zM17.5 16V8H21M17.5 12h3"),
    ("phone", "M8 3h8v18H8zM11.5 18h1"),
    ("play", "M8 5l11 7-11 7z"),
    ("pause", "M8.5 5v14M15.5 5v14"),
    ("previous", "M18 5L8 12l10 7zM6 5v14"),
    ("next", "M6 5l10 7-10 7zM18 5v14"),
    ("pointer", "M5 3v17l4.4-4.1 2.9 6.4 3-1.3-2.9-6.4 6-.5z"),
    ("mouse", "M12 3a6 6 0 0 0-6 6v6a6 6 0 0 0 12 0V9a6 6 0 0 0-6-6zM12 7v3"),
    ("disk", "M4 5h16v14H4zM4 14h16M16.5 16.5h.01"),
];

/// The lines of a symbol, none if it is empty.
pub(super) fn lines(name: &str) -> &'static str {
    let found = SYMBOLS.iter().find(|(it, _)| *it == name);
    found.map_or("", |(_, lines)| lines)
}

/// A picture drawn from SVG at exactly the size it is shown at.
pub fn svg(ctx: &Context, name: &str, svg: impl FnOnce() -> Vec<u8>, size: f32) -> TextureHandle {
    let pixels = (size * ctx.pixels_per_point()).round().max(1.0) as u32;
    let id = Id::unique(("svg", name, pixels));
    if let Some(texture) = ctx.data(|it| it.get_temp(id)) {
        return texture;
    }
    let image = rasterize(&svg(), pixels).unwrap_or_else(|| {
        log::warn!("Failed to draw the picture {name}");
        ColorImage::filled([1, 1], Color32::TRANSPARENT)
    });
    let texture = ctx.load_texture(name, image, TextureOptions::LINEAR);
    ctx.data_mut(|it| it.insert_temp(id, texture.clone()));
    texture
}

/// One whose three shades of blue are the accent.
pub fn tinted(
    ctx: &Context,
    name: &str,
    picture: impl FnOnce() -> String,
    size: f32,
) -> TextureHandle {
    let accent = theme::palette(&ctx.global_style().visuals).accent;
    // Large areas of it are too loud.
    let accent = accent.lerp_to_gamma(theme::chosen(accent), 0.4);
    let draw = || {
        let shades = [
            ("#5aa9dc", Color32::WHITE, 0.1),
            ("#2b6f9e", Color32::BLACK, 0.15),
            ("#1d4e70", Color32::BLACK, 0.45),
        ];
        let paint = |svg: String, (blue, towards, part)| {
            svg.replace(blue, &accent.lerp_to_gamma(towards, part).to_hex())
        };
        shades.into_iter().fold(picture(), paint).into_bytes()
    };
    svg(ctx, &format!("{name} {}", accent.to_hex()), draw, size)
}

/// In white, to be tinted.
pub fn bear(ctx: &Context, size: f32) -> TextureHandle {
    let bear = include_str!("../../../../assets/ui/bear.svg");
    let white = || bear.replace("#0f1c14", "#fff").into();
    svg(ctx, "bear", white, size)
}

/// Fit an SVG picture into a square.
pub fn rasterize(svg: &[u8], pixels: u32) -> Option<ColorImage> {
    let tree = Tree::from_data(svg, &Options::default(), &Resolvers::default()).ok()?;
    let mut canvas = Pixmap::new(pixels, pixels)?;
    let (width, height) = (tree.size().width(), tree.size().height());
    let scale = pixels as f32 / width.max(height);
    let gap = |length: f32| (pixels as f32 - length * scale) / 2.0;
    let transform = Transform::from_scale(scale, scale).post_translate(gap(width), gap(height));
    resvg::render(&tree, transform, &mut canvas.as_mut());
    let side = pixels as usize;
    Some(ColorImage::from_rgba_premultiplied(
        [side, side],
        canvas.data(),
    ))
}

/// Paint one of `SYMBOLS`, with lines as wide as those of text, whatever its size.
pub fn paint(ui: &Ui, name: &str, center: Pos2, size: f32, color: Color32) {
    let width = (1.4 * 24.0 / size).min(2.6);
    paint_path(
        ui,
        name,
        || (lines(name), width, "none"),
        center,
        size,
        color,
    );
}

/// The lines of one of `MAC_BUTTON`, and their width.
fn mac_lines(name: &str) -> (&'static str, f32) {
    let shape = MAC_BUTTON.iter().find(|it| it.0 == name);
    shape.map_or(("", 0.0), |it| (it.2, it.1))
}

/// A Mac's window button for the icon theme, in its color and that of the lines.
pub fn mac_button(name: &str, colors: (Color32, Color32)) -> String {
    let (circle, (lines, width)) = (mac_lines("circle").0, mac_lines(name));
    let (fill, line) = (&colors.0.to_hex()[..7], &colors.1.to_hex()[..7]);
    // GTK would give it the color of text.
    format!(
        "<svg xmlns='http://www.w3.org/2000/svg' width='16' height='16' viewBox='-2 -2 28 28'>\
         <path style='fill:{fill}!important' d='{circle}'/>\
         <path style='fill:{line}!important;stroke:{line}!important;stroke-width:{width}' d='{lines}'/></svg>"
    )
}

/// Paint one of `MAC_BUTTON`.
pub fn paint_mac(ui: &Ui, name: &str, center: Pos2, size: f32, color: Color32) {
    let shape = || {
        let (lines, width) = mac_lines(name);
        (lines, width, "#fff")
    };
    paint_path(ui, &format!("mac {name}"), shape, center, size, color);
}

/// `shape` is its path, how wide its lines are, and what fills it.
fn paint_path(
    ui: &Ui,
    name: &str,
    shape: impl FnOnce() -> (&'static str, f32, &'static str),
    center: Pos2,
    size: f32,
    color: Color32,
) {
    let draw = || {
        let (path, width, fill) = shape();
        format!(
            r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path d="{path}" fill="{fill}" stroke="#fff" stroke-width="{width}" stroke-linecap="round" stroke-linejoin="round"/></svg>"##
        )
        .into_bytes()
    };
    let texture = svg(ui.ctx(), name, draw, size);
    // A whole number of pixels, or it would be blurred.
    let size = texture.resolution_vec2().x / ui.pixels_per_point();
    let corner = center - vec2(size, size) / 2.0;
    let corner = corner.round_to_pixels(ui.ctx().pixels_per_point());
    let rect = Rect::from_min_size(corner, vec2(size, size));
    Image::new(&texture).tint(color).paint_at(ui, rect);
}
