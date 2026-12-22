//! The extended clipboard: UTF-8 text both ways, from the community RFB specification's
//! "Extended Clipboard Pseudo-Encoding". Off unless [`Config::extended_clipboard`] is set.
//!
//! It changes ClientCutText and ServerCutText (RFC 6143, 7.5.6 and 7.6.4): a negative length
//! announces that many bytes of the new form, a word of flags followed by what they call for.

use super::*;
use flate2::{Compress, Compression, Decompress, FlushCompress, FlushDecompress, Status};

pub(super) const ENCODING: i32 = 0xc0a1_e5ce_u32 as i32;

/// The most text, in either direction, as it travels: UTF-8 with CR LF line ends.
pub(super) const TEXT: usize = 256 << 10;
/// The most bytes of one message from the server.
pub(super) const MESSAGE: usize = 256 << 10;

const TEXT_FORMAT: u32 = 1;
const CAPS: u32 = 1 << 24;
const REQUEST: u32 = 1 << 25;
const PEEK: u32 = 1 << 26;
const NOTIFY: u32 = 1 << 27;
const PROVIDE: u32 = 1 << 28;
const ACTIONS: u32 = CAPS | REQUEST | PEEK | NOTIFY | PROVIDE;

#[derive(Default)]
pub(super) struct Clipboard {
    /// The actions and formats the server takes, and its limit for unsolicited text.
    caps: u32,
    unasked: u32,
    /// The text on offer, as it travels, kept for when the server asks.
    offered: Option<SecretBytes>,
}

impl Clipboard {
    pub fn close(&mut self) {
        *self = Self::default();
    }

    fn takes(&self, bits: u32) -> bool {
        self.caps & bits == bits
    }
}

#[test]
fn line_ends_and_the_terminator_fit_the_first_allocation() {
    let mut c = Client::new(Config::new(Profile::Desktop, Channel::Unverified)).unwrap();
    c.phase = handshake::Phase::Messages;
    c.clipboard.caps = CAPS | PROVIDE | NOTIFY | TEXT_FORMAT;
    c.offer_text("\n\n").unwrap().unwrap();
    let wire = c.clipboard.offered.unwrap();
    assert_eq!(wire.capacity(), 5);
}

/// A ClientCutText in the new form.
fn message(flags: u32, rest: &[u8]) -> Result<Packet, Failure> {
    let length = i32::try_from(rest.len().saturating_add(4)).map_err(|_| Failure::Protocol)?;
    let mut bytes = Zeroizing::new(Vec::with_capacity(rest.len().saturating_add(12)));
    bytes.extend([6, 0, 0, 0]);
    bytes.extend(length.saturating_neg().to_be_bytes());
    bytes.extend(flags.to_be_bytes());
    bytes.extend(rest);
    Ok(Packet(bytes))
}

/// The text itself: its length and the bytes, ending in a zero, in a zlib stream.
fn provide(text: &[u8]) -> Result<Packet, Failure> {
    let length = u32::try_from(text.len()).map_err(|_| Failure::Protocol)?;
    // Leave room for the length and zlib overhead even for incompressible text.
    // compress_vec writes only into spare capacity, never reallocating the buffer.
    let mut packed = Zeroizing::new(Vec::with_capacity(text.len().saturating_add(1024)));
    let mut zlib = Compress::new(Compression::default(), true);
    zlib.compress_vec(&length.to_be_bytes(), &mut packed, FlushCompress::None)
        .map_err(|_| Failure::Deflate)?;
    let status = zlib
        .compress_vec(text, &mut packed, FlushCompress::Finish)
        .map_err(|_| Failure::Deflate)?;
    if status != Status::StreamEnd || zlib.total_in() != u64::from(length).saturating_add(4) {
        return Err(Failure::Deflate);
    }
    message(PROVIDE | TEXT_FORMAT, &packed)
}

/// Inflates until `out` is full. The stream needn't end there, or at all.
fn fill(zlib: &mut Decompress, data: &[u8], out: &mut [u8]) -> Result<(), Failure> {
    let mut done = 0_usize;
    while done < out.len() {
        let used = zlib.total_in();
        let made = zlib.total_out();
        let rest = data.get(used as usize..).ok_or(Failure::Deflate)?;
        let room = out.get_mut(done..).ok_or(Failure::Deflate)?;
        let status = zlib
            .decompress(rest, room, FlushDecompress::None)
            .map_err(|_| Failure::Deflate)?;
        let new = zlib.total_out().saturating_sub(made) as usize;
        done = done.saturating_add(new);
        let stuck = new == 0 && zlib.total_in() == used;
        if done < out.len() && (stuck || status == Status::StreamEnd) {
            return Err(Failure::Deflate);
        }
    }
    Ok(())
}

