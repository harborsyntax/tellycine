//! The remote's keys.

/// A key on the remote, from the codes the webOS build of SDL gives them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    Up,
    Down,
    Left,
    Right,
    Ok,
    Back,
    Exit,
    Home,
    Guide,
    ChannelUp,
    ChannelDown,
    Digit(u8),
    Red,
    Green,
    Yellow,
    Blue,
    Play,
    Pause,
    /// The pointer has appeared or gone, which the TV tells apps as if it were a key.
    PointerShown,
    PointerHidden,
    /// Anything else, by SDL's scancode.
    Other(i32),
}

impl Key {
    pub fn from_scancode(code: i32) -> Key {
        match code {
            40 | 88 => Key::Ok,
            41 => Key::Back, // Escape, on a PC's keyboard
            79 => Key::Right,
            80 => Key::Left,
            81 => Key::Down,
            82 => Key::Up,
            // 1 to 9 then 0, on a keyboard and as the remote's number keys.
            30..=39 => Key::Digit(((code - 29) % 10) as u8),
            89..=98 => Key::Digit(((code - 88) % 10) as u8),
            340..=349 => Key::Digit(((code - 339) % 10) as u8),
            72 => Key::Pause,
            261 => Key::Play,
            384 => Key::Home,
            480 => Key::ChannelUp,
            481 => Key::ChannelDown,
            482 => Key::Back,
            484 => Key::PointerShown,
            485 => Key::PointerHidden,
            486 => Key::Red,
            487 => Key::Green,
            488 => Key::Yellow,
            489 => Key::Blue,
            495 => Key::Guide,
            505 => Key::Exit,
            other => Key::Other(other),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Key;

    #[test]
    fn digits_run_from_one_to_zero_on_every_kind_of_number_key() {
        for first in [30, 89, 340] {
            assert_eq!(Key::from_scancode(first), Key::Digit(1));
            assert_eq!(Key::from_scancode(first + 8), Key::Digit(9));
            assert_eq!(Key::from_scancode(first + 9), Key::Digit(0));
        }
    }

    #[test]
    fn unknown_keys_keep_their_code() {
        assert_eq!(Key::from_scancode(500), Key::Other(500));
    }
}
