# Phone and laptop protocol (version 1)

TLS 1.3 with a certificate on both sides, over any byte stream. Today the stream
is a TCP connection on the home network (port 47810).

## Pairing
The laptop shows `phoneremote://pair?v=1&fp=<sha256 of its certificate>&code=<one-time>&at=<host:port,...>`.
The phone trusts only that certificate and sends `code` in its first `hello`.
The laptop then remembers the phone's certificate. The code lasts 2 minutes,
works once, and 5 wrong guesses cancel it.

## Frames
`kind (1 byte) | length (4 bytes, big-endian) | body`
1 = JSON message, 2 = sound (s16le 48 kHz; mono from the phone, stereo from the laptop), 3 = video (1 byte key flag, then one H.264 Annex B access unit).

## Connections
Each starts with `{"t":"hello","version":1,"role":R,"name":...,"pair":...}` and gets `welcome` or `refused` (`version`, `not_paired`).

| role | what | must send |
|---|---|---|
| `control` | input, clipboard, actions | a `ping` at least every 15 s, every 5 s while something is held |
| `screen` | laptop sends `screen {width,height}`, then video, and a `pong` for each ping | a `ping` at least every 15 s |
| `sound` | laptop sends what it plays; a `pong` for each ping; the laptop's output is the phone while connected; a newer sound connection replaces it | a `ping` at least every 15 s |
| `mic` | phone sends sound; the mic exists while connected; a newer mic connection replaces it | sound at least every 5 s |

## Control messages
From the phone: `point {x,y}` (0..1), `move {dx,dy}`, `button {button,down}`,
`scroll {dx,dy}`, `text {text}`, `key {key,mods}`, `modifiers {mods}` (held until
changed; 1 Shift, 2 Ctrl, 4 Alt, 8 Super), `clipboard {text}`, `window_at`,
`action {action}` (`volume_up`, `volume_down`, `volume_mute`, `play_pause`,
`lock`, `scratch`, `workspace_next`, `workspace_previous`), `ping {id}`.

From the laptop: `clipboard {text}`, `window {x,y,width,height}`, `pong {id}`.

Key names: `enter`, `backspace`, `tab`, `escape`, `delete`, `insert`, `home`,
`end`, `page_up`, `page_down`, `up`, `down`, `left`, `right`, `f1`..`f12`,
`print`, `menu`, `play_pause`, `shift`, `ctrl`, `alt`, `super`, or one character.

Everything held is let go when the control connection ends.
