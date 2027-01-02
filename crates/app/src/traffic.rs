//! Live traffic, one row per id.

mod detail;
mod editor;
mod history;
mod rows;
mod signal_text;

use std::collections::BTreeMap;

use cancraft_core::can::Bus;
use cancraft_core::catalogue::{Confidence, Signal};
use gpui_kit::assets::IconName;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::button::{ButtonVariants as _, Toggle, ToggleVariants as _};
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::table::{
    Column, ColumnSort, DataTable, TableDelegate, TableEvent, TableState,
};
use gpui_kit::component::{ActiveTheme as _, Icon, SelectionKey, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, AppContext as _, Bounds, Context, Entity, FocusHandle, Focusable, InteractiveElement as _,
    IntoElement, ParentElement as _, Render, SharedString, Styled as _, Subscription, Window,
    actions, canvas, div, fill, point, px, size,
};

use crate::fields::label;
use crate::known::{Key, Known, known, reading};
use crate::live::Live;
use crate::look::{self, Look as _, button};
use crate::shell::dot;
use crate::shortcut;
use editor::{Editor, EditorEvent};
pub use history::History;
use history::{BARS, bars_heard, changes_over_time};
use rows::{Filter, Listed, Rows, Sort};

actions!(traffic, [Pause, Find, IgnoreBusy]);

const CONTEXT: &str = "Traffic";

pub fn bind_keys(cx: &mut App) {
    let keys = [
        // Not while typing in the search box, where space is a space.
        shortcut("space", Pause, Some("Traffic && !Input"), cx),
        shortcut("secondary-f", Find, Some(CONTEXT), cx),
        shortcut("secondary-i", IgnoreBusy, Some(CONTEXT), cx),
    ];
    cx.bind_keys(keys);
    editor::bind_keys(cx);
}

pub struct Traffic {
    live: Entity<Live>,
    search: Entity<InputState>,
    /// Owns what is listed and how.
    table: Entity<TableState<Table>>,
    history: Entity<History>,
    /// The id shown in detail. Kept apart from the table's own selection, which lets go of rows
    /// that are filtered out.
    selected: Option<Key>,
    /// Edits not yet saved. Looking at another id does not lose them.
    drafts: BTreeMap<Key, Entity<Editor>>,
    /// Has the keyboard whenever this page is shown, so its shortcuts work without a click.
    focus: FocusHandle,
    _subscriptions: Vec<Subscription>,
}

impl Focusable for Traffic {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Traffic {
    pub fn new(
        live: Entity<Live>,
        history: Entity<History>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let table = Table {
            rows: Rows::new(live.read(cx).state().clone()),
            history: history.clone(),
        };
        let table = cx.new(|cx| {
            TableState::new(table, window, cx)
                .col_selectable(false)
                .col_movable(false)
                .col_resizable(false)
        });
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Id, name or sender"));
        let trace = live.read(cx).trace().clone();
        let _subscriptions = vec![
            cx.observe(&trace, |this, trace, cx| {
                let trace = trace.read(cx);
                let (latest, now_us) = (trace.latest().clone(), trace.now_us());
                this.change(cx, |rows| rows.show(latest, now_us));
            }),
            cx.observe(&live, |this, live, cx| {
                let state = live.read(cx).state().clone();
                this.change(cx, |rows| rows.set_state(state));
            }),
            cx.subscribe(&search, |this, search, event, cx| {
                if matches!(event, InputEvent::Change) {
                    let text = search.read(cx).value().to_string();
                    this.filter(cx, |filter| filter.text = text);
                }
            }),
            cx.subscribe(&table, |this, table, event, cx| {
                if let TableEvent::SelectRow(index) = event {
                    this.selected = table.read(cx).delegate().rows.keys().get(*index).copied();
                    cx.notify();
                }
            }),
        ];
        Self {
            live,
            search,
            table,
            history,
            selected: None,
            drafts: BTreeMap::new(),
            focus: cx.focus_handle(),
            _subscriptions,
        }
    }

    pub fn show_bus(&mut self, bus: Bus, cx: &mut Context<Self>) {
        self.filter(cx, |filter| filter.bus = Some(bus));
    }

