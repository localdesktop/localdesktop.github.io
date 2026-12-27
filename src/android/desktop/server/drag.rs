//! Drag and drop between Linux apps, our own apps and Android.

use std::{
    fs::File,
    path::PathBuf,
    sync::{Arc, OnceLock},
};

use egui::{emath::TSTransform, Context, Pos2, TextureHandle, Vec2};
use wayland_server::{
    protocol::{
        wl_data_device_manager::DndAction, wl_data_offer::WlDataOffer,
        wl_data_source::WlDataSource, wl_surface::WlSurface,
    },
    Resource,
};

use super::{
    content::{Content, URI_LIST},
    data::{paths, Selection, Source},
    seat::of,
    Server,
};
use crate::android::{
    clipboard::MAX_TEXT,
    desktop::windows::{Target, WindowId, GROUND},
};

/// Files that aren't in Linux yet: their names and content, once whoever has them opened them.
pub type Received = Arc<OnceLock<Vec<(String, File)>>>;

#[derive(Clone)]
pub enum Files {
    Here(Vec<PathBuf>),
    Received(Received),
}

/// Files over a window of ours, for the app in it.
pub struct Dragged {
    pub window: WindowId,
    pub at: Pos2,
    /// Once whoever has them told.
    pub files: Arc<OnceLock<Files>>,
    /// They don't have to stay where they are.
    pub may_move: bool,
    pub dropped: bool,
    /// What the app would do with them. It tells that here.
    pub action: DndAction,
}

/// At the pointer.
pub enum Icon {
    Surface(WlSurface),
    /// What they look like, and how many they are.
    Files(TextureHandle, usize),
}

/// Who moves what is dragged.
#[derive(PartialEq)]
enum Hand {
    Pointer,
    Android,
    /// It was let go of. Whoever it is over still has to take it.
    Nobody,
}

pub struct Drag {
    /// Without it, only the app it comes from knows what it is.
    what: Option<Selection>,
    /// The Linux app it comes from.
    from: Option<WlSurface>,
    icon: Option<Icon>,
    hand: Hand,
    at: Pos2,
    /// The surface it is over, which is there on the screen.
    over: Option<(WlSurface, TSTransform)>,
    /// Or the window of ours.
    window: Option<WindowId>,
    offers: Vec<WlDataOffer>,
    accepted: bool,
    pub action: DndAction,
    /// Once one of our windows wants to know.
    files: Option<Arc<OnceLock<Files>>>,
}

impl Drag {
    fn new(what: Option<Selection>, hand: Hand) -> Self {
        Self {
            what,
            from: None,
            icon: None,
            hand,
            at: Pos2::ZERO,
            over: None,
            window: None,
            offers: Vec::new(),
            accepted: false,
            action: DndAction::empty(),
            files: None,
        }
    }

    fn source(&self) -> Option<&WlDataSource> {
        match &self.what {
            Some(Selection::Client(Source::Copied(source))) => Some(source),
            _ => None,
        }
    }

    fn is_wanted(&self) -> bool {
        self.accepted && !self.action.is_empty()
    }

    /// It follows the pointer.
    pub fn is_held(&self) -> bool {
        self.hand != Hand::Nobody
    }

    /// Android shows its own.
    pub fn icon(&self) -> Option<&Icon> {
        self.icon.as_ref().filter(|_| self.hand == Hand::Pointer)
    }

    /// Somebody who isn't a Linux app would take it.
    fn answer(&mut self, mime_type: Option<String>, action: DndAction) {
        self.action = action;
        if let Some(source) = self.source() {
            source.target(mime_type);
            if source.version() >= 3 {
                source.action(action);
            }
        }
    }
}

impl Server {
    pub fn start_drag(
        &mut self,
        what: Option<Selection>,
        from: Option<WlSurface>,
        icon: Option<Icon>,
    ) {
        let drag = Drag {
            from,
            icon,
            ..Drag::new(what, Hand::Pointer)
        };
        if self.seat.buttons.is_empty() || self.data.drag.is_some() {
            // The button was let go before the app got here.
            if let Some(source) = drag.source() {
                source.cancelled();
            }
            return;
        }
        self.hover(None);
        self.data.drag = Some(drag);
    }

