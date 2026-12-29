//! Copy and paste between Linux apps, and with the rest of the desktop.

use std::{
    fs::File,
    io::{pipe, Read, Write},
    os::fd::{AsFd, OwnedFd},
    path::PathBuf,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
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
    content::{Content, CopiedPicture, CUT, HTML, SECRET, TEXT, URI_LIST},
    drag::{Drag, Icon},
    seat::of,
    Server,
};
use crate::android::{
    clipboard::{AndroidClip, MAX_CONTENT, PICTURES},
    desktop::dbus,
};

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
    /// By a Linux app.
    Client(Source),
    /// On Android's clipboard.
    Android(Arc<AndroidClip>),
    Ours(Arc<Content>),
}

/// Whether it was copied by the same app at the same time.
impl PartialEq for Selection {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Client(one), Self::Client(other)) => one == other,
            (Self::Android(one), Self::Android(other)) => Arc::ptr_eq(one, other),
            (Self::Ours(one), Self::Ours(other)) => Arc::ptr_eq(one, other),
            _ => false,
        }
    }
}

impl Source {
    fn offered(&self) -> Option<MutexGuard<'_, Offered>> {
        let offered = match self {
            Self::Copied(source) => source.data::<Mutex<Offered>>(),
            Self::Selected(source) => source.data::<Mutex<Offered>>(),
        };
        offered.map(|it| it.lock().unwrap_or_else(PoisonError::into_inner))
    }

    fn is_alive(&self) -> bool {
        match self {
            Self::Copied(source) => source.is_alive(),
            Self::Selected(source) => source.is_alive(),
        }
    }

    fn cancelled(&self) {
        match self {
            Self::Copied(source) => source.cancelled(),
            Self::Selected(source) => source.cancelled(),
        }
    }
}

impl<T: Into<Content>> From<T> for Selection {
    fn from(content: T) -> Self {
        Self::Ours(Arc::new(content.into()))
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
            Self::Client(source) => source.offered().map_or(Vec::new(), |it| it.types.clone()),
            Self::Android(clip) => clip.mime_types.clone(),
            Self::Ours(content) => content.mime_types(),
        }
    }

    pub fn has(&self, mime_type: &str) -> bool {
        self.mime_types().iter().any(|it| it == mime_type)
    }

    /// The best picture it offers.
    pub fn picture(&self) -> Option<&'static str> {
        PICTURES.into_iter().find(|it| self.has(it))
    }

    /// What can be done with it where it is dropped.
    pub(super) fn actions(&self) -> DndAction {
        match self {
            Self::Client(source) => source.offered().and_then(|it| it.actions),
            _ => Some(DndAction::Copy | DndAction::Move),
        }
        .unwrap_or(DndAction::Copy)
    }

    /// If this `URI_LIST` is of a picture on a web page: browsers hand it over themselves.
    pub(super) fn picture_at(&self, list: &[u8]) -> Option<(String, File)> {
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
        Some((name, self.open(mime_type)?))
    }

    /// The MIME type to ask for when all that matters is the text.
    pub fn text_type(&self) -> Option<String> {
        let mut types = self.mime_types();
        let best = TEXT
            .iter()
            .find_map(|text| types.iter().position(|it| it.eq_ignore_ascii_case(text)));
        best.map(|index| types.swap_remove(index))
    }

    /// Write it to `file`, without waiting for whoever has it or reads that.
    pub fn send(&self, mime_type: String, file: OwnedFd) {
        match self {
            Self::Client(Source::Copied(it)) => it.send(mime_type, file.as_fd()),
            Self::Client(Source::Selected(it)) => it.send(mime_type, file.as_fd()),
            _ => self.content(move |it| {
                let _ = File::from(file).write_all(&it.bytes(&mime_type));
            }),
        }
    }

    /// Where whoever has it writes it. That ends if they are gone.
    pub fn open(&self, mime_type: String) -> Option<File> {
        match pipe() {
            Ok((reader, writer)) => {
                self.send(mime_type, writer.into());
                Some(OwnedFd::from(reader).into())
            }
            Err(error) => {
                log::error!("Failed to read what was copied: {error}");
                None
            }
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
        let file = self.open(mime_type);
        thread::spawn(move || then(read(file, limit)));
    }

    /// Hand all of its content to `then` on another thread.
    pub fn content(&self, then: impl FnOnce(Arc<Content>) + Send + 'static) {
        match self {
            Self::Client(_) => {}
            Self::Android(clip) => {
                let clip = clip.clone();
                thread::spawn(move || then(clip.read()));
                return;
            }
            Self::Ours(content) => {
                let content = content.clone();
                thread::spawn(move || then(content));
                return;
            }
        }
        let text = self.text_type();
        // A spreadsheet also offers a picture of its cells.
        let picture = self.picture().filter(|_| text.is_none());
        let cut = CUT.into_iter().find(|it| self.has(it));
        let open = |it: &str| self.has(it).then(|| self.open(it.into())).flatten();
        // All at once, as the app may close soon, and read in the same order, as it may write one
        // after the other.
        let files = open(URI_LIST);
        let is_cut = cut.and_then(open);
        let data = picture.and_then(open);
        let html = open(HTML);
        let text = text.and_then(|it| self.open(it));
        let secret = self.has(SECRET);
        thread::spawn(move || {
            let read = |file| read(file, MAX_CONTENT);
            let string = |file| String::from_utf8_lossy(&read(file)).into_owned();
            let files = paths(&read(files));
            let cut = string(is_cut);
            let data = read(data);
            let picture = picture
                .filter(|_| !data.is_empty())
                .map(|it| CopiedPicture {
                    mime_type: it.into(),
                    data: data.into(),
                });
            then(Arc::new(Content {
                files,
                cut: cut.starts_with("cut") || cut == "1",
                picture,
                html: string(html),
                text: string(text),
                secret,
            }));
        });
    }
}

