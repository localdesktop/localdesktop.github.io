//! Pictures of the screen that the user takes: of what, and where they went.

use std::{
    fs,
    io::{Error, Result},
    path::PathBuf,
    sync::{
        mpsc::{channel, Receiver},
        Arc,
    },
    thread,
    time::{Duration, Instant},
};

use egui::{
    emath::{easing, RectTransform},
    pos2, vec2, Area, Color32, ColorImage, Context, CursorIcon, Id, Image, Key, Modifiers, Order,
    PointerButton, Pos2, Rect, Sense, Stroke, StrokeKind, TextureHandle, TextureOptions, Ui, Vec2,
};
use image::{
    codecs::png::{CompressionType, FilterType, PngEncoder},
    imageops::thumbnail,
    RgbaImage,
};

use super::{phone::open, theme, Action, Shared, Shell};
use crate::android::desktop::{
    apps::files::{desktop_folder, words::Date, Linux},
    capture::View,
    render::Shot,
    server::{Content, CopiedPicture, Selection, Server},
    settings::Settings,
    wake_for,
    windows::WindowId,
    Desktop,
};

/// How long the preview stays.
const STAYS: Duration = Duration::from_secs(6);
/// The longer side of the preview.
const PREVIEW: f32 = 200.0;
/// A finger that moves less than this chooses the window below it.
const SLOP: f32 = 8.0;

#[derive(Clone, Copy)]
pub enum Subject {
    /// The one with the pointer.
    Screen,
    /// The window in front.
    Front,
    Window(WindowId),
    /// What the user chooses then.
    Choice,
}

#[derive(Default)]
pub struct Camera {
    /// It is taken after the next pass, which is without the menu that asked for it.
    asked: Option<Subject>,
    /// On its way, and the screen where the user chooses a part of it.
    shot: Option<(Shot, Option<i32>)>,
    frozen: Option<Frozen>,
    saved: Option<Receiver<Saved>>,
    preview: Option<(Saved, Instant)>,
}

/// The screen as it was, to choose a part of.
struct Frozen {
    screen: i32,
    image: ColorImage,
    texture: TextureHandle,
    /// Where the pointer was pressed.
    from: Option<Pos2>,
}

struct Saved {
    path: PathBuf,
    content: Arc<Content>,
    texture: TextureHandle,
}

impl Desktop {
    /// Before a pass: what to take a picture of after it.
    pub fn asked_picture(&self) -> Option<View> {
        let server = &self.server;
        let screen = server.pointer_screen().id;
        let front = || server.focus.or(server.front_window(screen).map(|it| it.id));
        match self.shell.camera.asked? {
            Subject::Front => Some(front().map_or(View::Screen(screen), View::Window)),
            Subject::Window(id) => Some(View::Window(id)),
            Subject::Screen | Subject::Choice => Some(View::Screen(screen)),
        }
    }

    pub fn take_picture(&mut self, view: View) {
        let on = match (&view, self.shell.camera.asked.take()) {
            (View::Screen(id), Some(Subject::Choice)) => Some(*id),
            _ => None,
        };
        self.shell.camera.shot = self.shoot(view).map(|it| (it, on));
    }

    /// Have the picture that was taken, once it is there.
    pub fn develop_picture(&mut self) {
        let Some((shot, on)) = self.shell.camera.shot.take() else {
            return;
        };
        if let Some(waits) = shot.waits_for() {
            wake_for(waits);
            self.shell.camera.shot = Some((shot, on));
            return;
        }
        let image = self.renderer.develop(shot);
        let (ctx, camera) = (&self.shell.ctx, &mut self.shell.camera);
        if let Some(screen) = on {
            let options = TextureOptions::LINEAR;
            camera.frozen = Some(Frozen {
                screen,
                texture: ctx.load_texture("screen", image.clone(), options),
                image,
                from: None,
            });
        } else {
            camera.save(ctx, image);
        }
        self.shell.repaint();
    }
}

impl Shell {
    pub(super) fn screenshots(&mut self, ctx: &Context, server: &Server) {
        self.camera.choose(ctx, server);
        self.camera.show_saved(ctx, server, &mut self.shared);
    }
}

impl Camera {
    pub fn ask(&mut self, subject: Subject) {
        self.asked = Some(subject);
        // It isn't in the next one.
        self.preview = None;
    }

    pub fn is_choosing(&self) -> bool {
        self.frozen.is_some()
    }

