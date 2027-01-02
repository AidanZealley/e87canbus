//! The project's documentation, read from `docs/` with no network.

pub mod library;

use std::ops::Range;
use std::path::{Path, PathBuf};

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::notification::Notification;
use gpui_kit::component::text::{RangeHighlight, TextView, TextViewState, TextViewStyle};
use gpui_kit::component::{WindowExt as _, v_flex};
use gpui_kit::{
    App, AppContext as _, Context, Entity, EventEmitter, FocusHandle, Focusable,
    InteractiveElement as _, IntoElement, ParentElement as _, Render, StyleRefinement, Styled as _,
    Subscription, Window, div, px, rems,
};

use crate::live::sentence;
use crate::look::{self, Look as _};
use library::{Library, Target, find_heading};

/// Where the keyboard is, for shortcuts.
pub const CONTEXT: &str = "Docs";

pub struct Docs {
    /// The e87canbus folder.
    project: PathBuf,
    library: Library,
    open: Option<Open>,
    focus: FocusHandle,
}

/// A link led to this page.
pub struct Opened(pub PathBuf);

impl EventEmitter<Opened> for Docs {}

/// The page on screen.
struct Open {
    path: PathBuf,
    view: Entity<TextViewState>,
    /// Where to scroll once the text has been laid out.
    wanted: Option<Range<usize>>,
    _laid_out: Subscription,
}

impl Focusable for Docs {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Docs {
    pub fn new(project: PathBuf, cx: &mut Context<Self>) -> Self {
        Self {
            project,
            library: Library::default(),
            open: None,
            focus: cx.focus_handle(),
        }
    }

    pub fn library(&self) -> &Library {
        &self.library
    }

    /// Reads the files again, as they may have been edited.
    pub fn reload(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match Library::read(&self.project) {
            Ok(library) => self.library = library,
            Err(error) => {
                let text = format!("Cannot read docs/. {}", sentence(&error));
                window.push_notification(Notification::error(text), cx);
            }
        }
        cx.notify();
    }

    /// The page on screen, if there is one.
    pub fn page(&self) -> Option<PathBuf> {
        Some(self.open.as_ref()?.path.clone())
    }

    pub fn title(&self, page: Option<&Path>) -> Option<&str> {
        Some(&self.library.page(page?)?.title)
    }

    /// Shows a page, or the last one.
    pub fn show(&mut self, page: Option<PathBuf>, window: &mut Window, cx: &mut Context<Self>) {
        self.reload(window, cx);
        let current = self.page();
        let first = self.library.pages.first().map(|page| page.path.clone());
        let Some(path) = page.or_else(|| current.clone()).or(first) else {
            return;
        };
        match &self.open {
            Some(open) if current.as_ref() == Some(&path) => {
                if let Some(page) = self.library.page(&path) {
                    let text = page.text.clone();
                    open.view.update(cx, |view, cx| view.set_text(&text, cx));
                }
            }
            _ => self.open(path, None, cx),
        }
        cx.notify();
    }

    fn open(&mut self, path: PathBuf, wanted: Option<Range<usize>>, cx: &mut Context<Self>) {
        let Some(page) = self.library.page(&path) else {
            return;
        };
        let text = page.text.clone();
        let view = cx.new(|cx| TextViewState::markdown(&text, cx).scrollable(true));
        let _laid_out = cx.observe(&view, |this, _, cx| this.scroll_to_wanted(cx));
        self.open = Some(Open {
            path: path.clone(),
            view,
            wanted,
            _laid_out,
        });
        cx.emit(Opened(path));
        self.scroll_to_wanted(cx);
        cx.notify();
    }

    /// Scrolls the page on screen to some of its text, and marks it.
    pub fn point_out(&mut self, words: Range<usize>, cx: &mut Context<Self>) {
        if let Some(open) = &mut self.open {
            open.wanted = Some(words);
            self.scroll_to_wanted(cx);
        }
    }

    /// Text is laid out in the background, so this runs each time the view changes until it works.
    fn scroll_to_wanted(&mut self, cx: &mut Context<Self>) {
        let Some(open) = &mut self.open else { return };
        let (Some(wanted), Some(page)) = (&open.wanted, self.library.page(&open.path)) else {
            return;
        };
        let highlight = cx.palette().found();
        let done = open.view.update(cx, |view, cx| {
            let text = view.rendered_text();
            if text.source() != page.text {
                return false;
            }
            let Some(range) = text.range_for_source(wanted.clone()) else {
                return true;
            };
            // Both only fail for ranges that are not in this text, and this one just came from it.
            let _ = view.set_range_highlights([RangeHighlight::new(range.clone(), highlight)], cx);
            let _ = view.reveal_range(range, cx);
            true
        });
        if done {
            open.wanted = None;
        }
    }

    fn follow(&mut self, url: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(from) = self.open.as_ref().map(|open| open.path.clone()) else {
            return;
        };
        match self.library.resolve(&from, url) {
            Target::Web => cx.open_url(url),
            Target::Page { path, heading } => {
                let page = self.library.page(&path);
                let wanted = page.and_then(|page| find_heading(&page.text, heading.as_deref()?));
                self.open(path, wanted, cx);
            }
            Target::File(path) => {
                let file = self.project.join(&path);
                if file.exists() {
                    cx.reveal_path(&file);
                } else {
                    let text = format!("There is no {} in this folder.", path.display());
                    window.push_notification(Notification::warning(text), cx);
                }
            }
        }
    }
}

impl Render for Docs {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let this = cx.entity().downgrade();
        let page = self.open.as_ref().map(|open| {
            TextView::new(&open.view)
                .scrollable(true)
                .pt_4()
                .style(article(cx))
                .on_link_click(move |url, _, window, cx| {
                    let _ = this.update(cx, |this, cx| this.follow(url, window, cx));
                })
        });
        v_flex()
            .id("docs")
            .test_support()
            .track_focus(&self.focus)
            .key_context(CONTEXT)
            .size_full()
            .items_center()
            .px_8()
            .children(page.map(|page| {
                div()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .max_w(look::ARTICLE)
                    .text_size(look::ARTICLE_TEXT)
                    .line_height(look::ARTICLE_LINE)
                    .text_color(cx.palette().text)
                    .child(page)
            }))
    }
}

fn article(cx: &App) -> TextViewStyle {
    let palette = cx.palette();
    let code = StyleRefinement::default()
        .p_4()
        .bg(palette.window)
        .border_1()
        .border_color(palette.line)
        .rounded(px(8.))
        .text_size(look::MONO_TEXT);
    TextViewStyle::default()
        .paragraph_gap(rems(1.))
        .heading_font_size(|level, _| look::heading(level))
        .table(StyleRefinement::default().bg(palette.panel))
        .code_block(code)
}
