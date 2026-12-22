# Fixtures

Bytes from a server unless the table says otherwise. The recordings come from Xtigervnc, run as a
separate program in a throwaway virtual machine; only what it sent was kept.

| file | origin | what it shows |
|---|---|---|
| `handshake.bin` | recorded: 64x32, no login, desktop name `xvnc` | no picture |
| `replies.bin` | what this client answers to `handshake.bin`; the recorded server accepted it | no picture |
| `blank-raw.bin` | recorded: that server's first full update, in Raw | an empty, black screen |
| `xterm-raw.bin` | recorded: the first full update of a 200x120 screen, in Raw | an xterm with yellow text on blue: `hello world 123` and the output of `ls /` |
| `xterm-zrle.bin` | recorded: the same screen, in ZRLE | the same, pixel for pixel |
| `made-raw.bin` | made by hand | a colour gradient, 64x32 |
| `made-copyrect.bin` | made by hand, to follow `made-raw.bin` | the gradient's right half copied to the left, and a square of it in the middle |
| `made-cut-text.bin` | made by hand | no picture: the pasted text `hello` |
| `golden.json` | written by a second decoder of ours, in Swift | what each case must send, report and draw; pictures as SHA-256 |

The case `made-zrle` has no file: `tests/common/mod.rs` builds it, with one tile of every kind.

## Recording another one

Use a server on an empty screen in a throwaway machine, for example:

```sh
Xvnc :9 -SecurityTypes None -localhost=1 -depth 24 -geometry 200x120 -desktop xvnc
```

Send the messages in `replies.bin`, with only the encoding you want in SetEncodings, and save what the
server sends from the first FramebufferUpdate (message type 0) on. Look at the picture before you add it.
