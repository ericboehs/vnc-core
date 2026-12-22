#![allow(dead_code)]

use flate2::{Compression, write::ZlibEncoder};
use std::{fs, io::Write};

pub fn fixture(name: &str) -> Vec<u8> {
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures");
    fs::read(format!("{dir}/{name}.bin")).unwrap()
}

pub fn hello(width: u16, height: u16) -> Vec<u8> {
    let mut bytes = fixture("handshake");
    bytes[18..20].copy_from_slice(&width.to_be_bytes());
    bytes[20..22].copy_from_slice(&height.to_be_bytes());
    bytes
}

pub fn rect(wire: &mut Vec<u8>, xywh: [u16; 4], encoding: i32) {
    wire.extend(xywh.into_iter().flat_map(u16::to_be_bytes));
    wire.extend(encoding.to_be_bytes());
}

fn made_zrle() -> Vec<u8> {
    let mut tiles = vec![1, 9, 8, 7];
    for (size, bits) in [(2_u8, 1), (3, 2), (4, 2), (5, 4), (16, 4)] {
        tiles.push(size);
        tiles.extend((0..size).flat_map(|n| [n, size, 255 - n]));
        for _ in 0..10 {
            for column in (0..64_u8).step_by(8 / bits) {
                let pack = |byte: u8, n| (byte << bits) | ((column + n) % size);
                tiles.push((0..8 / bits as u8).fold(0, pack));
            }
        }
    }
    tiles.extend([128, 1, 2, 3, 255, 44, 4, 5, 6, 0, 7, 8, 9, 255, 83]);
    tiles.extend([133, 1, 0, 0, 0, 2, 0, 0, 0, 3, 4, 4, 0, 5, 0, 5]);
    tiles.extend([0, 129, 255, 44, 2, 3, 132, 255, 81]);
    tiles.push(0);
    tiles.extend((0..4 * 10 * 3).map(|n| n * 2 + 1));
    let mut z = ZlibEncoder::new(vec![], Compression::fast());
    z.write_all(&tiles).unwrap();
    z.flush().unwrap();
    let data = z.get_ref();
    let mut wire = hello(516, 10);
    wire.extend([0, 0, 0, 1]);
    rect(&mut wire, [0, 0, 516, 10], 16);
    wire.extend((data.len() as u32).to_be_bytes());
    wire.extend(data);
    wire.push(2);
    wire.extend([1, 0, 0, 7, 0, 2, 255, 255, 0, 0, 1, 2, 3, 4, 5, 6, 7, 8]);
    wire
}

pub fn cases() -> Vec<(&'static str, Vec<u8>)> {
    let mut cases = vec![("handshake", fixture("handshake"))];
    for name in [
        "blank-raw",
        "made-raw",
        "made-copyrect",
        "made-cut-text",
        "xterm-raw",
        "xterm-zrle",
    ] {
        let mut wire = if name.starts_with("xterm-") {
            hello(200, 120)
        } else {
            fixture("handshake")
        };
        if name == "made-copyrect" {
            wire.extend(fixture("made-raw"));
        }
        wire.extend(fixture(name));
        cases.push((name, wire));
    }
    cases.push(("made-zrle", made_zrle()));
    let mut bad = fixture("handshake");
    bad.push(255);
    cases.push(("unknown", bad));
    cases
}
