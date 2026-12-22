use super::*;

#[derive(Default)]
pub(super) struct Requests {
    since_update: u8,
    wanted: Option<Rect>,
    full: bool,
}

impl Requests {
    pub fn sent(&mut self) {
        self.since_update = self.since_update.saturating_add(1);
    }
}

impl Rect {
    /// The part of this rectangle inside `bounds`, if any.
    pub fn clipped(self, bounds: Rect) -> Option<Self> {
        let rect = Self {
            width: self.width.min(bounds.width.saturating_sub(self.x)),
            height: self.height.min(bounds.height.saturating_sub(self.y)),
            ..self
        };
        (rect.area() > 0).then_some(rect)
    }

    fn union(self, other: Self) -> Self {
        let x = self.x.min(other.x);
        let y = self.y.min(other.y);
        let right = |r: Self| r.x.saturating_add(r.width);
        let bottom = |r: Self| r.y.saturating_add(r.height);
        Self {
            x,
            y,
            width: right(self).max(right(other)).saturating_sub(x),
            height: bottom(self).max(bottom(other)).saturating_sub(y),
        }
    }
}

impl<E: Extension> Client<E> {
    /// Asks for changes in `rect` only, with the next request. Several calls before it are joined.
    /// Without a call, the next request is for the whole screen.
    pub fn interest(&mut self, rect: Rect) -> Result<(), InputError> {
        self.ready()?;
        let bounds = self.screen.bounds;
        let asked = rect.clipped(bounds).unwrap_or(bounds);
        let wanted = &mut self.requests.wanted;
        *wanted = Some(wanted.map_or(asked, |old| old.union(asked)));
        Ok(())
    }

    /// Asks for the whole screen, changed or not.
    pub fn refresh(&mut self) -> Result<(), InputError> {
        self.ready()?;
        self.requests.full = true;
        self.requests.wanted = None;
        Ok(())
    }

    pub(super) fn settle(&mut self, resized: bool) {
        let requests = &mut self.requests;
        requests.since_update = 0;
        requests.full |= resized;
    }

    pub(super) fn request(&mut self) -> Option<Action> {
        let requests = &mut self.requests;
        let may_send = match requests.since_update {
            0 => true,
            1 => requests.full,
            _ => false,
        };
        if !may_send {
            return None;
        }
        let full = std::mem::take(&mut requests.full);
        let rect = requests.wanted.take().filter(|_| !full);
        let r = rect.unwrap_or(self.screen.bounds);
        let mut wire = vec![3, u8::from(!full)];
        for n in [r.x, r.y, r.width, r.height] {
            wire.extend(n.to_be_bytes());
        }
        requests.sent();
        Some(Action::Send(Packet(Zeroizing::new(wire))))
    }
}
