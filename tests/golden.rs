mod common;

use base64::{Engine, engine::general_purpose::STANDARD};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use vnc_core::*;

fn hash(c: &Client) -> String {
    c.frame()
        .map(|f| STANDARD.encode(Sha256::digest(f.pixels)))
        .unwrap_or_default()
}

fn last(stats: &Stats) -> String {
    let draw = |name: &str, r: Rect, black| {
        let suffix = if black { " black" } else { "" };
        format!("{name} {}x{}@{},{}{suffix}", r.width, r.height, r.x, r.y)
    };
    match stats.last {
        Some(Last::Raw { rect, black }) => draw("raw", rect, black),
        Some(Last::Zrle { rect, black }) => draw("zrle", rect, black),
        None => String::new(),
        other => panic!("unmapped last rect {other:?}"),
    }
}

#[derive(Default)]
struct Trace {
    sends: Vec<Vec<u8>>,
    events: Vec<String>,
    updates: Vec<Update>,
    pictures: Vec<Vec<u8>>,
    ready: bool,
}

fn replay<'a>(chunks: impl IntoIterator<Item = &'a [u8]>, hashes: bool) -> (Client, Trace) {
    let mut c = Client::new(Config::new(Profile::Desktop, Channel::Unverified)).unwrap();
    let mut trace = Trace::default();
    for mut bytes in chunks {
        let mut budget = 50000;
        loop {
            budget -= 1;
            assert!(budget > 0);
            let step = c.advance(bytes);
            bytes = &bytes[step.consumed..];
            match step.action {
                Action::NeedInput => {
                    assert!(bytes.is_empty());
                    break;
                }
                Action::Yield => (),
                Action::Send(packet) => trace.sends.push(packet.as_ref().to_vec()),
                Action::Closed(_) => return (c, trace),
                Action::Event(Event::Ready) => trace.ready = true,
                Action::Event(Event::Update(u)) => {
                    if hashes {
                        let drawn = u
                            .drawn
                            .iter()
                            .map(|r| format!("{},{},{},{}", r.x, r.y, r.width, r.height))
                            .collect::<Vec<_>>()
                            .join(";");
                        trace.events.push(format!("{drawn}:{}", hash(&c)));
                    }
                    let mut picture = vec![];
                    for rect in &u.drawn {
                        for row in c.frame().unwrap().rows(*rect) {
                            picture.extend_from_slice(row);
                        }
                    }
                    trace.pictures.push(picture);
                    trace.updates.push(u);
                }
                Action::Event(Event::CutText(t)) => trace.events.push(format!("cut:{t}")),
                Action::Event(Event::Bell) => trace.events.push("bell".into()),
                Action::Event(Event::ColourMap) => trace.events.push("map".into()),
                Action::Event(_) => panic!(),
            }
        }
    }
    (c, trace)
}

#[test]
fn recordings_match_the_other_decoder() {
    let expected: Value = serde_json::from_str(include_str!("fixtures/golden.json")).unwrap();
    let cases = common::cases();
    assert_eq!(cases.len(), expected.as_object().unwrap().len());
    for (name, wire) in cases {
        let (c, trace) = replay([wire.as_slice()], true);
        assert!(trace.ready);
        let sends: Vec<_> = trace.sends.iter().map(|b| STANDARD.encode(b)).collect();
        let error = match c.failure() {
            Some(Failure::Message(kind)) => format!("message type {kind}"),
            None => String::new(),
            other => panic!("{name} {other:?}"),
        };
        let mut cursor = vec![];
        if let Some(p) = c.cursor() {
            cursor.extend([p.hotspot_x, p.hotspot_y, p.width, p.height].map(u32::from));
            cursor.extend(
                p.pixels
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .copied()
                    .map(u32::from_le_bytes),
            );
        }
        let s = c.stats();
        let actual = json!({
            "sends": sends, "events": trace.events, "error": error, "cursor": cursor,
            "pixels": hash(&c), "last": last(s),
            "stats": [s.updates,s.raw,s.copy,s.zrle,s.cursor,s.resizes,s.black,s.black_area,s.dark,s.skipped_echoes]
        });
        assert_eq!(actual, expected[name], "{name}");
    }
}

fn same((c, t): &(Client, Trace), (baseline, expected): &(Client, Trace)) {
    assert!(t.ready);
    assert_eq!(c.failure(), None);
    assert_eq!(c.stats(), baseline.stats());
    assert_eq!(t.sends, expected.sends);
    assert_eq!(t.events, expected.events);
    assert_eq!(t.updates, expected.updates);
    assert!(t.pictures == expected.pictures);
    assert!(c.frame().unwrap().pixels == baseline.frame().unwrap().pixels);
}

#[test]
fn every_split_gives_the_same() {
    for (name, wire) in common::cases() {
        if name == "unknown" {
            continue;
        }
        let baseline = replay([wire.as_slice()], false);
        same(&replay(wire.chunks(1), false), &baseline);
        let start = if name == "made-zrle" {
            common::hello(1, 1).len()
        } else {
            wire.len() - common::fixture(name).len()
        };
        for i in start..=wire.len() {
            same(&replay([&wire[..i], &wire[i..]], false), &baseline);
        }
        if name == "handshake" {
            assert_eq!(baseline.1.sends.concat(), common::fixture("replies"));
        }
    }
}
