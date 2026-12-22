//! A made-up extension that uses every extension point.

mod common;

use flate2::{Compression, write::ZlibEncoder};
use std::io::Write;
use vnc_core::*;

const VERSIONS: [[u8; 12]; 1] = [*b"RFB 009.009\n"];
const LOGIN: u8 = 200;
const NOTE: u8 = 201;
const LABEL: i32 = 5000;
const GREEDY: i32 = 5001;

#[derive(Default)]
struct Toy {
    channel: Channel,
    security: u8,
    hold: bool,
    fake_ready: bool,
    secret: Option<SecretBytes>,
    state: u8,
    text: Vec<u8>,
    labels: Vec<Vec<u8>>,
    closed: u32,
}

impl Extension for Toy {
    fn step(&mut self, part: Part, bytes: &[u8]) -> Result<Next, u16> {
        if self.fake_ready {
            return Ok(Next::Done(Some(Event::Ready)));
        }
        self.state += 1;
        let next = match (part, self.state) {
            (Part::Login, 1) => Next::Read(4),
            (Part::Login, 2) => {
                let mut answer = self.secret.take().ok_or(1_u16)?;
                for (byte, key) in answer.iter_mut().zip(bytes.iter().cycle()) {
                    *byte ^= key;
                }
                Next::Send(answer)
            }
            // A note: two bytes to drop, a length, the text, then a pause and an answer.
            (Part::Message(NOTE), 1) => Next::Skip(2),
            (Part::Message(NOTE), 2) => Next::Read(1),
            (Part::Message(NOTE), 3) => Next::Read(bytes[0].into()),
            (Part::Message(NOTE), 4) => {
                self.text = bytes.to_vec();
                Next::Read(0)
            }
            (Part::Message(NOTE), 5) => Next::Send(Zeroizing::new(vec![NOTE, 1])),
            (Part::Message(NOTE), 6) if self.text == b"bad" => return Err(77),
            (Part::Message(NOTE), 6) => Next::Done(Some(Event::Extension(self.text.len() as u16))),
            (Part::Encoding(LABEL), 1) => Next::Read(3),
            (Part::Encoding(LABEL), 2) => {
                self.labels.push(bytes.to_vec());
                Next::Done(None)
            }
            (Part::Encoding(GREEDY), n) if n % 2 == 1 => Next::Read(65535),
            (Part::Encoding(GREEDY), _) => Next::Skip(65535),
            (Part::Login, _) => Next::Done(None),
            _ => panic!("{part:?} isn't ours"),
        };
        if matches!(next, Next::Done(_)) {
            self.state = 0;
        }
        Ok(next)
    }

    fn close(&mut self) {
        self.secret = None;
        self.closed += 1;
    }

    fn channel(&self) -> Channel {
        self.channel
    }

    fn versions(&self) -> &[[u8; 12]] {
        &VERSIONS
    }

    fn security(&self) -> u8 {
        self.security
    }

    fn encodings(&self) -> &[i32] {
        &[LABEL, GREEDY, 0, -239]
    }

    fn messages(&self) -> &[u8] {
        &[NOTE, 0, 2]
    }

    fn greeting(&mut self) -> Option<SecretBytes> {
        Some(Zeroizing::new(b"hi".to_vec()))
    }

    fn holds_dark_echo(&self) -> bool {
        self.hold
    }
}

fn toy() -> Toy {
    Toy {
        security: LOGIN,
        secret: Some(Zeroizing::new(b"secret".to_vec())),
        ..Toy::default()
    }
}

fn client(profile: Profile, toy: Toy) -> Client<Toy> {
    Client::with_extension(Config::new(profile, Channel::VerifiedEncrypted), toy).unwrap()
}

#[derive(Default, Debug, PartialEq)]
struct Seen {
    sends: Vec<Vec<u8>>,
    events: Vec<String>,
}

fn feed(c: &mut Client<Toy>, seen: &mut Seen, mut bytes: &[u8]) {
    for _ in 0..100_000 {
        let step = c.advance(bytes);
        assert!(step.consumed <= 262144);
        bytes = &bytes[step.consumed..];
        match step.action {
            Action::NeedInput => {
                assert!(bytes.is_empty());
                return;
            }
            Action::Yield => (),
            Action::Send(packet) => seen.sends.push(packet.as_ref().to_vec()),
            Action::Event(Event::Ready) => seen.events.push("ready".into()),
            Action::Event(Event::Bell) => seen.events.push("bell".into()),
            Action::Event(Event::Update(u)) => seen.events.push(format!("drew {}", u.drawn.len())),
            Action::Event(Event::Extension(n)) => seen.events.push(format!("note {n}")),
            Action::Event(_) => panic!(),
            Action::Closed(_) => return,
        }
    }
    panic!("no progress")
}

fn login() -> Vec<u8> {
    let mut wire = b"RFB 009.009\n".to_vec();
    wire.extend([2, 1, LOGIN, 1, 2, 3, 4]);
    wire.extend(&common::hello(4, 1)[14..]);
    wire
}

