import { describe, expect, it } from "vitest";
import { formatAbsoluteTime, formatAge, formatRemaining } from "./age";

describe("相对时间", () => {
  it("按秒 / 分 / 时 / 天给最短写法", () => {
    expect(formatAge(0, 5_000)).toBe("5s");
    expect(formatAge(0, 5 * 60_000)).toBe("5m");
    expect(formatAge(0, 3 * 3_600_000)).toBe("3h");
    expect(formatAge(0, 2 * 86_400_000)).toBe("2d");
  });

  it("未来时刻在 formatAge 里压成 0，在 formatRemaining 里照常显示", () => {
    expect(formatAge(10_000, 0)).toBe("0s");
    expect(formatRemaining(10_000, 0)).toBe("10s");
  });
});

describe("绝对时间", () => {
  it("按本地时区输出 YYYY-MM-DD HH:mm:ss，补零到固定宽度", () => {
    const local = new Date(2026, 0, 2, 3, 4, 5).getTime();
    expect(formatAbsoluteTime(local)).toBe("2026-01-02 03:04:05");
  });
});
