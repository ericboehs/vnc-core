use vnc_core::*;

const HELLO: &[u8] = include_bytes!("fixtures/handshake.bin");

fn feed(c: &mut Client, mut bytes: &[u8]) -> Vec<Update> {
    let mut updates = vec![];
    for _ in 0..10000 {
        let step = c.advance(bytes);
        bytes = &bytes[step.consumed..];
        match step.action {
            Action::NeedInput => {
                assert!(bytes.is_empty());
                return updates;
            }
            Action::Closed(_) => return updates,
            Action::Event(Event::Update(update)) => updates.push(update),
            _ => (),
        }
    }
    panic!("no progress")
}

fn start() -> Client {
    let mut c = Client::new(Config::new(Profile::Desktop, Channel::Unverified)).unwrap();
    feed(&mut c, HELLO);
    let f = c.frame().unwrap();
    assert_eq!(f.stride, 256);
    assert_eq!(f.damage, [f.bounds]);
    assert_eq!(f.pixel(63, 31), Some([0, 0, 0, 255]));
    assert_eq!(f.pixel(64, 31), None);
    c.ack_damage();
    c
}

fn rect(x: u16, y: u16, w: u16, h: u16, code: i32) -> Vec<u8> {
    let mut wire = [x, y, w, h]
        .into_iter()
        .flat_map(u16::to_be_bytes)
        .collect::<Vec<_>>();
    wire.extend(code.to_be_bytes());
    wire
}

#[test]
fn raw_black() {
    let mut c = start();
    let data = include_bytes!("fixtures/blank-raw.bin");
    let mut updates = vec![];
    for byte in data {
        updates.extend(feed(&mut c, &[*byte]));
    }
    let f = c.frame().unwrap();
    assert_eq!(updates.len(), 1);
    assert_eq!(updates[0].drawn, [f.bounds]);
    assert_eq!(c.stats().black_area, 64 * 32);
    assert_eq!(c.stats().raw, 1);
    assert_eq!(f.revision, 2);
    assert!(
        f.pixels
            .as_chunks::<4>()
            .0
            .iter()
            .all(|p| *p == [0, 0, 0, 255])
    );
}

#[test]
fn rect_boundaries() {
    let mut c = start();
    let mut wire = vec![0, 0, 0, 2];
    wire.extend(rect(3, 4, 1, 1, 0));
    wire.extend([1, 2, 3]);
    assert!(feed(&mut c, &wire).is_empty());
    assert!(c.frame().is_none());
    assert!(feed(&mut c, &[0]).is_empty());
    let f = c.frame().unwrap();
    assert_eq!(f.pixel(3, 4), Some([1, 2, 3, 255]));
    assert_eq!(f.damage.len(), 1);
    assert_eq!(c.stats().black, 0);
    let mut wire = rect(0, 0, 1, 1, 0);
    wire.extend([0; 4]);
    let updates = feed(&mut c, &wire);
    assert_eq!(updates[0].drawn, c.frame().unwrap().damage);
    assert_eq!(c.stats().black, 1);
    c.ack_damage();
    assert!(c.frame().unwrap().damage.is_empty());
}

#[test]
fn revision_damage() {
    let mut c = start();
    let mut wire = vec![0, 0, 1, 0];
    for _ in 0..256 {
        wire.extend(rect(0, 0, 1, 1, 0));
        wire.extend([1; 4]);
    }
    assert_eq!(feed(&mut c, &wire)[0].drawn.len(), 256);
    let f = c.frame().unwrap();
    assert_eq!(f.damage, [f.bounds]);
    assert_eq!(f.revision, 257);
}

#[test]
fn raw_over_read() {
    let mut config = Config::new(Profile::Desktop, Channel::Unverified);
    config.size = SizePolicy::Large;
    let mut c = Client::new(config).unwrap();
    let mut hello = HELLO.to_vec();
    hello[18..22].copy_from_slice(&[16, 0, 16, 1]);
    feed(&mut c, &hello);
    let mut wire = vec![0, 0, 0, 1];
    wire.extend(rect(0, 0, 4096, 4097, 0));
    feed(&mut c, &wire);
    let mut row = [0; 16384];
    for _ in 0..4096 {
        assert!(feed(&mut c, &row).is_empty());
    }
    row[0] = 9;
    assert_eq!(feed(&mut c, &row)[0].drawn.len(), 1);
    assert_eq!(c.stats().black, 0);
    assert_eq!(c.frame().unwrap().pixel(0, 4096), Some([9, 0, 0, 255]));
}