/// The first format of a `provide`, which is text when its bit is set. `None` if it is too long.
fn provided(data: &[u8]) -> Result<Option<String>, Failure> {
    let mut zlib = Decompress::new(true);
    let mut head = [0; 4];
    fill(&mut zlib, data, &mut head)?;
    let length = u32::from_be_bytes(head) as usize;
    if length > TEXT {
        return Ok(None);
    }
    let mut text = Zeroizing::new(Vec::new());
    text.try_reserve_exact(length)
        .map_err(|_| Failure::Allocation)?;
    text.resize(length, 0);
    fill(&mut zlib, data, &mut text)?;
    if text.last() == Some(&0) {
        text.pop();
    }
    Ok(Some(String::from_utf8_lossy(&text).replace("\r\n", "\n")))
}

/// What a message from the server calls for.
pub(super) enum Answer {
    Nothing,
    Send(Packet),
    Text(String),
    TooLong,
}

impl Clipboard {
    /// `body` is everything after the length of one ServerCutText in the new form.
    pub fn receive(&mut self, body: &[u8]) -> Result<Answer, Failure> {
        let (flags, rest) = body.split_first_chunk::<4>().ok_or(Failure::Protocol)?;
        let flags = u32::from_be_bytes(*flags);
        let text = flags & TEXT_FORMAT != 0;
        if flags & CAPS != 0 {
            // One size for each format bit, the lowest first.
            let formats = (flags & 0xffff).count_ones() as usize;
            if rest.len() < formats.saturating_mul(4) {
                return Err(Failure::Protocol);
            }
            self.caps = flags;
            self.unasked = match rest.first_chunk::<4>() {
                Some(size) if text => u32::from_be_bytes(*size),
                _ => 0,
            };
            // A size of 0 asks the server to announce new text instead of sending it unasked.
            let ours = ACTIONS | TEXT_FORMAT;
            return Ok(Answer::Send(message(ours, &[0; 4])?));
        }
        // Without `caps`, a message holds one action. Anything else is left alone.
        Ok(match flags & 0xff00_0000 {
            NOTIFY if text && self.takes(REQUEST) => {
                Answer::Send(message(REQUEST | TEXT_FORMAT, &[])?)
            }
            PEEK if self.takes(NOTIFY) => {
                let held = if self.offered.is_some() && self.takes(PROVIDE | TEXT_FORMAT) {
                    TEXT_FORMAT
                } else {
                    0
                };
                Answer::Send(message(NOTIFY | held, &[])?)
            }
            REQUEST if text && self.takes(PROVIDE | TEXT_FORMAT) => match &self.offered {
                Some(offered) => Answer::Send(provide(offered)?),
                None => Answer::Nothing,
            },
            PROVIDE if text => provided(rest)?.map_or(Answer::TooLong, Answer::Text),
            _ => Answer::Nothing,
        })
    }
}

impl<E: Extension> Client<E> {
    /// Whether the server has said it takes UTF-8 text, so [`Client::offer_text`] can send it.
    /// It says so soon after [`Event::Ready`], if it has the extended clipboard at all.
    pub fn takes_utf8_text(&self) -> bool {
        self.clipboard.takes(PROVIDE | TEXT_FORMAT)
    }

    /// Offers `text` for the server to paste, as UTF-8. Send the packet; if the server then asks
    /// for the text, the client sends it while it is being advanced.
    ///
    /// `Ok(None)` means the server won't take this offer: send [`Input::CutText`], which only
    /// carries Latin-1. Sending [`Input::CutText`] later does not withdraw a successful offer.
    /// An offer that is refused leaves the earlier one in place.
    pub fn offer_text(&mut self, text: &str) -> Result<Option<Packet>, InputError> {
        self.ready()?;
        if !self.takes_utf8_text() {
            return Ok(None);
        }
        if text.len() > TEXT {
            return Err(InputError::TooLong);
        }
        // CR LF line ends and a zero at the end; a zero inside would end the text early.
        let capacity = text.len().saturating_mul(2).saturating_add(1);
        let mut wire = Zeroizing::new(Vec::with_capacity(capacity));
        let mut after_return = false;
        for byte in text.bytes().filter(|&byte| byte != 0) {
            match byte {
                b'\n' if after_return => (),
                b'\n' | b'\r' => wire.extend(b"\r\n"),
                other => wire.push(other),
            }
            after_return = byte == b'\r';
        }
        wire.push(0);
        if wire.len() > TEXT {
            return Err(InputError::TooLong);
        }
        let packet = if wire.len() < self.clipboard.unasked as usize {
            provide(&wire)
        } else if self.clipboard.takes(NOTIFY) {
            message(NOTIFY | TEXT_FORMAT, &[])
        } else {
            return Ok(None);
        };
        let packet = packet.map_err(InputError::Closed)?;
        self.clipboard.offered = Some(wire);
        Ok(Some(packet))
    }
}
