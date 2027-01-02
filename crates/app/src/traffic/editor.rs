//! Writing down what an id means, next to the live data that shows whether it is right.

use cancraft_core::can::Payload;
use cancraft_core::catalogue::{ByteOrder, Confidence, Message, Signal};
use cancraft_engine::{Command, State};
use gpui_kit::assets::IconName;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::button::{Button, ButtonVariants as _, Toggle, ToggleGroup};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::form::{Field, field, v_form};
use gpui_kit::component::input::{InputEvent, InputState, Textarea, TextareaState};
use gpui_kit::component::notification::Notification;
use gpui_kit::component::select::{Select, SelectItem, SelectState};
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Icon, IndexPath, Sizable as _, WindowExt as _, h_flex,
    v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, AppContext as _, Context, Entity, EventEmitter, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, SharedString, Styled as _, Window, actions, div,
};

use super::signal_text::{Part, SignalText};
use crate::known::{Key, reading};
use crate::live::{Live, sentence};
use crate::look;
use crate::sessions::words;
use crate::shortcut;

actions!(editor, [Save]);

const CONTEXT: &str = "MessageEditor";

pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([shortcut("secondary-s", Save, Some(CONTEXT), cx)]);
}

/// A draft of one message. The known message only changes when this is saved.
pub struct Editor {
    live: Entity<Live>,
    key: Key,
    /// What was known when editing began.
    original: Option<Message>,
    name: Entity<InputState>,
    confidence: Confidence,
    sender: Entity<SelectState<Vec<Sender>>>,
    notes: Entity<TextareaState>,
    /// One on each line.
    evidence: Entity<TextareaState>,
    signals: Vec<SignalFields>,
    /// Identifies signals on screen, because their names and order change.
    next: usize,
}

pub enum EditorEvent {
    /// Saved or given up on.
    Finished,
    /// Begin again from what is known now.
    StartAgain,
}

impl EventEmitter<EditorEvent> for Editor {}

struct SignalFields {
    number: usize,
    name: Entity<InputState>,
    start: Entity<InputState>,
    length: Entity<InputState>,
    order: ByteOrder,
    signed: bool,
    scale: Entity<InputState>,
    offset: Entity<InputState>,
    unit: Entity<InputState>,
    values: Entity<TextareaState>,
}

/// A control unit that could be sending this.
#[derive(Clone)]
struct Sender {
    key: String,
    name: SharedString,
}

impl SelectItem for Sender {
    type Value = String;

    fn title(&self) -> SharedString {
        self.name.clone()
    }

    fn value(&self) -> &String {
        &self.key
    }
}

impl Editor {
    pub fn new(live: Entity<Live>, key: Key, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let state = live.read(cx).state().clone();
        let original = state.messages.get(key.0, key.1).cloned();
        let start = original.clone().unwrap_or(Message {
            bus: key.0,
            id: key.1,
            name: String::new(),
            confidence: Confidence::Reported,
            sender: None,
            notes: String::new(),
            evidence: Vec::new(),
            signals: Vec::new(),
        });
        let senders = senders(&state, start.sender.as_deref());
        let chosen = senders
            .iter()
            .position(|sender| Some(&sender.key) == start.sender.as_ref());
        let sender = cx.new(|cx| {
            SelectState::new(senders, chosen.map(IndexPath::new), window, cx).searchable(true)
        });
        let mut editor = Self {
            live,
            key,
            original,
            name: one_line(&start.name, "What it is", window, cx),
            confidence: start.confidence,
            sender,
            notes: lines(&start.notes, "", window, cx),
            evidence: lines(
                &start.evidence.join("\n"),
                "Links and recordings, one on each line",
                window,
                cx,
            ),
            signals: Vec::new(),
            next: 0,
        };
        for signal in &start.signals {
            editor.add(SignalText::from(signal), window, cx);
        }
        let name = editor.name.clone();
        name.update(cx, |name, cx| name.focus(window, cx));
        editor
    }

    fn add(&mut self, text: SignalText, window: &mut Window, cx: &mut Context<Self>) {
        let number = self.next;
        self.next += 1;
        self.signals.push(SignalFields {
            number,
            name: one_line(&text.name, "What it measures", window, cx),
            start: one_line(&text.start, "", window, cx),
            length: one_line(&text.length, "", window, cx),
            order: text.order,
            signed: text.signed,
            scale: one_line(&text.scale, "", window, cx),
            offset: one_line(&text.offset, "", window, cx),
            unit: one_line(&text.unit, "None", window, cx),
            values: lines(&text.values, "1 = On", window, cx),
        });
        cx.notify();
    }

