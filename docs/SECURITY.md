# Security: what was checked, what is still open

A paired phone controls the laptop completely. This was checked by the session
that wrote the code. **An independent review is still needed before any release.**

## In place
- TLS 1.3 only, certificates on both sides. The phone pins the laptop's
  certificate from the QR code; the laptop admits only paired certificates.
- 128-bit pairing code, 2 minutes, single use.
- Before pairing is checked: 4 KiB and 10 s at most; 2 connections per address
  and 32 in all, the oldest making way for the newest. Through the relay it is 8
  per address, since a phone's connections all come at once, and 32 in all of its
  own, so neither side can push the other's connections out.
- The person at the laptop can pair, list, see who is connected and remove a
  phone through a socket only their user can open. Removing closes its
  connections. Notifications (where `notify-send` works) show pairing,
  connecting and the mic going on and off.
- Laptop key and phone list are readable by their owner only.
- Silent phones are dropped (5 s when a button or modifier is held) and what
  they held is let go. The phone drops the link rather than lose a release.
- Text from the network is escaped and rate-limited before it is logged.
- Stopping the server, or starting it after it was killed, puts the laptop's
  default microphone back, and the same for the speakers.
- While a paired phone plays the sound, everything the laptop plays goes to it
  and the laptop is silent. A notification says so.

## Unlock after a restart
Off until set up in the laptop app, which asks for the password once.

- `backseat-unlock` is the only part that runs as root. It is copied to a folder
  only root can write, and its systemd unit has no network, no home folders, one
  capability and one device (`/dev/uinput`).
