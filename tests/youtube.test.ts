import assert from "node:assert/strict";
import { test } from "node:test";
import { youtubeId } from "../src/youtube.ts";

const ID = "aqz-KE-bpKQ";

test("a watch link gives its id", () => {
  assert.equal(youtubeId(`https://www.youtube.com/watch?v=${ID}`), ID);
  assert.equal(youtubeId(`https://youtube.com/watch?v=${ID}`), ID);
  assert.equal(youtubeId(`http://www.youtube.com/watch?v=${ID}`), ID);
});

test("extra parameters around the id do not matter", () => {
  assert.equal(youtubeId(`https://www.youtube.com/watch?v=${ID}&list=PLabcdefghij&index=3&t=42s`), ID);
  assert.equal(youtubeId(`https://www.youtube.com/watch?feature=shared&v=${ID}#comments`), ID);
});

test("shorts, live and embed links give their id", () => {
  assert.equal(youtubeId(`https://www.youtube.com/shorts/${ID}`), ID);
  assert.equal(youtubeId(`https://www.youtube.com/shorts/${ID}?feature=share`), ID);
  assert.equal(youtubeId(`https://www.youtube.com/live/${ID}?si=abc`), ID);
  assert.equal(youtubeId(`https://www.youtube.com/embed/${ID}`), ID);
});

test("a youtu.be link gives its id", () => {
  assert.equal(youtubeId(`https://youtu.be/${ID}`), ID);
  assert.equal(youtubeId(`https://youtu.be/${ID}?si=abc&t=10`), ID);
});

test("other YouTube hosts count too", () => {
  assert.equal(youtubeId(`https://m.youtube.com/watch?v=${ID}`), ID);
  assert.equal(youtubeId(`https://music.youtube.com/watch?v=${ID}&list=RDAMVM${ID}`), ID);
  assert.equal(youtubeId(`https://WWW.YOUTUBE.COM/watch?v=${ID}`), ID);
});

test("the same video is recognised whichever way its link is written", () => {
  const forms = [
    `https://www.youtube.com/watch?v=${ID}`,
    `https://www.youtube.com/shorts/${ID}`,
    `https://youtu.be/${ID}`,
    `https://m.youtube.com/watch?v=${ID}&t=5`,
  ];
  assert.deepEqual(new Set(forms.map(youtubeId)), new Set([ID]));
});

test("channel links have no video id", () => {
  assert.equal(youtubeId("https://www.youtube.com/@Blender"), null);
  assert.equal(youtubeId("https://www.youtube.com/@Blender/videos"), null);
  assert.equal(youtubeId("https://www.youtube.com/@Blender/shorts"), null);
  assert.equal(youtubeId("https://www.youtube.com/@Blender/live"), null);
  assert.equal(youtubeId("https://www.youtube.com/channel/UCSMOQeBJ2RAnuFungnQOxLg"), null);
  assert.equal(youtubeId("https://www.youtube.com/c/TED/videos"), null);
  assert.equal(youtubeId("https://www.youtube.com/user/TEDtalksDirector"), null);
});

test("playlist links have no video id", () => {
  assert.equal(youtubeId("https://www.youtube.com/playlist?list=PLa1F2ddGya_-UvuAqHAksYnB0qL9yWDO6"), null);
  assert.equal(youtubeId("https://music.youtube.com/playlist?list=OLAK5uy_abcdefghij"), null);
});

test("an embed link for a playlist or a channel's live stream has no video id", () => {
  assert.equal(youtubeId("https://www.youtube.com/embed/videoseries?list=PLa1F2ddGya_-UvuAqHAksYnB0qL9yWDO6"), null);
  assert.equal(youtubeId("https://www.youtube.com/embed/live_stream?channel=UCSMOQeBJ2RAnuFungnQOxLg"), null);
  assert.equal(youtubeId("https://www.youtube.com/embed/"), null);
});

test("other sites have no video id, however alike they look", () => {
  assert.equal(youtubeId(`https://www.instagram.com/reel/${ID}/`), null);
  assert.equal(youtubeId(`https://vimeo.com/watch?v=${ID}`), null);
  assert.equal(youtubeId(`https://notyoutube.com/watch?v=${ID}`), null);
  assert.equal(youtubeId(`https://youtube.com.example.org/watch?v=${ID}`), null);
  assert.equal(youtubeId(`https://www.youtube-nocookie.com/embed/${ID}`), null);
  assert.equal(youtubeId(`https://example.com/?u=https://youtu.be/${ID}`), null);
});

test("an id of the wrong shape is no id", () => {
  assert.equal(youtubeId("https://www.youtube.com/watch"), null);
  assert.equal(youtubeId("https://www.youtube.com/watch?v="), null);
  assert.equal(youtubeId("https://www.youtube.com/watch?v=abc"), null);
  assert.equal(youtubeId("https://www.youtube.com/watch?v=abc%20def%20ghi"), null);
  assert.equal(youtubeId(`https://www.youtube.com/watch?v=${"a".repeat(21)}`), null);
  assert.equal(youtubeId("https://www.youtube.com/shorts/"), null);
  assert.equal(youtubeId("https://youtu.be/"), null);
});

test("junk gives null and never throws", () => {
  for (const junk of ["https://?", "https://[", "https://%", "", " ", "watch?v=aqz-KE-bpKQ", "https://", "::::"]) {
    assert.doesNotThrow(() => youtubeId(junk), `threw on ${JSON.stringify(junk)}`);
    assert.equal(youtubeId(junk), null, `not null for ${JSON.stringify(junk)}`);
  }
  assert.equal(youtubeId(`ftp://www.youtube.com/watch?v=${ID}`), null);
});