    /// An Android app drags something over our window. We don't know what until it is dropped, but
    /// web pages want to see a file.
    pub fn start_android_drag(&mut self, may_be_text: bool) {
        if self.data.drag.as_ref().is_some_and(Drag::is_held) {
            return;
        }
        self.end_drag(false);
        let what = Content {
            files: vec!["/".into()],
            text: if may_be_text { "file:///" } else { "" }.into(),
            ..Content::default()
        };
        self.hover(None);
        self.data.drag = Some(Drag {
            files: Some(Arc::default()),
            ..Drag::new(Some(what.into()), Hand::Android)
        });
    }

    /// This is under the pointer.
    pub fn drag_over(&mut self, target: Target) {
        // The picture moves along.
        self.stale_layout = true;
        let (at, window) = match target {
            Target::Client(_, surface, place) => (Some((surface, place)), None),
            Target::Frame(window) => (None, Some(window)),
            Target::Ground => (None, Some(GROUND)),
            Target::Nothing => (None, None),
        };
        let (pointer, time) = (self.seat.pointer, self.time());
        let Some(drag) = self.data.drag.as_mut().filter(|it| it.is_held()) else {
            return;
        };
        drag.at = pointer;
        let known = |it: &WlSurface| {
            let from = drag.from.as_ref();
            drag.what.is_some() || from.is_some_and(|from| it.id().same_client_as(&from.id()))
        };
        let at = at.filter(|(it, _)| known(it));
        let surface = |it: &Option<(WlSurface, TSTransform)>| it.as_ref().map(|(it, _)| it.clone());
        if (surface(&at), window) == (surface(&drag.over), drag.window) {
            drag.over = at;
            if let Some((surface, place)) = &drag.over {
                let at = place.inverse() * pointer;
                for device in of(&self.data.devices, surface) {
                    device.motion(time, at.x as f64, at.y as f64);
                }
            }
            return;
        }
        self.leave_dragged();
        let serial = self.serial();
        let Some(drag) = &self.data.drag else {
            return;
        };
        let mut offers = Vec::new();
        let mut action = DndAction::empty();
        if let Some((surface, place)) = &at {
            let at = place.inverse() * pointer;
            for device in of(&self.data.devices, surface) {
                let what = drag.what.as_ref();
                let offer = what.and_then(|it| self.offer(device, it));
                if device.version() < 3 {
                    action = DndAction::Copy;
                } else if let (Some(offer), Some(what)) = (&offer, what) {
                    offer.source_actions(what.actions());
                }
                // Qt only looks at the actions here.
                device.enter(serial, surface, at.x as f64, at.y as f64, offer.as_ref());
                offers.extend(offer);
            }
        }
        if let Some(drag) = &mut self.data.drag {
            drag.over = at;
            drag.window = window;
            drag.offers = offers;
            drag.accepted = false;
            drag.action = action;
        }
    }

    fn leave_dragged(&mut self) {
        let over = self.data.drag.as_mut().and_then(|it| it.over.take());
        if let Some((over, _)) = over {
            of(&self.data.devices, &over).for_each(|it| it.leave());
        }
    }

    /// If files are over a window of ours. `ctx` draws again once it is known which ones.
    pub fn dragged(&mut self, ctx: &Context) -> Option<Dragged> {
        let drag = self.data.drag.as_mut()?;
        let what = drag.what.as_ref().filter(|it| it.has(URI_LIST))?;
        let window = drag.window?;
        let files = drag.files.get_or_insert_with(|| {
            let files = Arc::new(OnceLock::new());
            let (known, ctx, source) = (files.clone(), ctx.clone(), what.clone());
            // Thousands of files fit in there.
            what.read(URI_LIST.into(), 32 * MAX_TEXT, move |list| {
                let _ = known.set(match source.picture_at(&list) {
                    Some(picture) => Files::Received(Arc::new(vec![picture].into())),
                    None => Files::Here(paths(&list)),
                });
                ctx.request_repaint();
            });
            files
        });
        Some(Dragged {
            window,
            at: drag.at,
            files: files.clone(),
            // Browsers offer to move the pictures of a page.
            may_move: matches!(what, Selection::Ours(..))
                || !what.actions().contains(DndAction::Copy),
            dropped: drag.hand == Hand::Nobody,
            action: DndAction::empty(),
        })
    }

