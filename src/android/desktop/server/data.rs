//! Copy and paste between Linux apps, and with the rest of the desktop.

use std::{
    fs::File,
    io::{pipe, Read, Write},
    os::fd::{AsFd, OwnedFd},
    path::PathBuf,
    sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError},
    thread,
};

use wayland_protocols::wp::primary_selection::zv1::server::{
    zwp_primary_selection_device_manager_v1::{self, ZwpPrimarySelectionDeviceManagerV1},
    zwp_primary_selection_device_v1::{self, ZwpPrimarySelectionDeviceV1},
    zwp_primary_selection_offer_v1::{self, ZwpPrimarySelectionOfferV1},
    zwp_primary_selection_source_v1::{self, ZwpPrimarySelectionSourceV1},
};
use wayland_server::{
    backend::ClientId,
    protocol::{
        wl_data_device::{self, WlDataDevice},
        wl_data_device_manager::{self, DndAction, WlDataDeviceManager},
        wl_data_offer::{self, WlDataOffer},
        wl_data_source::{self, WlDataSource},
        wl_surface::WlSurface,
    },
    Client, DataInit, Dispatch, DisplayHandle, Resource, WEnum,
};

use super::{
    drag::{Drag, Icon},
    seat::of,
    Server,
};
use crate::android::{clipboard::PICTURES, desktop::dbus};

/// The names of plain text, the best first.
pub(super) const TEXT: [&str; 5] = [
    "text/plain;charset=utf-8",
    "UTF8_STRING",
    "text/plain",
    "STRING",
    "TEXT",
];
/// The addresses of files, and of other things.
pub const URI_LIST: &str = "text/uri-list";

/// A Linux app that hands out what it copied, or what is selected in it.
#[derive(Clone, Debug, PartialEq)]
pub enum Source {
    Copied(WlDataSource),
    Selected(ZwpPrimarySelectionSourceV1),
}

/// What a source has.
#[derive(Default)]
pub struct Offered {
    types: Vec<String>,
    /// What can be done with it, if it is dragged.
    actions: Option<DndAction>,
}

/// Something that can be pasted.
#[derive(Clone, Debug)]
pub enum Selection {
    /// By a Linux app. What we know of it can be pasted when the app is gone.
    Client(Source, Arc<OnceLock<Selection>>),
    /// By something else: its MIME types and content.
    Ours(Vec<String>, Arc<[u8]>),
}

impl Source {
    fn offered(&self) -> Option<MutexGuard<'_, Offered>> {
        let offered = match self {
            Self::Copied(source) => source.data::<Mutex<Offered>>(),
            Self::Selected(source) => source.data::<Mutex<Offered>>(),
        };
        offered.map(|it| it.lock().unwrap_or_else(PoisonError::into_inner))
    }

    fn cancelled(&self) {
        match self {
            Self::Copied(source) => source.cancelled(),
            Self::Selected(source) => source.cancelled(),
        }
    }
}

impl From<Source> for Selection {
    fn from(source: Source) -> Self {
        Self::Client(source, Arc::default())
    }
}

impl From<String> for Selection {
    fn from(text: String) -> Self {
        Self::Ours(TEXT.map(Into::into).into(), text.into_bytes().into())
    }
}

/// Files, by their addresses.
impl From<&[PathBuf]> for Selection {
    fn from(files: &[PathBuf]) -> Self {
        let addresses = files.iter().flat_map(reqwest::Url::from_file_path);
        let addresses: Vec<_> = addresses.map(String::from).collect();
        let types = [URI_LIST].into_iter().chain(TEXT).map(Into::into);
        Self::Ours(types.collect(), addresses.join("\r\n").into_bytes().into())
    }
}

/// The files in a `URI_LIST`.
pub fn paths(list: &[u8]) -> Vec<PathBuf> {
    let list = String::from_utf8_lossy(list);
    list.lines().filter_map(dbus::path).collect()
}

impl Selection {
    pub fn mime_types(&self) -> Vec<String> {
        match self {
            Self::Client(source, _) => source.offered().map_or(Vec::new(), |it| it.types.clone()),
            Self::Ours(types, _) => types.clone(),
        }
    }

    pub fn has(&self, mime_type: &str) -> bool {
        self.mime_types().iter().any(|it| it == mime_type)
    }

