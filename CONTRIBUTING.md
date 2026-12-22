# Contributing

This crate is written from RFC 6143 and our own measurements; code from GPL clients is not accepted.

- Send only what you wrote yourself, from a public specification or your own measurements. Say which.
- Don't port from another VNC client, whatever its licence, and don't name one as the source of a fact.
- What no public specification describes belongs in an `Extension`, in a crate of its own.
- A recording must be made up or blank: nobody's screen, name, address or password.
- A change comes with a test that fails without it.
- `cargo fmt`, `cargo clippy --all-targets -- -D warnings` and `cargo test` must pass.
