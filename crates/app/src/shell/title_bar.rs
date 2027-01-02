//! The tabs, the way back, and the edge of the window to drag it by.

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::menu::{ContextMenuExt as _, DropdownMenu as _, PopupMenu, PopupMenuItem};
use gpui_kit::component::{Disableable as _, Icon, Sizable as _, TitleBar, h_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    Anchor, Context, InteractiveElement as _, IntoElement, MouseButton, ParentElement as _,
    SharedString, Styled as _, Window, div, px,
};

use super::{Back, Forward, Place, Shell, ToggleSidebar, dot, named};
use crate::fake_car::{Offer, offer};
use crate::look::{self, Look as _};

pub fn icon(place: &Place) -> IconName {
    match place {
        Place::Car => IconName::CarFront,
        Place::Traffic => IconName::TextAlignStart,
        Place::Investigations => IconName::ScanSearch,
        Place::FakeCar => IconName::Gauge,
        Place::Profiles => IconName::LayoutGrid,
        Place::Docs(_) => IconName::BookOpen,
        Place::Module(_) => module_icon(),
    }
}

pub fn module_icon() -> IconName {
    IconName::CircuitBoard
}

impl Shell {
    pub(super) fn render_title_bar(
        &self,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let tool = |id: &'static str, icon: IconName, label: &'static str| {
            Button::new(id)
                .ghost()
                .small()
                .icon(Icon::new(icon))
                .accessibility_label(label)
        };
        let tabs = self.tabs.open().iter().enumerate();
        let tabs: Vec<_> = tabs
            .map(|(index, place)| self.render_tab(index, place, cx).into_any_element())
            .collect();
        TitleBar::new()
            .h(look::TITLE_BAR)
            .pt(look::TITLE_BAR - look::TAB - look::TAB_GAP)
            .pb(look::TAB_GAP)
            .pl_0()
            .bg(cx.palette().window)
            .border_b_0()
            .child(
                h_flex()
                    .flex_none()
                    // Leaves the left to the buttons a Mac puts there.
                    .justify_end()
                    .h(look::TAB)
                    .w(look::SIDEBAR)
                    .px_2()
                    .gap_1()
                    .text_color(cx.palette().quiet)
                    .child(
                        tool("sidebar", IconName::PanelLeft, "Show or hide the sidebar")
                            .tooltip_with_action("Sidebar", &ToggleSidebar, None)
                            .on_click(|_, window, cx| {
                                window.dispatch_action(Box::new(ToggleSidebar), cx);
                            }),
                    )
                    .child(
                        tool("back", IconName::ChevronLeft, "Back")
                            .disabled(!self.tabs.can_go_back())
                            .tooltip_with_action("Back", &Back, None)
                            .on_click(|_, window, cx| window.dispatch_action(Box::new(Back), cx)),
                    )
                    .child(
                        tool("forward", IconName::ChevronRight, "Forward")
                            .disabled(!self.tabs.can_go_forward())
                            .tooltip_with_action("Forward", &Forward, None)
                            .on_click(|_, window, cx| {
                                window.dispatch_action(Box::new(Forward), cx);
                            }),
                    ),
            )
            .child(
                h_flex()
                    .flex_1()
                    .min_w_0()
                    .pr_3()
                    .gap(look::TAB_GAP)
                    .children(tabs)
                    .child(self.render_new_tab(cx)),
            )
    }

