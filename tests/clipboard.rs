mod common;

use flate2::{Compression, Decompress, FlushDecompress, write::ZlibEncoder};
use std::io::Write;
use vnc_core::*;

const ENCODING: i32 = 0xc0a1_e5ce_u32 as i32;
const TEXT: u32 = 1;
const CAPS: u32 = 1 << 24;
const REQUEST: u32 = 1 << 25;
const PEEK: u32 = 1 << 26;
const NOTIFY: u32 = 1 << 27;
const PROVIDE: u32 = 1 << 28;
const ALL: u32 = CAPS | REQUEST | PEEK | NOTIFY | PROVIDE;

#[derive(Default)]
struct Seen {
    sent: Vec<Vec<u8>>,
    texts: Vec<String>,
    too_long: usize,
}

fn feed(c: &mut Client, seen: &mut Seen, mut bytes: &[u8]) {
    for _ in 0..100_000 {
        let step = c.advance(bytes);
        assert!(step.consumed <= 262144);
        bytes = &bytes[step.consumed..];
        match step.action {
            Action::NeedInput => {
                assert!(bytes.is_empty());
                return;
            }
            Action::Send(p) => seen.sent.push(p.as_ref().to_vec()),
            Action::Event(Event::CutText(t)) => seen.texts.push(t),
            Action::Event(Event::CutTextTooLong) => seen.too_long += 1,
            Action::Closed(_) => return,
            _ => (),
        }
    }
    panic!("no progress")
}

fn client(on: bool) -> (Client, Seen) {
    let mut config = Config::new(Profile::Desktop, Channel::Unverified);
    config.extended_clipboard = on;
    let mut c = Client::new(config).unwrap();
    let mut seen = Seen::default();
    feed(&mut c, &mut seen, &common::fixture("handshake"));
    (c, seen)
}

/// A ServerCutText in the new form.
fn server(flags: u32, rest: &[u8]) -> Vec<u8> {
    let mut wire = vec![3, 0, 0, 0];
    wire.extend((-(rest.len() as i32 + 4)).to_be_bytes());
    wire.extend(flags.to_be_bytes());
    wire.extend(rest);
    wire
}

fn caps(actions: u32, unasked: u32) -> Vec<u8> {
    server(actions | TEXT, &unasked.to_be_bytes())
}

/// A zlib stream, flushed but not finished, as a long-lived compressor leaves it.
fn zlib(data: &[u8]) -> Vec<u8> {
    let mut z = ZlibEncoder::new(vec![], Compression::fast());
    z.write_all(data).unwrap();
    z.flush().unwrap();
    z.get_ref().clone()
}

fn text_data(text: &[u8]) -> Vec<u8> {
    let mut data = (text.len() as u32).to_be_bytes().to_vec();
    data.extend(text);
    zlib(&data)
}

/// The flags of a ClientCutText in the new form, and what follows them.
fn sent(packet: &[u8]) -> (u32, Vec<u8>) {
    assert_eq!(packet[..4], [6, 0, 0, 0]);
    let length = i32::from_be_bytes(packet[4..8].try_into().unwrap());
    assert_eq!(-length as usize, packet.len() - 8);
    let flags = u32::from_be_bytes(packet[8..12].try_into().unwrap());
    (flags, packet[12..].to_vec())
}

fn provided(packet: &[u8]) -> String {
    let (flags, packed) = sent(packet);
    assert_eq!(flags, PROVIDE | TEXT);
    let mut out = Vec::with_capacity(1 << 20);
    Decompress::new(true)
        .decompress_vec(&packed, &mut out, FlushDecompress::Finish)
        .unwrap();
    let length = u32::from_be_bytes(out[..4].try_into().unwrap()) as usize;
    assert_eq!(length, out.len() - 4);
    assert_eq!(out.pop(), Some(0));
    String::from_utf8(out[4..].to_vec()).unwrap()
}

fn encodings(seen: &Seen) -> Vec<i32> {
    let list = seen.sent.iter().find(|p| p[0] == 2).unwrap();
    list[4..]
        .chunks(4)
        .map(|c| i32::from_be_bytes(c.try_into().unwrap()))
        .collect()
}

