# Security

Please report a fault privately: on GitHub, open this repository's **Security** tab and choose
**Report a vulnerability**, or email eric@boehs.com. Don't open a public issue for it.

Say what a server or a caller has to do, and what happens then. The bytes that cause it are the best
report; make sure a recording doesn't show anything private.

These count as faults:

- bytes from a server that cause a panic, an endless loop, or far more memory or work than the limits allow;
- a login that is sent over a channel the rules in the [README](README.md#safety-rules) don't allow;
- a password, packet contents or server text appearing in a core error;
- the core failing to wipe its VNC password or outgoing packet buffers on drop.

Extensions must wipe their own login data. Server text uses ordinary memory, not wiped buffers.
The desktop name and refusal reason can still be read after the connection closes.

The latest version gets the fix.