    fn render_tab(
        &self,
        index: usize,
        place: &Place,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let palette = cx.palette();
        let active = index == self.tabs.active();
        let title = self.title(place, cx);
        let recording = self.shared.live.read(cx).state().is_recording();
        let mark = match place {
            Place::Investigations if recording => dot(palette.warning).into_any_element(),
            _ => Icon::new(icon(place)).small().into_any_element(),
        };
        let group = SharedString::from(format!("tab-{index}"));
        let many = self.tabs.open().len() > 1;
        let close = cx.listener(move |this: &mut Self, _, window, cx| {
            cx.stop_propagation();
            this.change_tabs(|tabs| tabs.close(index), window, cx);
        });
        let (shell, moves) = (cx.entity().downgrade(), place.clone());
        let menu =
            move |menu: PopupMenu, _: &mut Window, _: &mut Context<PopupMenu>| {
                let (moving, closing, moves) = (shell.clone(), shell.clone(), moves.clone());
                let name = match many {
                    true => "Move to new window",
                    // It has nothing else to show, so it keeps this too.
                    false => "Open in new window",
                };
                menu.item(PopupMenuItem::new(name).on_click(move |_, window, cx| {
                    let _ = moving.update(cx, |this, cx| this.move_out(moves.clone(), window, cx));
                }))
                .item(PopupMenuItem::new("Close tab").disabled(!many).on_click(
                    move |_, window, cx| {
                        let _ = closing.update(cx, |this, cx| {
                            this.change_tabs(|tabs| tabs.close(index), window, cx);
                        });
                    },
                ))
            };
        div()
            .id(("tab-around", index))
            .group(group.clone())
            .relative()
            .flex_shrink(1.)
            .min_w(px(56.))
            .w(look::TAB_WIDTH)
            .h(look::TAB)
            .rounded(px(7.))
            .bg(if active {
                palette.selected
            } else {
                palette.hover
            })
            .when(active, |this| this.border_1().border_color(palette.line))
            .on_mouse_down(
                MouseButton::Middle,
                cx.listener(move |this, _, window, cx| {
                    this.change_tabs(|tabs| tabs.close(index), window, cx);
                }),
            )
            .child(
                Button::new(("tab", index))
                    .ghost()
                    .size_full()
                    .px_2()
                    .text_color(if active { palette.ink } else { palette.quiet })
                    .accessibility_label(title.clone())
                    .child(named(mark, title))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        let place = this.tabs.open()[index].clone();
                        this.go(place, window, cx);
                    })),
            )
            .when(many, |this| {
                this.child(
                    div()
                        .absolute()
                        .right_1()
                        .top_0()
                        .h_full()
                        .flex()
                        .items_center()
                        .invisible()
                        .group_hover(group, |this| this.visible())
                        .child(
                            Button::new(("close-tab", index))
                                .ghost()
                                .xsmall()
                                .bg(palette.raised)
                                .icon(Icon::new(IconName::X))
                                .accessibility_label("Close tab")
                                .on_click(close),
                        ),
                )
            })
            .context_menu(menu)
    }

    /// A tab can hold any page.
    fn render_new_tab(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let shell = cx.entity().downgrade();
        let fake = offer(self.shared.live.read(cx).state()) != Offer::Never;
        let fake = fake.then_some(Place::FakeCar);
        let places = [Place::Car, Place::Traffic, Place::Investigations];
        let places = places.into_iter().chain(fake);
        let places = places.chain([Place::Profiles, self.docs(cx)]);
        let modules = self.modules_listed(cx).into_iter().map(Place::Module);
        let places: Vec<_> = places
            .chain(modules)
            .map(|place| {
                // What they are called, not what is open in them.
                let name = match &place {
                    Place::Investigations => "Investigations".into(),
                    Place::Docs(_) => "Docs".into(),
                    Place::Car
                    | Place::Traffic
                    | Place::FakeCar
                    | Place::Profiles
                    | Place::Module(_) => self.title(&place, cx),
                };
                (place, name)
            })
            .collect();
        Button::new("new-tab")
            .ghost()
            .small()
            .text_color(cx.palette().quiet)
            .icon(Icon::new(IconName::Plus))
            .accessibility_label("Open in a new tab")
            .tooltip("Open in a new tab")
            .dropdown_menu_with_anchor(Anchor::TopLeft, move |menu, _, _| {
                places.iter().fold(menu, |menu, (place, name)| {
                    let (shell, place, name) = (shell.clone(), place.clone(), name.clone());
                    menu.item(
                        PopupMenuItem::new(name)
                            .icon(Icon::new(icon(&place)))
                            .on_click(move |_, window, cx| {
                                let place = place.clone();
                                let _ = shell.update(cx, |this, cx| {
                                    this.change_tabs(|tabs| tabs.open_beside(place), window, cx);
                                });
                            }),
                    )
                })
            })
    }
}
