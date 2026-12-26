//! What the mouse pointer looks like. Android draws that of a mouse on the phone's screen, we do all
//! others.

use android_activity::AndroidApp;
use egui::{
    epaint::Primitive, vec2, ClippedPrimitive, Color32, ColorImage, CursorIcon, Mesh, Pos2, Rect,
    TextureId, Vec2,
};
use jni::{
    objects::{JObject, JValue},
    JNIEnv,
};
use wayland_server::Resource;

use super::{
    render::{Renderer, CURSOR},
    server::{Cursor, Server},
    shell::icons::rasterize,
};
use crate::android::utils::ndk::with_activity;

/// Of our shapes, in points.
const SIZE: f32 = 26.0;

#[derive(Default)]
pub struct Pointer {
    /// What Android was told last, and at which scale.
    told: Option<(Cursor, f32)>,
    /// The shape that is on the GPU, and at which scale.
    loaded: Option<(CursorIcon, f32)>,
}

impl Pointer {
    /// Draw it where it is on its screen, on top of everything.
    pub fn draw(
        &mut self,
        cursor: &Cursor,
        server: &Server,
        renderer: &mut Renderer,
    ) -> Option<ClippedPrimitive> {
        let screen = server.pointer_screen();
        let (at, scale) = (server.seat.pointer - screen.origin.to_vec2(), screen.scale);
        let (texture, uv, size, tip) = match cursor {
            Cursor::Hidden => return None,
            Cursor::Picture(surface, tip) => {
                let surface = server.surfaces.get(&surface.id())?;
                (surface.picture?.texture, surface.uv(), surface.size, *tip)
            }
            Cursor::Icon(icon) => {
                if self.loaded != Some((*icon, scale)) {
                    renderer.load(CURSOR, &shape(*icon, scale)?);
                    self.loaded = Some((*icon, scale));
                }
                (CURSOR, whole(), Vec2::splat(SIZE), lines(*icon).0)
            }
        };
        let all = Rect::from_min_size(Pos2::ZERO, screen.size());
        // Some of it is in sight at the edges, too.
        let corner = (at - tip).min(all.max - Vec2::splat(10.0));
        let rect = screen.snap_rect(Rect::from_min_size(corner, size));
        Some(quad(texture, rect, uv, all))
    }

    /// Have Android draw it like this. `redrawn`: the client changed the picture.
    pub fn tell(
        &mut self,
        android_app: &AndroidApp,
        cursor: Cursor,
        redrawn: bool,
        server: &Server,
        renderer: &mut Renderer,
    ) {
        let scale = server.pointer_screen().scale;
        let now = Some((cursor, scale));
        if self.told == now && !redrawn {
            return;
        }
        let picture = match &now {
            Some((Cursor::Icon(icon), _)) => {
                shape(*icon, scale).map(|image| (image, Vec2::splat(SIZE), lines(*icon).0))
            }
            Some((Cursor::Picture(surface, tip), _)) => {
                let surface = server.surfaces.get(&surface.id());
                let surface = surface.filter(|it| it.has_pixels());
                let picture = surface.and_then(|it| Some((it.picture?, it.size)));
                picture.map(|(picture, size)| {
                    let (width, height) = picture.size;
                    let all = Rect::from_min_size(Pos2::ZERO, vec2(width as f32, height as f32));
                    let shape = [quad(picture.texture, all, whole(), all)];
                    let pixels = [width as u32, height as u32];
                    let shot = renderer.shoot(&shape, None, pixels, 1.0);
                    (renderer.develop_now(shot), size, *tip)
                })
            }
            _ => None,
        };
        self.told = now;
        let picture = picture.map(|(image, size, tip)| (image, size * scale, tip * scale));
        with_activity(android_app, |env, activity| {
            set_icon(env, activity, picture)
        });
    }
}

/// All of a texture.
fn whole() -> Rect {
    Rect::from_min_size(Pos2::ZERO, Vec2::splat(1.0))
}

/// A part of a texture in this rectangle, for the GPU.
pub fn quad(texture: TextureId, rect: Rect, uv: Rect, clip_rect: Rect) -> ClippedPrimitive {
    let mut mesh = Mesh::with_texture(texture);
    mesh.add_rect_with_uv(rect, uv, Color32::WHITE);
    ClippedPrimitive {
        clip_rect,
        primitive: Primitive::Mesh(mesh),
    }
}

