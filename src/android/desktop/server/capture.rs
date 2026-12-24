//! What others see of the screen in a call: `ext_image_copy_capture_manager_v1`, and the lists of
//! what there is to see. Only the portal gets to know them: see `dbus/portal.rs`.

use std::sync::{Mutex, PoisonError};

use egui::Pos2;
use rustix::time::{clock_gettime, ClockId};
use wayland_protocols::ext::{
    foreign_toplevel_list::v1::server::{
        ext_foreign_toplevel_handle_v1::ExtForeignToplevelHandleV1,
        ext_foreign_toplevel_list_v1::{self, ExtForeignToplevelListV1},
    },
    image_capture_source::v1::server::{
        ext_foreign_toplevel_image_capture_source_manager_v1::{
            self, ExtForeignToplevelImageCaptureSourceManagerV1,
        },
        ext_output_image_capture_source_manager_v1::{self, ExtOutputImageCaptureSourceManagerV1},
    },
    image_copy_capture::v1::server::{
        ext_image_copy_capture_frame_v1::{self, Error, ExtImageCopyCaptureFrameV1, FailureReason},
        ext_image_copy_capture_manager_v1::{self, ExtImageCopyCaptureManagerV1, Options},
        ext_image_copy_capture_session_v1::{self, ExtImageCopyCaptureSessionV1},
    },
};
use wayland_server::{
    backend::ClientId,
    protocol::{wl_buffer::WlBuffer, wl_output::Transform, wl_shm::Format},
    Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource, WEnum,
};

use super::{menus::is_program, Buffer, Cursor, Inert, Server};
use crate::android::desktop::{
    capture::View,
    render::Rows,
    windows::{Window, WindowId},
};

/// The longer side of the pictures, in pixels.
pub const LARGEST: f32 = 1600.0;

#[derive(Default)]
pub struct Watched {
    pub watchers: Vec<Watcher>,
    lists: Vec<ExtForeignToplevelListV1>,
    handles: Vec<ExtForeignToplevelHandleV1>,
}

/// Someone who sees the screen or a window.
pub struct Watcher {
    session: ExtImageCopyCaptureSessionV1,
    pub view: View,
    pub sees_pointer: bool,
    size: [u32; 2],
    /// Where the next picture goes, once it is asked for.
    pub frame: Option<Frame>,
    /// There is something new to see.
    pub is_stale: bool,
    /// What the last picture had of the pointer.
    pub pointer: Option<(Pos2, Cursor)>,
}

pub struct Frame {
    frame: ExtImageCopyCaptureFrameV1,
    buffer: WlBuffer,
}

impl Frame {
    /// Hand over the picture, from any thread.
    pub fn finish(self, picture: Rows, display: &mut DisplayHandle) {
        let Self { frame, buffer } = self;
        if let Some(buffer) = Buffer::of(&buffer) {
            buffer.write(picture);
            frame.damage(0, 0, buffer.width, buffer.height);
        }
        frame.transform(Transform::Normal);
        let now = clock_gettime(ClockId::Monotonic);
        let seconds = now.tv_sec as u64;
        frame.presentation_time((seconds >> 32) as u32, seconds as u32, now.tv_nsec as u32);
        frame.ready();
        let _ = display.flush_clients();
    }
}

impl Watcher {
    /// Whether it waits for a picture of this size, as from `View::size`.
    pub fn is_ready(&self, size: Option<([u32; 2], f32)>) -> bool {
        let awaits = self.frame.as_ref().is_some_and(|it| it.frame.is_alive());
        awaits && size.is_some_and(|(size, _)| size == self.size)
    }

    fn end(self) {
        if let Some(Frame { frame, .. }) = self.frame {
            frame.failed(FailureReason::Stopped);
        }
        self.session.stopped();
    }

    fn resize(&mut self, size: [u32; 2]) {
        self.size = size;
        self.is_stale = true;
        self.session.buffer_size(size[0], size[1]);
        self.session.shm_format(Format::Xrgb8888);
        self.session.done();
        if let Some(Frame { frame, .. }) = self.frame.take() {
            frame.failed(FailureReason::BufferConstraints);
        }
    }
}

impl Server {
    pub fn is_watched(&self, view: View) -> bool {
        self.watched.watchers.iter().any(|it| it.view == view)
    }

    /// There is something new to see of these.
    pub fn changed(&mut self, is_one: impl Fn(View) -> bool) {
        for watcher in &mut self.watched.watchers {
            watcher.is_stale |= is_one(watcher.view);
        }
    }