#[test]
fn off_unless_asked_for() {
    let (mut c, mut seen) = client(false);
    assert!(!encodings(&seen).contains(&ENCODING));
    seen.sent.clear();
    // A server that sends the new form anyway reads as a very long text, which is dropped.
    feed(&mut c, &mut seen, &caps(ALL, 0));
    assert!(seen.sent.is_empty());
    assert!(!c.takes_utf8_text());
    assert!(c.offer_text("é").unwrap().is_none());
}

#[test]
fn caps_are_answered_with_a_size_of_nothing() {
    let (mut c, mut seen) = client(true);
    assert!(encodings(&seen).contains(&ENCODING));
    assert!(c.offer_text("early").unwrap().is_none());
    seen.sent.clear();
    feed(&mut c, &mut seen, &caps(ALL, 1024));
    assert!(c.takes_utf8_text());
    assert_eq!(sent(&seen.sent[0]), (ALL | TEXT, vec![0; 4]));
}

#[test]
fn a_short_text_goes_at_once() {
    let (mut c, mut seen) = client(true);
    feed(&mut c, &mut seen, &caps(ALL, 1024));
    let packet = c.offer_text("é π\none\r\ntwo\rthree\0!").unwrap().unwrap();
    assert_eq!(provided(packet.as_ref()), "é π\r\none\r\ntwo\r\nthree!");
}

#[test]
fn a_longer_text_is_announced_and_sent_when_asked() {
    let (mut c, mut seen) = client(true);
    feed(&mut c, &mut seen, &caps(ALL, 0));
    let packet = c.offer_text("héllo").unwrap().unwrap();
    assert_eq!(sent(packet.as_ref()), (NOTIFY | TEXT, vec![]));
    seen.sent.clear();
    feed(&mut c, &mut seen, &server(PEEK, &[]));
    feed(&mut c, &mut seen, &server(REQUEST | TEXT, &[]));
    assert_eq!(sent(&seen.sent[0]), (NOTIFY | TEXT, vec![]));
    assert_eq!(provided(&seen.sent[1]), "héllo");
}

#[test]
fn nothing_offered_means_nothing_given() {
    let (mut c, mut seen) = client(true);
    feed(&mut c, &mut seen, &caps(ALL, 0));
    seen.sent.clear();
    feed(&mut c, &mut seen, &server(REQUEST | TEXT, &[]));
    assert!(seen.sent.is_empty());
    feed(&mut c, &mut seen, &server(PEEK, &[]));
    assert_eq!(sent(&seen.sent[0]), (NOTIFY, vec![]));
}

#[test]
fn a_server_without_provide_or_notify_gets_latin_1() {
    let (mut c, mut seen) = client(true);
    feed(&mut c, &mut seen, &caps(CAPS | REQUEST, 0));
    assert!(!c.takes_utf8_text());
    assert!(c.offer_text("é").unwrap().is_none());
}

#[test]
fn replies_need_the_servers_permission() {
    let (mut c, mut seen) = client(true);
    feed(&mut c, &mut seen, &caps(CAPS | PROVIDE, 0));
    seen.sent.clear();
    feed(&mut c, &mut seen, &server(NOTIFY | TEXT, &[]));
    feed(&mut c, &mut seen, &server(PEEK, &[]));
    assert!(seen.sent.is_empty());
}

#[test]
fn caps_replace_permissions_but_not_the_offer() {
    let (mut c, mut seen) = client(true);
    feed(&mut c, &mut seen, &caps(ALL, 0));
    c.offer_text("held").unwrap().unwrap();
    c.input(Input::CutText("later")).unwrap();
    for wire in [caps(CAPS | NOTIFY, 100), server(ALL, &[])] {
        feed(&mut c, &mut seen, &wire);
        assert!(!c.takes_utf8_text());
        seen.sent.clear();
        feed(&mut c, &mut seen, &server(REQUEST | TEXT, &[]));
        assert!(seen.sent.is_empty());
    }
    feed(&mut c, &mut seen, &caps(CAPS | PROVIDE, 0));
    seen.sent.clear();
    feed(&mut c, &mut seen, &server(REQUEST | TEXT, &[]));
    assert_eq!(provided(&seen.sent[0]), "held");
}

#[test]
fn notify_alone_cannot_deliver_text() {
    let (mut c, mut seen) = client(true);
    feed(&mut c, &mut seen, &caps(CAPS | NOTIFY, 100));
    assert!(c.offer_text("hello").unwrap().is_none());
}

