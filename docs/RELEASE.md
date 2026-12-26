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

Unpack `backseat-laptop-<version>-linux-x86_64.tar.gz` and run `backseat/install.sh`. It installs what
is missing (ffmpeg, PipeWire's tools), starts Backseat at every login and adds "Backseat: pair a
phone" to the app menu. It does not update itself: run the newer download's `install.sh`.
