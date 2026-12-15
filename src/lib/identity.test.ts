import { describe, expect, it } from "vitest";
import { initialOf, toneClass, toneOf } from "./identity";

describe("身份色与首字母", () => {
  it("同一个名字永远拿同一档，且落在 0..5", () => {
    for (const name of ["claude", "codex", "gemini", "you", "Alice", "客服", ""]) {
      const first = toneOf(name);
      expect(first).toBe(toneOf(name));
      expect(first).toBeGreaterThanOrEqual(0);
      expect(first).toBeLessThan(6);
      expect(toneClass(name)).toBe(`who-${first}`);
    }
  });

  it("常见发言人不会挤在同一档", () => {
    const tones = new Set(["claude", "codex", "gemini"].map(toneOf));
    expect(tones.size).toBeGreaterThanOrEqual(2);
  });

  it("首字母取第一个码点，空名给 ?", () => {
    expect(initialOf("claude")).toBe("C");
    expect(initialOf("  codex ")).toBe("C");
    expect(initialOf("客服")).toBe("客");
    expect(initialOf("")).toBe("?");
    expect(initialOf("   ")).toBe("?");
  });
});
