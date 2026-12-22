use super::*;
use handshake::{latin1, number};
use update::Stage;

#[derive(Clone, Copy)]
pub(super) enum Other {
    Map,
    Cut,
    Text(usize),
    Drain(usize, After),
}

#[derive(Clone, Copy)]
pub(super) enum After {
    Map,
    Long,
}

impl<E: Extension> Client<E> {
    pub(super) fn begin_other(&mut self, kind: u8) -> Result<Action, Failure> {
        self.field.clear();
        self.decoder.stage = match kind {
            1 => Stage::Other(Other::Map),
            2 => return self.notify(Event::Bell),
            3 => Stage::Other(Other::Cut),
            _ if self.extension.messages().contains(&kind) => Stage::Extension(Part::Message(kind)),
            _ => return Err(Failure::Message(kind)),
        };
        Ok(Action::Yield)
    }

    fn more(&mut self, state: Other) -> Result<Action, Failure> {
        self.decoder.stage = Stage::Other(state);
        Ok(Action::Yield)
    }

    fn notify(&mut self, event: Event) -> Result<Action, Failure> {
        self.decoder.stage = Stage::Message;
        Ok(Action::Event(event))
    }

    fn drain(&mut self, input: &mut &[u8], n: usize, after: After) -> Result<Action, Failure> {
        let step = n.min(input.len()).min(262144);
        input.split_off(..step).ok_or(Failure::Protocol)?;
        if step != n {
            self.decoder.stage = Stage::Other(Other::Drain(n.saturating_sub(step), after));
            return Ok(if input.is_empty() {
                Action::NeedInput
            } else {
                Action::Yield
            });
        }
        self.notify(match after {
            After::Map => Event::ColourMap,
            After::Long => Event::CutTextTooLong,
        })
    }

    pub(super) fn other(&mut self, state: Other, input: &mut &[u8]) -> Result<Action, Failure> {
        use Other::*;
        let length = match state {
            Map => 5,
            Cut => 7,
            Text(n) => n,
            Drain(n, after) => return self.drain(input, n, after),
        };
        if !self.gather(input, length)? {
            return Ok(Action::NeedInput);
        }
        let field = std::mem::take(&mut self.field);
        match (state, field.as_slice()) {
            (Map, [_, _, _, a, b]) => {
                let count = usize::from(u16::from_be_bytes([*a, *b]));
                self.more(Drain(count.saturating_mul(6), After::Map))
            }
            (Cut, [_, _, _, tail @ ..]) => {
                let n = number(tail)? as usize;
                self.more(if n <= 8192 {
                    Text(n)
                } else {
                    Drain(n, After::Long)
                })
            }
            (Text(_), bytes) => self.notify(Event::CutText(latin1(bytes)?)),
            _ => Err(Failure::Protocol),
        }
    }
}
