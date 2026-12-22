# ![vnc-core: pure Rust VNC client core](https://raw.githubusercontent.com/ericboehs/vnc-core/main/docs/images/banner.png)

The core of a VNC client in Rust, without any I/O of its own. You give it the bytes a server sent; it
gives you the bytes to send back and a picture of the screen. Sockets, threads, timeouts and drawing
stay yours, so the same core runs in a command line tool, on a phone or in a test.

It is written from RFC 6143 and our own measurements; code from GPL clients is not accepted.

It was written for Botsun, an app for talking to coding agents, and for [Wrangle](https://github.com/ericboehs/wrangle).

## Example

This connects to a VNC server on this computer, waits for the first picture and prints its size and
the colour of its first pixel.

```rust,no_run
use std::io::{Read, Write};
use std::net::TcpStream;
use vnc_core::{Action, Channel, Client, Config, Event, Profile};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut socket = TcpStream::connect("127.0.0.1:5900")?;
    let mut client = Client::new(Config::new(Profile::Desktop, Channel::Unverified))?;
    let mut buffer = [0; 65536];
    let (mut start, mut end) = (0, 0);
    loop {
        let step = client.advance(&buffer[start..end]);
        start += step.consumed;
        match step.action {
            Action::NeedInput => {
                end = socket.read(&mut buffer)?;
                start = 0;
                if end == 0 {
                    return Err(client.eof().into());
                }
            }
            Action::Yield => (),
            Action::Send(packet) => socket.write_all(packet.as_ref())?,
            Action::Event(Event::Update(_)) => {
                if let Some(frame) = client.frame() {
                    let size = frame.bounds;
                    println!("{} x {}: {:?}", size.width, size.height, frame.pixel(0, 0));
                    return Ok(());
                }
            }
            Action::Event(_) => (),
            Action::Closed(failure) => return Err(failure.into()),
        }
    }
}
```

To log in with a VNC password, use `Profile::VncPassword` and say what carries the bytes, for example
`Channel::LocalTrusted` for an SSH tunnel. After `Event::Ready`, `client.input(...)` makes the bytes
for keys, the pointer and pasted text.

## What it supports

| | |
|---|---|
| Version | RFB 3.8 |
| Login | none, VNC password |
| Pictures | ZRLE, CopyRect, Raw, in 32-bit colour |
| Pointer and size | Cursor and DesktopSize pseudo-encodings |
| Messages | bell, pasted text in both directions (Latin-1) |
| Extended clipboard | UTF-8 text both ways, up to 256 KiB; off unless `Config::extended_clipboard` is set |
| Also | asking for a part of the screen, cropping to one monitor, a list of what changed |

It doesn't support:

- RFB 3.3 and 3.7, and servers that offer only another login (TLS, VeNCrypt, Apple's and others).
- Tight, Hextile, RRE, TRLE and colour maps. A server must send Raw to a client that knows nothing
  else, so this costs speed, not a picture.
- Reading the refusal reason when security type 1 (no login) fails. The core stops at the
  SecurityResult code instead (RFC 6143 §7.1.3).
- Converting line endings for ClientCutText. Carriage returns pass through unchanged; give
  `Input::CutText` LF-only text to comply with RFC 6143 §7.5.6.
- Keeping the old picture when the screen changes size: it starts black and is asked for again.
- Encryption. Bring your own channel.

An [`Extension`](src/extension.rs) can add login types, messages and encodings from a crate of its own.
Only `encodings()` adds requests to SetEncodings. `receive_only_encodings()` accepts additional
codes without advertising them. Built-in encodings always take precedence. By default every read
and skip counts toward the shared 4 MiB per-update budget. For codes with `has_u16_length_prefix`,
only a `Next::Read(2)` returned by the rectangle's very first step is exempt.

## Safety rules

**A login needs a channel that deserves it.** VNC's password check is weak, and everything after it is
sent in the clear. So you say what carries the bytes, and the core refuses to start if that isn't enough.
It can't check your claim.

| `Channel` | means | allows |
|---|---|---|
| `Unverified` (the default) | nothing is known | no login |
| `LocalTrusted` | loopback, an SSH tunnel, or a VM on this machine; the caller vouches for it | also a VNC password |
| `VerifiedEncrypted` | encrypted, with the server's identity checked | also an extension's login |

**Extensions are trusted code.** Before the server accepts the security type, an extension can send
only replies in its own selected login exchange. Only the core emits `Event::Ready`. After a successful
SecurityResult, even with no login, an extension can send arbitrary bytes in a greeting or message
reply. Its `channel()` must cover those bytes too; it can raise the profile's minimum, never lower it.

**A server isn't trusted.**

- There is no `unsafe` code, and the crate is linted against indexing, unchecked arithmetic and panics.
- Every length is checked before memory is set aside, and every step does a bounded amount of work.
- The first fault ends the connection for good and drops the picture and the login.
- Logins and packets are overwritten when dropped, and have no `Debug`.

## How it is tested

Recordings of a real server are replayed whole, byte by byte, and split at every position; each must give
the same picture and the same answers, which a second decoder of ours, in Swift, wrote down. Built
messages cover what a recording can't: every kind of ZRLE tile, damaged and oversized data, floods, and a
thousand random mutations. [`tests/fixtures`](tests/fixtures/README.md) says where each file comes from.

```sh
cargo test
```

## Licence

MIT, see [LICENSE](./LICENSE). A test checks that every dependency has a licence that allows use in a
closed, sold app; those licences ask you to pass on their notices.
