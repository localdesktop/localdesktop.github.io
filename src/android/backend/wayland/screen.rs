//! Copies the desktop into Android's windows.

use ndk::native_window::NativeWindow;
use ndk_sys::{
    ANativeWindow_Buffer, ANativeWindow_LegacyFormat, ANativeWindow_lock,
    ANativeWindow_setBuffersGeometry, ANativeWindow_unlockAndPost, ARect,
};

use super::{server::Area, window::Buffer};

const FORMAT: i32 = ANativeWindow_LegacyFormat::WINDOW_FORMAT_RGBX_8888.0 as i32;

/// Draw this area of the desktop, black where it has no pixels, and the cursor on top.
pub fn show(
    window: &NativeWindow,
    [left, top, right, bottom]: Area,
    desktop: Option<&Buffer>,
    cursor: Option<(&Buffer, (i32, i32))>,
) {
    let window = window.ptr().as_ptr();
    let mut area = ARect {
        left,
        top,
        right,
        bottom,
    };
    let (pixels, stride) = unsafe {
        // Each new window starts with two bytes per pixel.
        ANativeWindow_setBuffersGeometry(window, 0, 0, FORMAT);
        let mut buffer = std::mem::zeroed::<ANativeWindow_Buffer>();
        // Enlarges the area to what the window doesn't have from the last frame.
        let error = ANativeWindow_lock(window, &mut buffer, &mut area);
        if error != 0 {
            log::warn!("Failed to draw to the window: error {error}");
            return;
        }
        let size = (buffer.stride * buffer.height) as usize;
        let pixels = std::slice::from_raw_parts_mut(buffer.bits.cast::<[u8; 4]>(), size);
        (pixels, buffer.stride as usize)
    };
    let mut cursor_row = vec![[0; 4]; cursor.map_or(0, |(cursor, _)| cursor.width as usize)];
    for y in area.top..area.bottom {
        let row = &mut pixels[y as usize * stride..][area.left as usize..area.right as usize];
        let shown = desktop.map_or(0, |desktop| desktop.read(area.left, y, row));
        row[shown..].fill([0; 4]);
        if let Some((cursor, (cursor_x, cursor_y))) = cursor {
            let count = cursor.read(0, y - cursor_y, &mut cursor_row);
            for (x, over) in (cursor_x..).zip(&cursor_row[..count]) {
                if (area.left..area.right).contains(&x) {
                    blend(&mut row[(x - area.left) as usize], *over);
                }
            }
        }
    }
    unsafe { ANativeWindow_unlockAndPost(window) };
}

/// Wayland's colors are premultiplied with alpha.
fn blend(under: &mut [u8; 4], over: [u8; 4]) {
    let rest = 255 - over[3] as u32;
    for (under, over) in under.iter_mut().zip(over) {
        *under = over.saturating_add((*under as u32 * rest / 255) as u8);
    }
}
