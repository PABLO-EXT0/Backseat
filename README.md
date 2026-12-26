# Backseat

See and control your Linux laptop from your Android phone, hear the laptop's sound on it, and use it as the laptop's microphone.

- `laptop/`: the laptop side (Rust), for wlroots-style Wayland desktops such as Hyprland and Sway.
- `android/`: the phone app. `android-link/` is its side of the link, plain Kotlin.
- `src-tauri/`, `ui/`: the laptop app, one AppImage with ffmpeg inside. It sets itself up.
- `scripts/`: fetching that ffmpeg and building the AppImage. `docs/`: protocol, security and releasing.

```sh
scripts/fetch-ffmpeg.sh                     # once: the app's build looks for it
cargo test --workspace                      # needs libpipewire-0.3-dev libclang-dev libwebkit2gtk-4.1-dev
cargo run -p phone-remote-host              # the server alone; type pair, list, status or remove
npm ci --prefix .github/release && scripts/build-appimage.sh 0.0.1 Backseat.AppImage
gradle -p android-link test                 # Gradle 9.9, JDK 21
gradle -p android :app:assembleDebug
tools/e2e.sh                                # phone code against laptop side, inside a Sway session
```

Not done: connecting away from home, the webcam, more than one screen.

Licensed under GPL-3.0; see [LICENSE](LICENSE).
