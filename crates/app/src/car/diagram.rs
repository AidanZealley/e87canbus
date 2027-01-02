//! Drawing the diagram: cards, the bars between them, and lines that take a bus's colour as they
//! reach it.

use std::rc::Rc;
use std::time::Duration;

use cancraft_core::can::Bus;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{StyledExt as _, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    Animation, AnimationExt as _, AnyElement, App, Background, Bounds, Context, Div, Hsla,
    IntoElement, ParentElement as _, PathBuilder, Pixels, Point, SharedString, Size, Styled,
    Window, canvas, div, fill, linear_color_stop, linear_gradient, point, px, size,
};

use super::layout::{Curve, LEAST_WIDTH, Line, Wired, lay_out, least_height, stretch};
use super::{CarPage, Card, Part, bus_trouble, card, parts};
use crate::live;
use crate::look::{Look as _, Palette};

const LINE: f32 = 1.5;
/// Of a line that is not being followed.
const ASIDE: f32 = 0.55;
/// Of a line to something that has not been heard.
const UNHEARD: f32 = 0.3;
/// How long a glint is.
const TAIL: f32 = 64.;
/// Smooth enough for something so faint, at half the cost.
const GLINTS_PER_SECOND: f32 = 30.;
/// Glints never repeat within one turn of the clock they share.
const TURN: Duration = Duration::from_secs(600);
/// Between a bar and its name.
const CAPTION: Size<Pixels> = size(px(112.), px(38.));

/// What is the same for every frame of the diagram until something changes.
struct Scene {
    parts: Vec<Wired>,
    followed: Part,
    /// Parts that have been heard lately.
    heard: Vec<Part>,
    /// Buses with traffic.
    busy: Vec<Bus>,
}

impl Scene {
    fn is_followed(&self, line: &Line) -> bool {
        self.followed == line.part || self.followed == Part::Bus(line.bus)
    }

    fn is_heard(&self, line: &Line) -> bool {
        self.heard.contains(&line.part)
    }

    /// Something really is passing along this line.
    fn is_busy(&self, line: &Line) -> bool {
        self.is_heard(line) && self.busy.contains(&line.bus)
    }
}

impl CarPage {
    pub(super) fn render_diagram(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let live = self.live.read(cx);
        let parts = parts(live.state());
        let cards: Vec<(Part, Card)> = parts
            .iter()
            .map(|it| (it.part.clone(), card(&it.part, live, cx)))
            .collect();
        let captions: Vec<(Bus, Card, bool)> = Bus::ALL
            .into_iter()
            .map(|bus| {
                let mut caption = card(&Part::Bus(bus), live, cx);
                let status = live::status(live.state(), bus);
                let trouble = bus_trouble(status, live.rate(bus));
                let lost = status.is_some_and(|status| status.dropped > 0);
                if let Some(trouble) = trouble {
                    caption.note = trouble.into();
                } else if lost {
                    caption.note += ", some lost";
                }
                (bus, caption, trouble.is_some() || lost)
            })
            .collect();
        let heard = cards.iter().filter(|(_, card)| card.heard);
        let scene = Rc::new(Scene {
            followed: self.pointed_at.as_ref().unwrap_or(&self.selected).clone(),
            heard: heard.map(|(part, _)| part.clone()).collect(),
            busy: Bus::ALL
                .into_iter()
                .filter(|bus| live.rate(*bus) > 0.)
                .collect(),
            parts,
        });
        let cards: Vec<(Part, AnyElement)> = cards
            .into_iter()
            .map(|(part, card)| {
                let element = self.render_card(&part, card, cx).into_any_element();
                (part, element)
            })
            .collect();
        let captions: Vec<(Bus, AnyElement)> = captions
            .into_iter()
            .map(|(bus, card, worrying)| {
                let caption = self.render_caption(bus, card, worrying, cx);
                (bus, caption.into_any_element())
            })
            .collect();
        let height = least_height(&scene.parts);
        div()
            .relative()
            .size_full()
            .min_h(height)
            .min_w(LEAST_WIDTH)
            .child(lines(scene.clone()).absolute().size_full())
            .children(glints(scene.clone(), cx))
            // On top of the lines, which end behind them.
            .child(
                cards_and_bars(scene, cards, captions)
                    .absolute()
                    .size_full(),
            )
    }

