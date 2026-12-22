use super::*;
use flate2::{Decompress, FlushDecompress, Status};
use tile::Pixel;

pub(super) enum Progress {
    Input,
    More,
    Done { dark: bool, black: bool, skip: bool },
}

#[derive(Default)]
pub(super) struct Zrle {
    stream: Option<Decompress>,
    ended: bool,
    buffer: Vec<u8>,
    start: usize,
    end: usize,
    compressed: usize,
    allowance: usize,
    drained: bool,
    x: u16,
    y: u16,
    black: usize,
    previous: Option<(Rect, bool)>,
    candidate: bool,
    scratch: Vec<u8>,
    committed: u16,
}

impl Zrle {
    pub fn release_scratch(&mut self) {
        self.scratch = Vec::new();
    }

    pub fn begin(&mut self, rect: Rect, length: usize, hold: bool) -> Result<(), Failure> {
        if self.ended || length == 0 {
            return Err(Failure::Deflate);
        }
        if self.buffer.is_empty() {
            self.buffer
                .try_reserve_exact(65536)
                .map_err(|_| Failure::Allocation)?;
            self.buffer.resize(65536, 0);
            self.stream = Some(Decompress::new(true));
        }
        self.start = 0;
        self.end = 0;
        self.compressed = length;
        let tiles = usize::from(rect.width.div_ceil(64))
            .saturating_mul(usize::from(rect.height.div_ceil(64)));
        // The most a tile can take: 382 bytes for its type and 127 colours, and 4 bytes a pixel for
        // runs of one.
        self.allowance = rect
            .area()
            .saturating_mul(4)
            .saturating_add(tiles.saturating_mul(382));
        self.drained = false;
        self.x = 0;
        self.y = 0;
        self.black = 0;
        self.candidate = hold && rect.area() >= 1_000_000 && self.previous == Some((rect, false));
        self.committed = 0;
        if self.candidate {
            self.scratch.clear();
            self.scratch
                .try_reserve_exact(rect.area().saturating_mul(4))
                .map_err(|_| Failure::Allocation)?;
        }
        Ok(())
    }

    fn inflate(&mut self, input: &mut &[u8]) -> Result<Progress, Failure> {
        if self.compressed != 0 && input.is_empty() {
            return Ok(Progress::Input);
        }
        if self.start != 0 {
            self.buffer.copy_within(self.start..self.end, 0);
            self.end = self.end.saturating_sub(self.start);
            self.start = 0;
        }
        let n = self.compressed.min(input.len()).min(262144);
        let data = input.get(..n).ok_or(Failure::Deflate)?;
        let stream = self.stream.as_mut().ok_or(Failure::Deflate)?;
        let before = (stream.total_in(), stream.total_out());
        let dest = self.buffer.get_mut(self.end..).ok_or(Failure::Deflate)?;
        let status = stream
            .decompress(data, dest, FlushDecompress::None)
            .map_err(|_| Failure::Deflate)?;
        let used = stream.total_in().saturating_sub(before.0) as usize;
        let made = stream.total_out().saturating_sub(before.1) as usize;
        *input = input.get(used..).ok_or(Failure::Deflate)?;
        self.compressed = self.compressed.checked_sub(used).ok_or(Failure::Deflate)?;
        self.allowance = self.allowance.checked_sub(made).ok_or(Failure::Inflated)?;
        self.end = self.end.saturating_add(made);
        if status == Status::StreamEnd {
            if self.compressed != 0 {
                return Err(Failure::Deflate);
            }
            self.ended = true;
            self.drained = true;
        } else if used == 0 && made == 0 {
            if self.compressed != 0 {
                return Err(Failure::Deflate);
            }
            self.drained = true;
        }
        Ok(Progress::More)
    }

    fn tile(&mut self, rect: Rect, screen: &mut frame::Screen) -> Result<(), Failure> {
        let w = rect.width.saturating_sub(self.x).min(64);
        let h = rect.height.saturating_sub(self.y).min(64);
        let width = usize::from(w);
        let length = width.saturating_mul(usize::from(h));
        let mut pixels: [Pixel; 4096] = [[0; 4]; 4096];
        let pixels = pixels.get_mut(..length).ok_or(Failure::Tile)?;
        let mut data = self.buffer.get(self.start..self.end).ok_or(Failure::Tile)?;
        tile::decode(&mut data, pixels, width)?;
        self.start = self.end.saturating_sub(data.len());
        let count = pixels.iter().filter(|p| **p == [0, 0, 0, 255]).count();
        self.black = self.black.saturating_add(count);
        let local = Rect {
            x: self.x,
            y: self.y,
            width: w,
            height: h,
        };
        let (dest, target, stride) = if self.candidate {
            (&mut self.scratch, local, rect.row_bytes())
        } else {
            let absolute = Rect {
                x: rect.x.saturating_add(self.x),
                y: rect.y.saturating_add(self.y),
                ..local
            };
            (&mut screen.pixels, absolute, screen.bounds.row_bytes())
        };
        for (dy, source) in (0..h).zip(pixels.chunks_exact(width)) {
            dest.get_mut(target.row(stride, dy))
                .ok_or(Failure::Geometry)?
                .copy_from_slice(source.as_flattened());
        }
        self.x = self.x.saturating_add(w);
        if self.x == rect.width {
            self.x = 0;
            self.y = self.y.saturating_add(h);
        }
        Ok(())
    }

    pub fn advance(
        &mut self,
        input: &mut &[u8],
        rect: Rect,
        screen: &mut frame::Screen,
    ) -> Result<Progress, Failure> {
        let bytes = rect.area().saturating_mul(4);
        if self.candidate && self.scratch.len() < bytes {
            let end = bytes.min(self.scratch.len().saturating_add(262144));
            self.scratch.resize(end, 0);
            return Ok(Progress::More);
        }
        if !self.drained && self.end.saturating_sub(self.start) < 16766 {
            return self.inflate(input);
        }
        if self.y < rect.height {
            self.tile(rect, screen)?;
            return Ok(Progress::More);
        }
        if self.start != self.end || !self.drained {
            return Err(Failure::Tile);
        }
        let dark = self.black.saturating_mul(20) >= rect.area().saturating_mul(19);
        let skip = self.candidate && dark;
        if self.candidate && !skip && self.committed < rect.height {
            let start = usize::from(self.committed).saturating_mul(rect.row_bytes());
            let row = rect.row(screen.bounds.row_bytes(), self.committed);
            let src = start..start.saturating_add(rect.row_bytes());
            screen
                .pixels
                .get_mut(row)
                .ok_or(Failure::Geometry)?
                .copy_from_slice(self.scratch.get(src).ok_or(Failure::Geometry)?);
            self.committed = self.committed.saturating_add(1);
            return Ok(Progress::More);
        }
        self.previous = Some((rect, dark));
        Ok(Progress::Done {
            dark,
            black: self.black == rect.area(),
            skip,
        })
    }
}
