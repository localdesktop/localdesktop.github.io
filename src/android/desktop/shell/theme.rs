//! The look of the desktop: quiet surfaces, one font in two sizes and two weights.

use std::{
    ffi::CStr,
    fs,
    path::PathBuf,
    sync::{Arc, Mutex, PoisonError},
    time::SystemTime,
};

use egui::{
    epaint::text::{FallbackRequest, FontInsert, FontTweak, InsertFontFamily, VariationCoords},
    style::ScrollStyle,
    vec2, Color32, Context, CornerRadius, FontData, FontDefinitions, FontFamily, FontId,
    FontPriority, Margin, Rgba, Shadow, Stroke, TextStyle, Theme, Visuals,
};
use skrifa::{FontRef, MetadataProvider};

use crate::{android::utils::ndk::SystemFont, core::config::arch_fs_root};

/// What the user can choose, first the one of our website. The names are those of GNOME, whose apps
/// follow.
pub const ACCENTS: [(&str, Color32); 9] = [
    ("green", Color32::from_rgb(0x55, 0xe0, 0x6c)),
    ("teal", Color32::from_rgb(0x21, 0x90, 0xa4)),
    ("blue", Color32::from_rgb(0x35, 0x84, 0xe4)),
    ("purple", Color32::from_rgb(0x91, 0x41, 0xac)),
    ("pink", Color32::from_rgb(0xd5, 0x61, 0x99)),
    ("red", Color32::from_rgb(0xe6, 0x2d, 0x42)),
    ("orange", Color32::from_rgb(0xed, 0x5b, 0x00)),
    ("yellow", Color32::from_rgb(0xc8, 0x88, 0x00)),
    ("slate", Color32::from_rgb(0x6f, 0x83, 0x96)),
];

/// The bar at the top of the screen and the dock, in both themes.
pub const PANEL: Color32 = Color32::from_rgb(0x1d, 0x1e, 0x20);
/// Text on `PANEL`.
pub const LIGHT: Color32 = Color32::from_rgb(0xff, 0xff, 0xff);
pub const RED: Color32 = Color32::from_rgb(0xc2, 0x2f, 0x2f);
/// Behind the text of the terminal and of logs.
pub const NIGHT: Color32 = Color32::from_rgb(0x18, 0x19, 0x1b);

/// Windows and dialogs.
pub const WINDOW_CORNER: u8 = 10;
/// Menus and groups.
pub const CORNER: u8 = 8;
/// Buttons and fields.
pub const SMALL_CORNER: u8 = 6;

/// How wide a scroll bar is below the mouse.
pub const SCROLL_BAR: f32 = 10.0;
/// Between the panel and what opens from it.
pub const GAP: f32 = 8.0;

/// Where the text of menus starts, and that next to symbols.
pub const MENU_INDENT: f32 = 10.0;
pub const SYMBOL_INDENT: f32 = 34.0;

pub const TEXT: f32 = 14.0;
pub const SMALL_TEXT: f32 = 12.0;

pub const SHADOW: Shadow = Shadow {
    offset: [0, 6],
    blur: 24,
    spread: 0,
    color: Color32::from_black_alpha(70),
};

/// Below the window with the focus.
pub const WINDOW_SHADOW: Shadow = Shadow {
    offset: [0, 14],
    blur: 44,
    spread: 0,
    color: Color32::from_black_alpha(110),
};

/// The colors that depend on the light or dark theme and on the accent.
#[derive(Clone, Copy)]
pub struct Palette {
    /// The content of a window.
    pub paper: Color32,
    /// Sidebars and title bars.
    pub side: Color32,
    /// Groups and fields on `paper`.
    pub soft: Color32,
    pub line: Color32,
    pub text: Color32,
    pub muted: Color32,
    /// What is on, without text on it.
    pub accent: Color32,
    /// Chosen rows and the main button: the accent, but calm enough for text.
    pub chosen: Color32,
    pub on_chosen: Color32,
    /// Links and progress on `paper`: the accent, but readable there.
    pub link: Color32,
}

