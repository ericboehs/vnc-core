use flate2::{Compression, write::ZlibEncoder};
use std::io::Write;
use vnc_core::*;

fn drain(c: &mut Client, mut input: &[u8]) {
    for _ in 0..20000 {
        let step = c.advance(input);
        input = &input[step.consumed..];
        match step.action {
            Action::NeedInput => {
                assert!(input.is_empty());
                return;
            }
            Action::Closed(_) => return,
            _ => (),
        }
    }
    panic!("stalled")
}

fn start(w: u16, h: u16) -> Client {
    let mut c = Client::new(Config::new(Profile::Desktop, Channel::Unverified)).unwrap();
    let mut bytes = include_bytes!("fixtures/handshake.bin").to_vec();
    bytes[18..20].copy_from_slice(&w.to_be_bytes());
    bytes[20..22].copy_from_slice(&h.to_be_bytes());
    drain(&mut c, &bytes);
    c.ack_damage();
    c
}

fn wire(w: u16, h: u16, compressed: &[u8]) -> Vec<u8> {
    let mut bytes = vec![0, 0, 0, 1, 0, 0, 0, 0];
    bytes.extend(w.to_be_bytes());
    bytes.extend(h.to_be_bytes());
    bytes.extend(16_i32.to_be_bytes());
    bytes.extend((compressed.len() as u32).to_be_bytes());
    bytes.extend(compressed);
    bytes
}

fn compress(tiles: &[u8]) -> Vec<u8> {
    let mut z = ZlibEncoder::new(Vec::new(), Compression::fast());
    z.write_all(tiles).unwrap();
    z.finish().unwrap()
}

fn decode(w: u16, h: u16, data: &[u8]) -> Client {
    let mut c = start(w, h);
    drain(&mut c, &wire(w, h, &compress(data)));
    c
}

#[test]
fn shared_dictionary() {
    let mut raw = start(200, 120);
    let mut zrle = start(200, 120);
    drain(&mut raw, include_bytes!("fixtures/xterm-raw.bin"));
    for byte in include_bytes!("fixtures/xterm-zrle.bin") {
        drain(&mut zrle, &[*byte]);
    }
    assert_eq!(zrle.failure(), None);
    assert_eq!(zrle.stats().zrle, 5);
    assert_eq!(raw.stats().raw, 5);
    assert_eq!(raw.frame().unwrap().pixels, zrle.frame().unwrap().pixels);
}

#[test]
fn ragged_tiles() {
    let mut tiles = Vec::new();
    for n in 0..25 {
        let width = if n % 5 == 4 { 1 } else { 64 };
        let height = if n >= 20 { 1 } else { 64 };
        tiles.push(0);
        tiles.extend([1, 2, n].repeat(width * height));
    }
    let c = decode(257, 257, &tiles);
    assert_eq!(c.failure(), None);
    assert_eq!(c.frame().unwrap().pixel(256, 256), Some([1, 2, 24, 255]));
}

#[test]
fn packed_palette() {
    for (size, tag) in [(2, 0x80), (3, 0x40), (16, 0x10)] {
        let mut data = vec![size];
        for n in 0..size {
            data.extend([n, 0, 0]);
        }
        data.extend([tag, tag]);
        let c = decode(2, 2, &data);
        assert_eq!(c.failure(), None);
        let f = c.frame().unwrap();
        assert_eq!(f.pixel(0, 1), Some([1, 0, 0, 255]));
        assert_eq!(f.pixel(1, 0), Some([0, 0, 0, 255]));
    }
}

#[test]
fn plain_runs() {
    let c = decode(64, 4, &[128, 1, 2, 3, 255, 0]);
    assert_eq!(c.frame().unwrap().pixel(63, 3), Some([1, 2, 3, 255]));
    assert_eq!(
        decode(64, 4, &[128, 1, 2, 3, 255, 1]).failure(),
        Some(Failure::Tile)
    );
}

#[test]
fn palette_runs() {
    let c = decode(4, 1, &[130, 1, 2, 3, 4, 5, 6, 0, 129, 2]);
    let f = c.frame().unwrap();
    assert_eq!(f.pixel(0, 0), Some([1, 2, 3, 255]));
    assert_eq!(f.pixel(3, 0), Some([4, 5, 6, 255]));
    let bad = decode(1, 1, &[130, 1, 2, 3, 4, 5, 6, 2]);
    assert_eq!(bad.failure(), Some(Failure::Tile));
}

#[test]
fn reserved_codes() {
    for mode in [17, 127, 129] {
        assert_eq!(decode(1, 1, &[mode]).failure(), Some(Failure::Tile));
    }
}

#[test]
fn zrle_length() {
    let mut c = start(1, 1);
    let mut bytes = wire(1, 1, &[]);
    bytes[16..].copy_from_slice(&67_108_865_u32.to_be_bytes());
    drain(&mut c, &bytes);
    assert_eq!(c.failure(), Some(Failure::Compressed));
}

#[test]
fn inflate_bounds() {
    assert_eq!(decode(1, 1, &[0; 387]).failure(), Some(Failure::Inflated));
    assert_eq!(decode(1, 1, &[0; 3]).failure(), Some(Failure::Tile));
    assert_eq!(decode(1, 1, &[0; 5]).failure(), Some(Failure::Tile));
}

#[test]
fn trailing_bytes() {
    let mut bytes = compress(&[1, 0, 0, 0]);
    bytes.push(0);
    let mut c = start(1, 1);
    drain(&mut c, &wire(1, 1, &bytes));
    assert_eq!(c.failure(), Some(Failure::Deflate));
}

#[test]
fn dark_repeats_are_drawn() {
    let mut c = start(1024, 1024);
    let mut z = ZlibEncoder::new(Vec::new(), Compression::fast());
    for (index, value) in [7, 0, 0].into_iter().enumerate() {
        let start = z.get_ref().len();
        z.write_all(&[1, value, 0, 0].repeat(256)).unwrap();
        z.flush().unwrap();
        drain(&mut c, &wire(1024, 1024, &z.get_ref()[start..]));
        assert_eq!(c.failure(), None);
        let frame = c.frame().unwrap();
        let expected = if index == 0 { 7 } else { 0 };
        assert_eq!(frame.pixel(0, 0), Some([expected, 0, 0, 255]));
        assert_eq!(frame.damage, [frame.bounds]);
        c.ack_damage();
    }
    assert_eq!(c.stats().skipped_echoes, 0);
    assert_eq!(c.stats().black, 2);
    assert_eq!(c.stats().dark, 2);
}