fn note(text: &[u8]) -> Vec<u8> {
    let mut wire = vec![NOTE, 9, 9, text.len() as u8];
    wire.extend(text);
    wire
}

fn update(rects: &[(i32, &[u8])]) -> Vec<u8> {
    let mut wire = vec![0, 0, 0, rects.len() as u8];
    for (encoding, body) in rects {
        common::rect(&mut wire, [0, 0, 1, 1], *encoding);
        wire.extend(*body);
    }
    wire
}

fn session() -> Vec<u8> {
    let mut wire = login();
    wire.extend(note(b"hello"));
    wire.extend(update(&[
        (LABEL, b"abc"),
        (0, &[1, 2, 3, 4]),
        (LABEL, b"def"),
    ]));
    wire.push(2);
    wire
}

#[test]
fn every_point_is_used() {
    let mut c = client(Profile::Extension, toy());
    let mut seen = Seen::default();
    feed(&mut c, &mut seen, &session());
    assert_eq!(c.failure(), None);
    assert_eq!(seen.events, ["ready", "note 5", "drew 1", "bell"]);
    let sealed: Vec<u8> = b"secret"
        .iter()
        .zip([1, 2, 3, 4, 1, 2])
        .map(|(a, b)| a ^ b)
        .collect();
    let encodings = &seen.sends[5];
    assert_eq!(
        seen.sends[..4],
        [b"RFB 003.008\n".to_vec(), vec![LOGIN], sealed, vec![1]]
    );
    assert_eq!(encodings[..4], [2, 0, 0, 9]);
    assert_eq!(encodings[24..28], LABEL.to_be_bytes());
    assert_eq!(seen.sends[6][..2], [3, 0]);
    assert_eq!(seen.sends[7], b"hi");
    assert_eq!(seen.sends[8], [NOTE, 1]);
    assert_eq!(c.extension().labels, [b"abc", b"def"]);
    assert_eq!(c.frame().unwrap().pixel(0, 0), Some([1, 2, 3, 255]));
    assert!(c.at_message_boundary());
}

#[test]
fn every_split_gives_the_same() {
    let wire = session();
    let run = |cut: usize| {
        let mut c = client(Profile::Extension, toy());
        let mut seen = Seen::default();
        feed(&mut c, &mut seen, &wire[..cut]);
        feed(&mut c, &mut seen, &wire[cut..]);
        seen.sends.sort();
        (seen, c.extension().labels.clone(), c.failure())
    };
    let whole = run(0);
    assert_eq!(whole.2, None);
    assert_eq!(whole.1.len(), 2);
    for cut in 1..=wire.len() {
        assert_eq!(run(cut), whole, "{cut}");
    }
}

#[test]
fn an_extension_can_ask_for_a_better_channel_but_not_a_worse_one() {
    let levels = [
        Channel::Unverified,
        Channel::LocalTrusted,
        Channel::VerifiedEncrypted,
    ];
    for own in levels {
        for given in levels {
            for (profile, least) in [
                (Profile::Desktop, Channel::Unverified),
                (
                    Profile::VncPassword(Zeroizing::new(vec![1])),
                    Channel::LocalTrusted,
                ),
                (Profile::Extension, Channel::VerifiedEncrypted),
            ] {
                let extension = Toy {
                    channel: own,
                    ..toy()
                };
                let made = Client::with_extension(Config::new(profile, given), extension);
                assert_eq!(made.is_ok(), given >= least && given >= own);
            }
        }
    }
}

#[test]
fn an_extension_cannot_be_the_plain_logins() {
    for security in [0, 1, 2] {
        let mut c = client(Profile::Extension, Toy { security, ..toy() });
        let mut seen = Seen::default();
        feed(&mut c, &mut seen, b"RFB 003.008\n\x03\0\x01\x02");
        assert_eq!(c.failure(), Some(Failure::UnsupportedSecurity));
        assert_eq!(seen.sends.len(), 1);
    }
}

#[test]
fn other_profiles_never_use_its_login() {
    let mut c = client(Profile::Desktop, toy());
    let mut seen = Seen::default();
    feed(&mut c, &mut seen, b"RFB 003.008\n\x02\xc8\x01");
    assert_eq!(seen.sends[1], [1]);
    let mut c = client(Profile::Desktop, toy());
    feed(&mut c, &mut seen, b"RFB 003.008\n\x01\xc8");
    assert_eq!(c.failure(), Some(Failure::UnsupportedSecurity));
}

#[test]
fn only_the_core_can_signal_ready() {
    for (profile, wire, expected) in [
        (Profile::Extension, login(), vec![]),
        (
            Profile::Desktop,
            [common::hello(4, 1), note(b"x")].concat(),
            vec!["ready"],
        ),
    ] {
        let mut c = client(
            profile,
            Toy {
                fake_ready: true,
                ..toy()
            },
        );
        let mut seen = Seen::default();
        feed(&mut c, &mut seen, &wire);
        assert_eq!(seen.events, expected);
        assert_eq!(c.failure(), Some(Failure::Protocol));
    }
}

