#![doc = include_str!("../README.md")]
#![warn(missing_docs)]
#![cfg_attr(
    not(test),
    deny(
        clippy::indexing_slicing,
        clippy::arithmetic_side_effects,
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::unreachable
    )
)]

mod auth;
mod clipboard;
mod crop;
mod extension;
mod frame;
mod handshake;
mod input;
mod interest;
mod messages;
mod pseudo;
mod tile;
mod update;
mod zrle;

pub use crop::Display;
pub use extension::{Extension, Next, NoExtension, Part};
pub use frame::{Frame, Rect};
pub use input::{Input, InputError, key, keysyms};
pub use pseudo::Cursor;
pub use update::{Last, Stats, Update};
pub use zeroize::Zeroizing;

use std::fmt;

/// Bytes that are overwritten when they are dropped.
pub type SecretBytes = Zeroizing<Vec<u8>>;

/// How to log in.
#[non_exhaustive]
pub enum Profile {
    /// Security type 1: no login (RFC 6143, 7.2.1).
    Desktop,
    /// Security type 2, VNC authentication (RFC 6143, 7.2.2). Only the first eight bytes count.
    /// The method is weak, so it needs at least [`Channel::LocalTrusted`].
    VncPassword(SecretBytes),
    /// The security type of the client's [`Extension`]. Needs [`Channel::VerifiedEncrypted`].
    Extension,
}

/// What the caller knows about the connection that carries the bytes.
///
/// The core sees only bytes, so it can't check this claim. It refuses a [`Profile`] whose login
/// needs a better channel than the one claimed, before it sends anything.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum Channel {
    /// Nothing is known. Only [`Profile::Desktop`] is allowed.
    #[default]
    Unverified,
    /// Loopback, an SSH tunnel, or a virtual machine on this computer: the caller vouches for it.
    /// Also allows [`Profile::VncPassword`].
    LocalTrusted,
    /// Encrypted, with the server's identity checked. Allows every profile.
    VerifiedEncrypted,
}

/// How large a screen the server may announce.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum SizePolicy {
    /// At most 4096 pixels on a side.
    Standard,
    /// At most 16384 pixels on a side and 44,236,800 in all, and what fits
    /// [`Config::available_bytes`].
    Large,
}

/// The settings of a connection. Make one with [`Config::new`], then set what differs.
#[non_exhaustive]
pub struct Config {
    /// How to log in.
    pub profile: Profile,
    /// What carries the bytes.
    pub channel: Channel,
    /// How large the screen may be.
    pub size: SizePolicy,
    /// Memory the caller can spare. With [`SizePolicy::Large`], a screen may take a quarter of
    /// what is left after 128 MiB.
    pub available_bytes: Option<u64>,
    /// Ask for the extended clipboard, which carries UTF-8 text both ways; see
    /// [`Client::offer_text`]. Off unless set.
    pub extended_clipboard: bool,
}

impl Config {
    /// Settings for `profile` over `channel`. A profile with a login starts with
    /// [`SizePolicy::Large`].
    pub fn new(profile: Profile, channel: Channel) -> Self {
        Self {
            size: if matches!(profile, Profile::Desktop) {
                SizePolicy::Standard
            } else {
                SizePolicy::Large
            },
            profile,
            channel,
            available_bytes: None,
            extended_clipboard: false,
        }
    }

    fn accepts(&self, width: u16, height: u16) -> bool {
        if width == 0 || height == 0 {
            return false;
        }
        let side = width.max(height);
        match self.size {
            SizePolicy::Standard => side <= 4096,
            SizePolicy::Large => {
                let area = u64::from(width).saturating_mul(u64::from(height));
                side <= 16384
                    && area <= 44_236_800
                    && self
                        .available_bytes
                        .is_none_or(|bytes| area <= bytes.saturating_sub(128 << 20) / 16)
            }
        }
    }
}

/// Bytes for the server. They may hold a login or typed text, and are overwritten when dropped.
pub struct Packet(SecretBytes);

impl AsRef<[u8]> for Packet {
    fn as_ref(&self) -> &[u8] {
        &self.0
    }
}

/// What the server said about its screen (RFC 6143, 7.3.2).
pub struct Server {
    /// Width in pixels, kept up to date when the screen changes size.
    pub width: u16,
    /// Height in pixels, kept up to date when the screen changes size.
    pub height: u16,
    /// The desktop's name, read as Latin-1.
    pub name: String,
}

/// Why a connection ended. It holds numbers only, never text from the server or a secret.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Failure {
    /// The profile needs a better [`Channel`].
    Channel,
    /// The password is empty or holds a zero byte.
    Credentials,
    /// The server doesn't speak version 3.8.
    Version,
    /// The server refused before the login; see [`Client::refusal`].
    Refused,
    /// The server doesn't offer the profile's security type; see [`Client::offered`].
    UnsupportedSecurity,
    /// The server refused the login with this code; see [`Client::refusal`].
    Authentication(u32),
    /// The server refused a connection without a login with this code.
    SecurityResult(u32),
    /// A screen of this size isn't accepted.
    Size(u16, u16),
    /// The desktop's name is longer than 4096 bytes.
    NameLength(u32),
    /// Bytes that don't fit the protocol.
    Protocol,
    /// A rectangle is empty or outside the screen.
    Geometry,
    /// One update draws more than four times the screen.
    Work,
    /// An encoding that wasn't asked for.
    Encoding(i32),
    /// More compressed data than a rectangle or an update may have.
    Compressed,
    /// The compressed data is damaged.
    Deflate,
    /// A rectangle inflates to more than its tiles can hold.
    Inflated,
    /// A ZRLE tile is damaged.
    Tile,
    /// An unknown message type.
    Message(u8),
    /// The pointer's shape is larger than 256 pixels on a side.
    Cursor,
    /// The screen changed size twice in one update.
    RepeatedResize,
    /// The pseudo-encodings of one update hold more than 4 MiB.
    PseudoBudget,
    /// Memory ran out.
    Allocation,
    /// The connection broke; for the caller to pass to [`Client::abort`].
    Transport,
    /// The connection ended.
    Eof,
    /// The caller closed the client.
    Closed,
    /// The [`Extension`] gave up, with a code of its own.
    Extension(u16),
}

