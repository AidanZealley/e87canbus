//! Live traffic, one row per id.

mod detail;
mod editor;
mod history;
mod rows;
mod signal_text;

use std::collections::BTreeMap;

use e87_core::can::Bus;
use e87_core::catalogue::Confidence;
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{
    Button, ButtonVariants as _, Toggle, ToggleGroup, ToggleVariants as _,
};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::table::{
    Column, ColumnSort, DataTable, TableDelegate, TableEvent, TableState,
};
use gpui_kit::component::{ActiveTheme as _, Icon, SelectionKey, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, AppContext as _, Context, Entity, FocusHandle, Focusable, InteractiveElement as _,
    IntoElement, ParentElement as _, Render, SharedString, Styled as _, Subscription, Window,
    actions, div,
};

use crate::bus_color;
use crate::known::{Key, Known, known, reading};
use crate::live::Live;
use crate::problems::grouped;
use crate::shortcut;
use editor::{Editor, EditorEvent, label};
use history::History;
use rows::{Filter, Listed, Rows, Sort};

actions!(sniffer, [Pause, Find, IgnoreBusy]);

const CONTEXT: &str = "Sniffer";

pub fn bind_keys(cx: &mut App) {
    let keys = [
        // Not while typing in the search box, where space is a space.
        shortcut("space", Pause, Some("Sniffer && !Input"), cx),
        shortcut("secondary-f", Find, Some(CONTEXT), cx),
        shortcut("secondary-i", IgnoreBusy, Some(CONTEXT), cx),
    ];
    cx.bind_keys(keys);
    editor::bind_keys(cx);
}

pub struct Sniffer {
    live: Entity<Live>,
    search: Entity<InputState>,
    /// Owns what is listed and how.
    table: Entity<TableState<Rows>>,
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

impl Focusable for Sniffer {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Sniffer {
    pub fn new(live: Entity<Live>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let rows = Rows::new(live.read(cx).state().clone());
        let table = cx.new(|cx| {
            TableState::new(rows, window, cx)
                .col_selectable(false)
                .col_movable(false)
                .col_resizable(false)
        });
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Id, name or sender"));
        let history = History::follow(&live, cx);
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
                    this.selected = table.read(cx).delegate().keys().get(*index).copied();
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

    /// Every change to the rows goes through here. `edit` returns whether any row moved.
    fn change(&mut self, cx: &mut Context<Self>, edit: impl FnOnce(&mut Rows) -> bool) {
        self.table.update(cx, |table, cx| {
            if edit(table.delegate_mut()) {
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

    fn render_toolbar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let rows = self.table.read(cx).delegate();
        let filter = rows.filter().clone();
        let (paused, ignored) = (rows.is_paused(), rows.ignored_bytes());
        let (shown, heard) = (rows.keys().len(), rows.heard());
        let buses = [None, Some(Bus::Kcan), Some(Bus::Ptcan), Some(Bus::Fcan)];
        let listed = [
            Listed::All,
            Listed::Known,
            Listed::Unknown,
            Listed::PointedOut,
        ];
        h_flex()
            .flex_none()
            .flex_wrap()
            .p_2()
            .gap_2()
            .border_b_1()
            .border_color(cx.theme().border)
            .child(
                Button::new("pause")
                    .small()
                    .w_24()
                    .icon(Icon::new(if paused {
                        IconName::Play
                    } else {
                        IconName::Pause
                    }))
                    .label(if paused { "Resume" } else { "Pause" })
                    .tooltip_with_action("Hold this moment on screen", &Pause, Some(CONTEXT))
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_pause(cx))),
            )
            .child(
                ToggleGroup::new("bus")
                    .segmented()
                    .single()
                    .small()
                    .accessibility_label("Bus")
                    .children(buses.map(|bus| {
                        let label = bus.map_or("All", Bus::label);
                        Toggle::new(SharedString::from(format!("bus-{label}")))
                            .label(label)
                            .checked(filter.bus == bus)
                    }))
                    .on_click(cx.listener(move |this, checked: &Vec<bool>, _, cx| {
                        let index = checked.iter().position(|checked| *checked);
                        this.filter(cx, |filter| filter.bus = index.and_then(|it| buses[it]));
                    })),
            )
            .child(
                ToggleGroup::new("listed")
                    .segmented()
                    .single()
                    .small()
                    .accessibility_label("Known or unknown")
                    .children(listed.map(|it| {
                        let label = match it {
                            Listed::All => "All",
                            Listed::Known => "Known",
                            Listed::Unknown => "Unknown",
                            Listed::PointedOut => "Pointed out",
                        };
                        Toggle::new(SharedString::from(format!("listed-{label}")))
                            .label(label)
                            .checked(filter.listed == it)
                    }))
                    .on_click(cx.listener(move |this, checked: &Vec<bool>, _, cx| {
                        let index = checked.iter().position(|checked| *checked);
                        this.filter(cx, |filter| {
                            filter.listed = index.map_or(Listed::All, |it| listed[it]);
                        });
                    })),
            )
            .child(
                Toggle::new("changing")
                    .outline()
                    .small()
                    .label("Changing")
                    .tooltip("Only ids that changed in the last few seconds")
                    .checked(filter.changing)
                    .on_click(cx.listener(|this, changing, _, cx| {
                        this.filter(cx, |filter| filter.changing = *changing);
                    })),
            )
            .child(
                Button::new("ignore-busy")
                    .outline()
                    .small()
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
                    Button::new("ignore-nothing")
                        .ghost()
                        .small()
                        .icon(Icon::new(IconName::X))
                        .label(format!("{ignored} ignored"))
                        .tooltip("Highlight every change again")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.change(cx, Rows::ignore_nothing);
                        })),
                )
            })
            .child(
                div().flex_1().min_w_40().child(
                    Input::new(&self.search)
                        .small()
                        .cleanable(true)
                        .prefix(Icon::new(IconName::Search).small()),
                ),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(if shown == heard {
                        format!("{heard} ids")
                    } else {
                        format!("{shown} of {heard} ids")
                    }),
            )
    }
}

