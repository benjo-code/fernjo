import { describe, expect, test } from "vitest";
import { formatModified, formatSize } from "./files-text";

describe("file panel texts", () => {
  test("sizes", () => {
    expect(formatSize(null)).toBe("");
    expect(formatSize(0)).toBe("0 B");
    expect(formatSize(1023)).toBe("1023 B");
    expect(formatSize(4198)).toBe("4.1 KB");
    expect(formatSize(1024 * 1024 - 1)).toBe("1.0 MB");
    expect(formatSize(3 * 1024 ** 3)).toBe("3.0 GB");
    expect(formatSize(5000 * 1024 ** 4)).toBe("5000.0 TB");
  });

  test("times are local; the current year shows the time of day", () => {
    const now = new Date(2026, 10, 29);
    const seconds = (d: Date) => d.getTime() / 1000;
    expect(formatModified(seconds(new Date(2026, 10, 7, 9, 5)), now)).toBe("11-07 09:05");
    expect(formatModified(seconds(new Date(2024, 0, 31, 23, 0)), now)).toBe("2024-01-31");
    expect(formatModified(null, now)).toBe("");
    expect(formatModified(1e18, now)).toBe("");
  });
});