    pub fn show_id(&mut self, key: Key, cx: &mut Context<Self>) {
        self.selected = Some(key);
        cx.notify();
    }

    /// Begins saving a number that an investigation found in an id.
    pub fn save_value(
        &mut self,
        key: Key,
        signal: &Signal,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.show_id(key, cx);
        if !self.drafts.contains_key(&key) {
            self.edit(key, window, cx);
        }
        let editor = self.drafts[&key].clone();
        editor.update(cx, |editor, cx| editor.suggest(signal, window, cx));
    }

    /// Every change to the rows goes through here. `edit` returns whether any row moved.
    fn change(&mut self, cx: &mut Context<Self>, edit: impl FnOnce(&mut Rows) -> bool) {
        self.table.update(cx, |table, cx| {
            if edit(&mut table.delegate_mut().rows) {
                // Finds the selected row again by its id.
                table.refresh(cx);
            }
            cx.notify();
        });
        cx.notify();
    }

    fn filter(&mut self, cx: &mut Context<Self>, edit: impl FnOnce(&mut Filter)) {
        self.change(cx, |rows| {
            let mut filter = rows.filter().clone();
            edit(&mut filter);
            rows.set_filter(filter)
        });
    }

    fn toggle_pause(&mut self, cx: &mut Context<Self>) {
        let trace = self.live.read(cx).trace().read(cx);
        let (latest, now_us) = (trace.latest().clone(), trace.now_us());
        let history = self.history.read(cx).samples().clone();
        self.change(cx, |rows| {
            if rows.is_paused() {
                rows.resume();
            } else {
                rows.pause(history);
            }
            rows.show(latest, now_us)
        });
    }

    fn close(&mut self, cx: &mut Context<Self>) {
        self.selected = None;
        self.table.update(cx, |table, cx| table.clear_selection(cx));
        cx.notify();
    }

    fn edit(&mut self, key: Key, window: &mut Window, cx: &mut Context<Self>) {
        let editor = cx.new(|cx| Editor::new(self.live.clone(), key, window, cx));
        cx.subscribe_in(&editor, window, move |this, _, event, window, cx| {
            this.drafts.remove(&key);
            if matches!(event, EditorEvent::StartAgain) {
                this.edit(key, window, cx);
            }
            cx.notify();
        })
        .detach();
        self.drafts.insert(key, editor);
        cx.notify();
    }

    /// How much of what was heard is listed.
    pub fn summary(&self, cx: &App) -> Option<SharedString> {
        let rows = &self.table.read(cx).delegate().rows;
        let (shown, heard) = (rows.keys().len(), rows.heard());
        let ids = match heard {
            0 => return None,
            _ if shown == heard => format!("{heard} ids"),
            _ => format!("{shown} of {heard} ids"),
        };
        Some(if rows.is_paused() {
            format!("{ids}, paused").into()
        } else {
            ids.into()
        })
    }

