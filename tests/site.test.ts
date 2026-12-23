import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
// @ts-expect-error plain JavaScript, used by the website workflow
import { pointAt } from "../scripts/site.mjs";

const page = readFileSync(new URL("../site/index.html", import.meta.url), "utf8");

test("every download link and the version number follow the release", () => {
  const next = pointAt(page, "1.2.3");
  const links = next.match(/https:\/\/github\.com\/NEQSET\/siphon\/releases\/download\/[^"]+/g) ?? [];
  assert.equal(links.length, 3);
  for (const link of links) {
    assert.match(link, /\/v1\.2\.3\/Siphon_1\.2\.3_x64-(setup\.exe|portable\.zip)$/);
  }
  assert.ok(next.includes("<span data-version>1.2.3</span>"));
});

test("nothing else on the page changes", () => {
  const version = /<span data-version>([^<]+)</.exec(page)?.[1];
  assert.equal(pointAt(pointAt(page, "1.2.3"), version), page);
});

test("a page without links or number is refused", () => {
  assert.throws(() => pointAt("<p>nothing here</p>", "1.2.3"));
  assert.throws(() => pointAt(page.replace("data-version", "data-other"), "1.2.3"));
});
