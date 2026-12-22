import assert from "node:assert/strict";
import { test } from "node:test";
import { asLink, findLinks } from "../src/links.ts";

test("a plain link is left exactly as it is", () => {
  for (const link of [
    "https://www.youtube.com/watch?v=jNQXAC9IVRw&list=PL123&index=2",
    "http://example.com/a_(b)",
    "https://web.archive.org/web/2020/https://example.com/video",
    "https://youtu.be/jNQXAC9IVRw?si=abc-_1",
  ]) {
    assert.equal(asLink(link), link);
  }
});

test("a link without https:// is completed", () => {
  assert.equal(asLink("www.youtube.com/watch?v=jNQXAC9IVRw"), "https://www.youtube.com/watch?v=jNQXAC9IVRw");
  assert.equal(asLink("youtu.be/jNQXAC9IVRw"), "https://youtu.be/jNQXAC9IVRw");
  assert.equal(asLink("youtube.com/@BlenderOfficial"), "https://youtube.com/@BlenderOfficial");
});

test("what stands around a link is taken off", () => {
  const link = "https://youtu.be/jNQXAC9IVRw";
  for (const word of [`<${link}>`, `(${link})`, `"${link}"`, `${link}.`, `${link},`, `(${link}).`, `“${link}”`]) {
    assert.equal(asLink(word), link, word);
  }
});

test("ordinary words are not links", () => {
  for (const word of ["hello", "and/or", "e.g./i.e.", "video.mp4", "1.5/2", "https://", "https://?", "ftp://example.com/x", "name@example.com"]) {
    assert.equal(asLink(word), null, word);
  }
});

test("links are found inside a message, once each and in order", () => {
  const text = "look at this: https://b.example/2 and\r\n\r\nwww.a.example/1\nnothing here\nhttps://b.example/2";
  assert.deepEqual(findLinks(text), { links: ["https://b.example/2", "https://www.a.example/1"], linesWithout: 1 });
  assert.deepEqual(findLinks("  \n "), { links: [], linesWithout: 0 });
});
