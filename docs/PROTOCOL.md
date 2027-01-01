# Phone and laptop protocol (version 1)

TLS 1.3 with a certificate on both sides, over any byte stream: a TCP connection
on the home network (port 47810), or from away one piped through the relay.

## Pairing
The laptop shows `phoneremote://pair?v=1&fp=<sha256 of its certificate>&code=<one-time>&at=<host:port,...>`.
With a relay set up it also has `&relay=<host:port>&rk=<the phone's relay key>`.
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
Right after `welcome` the laptop sends `relay {host,port,key}`, the way to it
from away, or `relay` with no fields when none is set up. It sends it again to a
phone connected at home when that changes. A phone paired at home
learns the relay this way. `key` is the phone's relay key.

Before anyone has logged in the laptop then sends `locked`. The phone answers
with `unlock {password}` and gets `unlocked`, with `problem` (words for the
person) when nothing was typed. No other control does anything, and the other
roles fail. At login the laptop's service starts again and the phone reconnects.

Before anyone has logged in the laptop then sends `locked`. The phone answers
with `unlock {password}` and gets `unlocked`, with `problem` (words for the
person) when nothing was typed. No other control does anything, and the other
roles fail. At login the laptop's service starts again and the phone reconnects.

From the phone: `point {x,y}` (0..1), `move {dx,dy}`, `button {button,down}`,
`scroll {dx,dy}`, `text {text}`, `key {key,mods}`, `modifiers {mods}` (held until
changed; 1 Shift, 2 Ctrl, 4 Alt, 8 Super), `clipboard {text}`, `window_at`,
`action {action}` (`volume_up`, `volume_down`, `volume_mute`, `play_pause`,
`lock`, `log_out`, `sleep`, `scratch`, `workspace_next`, `workspace_previous`), `ping {id}`.

From the laptop: `clipboard {text}`, `window {x,y,width,height}`, `pong {id}`.

Key names: `enter`, `backspace`, `tab`, `escape`, `delete`, `insert`, `home`,
`end`, `page_up`, `page_down`, `up`, `down`, `left`, `right`, `f1`..`f12`,
`print`, `menu`, `play_pause`, `shift`, `ctrl`, `alt`, `super`, or one character.

Everything held is let go when the control connection ends.

## The relay
`backseat-relay --port 47811 --key-file PATH` runs on a server of the owner's.
The key file holds the laptop's relay key, 64 hex characters. A static binary:
`cargo build --release -p backseat-relay --target x86_64-unknown-linux-musl`.
The laptop keeps `relay.json` (`{"host":..,"port":..,"key":..}`, mode 0600) next
to its other keys and reads it again when sent the local command `relay`.

Keys: `hostKey` is 32 random bytes the laptop makes; the laptop and relay hold
it. `phoneKey = HMAC-SHA256(hostKey, "phone-key")`; the phone holds only that.
The HMAC keys are the 32 raw bytes. The messages are ASCII: the word, then the
nonce as its 32 hex characters, then for `data` the id, with nothing between.

TCP, ASCII lines ending `\n`, at most 256 bytes, hex in lowercase.

1. relay: `BSR1 <nonce>`, 16 random bytes, new for each connection.
2. The client answers with one of:
   - `laptop <HMAC(hostKey, "laptop"+nonce)>`: the control connection. Relay: `ok`.
   - `phone <HMAC(phoneKey, "phone"+nonce)>`
   - `data <id> <HMAC(hostKey, "data"+nonce+id)>`
3. For a phone the relay sends `open <id> <phone's IP>` on the control
   connection. The laptop dials again and sends `data`. The relay writes `ok` to
   both and pipes bytes both ways; the phone starts TLS after `ok`. With no
   laptop, or no data connection within 8 s, the phone gets `away`.
4. The relay sends `ping` on the control connection every 20 s and the laptop
   answers `pong`. Either drops it after 60 s of silence. A newer laptop replaces
   the old one.

Wrong proofs are closed without a word. 5 s to authenticate; 128 unproven
connections, 8 per address (per /64 for IPv6); 16 phones waiting; 32 open pipes;
a pipe with no bytes for 60 s is closed.

Test vector: `hostKey` = 32 bytes of `0x01`;
`phoneKey` = `950fe0c0bec2efedfb96eeb922189c09a7078c4cb5f6142f446025d6455520eb`;
for the nonce `abababababababababababababababab` the phone sends
`66ab721777a602ca835538578a85adb6580d5689d441e5735f4a2d6c08c67295`.

Through the relay the screen is sent at up to 15 pictures a second and 2.5
Mbit/s (at home 30 and 25). Sound is uncompressed on both paths, about 1.5
Mbit/s from the laptop.
