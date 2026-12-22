use super::*;
use frame::Raw;

/// What one framebuffer update changed.
#[derive(Default, Debug, PartialEq, Eq)]
pub struct Update {
    /// The rectangles drawn, in order.
    pub drawn: Vec<Rect>,
    /// The screen has a new size; see [`Client::server`].
    pub resized: bool,
    /// The pointer has a new shape; see [`Client::cursor`].
    pub cursor_changed: bool,
}

/// The last rectangle of the core's own encodings, for diagnosis.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Last {
    /// Raw pixels.
    Raw {
        /// Where.
        rect: Rect,
        /// Every pixel was black.
        black: bool,
    },
    /// A copy of another part of the screen.
    Copy {
        /// The source.
        from: Rect,
        /// The target.
        to: Rect,
    },
    /// ZRLE pixels.
    Zrle {
        /// Where.
        rect: Rect,
        /// Every pixel was black.
        black: bool,
    },
    /// A new size of the screen.
    Size {
        /// Width in pixels.
        width: u16,
        /// Height in pixels.
        height: u16,
    },
}

/// Counts since the connection began, for diagnosis.
#[derive(Default, Debug, PartialEq, Eq)]
pub struct Stats {
    /// Framebuffer updates begun.
    pub updates: u64,
    /// Raw rectangles.
    pub raw: u64,
    /// CopyRect rectangles.
    pub copy: u64,
    /// ZRLE rectangles.
    pub zrle: u64,
    /// Pointer shapes.
    pub cursor: u64,
    /// Changes of the screen's size.
    pub resizes: u64,
    /// ZRLE rectangles at least 95 percent black.
    pub dark: u64,
    /// Dark rectangles held back; see [`Extension::holds_dark_echo`].
    pub skipped_echoes: u64,
    /// Rectangles that were all black.
    pub black: u64,
    /// The pixels in those.
    pub black_area: u64,
    /// The last rectangle.
    pub last: Option<Last>,
}

#[derive(Default, Clone, Copy)]
pub(super) enum Stage {
    #[default]
    Message,
    Other(messages::Other),
    Extension(Part),
    Header,
    Rect,
    Pseudo(pseudo::Pseudo),
    Raw(Raw),
    Length(Rect),
    Tiles(Rect),
    Source(Rect),
    Copy(Rect, Rect, u16),
}

#[derive(Default)]
pub(super) struct Decoder {
    pub stage: Stage,
    left: u16,
    work: usize,
    compressed: usize,
    pub zrle: zrle::Zrle,
    pub update: Update,
    pub stats: Stats,
}

impl Decoder {
    pub fn complete(&mut self) -> Result<(), Failure> {
        self.left = self.left.checked_sub(1).ok_or(Failure::Protocol)?;
        self.stage = Stage::Rect;
        Ok(())
    }
}

impl<E: Extension> Client<E> {
    /// Whether every message so far is complete.
    pub fn at_message_boundary(&self) -> bool {
        self.failure.is_none()
            && matches!(self.phase, handshake::Phase::Messages)
            && matches!(self.decoder.stage, Stage::Message)
            && self.field.is_empty()
    }

    /// Counts for diagnosis.
    pub fn stats(&self) -> &Stats {
        &self.decoder.stats
    }

    fn drawn(&mut self, rect: Rect, last: Last) -> Result<(), Failure> {
        self.screen.finish(rect)?;
        let d = &mut self.decoder;
        d.update
            .drawn
            .try_reserve(1)
            .map_err(|_| Failure::Allocation)?;
        d.update.drawn.push(rect);
        d.stats.last = Some(last);
        d.complete()
    }

    fn rectangle(&mut self) -> Result<Stage, Failure> {
        let [a, b, c, d, e, f, g, h, i, j, k, l] = self.field.as_slice() else {
            return Err(Failure::Protocol);
        };
        let rect = Rect {
            x: u16::from_be_bytes([*a, *b]),
            y: u16::from_be_bytes([*c, *d]),
            width: u16::from_be_bytes([*e, *f]),
            height: u16::from_be_bytes([*g, *h]),
        };
        let encoding = i32::from_be_bytes([*i, *j, *k, *l]);
        if let Some(state) = self.pseudo(encoding, rect)? {
            return Ok(Stage::Pseudo(state));
        }
        if !matches!(encoding, 0 | 1 | 16)
            && (self.extension.encodings().contains(&encoding)
                || self.extension.receive_only_encodings().contains(&encoding))
        {
            self.wanted.prefix = self.extension.has_u16_length_prefix(encoding);
            return Ok(Stage::Extension(Part::Encoding(encoding)));
        }
        rect.inside(self.screen.bounds)?;
        let work = &mut self.decoder.work;
        *work = work.saturating_add(rect.area());
        if *work > self.screen.bounds.area().saturating_mul(4) {
            return Err(Failure::Work);
        }
        self.screen.drawing = true;
        match encoding {
            0 => Ok(Stage::Raw(Raw {
                rect,
                row: 0,
                offset: 0,
                black: true,
            })),
            1 => Ok(Stage::Source(rect)),
            16 => Ok(Stage::Length(rect)),
            _ => Err(Failure::Encoding(encoding)),
        }
    }