    fn render_toolbar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = cx.palette();
        let rows = &self.table.read(cx).delegate().rows;
        let filter = rows.filter().clone();
        let (paused, ignored) = (rows.is_paused(), rows.ignored_bytes());
        let buses = [None, Some(Bus::Kcan), Some(Bus::Ptcan), Some(Bus::Fcan)];
        let buses = buses.map(|bus| (bus, bus.map_or("All buses", Bus::label)));
        let listed = [
            (Listed::All, "Any id"),
            (Listed::Known, "Known"),
            (Listed::Unknown, "Unknown"),
            (Listed::PointedOut, "Pointed out"),
        ];
        h_flex()
            .flex_none()
            .h(look::TOOLBAR)
            .px_3()
            .gap_2()
            .border_b_1()
            .border_color(palette.line)
            .text_color(palette.text)
            .child(
                button("pause")
                    .text_color(palette.text)
                    .icon(Icon::new(if paused {
                        IconName::Play
                    } else {
                        IconName::Pause
                    }))
                    .label(if paused { "Resume" } else { "Pause" })
                    .tooltip_with_action("Hold this moment on screen", &Pause, Some(CONTEXT))
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_pause(cx))),
            )
            .child(self.choice("bus", &buses, filter.bus, |filter, bus| filter.bus = bus, cx))
            .child(self.choice(
                "listed",
                &listed,
                filter.listed,
                |filter, listed| filter.listed = listed,
                cx,
            ))
            .child(
                Toggle::new("changing")
                    .outline()
                    .small()
                    .h(look::BUTTON)
                    .label("Changing")
                    .tooltip("Only ids that changed in the last few seconds")
                    .checked(filter.changing)
                    .on_click(cx.listener(|this, changing, _, cx| {
                        this.filter(cx, |filter| filter.changing = *changing);
                    })),
            )
            .child(
                button("ignore-busy")
                    .text_color(palette.text)
                    .label("Ignore what's busy")
                    .tooltip_with_action(
                        "Stop highlighting bytes that are changing now, so the next change stands out",
                        &IgnoreBusy,
                        Some(CONTEXT),
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.change(cx, Rows::ignore_busy);
                    })),
            )
            .when(ignored > 0, |this| {
                this.child(
                    button("ignore-nothing")
                        .ghost()
                        .icon(Icon::new(IconName::X))
                        .label(format!("{ignored} ignored"))
                        .tooltip("Highlight every change again")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.change(cx, Rows::ignore_nothing);
                        })),
                )
            })
            .child(
                div().flex_1().min_w_24().child(
                    look::input(&self.search)
                        .cleanable(true)
                        .prefix(Icon::new(IconName::Search).small()),
                ),
            )
    }

    /// A button that shows one part of the filter and opens the other choices for it.
    fn choice<T: Copy + PartialEq + 'static>(
        &self,
        id: &'static str,
        choices: &[(T, &'static str)],
        current: T,
        choose: fn(&mut Filter, T),
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<T> {
        let chosen = choices.iter().find(|(choice, _)| *choice == current);
        let choices = choices.to_vec();
        let page = cx.entity().downgrade();
        button(id)
            .text_color(cx.palette().text)
            .label(chosen.map_or("", |(_, label)| label))
            .dropdown_caret(true)
            .dropdown_menu(move |menu, _, _| {
                choices.iter().fold(menu, |menu, (choice, label)| {
                    let (page, choice) = (page.clone(), *choice);
                    menu.item(
                        PopupMenuItem::new(*label)
                            .checked(choice == current)
                            .on_click(move |_, _, cx| {
                                let _ = page.update(cx, |this, cx| {
                                    this.filter(cx, |filter| choose(filter, choice));
                                });
                            }),
                    )
                })
            })
    }
}

impl Render for Traffic {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let detail = self.selected.map(|key| {
            div()
                .flex_none()
                .w(look::INSPECTOR)
                .h_full()
                .border_l_1()
                .border_color(cx.palette().line)
                .child(self.render_detail(key, cx))
        });
        v_flex()
            .id("traffic")
            .test_support()
            .size_full()
            .track_focus(&self.focus)
            .key_context(CONTEXT)
            .on_action(cx.listener(|this, _: &Pause, _, cx| this.toggle_pause(cx)))
            .on_action(cx.listener(|this, _: &IgnoreBusy, _, cx| {
                this.change(cx, Rows::ignore_busy);
            }))
            .on_action(cx.listener(|this, _: &Find, window, cx| {
                this.search
                    .update(cx, |search, cx| search.focus(window, cx));
            }))
            .child(self.render_toolbar(cx))
            .child(
                h_flex()
                    .flex_1()
                    .min_h_0()
                    .items_stretch()
                    .child(
                        div().flex_1().min_w_0().h_full().child(
                            DataTable::new(&self.table)
                                .bordered(false)
                                .accessibility_label("Traffic"),
                        ),
                    )
                    .children(detail),
            )
    }
}

const BUS: usize = 0;
const ID: usize = 1;
const NAME: usize = 2;
const DATA: usize = 3;
const VALUES: usize = 4;
const CHANGES: usize = 5;
const RATE: usize = 6;