    fn render_card(&self, part: &Part, card: Card, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = cx.palette();
        let id = match part {
            Part::Hub => "part-hub".into(),
            Part::Bus(bus) => format!("part-{bus}"),
            Part::Unit(key) => format!("part-{key}"),
            Part::Module(node) => format!("part-module-{}", node.number()),
        };
        let selected = self.selected == *part;
        let (name, note) = (card.name, card.note);
        let pressed = part_button(id, part, &name, &note, cx)
            .rounded(px(7.))
            .child(
                v_flex()
                    .w_full()
                    .min_w_0()
                    .px_1()
                    .text_left()
                    .line_height(px(17.))
                    .child(
                        div()
                            .truncate()
                            .font_medium()
                            .when(!card.heard, |this| this.text_color(palette.quiet))
                            .child(name),
                    )
                    .child(
                        div()
                            .truncate()
                            .text_xs()
                            .text_color(if card.heard {
                                palette.quiet
                            } else {
                                palette.faint
                            })
                            .child(note),
                    ),
            );
        // Around the button, whose own border goes while the pointer is over it.
        div()
            .size_full()
            .rounded(px(8.))
            .border_1()
            .border_color(if selected {
                palette.ink
            } else {
                palette.strong_line
            })
            .bg(if selected {
                palette.raised
            } else {
                palette.panel
            })
            .child(pressed)
    }

    fn render_caption(
        &self,
        bus: Bus,
        card: Card,
        worrying: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let palette = cx.palette();
        let part = Part::Bus(bus);
        let selected = self.selected == part;
        part_button(format!("part-{bus}"), &part, &card.name, &card.note, cx)
            .when(selected, |this| this.bg(palette.selected))
            .child(
                v_flex()
                    .items_center()
                    .line_height(px(17.))
                    .child(div().font_semibold().child(card.name))
                    .child(
                        div()
                            .text_xs()
                            .text_color(if worrying {
                                palette.warning
                            } else {
                                palette.quiet
                            })
                            .child(card.note),
                    ),
            )
    }
}

/// Selects a part, and follows its lines while the pointer is over it.
fn part_button(
    id: String,
    part: &Part,
    name: &str,
    note: &str,
    cx: &mut Context<CarPage>,
) -> Button {
    let (clicked, over) = (part.clone(), part.clone());
    Button::new(SharedString::from(id))
        .ghost()
        .size_full()
        .px_2()
        .accessibility_label(format!("{name}, {note}"))
        .on_hover(cx.listener(move |this, is_over: &bool, _, cx| {
            this.point_at(&over, *is_over, cx);
        }))
        .on_click(cx.listener(move |this, _, _, cx| this.select(clicked.clone(), cx)))
}

fn lines(scene: Rc<Scene>) -> impl IntoElement + Styled {
    canvas(
        |_, _, _| {},
        move |bounds, (), window, cx| {
            let palette = cx.palette();
            for line in lay_out(&scene.parts, bounds.size).lines {
                let share = if !scene.is_heard(&line) {
                    UNHEARD
                } else if scene.is_followed(&line) {
                    1.
                } else {
                    ASIDE
                };
                let near = Hsla::from(palette.faint).opacity(share);
                let bus = Hsla::from(palette.bus(line.bus)).opacity(share);
                let curve = moved(line.curve(), bounds.origin);
                draw(curve, LINE, near, bus, window);
            }
        },
    )
}

fn cards_and_bars(
    scene: Rc<Scene>,
    cards: Vec<(Part, AnyElement)>,
    captions: Vec<(Bus, AnyElement)>,
) -> impl IntoElement + Styled {
    canvas(
        move |bounds, window, cx| {
            let layout = lay_out(&scene.parts, bounds.size);
            let mut elements = Vec::new();
            let mut place = |mut element: AnyElement, at: Bounds<Pixels>, cx: &mut App| {
                let space = at.size.map(Into::into);
                element.prepaint_as_root(bounds.origin + at.origin, space, window, cx);
                elements.push(element);
            };
            for (part, element) in cards {
                if let Some((_, at)) = layout.cards.iter().find(|(it, _)| *it == part) {
                    place(element, *at, cx);
                }
            }
            for (bus, element) in captions {
                if let Some((_, bar)) = layout.bars.iter().find(|(it, _)| *it == bus) {
                    place(element, caption(bus, bar), cx);
                }
            }
            (layout, scene, elements)
        },
        |bounds, (layout, scene, elements), window, cx| {
            let palette = cx.palette();
            for (bus, bar) in &layout.bars {
                let colour = if scene.busy.contains(bus) {
                    palette.bus(*bus)
                } else {
                    palette.faint
                };
                let bar = Bounds::new(bounds.origin + bar.origin, bar.size);
                window.paint_quad(fill(bar, colour).corner_radii(bar.size.width / 2.));
            }
            for mut element in elements {
                element.paint(window, cx);
            }
            for line in &layout.lines {
                end(bounds.origin + line.card_end, palette, window);
            }
        },
    )
}

