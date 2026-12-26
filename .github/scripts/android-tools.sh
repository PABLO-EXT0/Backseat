#!/usr/bin/env bash
# Puts Gradle (there is no wrapper, so it is pinned by checksum) and the SDK parts on the runner.
set -euo pipefail
curl -sSfL -o "$RUNNER_TEMP/gradle.zip" https://services.gradle.org/distributions/gradle-9.9.4-bin.zip
echo "b2e9488498a2495d12f499d55c9a16fc48b1961ef051d384e13276e333de9f9b  $RUNNER_TEMP/gradle.zip" | sha256sum -c
unzip -qo "$RUNNER_TEMP/gradle.zip" -d "$RUNNER_TEMP"
echo "$RUNNER_TEMP/gradle-9.9.4/bin" >>"$GITHUB_PATH"
SDKMANAGER=$(find "$ANDROID_HOME/cmdline-tools" -name sdkmanager -type f | sort -V | tail -n 1)
yes | "$SDKMANAGER" --licenses >/dev/null 2>&1 || true
"$SDKMANAGER" "platforms;android-36" "build-tools;36.0.0" >/dev/null