#[test]
fn copy_overlap() {
    for (x, y) in [(0, 1), (2, 1), (1, 0), (1, 2)] {
        let mut c = start();
        let mut wire = vec![0, 0, 0, 2];
        wire.extend(rect(1, 1, 3, 3, 0));
        for n in 1..=9 {
            wire.extend([n, 0, 0, 0]);
        }
        wire.extend(rect(x, y, 3, 3, 1));
        wire.extend([0, 1, 0, 1]);
        assert_eq!(feed(&mut c, &wire)[0].drawn.len(), 2);
        assert_eq!(c.stats().copy, 1);
        let f = c.frame().unwrap();
        for i in 0..9 {
            let pixel = f.pixel(x + i % 3, y + i / 3);
            assert_eq!(pixel, Some([i as u8 + 1, 0, 0, 255]));
        }
    }
}

#[test]
fn bad_geometry() {
    for mut header in [rect(0, 0, 0, 1, 0), rect(65535, 0, 2, 1, 0), {
        let mut copy = rect(0, 0, 1, 1, 1);
        copy.extend([0, 64, 0, 0]);
        copy
    }] {
        let mut c = start();
        let mut wire = vec![0, 0, 0, 1];
        wire.append(&mut header);
        assert!(feed(&mut c, &wire).is_empty());
        assert_eq!(c.failure(), Some(Failure::Geometry));
        assert!(c.frame().is_none());
    }
}

#[test]
fn cursor_mask() {
    let mut c = start();
    let mut wire = vec![0, 0, 0, 1];
    wire.extend(rect(300, 200, 9, 2, -239));
    wire.extend([1, 2, 3, 4].repeat(18));
    wire.extend([128, 0, 0, 128]);
    assert!(feed(&mut c, &wire)[0].cursor_changed);
    let cursor = c.cursor().unwrap();
    assert_eq!((cursor.hotspot_x, cursor.hotspot_y), (300, 200));
    for (n, p) in cursor.pixels.as_chunks::<4>().0.iter().enumerate() {
        assert_eq!(*p, [1, 2, 3, if n == 0 || n == 17 { 255 } else { 0 }]);
    }
    assert!(c.frame().unwrap().damage.is_empty());
    let mut hide = vec![0, 0, 0, 1];
    hide.extend(rect(0, 0, 0, 0, -239));
    assert!(feed(&mut c, &hide)[0].cursor_changed);
    assert!(c.cursor().is_none());
    assert_eq!(c.stats().cursor, 2);
}

#[test]
fn cursor_bounds() {
    let mut c = start();
    let mut wire = vec![0, 0, 0, 1];
    wire.extend(rect(0, 0, 257, 0, -239));
    assert!(feed(&mut c, &wire).is_empty());
    assert_eq!(c.failure(), Some(Failure::Cursor));
}

#[test]
fn resize_rules() {
    let mut c = start();
    let mut wire = vec![0, 0, 0, 1];
    wire.extend(rect(3, 4, 5, 6, -223));
    let update = feed(&mut c, &wire);
    assert!(update[0].resized);
    assert!(update[0].drawn.is_empty());
    assert_eq!(c.server().unwrap().width, 5);
    assert_eq!(c.frame().unwrap().pixels.len(), 120);
    c.ack_damage();
    assert!(feed(&mut c, &wire)[0].resized);
    assert!(c.frame().unwrap().damage.is_empty());
    wire[3] = 2;
    wire.extend(rect(0, 0, 1, 1, -223));
    assert!(feed(&mut c, &wire).is_empty());
    assert_eq!(c.failure(), Some(Failure::RepeatedResize));
}

#[test]
fn work_limit() {
    let mut c = start();
    let mut wire = vec![0, 0, 0, 5];
    for _ in 0..5 {
        wire.extend(rect(0, 0, 64, 32, 1));
        wire.extend([0; 4]);
    }
    assert!(feed(&mut c, &wire).is_empty());
    assert_eq!(c.stats().copy, 4);
    assert_eq!(c.failure(), Some(Failure::Work));
}