- Its socket takes one user (file mode and the caller's id). It types only when
  the active session on `seat0` is a login screen, only characters of a US
  keyboard, and takes 5 tries in 10 minutes. It logs the outcome, never the text.
- The password goes from the phone inside the same TLS connection as everything
  else and is not stored on either side. A paired phone alone cannot unlock: the
  password has to be typed on it.
- Before login the background part offers nothing but this: no screen, keys,
  clipboard, mic or sound.
- Anything running as that user can send the helper guesses while the login
  screen is up.
- Not tried on a real login screen.

## Unlock after a restart
Off until set up in the laptop app, which asks for the password once.

- `backseat-unlock` is the only part that runs as root. It is copied to a folder
  only root can write, and its systemd unit has no network, no home folders, one
  capability and one device (`/dev/uinput`).
- Its socket takes one user (file mode and the caller's id). It types only when
  the active session on `seat0` is a login screen, only characters of a US
  keyboard, and takes 5 tries in 10 minutes. It logs the outcome, never the text.
- The password goes from the phone inside the same TLS connection as everything
  else and is not stored on either side. A paired phone alone cannot unlock: the
  password has to be typed on it.
- Before login the background part offers nothing but this: no screen, keys,
  clipboard, mic or sound.
- Anything running as that user can send the helper guesses while the login
  screen is up.
- Not tried on a real login screen.

## The laptop window
- It loads only its own files, under a strict content policy, and has only its
  own commands: pairing code, phone list and removal, background on or off,
  updates, the two below, and "Use it away from home". Phone names are shown
  as plain text.
- "Use it away from home" reads the server list Underpass keeps for other apps
  (`vortexmc-apps/underpass-servers.json` in the user's data folder): names and
  addresses, shown as plain text. It only fills in the address field.
- Two things ask for the password (`pkexec`), only when pressed: opening the
  firewall (ufw or firewalld, port 47810, home network addresses only) and
  installing missing sound tools. Both run fixed text.
- Updates must carry the release key's signature for the offered version.

## Open
- By default the server listens on every network the laptop joins
  (`PHONE_REMOTE_LISTEN` limits it). The app should offer chosen networks.
- A crowd of strangers on many addresses can still make connecting harder.
- Anyone who can photograph the QR code within its 2 minutes can pair.
- A paired phone controls everything, including typing at the lock screen.
- While connected, everything copied on the laptop goes to the phone, except
  what a password manager marks as secret. Not all of them do.
- The phone app's part is not built: see "Rules for the app".
- The relay is new and, like the rest, has had no independent review.
- A removed phone still has the relay key: it can reach the relay and make the
  laptop dial, though the laptop refuses it. "Set up again" shuts it out there
  too (see below).
- The QR code holds the relay address and the phone's relay key, so a photo of it
  taken within its 2 minutes can now be used from anywhere.
- The relay's own lines are not encrypted. Someone on the path, or on the server,
  can see who connects when and how much, and can cut or take over connections.
  They cannot read or change what is inside.
- Someone with many addresses can fill the relay and keep the phone out.

## The relay
It pipes bytes. The phone's TLS runs end to end with the laptop, with the same
pinned certificates as at home, so the relay and its server cannot see the
screen, keys, clipboard or sound, and cannot act as either side. A stolen relay
key lets someone reach the laptop as any stranger on the home network could:
pairing is still needed.

- Each connection proves a key over a fresh nonce; keys are never sent over it.
  The server holds the laptop's key, the phone only one made from it.
- Limits on unproven, waiting and open connections, and on time to authenticate
  and idle time. It logs no addresses and no keys.
- The relay key is in `relay.json` (owner only) on the laptop and in the key file
  on the server, which should be readable only by the user the relay runs as.
  Run it as a user of its own, never root.
- Turning the relay off or changing it on the laptop ends the connections that
  came through it.

## Setting up the relay over SSH
"Use it away from home" logs in to the owner's server and runs
`src-tauri/src/away/install.sh` (or `remove.sh`) as root.

- The password is used for the SSH login and written to `sudo`'s standard input.
  It is never stored, logged or put on a command line. The same goes for the
  relay key, which is sent over standard input into a folder only that login can
  read.
- The server's host key is remembered in `relay_known_hosts` (owner only) the
  first time and a different one is refused. The first time is taken on trust.
- On the server the relay runs as its own `backseat-relay` user in a sandboxed
  systemd unit. The key file is readable by that user only (and root).
- Every "Set up again" makes a new relay key, so the relay then refuses a
  removed phone and an old QR code. A paired phone learns the new key when it
  next connects to the laptop on the home network (at once if it is connected
  there); until then it cannot get in from away. A phone that can no longer find
  the laptop at home has to be paired again.
- A setup that fails on the server puts the earlier relay back and restarts it.
- If this laptop cannot reach the new relay at its public address, the setting is
  saved all the same, with a note to test from mobile data. Something else
  answering there is refused.
- One port is opened in ufw or firewalld if one is on (47811, or the next free
  one up to 47820), and closed again on removal. A hosting provider's firewall
  is not touched.
- The relay programs ship inside the AppImage. Updating the app does not update
  the server: "Set up again" does.
- Not tried: the aarch64 relay on a real machine, firewalld, and servers other
  than Ubuntu 24.04.

To try the whole thing against a throwaway server:
`scripts/build-relay.sh /tmp/relay`, then
`BACKSEAT_RELAY_DIR=/tmp/relay BACKSEAT_E2E=host,22,user,password,keys-folder
cargo test -p backseat -- --ignored`.

## Rules for the app
- No lock of the app's own, at the owner's wish: whoever holds the unlocked
  phone controls the laptop. The phone's screen lock is the only guard.
- After 5 minutes away, close the whole `Session`, so no clipboard or sound
  arrives and no mic runs.
- Make the phone's key in the Android Keystore, not exportable. Keep pairing
  data out of backups.
- Stop the mic when the app leaves the screen, or show a lasting notification.
- Do not register `phoneremote://` as a link others can open; pair from the
  app's own scanner and show the laptop's name.
- Mark clipboard text from the laptop as sensitive. Set `FLAG_SECURE`.
- Let go of held keys in the UI on `State.Lost`.
