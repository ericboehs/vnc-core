use super::*;

/// One monitor of the remote computer. RFB 3.8 has a single screen for all of them, so showing one
/// monitor means cropping.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Display {
    /// A number that tells the monitors apart.
    pub id: u32,
    /// Left edge; may be negative.
    pub x: i32,
    /// Top edge; may be negative.
    pub y: i32,
    /// Width.
    pub width: i32,
    /// Height.
    pub height: i32,
}

fn edges(d: Display) -> [i64; 4] {
    let x = i64::from(d.x);
    let y = i64::from(d.y);
    [
        x,
        y,
        x.saturating_add(i64::from(d.width)),
        y.saturating_add(i64::from(d.height)),
    ]
}

fn clip([x, y, right, bottom]: [i64; 4], bounds: Rect) -> Option<Rect> {
    let horizontal = |v: i64| v.clamp(0, i64::from(bounds.width)) as u16;
    let vertical = |v: i64| v.clamp(0, i64::from(bounds.height)) as u16;
    let x = horizontal(x);
    let y = vertical(y);
    Rect {
        x,
        y,
        width: horizontal(right).saturating_sub(x),
        height: vertical(bottom).saturating_sub(y),
    }
    .clipped(bounds)
}

impl Display {
    /// Where this monitor is on a screen of size `bounds`.
    ///
    /// `layout` holds monitors whose place on the screen is known, in its pixels; it may be empty.
    /// The one with the same id counts, or else the only one with the same size. Without a match,
    /// `displays`, all monitors in any one unit, are scaled so that together they fill the screen.
    pub fn crop(self, displays: &[Self], layout: &[Self], bounds: Rect) -> Option<Rect> {
        let exact = layout.iter().find(|d| d.id == self.id).or_else(|| {
            let mut matches = layout
                .iter()
                .filter(|d| d.width == self.width && d.height == self.height);
            let first = matches.next()?;
            matches.next().is_none().then_some(first)
        });
        if let Some(rect) = exact.and_then(|d| clip(edges(*d), bounds)) {
            return Some(rect);
        }
        let [left, top, right, bottom] = displays
            .iter()
            .copied()
            .filter(|d| d.width > 0 && d.height > 0)
            .map(edges)
            .reduce(|[a, b, c, d], [x, y, r, s]| [a.min(x), b.min(y), c.max(r), d.max(s)])?;
        let sx = f64::from(bounds.width) / right.checked_sub(left)? as f64;
        let sy = f64::from(bounds.height) / bottom.checked_sub(top)? as f64;
        let h = |x: i64| (x.saturating_sub(left) as f64 * sx).round() as i64;
        let v = |y: i64| (y.saturating_sub(top) as f64 * sy).round() as i64;
        let [x, y, r, b] = edges(self);
        clip([h(x), v(y), h(r), v(b)], bounds)
    }
}

impl<'a> Frame<'a> {
    /// The rows of `rect`, clipped to the screen, from top to bottom.
    pub fn rows(&self, rect: Rect) -> impl Iterator<Item = &'a [u8]> + '_ {
        let area = rect.clipped(self.bounds).unwrap_or_default();
        (0..area.height).filter_map(move |y| self.pixels.get(area.row(self.stride, y)))
    }
}
