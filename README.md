# Backseat

See and control your Linux laptop from your Android phone, hear the laptop's sound on it, and use it as the laptop's microphone.
Swipe right on the shortcut keys to lock it, log it out or put it to sleep. The app asks for no fingerprint or PIN of its own.

- `laptop/`: the laptop side (Rust), for wlroots-style Wayland desktops such as Hyprland and Sway.
- `android/`: the phone app. `android-link/` is its side of the link, plain Kotlin.
- `relay/`: the small relay for reaching the laptop from away.
- `src-tauri/`, `ui/`: the laptop app, one AppImage with ffmpeg and the relay inside. It sets itself up.
  Closing its window keeps it in the tray, and the phone's connection runs in the background either way.
  On Hyprland it opens in the Scratch workspace when you log in.
- `unlock/`: the small root service behind "Unlock after a restart", which types the password your
  phone sends into the login screen.
- `unlock/`: the small root service behind "Unlock after a restart", which types the password your
  phone sends into the login screen.
- `scripts/`: fetching that ffmpeg, building the relay and the AppImage. `docs/`: protocol, security and releasing.

```sh
scripts/fetch-ffmpeg.sh                     # once: the app's build looks for it
cargo test --workspace                      # needs libpipewire-0.3-dev libclang-dev libwebkit2gtk-4.1-dev
cargo run -p phone-remote-host              # the server alone; type pair, list, status or remove
npm ci --prefix .github/release && scripts/build-appimage.sh 0.0.1 Backseat.AppImage
gradle -p android-link test                 # Gradle 9.9, JDK 21
gradle -p android :app:assembleDebug
tools/e2e.sh                                # phone code against laptop side, inside a Sway session
```

## Away from home

In the laptop app open "Use it away from home", enter your server's address, SSH port, user and
password (or leave it empty to use your SSH key) and press "Set it up". The server needs Linux with
systemd, on x86_64 or aarch64. Phones learn the server the next time they connect at home.
With Underpass on the same laptop, its servers are listed there: pick one and type only the login.

Not done: the webcam, more than one screen.

Licensed under GPL-3.0; see [LICENSE](LICENSE).