    /// What can be done with it where it is dropped.
    pub(super) fn actions(&self) -> DndAction {
        match self {
            Self::Client(source, _) => source.offered().and_then(|it| it.actions),
            Self::Ours(..) => Some(DndAction::Copy | DndAction::Move),
        }
        .unwrap_or(DndAction::Copy)
    }

    /// If this `URI_LIST` is of a picture on a web page: browsers hand it over themselves.
    pub(super) fn picture(&self, list: &[u8]) -> Option<(String, File)> {
        let list = String::from_utf8_lossy(list);
        let address = reqwest::Url::parse(list.lines().next()?).ok()?;
        if address.scheme() == "file" {
            return None;
        }
        let path = dbus::path(&format!("file://{}", address.path()));
        let path = path.filter(|it| it.file_name().is_some());
        let path = path.unwrap_or_else(|| "Picture".into());
        let same = path.extension().unwrap_or_default().to_string_lossy();
        let mut wanted = [format!("image/{same}")]
            .into_iter()
            .chain(PICTURES.map(Into::into));
        let mime_type = wanted.find(|it| self.has(it))?;
        let name = path.with_extension(mime_type.trim_start_matches("image/"));
        let name = name.file_name()?.to_string_lossy().into_owned();
        let (reader, writer) = pipe().ok()?;
        self.send(mime_type, writer.into());
        Some((name, OwnedFd::from(reader).into()))
    }

    /// The MIME type to ask for when all that matters is the text.
    pub fn text_type(&self) -> Option<String> {
        let mut types = self.mime_types();
        let best = TEXT
            .iter()
            .find_map(|text| types.iter().position(|it| it.eq_ignore_ascii_case(text)));
        best.map(|index| types.swap_remove(index))
    }

    /// Write it to `file`, without waiting for whoever reads that.
    pub fn send(&self, mime_type: String, file: OwnedFd) {
        match self {
            Self::Client(Source::Copied(it), _) => it.send(mime_type, file.as_fd()),
            Self::Client(Source::Selected(it), _) => it.send(mime_type, file.as_fd()),
            Self::Ours(_, content) => {
                let content = content.clone();
                thread::spawn(move || File::from(file).write_all(&content));
            }
        }
    }

    /// Once it is known, it can be pasted even when the app is gone.
    pub fn keep(&self, content: Selection) {
        if let Self::Client(_, known) = self {
            let _ = known.set(content);
        }
    }

    /// Hand its content to `then` on another thread. That is empty if there are more bytes than
    /// `limit`.
    pub fn read(
        &self,
        mime_type: String,
        limit: usize,
        then: impl FnOnce(Vec<u8>) + Send + 'static,
    ) {
        let (reader, writer) = match pipe() {
            Ok(pipe) => pipe,
            Err(error) => return log::error!("Failed to read what was copied: {error}"),
        };
        self.send(mime_type, writer.into());
        thread::spawn(move || {
            let mut content = Vec::new();
            let result = reader.take(limit as u64 + 1).read_to_end(&mut content);
            if !result.is_ok_and(|length| length <= limit) {
                content.clear();
            }
            then(content);
        });
    }
}

#[derive(Default)]
pub struct Data {
    pub(super) devices: Vec<WlDataDevice>,
    primary_devices: Vec<ZwpPrimarySelectionDeviceV1>,
    pub selection: Option<Selection>,
    /// Copied by a Linux app, and not on Android's clipboard yet.
    pub is_new: bool,
    /// The text that is selected right now, which the middle button pastes.
    pub primary: Option<Selection>,
    pub drag: Option<Drag>,
    pub(super) dropped: Option<(WlDataSource, Vec<WlDataOffer>)>,
}

impl Server {
    pub fn select(&mut self, selection: Option<Selection>) {
        self.data.is_new = matches!(selection, Some(Selection::Client(..)));
        let old = std::mem::replace(&mut self.data.selection, selection);
        self.selected(old);
    }

    pub fn select_primary(&mut self, selection: Option<Selection>) {
        let old = std::mem::replace(&mut self.data.primary, selection);
        self.selected(old);
    }