#[test]
fn the_unsolicited_limit_excludes_equality_and_counts_the_zero() {
    let (mut c, mut seen) = client(true);
    feed(&mut c, &mut seen, &caps(ALL, 3));
    let packet = c.offer_text("\n").unwrap().unwrap();
    assert_eq!(sent(packet.as_ref()), (NOTIFY | TEXT, vec![]));
    for limit in [0, 3] {
        feed(&mut c, &mut seen, &caps(CAPS | PROVIDE, limit));
        assert!(c.takes_utf8_text());
        assert!(c.offer_text("\n").unwrap().is_none());
    }
    feed(&mut c, &mut seen, &caps(CAPS | PROVIDE, 4));
    assert_eq!(
        provided(c.offer_text("\n").unwrap().unwrap().as_ref()),
        "\r\n"
    );
}

#[test]
fn a_second_action_even_a_reserved_one_is_ignored() {
    let (mut c, mut seen) = client(true);
    feed(&mut c, &mut seen, &caps(ALL, 0));
    seen.sent.clear();
    for extra in [PEEK, 1 << 29, 1 << 30, 1 << 31] {
        feed(&mut c, &mut seen, &server(NOTIFY | TEXT | extra, &[]));
    }
    assert!(seen.sent.is_empty());
}

#[test]
fn text_without_a_zero_and_bad_utf8_are_tolerated() {
    let (mut c, mut seen) = client(true);
    feed(
        &mut c,
        &mut seen,
        &server(PROVIDE | TEXT, &text_data(b"a\xffb")),
    );
    assert_eq!(seen.texts, ["a�b"]);
}

#[test]
fn new_text_on_the_server_is_asked_for_and_delivered() {
    let (mut c, mut seen) = client(true);
    feed(&mut c, &mut seen, &caps(ALL, 0));
    seen.sent.clear();
    feed(&mut c, &mut seen, &server(NOTIFY | TEXT, &[]));
    assert_eq!(sent(&seen.sent[0]), (REQUEST | TEXT, vec![]));
    let data = text_data("Ünïcode\r\nline\0".as_bytes());
    feed(&mut c, &mut seen, &server(PROVIDE | TEXT, &data));
    assert_eq!(seen.texts, ["Ünïcode\nline"]);
    // The next message is read as usual, in either form.
    feed(&mut c, &mut seen, &[3, 0, 0, 0, 0, 0, 0, 2, b'h', b'i']);
    assert_eq!(seen.texts[1], "hi");
}

#[test]
fn every_split_reads_the_same() {
    let mut wire = caps(ALL, 0);
    wire.extend(server(NOTIFY | TEXT, &[]));
    wire.extend(server(PROVIDE | TEXT, &text_data(b"abc\0")));
    wire.extend([2]);
    let run = |cut: usize| {
        let (mut c, mut seen) = client(true);
        seen.sent.clear();
        feed(&mut c, &mut seen, &wire[..cut]);
        feed(&mut c, &mut seen, &wire[cut..]);
        assert_eq!(c.failure(), None);
        assert!(c.at_message_boundary());
        (seen.sent, seen.texts)
    };
    let whole = run(wire.len());
    for cut in 1..wire.len() {
        assert_eq!(run(cut), whole, "{cut}");
    }
}

#[test]
fn too_long_is_skipped_not_stored() {
    let (mut c, mut seen) = client(true);
    // A small message that declares, and could inflate to, far more than the limit.
    let mut bomb = (64_u32 << 20).to_be_bytes().to_vec();
    bomb.resize(4 + (1 << 20), 0);
    feed(&mut c, &mut seen, &server(PROVIDE | TEXT, &zlib(&bomb)));
    assert_eq!(seen.too_long, 1);
    // A message over the limit is dropped as it arrives.
    let mut wire = vec![3, 0, 0, 0];
    wire.extend((-(1_i32 << 20)).to_be_bytes());
    wire.resize(8 + (1 << 20), 9);
    wire.extend(server(PROVIDE | TEXT, &text_data(b"next\0")));
    feed(&mut c, &mut seen, &wire);
    assert_eq!(
        (seen.too_long, seen.texts.as_slice()),
        (2, &["next".to_string()][..])
    );
    assert_eq!(c.failure(), None);
}