    pub fn stop_sharing(&mut self) {
        self.watched.watchers.drain(..).for_each(Watcher::end);
    }

    /// Tell those that watch something that has another size now, or is gone.
    pub fn check_watched(&mut self) {
        for index in (0..self.watched.watchers.len()).rev() {
            let Watcher { view, size, .. } = self.watched.watchers[index];
            match view.size(self, LARGEST) {
                None => self.watched.watchers.remove(index).end(),
                // A window that the user resizes would need new buffers all the time.
                Some((now, _)) if now != size && self.grab.is_none() => {
                    self.watched.watchers[index].resize(now);
                }
                _ => {}
            }
        }
    }

    /// A window opened.
    pub fn list(&mut self, id: WindowId) {
        self.watched.lists.retain(|it| it.is_alive());
        if let Some(window) = self.find(id) {
            let lists = self.watched.lists.iter();
            let handles: Vec<_> = lists.filter_map(|it| self.handle(it, window)).collect();
            self.watched.handles.extend(handles);
        }
    }

    pub fn unlist(&mut self, id: WindowId) {
        self.watched.handles.retain(|it| {
            let is_gone = window_of(it) == Some(id);
            if is_gone {
                it.closed();
            }
            !is_gone && it.is_alive()
        });
    }

    fn handle(
        &self,
        list: &ExtForeignToplevelListV1,
        window: &Window,
    ) -> Option<ExtForeignToplevelHandleV1> {
        let handle = list
            .client()?
            .create_resource::<ExtForeignToplevelHandleV1, _, Self>(
                &self.display,
                list.version(),
                Inert(window.id),
            )
            .ok()?;
        list.toplevel(&handle);
        handle.identifier(window.id.to_string());
        handle.title(window.title());
        handle.app_id(window.app_id.clone());
        handle.done();
        Some(handle)
    }
}

fn window_of(handle: &ExtForeignToplevelHandleV1) -> Option<WindowId> {
    handle.data::<Inert<WindowId>>().map(|Inert(id)| *id)
}

/// The system cuts its name off.
fn is_portal(client: &Client) -> bool {
    is_program(client, "xdg-desktop-por")
}

pub struct ForPortal;

impl<I: Resource + 'static> GlobalDispatch<I, ForPortal> for Server
where
    Self: Dispatch<I, ()>,
{
    fn bind(
        _: &mut Self,
        _: &DisplayHandle,
        _: &Client,
        resource: New<I>,
        _: &ForPortal,
        init: &mut DataInit<'_, Self>,
    ) {
        init.init(resource, ());
    }

    fn can_view(client: Client, _: &ForPortal) -> bool {
        is_portal(&client)
    }
}

impl GlobalDispatch<ExtForeignToplevelListV1, ()> for Server {
    fn bind(
        server: &mut Self,
        _: &DisplayHandle,
        _: &Client,
        resource: New<ExtForeignToplevelListV1>,
        _: &(),
        init: &mut DataInit<'_, Self>,
    ) {
        let list = init.init(resource, ());
        let windows = server.windows.iter().filter(|it| it.mapped);
        let handles: Vec<_> = windows.filter_map(|it| server.handle(&list, it)).collect();
        server.watched.handles.extend(handles);
        server.watched.lists.push(list);
    }

    fn can_view(client: Client, _: &()) -> bool {
        is_portal(&client)
    }
}

impl Dispatch<ExtForeignToplevelListV1, ()> for Server {
    fn request(
        server: &mut Self,
        _: &Client,
        list: &ExtForeignToplevelListV1,
        request: ext_foreign_toplevel_list_v1::Request,
        _: &(),
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        server.watched.lists.retain(|it| it != list);
        if let ext_foreign_toplevel_list_v1::Request::Stop = request {
            list.finished();
        }
    }
}

impl Dispatch<ExtOutputImageCaptureSourceManagerV1, ()> for Server {
    fn request(
        server: &mut Self,
        _: &Client,
        _: &ExtOutputImageCaptureSourceManagerV1,
        request: ext_output_image_capture_source_manager_v1::Request,
        _: &(),
        _: &DisplayHandle,
        init: &mut DataInit<'_, Self>,
    ) {
        use ext_output_image_capture_source_manager_v1::Request::CreateSource;
        if let CreateSource { source, output } = request {
            let screen = server.screen_of_output(&output);
            init.init(source, Inert(screen.map(|it| View::Screen(it.id))));
        }
    }
}