impl fmt::Display for Failure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "VNC connection failed: {self:?}")
    }
}

impl std::error::Error for Failure {}

/// Something the server said.
#[non_exhaustive]
pub enum Event {
    /// The handshake is over; input is accepted from here on.
    Ready,
    /// The screen, the pointer's shape or the size changed.
    Update(Update),
    /// The server rang the bell.
    Bell,
    /// The server set colour map entries. They are skipped: the core asks for true colour.
    ColourMap,
    /// The server has new text to paste.
    CutText(String),
    /// The server has new text to paste, but it was skipped: it is over 8192 bytes, or over
    /// 256 KiB with the extended clipboard.
    CutTextTooLong,
    /// For an [`Extension`], with a code of its own.
    Extension(u16),
}

/// What the caller has to do next.
pub enum Action {
    /// Read from the connection, then call [`Client::advance`] with the bytes.
    NeedInput,
    /// Call [`Client::advance`] again. Long work is split, so the caller can do something else.
    Yield,
    /// Write these bytes to the connection.
    Send(Packet),
    /// Something happened.
    Event(Event),
    /// The connection is over.
    Closed(Failure),
}

/// The result of one [`Client::advance`].
pub struct Step {
    /// How many bytes of the input were used. Pass the rest again, before anything newer.
    pub consumed: usize,
    /// What to do next.
    pub action: Action,
}

/// One VNC connection, from the server's first byte to its last.
pub struct Client<E: Extension = NoExtension> {
    config: Config,
    screen: frame::Screen,
    decoder: update::Decoder,
    extras: pseudo::Extras,
    phase: handshake::Phase,
    security: u8,
    requests: interest::Requests,
    clipboard: clipboard::Clipboard,
    extension: E,
    wanted: extension::Wanted,
    field: Vec<u8>,
    offered: Vec<u8>,
    refusal: Option<String>,
    server: Option<Server>,
    failure: Option<Failure>,
}

impl Client {
    /// A client for a new connection. Fails if the channel isn't good enough for the profile.
    pub fn new(config: Config) -> Result<Self, Failure> {
        Self::with_extension(config, NoExtension)
    }
}

impl<E: Extension> Client<E> {
    /// Like [`Client::new`], with an [`Extension`] of the protocol.
    pub fn with_extension(config: Config, extension: E) -> Result<Self, Failure> {
        let needed = match config.profile {
            Profile::Desktop => Channel::Unverified,
            Profile::VncPassword(_) => Channel::LocalTrusted,
            Profile::Extension => Channel::VerifiedEncrypted,
        };
        if config.channel < needed.max(extension.channel()) {
            return Err(Failure::Channel);
        }
        config.profile.validate()?;
        Ok(Self {
            config,
            screen: frame::Screen::default(),
            decoder: update::Decoder::default(),
            extras: pseudo::Extras::default(),
            security: 0,
            requests: interest::Requests::default(),
            clipboard: clipboard::Clipboard::default(),
            extension,
            wanted: extension::Wanted::default(),
            phase: handshake::Phase::Version,
            field: Vec::new(),
            offered: Vec::new(),
            refusal: None,
            server: None,
            failure: None,
        })
    }

    /// The extension, with whatever it has learnt. It can't be replaced: its channel was checked
    /// when the client was made.
    pub fn extension(&self) -> &E {
        &self.extension
    }

    /// The server's screen, once it is known.
    pub fn server(&self) -> Option<&Server> {
        self.server.as_ref()
    }

    /// The security types the server offered.
    pub fn offered(&self) -> &[u8] {
        &self.offered
    }

    /// The server's reason for a refusal, up to 512 bytes. It is the server's text: show it as
    /// such, and don't log it without thought.
    pub fn refusal(&self) -> Option<&str> {
        self.refusal.as_deref()
    }

    /// Why the connection ended, if it did.
    pub fn failure(&self) -> Option<Failure> {
        self.failure
    }

    /// Ends the connection and drops the screen and any login. The first reason stays, and is
    /// returned.
    pub fn abort(&mut self, reason: Failure) -> Failure {
        if self.failure.is_none() {
            self.extension.close();
        }
        self.config.profile = Profile::Desktop;
        self.screen = frame::Screen::default();
        self.decoder.zrle = zrle::Zrle::default();
        self.field.clear();
        self.clipboard.close();
        *self.failure.get_or_insert(reason)
    }

    /// Ends the connection because the caller wants to.
    pub fn close(&mut self) -> Failure {
        self.abort(Failure::Closed)
    }

    /// Tells the client that the server closed the connection.
    pub fn eof(&mut self) -> Failure {
        self.abort(self.phase.refusal().unwrap_or(Failure::Eof))
    }

    /// Goes on with `input`, the bytes read but not yet used. It never waits and does a bounded
    /// amount of work. Call it again, with an empty slice if need be, until it answers
    /// [`Action::NeedInput`] or [`Action::Closed`].
    pub fn advance(&mut self, input: &[u8]) -> Step {
        let mut remaining = input;
        let action = match self.failure {
            Some(reason) => Action::Closed(reason),
            None => self
                .drive(&mut remaining)
                .unwrap_or_else(|e| Action::Closed(self.abort(e))),
        };
        Step {
            consumed: input.len().saturating_sub(remaining.len()),
            action,
        }
    }
}
