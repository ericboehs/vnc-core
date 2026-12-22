use vnc_core::*;

const HELLO: &[u8] = include_bytes!("fixtures/handshake.bin");

fn start() -> Client {
    let mut c = Client::new(Config::new(Profile::Desktop, Channel::Unverified)).unwrap();
    let mut bytes = HELLO;
    loop {
        let step = c.advance(bytes);
        bytes = &bytes[step.consumed..];
        match step.action {
            Action::Event(Event::Ready) => return c,
            Action::Yield | Action::Send(_) => (),
            _ => panic!(),
        }
    }
}

fn update(c: &mut Client) {
    answer(c, &[0; 4]);
}

fn answer(c: &mut Client, mut data: &[u8]) {
    loop {
        let step = c.advance(data);
        data = &data[step.consumed..];
        match step.action {
            Action::Yield => (),
            Action::Event(Event::Update(_)) => return,
            _ => panic!(),
        }
    }
}

fn packet(c: &mut Client) -> Vec<u8> {
    let Action::Send(p) = c.advance(&[]).action else {
        panic!()
    };
    p.as_ref().to_vec()
}

fn asked(c: &mut Client) -> Vec<Vec<u8>> {
    let mut sent = vec![];
    loop {
        match c.advance(&[]).action {
            Action::Send(p) => sent.push(p.as_ref().to_vec()),
            Action::NeedInput => return sent,
            _ => panic!(),
        }
    }
}

const FULL: [u8; 10] = [3, 0, 0, 0, 0, 0, 0, 64, 0, 32];
const INCREMENTAL: [u8; 10] = [3, 1, 0, 0, 0, 0, 0, 64, 0, 32];

fn rect(x: u16, y: u16, width: u16, height: u16) -> Rect {
    Rect {
        x,
        y,
        width,
        height,
    }
}

#[test]
fn interest_union() {
    let mut c = start();
    c.interest(rect(2, 5, 2, 1)).unwrap();
    c.interest(rect(60, 1, 10, 2)).unwrap();
    assert!(matches!(c.advance(&[]).action, Action::NeedInput));
    update(&mut c);
    assert_eq!(packet(&mut c), [3, 1, 0, 2, 0, 1, 0, 62, 0, 5]);
}

#[test]
fn refresh_pending() {
    let mut c = start();
    c.refresh().unwrap();
    assert_eq!(packet(&mut c), [3, 0, 0, 0, 0, 0, 0, 64, 0, 32]);
    c.refresh().unwrap();
    assert!(matches!(c.advance(&[2]).action, Action::Event(Event::Bell)));
    assert!(matches!(c.advance(&[]).action, Action::NeedInput));
    update(&mut c);
    assert_eq!(packet(&mut c)[1], 0);
    update(&mut c);
    assert_eq!(packet(&mut c)[1], 1);
    assert!(matches!(c.advance(&[]).action, Action::NeedInput));
    update(&mut c);
    assert_eq!(packet(&mut c)[1], 1);
}

#[test]
fn refresh_answered_once() {
    let mut c = start();
    update(&mut c);
    assert_eq!(asked(&mut c), [INCREMENTAL]);
    for _ in 0..40 {
        c.refresh().unwrap();
        assert_eq!(asked(&mut c), [FULL]);
        update(&mut c);
        assert_eq!(asked(&mut c), [INCREMENTAL]);
    }
}

#[test]
fn refresh_resize_answered_once() {
    let mut c = start();
    update(&mut c);
    assert_eq!(asked(&mut c), [INCREMENTAL]);
    c.refresh().unwrap();
    assert_eq!(asked(&mut c), [FULL]);
    answer(
        &mut c,
        &[0, 0, 0, 1, 0, 0, 0, 0, 0, 16, 0, 8, 255, 255, 255, 33],
    );
    let full = [3, 0, 0, 0, 0, 0, 0, 16, 0, 8];
    let incremental = [3, 1, 0, 0, 0, 0, 0, 16, 0, 8];
    assert_eq!(asked(&mut c), [full]);
    c.refresh().unwrap();
    assert_eq!(asked(&mut c), [full]);
    for _ in 0..2 {
        update(&mut c);
        assert_eq!(asked(&mut c), [incremental]);
    }
}