/// What the component needs to draw the rows.
struct Table {
    rows: Rows,
    history: Entity<History>,
}

impl TableDelegate for Table {
    fn columns_count(&self, _: &App) -> usize {
        7
    }

    fn rows_count(&self, _: &App) -> usize {
        self.rows.keys().len()
    }

    fn column(&self, index: usize, _: &App) -> Column {
        match index {
            BUS => Column::new("bus", "").width(30.),
            ID => Column::new("id", "ID").width(72.).sortable(),
            NAME => Column::new("name", "Message").min_width(150.).sortable(),
            DATA => Column::new("data", "Data").width(182.),
            VALUES => Column::new("values", "Value").min_width(90.),
            CHANGES => Column::new("changes", "Changes, last 30 s").width(134.),
            _ => Column::new("rate", "Rate")
                .width(84.)
                .text_right()
                .sortable(),
        }
    }

    fn fill_column(&self, index: usize, _: &App) -> bool {
        matches!(index, NAME | VALUES)
    }

    fn perform_sort(
        &mut self,
        index: usize,
        sort: ColumnSort,
        _: &mut Window,
        cx: &mut Context<TableState<Self>>,
    ) {
        let by = match index {
            _ if sort == ColumnSort::Default => Sort::Id,
            NAME => Sort::Name,
            RATE => Sort::Rate,
            _ => Sort::Id,
        };
        self.rows.set_sort(by, sort == ColumnSort::Descending);
        cx.notify();
    }

    fn row_key(&self, index: usize, _: &App) -> Option<SelectionKey> {
        let (bus, id) = self.rows.keys().get(index)?;
        Some((u64::from(*bus as u8) << 16 | u64::from(id.raw())).into())
    }

    fn cell_label(&self, row: usize, column: usize, _: &App) -> Option<SharedString> {
        let rows = &self.rows;
        let key = *rows.keys().get(row)?;
        let text = match column {
            BUS => key.0.label().into(),
            ID => key.1.to_string(),
            NAME => known(rows.state(), key)?.name(rows.state()),
            DATA => rows.row(key)?.latest.frame.data.to_string(),
            VALUES => values(rows, key),
            RATE => rate(rows.row(key)?.every_ms),
            _ => return None,
        };
        Some(text.into())
    }

    fn render_td(
        &mut self,
        row: usize,
        column: usize,
        _: &mut Window,
        cx: &mut Context<TableState<Self>>,
    ) -> impl IntoElement {
        let Some(&key) = self.rows.keys().get(row) else {
            return div().into_any_element();
        };
        let palette = cx.palette();
        let text = self.cell_label(row, column, cx);
        match column {
            BUS => h_flex()
                .size_full()
                .justify_end()
                .child(dot(palette.bus(key.0)))
                .into_any_element(),
            ID => h_flex()
                .gap_1()
                .font_family(cx.theme().mono_font_family.clone())
                .text_xs()
                .children(text)
                .when(self.rows.is_pointed_out(key), |this| {
                    this.child(Icon::new(IconName::Flag).xsmall().text_color(palette.ink))
                })
                .into_any_element(),
            NAME => match known(self.rows.state(), key) {
                Some(known) => h_flex()
                    .gap_2()
                    .child(div().truncate().children(text))
                    .children(unconfirmed(&known).map(|label| {
                        div()
                            .flex_none()
                            .text_xs()
                            .text_color(palette.quiet)
                            .child(label)
                    }))
                    .into_any_element(),
                None => div()
                    .text_color(palette.quiet)
                    .child("Unknown")
                    .into_any_element(),
            },
            DATA => self.render_bytes(key, cx).into_any_element(),
            CHANGES => self.render_changes(key, cx).into_any_element(),
            VALUES => div()
                .truncate()
                .text_color(palette.text)
                .children(text)
                .into_any_element(),
            _ => div()
                .truncate()
                .text_color(palette.quiet)
                .children(text)
                .into_any_element(),
        }
    }

