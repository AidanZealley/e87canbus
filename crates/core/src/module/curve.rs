//! Steering assistance: how much valve current to apply at each speed.
//!
//! More current means lighter steering. With no current the valve falls back to its heaviest
//! setting, so zero is both the high-speed end of the curve and the failure state.

use serde::{Deserialize, Serialize};
use thiserror::Error;

pub const POINTS: usize = 10;
pub const ENCODED_LEN: usize = POINTS * 4;
/// The highest current in the E92 M3 module's own table.
pub const MAX_MILLIAMPS: u16 = 860;
pub const MAX_KPH: f32 = 300.0;

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Point {
    pub kph: f32,
    pub milliamps: u16,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "Vec<Point>", into = "Vec<Point>")]
pub struct Curve([Point; POINTS]);

#[derive(Debug, Clone, PartialEq, Error)]
pub enum CurveError {
    #[error("a steering curve has {POINTS} points")]
    Count,
    #[error("the first point must be at 0 km/h")]
    Start,
    #[error("speeds must increase from point to point, up to {MAX_KPH} km/h")]
    Speeds,
    #[error("assistance must not increase with speed")]
    Rising,
    #[error("current must be at most {MAX_MILLIAMPS} mA")]
    Current,
}

impl Curve {
    pub fn new(points: [Point; POINTS]) -> Result<Self, CurveError> {
        // Speeds travel in tenths, so compare them that way.
        let tenths = points.map(|point| (point.kph * 10.0).round());
        if tenths[0] != 0.0 {
            return Err(CurveError::Start);
        }
        // Written so that NaN fails too.
        if !tenths.windows(2).all(|pair| pair[0] < pair[1]) || tenths[POINTS - 1] > MAX_KPH * 10.0 {
            return Err(CurveError::Speeds);
        }
        if points.iter().any(|point| point.milliamps > MAX_MILLIAMPS) {
            return Err(CurveError::Current);
        }
        if points
            .windows(2)
            .any(|pair| pair[0].milliamps < pair[1].milliamps)
        {
            return Err(CurveError::Rising);
        }
        Ok(Self(points))
    }

    pub fn points(&self) -> &[Point; POINTS] {
        &self.0
    }

    /// Straight lines between points, flat after the last one.
    pub fn milliamps_at(&self, kph: f32) -> f32 {
        let kph = kph.max(0.0);
        for pair in self.0.windows(2) {
            let (low, high) = (pair[0], pair[1]);
            if kph <= high.kph {
                let along = (kph - low.kph) / (high.kph - low.kph);
                let (from, to) = (f32::from(low.milliamps), f32::from(high.milliamps));
                return from + (to - from) * along;
            }
        }
        f32::from(self.0[POINTS - 1].milliamps)
    }

    /// Ten pairs of big-endian `u16`: tenths of a km/h, then milliamps.
    pub fn encode(&self) -> Vec<u8> {
        self.0
            .iter()
            .flat_map(|point| {
                let [a, b] = ((point.kph * 10.0).round() as u16).to_be_bytes();
                let [c, d] = point.milliamps.to_be_bytes();
                [a, b, c, d]
            })
            .collect()
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, CurveError> {
        if bytes.len() != ENCODED_LEN {
            return Err(CurveError::Count);
        }
        let points: Vec<Point> = bytes
            .as_chunks::<4>()
            .0
            .iter()
            .map(|&[a, b, c, d]| Point {
                kph: f32::from(u16::from_be_bytes([a, b])) / 10.0,
                milliamps: u16::from_be_bytes([c, d]),
            })
            .collect();
        points.try_into()
    }
}

impl TryFrom<Vec<Point>> for Curve {
    type Error = CurveError;

    fn try_from(points: Vec<Point>) -> Result<Self, CurveError> {
        Self::new(points.try_into().map_err(|_| CurveError::Count)?)
    }
}

impl From<Curve> for Vec<Point> {
    fn from(curve: Curve) -> Self {
        curve.0.to_vec()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn curve(milliamps: [u16; POINTS]) -> Result<Curve, CurveError> {
        let speeds = [0., 5., 15., 30., 45., 60., 80., 100., 120., 200.];
        let mut points = [Point {
            kph: 0.0,
            milliamps: 0,
        }; POINTS];
        for (point, (kph, milliamps)) in points.iter_mut().zip(speeds.into_iter().zip(milliamps)) {
            *point = Point { kph, milliamps };
        }
        Curve::new(points)
    }

    #[test]
    fn current_follows_straight_lines_and_stays_flat_at_the_end() {
        let curve = curve([800, 780, 580, 480, 440, 420, 390, 320, 70, 20]).unwrap();
        assert_eq!(curve.milliamps_at(0.0), 800.0);
        assert_eq!(curve.milliamps_at(10.0), 680.0);
        assert_eq!(curve.milliamps_at(110.0), 195.0);
        assert_eq!(curve.milliamps_at(250.0), 20.0);
        assert_eq!(Curve::decode(&curve.encode()), Ok(curve));
    }

    #[test]
    fn unsafe_curves_are_refused() {
        assert_eq!(
            curve([900, 0, 0, 0, 0, 0, 0, 0, 0, 0]),
            Err(CurveError::Current)
        );
        assert_eq!(
            curve([100, 200, 0, 0, 0, 0, 0, 0, 0, 0]),
            Err(CurveError::Rising)
        );
        assert_eq!(Curve::decode(&[0; 8]), Err(CurveError::Count));
        assert_eq!(Curve::decode(&[0; ENCODED_LEN]), Err(CurveError::Speeds));
    }
}
