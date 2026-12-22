use super::*;

const VERSION: [u8; 12] = *b"RFB 003.008\n";
// SetPixelFormat (RFC 6143, 7.5.1): 32 bits, little-endian, so a pixel is blue, green, red, unused.
const FORMAT: &[u8] = &[
    0, 0, 0, 0, 32, 24, 0, 1, 0, 255, 0, 255, 0, 255, 16, 8, 0, 0, 0, 0,
];
// ZRLE, CopyRect, Raw, Cursor, DesktopSize.
const ENCODINGS: [i32; 5] = [16, 1, 0, -239, -223];

#[derive(Clone, Copy)]
pub(super) enum Phase {
    Version,
    Count,
    Offer(usize),
    Challenge,
    Extension,
    Result,
    ReasonLength(Failure),
    Reason(Failure, usize),
    Init,
    Name(u16, u16, usize),
    Initialize,
    Encodings,
    Request,
    Greeting,
    Ready,
    Messages,
}

impl Phase {
    pub(super) fn refusal(self) -> Option<Failure> {
        match self {
            Self::ReasonLength(e) | Self::Reason(e, _) => Some(e),
            _ => None,
        }
    }
}

pub(super) fn latin1(bytes: &[u8]) -> Result<String, Failure> {
    let mut text = String::new();
    text.try_reserve_exact(bytes.len().saturating_mul(2))
        .map_err(|_| Failure::Allocation)?;
    text.extend(bytes.iter().copied().map(char::from));
    Ok(text)
}

pub(super) fn number(bytes: &[u8]) -> Result<u32, Failure> {
    Ok(u32::from_be_bytes(
        bytes.try_into().map_err(|_| Failure::Protocol)?,
    ))
}

impl<E: Extension> Client<E> {
    fn choose(&self) -> Result<u8, Failure> {
        let wanted = match self.config.profile {
            Profile::Desktop => 1,
            Profile::VncPassword(_) => 2,
            Profile::Extension => match self.extension.security() {
                0..=2 => return Err(Failure::UnsupportedSecurity),
                own => own,
            },
        };
        self.offered
            .contains(&wanted)
            .then_some(wanted)
            .ok_or(Failure::UnsupportedSecurity)
    }

    fn send(&mut self, next: Phase, bytes: &[u8]) -> Result<Action, Failure> {
        self.phase = next;
        Ok(Action::Send(Packet(Zeroizing::new(bytes.to_vec()))))
    }

    pub(super) fn gather(&mut self, input: &mut &[u8], length: usize) -> Result<bool, Failure> {
        let need = length
            .checked_sub(self.field.len())
            .ok_or(Failure::Protocol)?;
        let (head, tail) = input
            .split_at_checked(need.min(input.len()))
            .ok_or(Failure::Protocol)?;
        self.field
            .try_reserve_exact(need)
            .map_err(|_| Failure::Allocation)?;
        self.field.extend_from_slice(head);
        *input = tail;
        Ok(self.field.len() == length)
    }

    pub(super) fn drive(&mut self, input: &mut &[u8]) -> Result<Action, Failure> {
        use Phase::*;
        loop {
            let length = match self.phase {
                Version => 12,
                Count => 1,
                Offer(n) | Reason(_, n) | Name(_, _, n) => n,
                Result | ReasonLength(_) => 4,
                Challenge => 16,
                Extension => return self.extend(Part::Login, input),
                Init => 24,
                Initialize => {
                    if !self.screen.initialize()? {
                        return Ok(Action::Yield);
                    }
                    return self.send(Encodings, FORMAT);
                }
                Encodings => {
                    let more = self.extension.encodings();
                    let clipboard = self
                        .config
                        .extended_clipboard
                        .then_some(clipboard::ENCODING);
                    let count = ENCODINGS.len().saturating_add(more.len());
                    let count = count.saturating_add(usize::from(clipboard.is_some()));
                    let count = u16::try_from(count).map_err(|_| Failure::Protocol)?;
                    let mut wire = vec![2, 0];
                    wire.extend(count.to_be_bytes());
                    for encoding in ENCODINGS.iter().chain(clipboard.iter()).chain(more) {
                        wire.extend(encoding.to_be_bytes());
                    }
                    return self.send(Request, &wire);
                }
                Request => {
                    self.requests.sent();
                    let server = self.server.as_ref().ok_or(Failure::Protocol)?;
                    let mut wire = vec![3, 0, 0, 0, 0, 0];
                    wire.extend(server.width.to_be_bytes());
                    wire.extend(server.height.to_be_bytes());
                    return self.send(Greeting, &wire);
                }
                Greeting => {
                    self.phase = Ready;
                    match self.extension.greeting() {
                        Some(bytes) => return Ok(Action::Send(Packet(bytes))),
                        None => continue,
                    }
                }
                Ready => {
                    self.phase = Messages;
                    return Ok(Action::Event(Event::Ready));
                }
                Messages => {
                    if let Some(action) = self.request() {
                        return Ok(action);
                    }
                    return self.messages(input);
                }
            };
            if !self.gather(input, length)? {
                return Ok(Action::NeedInput);
            }
            let bytes = std::mem::take(&mut self.field);
            self.phase = match self.phase {
                Version => {
                    let known = |line: &[u8; 12]| bytes == line;
                    if !known(&VERSION) && !self.extension.versions().iter().any(known) {
                        return Err(Failure::Version);
                    }
                    return self.send(Count, &VERSION);
                }
                Count => match bytes.as_slice() {
                    [0] => ReasonLength(Failure::Refused),
                    [n] => Offer(usize::from(*n)),
                    _ => return Err(Failure::Protocol),
                },
                Offer(_) => {
                    self.offered = bytes;
                    let choice = self.choose()?;
                    self.security = choice;
                    let next = match choice {
                        1 => Result,
                        2 => Challenge,
                        _ => Extension,
                    };
                    return self.send(next, &[choice]);
                }
                Challenge => {
                    let packet = auth::password(self.take_profile(), bytes)?;
                    self.phase = Result;
                    return Ok(Action::Send(packet));
                }
                Result => match number(&bytes)? {
                    0 => return self.send(Init, &[1]),
                    code if self.security == 1 => return Err(Failure::SecurityResult(code)),
                    code => ReasonLength(Failure::Authentication(code)),
                },
                ReasonLength(error) => Reason(error, number(&bytes)?.min(512) as usize),
                Reason(error, _) => {
                    self.refusal = Some(latin1(&bytes)?);
                    return Err(error);
                }
                Init => {
                    let [a, b, c, d, ..] = bytes.as_slice() else {
                        return Err(Failure::Protocol);
                    };
                    let width = u16::from_be_bytes([*a, *b]);
                    let height = u16::from_be_bytes([*c, *d]);
                    if !self.config.accepts(width, height) {
                        return Err(Failure::Size(width, height));
                    }
                    let length = number(bytes.get(20..).ok_or(Failure::Protocol)?)?;
                    if length > 4096 {
                        return Err(Failure::NameLength(length));
                    }
                    Name(width, height, length as usize)
                }
                Name(width, height, _) => {
                    self.screen.resize(width, height)?;
                    self.server = Some(Server {
                        width,
                        height,
                        name: latin1(&bytes)?,
                    });
                    Initialize
                }
                _ => return Err(Failure::Protocol),
            };
        }
    }
}
