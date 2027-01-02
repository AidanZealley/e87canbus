//! The project's documentation, read from `docs/` with no network.

mod library;

use std::ops::Range;
use std::path::{Path, PathBuf};

use e87_core::can::Bus;
use gpui_kit::assets::IconName;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::notification::Notification;
use gpui_kit::component::text::{RangeHighlight, TextView, TextViewState, TextViewStyle};
use gpui_kit::component::{
    Icon, Selectable as _, Sizable as _, StyledExt as _, WindowExt as _, h_flex, v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, AppContext as _, Context, ElementId, Entity, EventEmitter, FocusHandle, Focusable,
    InteractiveElement as _, IntoElement, ParentElement as _, Render, SharedString,
    StatefulInteractiveElement as _, StyleRefinement, Styled as _, Subscription, Window, actions,
    div, px, rems,
};

use crate::live::sentence;
use crate::look::{self, Look as _};
use crate::shortcut;
use library::{Hit, Library, Target, find_heading};

actions!(docs, [Find]);

const CONTEXT: &str = "Docs";

pub fn bind_keys(cx: &mut App) {
    let keys = [shortcut("secondary-f", Find, Some(CONTEXT), cx)];
    cx.bind_keys(keys);
}

pub struct Docs {
    /// The e87canbus folder.
    project: PathBuf,
    library: Library,
    search: Entity<InputState>,
    open: Option<Open>,
    focus: FocusHandle,
    _search: Subscription,
}

/// This page has been opened from inside the docs, by a link or a search.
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
    pub fn new(project: PathBuf, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Search the docs"));
        let _search = cx.subscribe(&search, |_, _, event, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify();
            }
        });
        Self {
            project,
            library: Library::default(),
            search,
            open: None,
            focus: cx.focus_handle(),
            _search,
        }
    }

    /// The page on screen, if there is one.
    pub fn page(&self) -> Option<PathBuf> {
        Some(self.open.as_ref()?.path.clone())
    }

    pub fn title(&self, page: Option<&Path>) -> Option<&str> {
        Some(&self.library.page(page?)?.title)
    }

    /// Shows a page, or the last one. The files are read again, as they may have been edited.
    pub fn show(&mut self, page: Option<PathBuf>, window: &mut Window, cx: &mut Context<Self>) {
        match Library::read(&self.project) {
            Ok(library) => self.library = library,
            Err(error) => {
                let text = format!("Cannot read docs/. {}", sentence(&error));
                window.push_notification(Notification::error(text), cx);
            }
        }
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

    /// Text is laid out in the background, so this runs each time the view changes until it works.
    fn scroll_to_wanted(&mut self, cx: &mut Context<Self>) {
        let Some(open) = &mut self.open else { return };
        let (Some(wanted), Some(page)) = (&open.wanted, self.library.page(&open.path)) else {
            return;
        };
        let palette = cx.palette();
        let highlight = look::between(palette.panel, palette.bus(Bus::Kcan), 0.3);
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

    fn render_list(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let words = self.search.read(cx).value().trim().to_owned();
        let open = self.open.as_ref().map(|open| open.path.as_path());
        let found: Vec<_> = if words.is_empty() {
            let pages = self.library.pages.iter();
            pages
                .map(|page| self.render_page_row(&page.path, &page.title, open, cx))
                .collect()
        } else {
            let hits = self.library.search(&words);
            let hits = hits.into_iter().enumerate();
            hits.map(|(index, hit)| render_hit(index, hit, cx))
                .collect()
        };
        let nothing = found.is_empty() && !words.is_empty();
        v_flex()
            .flex_none()
            .w_64()
            .h_full()
            .border_r_1()
            .border_color(cx.palette().line)
            .child(
                div().p_2().child(
                    look::input(&self.search)
                        .cleanable(true)
                        .prefix(Icon::new(IconName::Search).small()),
                ),
            )
            .child(
                v_flex()
                    .id("docs-list")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .px_2()
                    .pb_2()
                    .gap_0p5()
                    .children(found)
                    .when(nothing, |this| {
                        this.child(
                            div()
                                .px_2()
                                .text_sm()
                                .text_color(cx.palette().quiet)
                                .child("Nothing found"),
                        )
                    }),
            )
    }

    fn render_page_row(
        &self,
        path: &Path,
        title: &str,
        open: Option<&Path>,
        cx: &mut Context<Self>,
    ) -> Button {
        let target = path.to_path_buf();
        row(SharedString::from(path.display().to_string()), title)
            .selected(open == Some(path))
            .child(div().w_full().text_left().text_sm().child(title.to_owned()))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.open(target.clone(), None, cx);
            }))
    }
}

fn row(id: impl Into<ElementId>, label: &str) -> Button {
    Button::new(id)
        .ghost()
        .w_full()
        .h_auto()
        .px_2()
        .py_1()
        .justify_start()
        .accessibility_label(label.to_owned())
}

fn render_hit(index: usize, hit: Hit, cx: &mut Context<Docs>) -> Button {
    row(("hit", index), &hit.place)
        .child(
            v_flex()
                .w_full()
                .min_w_0()
                .items_start()
                .text_left()
                .child(
                    div()
                        .w_full()
                        .truncate()
                        .text_sm()
                        .font_medium()
                        .child(hit.place.clone()),
                )
                .child(
                    div()
                        .w_full()
                        .whitespace_normal()
                        .text_xs()
                        .text_color(cx.palette().quiet)
                        .child(hit.excerpt),
                ),
        )
        .on_click(cx.listener(move |this, _, _, cx| {
            this.open(hit.path.clone(), Some(hit.range.clone()), cx);
        }))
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
        h_flex()
            .id("docs")
            .test_support()
            .track_focus(&self.focus)
            .key_context(CONTEXT)
            .on_action(cx.listener(|this, _: &Find, window, cx| {
                this.search
                    .update(cx, |search, cx| search.focus(window, cx));
            }))
            .size_full()
            .items_stretch()
            .child(self.render_list(cx))
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .h_full()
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
                    })),
            )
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