    fn selected(&self, old: Option<Selection>) {
        if let Some(Selection::Client(old, _)) = old {
            // GTK 3 selects the same twice.
            let now = [&self.data.selection, &self.data.primary];
            if now.iter().all(|it| left_over(it, &old).is_none()) {
                old.cancelled();
            }
        }
        if let Some(focus) = &self.seat.keyboard_focus {
            self.offer_selection(focus);
        }
    }

    /// Tell the app that now has the keys what it can paste.
    pub(super) fn offer_selection(&self, focus: &WlSurface) {
        of(&self.data.devices, focus).for_each(|it| self.offer_copied(it));
        of(&self.data.primary_devices, focus).for_each(|it| self.offer_selected(it));
    }

    fn offer_copied(&self, device: &WlDataDevice) {
        let selection = self.data.selection.as_ref();
        let offer = selection.and_then(|it| self.offer(device, it));
        device.selection(offer.as_ref());
    }

    pub(super) fn offer(
        &self,
        device: &WlDataDevice,
        selection: &Selection,
    ) -> Option<WlDataOffer> {
        let offer = device
            .client()?
            .create_resource::<WlDataOffer, _, Self>(
                &self.display,
                device.version(),
                selection.clone(),
            )
            .ok()?;
        device.data_offer(&offer);
        let types = selection.mime_types();
        types.into_iter().for_each(|it| offer.offer(it));
        Some(offer)
    }

    fn offer_selected(&self, device: &ZwpPrimarySelectionDeviceV1) {
        let offer = self.data.primary.as_ref().and_then(|selection| {
            let offer = device
                .client()?
                .create_resource::<ZwpPrimarySelectionOfferV1, _, Self>(
                    &self.display,
                    device.version(),
                    selection.clone(),
                )
                .ok()?;
            device.data_offer(&offer);
            let types = selection.mime_types();
            types.into_iter().for_each(|it| offer.offer(it));
            Some(offer)
        });
        device.selection(offer.as_ref());
    }

    fn has_keys(&self, device: &impl Resource) -> bool {
        let focus = self.seat.keyboard_focus.as_ref();
        focus.is_some_and(|it| it.id().same_client_as(&device.id()))
    }
}

/// If this source is gone, what is left of the selection.
fn left_over(selection: &Option<Selection>, gone: &Source) -> Option<Option<Selection>> {
    match selection {
        Some(Selection::Client(source, known)) if source == gone => Some(known.get().cloned()),
        _ => None,
    }
}

impl Dispatch<WlDataDeviceManager, ()> for Server {
    fn request(
        server: &mut Self,
        _: &Client,
        _: &WlDataDeviceManager,
        request: wl_data_device_manager::Request,
        _: &(),
        _: &DisplayHandle,
        init: &mut DataInit<'_, Self>,
    ) {
        match request {
            wl_data_device_manager::Request::CreateDataSource { id } => {
                init.init(id, Mutex::new(Offered::default()));
            }
            wl_data_device_manager::Request::GetDataDevice { id, .. } => {
                let device = init.init(id, ());
                if server.has_keys(&device) {
                    server.offer_copied(&device);
                }
                server.data.devices.push(device);
            }
            _ => {}
        }
    }
}

impl Dispatch<WlDataSource, Mutex<Offered>> for Server {
    fn request(
        _: &mut Self,
        _: &Client,
        _: &WlDataSource,
        request: wl_data_source::Request,
        offered: &Mutex<Offered>,
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        let mut offered = offered.lock().unwrap_or_else(PoisonError::into_inner);
        match request {
            wl_data_source::Request::Offer { mime_type } => offered.types.push(mime_type),
            wl_data_source::Request::SetActions {
                dnd_actions: WEnum::Value(actions),
            } => offered.actions = Some(actions),
            _ => {}
        }
    }

    fn destroyed(server: &mut Self, _: ClientId, source: &WlDataSource, _: &Mutex<Offered>) {
        server.forget_dragged(source);
        let source = Source::Copied(source.clone());
        if let Some(rest) = left_over(&server.data.selection, &source) {
            server.select(rest);
        }
    }
}

impl Dispatch<WlDataDevice, ()> for Server {
    fn request(
        server: &mut Self,
        _: &Client,
        _: &WlDataDevice,
        request: wl_data_device::Request,
        _: &(),
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        match request {
            wl_data_device::Request::SetSelection { source, .. } => {
                server.select(source.map(|it| Source::Copied(it).into()));
            }
            wl_data_device::Request::StartDrag {
                source,
                origin,
                icon,
                ..
            } => {
                let what = source.map(|it| Source::Copied(it).into());
                server.start_drag(what, Some(origin), icon.map(Icon::Surface));
            }
            _ => {}
        }
    }