    /// Adds a byte-long signal at the first byte no other signal starts in.
    fn add_next(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let taken: Vec<usize> = self
            .signals
            .iter()
            .filter_map(|it| it.start.read(cx).value().trim().parse::<usize>().ok())
            .map(|bit| bit / 8)
            .collect();
        let byte = (0..8).find(|byte| !taken.contains(byte)).unwrap_or(0);
        self.add(SignalText::starting_at(byte * 8), window, cx);
    }

    /// Every signal that makes sense so far, for showing beside the live data.
    pub fn preview(&self, cx: &App) -> Vec<Signal> {
        let signals = self.signals.iter();
        signals.filter_map(|it| it.text(cx).layout().ok()).collect()
    }

    /// `None` while anything in it is wrong.
    fn message(&self, cx: &App) -> Option<Message> {
        let name = self.name.read(cx).value().trim().to_owned();
        let signals = self.signals.iter().map(|it| it.text(cx).parse().ok());
        let signals = signals.collect::<Option<Vec<_>>>()?;
        let evidence = self.evidence.read(cx).value();
        let evidence = evidence.lines().map(str::trim).filter(|it| !it.is_empty());
        (!name.is_empty()).then(|| Message {
            bus: self.key.0,
            id: self.key.1,
            name,
            confidence: self.confidence,
            sender: self.sender.read(cx).selected_value().cloned(),
            notes: self.notes.read(cx).value().trim().to_owned(),
            evidence: evidence.map(str::to_owned).collect(),
            signals,
        })
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(message) = self.message(cx) else {
            return;
        };
        let task = self.live.read(cx).run(Command::SaveMessage { message }, cx);
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            let _ = this.update_in(cx, |_, window, cx| match result {
                Ok(_) => cx.emit(EditorEvent::Finished),
                Err(error) => {
                    let text = format!("Not saved. {}", sentence(&error));
                    window.push_notification(Notification::error(text), cx);
                }
            });
        })
        .detach();
    }

    fn add_session(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.evidence.update(cx, |evidence, cx| {
            let text = format!("{}\n{name}", evidence.value().trim_end());
            evidence.set_value(text.trim_start().to_owned(), window, cx);
        });
    }

    fn render_signal(&self, index: usize, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let fields = &self.signals[index];
        let text = fields.text(cx);
        let mistake = text.parse().err();
        let wrong = |part: Part| {
            let mistake = mistake.as_ref().filter(|mistake| mistake.part == part);
            mistake.map(|mistake| mistake.text.clone())
        };
        let says = match (text.layout(), self.latest(cx)) {
            (Ok(signal), Some(data)) => Some(match reading(&signal, &data) {
                Some(reading) => format!("Now {reading}"),
                None => "This message is too short to hold these bits".into(),
            }),
            _ => None,
        };
        let id = |part: &str| SharedString::from(format!("signal-{}-{part}", fields.number));
        let number = fields.number;
        let edit = move |this: &mut Self, edit: &dyn Fn(&mut SignalFields)| {
            let found = this.signals.iter_mut().find(|it| it.number == number);
            found.into_iter().for_each(edit);
        };
        v_flex()
            .id(id("box"))
            .gap_2()
            .p_3()
            .border_1()
            .border_color(cx.theme().border)
            .rounded(cx.theme().radius)
            .child(
                h_flex()
                    .justify_between()
                    .text_sm()
                    .child(
                        div()
                            .font_family(cx.theme().mono_font_family.clone())
                            .child(says.unwrap_or_default()),
                    )
                    .child(
                        Button::new(id("remove"))
                            .ghost()
                            .xsmall()
                            .icon(Icon::new(IconName::Trash))
                            .accessibility_label("Remove signal")
                            .tooltip("Remove signal")
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.signals.retain(|it| it.number != number);
                                cx.notify();
                            })),
                    ),
            )
            .child(
                v_form()
                    .small()
                    .columns(6)
                    .child(
                        boxed("Name", wrong(Part::Name))
                            .col_span(4)
                            .child(look::input(&fields.name)),
                    )
                    .child(
                        field()
                            .label("Unit")
                            .col_span(2)
                            .child(look::input(&fields.unit)),
                    )
                    .child(
                        boxed("Start bit", wrong(Part::Bits))
                            .col_span(3)
                            .child(look::input(&fields.start)),
                    )
                    .child(
                        field()
                            .label("Length")
                            .col_span(3)
                            .child(look::input(&fields.length)),
                    )
                    .child(
                        boxed("Multiply by", wrong(Part::Scale))
                            .col_span(3)
                            .child(look::input(&fields.scale)),
                    )
                    .child(
                        field()
                            .label("Then add")
                            .col_span(3)
                            .child(look::input(&fields.offset)),
                    )
                    .child(
                        boxed("Names for values", wrong(Part::Values))
                            .col_span(6)
                            .child(Textarea::new(&fields.values).small()),
                    ),
            )
            .child(
                h_flex()
                    .gap_4()
                    .child(
                        Checkbox::new(id("big"))
                            .small()
                            .label("High byte first")
                            .tooltip("The start bit is then the highest bit, as in DBC files")
                            .checked(fields.order == ByteOrder::Big)
                            .on_click(cx.listener(move |this, big: &bool, _, cx| {
                                let order = if *big {
                                    ByteOrder::Big
                                } else {
                                    ByteOrder::Little
                                };
                                edit(this, &|it| it.order = order);
                                cx.notify();
                            })),
                    )
                    .child(
                        Checkbox::new(id("signed"))
                            .small()
                            .label("Can be negative")
                            .checked(fields.signed)
                            .on_click(cx.listener(move |this, signed: &bool, _, cx| {
                                edit(this, &|it| it.signed = *signed);
                                cx.notify();
                            })),
                    ),
            )
    }

    fn latest(&self, cx: &App) -> Option<Payload> {
        let trace = self.live.read(cx).trace().read(cx).latest();
        Some(trace.rows.get(&self.key)?.latest.frame.data)
    }
}

