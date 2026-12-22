mod common;

use flate2::{Compression, write::ZlibEncoder};
use std::io::Write;
use vnc_core::*;

macro_rules! lacks {
    ($($bad:path: $($secret:ty),+;)+) => {$($(
        const _: fn() = || {
            struct Implemented;
            trait Ambiguous<A> {
                fn check() {}
            }
            impl<T: ?Sized> Ambiguous<()> for T {}
            impl<T: ?Sized + $bad> Ambiguous<Implemented> for T {}
            let _ = <$secret as Ambiguous<_>>::check;
        };
    )+)+};
}

lacks! {
    std::fmt::Debug: Packet, Profile, Next, Config, Client;
    std::fmt::Display: Packet, Profile, Next, Config, Client;
    Clone: Packet, Profile, Next, Config, Client;
}

const HELLO: &[u8] = include_bytes!("fixtures/handshake.bin");

type Outcome = (Option<Failure>, Vec<u8>, Vec<u8>, String);

fn run(input: &[u8], chunk: usize) -> Outcome {
    let mut config = Config::new(Profile::Desktop, Channel::Unverified);
    config.size = SizePolicy::Large;
    config.available_bytes = Some((128 << 20) + 65536);
    let mut c = Client::new(config).unwrap();
    let mut sends = vec![];
    let mut budget = input.len() * 8 + 1024;
    'feed: for mut bytes in input.chunks(chunk) {
        loop {
            budget = budget.checked_sub(1).expect("no progress");
            let step = c.advance(bytes);
            assert!(step.consumed <= 262144);
            bytes = &bytes[step.consumed..];
            match step.action {
                Action::NeedInput => {
                    assert!(bytes.is_empty());
                    break;
                }
                Action::Closed(reason) => {
                    assert_eq!(c.close(), reason);
                    assert!(c.frame().is_none());
                    assert_eq!(c.advance(HELLO).consumed, 0);
                    assert!(matches!(c.advance(HELLO).action, Action::Closed(e) if e == reason));
                    break 'feed;
                }
                Action::Send(p) => sends.extend(p.as_ref()),
                _ => (),
            }
        }
    }
    let pixels = c.frame().map(|f| f.pixels.to_vec()).unwrap_or_default();
    assert!(pixels.len() <= 16384);
    (c.failure(), sends, pixels, format!("{:?}", c.stats()))
}

fn messages() -> Vec<u8> {
    let mut wire = vec![0, 0, 0, 1];
    common::rect(&mut wire, [0, 0, 1, 1], 0);
    wire.extend([1, 2, 3, 4]);
    wire.extend([3, 0, 0, 0, 0, 0, 0, 1, 255, 2]);
    wire.extend([0, 0, 0, 2]);
    common::rect(&mut wire, [1, 0, 2, 2], -239);
    wire.extend([7; 16]);
    wire.extend([128, 64]);
    let mut z = ZlibEncoder::new(vec![], Compression::fast());
    z.write_all(&[130, 1, 2, 3, 4, 5, 6, 0, 129, 14]).unwrap();
    z.flush().unwrap();
    let data = z.get_ref();
    common::rect(&mut wire, [0, 0, 4, 4], 16);
    wire.extend((data.len() as u32).to_be_bytes());
    wire.extend(data);
    wire
}

#[test]
fn mutation_base() {
    let desktop = [HELLO, &messages()].concat();
    let (failure, _, pixels, stats) = run(&desktop, desktop.len());
    assert_eq!(failure, None);
    assert_eq!(pixels.len(), 8192);
    assert!(stats.contains("raw: 1, copy: 0, zrle: 1, cursor: 1"));
}

#[test]
fn seeded_mutations() {
    let mut seed = 1_u32;
    let mut next = || {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        (seed >> 8) as usize
    };
    let mut base = HELLO.to_vec();
    base.extend(messages());
    for _ in 0..1024 {
        let mut wire = base.clone();
        let at = next() % base.len();
        wire[at] ^= next() as u8;
        if next() & 2 == 0 {
            wire.truncate(next() % base.len());
        }
        assert_eq!(run(&wire, 1 + next() % 17), run(&wire, base.len()));
    }
}

#[test]
fn tiny_flood() {
    let mut wire = HELLO.to_vec();
    wire.extend([0, 0, 255, 255]);
    wire.extend([0, 0, 0, 0, 0, 1, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0].repeat(8193));
    assert_eq!(run(&wire, wire.len()).0, Some(Failure::Work));
}

#[test]
fn pseudo_flood() {
    let mut wire = HELLO.to_vec();
    wire.extend([0, 0, 0, 16]);
    for _ in 0..16 {
        wire.extend([0, 0, 0, 0, 1, 0, 1, 0, 255, 255, 255, 17]);
        wire.resize(wire.len() + 270336, 0);
    }
    assert_eq!(run(&wire, wire.len()).0, Some(Failure::PseudoBudget));
}

#[test]
fn resize_storm() {
    let mut wire = HELLO.to_vec();
    wire.extend([0, 0, 0, 2]);
    wire.extend([0, 0, 0, 0, 0, 1, 0, 1, 255, 255, 255, 33].repeat(2));
    assert_eq!(run(&wire, 1).0, Some(Failure::RepeatedResize));
}

#[test]
fn redacted_diagnostics() {
    let mut c = Client::new(Config::new(Profile::Desktop, Channel::Unverified)).unwrap();
    c.advance(&HELLO[..12]);
    c.advance(b"\0\0\0\0\x06hidden");
    assert_eq!(c.refusal(), Some("hidden"));
    assert_eq!(format!("{:?}", c.failure()), "Some(Refused)");
}
