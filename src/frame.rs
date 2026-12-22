use super::*;
use std::ops::Range;

/// A rectangle in pixels of the screen.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Rect {
    /// Left edge.
    pub x: u16,
    /// Top edge.
    pub y: u16,
    /// Width.
    pub width: u16,
    /// Height.
    pub height: u16,
}

impl Rect {
    pub(super) fn area(self) -> usize {
        usize::from(self.width).saturating_mul(usize::from(self.height))
    }

    pub(super) fn row_bytes(self) -> usize {
        usize::from(self.width).saturating_mul(4)
    }

    pub(super) fn inside(self, bounds: Rect) -> Result<(), Failure> {
        if self.area() == 0
            || self
                .x
                .checked_add(self.width)
                .is_none_or(|x| x > bounds.width)
            || self
                .y
                .checked_add(self.height)
                .is_none_or(|y| y > bounds.height)
        {
            return Err(Failure::Geometry);
        }
        Ok(())
    }

    pub(super) fn row(self, stride: usize, dy: u16) -> Range<usize> {
        let start = usize::from(self.y.saturating_add(dy))
            .saturating_mul(stride)
            .saturating_add(usize::from(self.x).saturating_mul(4));
        start..start.saturating_add(self.row_bytes())
    }
}

/// The screen as it is now.
pub struct Frame<'a> {
    /// Four bytes a pixel: blue, green, red and 255, row after row.
    pub pixels: &'a [u8],
    /// The whole screen.
    pub bounds: Rect,
    /// Bytes from one row to the next.
    pub stride: usize,
    /// Grows with every rectangle drawn.
    pub revision: u64,
    /// What changed since [`Client::ack_damage`]. Many rectangles are joined into one.
    pub damage: &'a [Rect],
}

impl Frame<'_> {
    /// One pixel: blue, green, red, 255. `None` outside the screen.
    pub fn pixel(&self, x: u16, y: u16) -> Option<[u8; 4]> {
        let point = Rect {
            x,
            y,
            width: 1,
            height: 1,
        };
        point.inside(self.bounds).ok()?;
        self.pixels.get(point.row(self.stride, 0))?.try_into().ok()
    }
}

#[derive(Default)]
pub(super) struct Screen {
    pub bounds: Rect,
    pub drawing: bool,
    pub pixels: Vec<u8>,
    revision: u64,
    damage: Vec<Rect>,
}

impl<E: Extension> Client<E> {
    /// The screen. `None` before the first one, inside a rectangle that is half drawn, and after
    /// the connection ended.
    pub fn frame(&self) -> Option<Frame<'_>> {
        let s = &self.screen;
        if s.drawing || s.pixels.is_empty() || self.failure.is_some() {
            return None;
        }
        Some(Frame {
            pixels: &s.pixels,
            bounds: s.bounds,
            stride: s.bounds.row_bytes(),
            revision: s.revision,
            damage: &s.damage,
        })
    }

    /// Forgets [`Frame::damage`], because the caller has drawn it.
    pub fn ack_damage(&mut self) {
        self.screen.damage.clear();
    }
}

impl Screen {
    pub fn resize(&mut self, width: u16, height: u16) -> Result<(), Failure> {
        let bounds = Rect {
            width,
            height,
            ..Rect::default()
        };
        if self.bounds == bounds {
            return Ok(());
        }
        self.bounds = bounds;
        self.pixels = Vec::new();
        self.pixels
            .try_reserve_exact(bounds.area().saturating_mul(4))
            .map_err(|_| Failure::Allocation)?;
        self.damage.clear();
        self.drawing = true;
        Ok(())
    }

    pub fn initialize(&mut self) -> Result<bool, Failure> {
        if !self.drawing {
            return Ok(true);
        }
        let total = self.bounds.area().saturating_mul(4);
        let start = self.pixels.len();
        self.pixels
            .resize(total.min(start.saturating_add(262144)), 0);
        for [_, _, _, a] in self
            .pixels
            .get_mut(start..)
            .ok_or(Failure::Geometry)?
            .as_chunks_mut::<4>()
            .0
        {
            *a = 255;
        }
        if self.pixels.len() < total {
            return Ok(false);
        }
        self.finish(self.bounds)?;
        Ok(true)
    }

    pub fn finish(&mut self, rect: Rect) -> Result<(), Failure> {
        self.drawing = false;
        self.revision = self.revision.saturating_add(1);
        if self.damage.first() == Some(&self.bounds) {
            return Ok(());
        }
        self.damage
            .try_reserve(1)
            .map_err(|_| Failure::Allocation)?;
        if self.damage.len() >= 255 || rect == self.bounds {
            self.damage.clear();
            self.damage.push(self.bounds);
        } else {
            self.damage.push(rect);
        }
        Ok(())
    }

    pub fn copy_row(&mut self, from: Rect, to: Rect, row: u16) -> Result<(), Failure> {
        let dy = if from.y < to.y {
            to.height.saturating_sub(1).saturating_sub(row)
        } else {
            row
        };
        let stride = self.bounds.row_bytes();
        let source = from.row(stride, dy);
        let dest = to.row(stride, dy);
        if source.end > self.pixels.len() || dest.end > self.pixels.len() {
            return Err(Failure::Geometry);
        }
        self.pixels.copy_within(source, dest.start);
        Ok(())
    }

    pub fn raw_row(&mut self, input: &mut &[u8], raw: &mut Raw) -> Result<bool, Failure> {
        let range = raw.rect.row(self.bounds.row_bytes(), raw.row);
        let row = self.pixels.get_mut(range).ok_or(Failure::Geometry)?;
        let rest = row.get_mut(raw.offset..).ok_or(Failure::Geometry)?;
        let count = rest.len().min(input.len());
        let data = input.split_off(..count).ok_or(Failure::Protocol)?;
        rest.get_mut(..count)
            .ok_or(Failure::Geometry)?
            .copy_from_slice(data);
        raw.offset = raw.offset.saturating_add(count);
        if raw.offset < row.len() {
            return Ok(false);
        }
        let mut rgb = 0;
        for [b, g, r, a] in row.as_chunks_mut::<4>().0 {
            rgb |= *b | *g | *r;
            *a = 255;
        }
        raw.black &= rgb == 0;
        raw.offset = 0;
        raw.row = raw.row.saturating_add(1);
        Ok(true)
    }
}

#[derive(Clone, Copy)]
pub(super) struct Raw {
    pub rect: Rect,
    pub row: u16,
    pub offset: usize,
    pub black: bool,
}
