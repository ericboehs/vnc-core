use super::*;

/// Something to send to the server.
#[non_exhaustive]
pub enum Input<'a> {
    /// The pointer's place and buttons.
    Pointer {
        /// Column on the screen.
        x: i32,
        /// Row on the screen.
        y: i32,
        /// Bit 0 is the left button, 1 the middle, 2 the right; 3 and 4 are the wheel up and down.
        buttons: u8,
    },
    /// A key.
    Key {
        /// The key's X11 number; see [`key`] and [`keysyms`].
        keysym: u32,
        /// Pressed, or let go.
        down: bool,
    },
    /// Text for the server to paste. Only Latin-1 can be sent: anything else becomes `?`, and the
    /// text ends after 8192 characters. This does not withdraw an earlier [`Client::offer_text`].
    CutText(&'a str),
}

/// Why input wasn't accepted.
#[derive(Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum InputError {
    /// The handshake isn't over; wait for [`Event::Ready`].
    NotReady,
    /// The connection is over.
    Closed(Failure),
    /// The text is over 256 KiB as it would travel.
    TooLong,
}

impl fmt::Display for InputError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotReady => write!(f, "the VNC handshake isn't over"),
            Self::Closed(failure) => failure.fmt(f),
            Self::TooLong => write!(f, "the text is too long for the clipboard"),
        }
    }
}

impl std::error::Error for InputError {}

/// X11 key numbers, from RFC 6143, 7.5.4 and `X11/keysymdef.h`, which it refers to.
#[allow(missing_docs)]
pub mod key {
    pub const BACKSPACE: u32 = 0xff08;
    pub const TAB: u32 = 0xff09;
    pub const RETURN: u32 = 0xff0d;
    pub const ESCAPE: u32 = 0xff1b;
    pub const INSERT: u32 = 0xff63;
    pub const DELETE: u32 = 0xffff;
    pub const HOME: u32 = 0xff50;
    pub const LEFT: u32 = 0xff51;
    pub const UP: u32 = 0xff52;
    pub const RIGHT: u32 = 0xff53;
    pub const DOWN: u32 = 0xff54;
    pub const PAGE_UP: u32 = 0xff55;
    pub const PAGE_DOWN: u32 = 0xff56;
    pub const END: u32 = 0xff57;
    pub const CAPS_LOCK: u32 = 0xffe5;
    pub const SHIFT: u32 = 0xffe1;
    pub const CONTROL: u32 = 0xffe3;
    pub const ALT: u32 = 0xffe9;
    pub const SUPER: u32 = 0xffeb;
    pub const F1: u32 = 0xffbe;
    pub const F12: u32 = 0xffc9;

    /// The key for a printable ASCII character.
    pub fn ascii(byte: u8) -> Option<u32> {
        (32..=126).contains(&byte).then_some(u32::from(byte))
    }

    /// The key for `text`, if it is a single character.
    pub fn character(text: &str) -> Option<u32> {
        let mut chars = text.chars();
        let first = chars.next()?;
        chars.next().is_none().then(|| scalar(first))?
    }

    pub(super) fn scalar(ch: char) -> Option<u32> {
        match u32::from(ch) {
            0..=31 | 127 => None,
            n @ 32..=255 => Some(n),
            n => Some(n | 0x0100_0000),
        }
    }
}

/// The keys that type `text`, without its control characters.
pub fn keysyms(text: &str) -> impl Iterator<Item = u32> + '_ {
    text.chars().filter_map(key::scalar)
}

impl<E: Extension> Client<E> {
    pub(super) fn ready(&self) -> Result<(), InputError> {
        if let Some(error) = self.failure {
            Err(InputError::Closed(error))
        } else if matches!(self.phase, handshake::Phase::Messages) {
            Ok(())
        } else {
            Err(InputError::NotReady)
        }
    }

    /// The bytes that tell the server about `input`.
    pub fn input(&self, input: Input<'_>) -> Result<Packet, InputError> {
        self.ready()?;
        let mut bytes = Zeroizing::new(Vec::with_capacity(match input {
            Input::CutText(text) => 8usize.saturating_add(text.len().min(8192)),
            _ => 8,
        }));
        match input {
            Input::Pointer { x, y, buttons } => {
                bytes.extend([5, buttons]);
                for v in [x, y] {
                    bytes.extend((v.clamp(0, 65535) as u16).to_be_bytes());
                }
            }
            Input::Key { keysym, down } => {
                bytes.extend([4, u8::from(down), 0, 0]);
                bytes.extend(keysym.to_be_bytes());
            }
            Input::CutText(text) => {
                bytes.extend([6, 0, 0, 0]);
                let chars = text.chars().take(8192);
                bytes.extend((chars.clone().count() as u32).to_be_bytes());
                bytes.extend(chars.map(|ch| u8::try_from(ch).unwrap_or(b'?')));
            }
        }
        Ok(Packet(bytes))
    }
}
