// Small helpers for turning numbers into readable text.

export function formatBytes(bytes: number): string {
  const units = ["B", "KB", "MB", "GB", "TB"];
  let value = bytes;
  let unit = 0;
  while (value >= 1024 && unit < units.length - 1) {
    value /= 1024;
    unit++;
  }
  const digits = unit === 0 || value >= 100 ? 0 : 1;
  return `${value.toFixed(digits)} ${units[unit]}`;
}

export function formatSpeed(bytesPerSecond: number): string {
  return `${formatBytes(bytesPerSecond)}/s`;
}

/** "1h 12m left"-style time: the two largest units only. */
export function formatEta(seconds: number): string {
  const s = Math.max(0, Math.round(seconds));
  const h = Math.floor(s / 3600);
  const m = Math.floor((s % 3600) / 60);
  if (h > 0) return `${h}h ${m}m`;
  if (m > 0) return `${m}m ${s % 60}s`;
  return `${s}s`;
}

/** Video length as h:mm:ss or m:ss. */
export function formatDuration(seconds: number): string {
  const s = Math.round(seconds);
  const h = Math.floor(s / 3600);
  const m = Math.floor((s % 3600) / 60);
  const pad = (n: number) => String(n).padStart(2, "0");
  return h > 0 ? `${h}:${pad(m)}:${pad(s % 60)}` : `${m}:${pad(s % 60)}`;
}

/** A view count the way YouTube shortens it: 999, 1.2K, 343K, 24M, 6.2B. */
export function formatCount(n: number): string {
  if (n < 1000) return String(Math.round(n));
  const units = ["K", "M", "B"];
  let value = n / 1000;
  let unit = 0;
  for (;;) {
    // One decimal only below ten of a unit: 1.2K, but 24M.
    const rounded = value < 10 ? Math.round(value * 10) / 10 : Math.round(value);
    // 999,950 rounds to a thousand thousands, which is said as 1M.
    if (rounded < 1000 || unit === units.length - 1) return `${rounded}${units[unit]}`;
    value /= 1000;
    unit++;
  }
}

export function qualityLabel(quality: string): string {
  if (quality === "mp3") return "MP3";
  if (quality === "best") return "best";
  if (quality === "2160") return "4K";
  if (quality === "4320") return "8K";
  return `${quality}p`;
}