impl Render for Editor {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let state = self.live.read(cx).state().clone();
        let changed = state.messages.get(self.key.0, self.key.1) != self.original.as_ref();
        let session = state.session.as_ref().map(|it| it.info.name.clone());
        let levels = [
            Confidence::Reported,
            Confidence::Likely,
            Confidence::Confirmed,
        ];
        let signals: Vec<_> = (0..self.signals.len())
            .map(|index| self.render_signal(index, cx).into_any_element())
            .collect();
        v_flex()
            .id("message-editor")
            .test_support()
            .key_context(CONTEXT)
            .on_action(cx.listener(|this, _: &Save, window, cx| this.save(window, cx)))
            .gap_4()
            .when(changed, |this| {
                this.child(
                    h_flex()
                        .gap_2()
                        .text_sm()
                        .child(div().flex_1().child(
                            "This was changed elsewhere since you began. Saving replaces that.",
                        ))
                        .child(
                            Button::new("start-again")
                                .small()
                                .label("Start again from it")
                                .on_click(
                                    cx.listener(|_, _, _, cx| cx.emit(EditorEvent::StartAgain)),
                                ),
                        ),
                )
            })
            .child(
                v_form()
                    .small()
                    .child(field().label("Name").child(look::input(&self.name)))
                    .child(
                        field()
                            .label("How sure")
                            .description(meaning(self.confidence))
                            .child(
                                ToggleGroup::new("confidence")
                                    .segmented()
                                    .single()
                                    .small()
                                    .accessibility_label("How sure")
                                    .children(levels.map(|level| {
                                        Toggle::new(SharedString::from(label(level)))
                                            .label(label(level))
                                            .checked(level == self.confidence)
                                    }))
                                    .on_click(cx.listener(
                                        move |this, checked: &Vec<bool>, _, cx| {
                                            let index = checked.iter().position(|it| *it);
                                            // Clicking the chosen one again leaves it chosen.
                                            if let Some(index) = index {
                                                this.confidence = levels[index];
                                            }
                                            cx.notify();
                                        },
                                    )),
                            ),
                    )
                    .child(
                        field().label("Sent by").child(
                            Select::new(&self.sender)
                                .small()
                                .cleanable(true)
                                .accessibility_label("Sent by")
                                .placeholder("Unknown"),
                        ),
                    )
                    .child(
                        field()
                            .label("Notes")
                            .child(Textarea::new(&self.notes).small()),
                    )
                    .child(
                        field().label("Evidence").child(
                            v_flex()
                                .gap_2()
                                .items_start()
                                .child(Textarea::new(&self.evidence).small())
                                .children(session.map(|name| {
                                    Button::new("add-session")
                                        .small()
                                        .outline()
                                        .label(format!("Add this {}", words::ONE))
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.add_session(&name, window, cx);
                                        }))
                                })),
                        ),
                    ),
            )
            .children(signals)
            .child(
                h_flex()
                    .gap_2()
                    .child(
                        Button::new("add-signal")
                            .small()
                            .outline()
                            .icon(Icon::new(IconName::Plus))
                            .label("Add signal")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.add_next(window, cx);
                            })),
                    )
                    .child(div().flex_1())
                    .child(
                        Button::new("cancel-edit")
                            .small()
                            .ghost()
                            .label("Discard")
                            .on_click(cx.listener(|_, _, _, cx| cx.emit(EditorEvent::Finished))),
                    )
                    .child(
                        Button::new("save-message")
                            .small()
                            .primary()
                            .label("Save")
                            .tooltip_with_action("Write it to car/messages.toml", &Save, None)
                            .disabled(self.message(cx).is_none())
                            .on_click(cx.listener(|this, _, window, cx| this.save(window, cx))),
                    ),
            )
    }
}