#[test]
fn no_extension_bytes_before_desktop_security_succeeds() {
    let config = Config::new(Profile::Desktop, Channel::Unverified);
    let mut c = Client::with_extension(config, toy()).unwrap();
    let mut seen = Seen::default();
    feed(&mut c, &mut seen, b"RFB 003.008\n\x02\xc8\x01\0\0\0\x01");
    assert_eq!(c.failure(), Some(Failure::SecurityResult(1)));
    assert_eq!(seen.sends, [b"RFB 003.008\n".to_vec(), vec![1]]);
    assert!(seen.events.is_empty());
}

#[test]
fn numbers_nobody_named_are_refused() {
    let plain = || Client::new(Config::new(Profile::Desktop, Channel::Unverified)).unwrap();
    let mut c = plain();
    assert!(matches!(
        c.advance(b"RFB 009.009\n").action,
        Action::Closed(Failure::Version)
    ));
    for (body, failure) in [
        (vec![NOTE], Failure::Message(NOTE)),
        (update(&[(LABEL, b"")]), Failure::Encoding(LABEL)),
    ] {
        let mut c = plain();
        let wire = [common::hello(4, 1), body].concat();
        let mut rest = wire.as_slice();
        while c.failure().is_none() {
            let step = c.advance(rest);
            rest = &rest[step.consumed..];
        }
        assert_eq!(c.failure(), Some(failure));
    }
    let mut c = client(Profile::Extension, toy());
    feed(&mut c, &mut Seen::default(), &[login(), vec![9]].concat());
    assert_eq!(c.failure(), Some(Failure::Message(9)));
}

#[test]
fn encodings_share_the_budget_of_an_update() {
    let mut c = client(Profile::Extension, toy());
    let mut wire = login();
    wire.extend(update(&[(GREEDY, b"")]));
    let start = wire.len();
    wire.resize(start + (5 << 20), 0);
    let mut seen = Seen::default();
    feed(&mut c, &mut seen, &wire[..start + 65 * 65535 - 1]);
    assert_eq!(c.failure(), Some(Failure::PseudoBudget));
    let mut c = client(Profile::Extension, toy());
    feed(&mut c, &mut seen, &wire[..start + 63 * 65535]);
    assert_eq!(c.failure(), None);
}

#[test]
fn it_is_closed_once_and_its_error_ends_the_connection() {
    let mut c = client(Profile::Extension, toy());
    feed(
        &mut c,
        &mut Seen::default(),
        &[login(), note(b"bad")].concat(),
    );
    assert_eq!(c.failure(), Some(Failure::Extension(77)));
    assert_eq!(c.close(), Failure::Extension(77));
    assert_eq!(c.eof(), Failure::Extension(77));
    assert_eq!(c.extension().closed, 1);
    assert!(c.frame().is_none());
}

#[test]
fn an_unused_login_is_dropped() {
    let mut c = client(Profile::Extension, toy());
    feed(&mut c, &mut Seen::default(), &login()[..12]);
    assert!(c.extension().secret.is_some());
    c.eof();
    assert!(c.extension().secret.is_none());
}

#[test]
fn a_refused_login_has_a_reason() {
    let mut c = client(Profile::Extension, toy());
    let wire = [&login()[..19], b"\0\0\0\x01\0\0\0\x02no"].concat();
    feed(&mut c, &mut Seen::default(), &wire);
    assert_eq!(c.failure(), Some(Failure::Authentication(1)));
    assert_eq!(c.refusal(), Some("no"));
}

fn echoes(hold: bool) -> Client<Toy> {
    let mut c = client(Profile::Desktop, Toy { hold, ..toy() });
    let mut wire = common::hello(1024, 1024);
    let mut z = ZlibEncoder::new(Vec::new(), Compression::fast());
    for value in [7, 0] {
        let start = z.get_ref().len();
        z.write_all(&[1, value, 0, 0].repeat(256)).unwrap();
        z.flush().unwrap();
        let data = &z.get_ref()[start..];
        wire.extend([0, 0, 0, 1]);
        common::rect(&mut wire, [0, 0, 1024, 1024], 16);
        wire.extend((data.len() as u32).to_be_bytes());
        wire.extend(data);
    }
    feed(&mut c, &mut Seen::default(), &wire);
    assert_eq!(c.failure(), None);
    c
}

#[test]
fn a_dark_echo_is_held_back_only_when_asked() {
    let held = echoes(true);
    assert_eq!(held.stats().skipped_echoes, 1);
    assert_eq!(held.frame().unwrap().pixel(0, 0), Some([7, 0, 0, 255]));
    let drawn = echoes(false);
    assert_eq!(drawn.stats().skipped_echoes, 0);
    assert_eq!(drawn.frame().unwrap().pixel(0, 0), Some([0, 0, 0, 255]));
}