const LIGHT_PALETTE: Palette = Palette {
    paper: Color32::from_rgb(0xff, 0xff, 0xff),
    side: Color32::from_rgb(0xeb, 0xeb, 0xed),
    soft: Color32::from_rgb(0xf4, 0xf4, 0xf5),
    line: Color32::from_rgb(0xdf, 0xdf, 0xe2),
    text: Color32::from_rgb(0x1d, 0x1d, 0x20),
    muted: Color32::from_rgb(0x68, 0x68, 0x6d),
    accent: Color32::PLACEHOLDER,
    chosen: Color32::PLACEHOLDER,
    on_chosen: Color32::PLACEHOLDER,
    link: Color32::PLACEHOLDER,
};

const DARK_PALETTE: Palette = Palette {
    paper: Color32::from_rgb(0x1e, 0x1f, 0x21),
    side: Color32::from_rgb(0x2a, 0x2b, 0x2d),
    soft: Color32::from_rgb(0x29, 0x2a, 0x2c),
    line: Color32::from_rgb(0x3b, 0x3c, 0x3f),
    text: Color32::from_rgb(0xe8, 0xe8, 0xeb),
    muted: Color32::from_rgb(0x9e, 0x9e, 0xa3),
    accent: Color32::PLACEHOLDER,
    chosen: Color32::PLACEHOLDER,
    on_chosen: Color32::PLACEHOLDER,
    link: Color32::PLACEHOLDER,
};

pub fn palette(visuals: &Visuals) -> Palette {
    let chosen = &visuals.widgets.active;
    Palette {
        accent: chosen.bg_fill,
        chosen: chosen.weak_bg_fill,
        on_chosen: chosen.fg_stroke.color,
        link: visuals.hyperlink_color,
        ..if visuals.dark_mode {
            DARK_PALETTE
        } else {
            LIGHT_PALETTE
        }
    }
}

/// Nothing has the accent in a window without the focus.
pub fn rest(visuals: &mut Visuals) {
    let palette = palette(visuals);
    visuals.hyperlink_color = palette.muted;
    let chosen = &mut visuals.widgets.active;
    chosen.bg_fill = palette.line.lerp_to_gamma(palette.muted, 0.2);
    chosen.weak_bg_fill = chosen.bg_fill;
    chosen.fg_stroke.color = palette.text;
}

/// How well one is readable on the other, from 1 to 21 as in the WCAG.
fn contrast(one: Color32, other: Color32) -> f32 {
    let [one, other] = [one, other].map(|it| Rgba::from(it).intensity() + 0.05);
    one.max(other) / one.min(other)
}

/// The text to use on this color.
pub fn text_on(color: Color32) -> Color32 {
    if contrast(LIGHT, color) >= 3.0 {
        LIGHT
    } else {
        NIGHT
    }
}

/// The first shade on the way from one color to the other that is readable on, or below, a third.
fn readable(color: Color32, towards: Color32, other: Color32) -> Color32 {
    let mut steps = (0..=20).map(|step| color.lerp_to_gamma(towards, step as f32 / 20.0));
    let found = steps.find(|it| contrast(*it, other) >= 4.5);
    found.unwrap_or(towards)
}

/// Behind light text.
pub fn chosen(accent: Color32) -> Color32 {
    readable(accent, Color32::BLACK, LIGHT)
}

pub fn font() -> FontId {
    FontId::proportional(TEXT)
}

/// What goes with a picture or another text.
pub fn small_font() -> FontId {
    FontId::proportional(SMALL_TEXT)
}

/// Titles and what is chosen.
pub fn bold_font() -> FontId {
    bold(TEXT)
}

pub fn bold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("bold".into()))
}

/// Bold text of the terminal.
pub fn bold_mono_font(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("bold mono".into()))
}

