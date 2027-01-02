//! One id closely: what it means, how it has moved, and which bits are doing the moving.

use std::collections::VecDeque;

use cancraft_core::can::{Bus, Payload};
use cancraft_core::catalogue::{ByteOrder, Confidence, Message, Signal};
use gpui_kit::assets::IconName;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::button::{ButtonVariant, ButtonVariants as _};
use gpui_kit::component::plot::Curve;
use gpui_kit::component::plot::shape::Line;
use gpui_kit::component::{ActiveTheme as _, Icon, WindowExt as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, Context, Entity, Hsla, InteractiveElement as _, IntoElement,
    ParentElement as _, StatefulInteractiveElement as _, Styled as _, Window, canvas, div,
    relative,
};

use super::history::{SPAN_US, Sample, changes, flips, outline};
use super::signal_text::covered;
use super::{Traffic, rate};
use crate::fields::label;
use crate::functions::{self, Draft};
use crate::inspector::{block, fact, mono, section, spaced, title};
use crate::known::{Key, Known, known, number, reading};
use crate::live::Live;
use crate::look::{self, Look as _, button};
use crate::problems::{frames, grouped};
use crate::shell::dot;
use cancraft_engine::Command;

/// Enough to be smooth at any width this panel can have.
const COLUMNS: usize = 240;
const CHANGES: usize = 12;

