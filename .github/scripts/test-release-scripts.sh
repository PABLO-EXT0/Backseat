#!/usr/bin/env bash
# Runs the release's collecting, signing check and feed writing on made-up
# packages with a throwaway key. Publishes nothing.
# Needs `npm ci` to have run at the repository root, and jq.
set -euo pipefail

HERE=$(cd "$(dirname "$0")" && pwd)
ROOT=$(cd "$HERE/../.." && pwd)
WORK=$(mktemp -d)
trap 'rm -rf "$WORK"' EXIT
export RELEASE_VERSION=1.2.3 REPO=owner/repo NOTES="- a note"
PIN=f38b588d94399954b39092a604fd935d4b34ae6a191667bf2ea63402320b21ca
LAPTOP_NAME=backseat-laptop-1.2.3-linux-x86_64.tar.gz
APK_NAME=Backseat-1.2.3-android-arm64.apk

mkdir -p "$WORK/in/linux-artifacts" "$WORK/in/android-artifacts"
for f in "linux-artifacts/$LAPTOP_NAME" "android-artifacts/$APK_NAME"; do
  echo "$f" >"$WORK/in/$f"
done
"$HERE/collect-release.sh" "$WORK/in" "$WORK/out"
(cd "$WORK/out" && for f in "$APK_NAME" "$LAPTOP_NAME"; do sha256sum "$f" >"$f.sha256"; done)

# A folder laid out like the repository, for the scripts that run from its root.
mkdir -p "$WORK/repo/.github"
cp -r "$HERE" "$WORK/repo/.github/scripts"
cp -r "$ROOT/.github/release" "$WORK/repo/.github/release"
cd "$WORK/repo"
SIGNER="$WORK/repo/.github/release"
HERE="$WORK/repo/.github/scripts"

npm exec --prefix "$SIGNER" --no -- tauri signer generate --ci -p "" -w "$WORK/key" >/dev/null
printf '{"plugins":{"updater":{"pubkey":"%s"}}}' "$(cat "$WORK/key.pub")" >.github/release/updater.json
FILES=("$WORK/out/$LAPTOP_NAME" "$WORK/out/$APK_NAME")
for file in "${FILES[@]}"; do
  TAURI_SIGNING_PRIVATE_KEY="$(cat "$WORK/key")" TAURI_SIGNING_PRIVATE_KEY_PASSWORD="" \
    npm exec --prefix "$SIGNER" --no -- tauri signer sign --app-version "$RELEASE_VERSION" "$file" >/dev/null
done
node "$HERE/verify-signature.mjs" .github/release/updater.json "${FILES[@]}"
node "$HERE/make-feed.mjs" "$WORK/out" "$WORK/latest.json"
jq -e '.version == "1.2.3" and (.platforms | keys) == ["android-aarch64", "linux-x86_64"]
  and (.platforms["android-aarch64"].sha256 | length) == 64
  and (.platforms["android-aarch64"].url
    == "https://github.com/owner/repo/releases/download/backseat-v1.2.3/Backseat-1.2.3-android-arm64.apk")' \
  "$WORK/latest.json" >/dev/null

echo tampered >>"${FILES[0]}"
if node "$HERE/verify-signature.mjs" .github/release/updater.json "${FILES[0]}" 2>/dev/null; then
  echo "A tampered file passed" >&2
  exit 1
fi

# The whole signing script, with made-up Android tools: apksigner reports the
# certificate in FAKE_CERT.
TOOLS="$WORK/sdk/build-tools/36.0.0"
mkdir -p "$TOOLS"
cat >"$TOOLS/zipalign" <<'SH'
#!/usr/bin/env bash
cp "${@: -2:1}" "${@: -1}"
SH
cat >"$TOOLS/apksigner" <<'SH'
#!/usr/bin/env bash
case "$*" in
  sign*) out=; while [ $# -gt 1 ]; do [ "$1" = --out ] && out=$2; shift; done
    { cat "$1"; echo signed; } >"$out" ;;
  *--print-certs*) echo "Signer #1 certificate SHA-256 digest: $FAKE_CERT" ;;
esac
SH
cat >"$TOOLS/aapt2" <<'SH'
#!/usr/bin/env bash
echo "package: name='space.vortexmc.backseat' versionCode='1' versionName='$RELEASE_VERSION'"
SH
chmod +x "$TOOLS"/*

sign_with_cert() {
  rm -rf "$WORK/sign"
  cp -r "$WORK/out" "$WORK/sign"
  rm -f "$WORK/sign"/*.sig
  FAKE_CERT=$1 ANDROID_HOME="$WORK/sdk" GITHUB_STEP_SUMMARY='' \
    TAURI_SIGNING_PRIVATE_KEY="$(cat "$WORK/key")" TAURI_SIGNING_PRIVATE_KEY_PASSWORD="" \
    ANDROID_KEYSTORE_BASE64=eA== ANDROID_KEYSTORE_PASSWORD=x ANDROID_KEY_ALIAS=x \
    ANDROID_KEY_PASSWORD=x "$HERE/sign-release.sh" "$WORK/sign"
}
sign_with_cert "$PIN" >/dev/null
if sign_with_cert "$(printf '0%.0s' {1..64})" >/dev/null 2>"$WORK/refusal"; then
  echo "An APK with another certificate was signed" >&2
  exit 1
fi
grep -q "Refusing to sign: the APK certificate" "$WORK/refusal"
# Nothing was changed or signed.
cmp "$WORK/out/$APK_NAME" "$WORK/sign/$APK_NAME"
test -z "$(find "$WORK/sign" -name '*.sig')"

test "$(node "$HERE/next-version.mjs" 0.1.0 "")" = 0.1.0
test "$(node "$HERE/next-version.mjs" 0.1.0 "" refs/tags/other-v9.9.9)" = 0.1.0
test "$(node "$HERE/next-version.mjs" 0.1.0 0.1.4 refs/tags/backseat-v0.1.5)" = 0.1.6

# push-feed.sh creates the feed branch when there is none, then adds to it. The
# remote is a local folder here; ssh is never used.
git init -q --bare "$WORK/remote.git"
printf '[url "%s"]\n\tinsteadOf = git@github.com:owner/repo.git\n' "$WORK/remote.git" >"$WORK/gitconfig"
push_feed() {
  RELEASE_VERSION=$1 GIT_CONFIG_GLOBAL="$WORK/gitconfig" GITHUB_REPOSITORY=owner/repo \
    FEED_DEPLOY_KEY=unused "$HERE/push-feed.sh" "$2"
}
push_feed 1.2.3 "$WORK/latest.json" >/dev/null
jq '.version = "1.2.4"' "$WORK/latest.json" >"$WORK/next.json"
push_feed 1.2.4 "$WORK/next.json" >/dev/null
test "$(git -C "$WORK/remote.git" show feed:latest.json | jq -r .version)" = 1.2.4
test "$(git -C "$WORK/remote.git" rev-list --count feed)" = 2

echo "Release scripts OK"