    /// The window below was drawn, and its app told what it would do.
    pub fn answer_drag(&mut self, dragged: Option<Dragged>) {
        let drag = self.data.drag.as_mut();
        let Some(drag) = drag.filter(|it| it.window.is_some()) else {
            return;
        };
        let action = dragged.as_ref().map_or(DndAction::empty(), |it| it.action);
        if action != drag.action {
            drag.answer((!action.is_empty()).then(|| URI_LIST.into()), action);
        }
        let known = dragged.is_some_and(|it| it.files.get().is_some());
        if drag.hand == Hand::Nobody && (known || action.is_empty()) {
            self.end_drag(!action.is_empty());
        }
    }

    /// The button was let go.
    pub fn drop_dragged(&mut self) {
        let drag = self.data.drag.as_mut();
        let Some(drag) = drag.filter(|it| it.hand != Hand::Android) else {
            return;
        };
        if drag.window.is_some() {
            drag.hand = Hand::Nobody;
            self.stale_layout = true;
            return;
        }
        let taken = drag.what.is_none() || drag.is_wanted();
        if let Some((over, _)) = drag.over.as_ref().filter(|_| taken) {
            of(&self.data.devices, over).for_each(|it| it.drop());
            if let Some(source) = drag.source().cloned() {
                if source.version() >= 3 {
                    source.dnd_drop_performed();
                }
                self.data.dropped = Some((source, std::mem::take(&mut drag.offers)));
            }
            // It no longer needs to hear that nobody took it.
            drag.what = None;
        }
        self.end_drag(false);
    }

    /// Drop something on an app as if it was dragged there.
    pub fn deliver(&mut self, what: Selection, to: WlSurface, at: Vec2) {
        self.data.drag = Some(Drag::new(Some(what), Hand::Pointer));
        // Some only look at it once it moves.
        for _ in 0..2 {
            let place = TSTransform::from_translation(self.seat.pointer - at.to_pos2());
            self.drag_over(Target::Client(0, to.clone(), place));
        }
        if let Some(drag) = &mut self.data.drag {
            drag.hand = Hand::Nobody;
        }
    }

    /// `taken`: by somebody who isn't a Linux app.
    pub fn end_drag(&mut self, taken: bool) {
        self.leave_dragged();
        self.stale_layout = true;
        let drag = self.data.drag.take();
        let Some(source) = drag.as_ref().and_then(|it| it.source()) else {
            return;
        };
        if !taken {
            source.cancelled();
        } else if source.version() >= 3 {
            source.dnd_drop_performed();
            source.dnd_finished();
        }
    }

    /// Only Android can do that with what it drags.
    pub fn cancel_drag(&mut self) {
        let drag = self.data.drag.as_ref();
        if drag.is_some_and(|it| it.hand != Hand::Android) {
            self.end_drag(false);
        }
    }

    /// The pointer leaves our window, and Android takes over. Returns what it is and its MIME
    /// type, unless Android can't have it.
    pub fn hand_over(&mut self) -> Option<(Selection, String)> {
        let drag = self.data.drag.as_mut();
        let drag = drag.filter(|it| it.hand == Hand::Pointer)?;
        let what = drag.what.clone()?;
        let files = Some(URI_LIST.to_string()).filter(|it| what.has(it));
        let mime_type = files.or_else(|| what.text_type())?;
        drag.hand = Hand::Android;
        drag.answer(Some(mime_type.clone()), DndAction::Copy);
        self.drag_over(Target::Nothing);
        Some((what, mime_type))
    }