impl Traffic {
    pub(super) fn render_detail(&self, key: Key, cx: &mut Context<Self>) -> AnyElement {
        let palette = cx.palette();
        let rows = &self.table.read(cx).delegate().rows;
        let state = rows.state().clone();
        let known = known(&state, key);
        let editor = self.drafts.get(&key);
        let history = self.history.read(cx);
        let all = rows.held().unwrap_or(history.samples());
        let empty = VecDeque::new();
        let samples = all.get(&key).unwrap_or(&empty);
        let (now_us, ignored) = (rows.now_us(), rows.ignored(key));
        let from_us = now_us.saturating_sub(SPAN_US);

        let signals = match (editor, known) {
            (Some(editor), _) => editor.read(cx).preview(cx),
            (None, Some(Known::Message(message))) => message.signals.clone(),
            (None, _) => Vec::new(),
        };
        let bytes = samples
            .back()
            .map_or(0, |sample| sample.data.as_slice().len());
        let moved = flips(samples.iter());
        let moving = (0..bytes)
            .filter(|byte| moved[byte * 8..][..8].iter().any(|count| *count > 0))
            .map(whole_byte);
        let plots = |signals: Vec<Signal>| {
            signals
                .into_iter()
                .map(|signal| plotted(&signal, samples, from_us, cx))
                .collect::<Vec<_>>()
        };
        let (signals_drawn, bytes_drawn) = (plots(signals.clone()), plots(moving.collect()));
        let changes = changes(samples, ignored, CHANGES);
        let gap = history.gap_us().is_some_and(|gap| gap >= from_us);

        let (name, confidence, notes, evidence) = match known {
            Some(Known::Message(message)) => (
                message.name.clone(),
                Some(label(message.confidence)),
                message.notes.clone(),
                message.evidence.clone(),
            ),
            Some(other) => (other.name(&state), None, String::new(), Vec::new()),
            None => ("Unknown".into(), None, String::new(), Vec::new()),
        };
        let row = rows.row(key);
        let facts = [
            ("Sender", known.and_then(|it| it.sender(&state))),
            ("Confidence", confidence.map(str::to_owned)),
            ("Rate", row.map(|row| rate(row.every_ms))),
            ("Received", row.map(|row| frames(row.count))),
        ];
        let facts = facts
            .into_iter()
            .filter_map(|(name, value)| Some(fact(name, palette).child(value?)));
        // Ids the platform itself defines are not the user's to rename.
        let editable = matches!(known, None | Some(Known::Message(_))) && editor.is_none();
        let listed = matches!(known, Some(Known::Message(_)));
        let message = match known {
            // A pad is only on K-CAN.
            Some(Known::Message(message)) if key.0 == Bus::Kcan => Some(message.clone()),
            _ => None,
        };

        v_flex()
            .id("detail")
            .test_support()
            .size_full()
            .overflow_y_scroll()
            .child(
                block(palette)
                    .gap_3()
                    .child(
                        h_flex()
                            .gap_1()
                            .child(title(name))
                            .when(editable, |this| {
                                this.child(
                                    button("edit-message")
                                        .label(if listed { "Edit" } else { "Name this id" })
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.edit(key, window, cx);
                                        })),
                                )
                            })
                            .when(listed && editor.is_none(), |this| {
                                this.child(
                                    button("forget")
                                        .ghost()
                                        .icon(Icon::new(IconName::Trash))
                                        .accessibility_label("Forget this message")
                                        .tooltip("Forget this message…")
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.forget(key, window, cx);
                                        })),
                                )
                            })
                            .child(
                                button("close-detail")
                                    .ghost()
                                    .icon(Icon::new(IconName::X))
                                    .accessibility_label("Close")
                                    .on_click(cx.listener(|this, _, _, cx| this.close(cx))),
                            ),
                    )
                    .child(
                        v_flex()
                            .gap_1p5()
                            .child(fact("ID", palette).child(mono(cx).child(key.1.to_string())))
                            .child(
                                fact("Bus", palette)
                                    .child(dot(palette.bus(key.0)))
                                    .child(key.0.label()),
                            )
                            .children(facts),
                    ),
            )
            .children(message.filter(|_| editor.is_none()).map(|message| {
                let live = self.live.clone();
                block(palette).items_start().child(
                    button("make-function")
                        .label("Make a function…")
                        .tooltip("Let a button on a pad send this")
                        .on_click(move |_, window, cx| {
                            make_function(live.clone(), &message, window, cx);
                        }),
                )
            }))
            .when(editor.is_none() && !notes.is_empty(), |this| {
                this.child(block(palette).text_color(palette.text).child(notes))
            })
            .when(editor.is_none() && !evidence.is_empty(), |this| {
                this.child(
                    section("Evidence", palette).children(
                        evidence
                            .into_iter()
                            .map(|it| div().truncate().text_color(palette.text).child(it)),
                    ),
                )
            })
            .when(gap, |this| {
                this.child(
                    block(palette).text_color(palette.warning).child(
                        "This window fell behind, so some of the last minute is missing here.",
                    ),
                )
            })
            .when(!signals_drawn.is_empty(), |this| {
                this.child(section("Signals, last minute", palette).children(signals_drawn))
            })
            // Below the plots, so the effect of each edit is in view.
            .children(editor.map(|editor| block(palette).child(editor.clone())))
            .when(!bytes_drawn.is_empty(), |this| {
                this.child(section("Changing bytes, last minute", palette).children(bytes_drawn))
            })
            .when_some(samples.back(), |this, sample| {
                this.child(section("Bits", palette).child(bits(&sample.data, &moved, &signals, cx)))
            })
            .when(!changes.is_empty(), |this| {
                this.child(section("Latest changes", palette).child(v_flex().children(
                    changes.iter().map(|sample| {
                        let ago = now_us.saturating_sub(sample.at_us) as f64 / 1e6;
                        h_flex()
                            .justify_between()
                            .child(mono(cx).child(spaced(&sample.data)))
                            .child(
                                div()
                                    .text_color(palette.quiet)
                                    .child(format!("{ago:.1} s ago")),
                            )
                    }),
                )))
            })
            .into_any_element()
    }

    fn forget(&mut self, key: Key, window: &mut Window, cx: &mut Context<Self>) {
        let live = self.live.clone();
        window.open_alert_dialog(cx, move |alert, _, _| {
            let live = live.clone();
            alert
                .title("Forget this message?")
                .description("Its name, signals and evidence are removed from car/messages.toml.")
                .confirm()
                .ok_text("Forget")
                .ok_variant(ButtonVariant::Danger)
                .on_ok(move |_, window, cx| {
                    let (bus, id) = key;
                    live.update(cx, |live, cx| {
                        live.attempt(Command::RemoveMessage { bus, id }, window, cx);
                    });
                    true
                })
        });
    }
}

/// Opens the form for a new function. What its data should be is in the message's notes, if anyone
/// knows, as what it says now is most likely that nothing is being pressed.
fn make_function(live: Entity<Live>, message: &Message, window: &mut Window, cx: &mut App) {
    let draft = Draft {
        name: message.name.clone(),
        description: message.notes.clone(),
        // Nobody has sent it from a button yet.
        confidence: message.confidence.min(Confidence::Likely),
        evidence: message.evidence.clone(),
        steps: format!("{} ", message.id),
        about: None,
    };
    functions::make(live, draft, window, cx);
}