    pub(super) fn messages(&mut self, input: &mut &[u8]) -> Result<Action, Failure> {
        let length = match self.decoder.stage {
            Stage::Message => 1,
            Stage::Other(state) => return self.other(state, input),
            Stage::Extension(part) => return self.extend(part, input),
            Stage::Header => 3,
            Stage::Rect if self.decoder.left == 0 => {
                self.decoder.stage = Stage::Message;
                self.settle(self.decoder.update.resized);
                let update = std::mem::take(&mut self.decoder.update);
                return Ok(Action::Event(Event::Update(update)));
            }
            Stage::Rect => 12,
            Stage::Pseudo(state) => return self.read_pseudo(state, input),
            Stage::Source(_) | Stage::Length(_) => 4,
            Stage::Tiles(rect) => {
                use zrle::Progress;
                let d = &mut self.decoder;
                match d.zrle.advance(input, rect, &mut self.screen)? {
                    Progress::Input => return Ok(Action::NeedInput),
                    Progress::More => (),
                    Progress::Done { dark, black, skip } => {
                        let last = Last::Zrle { rect, black };
                        let stats = &mut d.stats;
                        stats.zrle = stats.zrle.saturating_add(1);
                        stats.dark = stats.dark.saturating_add(u64::from(dark));
                        if black {
                            stats.black = stats.black.saturating_add(1);
                            stats.black_area = stats.black_area.saturating_add(rect.area() as u64);
                        }
                        if skip {
                            stats.skipped_echoes = stats.skipped_echoes.saturating_add(1);
                            stats.last = Some(last);
                            self.screen.drawing = false;
                            d.complete()?;
                        } else {
                            self.drawn(rect, last)?;
                        }
                    }
                }
                return Ok(Action::Yield);
            }
            Stage::Copy(from, to, row) => {
                self.screen.copy_row(from, to, row)?;
                let next = row.saturating_add(1);
                if next == to.height {
                    self.drawn(to, Last::Copy { from, to })?;
                    self.decoder.stats.copy = self.decoder.stats.copy.saturating_add(1);
                } else {
                    self.decoder.stage = Stage::Copy(from, to, next);
                }
                return Ok(Action::Yield);
            }
            Stage::Raw(mut raw) => {
                if !self.screen.raw_row(input, &mut raw)? {
                    self.decoder.stage = Stage::Raw(raw);
                    return Ok(Action::NeedInput);
                }
                if raw.row == raw.rect.height {
                    let Raw { rect, black, .. } = raw;
                    self.drawn(rect, Last::Raw { rect, black })?;
                    let stats = &mut self.decoder.stats;
                    stats.raw = stats.raw.saturating_add(1);
                    if black {
                        stats.black = stats.black.saturating_add(1);
                        stats.black_area = stats.black_area.saturating_add(rect.area() as u64);
                    }
                } else {
                    self.decoder.stage = Stage::Raw(raw);
                }
                return Ok(Action::Yield);
            }
        };
        if !self.gather(input, length)? {
            return Ok(Action::NeedInput);
        }
        self.decoder.stage = match (self.decoder.stage, self.field.as_slice()) {
            (Stage::Message, [0]) => Stage::Header,
            (Stage::Message, [kind]) => return self.begin_other(*kind),
            (Stage::Header, [_, a, b]) => {
                self.decoder.left = u16::from_be_bytes([*a, *b]);
                self.extras.bytes = 0;
                self.decoder.work = 0;
                self.decoder.compressed = 0;
                self.decoder.stats.updates = self.decoder.stats.updates.saturating_add(1);
                Stage::Rect
            }
            (Stage::Rect, _) => self.rectangle()?,
            (Stage::Length(rect), bytes) => {
                let size = handshake::number(bytes)? as usize;
                let total = self.decoder.compressed.saturating_add(size);
                if size > 64 << 20 || total > 256 << 20 {
                    return Err(Failure::Compressed);
                }
                self.decoder.compressed = total;
                let hold = self.extension.holds_dark_echo();
                self.decoder.zrle.begin(rect, size, hold)?;
                Stage::Tiles(rect)
            }
            (Stage::Source(to), [a, b, c, d]) => {
                let from = Rect {
                    x: u16::from_be_bytes([*a, *b]),
                    y: u16::from_be_bytes([*c, *d]),
                    ..to
                };
                from.inside(self.screen.bounds)?;
                Stage::Copy(from, to, 0)
            }
            _ => return Err(Failure::Protocol),
        };
        self.field.clear();
        Ok(Action::Yield)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compressed_budget() {
        let mut c = Client::new(Config::new(Profile::Desktop, Channel::Unverified)).unwrap();
        c.decoder.stage = Stage::Length(Rect::default());
        c.decoder.compressed = 256 << 20;
        assert!(matches!(
            c.messages(&mut &[0, 0, 0, 1][..]),
            Err(Failure::Compressed)
        ));
    }

    #[test]
    fn wipe_paths() {
        for cancel in [true, false] {
            let profile = Profile::VncPassword(Zeroizing::new(vec![1; 8]));
            let mut c = Client::new(Config::new(profile, Channel::LocalTrusted)).unwrap();
            c.advance(b"RFB 003.008\n");
            c.advance(&[1, 2]);
            if cancel {
                c.close();
            } else {
                assert!(matches!(c.advance(&[0; 16]).action, Action::Send(_)));
            }
            assert!(matches!(c.config.profile, Profile::Desktop));
        }
    }
}