    pub fn android_drag_ended(&mut self, taken: bool) {
        let drag = self.data.drag.as_ref();
        if drag.is_some_and(|it| it.hand == Hand::Android) {
            self.end_drag(taken);
        }
    }

    /// Android let go of it over our window. Without `files` it is text. Returns where in which
    /// surface it goes, if that is one of a Linux app.
    pub fn drop_from_android(&mut self, files: Option<&Received>) -> Option<(WlSurface, Vec2)> {
        let drag = self.data.drag.as_mut()?;
        if let Some(files) = files {
            drag.files = Some(Arc::new(Files::Received(files.clone()).into()));
        }
        // It only passed through other apps.
        let is_ours = drag.from.is_some() || drag.icon.is_some();
        if is_ours || drag.window.is_some() && files.is_some() {
            drag.hand = Hand::Pointer;
            self.drop_dragged();
            return None;
        }
        let wanted = files.is_none() || drag.is_wanted();
        let over = drag.over.clone().filter(|_| wanted);
        let at = drag.at;
        self.end_drag(false);
        over.map(|(surface, place)| (surface, (place.inverse() * at).to_vec2()))
    }

    pub(super) fn accept(&mut self, offer: &WlDataOffer, mime_type: Option<String>) {
        if let Some(drag) = &mut self.data.drag {
            if drag.offers.contains(offer) {
                drag.accepted = mime_type.is_some();
                if let Some(source) = drag.source() {
                    source.target(mime_type);
                }
                self.drop_delivered();
            }
        }
    }

    pub(super) fn choose_action(
        &mut self,
        offer: &WlDataOffer,
        selection: &Selection,
        actions: DndAction,
        preferred: DndAction,
    ) {
        let dragged = self.data.drag.as_ref().map(|it| &it.offers);
        let dropped = self.data.dropped.as_ref().map(|(_, offers)| offers);
        let mut offers = dragged.into_iter().chain(dropped).flatten();
        if !offers.any(|it| it == offer) {
            return;
        }
        let possible = actions & selection.actions();
        // The app doesn't have the keys.
        let copies = self.seat.keyboard.modifiers().ctrl;
        let first = if copies { DndAction::Copy } else { preferred };
        let action = [
            first,
            preferred,
            DndAction::Copy,
            DndAction::Move,
            DndAction::Ask,
        ]
        .into_iter()
        .find(|it| !it.is_empty() && possible.contains(*it))
        .unwrap_or(DndAction::empty());
        offer.action(action);
        if let Selection::Client(Source::Copied(source)) = selection {
            if source.version() >= 3 {
                source.action(action);
            }
        }
        let drag = self.data.drag.as_mut();
        if let Some(drag) = drag.filter(|it| it.offers.contains(offer)) {
            drag.action = action;
            self.drop_delivered();
        }
    }

    /// See `deliver`.
    fn drop_delivered(&mut self) {
        let drag = self.data.drag.as_ref();
        if drag.is_some_and(|it| it.hand == Hand::Nobody && it.is_wanted()) {
            self.drop_dragged();
        }
    }

    /// This source is gone, and with it what is dragged.
    pub(super) fn forget_dragged(&mut self, source: &WlDataSource) {
        let drag = self.data.drag.as_ref();
        if drag.is_some_and(|it| it.source() == Some(source)) {
            self.end_drag(false);
        }
        self.data.dropped.take_if(|(it, _)| it == source);
    }

    /// An app that lets go of what was dropped on it without finishing didn't take it.
    pub(super) fn forget_offer(&mut self, offer: &WlDataOffer) {
        let Some((source, offers)) = &mut self.data.dropped else {
            return;
        };
        offers.retain(|it| it != offer);
        if offers.is_empty() {
            if offer.version() < 3 && source.version() >= 3 {
                source.dnd_finished();
            } else if source.version() >= 3 {
                source.cancelled();
            }
            self.data.dropped = None;
        }
    }
}
