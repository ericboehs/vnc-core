use super::*;

/// The pointer's shape (RFC 6143, 7.8.1).
pub struct Cursor {
    /// The column of the shape that points.
    pub hotspot_x: u16,
    /// The row of the shape that points.
    pub hotspot_y: u16,
    /// Width in pixels.
    pub width: u16,
    /// Height in pixels.
    pub height: u16,
    /// Four bytes a pixel: blue, green, red, and 255 where the shape is or 0 where it isn't.
    pub pixels: Vec<u8>,
}

#[derive(Clone, Copy)]
pub(super) enum Pseudo {
    Resize,
    Cursor(Rect, usize),
}

#[derive(Default)]
pub(super) struct Extras {
    pub cursor: Option<Cursor>,
    pub bytes: usize,
}

fn cursor(rect: Rect, mut data: Vec<u8>) -> Result<Option<Cursor>, Failure> {
    if rect.area() == 0 {
        return Ok(None);
    }
    let size = rect.area().saturating_mul(4);
    let (pixels, mask) = data.split_at_mut_checked(size).ok_or(Failure::Cursor)?;
    let width = usize::from(rect.width);
    let rows = pixels.as_chunks_mut::<4>().0.chunks_exact_mut(width);
    for (row, bits) in rows.zip(mask.chunks_exact(width.div_ceil(8))) {
        for (chunk, byte) in row.chunks_mut(8).zip(bits) {
            let mut flags = *byte;
            for [_, _, _, alpha] in chunk {
                *alpha = if flags & 128 != 0 { 255 } else { 0 };
                flags <<= 1;
            }
        }
    }
    data.truncate(size);
    Ok(Some(Cursor {
        hotspot_x: rect.x,
        hotspot_y: rect.y,
        width: rect.width,
        height: rect.height,
        pixels: data,
    }))
}

impl<E: Extension> Client<E> {
    /// The pointer's shape. `None` before the server sent one, and when it hides the pointer.
    pub fn cursor(&self) -> Option<&Cursor> {
        self.extras.cursor.as_ref()
    }

    pub(super) fn charge(&mut self, size: usize) -> Result<(), Failure> {
        self.extras.bytes = self.extras.bytes.saturating_add(size);
        if self.extras.bytes > 4 << 20 {
            return Err(Failure::PseudoBudget);
        }
        Ok(())
    }

    pub(super) fn pseudo(&mut self, code: i32, rect: Rect) -> Result<Option<Pseudo>, Failure> {
        let Rect { width, height, .. } = rect;
        match code {
            -239 => {
                if width.max(height) > 256 {
                    return Err(Failure::Cursor);
                }
                let mask = usize::from(width.div_ceil(8)).saturating_mul(usize::from(height));
                let size = rect.area().saturating_mul(4).saturating_add(mask);
                self.charge(size)?;
                Ok(Some(Pseudo::Cursor(rect, size)))
            }
            -223 => {
                if self.decoder.update.resized {
                    return Err(Failure::RepeatedResize);
                }
                if !self.config.accepts(width, height) {
                    return Err(Failure::Size(width, height));
                }
                let server = self.server.as_mut().ok_or(Failure::Protocol)?;
                if (server.width, server.height) != (width, height) {
                    self.decoder.zrle.release_scratch();
                    self.screen.resize(width, height)?;
                    server.width = width;
                    server.height = height;
                }
                self.decoder.update.resized = true;
                let stats = &mut self.decoder.stats;
                stats.resizes = stats.resizes.saturating_add(1);
                stats.last = Some(Last::Size { width, height });
                Ok(Some(Pseudo::Resize))
            }
            _ => Ok(None),
        }
    }

    pub(super) fn read_pseudo(
        &mut self,
        state: Pseudo,
        input: &mut &[u8],
    ) -> Result<Action, Failure> {
        let length = match state {
            Pseudo::Resize => 0,
            Pseudo::Cursor(_, n) => n,
        };
        let target = length.min(self.field.len().saturating_add(262144));
        if !self.gather(input, target)? {
            return Ok(Action::NeedInput);
        }
        if target < length {
            return Ok(Action::Yield);
        }
        let field = std::mem::take(&mut self.field);
        match state {
            Pseudo::Resize => {
                if !self.screen.initialize()? {
                    return Ok(Action::Yield);
                }
            }
            Pseudo::Cursor(rect, _) => {
                self.extras.cursor = cursor(rect, field)?;
                self.decoder.stats.cursor = self.decoder.stats.cursor.saturating_add(1);
                self.decoder.update.cursor_changed = true;
            }
        }
        self.decoder.complete()?;
        Ok(Action::Yield)
    }
}