#[test]
fn separate_answers() {
    let mut c = start();
    for _ in 0..1000 {
        c.refresh().unwrap();
        assert_eq!(asked(&mut c), [FULL]);
        update(&mut c);
        assert_eq!(asked(&mut c), [INCREMENTAL]);
    }
    c.refresh().unwrap();
    assert_eq!(asked(&mut c), [FULL]);
    c.refresh().unwrap();
    assert!(asked(&mut c).is_empty());
    update(&mut c);
    assert_eq!(asked(&mut c), [FULL]);
    for _ in 0..1000 {
        update(&mut c);
        assert_eq!(asked(&mut c), [INCREMENTAL]);
    }
}

#[test]
fn first_frame_refresh() {
    let mut c = start();
    update(&mut c);
    c.refresh().unwrap();
    assert_eq!(packet(&mut c)[1], 0);
    assert!(matches!(c.advance(&[]).action, Action::NeedInput));
}

#[test]
fn early_input() {
    let mut c = Client::new(Config::new(Profile::Desktop, Channel::Unverified)).unwrap();
    assert!(matches!(
        c.input(Input::CutText("x")),
        Err(InputError::NotReady)
    ));
    c.close();
    assert_eq!(c.refresh(), Err(InputError::Closed(Failure::Closed)));
}

#[test]
fn pointer_key_wire() {
    let c = start();
    let p = c
        .input(Input::Pointer {
            x: -1,
            y: 90000,
            buttons: 5,
        })
        .unwrap();
    assert_eq!(p.as_ref(), [5, 5, 0, 0, 255, 255]);
    for down in [true, false] {
        let p = c
            .input(Input::Key {
                keysym: key::SUPER,
                down,
            })
            .unwrap();
        assert_eq!(p.as_ref(), [4, down as u8, 0, 0, 0, 0, 255, 235]);
    }
}

#[test]
fn scalar_sequences() {
    assert_eq!(key::ascii(127), None);
    assert_eq!(key::character("a\u{301}"), None);
    assert_eq!(key::character("é"), Some(233));
    assert_eq!(
        keysyms("\ta\u{301}\x7f\u{80}").collect::<Vec<_>>(),
        [97, 0x1000301, 128]
    );
}

#[test]
fn client_cut() {
    let p = start().input(Input::CutText(&"éπ".repeat(5000))).unwrap();
    assert_eq!(p.as_ref().len(), 8200);
    assert_eq!(&p.as_ref()[..10], [6, 0, 0, 0, 0, 0, 32, 0, 233, 63]);
}

#[test]
fn display_match() {
    let d = Display {
        id: 1,
        x: -50,
        y: 0,
        width: 50,
        height: 10,
    };
    let r = Display { id: 2, x: 0, ..d };
    let bounds = rect(0, 0, 101, 20);
    assert_eq!(d.crop(&[d, r], &[], bounds), Some(rect(0, 0, 51, 20)));
    assert_eq!(d.crop(&[], &[r], bounds), Some(rect(0, 0, 50, 10)));
    assert_eq!(d.crop(&[], &[r, r], bounds), None);
    let exact = Display { x: 80, ..d };
    assert_eq!(d.crop(&[], &[r, exact], bounds), Some(rect(80, 0, 21, 10)));
}

#[test]
fn frame_rows() {
    let mut pixels = [0; 80];
    pixels[12] = 1;
    let frame = Frame {
        bounds: rect(0, 0, 1, 20),
        pixels: &pixels,
        stride: 4,
        revision: 0,
        damage: &[],
    };
    assert_eq!(frame.rows(rect(0, 3, 2, 1)).next().unwrap(), [1, 0, 0, 0]);
    assert_eq!(frame.rows(rect(0, 18, 1, 9)).count(), 2);
    assert_eq!(frame.rows(rect(1, 0, 1, 1)).count(), 0);
}