#[test]
fn the_longest_negative_length_is_only_skipped() {
    let (mut c, mut seen) = client(true);
    let mut wire = vec![3, 0, 0, 0];
    wire.extend(i32::MIN.to_be_bytes());
    wire.extend([0; 4096]);
    feed(&mut c, &mut seen, &wire);
    assert_eq!(c.failure(), None);
    assert!(seen.texts.is_empty());
}

#[test]
fn damaged_messages_end_the_connection() {
    let short = vec![3, 0, 0, 0, 255, 255, 255, 254, 0, 0];
    let no_size = server(CAPS | TEXT, &[]);
    let not_zlib = server(PROVIDE | TEXT, &[1, 2, 3, 4]);
    let cut_off = server(PROVIDE | TEXT, &zlib(&[0, 0, 0, 9, b'a']));
    let empty = server(PROVIDE | TEXT, &[]);
    for (wire, reason) in [
        (short, Failure::Protocol),
        (no_size, Failure::Protocol),
        (not_zlib, Failure::Deflate),
        (cut_off, Failure::Deflate),
        (empty, Failure::Deflate),
    ] {
        let (mut c, mut seen) = client(true);
        feed(&mut c, &mut seen, &wire);
        assert_eq!(c.failure(), Some(reason), "{wire:?}");
    }
}

#[test]
fn mutated_messages_never_panic() {
    let mut base = caps(ALL, 64);
    base.extend(server(NOTIFY | TEXT, &[]));
    base.extend(server(PROVIDE | TEXT, &text_data(b"some text\0")));
    let mut seed = 7_u32;
    let mut next = || {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        (seed >> 8) as usize
    };
    for _ in 0..512 {
        let mut wire = base.clone();
        let at = next() % base.len();
        wire[at] ^= next() as u8;
        let (mut c, mut seen) = client(true);
        for chunk in wire.chunks(1 + next() % 17) {
            feed(&mut c, &mut seen, chunk);
        }
    }
}

#[test]
fn offering_too_much_is_refused() {
    let (mut c, mut seen) = client(true);
    feed(&mut c, &mut seen, &caps(ALL, 0));
    assert!(matches!(
        c.offer_text(&"a".repeat((256 << 10) + 1)),
        Err(InputError::TooLong)
    ));
    // Line ends count as the two bytes they travel as.
    assert!(matches!(
        c.offer_text(&"\n".repeat(200_000)),
        Err(InputError::TooLong)
    ));
    seen.sent.clear();
    feed(&mut c, &mut seen, &server(REQUEST | TEXT, &[]));
    assert!(seen.sent.is_empty());
}

#[test]
fn abort_forgets_caps() {
    let (mut c, mut seen) = client(true);
    feed(&mut c, &mut seen, &caps(ALL, 0));
    c.abort(Failure::Protocol);
    assert!(!c.takes_utf8_text());
}

#[test]
fn nothing_after_closing() {
    let (mut c, mut seen) = client(true);
    feed(&mut c, &mut seen, &caps(ALL, 0));
    c.offer_text("secret").unwrap();
    c.close();
    assert!(!c.takes_utf8_text());
    assert!(matches!(
        c.offer_text("x"),
        Err(InputError::Closed(Failure::Closed))
    ));
}

#[test]
fn a_server_that_only_supplies_text_is_still_asked_for_it() {
    let (mut c, mut seen) = client(true);
    // Its caps say what it takes: requests, but no format of ours.
    feed(&mut c, &mut seen, &server(CAPS | REQUEST, &[]));
    seen.sent.clear();
    feed(&mut c, &mut seen, &server(NOTIFY | TEXT, &[]));
    assert_eq!(sent(&seen.sent[0]), (REQUEST | TEXT, vec![]));
}

#[test]
fn a_refused_offer_leaves_the_earlier_one() {
    let (mut c, mut seen) = client(true);
    feed(&mut c, &mut seen, &caps(ALL, 0));
    c.offer_text("first").unwrap().unwrap();
    assert!(matches!(
        c.offer_text(&"a".repeat((256 << 10) + 1)),
        Err(InputError::TooLong)
    ));
    assert!(matches!(
        c.offer_text(&"\n".repeat(200_000)),
        Err(InputError::TooLong)
    ));
    seen.sent.clear();
    feed(&mut c, &mut seen, &server(REQUEST | TEXT, &[]));
    assert_eq!(provided(&seen.sent[0]), "first");
}