/// Above the bar, or below the lowest one, where there is room.
fn caption(bus: Bus, bar: &Bounds<Pixels>) -> Bounds<Pixels> {
    let top = match bus {
        Bus::Fcan => bar.bottom() + px(6.),
        Bus::Kcan | Bus::Ptcan => bar.top() - CAPTION.height - px(6.),
    };
    Bounds::new(point(bar.center().x - CAPTION.width / 2., top), CAPTION)
}

/// A small ring where a line meets a card.
fn end(at: Point<Pixels>, palette: &Palette, window: &mut Window) {
    let ring = |radius: f32| {
        let corner = at - point(px(radius), px(radius));
        Bounds::new(corner, size(px(radius * 2.), px(radius * 2.)))
    };
    window.paint_quad(fill(ring(3.), palette.quiet).corner_radii(px(3.)));
    window.paint_quad(fill(ring(1.75), palette.panel).corner_radii(px(1.75)));
}

/// A light that passes along each line for as long as its bus has traffic. None for anyone who
/// has asked their computer for less motion.
fn glints(scene: Rc<Scene>, cx: &App) -> Option<impl IntoElement + use<>> {
    if cx.reduce_motion() || scene.busy.is_empty() {
        return None;
    }
    let clock = Animation::new(TURN)
        .repeat_synced()
        .with_max_fps(GLINTS_PER_SECOND);
    Some(
        div()
            .absolute()
            .size_full()
            .with_animation("glints", clock, move |this: Div, turn| {
                let (scene, seconds) = (scene.clone(), turn * TURN.as_secs_f32());
                let drawn = canvas(
                    |_, _, _| {},
                    move |bounds, (), window, cx| {
                        let palette = cx.palette();
                        let lines = lay_out(&scene.parts, bounds.size).lines;
                        for (index, line) in lines.iter().enumerate() {
                            if scene.is_busy(line) {
                                let share = if scene.is_followed(line) { 0.8 } else { 0.35 };
                                let bus = Hsla::from(palette.bus(line.bus)).opacity(share);
                                let curve = moved(line.curve(), bounds.origin);
                                // The hub is there to listen, so its traffic comes towards it.
                                let curve = match line.part {
                                    Part::Hub => reversed(curve),
                                    _ => curve,
                                };
                                glint(curve, index, seconds, bus, window);
                            }
                        }
                    },
                );
                this.child(drawn.size_full())
            }),
    )
}

/// Each line has its own pace, so that they never move as one.
fn glint(curve: Curve, index: usize, seconds: f32, colour: Hsla, window: &mut Window) {
    let every = 3.4 + (index as f32 * 0.73) % 2.2;
    let along = (seconds / every + index as f32 * 0.377) % 1.;
    // Passes, and then the line rests.
    let passed = along / 0.62;
    if passed >= 1. {
        return;
    }
    let head = passed * passed * (3. - 2. * passed);
    let [start, .., finish] = curve;
    let length = (finish - start).magnitude() as f32;
    let tail = (head - TAIL / length.max(1.)).max(0.);
    let strength = (passed * std::f32::consts::PI).sin();
    let bright = colour.opacity(strength);
    draw(
        stretch(curve, tail, head),
        LINE + 0.5,
        bright.opacity(0.),
        bright,
        window,
    );
}

/// Strokes a curve that changes colour from its start to its finish.
fn draw(curve: Curve, width: f32, start: Hsla, finish: Hsla, window: &mut Window) {
    let [from, pull_from, pull_to, to] = curve;
    let mut path = PathBuilder::stroke(px(width));
    path.move_to(from);
    path.cubic_bezier_to(to, pull_from, pull_to);
    if let Ok(path) = path.build() {
        window.paint_path(path, across(from.x <= to.x, start, finish));
    }
}

fn across(rightwards: bool, start: Hsla, finish: Hsla) -> Background {
    let angle = if rightwards { 90. } else { 270. };
    linear_gradient(
        angle,
        linear_color_stop(start, 0.),
        linear_color_stop(finish, 1.),
    )
}

fn moved(curve: Curve, by: Point<Pixels>) -> Curve {
    curve.map(|point| point + by)
}

fn reversed([a, b, c, d]: Curve) -> Curve {
    [d, c, b, a]
}