    fn save(&mut self, ctx: &Context, image: ColorImage) {
        let (sender, saved) = channel();
        self.saved = Some(saved);
        let ctx = ctx.clone();
        thread::spawn(move || {
            match save(&ctx, &image) {
                Ok(saved) => drop(sender.send(saved)),
                Err(error) => log::error!("Failed to save a picture of the screen: {error}"),
            }
            ctx.request_repaint();
        });
    }

    fn choose(&mut self, ctx: &Context, server: &Server) {
        let Some(frozen) = &mut self.frozen else {
            return;
        };
        let screen = server.screen(frozen.screen);
        let pressed = |key| ctx.input_mut(|it| it.consume_key(Modifiers::NONE, key));
        let (leaves, all) = (pressed(Key::Escape), pressed(Key::Enter));
        let area = Area::new(Id::unique("frozen screen"))
            .order(Order::Tooltip)
            .fixed_pos(screen.rect().min)
            .constrain(false)
            .fade_in(false);
        let (response, chosen, window) = area
            .show(ctx, |ui| frozen.show(ui, server, screen.rect()))
            .inner;
        let done = response.drag_stopped() || response.clicked_by(PointerButton::Primary);
        if !(done || all || leaves || response.secondary_clicked()) {
            return;
        }
        let Some(Frozen { image, from, .. }) = self.frozen.take() else {
            return;
        };
        ctx.request_repaint();
        match chosen {
            _ if all => self.save(ctx, image),
            _ if !done => {}
            Some(rect) if from.is_some() => {
                // The screen may have turned since.
                let [width, height] = image.resolution().map(|it| it as f32);
                let pixels = Rect::from_min_size(Pos2::ZERO, vec2(width, height));
                let rect = RectTransform::from_to(screen.rect(), pixels).transform_rect(rect);
                let rect = rect.round();
                if rect.is_positive() {
                    self.save(ctx, image.region(&rect, None));
                }
            }
            _ => match window {
                Some(window) => self.ask(Subject::Window(window)),
                None => self.save(ctx, image),
            },
        }
    }

    /// In the corner: a click opens it, and it can be dragged into apps.
    fn show_saved(&mut self, ctx: &Context, server: &Server, shared: &mut Shared) {
        if let Some(saved) = self.saved.as_ref().and_then(|it| it.try_recv().ok()) {
            let what = Selection::Ours(saved.content.clone());
            shared.actions.push(Action::Copy(Some(what)));
            self.preview = Some((saved, Instant::now() + STAYS));
        }
        let Some((saved, end)) = &mut self.preview else {
            return;
        };
        let now = Instant::now();
        let id = Id::unique(("screenshot", &saved.path));
        let part = ctx.animate_bool_with_time_and_easing(id, *end > now, 0.16, easing::cubic_out);
        if *end <= now && part == 0.0 {
            self.preview = None;
            return;
        }
        let screen = server.pointer_screen();
        let size = saved.texture.resolution_vec2();
        let size = size * (PREVIEW / size.max_elem().max(PREVIEW));
        let room = server.in_sight(screen).shrink(2.0 * theme::GAP);
        let corner = room.max - size + vec2((1.0 - part) * 40.0, 0.0);
        let response = Area::new(id)
            .order(Order::Foreground)
            .fixed_pos(screen.snap(corner))
            .constrain(false)
            .fade_in(false)
            .show(ctx, |ui| {
                ui.multiply_opacity(part);
                let (rect, response) = ui.allocate_exact_size(size, Sense::click_and_drag());
                let corner = theme::CORNER;
                ui.painter().add(theme::SHADOW.as_shape(rect, corner));
                Image::new(&saved.texture)
                    .corner_radius(corner)
                    .paint_at(ui, rect);
                let line = Stroke::new(1.0, theme::palette(ui.visuals()).line);
                ui.painter()
                    .rect_stroke(rect, corner, line, StrokeKind::Outside);
                response
            })
            .inner;
        if response.clicked() {
            shared.actions.push(open(&saved.path.to_string_lossy()));
            *end = now;
        } else if response.drag_started_by(PointerButton::Primary) {
            let files = vec![saved.path.clone()];
            shared
                .actions
                .push(Action::Drag(files, saved.texture.clone()));
            *end = now;
        } else if response.contains_pointer() {
            *end = (*end).max(now + Duration::from_secs(2));
        }
        ctx.request_repaint_after(end.saturating_duration_since(now));
    }
}