impl Dispatch<ExtForeignToplevelImageCaptureSourceManagerV1, ()> for Server {
    fn request(
        _: &mut Self,
        _: &Client,
        _: &ExtForeignToplevelImageCaptureSourceManagerV1,
        request: ext_foreign_toplevel_image_capture_source_manager_v1::Request,
        _: &(),
        _: &DisplayHandle,
        init: &mut DataInit<'_, Self>,
    ) {
        use ext_foreign_toplevel_image_capture_source_manager_v1::Request::CreateSource;
        if let CreateSource {
            source,
            toplevel_handle,
        } = request
        {
            init.init(source, Inert(window_of(&toplevel_handle).map(View::Window)));
        }
    }
}

impl Dispatch<ExtImageCopyCaptureManagerV1, ()> for Server {
    fn request(
        server: &mut Self,
        _: &Client,
        manager: &ExtImageCopyCaptureManagerV1,
        request: ext_image_copy_capture_manager_v1::Request,
        _: &(),
        _: &DisplayHandle,
        init: &mut DataInit<'_, Self>,
    ) {
        use ext_image_copy_capture_manager_v1::Request;
        match request {
            Request::CreateSession {
                session,
                source,
                options,
            } => {
                let session = init.init(session, ());
                let view = source.data::<Inert<Option<View>>>();
                let view = view.and_then(|Inert(it)| *it);
                let Some((view, size)) =
                    view.and_then(|it| Some((it, it.size(server, LARGEST)?.0)))
                else {
                    return session.stopped();
                };
                let mut watcher = Watcher {
                    session,
                    view,
                    sees_pointer: matches!(options, WEnum::Value(it) if it.contains(Options::PaintCursors)),
                    size,
                    frame: None,
                    is_stale: true,
                    pointer: None,
                };
                watcher.resize(size);
                server.watched.watchers.push(watcher);
                // A window of ours is only drawn apart from the others while someone sees it.
                server.stale_layout = true;
            }
            // Nobody asks for it: our portal only has the pointer in the picture.
            Request::CreatePointerCursorSession { .. } => {
                manager.post_error(0u32, "there are no pictures of the pointer alone");
            }
            _ => {}
        }
    }
}

impl Dispatch<ExtImageCopyCaptureSessionV1, ()> for Server {
    fn request(
        _: &mut Self,
        _: &Client,
        session: &ExtImageCopyCaptureSessionV1,
        request: ext_image_copy_capture_session_v1::Request,
        _: &(),
        _: &DisplayHandle,
        init: &mut DataInit<'_, Self>,
    ) {
        if let ext_image_copy_capture_session_v1::Request::CreateFrame { frame } = request {
            init.init(frame, (session.clone(), Mutex::default()));
        }
    }

    fn destroyed(server: &mut Self, _: ClientId, session: &ExtImageCopyCaptureSessionV1, _: &()) {
        let watchers = &mut server.watched.watchers;
        watchers.retain(|it| it.session != *session);
    }
}

/// The session it belongs to, and what it shall be drawn to.
type FrameData = (ExtImageCopyCaptureSessionV1, Mutex<Option<WlBuffer>>);

impl Dispatch<ExtImageCopyCaptureFrameV1, FrameData> for Server {
    fn request(
        server: &mut Self,
        _: &Client,
        frame: &ExtImageCopyCaptureFrameV1,
        request: ext_image_copy_capture_frame_v1::Request,
        (session, buffer): &FrameData,
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        use ext_image_copy_capture_frame_v1::Request;
        let mut attached = buffer.lock().unwrap_or_else(PoisonError::into_inner);
        match request {
            Request::AttachBuffer { buffer } => *attached = Some(buffer),
            Request::Capture => {
                let Some(buffer) = attached.take() else {
                    return frame.post_error(Error::NoBuffer, "there is no buffer");
                };
                let mut watchers = server.watched.watchers.iter_mut();
                let Some(watcher) = watchers.find(|it| it.session == *session) else {
                    return frame.failed(FailureReason::Stopped);
                };
                let size = Buffer::of(&buffer).map(|it| [it.width as u32, it.height as u32]);
                if size != Some(watcher.size) {
                    return frame.failed(FailureReason::BufferConstraints);
                }
                let frame = frame.clone();
                // The last one stays without an answer when the portal gave up on it.
                watcher.frame = Some(Frame { frame, buffer });
            }
            _ => {}
        }
    }
}
