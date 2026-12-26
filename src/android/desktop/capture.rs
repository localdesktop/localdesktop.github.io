//! Pictures of what is on the screen, for the user and for those in a call.

use std::borrow::Cow;

use egui::{emath::TSTransform, epaint::Primitive, ClippedPrimitive, Pos2, Rect};

use super::{
    cursor::quad,
    render::Shot,
    server::{capture::LARGEST, Server},
    shell::in_use,
    windows::{Content, Target, WindowId},
    Desktop,
};

/// What there can be a picture of.
#[derive(Clone, Copy, PartialEq)]
pub enum View {
    Screen(i32),
    /// Also where others cover it. Of a Linux app without what we draw around it.
    Window(WindowId),
}

impl View {
    /// How many pixels a picture of it has, and how many of them are a point. The longer side has
    /// no more than `largest`.
    pub fn size(self, server: &Server, largest: f32) -> Option<([u32; 2], f32)> {
        let (size, scale) = match self {
            Self::Screen(id) => {
                let screen = server.screens.iter().find(|it| it.id == id)?;
                (screen.size(), screen.scale)
            }
            Self::Window(id) => {
                let window = server.find(id).filter(|it| it.mapped)?;
                let size = match &window.content {
                    Content::Client(client) => server.geometry(&client.surface).size(),
                    Content::App(_) => window.frame_rect(server).size(),
                };
                (size, window.scale(server))
            }
        };
        let part = (largest / (size * scale).max_elem()).min(1.0);
        let pixels = (size * scale * part).round();
        let has_some = pixels.min_elem() >= 1.0;
        has_some.then_some(([pixels.x as u32, pixels.y as u32], scale * part))
    }
}

impl Desktop {
    /// Take a picture without the pointer, but with `top`. It is there once the GPU is done, a few
    /// milliseconds later: see `Renderer::develop`.
    pub fn shoot(
        &mut self,
        view: View,
        largest: f32,
        top: Option<ClippedPrimitive>,
    ) -> Option<Shot> {
        let (server, shell) = (&self.server, &self.shell);
        let (size, scale) = view.size(server, largest)?;
        let shapes = match view {
            View::Screen(id) => {
                let index = server.screens.iter().position(|it| it.id == id)?;
                Cow::Borrowed(&shell.shapes.get(index)?[..])
            }
            View::Window(id) => Cow::Owned(match &server.find(id)?.content {
                Content::Client(client) => {
                    let geometry = server.geometry(&client.surface);
                    let all = Rect::from_min_size(Pos2::ZERO, geometry.size());
                    let start = TSTransform::from_translation(-geometry.min.to_vec2());
                    let back = start * server.to_screen(&client.surface)?.inverse();
                    let popups = server.popups_of(id).map(|(popup, it)| (popup, back * it));
                    let mut shapes = Vec::new();
                    for (root, place) in [(&client.surface, start)].into_iter().chain(popups) {
                        server.visit(root, place, &mut |_, surface, place| {
                            if let Some(picture) = surface.picture {
                                let rect = place * Rect::from_min_size(Pos2::ZERO, surface.size);
                                let rect = (rect * scale).round() / scale;
                                shapes.push(quad(picture.texture, rect, surface.uv(), all));
                            }
                        });
                    }
                    shapes
                }
                Content::App(_) => {
                    let shapes = shell.pictures.get(&id)?.clone();
                    shell.ctx.tessellate(shapes, shell.ctx.pixels_per_point())
                }
            }),
        };
        Some(self.renderer.shoot(&shapes, top, size, scale))
    }

    /// From the points of the screen with the pointer to those of a picture that the pointer is in.
    fn pointer_in(&self, view: View) -> Option<TSTransform> {
        let server = &self.server;
        let screen = server.pointer_screen();
        if !self.has_pad() && !self.shell.has_mouse() {
            return None;
        }
        match view {
            View::Screen(id) => (id == screen.id).then_some(TSTransform::IDENTITY),
            View::Window(id) => {
                let (Target::Client(over, ..) | Target::Frame(over)) = self.target(0.0) else {
                    return None;
                };
                let window = server.find(id).filter(|_| over == id)?;
                let corner = match window.content {
                    Content::Client(_) => window.content_rect(server).min,
                    Content::App(_) => window.frame_rect(server).min,
                };
                let by = TSTransform::from_translation(screen.origin - corner);
                Some(TSTransform::from_scaling(1.0 / window.shrink(server)) * by)
            }
        }
    }

    /// Show those in a call what changed since their last picture. While the desktop isn't on any
    /// screen, that is nothing.
    pub fn share(&mut self, showing: bool) {
        self.server.check_watched();
        in_use::set(in_use::SCREEN, !self.server.watched.watchers.is_empty());
        if !showing {
            return;
        }
        for index in 0..self.server.watched.watchers.len() {
            let watcher = &self.server.watched.watchers[index];
            let view = watcher.view;
            if !watcher.is_ready(view.size(&self.server, LARGEST)) {
                continue;
            }
            let screen = self.server.pointer_screen();
            let at = self.server.seat.pointer - screen.origin.to_vec2();
            let place = self.pointer_in(view).filter(|_| watcher.sees_pointer);
            let pointer = place.map(|it| (it * at, self.cursor()));
            if !watcher.is_stale && watcher.pointer == pointer {
                continue;
            }
            let top = place
                .zip(pointer.as_ref())
                .and_then(|(place, (_, cursor))| {
                    let renderer = &mut self.renderer;
                    let mut top = self.pointer.draw(cursor, &self.server, renderer)?;
                    top.clip_rect = place * top.clip_rect;
                    if let Primitive::Mesh(mesh) = &mut top.primitive {
                        mesh.transform(place);
                    }
                    Some(top)
                });
            let Some(shot) = self.shoot(view, LARGEST, top) else {
                continue;
            };
            let watcher = &mut self.server.watched.watchers[index];
            (watcher.is_stale, watcher.pointer) = (false, pointer);
            if let Some(frame) = watcher.frame.take() {
                let mut display = self.display.handle();
                self.renderer
                    .develop(shot, move |picture| frame.finish(picture, &mut display));
            }
        }
    }
}