pub fn install(ctx: &Context) {
    ctx.set_fonts(fonts());
    ctx.add_font_provider(Arc::new(fallback));
    // A finger that is held this long opens a menu.
    ctx.options_mut(|options| options.input_options.max_click_duration = 0.5);
    for theme in [Theme::Light, Theme::Dark] {
        ctx.style_mut_of(theme, |style| {
            style.text_styles = [
                (TextStyle::Small, small_font()),
                (TextStyle::Body, font()),
                (TextStyle::Button, font()),
                (TextStyle::Heading, bold(15.0)),
                (TextStyle::Monospace, FontId::monospace(TEXT)),
            ]
            .into();
            style.animation_time = 0.12;
            style.interaction.selectable_labels = false;
            let spacing = &mut style.spacing;
            spacing.item_spacing = vec2(8.0, 2.0);
            spacing.button_padding = vec2(12.0, 4.0);
            // egui also takes what is a few points next to them.
            spacing.interact_size = vec2(36.0, 28.0);
            spacing.menu_margin = Margin::same(6);
            // Of a line without a symbol in a menu.
            spacing.indent = MENU_INDENT;
            spacing.menu_spacing = 2.0;
            spacing.scroll = ScrollStyle {
                foreground_color: false,
                // Away from the round corners of windows.
                bar_outer_margin: 4.0,
                bar_width: SCROLL_BAR,
                ..ScrollStyle::floating()
            };
        });
    }
}

pub fn set_accent(ctx: &Context, accent: Color32) {
    for theme in [Theme::Light, Theme::Dark] {
        ctx.style_mut_of(theme, |style| style.visuals = visuals(theme, accent));
    }
}

fn visuals(theme: Theme, accent: Color32) -> Visuals {
    let (mut visuals, palette) = match theme {
        Theme::Light => (Visuals::light(), LIGHT_PALETTE),
        Theme::Dark => (Visuals::dark(), DARK_PALETTE),
    };
    let link = readable(accent, palette.text, palette.paper);
    let chosen = chosen(accent);
    visuals.panel_fill = palette.paper;
    visuals.window_fill = palette.paper;
    visuals.window_stroke = Stroke::new(1.0, palette.line);
    visuals.window_shadow = SHADOW;
    visuals.popup_shadow = SHADOW;
    visuals.window_corner_radius = CornerRadius::same(WINDOW_CORNER);
    visuals.menu_corner_radius = CornerRadius::same(CORNER);
    visuals.extreme_bg_color = palette.soft;
    visuals.faint_bg_color = palette.soft;
    visuals.hyperlink_color = link;
    visuals.weak_text_color = Some(palette.muted);
    visuals.selection.bg_fill = accent.gamma_multiply(0.2);
    visuals.selection.stroke = Stroke::new(1.5, link);
    visuals.text_cursor.stroke.color = link;
    visuals.slider_trailing_fill = true;
    visuals.error_fg_color = match theme {
        Theme::Light => RED,
        Theme::Dark => Color32::from_rgb(0xf2, 0x8b, 0x82),
    };

    let button = palette.paper.lerp_to_gamma(LIGHT, 0.15);
    let widgets = &mut visuals.widgets;
    let states = [
        (&mut widgets.noninteractive, palette.paper, palette.line),
        (&mut widgets.inactive, button, palette.line),
        (&mut widgets.hovered, palette.line, palette.line),
        (&mut widgets.active, chosen, chosen),
        (&mut widgets.open, palette.line, palette.line),
    ];
    for (state, fill, stroke) in states {
        state.bg_fill = fill;
        state.weak_bg_fill = fill;
        state.bg_stroke = Stroke::new(1.0, stroke);
        state.fg_stroke = Stroke::new(1.0, palette.text);
        state.corner_radius = CornerRadius::same(SMALL_CORNER);
        state.expansion = 0.0;
    }
    widgets.active.bg_fill = accent;
    widgets.active.fg_stroke.color = LIGHT;
    // Of scroll bars.
    widgets.inactive.bg_fill = palette.line.lerp_to_gamma(palette.muted, 0.5);
    visuals
}

