// How the file panel words sizes and times.

const UNITS = ["KB", "MB", "GB", "TB"];

/** `812 B`, `4.1 KB` (1 KB is 1024 bytes); nothing for an unknown size. */
export function formatSize(bytes: number | null): string {
  if (bytes === null) return "";
  if (bytes < 1024) return `${bytes} B`;
  let value = bytes / 1024;
  let unit = 0;
  // 1023.96 would be written as "1024.0"
  while (value >= 1023.95 && unit < UNITS.length - 1) {
    value /= 1024;
    unit++;
  }
  return `${value.toFixed(1)} ${UNITS[unit]}`;
}

const two = (n: number) => String(n).padStart(2, "0");

/**
 * Local time: `11-27 14:03` in the current year, else `2024-11-27`; nothing for an unknown time or
 * one no date can hold (the number comes from the server).
 */
export function formatModified(seconds: number | null, now = new Date()): string {
  if (seconds === null) return "";
  const date = new Date(seconds * 1000);
  if (Number.isNaN(date.getTime())) return "";
  const day = `${two(date.getMonth() + 1)}-${two(date.getDate())}`;
  return date.getFullYear() === now.getFullYear()
    ? `${day} ${two(date.getHours())}:${two(date.getMinutes())}`
    : `${date.getFullYear()}-${day}`;
}
