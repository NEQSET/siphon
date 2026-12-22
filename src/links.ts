// Finding the links in whatever was pasted. People paste more than bare
// addresses: a whole chat message, a link in brackets, one without https://.

/** What may stand around a link without belonging to it. */
const OPENING = /^[<("'[{«“‘]+/;
const CLOSING = /[>"'\]}»”’,;!.]+$/;

/** An address someone typed or copied without "https://": a site name, then a path. */
const WITHOUT_SCHEME = /^(?:[a-z0-9-]+\.)+[a-z]{2,}(?::\d+)?\/\S+$/i;

/** One word of the pasted text as a link, or null when it is none. */
export function asLink(word: string): string | null {
  let text = word.replace(OPENING, "").replace(CLOSING, "");
  // A closing bracket belongs to the link only if the link opened one.
  while (text.endsWith(")") && !text.includes("(")) text = text.slice(0, -1).replace(CLOSING, "");
  if (WITHOUT_SCHEME.test(text)) text = `https://${text}`;
  if (!/^https?:\/\/[^\s/]+/i.test(text)) return null;
  try {
    return new URL(text).hostname ? text : null;
  } catch {
    return null;
  }
}

/** Every link in the text, once each and in order, and how many lines held none. */
export function findLinks(text: string): { links: string[]; linesWithout: number } {
  const links = new Set<string>();
  let linesWithout = 0;
  for (const line of text.split(/\r?\n/)) {
    if (line.trim() === "") continue;
    const found = line.split(/\s+/).map(asLink).filter((link) => link !== null);
    if (found.length === 0) linesWithout++;
    for (const link of found) links.add(link);
  }
  return { links: [...links], linesWithout };
}