impl Render for Sniffer {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let detail = self.selected.map(|key| {
            div()
                .flex_none()
                .w_96()
                .h_full()
                .border_l_1()
                .border_color(cx.theme().border)
                .child(self.render_detail(key, cx))
        });
        v_flex()
            .id("sniffer")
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
                                .small()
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
const EVERY: usize = 5;
const COUNT: usize = 6;

impl TableDelegate for Rows {
    fn columns_count(&self, _: &App) -> usize {
        7
    }

    fn rows_count(&self, _: &App) -> usize {
        self.keys().len()
    }

    fn column(&self, index: usize, _: &App) -> Column {
        match index {
            BUS => Column::new("bus", "Bus").width(76.),
            ID => Column::new("id", "Id").width(88.).sortable(),
            NAME => Column::new("name", "Name").min_width(210.).sortable(),
            DATA => Column::new("data", "Data").width(232.),
            VALUES => Column::new("values", "Values").min_width(160.),
            EVERY => Column::new("every", "Every")
                .width(96.)
                .text_right()
                .sortable(),
            _ => Column::new("count", "Count")
                .width(104.)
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
            EVERY => Sort::Rate,
            COUNT => Sort::Count,
            _ => Sort::Id,
        };
        self.set_sort(by, sort == ColumnSort::Descending);
        cx.notify();
    }

    fn row_key(&self, index: usize, _: &App) -> Option<SelectionKey> {
        let (bus, id) = self.keys().get(index)?;
        Some((u64::from(*bus as u8) << 16 | u64::from(id.raw())).into())
    }

    fn cell_label(&self, row: usize, column: usize, _: &App) -> Option<SharedString> {
        let key = *self.keys().get(row)?;
        let text = match column {
            BUS => key.0.label().into(),
            ID => key.1.to_string(),
            NAME => known(self.state(), key)?.name(self.state()),
            DATA => self.row(key)?.latest.frame.data.to_string(),
            VALUES => values(self, key),
            EVERY => every(self.row(key)?.every_ms),
            _ => grouped(self.row(key)?.count),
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
        let Some(&key) = self.keys().get(row) else {
            return div().into_any_element();
        };
        let theme = cx.theme();
        let text = self.cell_label(row, column, cx);
        let mono = || div().truncate().font_family(theme.mono_font_family.clone());
        match column {
            BUS => h_flex()
                .gap_1p5()
                .child(div().size_2().rounded_full().bg(bus_color(key.0, theme)))
                .children(text)
                .into_any_element(),
            NAME => match known(self.state(), key) {
                Some(known) => h_flex()
                    .gap_2()
                    .child(div().truncate().children(text))
                    .children(unconfirmed(&known).map(|label| {
                        div()
                            .flex_none()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(label)
                    }))
                    .into_any_element(),
                None => div()
                    .text_color(theme.muted_foreground)
                    .child("Unknown")
                    .into_any_element(),
            },
            ID => h_flex()
                .gap_1()
                .child(mono().children(text))
                .when(self.is_pointed_out(key), |this| {
                    this.child(Icon::new(IconName::Flag).xsmall().text_color(theme.primary))
                })
                .into_any_element(),
            DATA => self.render_bytes(key, cx).into_any_element(),
            VALUES => div().truncate().children(text).into_any_element(),
            _ => mono().children(text).into_any_element(),
        }
    }

    fn render_empty(
        &mut self,
        _: &mut Window,
        cx: &mut Context<TableState<Self>>,
    ) -> impl IntoElement {
        let text = if self.heard() == 0 {
            "Nothing heard yet"
        } else {
            "No ids match these filters"
        };
        h_flex()
            .size_full()
            .justify_center()
            .text_color(cx.theme().muted_foreground)
            .child(text)
    }
}

impl Rows {
    fn render_bytes(&self, key: Key, cx: &App) -> impl IntoElement {
        let theme = cx.theme();
        let data = self
            .row(key)
            .map(|row| row.latest.frame.data)
            .unwrap_or_default();
        h_flex()
            .font_family(theme.mono_font_family.clone())
            .children(data.as_slice().iter().enumerate().map(|(index, byte)| {
                let fresh = self.freshness(key, index);
                div()
                    .w_6()
                    .text_center()
                    .rounded_sm()
                    .when(fresh > 0.0, |this| {
                        this.bg(theme.yellow.opacity(0.5 * fresh))
                    })
                    .child(format!("{byte:02X}"))
            }))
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

fn every(every_ms: Option<f32>) -> String {
    match every_ms {
        None => "Once".into(),
        Some(ms) if ms < 10.0 => format!("{ms:.1} ms"),
        Some(ms) if ms < 10_000.0 => format!("{ms:.0} ms"),
        Some(ms) => format!("{:.0} s", ms / 1000.0),
    }
}
