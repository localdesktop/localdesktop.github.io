//! Pictures of what is on the screen, for the user and for programs.

use egui::{emath::TSTransform, vec2, Pos2, Rect};

use super::{
    cursor::quad,
    render::Shot,
    windows::{Content, WindowId},
    Desktop,
};

/// What there can be a picture of.
pub enum View {
    Screen(i32),
    /// A part of a screen, in points from its corner.
    Area(i32, Rect),
    /// The content of a Linux app's window, also where others cover it. Of ours, what can be seen.
    Window(WindowId),
}

impl Desktop {
    /// Take one, as sharp as the screen and without the pointer. `Renderer::develop` has it once
    /// the GPU is done, which is a few milliseconds later.
    pub fn shoot(&mut self, view: View) -> Option<Shot> {
        let server = &self.server;
        match view {
            View::Screen(id) => self.shoot(View::Area(id, Rect::EVERYTHING)),
            View::Area(id, area) => {
                let index = server.screens.iter().position(|it| it.id == id)?;
                let screen = &server.screens[index];
                let (width, height, scale) = screen.mode();
                let all = Rect::from_min_size(Pos2::ZERO, vec2(width as f32, height as f32));
                let area = (area * scale).round().intersect(all);
                let corners = [area.left(), area.top(), area.right(), area.bottom()];
                let shapes = self.shell.shapes.get(index)?;
                let size = [width as u32, height as u32];
                area.is_positive().then(|| {
                    let area = corners.map(|it| it as i32);
                    self.renderer.shoot(shapes, size, scale, area)
                })
            }
            View::Window(id) => {
                let window = server.find(id)?;
                let Content::Client(client) = &window.content else {
                    let screen = server.screen(window.screen);
                    let frame = window.frame_rect(server);
                    let area = frame.translate(-screen.origin.to_vec2());
                    return self.shoot(View::Area(screen.id, area));
                };
                let geometry = server.geometry(&client.surface);
                let scale = window.scale(server);
                let size = (geometry.size() * scale).round();
                let all = Rect::from_min_size(Pos2::ZERO, geometry.size());
                let mut shapes = Vec::new();
                let start = TSTransform::from_translation(-geometry.min.to_vec2());
                server.visit(&client.surface, start, &mut |_, surface, place| {
                    if let Some(picture) = surface.picture {
                        let rect = place * Rect::from_min_size(Pos2::ZERO, surface.size);
                        let rect = (rect * scale).round() / scale;
                        shapes.push(quad(picture.texture, rect, surface.uv(), all));
                    }
                });
                (size.min_elem() > 0.0).then(|| {
                    let area = [0, 0, size.x as i32, size.y as i32];
                    let size = [size.x as u32, size.y as u32];
                    self.renderer.shoot(&shapes, size, scale, area)
                })
            }
        }
    }
}
