// Telling a YouTube video link from every other link, without asking YouTube.

const VIDEO_ID = /^[A-Za-z0-9_-]{6,20}$/;

/** What an embed link has in the id's place when it shows a whole playlist, or whatever a channel is streaming. */
const NOT_A_VIDEO = ["videoseries", "live_stream"];

/** The video id in a YouTube link (watch?v=, /shorts/, /live/, /embed/, youtu.be/), or null. Never throws. */
export function youtubeId(url: string): string | null {
  let link: URL;
  try {
    link = new URL(url);
  } catch {
    // Not a link at all. The paste box lets odd text such as "https://?" through.
    return null;
  }
  if (link.protocol !== "https:" && link.protocol !== "http:") return null;

  const host = link.hostname;
  const path = link.pathname.split("/").filter(Boolean);
  let id: string | null | undefined = null;
  if (host === "youtu.be") {
    id = path[0];
  } else if (host === "youtube.com" || host.endsWith(".youtube.com")) {
    if (path[0] === "watch") id = link.searchParams.get("v");
    else if (path[0] === "shorts" || path[0] === "live" || path[0] === "embed") id = path[1];
  }
  return id && VIDEO_ID.test(id) && !NOT_A_VIDEO.includes(id) ? id : null;
}