fn read(file: Option<File>, limit: usize) -> Vec<u8> {
    let mut content = Vec::new();
    if let Some(file) = file {
        let result = file.take(limit as u64 + 1).read_to_end(&mut content);
        if !result.is_ok_and(|length| length <= limit) {
            content.clear();
        }
    }
    content
}

#[derive(Default)]
pub struct Data {
    pub(super) devices: Vec<WlDataDevice>,
    primary_devices: Vec<ZwpPrimarySelectionDeviceV1>,
    pub selection: Option<Selection>,
    /// What the Linux app that copied handed over already. It can be pasted when the app is gone.
    kept: Option<Arc<Content>>,
    /// Android doesn't have it yet.
    pub is_new: bool,
    /// The text that is selected right now, which the middle button pastes.
    pub primary: Option<Selection>,
    /// An app selected text since the last click.
    pub has_selected: bool,
    pub drag: Option<Drag>,
    pub(super) dropped: Option<(WlDataSource, Vec<WlDataOffer>)>,
}

impl Server {
    /// Something was copied here.
    pub fn select(&mut self, selection: Option<Selection>) {
        self.put(selection);
        self.data.is_new = true;
    }

    /// This can be pasted now.
    pub fn put(&mut self, selection: Option<Selection>) {
        self.data.kept = None;
        let old = std::mem::replace(&mut self.data.selection, selection);
        self.selected(old);
    }

    /// This is what was copied.
    pub fn keep(&mut self, selection: &Selection, content: Arc<Content>) {
        if self.data.selection.as_ref() != Some(selection) {
            return;
        }
        match selection {
            Selection::Client(source) => {
                self.data.kept = Some(content);
                if !source.is_alive() {
                    self.withdraw();
                }
            }
            // Android needn't be asked again.
            _ => self.data.selection = Some(Selection::Ours(content)),
        }
    }

    /// If it is known already.
    pub fn copied(&self) -> Option<&Arc<Content>> {
        match &self.data.selection {
            Some(Selection::Ours(content)) => Some(content),
            _ => self.data.kept.as_ref(),
        }
    }

    /// The app that copied is gone, or wants it to be forgotten. That is only right for passwords.
    fn withdraw(&mut self) {
        match self.data.kept.take() {
            Some(kept) if kept.secret => self.select(None),
            Some(kept) => self.put((!kept.is_empty()).then_some(Selection::Ours(kept))),
            // `keep` comes back to it.
            None => {}
        }
    }

    pub fn select_primary(&mut self, selection: Option<Selection>) {
        self.data.has_selected = selection.is_some();
        let old = std::mem::replace(&mut self.data.primary, selection);
        self.selected(old);
    }

    fn selected(&self, old: Option<Selection>) {
        if let Some(Selection::Client(source)) = &old {
            // GTK 3 selects the same twice.
            if self.data.selection != old && self.data.primary != old {
                source.cancelled();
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
        let source = Selection::Client(Source::Copied(source.clone()));
        if server.data.selection == Some(source) {
            server.withdraw();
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
                match source.map(|it| Selection::Client(Source::Copied(it))) {
                    None if server.data.kept.is_some() => server.withdraw(),
                    selection => server.select(selection),
                }
            }
            wl_data_device::Request::StartDrag {
                source,
                origin,
                icon,
                ..
            } => {
                let what = source.map(|it| Selection::Client(Source::Copied(it)));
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
        let source = Selection::Client(Source::Selected(source.clone()));
        if server.data.primary == Some(source) {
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
            server.select_primary(source.map(|it| Selection::Client(Source::Selected(it))));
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