fn whole_byte(byte: usize) -> Signal {
    Signal {
        name: format!("Byte {byte}"),
        start: byte as u8 * 8,
        length: 8,
        order: ByteOrder::Little,
        signed: false,
        scale: 1.0,
        offset: 0.0,
        unit: String::new(),
        values: Vec::new(),
    }
}

/// A signal's value now, and its shape over the last minute between its own lowest and highest.
fn plotted(signal: &Signal, samples: &VecDeque<Sample>, from_us: u64, cx: &App) -> AnyElement {
    let palette = cx.palette();
    let recent = samples.iter().filter(|sample| sample.at_us >= from_us);
    let values = recent.filter_map(|it| Some((it.at_us, signal.decode(&it.data)?.value)));
    let points = outline(values, from_us, COLUMNS);
    let (low, high) = points
        .iter()
        .fold((f64::INFINITY, f64::NEG_INFINITY), |(low, high), point| {
            (low.min(point.1), high.max(point.1))
        });
    let now = samples.back().and_then(|it| reading(signal, &it.data));
    let range =
        (low < high).then(|| format!("{} to {}", number(signal, low), number(signal, high)));
    let stroke = palette.ink;
    let name = match signal.name.as_str() {
        "" => "New signal".into(),
        name => name.to_owned(),
    };
    v_flex()
        .gap_1()
        .child(
            h_flex()
                .gap_2()
                .child(div().flex_1().min_w_0().truncate().child(name))
                .children(range.map(|range| div().text_xs().text_color(palette.quiet).child(range)))
                .child(now.unwrap_or_else(|| "–".into())),
        )
        .child(
            canvas(
                |_, _, _| (),
                move |bounds, (), window, _| {
                    let (width, height) = (bounds.size.width.as_f32(), bounds.size.height.as_f32());
                    let span = high - low;
                    Line::new()
                        .data(points)
                        .x(move |point: &(f32, f64)| Some(point.0 * width))
                        .y(move |point: &(f32, f64)| {
                            let up = if span > 0.0 {
                                ((point.1 - low) / span) as f32
                            } else {
                                0.5
                            };
                            // Leaves room for the line's own thickness at both ends.
                            Some(1.0 + (1.0 - up) * (height - 2.0))
                        })
                        .stroke(stroke)
                        .curve(Curve::Linear)
                        .paint(&bounds, window);
                },
            )
            .w_full()
            .h_8(),
        )
        .into_any_element()
}

/// Every bit, brighter the more it has changed. Underlined bits belong to a signal.
fn bits(data: &Payload, moved: &[u32; 64], signals: &[Signal], cx: &App) -> impl IntoElement {
    let palette = cx.palette();
    let claimed = signals.iter().fold(0, |bits, it| bits | covered(it));
    let most = moved.iter().copied().max().unwrap_or(0).max(1) as f32;
    let rows = data.as_slice().iter().enumerate().map(|(index, byte)| {
        let cells = (0..8).rev().map(|bit| {
            let number = index * 8 + bit;
            let count = moved[number];
            // A bit that changed once must still be told from one that never did.
            let strength = (1.0 + count as f32).ln() / (1.0 + most).ln();
            div()
                .id(("bit", number))
                .flex_1()
                .text_center()
                .border_b_2()
                .border_color(if claimed >> number & 1 == 1 {
                    palette.ink.into()
                } else {
                    Hsla::transparent_black()
                })
                .text_color(if count > 0 {
                    palette.ink
                } else {
                    palette.faint
                })
                .when(count > 0, |this| {
                    this.bg(Hsla::from(palette.ink).opacity(0.08 + 0.22 * strength))
                })
                .tooltip(move |window, cx| {
                    let text = format!("Bit {number}, changed {} times", grouped(count.into()));
                    gpui_kit::component::tooltip::Tooltip::new(text).build(window, cx)
                })
                .child(if byte >> bit & 1 == 1 { "1" } else { "0" })
        });
        h_flex()
            .gap_0p5()
            .child(
                div()
                    .w(relative(0.3))
                    .text_color(palette.quiet)
                    .child(format!("{}–{}", index * 8 + 7, index * 8)),
            )
            .children(cells)
            .child(div().w_8().text_right().child(format!("{byte:02X}")))
    });
    v_flex()
        .gap_0p5()
        .font_family(cx.theme().mono_font_family.clone())
        .text_size(look::MONO_TEXT)
        .children(rows)
}
