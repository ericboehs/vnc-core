use super::*;

/// The part of the protocol an [`Extension`] is reading.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Part {
    /// Its security type was chosen; the login follows.
    Login,
    /// A server message of this type; the type byte is already read.
    Message(u8),
    /// A rectangle with this encoding; the rectangle's header is already read.
    Encoding(i32),
}

/// What an [`Extension`] wants next.
#[non_exhaustive]
pub enum Next {
    /// This many bytes from the server, in one piece. The type is the limit: a server can't make
    /// the core set aside more than 64 KiB. `Read(0)` splits long work: the caller gets
    /// [`Action::Yield`], then the extension goes on.
    Read(u16),
    /// Nothing of the server's next bytes. They are dropped as they arrive.
    Skip(u32),
    /// To send this, then go on.
    Send(SecretBytes),
    /// Nothing more: the part is over. The event, if any, goes to the caller.
    /// Returning [`Event::Ready`] closes the connection with [`Failure::Protocol`].
    Done(Option<Event>),
}

/// Additions to the protocol, kept outside this crate.
///
/// The core does the reading, waiting and splitting. It asks an extension only about numbers the
/// extension names, and handles its own numbers itself even if an extension names them too.
///
/// A login of an extension ([`Profile::Extension`]) always needs [`Channel::VerifiedEncrypted`].
/// Before SecurityResult succeeds, the only extension bytes sent are [`Next::Send`] replies
/// during [`Part::Login`] for the selected extension security type. Only the core signals ready.
///
/// Extensions are trusted code. The core doesn't inspect their replies, greetings or messages.
/// Set [`Extension::channel`] for everything you send, even with a built-in profile.
pub trait Extension {
    /// Goes on with `part`. `bytes` is what the last [`Next::Read`] asked for, and empty at the
    /// start of a part and after any other answer. An error ends the connection with
    /// [`Failure::Extension`].
    fn step(&mut self, part: Part, bytes: &[u8]) -> Result<Next, u16>;

    /// The connection is over: drop any login still held. Called once.
    fn close(&mut self);

    /// The least channel this extension may be used on, with any profile.
    fn channel(&self) -> Channel {
        Channel::VerifiedEncrypted
    }

    /// Further version lines to read as version 3.8.
    fn versions(&self) -> &[[u8; 12]] {
        &[]
    }

    /// The security type for [`Profile::Extension`]. 0, 1 and 2 are never used.
    fn security(&self) -> u8 {
        0
    }

    /// Further encodings to ask for, after the core's own.
    fn encodings(&self) -> &[i32] {
        &[]
    }

    #[doc = "Encodings accepted on input without asking for them in SetEncodings."]
    fn receive_only_encodings(&self) -> &[i32] {
        &[]
    }

    #[doc = "Exclude a leading `Next::Read(2)` length field from this encoding's payload budget. Only the first step of each rectangle qualifies."]
    fn has_u16_length_prefix(&self, _code: i32) -> bool {
        false
    }

    /// Further server message types.
    fn messages(&self) -> &[u8] {
        &[]
    }

    /// Bytes to send once, after the first request for the screen.
    fn greeting(&mut self) -> Option<SecretBytes> {
        None
    }

    /// Whether to hold back an almost black copy of a large rectangle that was just drawn, once.
    /// Not in any specification: some servers send one while a display wakes up.
    fn holds_dark_echo(&self) -> bool {
        false
    }
}

/// The plain protocol.
pub struct NoExtension;

impl Extension for NoExtension {
    fn step(&mut self, _: Part, _: &[u8]) -> Result<Next, u16> {
        Err(0)
    }

    fn close(&mut self) {}

    fn channel(&self) -> Channel {
        Channel::Unverified
    }
}

#[derive(Default)]
pub(super) struct Wanted {
    read: usize,
    skip: usize,
    pub prefix: bool,
}

impl<E: Extension> Client<E> {
    pub(super) fn extend(&mut self, part: Part, input: &mut &[u8]) -> Result<Action, Failure> {
        let dropped = self.wanted.skip.min(input.len()).min(262144);
        input.split_off(..dropped).ok_or(Failure::Protocol)?;
        self.wanted.skip = self.wanted.skip.saturating_sub(dropped);
        if self.wanted.skip > 0 {
            return Ok(if input.is_empty() {
                Action::NeedInput
            } else {
                Action::Yield
            });
        }
        if !self.gather(input, self.wanted.read)? {
            return Ok(Action::NeedInput);
        }
        let field = Zeroizing::new(std::mem::take(&mut self.field));
        self.wanted.read = 0;
        let prefix = std::mem::take(&mut self.wanted.prefix);
        let next = self.extension.step(part, &field);
        match next.map_err(Failure::Extension)? {
            Next::Read(n) => self.wanted.read = usize::from(n),
            Next::Skip(n) => self.wanted.skip = n as usize,
            Next::Send(bytes) => return Ok(Action::Send(Packet(bytes))),
            Next::Done(Some(Event::Ready)) => return Err(Failure::Protocol),
            Next::Done(event) => {
                match part {
                    Part::Login => self.phase = handshake::Phase::Result,
                    Part::Message(_) => self.decoder.stage = update::Stage::Message,
                    Part::Encoding(_) => self.decoder.complete()?,
                }
                return Ok(event.map_or(Action::Yield, Action::Event));
            }
        }
        if matches!(part, Part::Encoding(_)) && !(prefix && self.wanted.read == 2) {
            self.charge(self.wanted.read.saturating_add(self.wanted.skip))?;
        }
        Ok(Action::Yield)
    }
}