impl SignalFields {
    fn text(&self, cx: &App) -> SignalText {
        let value = |input: &Entity<InputState>| input.read(cx).value().to_string();
        SignalText {
            name: value(&self.name),
            start: value(&self.start),
            length: value(&self.length),
            order: self.order,
            signed: self.signed,
            scale: value(&self.scale),
            offset: value(&self.offset),
            unit: value(&self.unit),
            values: self.values.read(cx).value().to_string(),
        }
    }
}

fn senders(state: &State, current: Option<&str>) -> Vec<Sender> {
    let sender = |key: &str, name: &str| Sender {
        key: key.into(),
        name: SharedString::from(name.to_owned()),
    };
    let units = &state.units.units;
    let listed = units.iter().map(|unit| sender(&unit.key, &unit.name));
    // A sender that is not in the list of units must not be lost by opening the editor.
    let other = current.filter(|key| units.iter().all(|unit| unit.key != *key));
    listed.chain(other.map(|key| sender(key, key))).collect()
}

fn boxed(label: &'static str, wrong: Option<String>) -> Field {
    field()
        .label(label)
        .when_some(wrong, |field, wrong| field.error(wrong))
}

fn one_line(
    text: &str,
    placeholder: &'static str,
    window: &mut Window,
    cx: &mut Context<Editor>,
) -> Entity<InputState> {
    let input = cx.new(|cx| {
        InputState::new(window, cx)
            .placeholder(placeholder)
            .default_value(text.to_owned())
    });
    // Mistakes and the preview follow every keystroke.
    cx.subscribe(&input, |_, _, event, cx| {
        if matches!(event, InputEvent::Change) {
            cx.notify();
        }
    })
    .detach();
    input
}

fn lines(
    text: &str,
    placeholder: &'static str,
    window: &mut Window,
    cx: &mut Context<Editor>,
) -> Entity<TextareaState> {
    let input = cx.new(|cx| {
        TextareaState::new(window, cx)
            .auto_grow(1, 6)
            .placeholder(placeholder)
            .default_value(text.to_owned())
    });
    cx.subscribe(&input, |_, _, event, cx| {
        if matches!(event, InputEvent::Change) {
            cx.notify();
        }
    })
    .detach();
    input
}

pub fn label(confidence: Confidence) -> &'static str {
    match confidence {
        Confidence::Reported => "Reported",
        Confidence::Likely => "Likely",
        Confidence::Confirmed => "Confirmed",
    }
}

fn meaning(confidence: Confidence) -> &'static str {
    match confidence {
        Confidence::Reported => "Published for a related car. Not yet seen on this one.",
        Confidence::Likely => "Seen on this car, and it behaved as described.",
        Confidence::Confirmed => "Repeated on this car, and agreed with its owner.",
    }
}