/// Without a picture there is no pointer to see. Sizes are in pixels.
fn set_icon(
    env: &mut JNIEnv,
    activity: &JObject,
    picture: Option<(ColorImage, Vec2, Vec2)>,
) -> jni::errors::Result<()> {
    const POINTER: &str = "android/view/PointerIcon";
    let icon = match picture {
        Some((mut image, size, tip)) => {
            let bitmap = "android/graphics/Bitmap";
            let config = "Landroid/graphics/Bitmap$Config;";
            let format =
                env.get_static_field("android/graphics/Bitmap$Config", "ARGB_8888", config)?;
            let [width, height] = image.resolution().map(|it| JValue::Int(it as i32));
            let signature = format!("(II{config})L{bitmap};");
            let arguments = [width, height, format.borrow()];
            let picture = env
                .call_static_method(bitmap, "createBitmap", signature, &arguments)?
                .l()?;
            let pixels = image.pixels_mut();
            let (start, length) = (pixels.as_mut_ptr().cast(), pixels.len() * 4);
            let buffer = unsafe { env.new_direct_byte_buffer(start, length) }?;
            let signature = "(Ljava/nio/Buffer;)V";
            env.call_method(
                &picture,
                "copyPixelsFromBuffer",
                signature,
                &[(&buffer).into()],
            )?;
            let signature = format!("(L{bitmap};IIZ)L{bitmap};");
            let [width, height] =
                [size.x, size.y].map(|it| JValue::Int(it.round().max(1.0) as i32));
            let arguments = [(&picture).into(), width, height, JValue::Bool(1)];
            let picture = env
                .call_static_method(bitmap, "createScaledBitmap", signature, &arguments)?
                .l()?;
            let tip = tip.clamp(Vec2::ZERO, (size - Vec2::splat(1.0)).max(Vec2::ZERO));
            let signature = format!("(L{bitmap};FF)L{POINTER};");
            let arguments = [
                (&picture).into(),
                JValue::Float(tip.x),
                JValue::Float(tip.y),
            ];
            env.call_static_method(POINTER, "create", signature, &arguments)?
        }
        None => {
            let signature = format!("(Landroid/content/Context;I)L{POINTER};");
            // `TYPE_NULL`
            let arguments = [activity.into(), JValue::Int(0)];
            env.call_static_method(POINTER, "getSystemIcon", signature, &arguments)?
        }
    };
    let window = env
        .call_method(activity, "getWindow", "()Landroid/view/Window;", &[])?
        .l()?;
    let view = env
        .call_method(window, "getDecorView", "()Landroid/view/View;", &[])?
        .l()?;
    env.call_method(
        view,
        "setPointerIcon",
        format!("(L{POINTER};)V"),
        &[icon.borrow()],
    )?;
    Ok(())
}

fn shape(icon: CursorIcon, scale: f32) -> Option<ColorImage> {
    let (_, solid, lines) = lines(icon);
    let paths = if solid {
        format!(
            r##"<path d="{lines}" fill="#06140c" stroke="#f4fff6" stroke-width="2.6" paint-order="stroke"/>"##
        )
    } else {
        format!(
            r##"<path d="{lines}" stroke="#f4fff6" stroke-width="4.6"/><path d="{lines}" stroke="#06140c" stroke-width="2"/>"##
        )
    };
    let svg = format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 26 26" fill="none" stroke-linecap="round" stroke-linejoin="round">{paths}</svg>"##
    );
    rasterize(svg.as_bytes(), (SIZE * scale).round() as u32)
}

/// The tip, whether it is a solid shape or lines, and its path, in a square of 26 units.
fn lines(icon: CursorIcon) -> (Vec2, bool, &'static str) {
    let center = vec2(13.0, 13.0);
    match icon {
        CursorIcon::PointingHand => (
            vec2(10.6, 2.5),
            true,
            "M9 13.5V4.4a1.6 1.6 0 0 1 3.2 0V10a1.5 1.5 0 0 1 3 .3 1.5 1.5 0 0 1 2.9.5 1.4 1.4 0 0 1 2.7.7v4.7c0 3.6-2.3 6-5.6 6h-1.6c-2.3 0-3.6-1-4.7-2.9l-3.3-5.2A1.5 1.5 0 0 1 8 12.3z",
        ),
        CursorIcon::Grab | CursorIcon::AllScroll => (
            center,
            true,
            "M8.2 13V6.4a1.4 1.4 0 0 1 2.8 0V5a1.4 1.4 0 0 1 2.8 0v1a1.4 1.4 0 0 1 2.8 0v1.6a1.4 1.4 0 0 1 2.8 0V16c0 3.6-2.2 5.8-5.5 5.8h-1.1c-2.2 0-3.5-.9-4.6-2.8l-3.1-4.9a1.5 1.5 0 0 1 2.4-1.7z",
        ),
        CursorIcon::Grabbing => (
            center,
            true,
            "M8.2 13v-2.4a1.4 1.4 0 0 1 2.8 0V9.8a1.4 1.4 0 0 1 2.8 0v.3a1.4 1.4 0 0 1 2.8 0v.7a1.4 1.4 0 0 1 2.8 0V16c0 3.6-2.2 5.8-5.5 5.8h-1.1c-3.2 0-5.9-2.2-5.9-5.4 0-1.7.2-2.7 1.3-3.4z",
        ),
        CursorIcon::Text | CursorIcon::VerticalText => (center, false, "M10.5 5h5M13 5v16M10.5 21h5"),
        CursorIcon::Crosshair => (center, false, "M13 5v16M5 13h16"),
        CursorIcon::Move => (
            center,
            false,
            "M13 4v18M4 13h18M10.5 6.5L13 4l2.5 2.5M10.5 19.5L13 22l2.5-2.5M6.5 10.5L4 13l2.5 2.5M19.5 10.5L22 13l-2.5 2.5",
        ),
        CursorIcon::ResizeHorizontal => (center, false, "M4 13h18M8 9l-4 4 4 4M18 9l4 4-4 4"),
        CursorIcon::ResizeVertical => (center, false, "M13 4v18M9 8l4-4 4 4M9 18l4 4 4-4"),
        CursorIcon::ResizeNwSe => (center, false, "M6 6l14 14M6 12V6h6M20 14v6h-6"),
        CursorIcon::ResizeNeSw => (center, false, "M20 6L6 20M14 6h6v6M12 20H6v-6"),
        CursorIcon::NotAllowed | CursorIcon::NoDrop => (
            center,
            false,
            "M13 5a8 8 0 1 0 0 16 8 8 0 0 0 0-16zM7.5 7.5l11 11",
        ),
        CursorIcon::Wait | CursorIcon::Progress => (
            center,
            false,
            "M7.5 4.5h11M7.5 21.5h11M9 4.5V8l4 5 4-5V4.5M9 21.5V18l4-5 4 5v3.5",
        ),
        _ => (
            vec2(5.0, 3.0),
            true,
            "M5 3v17l4.4-4.1 2.9 6.4 3-1.3-2.9-6.4 6-.5z",
        ),
    }
}
