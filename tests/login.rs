use vnc_core::*;

fn password(secret: &[u8]) -> Profile {
    Profile::VncPassword(Zeroizing::new(secret.to_vec()))
}

fn begin(secret: &[u8]) -> Client {
    let mut c = Client::new(Config::new(password(secret), Channel::LocalTrusted)).unwrap();
    assert_eq!(send(c.advance(b"RFB 003.008\n").action), b"RFB 003.008\n");
    c
}

fn send(action: Action) -> Vec<u8> {
    let Action::Send(packet) = action else {
        panic!("missing send")
    };
    packet.as_ref().to_vec()
}

const LEVELS: [Channel; 3] = [
    Channel::Unverified,
    Channel::LocalTrusted,
    Channel::VerifiedEncrypted,
];

fn allowed(profile: impl Fn() -> Profile) -> [bool; 3] {
    LEVELS.map(
        |channel| match Client::new(Config::new(profile(), channel)) {
            Ok(_) => true,
            Err(Failure::Channel) => false,
            Err(other) => panic!("{other}"),
        },
    )
}

#[test]
fn no_login_on_any_channel() {
    assert_eq!(allowed(|| Profile::Desktop), [true, true, true]);
}

#[test]
fn password_needs_a_trusted_channel() {
    assert_eq!(allowed(|| password(b"p")), [false, true, true]);
}

#[test]
fn extension_login_needs_a_verified_channel() {
    assert_eq!(allowed(|| Profile::Extension), [false, false, true]);
}

#[test]
fn the_default_channel_is_the_strictest() {
    assert_eq!(Channel::default(), Channel::Unverified);
}

#[test]
fn password_offers() {
    let mut c = begin(b"p");
    assert!(matches!(
        c.advance(&[2, 1, 200]).action,
        Action::Closed(Failure::UnsupportedSecurity)
    ));
    assert_eq!(c.offered(), [1, 200]);
}

#[test]
fn password_fields() {
    for bad in [b"".as_slice(), b"x\0"] {
        assert!(matches!(
            Client::new(Config::new(password(bad), Channel::VerifiedEncrypted)),
            Err(Failure::Credentials)
        ));
    }
}

fn response(secret: &[u8], challenge: &[u8]) -> (Client, Vec<u8>) {
    let mut c = begin(secret);
    assert_eq!(send(c.advance(&[3, 1, 200, 2]).action), [2]);
    for byte in &challenge[..15] {
        assert!(matches!(c.advance(&[*byte]).action, Action::NeedInput));
    }
    let reply = send(c.advance(&challenge[15..]).action);
    (c, reply)
}

#[test]
fn password_answers() {
    let bytes = (0..16).collect::<Vec<u8>>();
    let expected = 0xb866924125c8eebb9debc1db61c538e2_u128.to_be_bytes();
    for secret in [b"password123".as_slice(), b"password"] {
        assert_eq!(response(secret, &bytes).1, expected);
    }
}

#[test]
fn known_des_vector() {
    let key = 0x133457799bbcdff1_u64.to_be_bytes().map(u8::reverse_bits);
    let block = 0x0123456789abcdef_u64.to_be_bytes();
    let expected = 0x85e813540f0ab405_u64.to_be_bytes();
    assert_eq!(response(&key, &block.repeat(2)).1, expected.repeat(2));
}

#[test]
fn refused_password() {
    let (mut c, _) = response(b"p", &[1; 16]);
    let step = c.advance(b"\0\0\0\x01\0\0\0\x02no");
    assert!(matches!(
        step.action,
        Action::Closed(Failure::Authentication(1))
    ));
    assert_eq!(c.refusal(), Some("no"));
}

#[test]
fn short_refusal() {
    let (mut c, _) = response(b"p", &[1; 16]);
    assert!(matches!(
        c.advance(&[0, 0, 0, 1, 0, 0]).action,
        Action::NeedInput
    ));
    assert_eq!(c.eof(), Failure::Authentication(1));
}
