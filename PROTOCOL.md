# Protocol sources

Section numbers refer to [RFC 6143](https://www.rfc-editor.org/rfc/rfc6143). See the
[README](README.md#what-it-supports) for limits and deviations.

| File in `src/` | Behaviour | Source |
|---|---|---|
| `handshake.rs` | RFB 3.8, security types, SecurityResult, ClientInit, ServerInit | §§7.1, 7.2.1, 7.3 |
| `handshake.rs` | SetPixelFormat, SetEncodings, first update request | §§7.4, 7.5.1–7.5.3 |
| `auth.rs` | VNC password and reversed key bits | §7.2.2 and [verified erratum 4951](https://www.rfc-editor.org/errata/eid4951) |
| `update.rs` | FramebufferUpdate, Raw, CopyRect | §§7.6.1, 7.7.1, 7.7.2 |
| `zrle.rs`, `tile.rs` | ZRLE and tile formats | §§7.7.6, 7.7.5; RFCs 1950 and 1951 via `flate2` |
| `pseudo.rs` | Cursor, DesktopSize | §§7.8.1, 7.8.2 |
| `messages.rs` | Colour map, bell, ServerCutText | §§7.6.2–7.6.4 |
| `input.rs` | KeyEvent, PointerEvent, ClientCutText | §§7.5.4–7.5.6; X11 `keysymdef.h` for CapsLock and Super |
| `clipboard.rs` | Extended clipboard: caps, request, peek, notify, provide | [Community RFB specification](https://github.com/rfbproto/rfbproto/blob/3e750973cfce804d2885e6c44127dc5727f1a211/rfbproto.rst#extended-clipboard-pseudo-encoding), "Extended Clipboard Pseudo-Encoding"; limits and choices are our own, below |
| `interest.rs` | Update requests | §7.5.3; timing is our own |
| `frame.rs`, `crop.rs` | Picture, damage, monitor cropping | Our own geometry, not a wire format |
| `extension.rs`, `lib.rs` | Extension interface, channel requirements and resource limits | Our own policy |
| `zrle.rs`, `Extension::holds_dark_echo` | Suppress one almost black redraw | Our own observation on a Mac, below |

With the extended clipboard, a message from the server may be 256 KiB and its text 256 KiB. We
advertise a size of 0, as the specification recommends, so the server announces new text and we
ask for it. We read a `provide` only as far as the text it declares, so its zlib stream need not
be finished. We choose to accept a missing trailing NUL and replace invalid UTF-8 with U+FFFD.
A message without `caps` that names several actions or a reserved action is ignored.

On a Mac's Screen Sharing (macOS 27 in a virtual machine, 2026-12-22, logged in with Apple's
security type 30) we saw no extended clipboard `caps`, and a ClientCutText with Latin-1 text left
the Mac's clipboard empty instead of setting it. The core doesn't work around this: a caller may
want not to send cut text to a Mac at all.

On display wake we saw a Mac send an almost black ZRLE rectangle over a picture it had just
sent, causing a black flash. Our workaround is off unless an extension requests it. For the
same bounds as the previous non-dark ZRLE rectangle, we skip one redraw if it covers at least
1,000,000 pixels and at least 95% are black. These thresholds are our choices, not RFB rules.
`tests/extension.rs` checks the same pair of rectangles with the workaround on and off.
