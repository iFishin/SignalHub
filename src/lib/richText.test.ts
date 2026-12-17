import { describe, expect, it } from "vitest";
import { plainRich, richSegments } from "./richText";
import { MESSAGES, type Lang } from "./i18n";

describe("richSegments", () => {
  it("leaves plain text untouched as a single segment", () => {
    expect(richSegments("普通说明")).toEqual([{ text: "普通说明", strong: false }]);
  });

  it("splits paired **…** into strong segments", () => {
    expect(richSegments("前 **重点** 后")).toEqual([
      { text: "前 ", strong: false },
      { text: "重点", strong: true },
      { text: " 后", strong: false },
    ]);
    expect(plainRich("前 **重点** 后")).toBe("前 重点 后");
  });

  it("handles several emphasized spans and leading/trailing ones", () => {
    expect(richSegments("**甲**，乙，**丙**")).toEqual([
      { text: "甲", strong: true },
      { text: "，乙，", strong: false },
      { text: "丙", strong: true },
    ]);
  });

  it("keeps unmatched or empty markers literal", () => {
    expect(richSegments("一个 ** 星号")).toEqual([{ text: "一个 ** 星号", strong: false }]);
    expect(richSegments("****")).toEqual([{ text: "****", strong: false }]);
    expect(richSegments("**甲** 后面还有个 **")).toEqual([
      { text: "甲", strong: true },
      { text: " 后面还有个 **", strong: false },
    ]);
  });

  it("every emphasis marker in the shipped copy is a closed pair", () => {
    // 界面文案里的 `**` 都会被 RichText 渲染成粗体；落单的星号会原样露出。
    // 这条守卫逐条把文案切一遍：除了 strong 段本身，剩下的普通段里不该再有 `**`。
    const langs: { id: Lang; messages: unknown }[] = [
      { id: "zh", messages: MESSAGES.zh },
      { id: "en", messages: MESSAGES.en },
    ];
    for (const { id, messages } of langs) {
      const stack: unknown[] = [messages];
      const bad: string[] = [];
      while (stack.length) {
        const value = stack.pop();
        if (typeof value === "string") {
          if (value.includes("**")) {
            const segments = richSegments(value);
            const leftover = segments.some((s) => !s.strong && s.text.includes("**"));
            const bold = segments.some((s) => s.strong);
            if (leftover || !bold) bad.push(value.slice(0, 60));
          }
        } else if (Array.isArray(value)) {
          stack.push(...value);
        } else if (value && typeof value === "object") {
          stack.push(...Object.values(value));
        }
      }
      expect(bad, `${id} 有落单或空强调的文案`).toEqual([]);
    }
  });
});
