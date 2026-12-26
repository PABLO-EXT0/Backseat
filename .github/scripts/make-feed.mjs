// Writes the updater feed (latest.json) for the signed packages in a folder.
// Reads RELEASE_VERSION, REPO and NOTES from the environment.
// Usage: node .github/scripts/make-feed.mjs <package folder> <output file>
import fs from "node:fs";
import path from "node:path";

const [dir, out] = process.argv.slice(2);
const env = (name) => {
  const value = process.env[name];
  if (!value?.trim()) throw new Error(`${name} is empty`);
  return value;
};
const version = env("RELEASE_VERSION");
const base = `https://github.com/${env("REPO")}/releases/download/backseat-v${version}`;

const read = (name) => {
  const text = fs.readFileSync(path.join(dir, name), "utf8").trim();
  if (!text) throw new Error(`${name} is empty`);
  return text;
};
const entry = (name) => {
  if (!fs.statSync(path.join(dir, name)).size) throw new Error(`${name} is empty`);
  return { url: `${base}/${name}`, signature: read(`${name}.sig`) };
};
const checked = (name) => ({ ...entry(name), sha256: read(`${name}.sha256`).split(/\s+/)[0] });

const feed = {
  version,
  notes: process.env.NOTES ?? "",
  pub_date: new Date().toISOString().replace(/\.\d+Z$/, "Z"),
  platforms: {
    "linux-x86_64": checked(`backseat-laptop-${version}-linux-x86_64.tar.gz`),
    "android-aarch64": checked(`Backseat-${version}-android-arm64.apk`),
  },
};
fs.writeFileSync(out, JSON.stringify(feed, null, 2) + "\n");