impl Frozen {
    /// Returns what the user chooses right now, and the window that is.
    fn show(
        &mut self,
        ui: &mut Ui,
        server: &Server,
        screen: Rect,
    ) -> (egui::Response, Option<Rect>, Option<WindowId>) {
        let response = ui.allocate_rect(screen, Sense::click_and_drag());
        ui.ctx().set_cursor_icon(CursorIcon::Crosshair);
        let (origin, at) = ui.input(|it| (it.pointer.press_origin(), it.pointer.latest_pos()));
        // A finger that was lifted is nowhere anymore.
        let at = response.interact_pointer_pos().or(at);
        if response.drag_started_by(PointerButton::Primary) {
            self.from = origin;
        }
        let drawn = self.from.zip(at);
        let drawn = drawn.map(|(from, at)| Rect::from_two_pos(from, at).intersect(screen));
        if drawn.is_some_and(|it| response.drag_stopped() && it.size().max_elem() < SLOP) {
            self.from = None;
        }
        let mut windows = server.shown_windows().rev();
        let window = at.and_then(|at| windows.find(|it| it.frame_rect(server).contains(at)));
        let chosen = drawn.or(window.map(|it| it.frame_rect(server).intersect(screen)));

        let all = Rect::from_min_size(Pos2::ZERO, Vec2::splat(1.0));
        let painter = ui.painter();
        painter.image(self.texture.id(), screen, all, Color32::WHITE);
        let shade = Color32::from_black_alpha(110);
        let hole = chosen.unwrap_or(Rect::from_min_size(screen.min, Vec2::ZERO));
        for part in [
            screen.with_max_y(hole.top()),
            screen.with_min_y(hole.bottom()),
            Rect::from_min_max(pos2(screen.left(), hole.top()), hole.left_bottom()),
            Rect::from_min_max(hole.right_top(), pos2(screen.right(), hole.bottom())),
        ] {
            painter.rect_filled(part, 0, shade);
        }
        if chosen.is_some() {
            let line = Stroke::new(1.0, theme::LIGHT);
            painter.rect_stroke(hole, 0, line, StrokeKind::Outside);
        }
        (response, chosen, window.map(|it| it.id))
    }
}

fn save(ctx: &Context, image: &ColorImage) -> Result<Saved> {
    let [width, height] = image.resolution().map(|it| it as u32);
    let colors = image.pixels().iter();
    let colors = colors.flat_map(Color32::to_srgba_unmultiplied).collect();
    let picture = RgbaImage::from_raw(width, height, colors).unwrap_or_default();
    let mut png = Vec::new();
    let encoder =
        PngEncoder::new_with_quality(&mut png, CompressionType::Fast, FilterType::Adaptive);
    picture.write_with_encoder(encoder).map_err(Error::other)?;

    let linux = Linux::new().ok_or_else(|| Error::other("there is no user"))?;
    let time = Date::now().for_trash().replace('T', " ").replace(':', "-");
    let write = |folder: PathBuf| -> Result<_> {
        let path = linux.free(&folder.join(format!("Screenshot {time}.png")));
        let host = linux.host(&path);
        fs::write(&host, &png)?;
        linux.own(&host, 0o644)?;
        Ok(path)
    };
    // It must not get lost if that folder turns out to be closed or full.
    let desktop = desktop_folder(&linux, &Settings::load()).and_then(|it| write(it).ok());
    let path = match desktop {
        Some(path) => path,
        None => {
            let folder = linux.home.join("Pictures/Screenshots");
            linux.create_folders(&linux.host(&folder))?;
            write(folder)?
        }
    };

    let part = PREVIEW * ctx.pixels_per_point() / width.max(height) as f32;
    let small = [width, height].map(|it| ((it as f32 * part.min(1.0)) as u32).max(1));
    let small = thumbnail(&picture, small[0], small[1]);
    let size = [small.width() as usize, small.height() as usize];
    let small = ColorImage::from_rgba_unmultiplied(size, &small);
    Ok(Saved {
        path,
        content: Arc::new(Content {
            picture: Some(CopiedPicture {
                mime_type: "image/png".into(),
                data: png.into(),
            }),
            ..Content::default()
        }),
        texture: ctx.load_texture("screenshot", small, TextureOptions::LINEAR),
    })
}
