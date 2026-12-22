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
| `interest.rs` | Update requests | §7.5.3; timing is our own |
| `frame.rs`, `crop.rs` | Picture, damage, monitor cropping | Our own geometry, not a wire format |
| `extension.rs`, `lib.rs` | Extension interface, channel requirements and resource limits | Our own policy |
| `zrle.rs`, `Extension::holds_dark_echo` | Suppress one almost black redraw | Our own observation on a Mac, below |

On display wake we saw a Mac send an almost black ZRLE rectangle over a picture it had just
sent, causing a black flash. Our workaround is off unless an extension requests it. For the
same bounds as the previous non-dark ZRLE rectangle, we skip one redraw if it covers at least
1,000,000 pixels and at least 95% are black. These thresholds are our choices, not RFB rules.
`tests/extension.rs` checks the same pair of rectangles with the workaround on and off.
