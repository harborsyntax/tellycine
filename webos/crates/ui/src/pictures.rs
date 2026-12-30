//! Small pictures with colours of their own, kept together in one large one: the last ones used.

use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};

pub const SIDE: usize = 1024;
/// Room for each, with an empty edge.
const CELL: (usize, usize) = (96, 64);
const ACROSS: usize = SIDE / CELL.0;
const CELLS: usize = ACROSS * (SIDE / CELL.1);

/// A small picture, to draw at its own size.
#[derive(Clone, Debug)]
pub struct Picture {
    id: u64,
    pub width: usize,
    pub height: usize,
    /// Red, green, blue and opacity, with the colours multiplied by the opacity.
    pub pixels: Rc<[u8]>,
}

impl PartialEq for Picture {
    fn eq(&self, other: &Picture) -> bool {
        self.id == other.id
    }
}

impl Picture {
    /// `None` if there aren't as many pixels as that takes, or it's too large.
    pub fn new(width: usize, height: usize, pixels: Vec<u8>) -> Option<Picture> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let fits = (1..CELL.0).contains(&width) && (1..CELL.1).contains(&height);
        (fits && pixels.len() == width * height * 4).then(|| Picture {
            id: NEXT.fetch_add(1, Ordering::Relaxed),
            width,
            height,
            pixels: pixels.into(),
        })
    }
}

/// Which picture is in each place, and when it was last drawn.
pub struct Pictures {
    cells: Vec<Option<(u64, u64)>>,
    turn: u64,
    /// Pictures to put in, and where.
    pub changes: Vec<([usize; 2], Picture)>,
}

impl Pictures {
    pub fn new() -> Pictures {
        Pictures { cells: vec![None; CELLS], turn: 0, changes: Vec::new() }
    }

    /// Starts a frame.
    pub fn start(&mut self) {
        self.turn += 1;
    }

    /// Where a picture is, putting it in place of the one that's longest unused if it's new. `None` if
    /// this frame has too many.
    pub fn place(&mut self, picture: &Picture) -> Option<[usize; 2]> {
        let own = self.cells.iter().position(|cell| cell.is_some_and(|(id, _)| id == picture.id));
        let cell = own.or_else(|| {
            let used = |cell: &Option<(u64, u64)>| cell.map_or(0, |(_, turn)| turn);
            let (oldest, last) = self.cells.iter().map(used).enumerate().min_by_key(|(_, turn)| *turn)?;
            (last < self.turn).then_some(oldest)
        })?;
        let place = [cell % ACROSS * CELL.0, cell / ACROSS * CELL.1];
        self.cells[cell] = Some((picture.id, self.turn));
        if own.is_none() {
            self.changes.push((place, picture.clone()));
        }
        Some(place)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn picture() -> Picture {
        Picture::new(2, 2, vec![9; 16]).unwrap()
    }

    #[test]
    fn a_picture_goes_in_once_and_keeps_its_place_while_its_used() {
        let mut pictures = Pictures::new();
        let (first, others) = (picture(), (0..CELLS).map(|_| picture()).collect::<Vec<_>>());
        pictures.start();
        let place = pictures.place(&first);
        assert_eq!((place, pictures.changes.len()), (Some([0, 0]), 1));
        for other in &others[1..] {
            pictures.start();
            assert_ne!(pictures.place(other), place);
            assert_eq!(pictures.place(&first), place);
        }
        assert_eq!(pictures.changes.len(), CELLS);
        // There's one too many now, so the longest unused goes.
        pictures.start();
        let gone = pictures.place(&others[1]);
        assert_eq!(pictures.place(&others[0]), pictures.changes.last().map(|(place, _)| *place));
        assert_eq!((pictures.place(&others[1]), pictures.place(&first)), (gone, place));
    }

    #[test]
    fn a_frame_only_has_so_many() {
        let mut pictures = Pictures::new();
        pictures.start();
        let all: Vec<Picture> = (0..=CELLS).map(|_| picture()).collect();
        assert!(all[..CELLS].iter().all(|picture| pictures.place(picture).is_some()));
        assert_eq!(pictures.place(&all[CELLS]), None);
        assert!(Picture::new(96, 10, vec![0; 96 * 40]).is_none() && Picture::new(2, 2, vec![0; 15]).is_none());
    }
}
