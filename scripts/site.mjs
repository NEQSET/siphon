// Used by the website workflow (.github/workflows/website.yml):
//
//   node scripts/site.mjs v0.4.0
//
// It points the download buttons in site/index.html, and the version number
// next to them, at that release. The workflow runs after every release, so
// nobody has to remember to change the website.

import { readFileSync, writeFileSync } from "node:fs";
import { pathToFileURL } from "node:url";
import { versionOfTag } from "./release.mjs";

const LINK = /\/releases\/download\/v[^/"]+\/Siphon_[^_"]+_x64-/g;
const NUMBER = /(<span data-version>)[^<]*(<\/span>)/g;

/** The page with every download link and the version number set to `version`. */
export function pointAt(html, version) {
  const text = String(html);
  if (!text.match(LINK)) throw new Error("The website has no download links.");
  if (!text.match(NUMBER)) throw new Error("The website does not say which version it offers.");
  return text
    .replace(LINK, `/releases/download/v${version}/Siphon_${version}_x64-`)
    .replace(NUMBER, `$1${version}$2`);
}

function main() {
  const version = versionOfTag(process.argv[2]);
  if (version === null) {
    console.error(`"${process.argv[2]}" is not a version tag. It should look like v0.4.0.`);
    process.exit(1);
  }
  const page = new URL("../site/index.html", import.meta.url);
  writeFileSync(page, pointAt(readFileSync(page, "utf8"), version));
  console.log(`The website offers Siphon ${version}.`);
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) main();
