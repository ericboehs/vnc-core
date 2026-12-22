use vnc_core::*;

const HELLO: &[u8] = include_bytes!("fixtures/handshake.bin");
const REPLIES: &[u8] = include_bytes!("fixtures/replies.bin");

fn client() -> Client {
    Client::new(Config::new(Profile::Desktop, Channel::Unverified)).unwrap()
}

fn feed(c: &mut Client, mut bytes: &[u8]) -> Vec<u8> {
    let mut out = vec![];
    for _ in 0..1024 {
        let step = c.advance(bytes);
        bytes = &bytes[step.consumed..];
        match step.action {
            Action::Send(packet) => out.extend_from_slice(packet.as_ref()),
            Action::NeedInput => {
                assert!(bytes.is_empty());
                return out;
            }
            Action::Closed(_) => return out,
            Action::Event(_) | Action::Yield => (),
        }
    }
    panic!("no progress")
}

#[test]
fn startup_bytes() {
    for i in 0..=HELLO.len() {
        let mut c = client();
        let mut out = feed(&mut c, &HELLO[..i]);
        out.extend(feed(&mut c, &HELLO[i..]));
        assert_eq!(out, REPLIES);
        let s = c.server().unwrap();
        assert_eq!((s.width, s.height, s.name.as_str()), (64, 32, "xvnc"));
        assert_eq!(c.failure(), None);
    }
}

#[test]
fn version_matrix() {
    for bad in [
        b"RFB 003.003\n",
        b"RFB 003.007\n",
        b"RFB 004.001\n",
        b"RFB 003.008!",
    ] {
        let mut c = client();
        assert!(feed(&mut c, bad).is_empty());
        assert_eq!(c.failure(), Some(Failure::Version));
    }
}

#[test]
fn desktop_offers() {
    let mut c = client();
    feed(&mut c, &HELLO[..12]);
    assert_eq!(feed(&mut c, &[3, 2, 200, 1]), [1]);
    let mut c = client();
    feed(&mut c, &HELLO[..12]);
    assert!(feed(&mut c, &[2, 2, 200]).is_empty());
    assert_eq!(c.offered(), [2, 200]);
    assert_eq!(c.failure(), Some(Failure::UnsupportedSecurity));
}

#[test]
fn refused_offer() {
    let mut c = client();
    feed(&mut c, &HELLO[..12]);
    assert!(feed(&mut c, &[0, 255, 255, 255, 255]).is_empty());
    let step = c.advance(&[255; 513]);
    assert_eq!(step.consumed, 512);
    assert!(matches!(step.action, Action::Closed(Failure::Refused)));
    assert_eq!(c.refusal().unwrap().chars().count(), 512);
}

fn init(config: Config, w: u16, h: u16, name: u32) -> Client {
    let mut c = Client::new(config).unwrap();
    let mut bytes = HELLO[..18].to_vec();
    bytes.extend(w.to_be_bytes());
    bytes.extend(h.to_be_bytes());
    bytes.extend([0; 16]);
    bytes.extend(name.to_be_bytes());
    feed(&mut c, &bytes);
    c
}

#[test]
fn init_bounds() {
    let standard = || Config::new(Profile::Desktop, Channel::Unverified);
    let c = init(standard(), 1, 1, 4097);
    assert_eq!(c.failure(), Some(Failure::NameLength(4097)));
    assert!(c.server().is_none());
    for (w, h) in [(0, 1), (1, 0), (4097, 1), (1, 4097)] {
        assert_eq!(
            init(standard(), w, h, 0).failure(),
            Some(Failure::Size(w, h))
        );
    }
}

#[test]
fn large_limits() {
    let large = || {
        let mut config = Config::new(Profile::Desktop, Channel::Unverified);
        config.size = SizePolicy::Large;
        config
    };
    for (w, h) in [(16385, 1), (8192, 5401)] {
        assert_eq!(init(large(), w, h, 0).failure(), Some(Failure::Size(w, h)));
    }
    let mut config = large();
    config.available_bytes = Some((128 << 20) + 15);
    assert_eq!(init(config, 1, 1, 0).failure(), Some(Failure::Size(1, 1)));
    assert!(init(large(), 8192, 5400, 0).server().is_some());
}

#[test]
fn terminal_states() {
    for i in 0..HELLO.len() {
        let mut c = client();
        feed(&mut c, &HELLO[..i]);
        assert_eq!(c.eof(), Failure::Eof);
        assert_eq!(c.close(), Failure::Eof);
        assert!(feed(&mut c, HELLO).is_empty());
        assert_eq!(c.failure(), Some(Failure::Eof));
    }
}
