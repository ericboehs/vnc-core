# Security

Please report a fault privately: on GitHub, open this repository's **Security** tab and choose
**Report a vulnerability**. Don't open a public issue for it.

Say what a server or a caller has to do, and what happens then. The bytes that cause it are the best
report; make sure a recording doesn't show anything private.

These count as faults:

- bytes from a server that cause a panic, an endless loop, or far more memory or work than the limits allow;
- a login that is sent over a channel the rules in the [README](README.md#safety-rules) don't allow;
- a password, a packet or a server's text that ends up in an error or stays in memory after use.

The latest version gets the fix.