    fn destroyed(server: &mut Self, _: ClientId, device: &WlDataDevice, _: &()) {
        server.data.devices.retain(|it| it != device);
    }
}

impl Dispatch<WlDataOffer, Selection> for Server {
    fn request(
        server: &mut Self,
        _: &Client,
        offer: &WlDataOffer,
        request: wl_data_offer::Request,
        selection: &Selection,
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        match request {
            wl_data_offer::Request::Receive { mime_type, fd } => selection.send(mime_type, fd),
            wl_data_offer::Request::Accept { mime_type, .. } => server.accept(offer, mime_type),
            wl_data_offer::Request::SetActions {
                dnd_actions: WEnum::Value(actions),
                preferred_action: WEnum::Value(preferred),
            } => server.choose_action(offer, selection, actions, preferred),
            wl_data_offer::Request::Finish => {
                let dropped = server.data.dropped.take();
                if let Some((source, _)) = dropped.filter(|(it, _)| it.version() >= 3) {
                    source.dnd_finished();
                }
            }
            _ => {}
        }
    }

    fn destroyed(server: &mut Self, _: ClientId, offer: &WlDataOffer, _: &Selection) {
        server.forget_offer(offer);
    }
}

impl Dispatch<ZwpPrimarySelectionDeviceManagerV1, ()> for Server {
    fn request(
        server: &mut Self,
        _: &Client,
        _: &ZwpPrimarySelectionDeviceManagerV1,
        request: zwp_primary_selection_device_manager_v1::Request,
        _: &(),
        _: &DisplayHandle,
        init: &mut DataInit<'_, Self>,
    ) {
        match request {
            zwp_primary_selection_device_manager_v1::Request::CreateSource { id } => {
                init.init(id, Mutex::new(Offered::default()));
            }
            zwp_primary_selection_device_manager_v1::Request::GetDevice { id, .. } => {
                let device = init.init(id, ());
                if server.has_keys(&device) {
                    server.offer_selected(&device);
                }
                server.data.primary_devices.push(device);
            }
            _ => {}
        }
    }
}

impl Dispatch<ZwpPrimarySelectionSourceV1, Mutex<Offered>> for Server {
    fn request(
        _: &mut Self,
        _: &Client,
        _: &ZwpPrimarySelectionSourceV1,
        request: zwp_primary_selection_source_v1::Request,
        offered: &Mutex<Offered>,
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        if let zwp_primary_selection_source_v1::Request::Offer { mime_type } = request {
            let mut offered = offered.lock().unwrap_or_else(PoisonError::into_inner);
            offered.types.push(mime_type);
        }
    }

    fn destroyed(
        server: &mut Self,
        _: ClientId,
        source: &ZwpPrimarySelectionSourceV1,
        _: &Mutex<Offered>,
    ) {
        let source = Source::Selected(source.clone());
        if left_over(&server.data.primary, &source).is_some() {
            server.select_primary(None);
        }
    }
}

impl Dispatch<ZwpPrimarySelectionDeviceV1, ()> for Server {
    fn request(
        server: &mut Self,
        _: &Client,
        _: &ZwpPrimarySelectionDeviceV1,
        request: zwp_primary_selection_device_v1::Request,
        _: &(),
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        use zwp_primary_selection_device_v1::Request::SetSelection;
        if let SetSelection { source, .. } = request {
            server.select_primary(source.map(|it| Source::Selected(it).into()));
        }
    }

    fn destroyed(server: &mut Self, _: ClientId, device: &ZwpPrimarySelectionDeviceV1, _: &()) {
        server.data.primary_devices.retain(|it| it != device);
    }
}

impl Dispatch<ZwpPrimarySelectionOfferV1, Selection> for Server {
    fn request(
        _: &mut Self,
        _: &Client,
        _: &ZwpPrimarySelectionOfferV1,
        request: zwp_primary_selection_offer_v1::Request,
        selection: &Selection,
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        if let zwp_primary_selection_offer_v1::Request::Receive { mime_type, fd } = request {
            selection.send(mime_type, fd);
        }
    }
}
