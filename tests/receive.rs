mod common;

use std::collections::VecDeque;
use vnc_core::*;

const EXTRA: i32 = 5003;
const BOTH: i32 = 5004;

#[derive(Default)]
struct Extra {
    steps: VecDeque<Next>,
    seen: Vec<i32>,
    overlap: bool,
}

impl Extension for Extra {
    fn receive_only_encodings(&self) -> &[i32] {
        &[EXTRA, BOTH, 0, 1, 16, -239, -223]
    }

    fn encodings(&self) -> &[i32] {
        if self.overlap { &[BOTH] } else { &[] }
    }

    fn has_u16_length_prefix(&self, code: i32) -> bool {
        code == EXTRA
    }

    fn step(&mut self, part: Part, _: &[u8]) -> Result<Next, u16> {
        let Part::Encoding(code) = part else { panic!() };
        self.seen.push(code);
        Ok(self.steps.pop_front().unwrap_or(Next::Done(None)))
    }

    fn close(&mut self) {}
}

fn run(extra: Extra, wire: &[u8]) -> (Client<Extra>, Vec<u8>) {
    let mut c = Client::with_extension(
        Config::new(Profile::Desktop, Channel::VerifiedEncrypted),
        extra,
    )
    .unwrap();
    let mut sent = vec![];
    for mut chunk in common::fixture("handshake")
        .chunks(1)
        .chain(wire.chunks(if wire.len() > 100 { 17 } else { 1 }))
    {
        loop {
            let step = c.advance(chunk);
            chunk = &chunk[step.consumed..];
            match step.action {
                Action::NeedInput => break,
                Action::Send(packet) => sent.extend(packet.as_ref()),
                Action::Closed(_) => return (c, sent),
                _ => (),
            }
        }
    }
    (c, sent)
}

#[test]
fn receive_only_not_advertised() {
    let mut wire = vec![0, 0, 0, 1];
    common::rect(&mut wire, [0; 4], EXTRA);
    wire.extend([0, 2, 4, 5]);
    let extra = Extra {
        steps: [Next::Read(2), Next::Read(2)].into(),
        ..Extra::default()
    };
    let (c, sent) = run(extra, &wire);
    assert_eq!(
        sent[..common::fixture("replies").len()],
        common::fixture("replies")
    );
    assert_eq!(c.extension().seen, [EXTRA; 3]);
    assert!(c.at_message_boundary());
}

#[test]
fn encoding_defaults_and_precedence() {
    assert!(NoExtension.receive_only_encodings().is_empty());
    assert!(!NoExtension.has_u16_length_prefix(EXTRA));
    let mut wire = vec![0, 0, 0, 5];
    for code in [BOTH, 0, 1, -239, -223] {
        common::rect(&mut wire, [0, 0, 1, 1], code);
        if matches!(code, 0 | 1) {
            wire.extend([0; 4]);
        }
        if code == -239 {
            wire.extend([0; 5]);
        }
    }
    let (c, _) = run(
        Extra {
            overlap: true,
            ..Extra::default()
        },
        &wire,
    );
    assert!(c.at_message_boundary());
    assert_eq!(c.extension().seen, [BOTH]);
    for code in [16, 5999] {
        let mut wire = vec![0, 0, 0, 1];
        common::rect(&mut wire, [0, 0, 1, 1], code);
        wire.extend(u32::MAX.to_be_bytes());
        let (c, _) = run(Extra::default(), &wire);
        assert!(c.extension().seen.is_empty());
        assert_eq!(
            c.failure(),
            Some(if code == 16 {
                Failure::Compressed
            } else {
                Failure::Encoding(code)
            })
        );
    }
}

fn budget(code: i32, prefix: bool, leading: fn() -> Option<Next>) {
    for over in [0, 1] {
        let mut wire = vec![0, 0, 0, 2];
        let mut extra = Extra::default();
        for i in 0..2 {
            common::rect(&mut wire, [0; 4], code);
            extra.steps.extend(leading());
            let skip = (2 << 20) - 4 + if prefix { 2 } else { 0 } + i * over;
            extra.steps.extend([
                Next::Read(2),
                Next::Read(0),
                Next::Read(2),
                Next::Skip(skip),
                Next::Done(None),
            ]);
            wire.resize(wire.len() + 4 + skip as usize, 0);
        }
        let (c, _) = run(extra, &wire);
        assert_eq!(c.failure(), (over == 1).then_some(Failure::PseudoBudget));
        assert_eq!(c.at_message_boundary(), over == 0);
    }
}

#[test]
fn u16_prefix_charged_by_default() {
    budget(BOTH, false, || None);
}

#[test]
fn u16_prefix_exempt_once_per_rectangle() {
    budget(EXTRA, true, || None);
    budget(EXTRA, false, || Some(Next::Read(0)));
    budget(EXTRA, false, || Some(Next::Skip(0)));
    budget(EXTRA, false, || Some(Next::Send(Zeroizing::new(vec![1]))));
}