    fn render_empty(
        &mut self,
        _: &mut Window,
        cx: &mut Context<TableState<Self>>,
    ) -> impl IntoElement {
        let text = if self.rows.heard() == 0 {
            "Nothing heard yet"
        } else {
            "No ids match these filters"
        };
        h_flex()
            .size_full()
            .justify_center()
            .text_color(cx.palette().quiet)
            .child(text)
    }
}

impl Table {
    /// Bytes brighten as they change and fade back, which shows movement without any colour.
    fn render_bytes(&self, key: Key, cx: &App) -> impl IntoElement {
        let palette = cx.palette();
        let row = self.rows.row(key);
        let data = row.map(|row| row.latest.frame.data).unwrap_or_default();
        h_flex()
            .font_family(cx.theme().mono_font_family.clone())
            .text_size(look::MONO_TEXT)
            .children(data.as_slice().iter().enumerate().map(|(index, byte)| {
                let fresh = self.rows.freshness(key, index);
                div()
                    .w(px(21.))
                    .text_color(look::between(palette.quiet, palette.ink, fresh))
                    .child(format!("{byte:02X}"))
            }))
    }

    /// When this id's data changed. Rare changes are bright, because they are the ones that answer
    /// to something being pressed.
    fn render_changes(&self, key: Key, cx: &App) -> impl IntoElement {
        let palette = cx.palette();
        let samples = self.rows.held().unwrap_or(self.history.read(cx).samples());
        let ignored = self.rows.ignored(key);
        let bars = samples
            .get(&key)
            .map(|samples| changes_over_time(samples, ignored, self.rows.now_us()))
            .unwrap_or([0; BARS]);
        // How many bars there has been time for.
        let heard = samples
            .get(&key)
            .map_or(0, |samples| bars_heard(samples, self.rows.now_us()));
        let busy = bars.iter().filter(|count| **count > 0).count();
        let most = bars.iter().copied().max().unwrap_or(0).max(1) as f32;
        let colour = if busy * 4 > heard {
            palette.faint
        } else {
            palette.ink
        };
        canvas(
            |_, _, _| (),
            move |bounds, (), window, _| {
                let step = bounds.size.width / bars.len() as f32;
                for (index, count) in bars.iter().enumerate() {
                    // A bar with one change must still be told from one with none.
                    let share = match count {
                        0 => 0.06,
                        _ => 0.3 + 0.7 * (1.0 + *count as f32).ln() / (1.0 + most).ln(),
                    };
                    let size = size(px(1.25), bounds.size.height * share);
                    let left = bounds.left() + step * index as f32;
                    let corner = point(left, bounds.bottom() - size.height);
                    let colour = if *count == 0 { palette.faint } else { colour };
                    window.paint_quad(fill(Bounds::new(corner, size), colour));
                }
            },
        )
        .w(px(118.))
        .h(px(18.))
    }
}

/// A warning that a name has not been confirmed on this car.
fn unconfirmed(known: &Known) -> Option<&'static str> {
    match known {
        Known::Message(message) => {
            (message.confidence != Confidence::Confirmed).then(|| label(message.confidence))
        }
        Known::Module(..) => None,
        Known::Awake(_) => Some("Reported"),
    }
}

/// Every signal as text, such as `Speed 87.4 km/h · Moving Yes`.
fn values(rows: &Rows, key: Key) -> String {
    let (Some(Known::Message(message)), Some(row)) = (known(rows.state(), key), rows.row(key))
    else {
        return String::new();
    };
    let data = &row.latest.frame.data;
    let alone = message.signals.len() == 1;
    let texts = message.signals.iter().filter_map(|signal| {
        let reading = reading(signal, data)?;
        Some(if alone {
            reading
        } else {
            format!("{} {reading}", signal.name)
        })
    });
    texts.collect::<Vec<_>>().join(" · ")
}

/// How often an id is sent, such as `100/s`.
pub fn rate(every_ms: Option<f32>) -> String {
    match every_ms {
        None => "Once".into(),
        Some(ms) if ms <= 1_000.0 => format!("{:.0}/s", 1_000.0 / ms),
        Some(ms) => format!("Every {:.0} s", ms / 1_000.0),
    }
}
