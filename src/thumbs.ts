// The small pictures in the list and on the card.

/** What stands in for a picture: the first letter of the site's name. */
export function siteLetter(url: string): string {
  try {
    const parts = new URL(url).hostname.split(".").filter((part) => part !== "www" && part !== "m");
    return (parts.length > 1 ? parts[parts.length - 2] : (parts[0] ?? "")).charAt(0).toUpperCase();
  } catch {
    return "";
  }
}

export function pictureOf(address: string): HTMLImageElement {
  const image = document.createElement("img");
  image.loading = "lazy";
  image.decoding = "async";
  image.referrerPolicy = "no-referrer";
  image.alt = "";
  // Without its picture the box shows what is behind it, not a broken-image mark.
  image.onerror = () => image.remove();
  image.src = address;
  return image;
}

/** YouTube's pictures are found by the video's id; other sites get their letter. */
export function fillThumb(box: HTMLElement, url: string, videoId: string | null, time = "") {
  box.replaceChildren(siteLetter(url));
  if (videoId) box.append(pictureOf(`https://i.ytimg.com/vi/${videoId}/mqdefault.jpg`));
  if (time) box.append(timeTag(time));
}

/** The length in the picture's corner. */
export function timeTag(time: string): HTMLElement {
  const tag = document.createElement("span");
  tag.className = "thumb-time";
  tag.textContent = time;
  return tag;
}
