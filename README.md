# Backseat

See and control your Linux laptop from your Android phone, and use the phone as the laptop's microphone.

- `laptop/`: the laptop side (Rust), for wlroots-style Wayland desktops such as Hyprland and Sway.
- `android/`: the phone app. `android-link/` is its side of the link, plain Kotlin.
- `packaging/`: what the laptop download holds. `docs/`: protocol, security and releasing.

```sh
cargo test                                  # needs libpipewire-0.3-dev libclang-dev pkg-config
cargo run                                   # the server; type pair, list, status or remove
gradle -p android-link test                 # Gradle 9.9, JDK 21
gradle -p android :app:assembleDebug
tools/e2e.sh                                # phone code against laptop side, inside a Sway session
```

Not done: connecting away from home, the webcam, a window for the laptop side, more than one screen.

Licensed under GPL-3.0; see [LICENSE](LICENSE).
