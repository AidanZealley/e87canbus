//! Which pages are open, and the way back to where you were.

use std::path::PathBuf;

use cancraft_core::module::uds::ModuleAddress;

/// Something the window can show. Everything that opens a page says which with one of these.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Place {
    Car,
    Traffic,
    Investigations,
    FakeCar,
    Profiles,
    /// A file in `docs/`, or none when that could not be read.
    Docs(Option<PathBuf>),
    /// Each has a page of its own, so several can be open.
    Module(ModuleAddress),
}

impl Place {
    /// Whether one tab shows both. Each page has one view, so it can be in only one tab.
    fn shares_tab(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Docs(_), Self::Docs(_)) => true,
            _ => self == other,
        }
    }
}

/// Never empty, and no page is in two tabs.
pub struct Tabs {
    open: Vec<Place>,
    active: usize,
    /// Places left, newest last.
    back: Vec<Place>,
    /// Places come back from, newest last.
    forward: Vec<Place>,
}

impl Tabs {
    pub fn new(first: Place) -> Self {
        Self {
            open: vec![first],
            active: 0,
            back: Vec::new(),
            forward: Vec::new(),
        }
    }

    pub fn open(&self) -> &[Place] {
        &self.open
    }

    pub fn active(&self) -> usize {
        self.active
    }

    pub fn place(&self) -> &Place {
        &self.open[self.active]
    }

    /// Goes to a place, in the tab that has its page or else in this one.
    pub fn go(&mut self, place: Place) {
        self.leave(&place);
        self.reveal(place);
    }

    /// Goes to a place, in the tab that has its page or else in a new one.
    pub fn open_beside(&mut self, place: Place) {
        self.leave(&place);
        self.add(place.clone());
        self.reveal(place);
    }

    /// Adds a tab without going to it.
    pub fn add(&mut self, place: Place) {
        if !self.open.iter().any(|open| open.shares_tab(&place)) {
            self.open.push(place);
        }
    }

    /// The tab that has a place's page, if there is one and it is not the last.
    pub fn close_place(&mut self, place: &Place) {
        if let Some(index) = self.open.iter().position(|open| open.shares_tab(place)) {
            self.close(index);
        }
    }

    /// The last tab stays open.
    pub fn close(&mut self, index: usize) {
        if self.open.len() == 1 || index >= self.open.len() {
            return;
        }
        if index == self.active {
            let next = if index + 1 < self.open.len() {
                index + 1
            } else {
                index - 1
            };
            self.go(self.open[next].clone());
        }
        self.open.remove(index);
        if index < self.active {
            self.active -= 1;
        }
    }

    /// The tab this many along, going round at the ends.
    pub fn step(&mut self, by: isize) {
        let count = self.open.len() as isize;
        let next = (self.active as isize + by).rem_euclid(count) as usize;
        self.go(self.open[next].clone());
    }

    pub fn can_go_back(&self) -> bool {
        !self.back.is_empty()
    }

    pub fn can_go_forward(&self) -> bool {
        !self.forward.is_empty()
    }

    pub fn go_back(&mut self) {
        if let Some(place) = self.back.pop() {
            self.forward.push(self.place().clone());
            self.reveal(place);
        }
    }

    pub fn go_forward(&mut self) {
        if let Some(place) = self.forward.pop() {
            self.back.push(self.place().clone());
            self.reveal(place);
        }
    }

    fn leave(&mut self, place: &Place) {
        if self.place() != place {
            self.back.push(self.place().clone());
            self.forward.clear();
        }
    }

    fn reveal(&mut self, place: Place) {
        let found = self.open.iter().position(|open| open.shares_tab(&place));
        self.active = found.unwrap_or(self.active);
        self.open[self.active] = place;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn doc(name: &str) -> Place {
        Place::Docs(Some(name.into()))
    }

    #[test]
    fn a_page_is_never_in_two_tabs() {
        let mut tabs = Tabs::new(Place::Car);
        tabs.open_beside(Place::Traffic);
        tabs.open_beside(doc("car.md"));
        tabs.open_beside(Place::Car);
        tabs.go(doc("hub.md"));
        assert_eq!(tabs.open(), [Place::Car, Place::Traffic, doc("hub.md")]);
        assert_eq!(tabs.active(), 2);
    }

    #[test]
    fn back_and_forward_retrace_every_step() {
        let mut tabs = Tabs::new(Place::Car);
        tabs.go(doc("car.md"));
        tabs.go(doc("car.md"));
        tabs.go(doc("hub.md"));
        tabs.go_back();
        assert_eq!(tabs.place(), &doc("car.md"));
        tabs.go_back();
        assert_eq!(tabs.place(), &Place::Car);
        assert!(!tabs.can_go_back());
        tabs.go_forward();
        tabs.go_forward();
        assert_eq!(tabs.place(), &doc("hub.md"));
        tabs.go_back();
        tabs.go(Place::Traffic);
        assert!(!tabs.can_go_forward());
    }

    #[test]
    fn closing_keeps_the_page_being_read() {
        let mut tabs = Tabs::new(Place::Car);
        tabs.open_beside(Place::Traffic);
        tabs.open_beside(doc("car.md"));
        tabs.close(0);
        assert_eq!(tabs.place(), &doc("car.md"));
        tabs.close(1);
        assert_eq!(tabs.place(), &Place::Traffic);
        tabs.close(0);
        assert_eq!(tabs.open(), [Place::Traffic]);
    }

    #[test]
    fn stepping_goes_round() {
        let mut tabs = Tabs::new(Place::Car);
        tabs.open_beside(Place::Traffic);
        tabs.step(1);
        assert_eq!(tabs.place(), &Place::Car);
        tabs.step(-1);
        assert_eq!(tabs.place(), &Place::Traffic);
    }
}