/// The font of Android, and for the terminal the one of Linux.
fn fonts() -> FontDefinitions {
    let mut fonts = FontDefinitions::empty();
    let mono = |weight| {
        let folder = PathBuf::from(arch_fs_root()).join("usr/share/fonts/Adwaita");
        let data = fs::read(folder.join(format!("AdwaitaMono-{weight}.ttf"))).ok()?;
        Some(FontData::from_owned(data))
    };
    let text = system_font(c"sans-serif", 400, "").map(|(_, data)| data);
    let families = [
        (FontFamily::Proportional, "text", text),
        (
            FontFamily::Name("bold".into()),
            "bold",
            system_font(c"sans-serif", 600, "").map(|(_, data)| data),
        ),
        (
            FontFamily::Monospace,
            "mono",
            mono("Regular").or_else(|| Some(system_font(c"monospace", 400, "")?.1)),
        ),
        (
            FontFamily::Name("bold mono".into()),
            "bold mono",
            mono("Bold"),
        ),
    ];
    for (family, name, data) in families {
        let mut names = Vec::new();
        if let Some(data) = data {
            fonts.font_data.insert(name.into(), Arc::new(data));
            names.push(name.into());
        }
        if name != "text" {
            names.push("text".into());
        }
        fonts.families.insert(family, names);
    }
    fonts
}

/// The font Android would show this text in, and its name.
fn system_font(family: &CStr, weight: u16, text: &str) -> Option<(String, FontData)> {
    let font = SystemFont::find(family, weight, text);
    let mut data = FontData::from_owned(fs::read(&font.path).ok()?);
    data.index = font.index;
    // Most have all weights in one file.
    let coords = VariationCoords::new([(b"wght", f32::from(weight))]);
    data.tweak = FontTweak {
        coords,
        ..Default::default()
    };
    Some((format!("{} {weight}", font.path.display()), data))
}

/// Where packages put fonts, each kind in a folder.
fn font_folders() -> impl Iterator<Item = PathBuf> {
    let folders = fs::read_dir(PathBuf::from(arch_fs_root()).join("usr/share/fonts"));
    folders.into_iter().flatten().flatten().map(|it| it.path())
}

fn nerd_font() -> Option<(String, FontData)> {
    let mut files = font_folders().flat_map(fs::read_dir).flatten().flatten();
    let file = files.find(|it| it.file_name().to_string_lossy().contains("Nerd"))?;
    let data = FontData::from_owned(fs::read(file.path()).ok()?);
    Some(("nerd".into(), data))
}

/// When Linux last got or lost a font, as far as we know.
static CHANGED: Mutex<Option<SystemTime>> = Mutex::new(None);

/// Look again for what no font had, if Linux has got or lost one since.
pub fn find_new_fonts(ctx: &Context) {
    let changed = |it: PathBuf| fs::metadata(it).and_then(|it| it.modified()).ok();
    let newest = font_folders().filter_map(changed).max();
    let mut last = CHANGED.lock().unwrap_or_else(PoisonError::into_inner);
    if *last != newest {
        *last = newest;
        ctx.set_font_providers(vec![Arc::new(fallback)]);
    }
}

/// Android has a font for nearly every script. The symbols of Nerd Fonts are none, but can be
/// installed in Linux.
fn fallback(request: &FallbackRequest<'_>) -> Option<FontInsert> {
    let wanted = request.cluster.chars().next()?;
    let has_it = |(_, data): &(String, FontData)| {
        let font = FontRef::from_index(data.bytes(), data.index).ok();
        font.is_some_and(|it| it.charmap().map(wanted).is_some())
    };
    let android = || system_font(c"sans-serif", 400, request.cluster).filter(has_it);
    let symbols = || nerd_font().filter(has_it);
    // Some are among the characters of everyone, such as the power button, where Android comes first.
    let (name, data) = match wanted {
        '\u{e000}'..='\u{f8ff}' | '\u{f0000}'.. => symbols(),
        _ => android().or_else(symbols),
    }?;
    let families = [
        FontFamily::Proportional,
        FontFamily::Monospace,
        FontFamily::Name("bold".into()),
        FontFamily::Name("bold mono".into()),
    ];
    let families = families.map(|family| InsertFontFamily {
        family,
        priority: FontPriority::Lowest,
    });
    Some(FontInsert {
        name,
        data,
        families: families.into(),
    })
}
