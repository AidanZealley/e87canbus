//! More than one window, like a browser's. Each has its own tabs and its own view of each page.
//!
//! A text box only works in the window it was made in, so moving a tab makes its page afresh. What
//! matters is not in the page: it is [`Shared`].

use std::path::PathBuf;

use gpui_kit::component::menu::{PopupMenu, PopupMenuItem};
use gpui_kit::component::notification::Notification;
use gpui_kit::component::{TitleBar, WindowExt as _};
use gpui_kit::{
    App, AppContext as _, Bounds, Context, Entity, TitlebarOptions, WeakEntity, Window,
    WindowBounds, WindowOptions, point, px, size,
};
use tokio::runtime::Handle;

use super::{Place, Shell};
use crate::bench::Bench;
use crate::investigations::Hunt;
use crate::live::{Live, sentence};
use crate::marking::Marking;
use crate::practice::Practice;
use crate::preferences::Preferences;
use crate::traffic::History;

/// What there is one of, however many windows are open.
#[derive(Clone)]
pub struct Shared {
    pub live: Entity<Live>,
    pub project: PathBuf,
    pub preferences: Entity<Preferences>,
    pub marking: Entity<Marking>,
    pub history: Entity<History>,
    pub hunt: Entity<Hunt>,
    pub bench: Entity<Bench>,
    pub practice: Entity<Practice>,
    windows: Entity<Windows>,
}

/// Oldest first. A closed window's shell is gone, so nothing has to take it out of here.
struct Windows(Vec<WeakEntity<Shell>>);

impl Shared {
    pub fn start(
        live: Entity<Live>,
        runtime: Handle,
        project: PathBuf,
        preferences: Preferences,
        cx: &mut App,
    ) -> Self {
        Self {
            preferences: cx.new(|_| preferences),
            marking: cx.new(|cx| Marking::new(live.clone(), cx)),
            history: History::follow(&live, cx),
            hunt: Hunt::follow(&live, project.clone(), cx),
            bench: cx.new(|_| Bench::new(live.clone())),
            practice: cx.new(|cx| Practice::new(live.clone(), runtime, cx)),
            windows: cx.new(|_| Windows(Vec::new())),
            live,
            project,
        }
    }

    pub(super) fn add(&self, shell: WeakEntity<Shell>, cx: &mut App) {
        self.windows.update(cx, |windows, _| windows.0.push(shell));
    }

    pub(super) fn open(&self, cx: &App) -> Vec<Entity<Shell>> {
        let windows = self.windows.read(cx).0.iter();
        windows.filter_map(WeakEntity::upgrade).collect()
    }
}

pub fn options() -> WindowOptions {
    WindowOptions {
        window_min_size: Some(size(px(960.), px(600.))),
        titlebar: Some(TitlebarOptions {
            // In the middle of the title bar, in line with the sidebar.
            traffic_light_position: Some(point(px(16.), px(16.))),
            ..TitleBar::title_bar_options()
        }),
        ..TitleBar::window_options()
    }
}

impl Shell {
    /// Whether this is the oldest window, which shows what there is room for only once.
    pub(super) fn is_first(&self, cx: &Context<Self>) -> bool {
        self.shared.open(cx).first() == Some(&cx.entity())
    }

    /// Opens a place in a window of its own, and closes its tab here once that is there.
    pub(super) fn move_out(&mut self, place: Place, window: &mut Window, cx: &mut Context<Self>) {
        let here = window.bounds();
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                here.origin + point(px(48.), px(48.)),
                size(px(980.), px(680.)),
            ))),
            // As wide as a page is beside the sidebar.
            window_min_size: Some(size(px(742.), px(480.))),
            ..options()
        };
        let (shared, opens) = (self.shared.clone(), place.clone());
        let opening = gpui_kit::open_window(options, cx, |window, cx| {
            cx.new(|cx| Self::new(shared, opens, window, cx))
        });
        cx.spawn_in(window, async move |this, cx| {
            let opened = opening.await;
            let _ = this.update_in(cx, |this, window, cx| match opened {
                Ok(_) => this.change_tabs(|tabs| tabs.close_place(&place), window, cx),
                Err(error) => {
                    window.push_notification(Notification::error(sentence(&error)), cx);
                }
            });
        })
        .detach();
    }

    /// Before this window closes. Its tabs go to the oldest of the others.
    pub(super) fn give_back(&mut self, cx: &mut Context<Self>) {
        let this = cx.entity();
        let others = self.shared.open(cx).into_iter();
        if let Some(other) = others.into_iter().find(|it| *it != this) {
            let places = self.tabs.open().to_vec();
            other.update(cx, |other, cx| {
                places.into_iter().for_each(|place| other.tabs.add(place));
                cx.notify();
            });
        }
    }

    /// Other ways to open something, for its menu.
    pub(super) fn ways_to_open(
        place: Place,
        cx: &Context<Self>,
    ) -> impl Fn(PopupMenu, &mut Window, &mut Context<PopupMenu>) -> PopupMenu + 'static {
        let shell = cx.entity().downgrade();
        move |menu, _, _| {
            let (beside, apart) = (
                (shell.clone(), place.clone()),
                (shell.clone(), place.clone()),
            );
            menu.item(
                PopupMenuItem::new("Open in new tab").on_click(move |_, window, cx| {
                    let (shell, place) = beside.clone();
                    let _ = shell.update(cx, |this, cx| {
                        this.change_tabs(|tabs| tabs.open_beside(place), window, cx);
                    });
                }),
            )
            .item(
                PopupMenuItem::new("Open in new window").on_click(move |_, window, cx| {
                    let (shell, place) = apart.clone();
                    let _ = shell.update(cx, |this, cx| this.move_out(place, window, cx));
                }),
            )
        }
    }
}
