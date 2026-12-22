use super::*;

pub(super) type Pixel = [u8; 4];

fn byte(input: &mut &[u8]) -> Result<u8, Failure> {
    input.split_off_first().copied().ok_or(Failure::Tile)
}

fn colour(input: &mut &[u8]) -> Result<Pixel, Failure> {
    let (rgb, tail) = input.split_first_chunk::<3>().ok_or(Failure::Tile)?;
    *input = tail;
    let [b, g, r] = *rgb;
    Ok([b, g, r, 255])
}

fn packed(
    input: &mut &[u8],
    pixels: &mut [Pixel],
    width: usize,
    palette: &[Pixel],
) -> Result<(), Failure> {
    let bits = match palette.len() {
        2 => 1,
        3..=4 => 2,
        5..=16 => 4,
        _ => return Err(Failure::Tile),
    };
    if width == 0 {
        return Err(Failure::Tile);
    }
    for row in pixels.chunks_exact_mut(width) {
        let mut remaining = 0_u32;
        let mut data = 0_u8;
        for pixel in row {
            if remaining == 0 {
                data = byte(input)?;
                remaining = 8;
            }
            let index = data >> 8_u32.saturating_sub(bits);
            *pixel = *palette.get(usize::from(index)).ok_or(Failure::Tile)?;
            data <<= bits;
            remaining = remaining.saturating_sub(bits);
        }
    }
    Ok(())
}

fn runs(input: &mut &[u8], mut dest: &mut [Pixel], palette: &[Pixel]) -> Result<(), Failure> {
    while !dest.is_empty() {
        let (pixel, long) = if palette.is_empty() {
            (colour(input)?, true)
        } else {
            let tag = byte(input)?;
            let index = usize::from(tag & 127);
            (*palette.get(index).ok_or(Failure::Tile)?, tag >= 128)
        };
        let mut count = 1_usize;
        if long {
            loop {
                let more = byte(input)?;
                count = count.saturating_add(usize::from(more));
                if count > dest.len() {
                    return Err(Failure::Tile);
                }
                if more < 255 {
                    break;
                }
            }
        }
        let (run, tail) = dest.split_at_mut_checked(count).ok_or(Failure::Tile)?;
        run.fill(pixel);
        dest = tail;
    }
    Ok(())
}

pub(super) fn decode(input: &mut &[u8], pixels: &mut [Pixel], width: usize) -> Result<(), Failure> {
    let mode = byte(input)?;
    let mut table = [[0; 4]; 127];
    let size = match mode {
        0..=16 | 128 | 130..=255 => usize::from(mode & 127),
        _ => return Err(Failure::Tile),
    };
    let palette = table.get_mut(..size).ok_or(Failure::Tile)?;
    for entry in palette.iter_mut() {
        *entry = colour(input)?;
    }
    match mode {
        0 => {
            let raw = input
                .split_off(..pixels.len().saturating_mul(3))
                .ok_or(Failure::Tile)?;
            for (pixel, &[b, g, r]) in pixels.iter_mut().zip(raw.as_chunks::<3>().0) {
                *pixel = [b, g, r, 255];
            }
        }
        1 => pixels.fill(*palette.first().ok_or(Failure::Tile)?),
        2..=16 => packed(input, pixels, width, palette)?,
        _ => runs(input, pixels, palette)?,
    }
    Ok(())
}
