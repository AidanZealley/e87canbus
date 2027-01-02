//! How the car is drawn: as a workshop drawing, in outlines with centre lines and dimensions.
//!
//! [`super::views`] says what each line is, and only this file says what that looks like.

use gpui_kit::{Hsla, Pixels, px};

use crate::look::{Lamp, Palette};

/// What a line is.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Ink {
    /// The edge of the whole car.
    Outline,
    /// The edge of a part.
    Part,
    /// The same, in front of whatever is behind it.
    Solid,
    /// A crease, a seam or a spoke.
    Detail,
    /// A dimension, or a line from a part to its name.
    Measure,
    /// Through the middle of something round or the same on both sides.
    Axis,
    /// Part of the car that is not where it usually is.
    Moved,
    /// A light, and how bright it is from 0 to 1.
    Light(Lamp, f32),
    /// What a light falls on.
    Beam(Lamp),
    /// The end of a line from a part to its name, or the hub of a needle.
    Dot,
    Needle,
}

pub struct Pen {
    pub width: Pixels,
    pub line: Option<Hsla>,
    pub fill: Option<Hsla>,
    pub dashes: &'static [Pixels],
}

const DASHES: &[Pixels] = &[px(14.), px(4.), px(3.), px(4.)];

pub fn pen(ink: Ink, palette: &Palette) -> Pen {
    let line = |width: f32, colour: Hsla| Pen {
        width: px(width),
        line: Some(colour),
        fill: None,
        dashes: &[],
    };
    let part = || line(1., palette.text.into());
    match ink {
        Ink::Outline => line(1.6, palette.ink.into()),
        Ink::Part => part(),
        Ink::Solid => Pen {
            fill: Some(palette.panel.into()),
            ..part()
        },
        Ink::Detail => line(0.9, palette.faint.into()),
        Ink::Measure => line(0.8, palette.faint.into()),
        Ink::Axis => Pen {
            dashes: DASHES,
            ..line(0.8, palette.faint.into())
        },
        Ink::Moved => Pen {
            fill: Some(palette.panel.into()),
            ..line(1.8, palette.ink.into())
        },
        Ink::Light(_, 0.) => part(),
        Ink::Light(lamp, bright) => Pen {
            fill: Some(Hsla::from(palette.lamp(lamp)).opacity(bright)),
            ..part()
        },
        Ink::Beam(lamp) => line(1., Hsla::from(palette.lamp(lamp)).opacity(0.75)),
        Ink::Dot => Pen {
            width: px(0.),
            line: None,
            fill: Some(palette.quiet.into()),
            dashes: &[],
        },
        Ink::Needle => line(2., palette.ink.into()),
    }
}
