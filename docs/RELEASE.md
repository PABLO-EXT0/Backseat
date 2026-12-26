# Releasing

Nothing reaches the update feed until the `publish` job is approved.

1. Merge into `main` and wait for **Backseat CI** to be green there.
2. **Actions, Backseat release, Run workflow**, branch `main`, tick **Publish to the update feed**.
3. Read what changed since the last release, `.github/` above all, then approve **Review deployments**.

The run makes the release `backseat-v<version>` with the signed APK and the laptop side, and writes
`latest.json` to the `feed` branch. The first release takes the version in `android/app/build.gradle.kts`;
later ones add one to the last number.

The `release` environment holds `TAURI_SIGNING_PRIVATE_KEY` and its password, the four
`ANDROID_KEY*` secrets and `FEED_DEPLOY_KEY`. `.github/scripts/sign-release.sh` pins the APK certificate:
installed copies can't update to any other.

## Installing the laptop side

Orbit installs it, or download `Backseat-<version>-linux-x86_64.AppImage` and open it. The app copies
itself to `~/.local/share/backseat/`, adds its menu entry and the background service (`--setup` does
the same with no window) and updates itself from the feed. A 0.1.0 script install is replaced;
paired phones are kept.
