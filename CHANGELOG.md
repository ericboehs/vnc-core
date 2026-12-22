# Changelog

## 0.2.0 (unreleased)

- The extended clipboard, off unless `Config::extended_clipboard` is set: UTF-8 text both ways, with
  `Client::offer_text`. `Config` has a new field and `InputError` a new case, `TooLong`.
- `Config`, `Profile`, `SizePolicy`, `Input`, `InputError`, `Part` and `Next` are `#[non_exhaustive]`:
  make a `Config` with `Config::new`, and give a `match` on the others a wildcard arm.
- Extensions can accept unadvertised encodings and opt into payload-only accounting for a leading two-byte length. Both options default off.

## 0.1.0

The first public version.

- RFB 3.8 with no login or a VNC password; ZRLE, CopyRect and Raw; the pointer's shape and changes of
  the screen's size; keys, pointer and pasted text.
- Three levels of `Channel`; a login is refused on a channel that isn't good enough for it.
- `Extension`: login types, messages and encodings from another crate.
