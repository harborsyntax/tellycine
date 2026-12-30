//! One picture holding every letter in use, so a frame is drawn in a single go.

use std::collections::HashMap;
use std::hash::Hash;

pub const SIDE: usize = 2048;
/// Left empty around each shape.
const GAP: usize = 1;

/// Where a shape is in the picture, and where it goes from the point it's drawn at.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Place {
    pub x: usize,
    pub y: usize,
    pub width: usize,
    pub height: usize,
    pub left: i32,
    pub top: i32,
}

/// Part of the picture that has changed.
pub struct Change {
    pub place: Place,
    pub pixels: Vec<u8>,
}

/// Shapes are put in rows, each as tall as its tallest.
pub struct Atlas<K> {
    places: HashMap<K, Option<Place>>,
    x: usize,
    y: usize,
    row: usize,
    pub changes: Vec<Change>,
    /// There was no room for something, so it all has to start again.
    pub full: bool,
}

/// A shape's coverage, from 0 to 255 a pixel, and where it goes.
pub struct Drawn {
    pub width: usize,
    pub height: usize,
    pub left: i32,
    pub top: i32,
    pub pixels: Vec<u8>,
}

impl<K: Eq + Hash> Atlas<K> {
    pub fn new() -> Atlas<K> {
        let mut atlas = Atlas { places: HashMap::new(), x: 0, y: 0, row: 0, changes: Vec::new(), full: false };
        // The first corner is solid, for boxes.
        atlas.add(Drawn { width: 4, height: 4, left: 0, top: 0, pixels: vec![255; 16] });
        atlas
    }

    /// Where a shape is, drawing it if it's new. `None` if there's nothing to it, or no room.
    pub fn get(&mut self, key: K, draw: impl FnOnce() -> Option<Drawn>) -> Option<Place> {
        if let Some(place) = self.places.get(&key) {
            return *place;
        }
        let place = match draw() {
            Some(drawn) => Some(self.add(drawn)?),
            None => None,
        };
        self.places.insert(key, place);
        place
    }

    fn add(&mut self, drawn: Drawn) -> Option<Place> {
        if self.x + drawn.width > SIDE {
            (self.x, self.y, self.row) = (0, self.y + self.row, 0);
        }
        if drawn.width > SIDE || self.y + drawn.height > SIDE {
            self.full = true;
            return None;
        }
        let Drawn { width, height, left, top, pixels } = drawn;
        let place = Place { x: self.x, y: self.y, width, height, left, top };
        self.x += width + GAP;
        self.row = self.row.max(height + GAP);
        self.changes.push(Change { place, pixels });
        Some(place)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn square(side: usize) -> Option<Drawn> {
        Some(Drawn { width: side, height: side, left: 0, top: 0, pixels: vec![1; side * side] })
    }

    #[test]
    fn shapes_dont_overlap_and_are_drawn_once() {
        let mut atlas = Atlas::new();
        let places: Vec<Place> = (0..200).map(|i| atlas.get(i, || square(20 + i % 30)).unwrap()).collect();
        for (i, a) in places.iter().enumerate() {
            assert!(a.x + a.width <= SIDE && a.y + a.height <= SIDE);
            for b in &places[..i] {
                let apart =
                    a.x >= b.x + b.width || b.x >= a.x + a.width || a.y >= b.y + b.height || b.y >= a.y + a.height;
                assert!(apart, "{a:?} {b:?}");
            }
        }
        assert_eq!(atlas.get(7, || panic!("drawn twice")), Some(places[7]));
        assert_eq!(atlas.get(500, || None), None);
        assert!(!atlas.full);
        assert_eq!(atlas.get(501, || square(SIDE)), None);
        assert!(atlas.full);
    }
}
