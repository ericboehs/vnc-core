# Contributing

This crate is written from RFC 6143 and our own measurements; code from GPL clients is not accepted.

- Send only what you wrote yourself, from a public specification or your own measurements.
  Cite the section or record what you measured and how in [PROTOCOL.md](PROTOCOL.md).
- Don't port from another VNC client, whatever its licence, and don't name one as the source of a fact.
- Keep vendor-specific protocol additions in a separate `Extension` crate. A measured workaround
  in the core must be documented and opt-in, like `holds_dark_echo`.
- A recording must be made up or blank: nobody's screen, name, address or password.
- A change comes with a test that fails without it.
- `cargo fmt`, `cargo clippy --all-targets -- -D warnings` and `cargo test` must pass.
