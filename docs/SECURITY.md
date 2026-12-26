# Security: what was checked, what is still open

A paired phone controls the laptop completely. This was checked by the session
that wrote the code. **An independent review is still needed before any release.**

## In place
- TLS 1.3 only, certificates on both sides. The phone pins the laptop's
  certificate from the QR code; the laptop admits only paired certificates.
- 128-bit pairing code, 2 minutes, single use.
- Before pairing is checked: 4 KiB and 10 s at most; 2 connections per address
  and 32 in all, the oldest making way for the newest.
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

## The laptop window
- It loads only its own files, under a strict content policy, and has only its
  own commands: pairing code, phone list and removal, background on or off,
  updates, and the two below. Phone names are shown as plain text.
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
- The relay is not built, so it is not reviewed.

## Rules for the app
- Ask for the fingerprint after 5 minutes away. While locked, close the whole
  `Session`, so no clipboard or sound arrives and no mic runs.
- Make the phone's key in the Android Keystore, not exportable. Keep pairing
  data out of backups.
- Stop the mic when the app leaves the screen, or show a lasting notification.
- Do not register `phoneremote://` as a link others can open; pair from the
  app's own scanner and show the laptop's name.
- Mark clipboard text from the laptop as sensitive. Set `FLAG_SECURE`.
- Let go of held keys in the UI on `State.Lost`.
