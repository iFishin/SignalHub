/**
 * 中英文案的一致性兜底。
 *
 * `Messages` 接口 + `MESSAGES: Record<Lang, Messages>` 让 tsc 挡住「一边加了 key
 * 另一边没加」和「参数个数对不上」—— 但有三件事它管不到，正是这份测试补的：
 *
 * 1. **空字符串**：写字时先留个占位、打算回头补，结果忘了。tsc 看类型，空串也是 string。
 * 2. **结构漂移**：某一处把手写对象换成了数组 / 函数，只要类型还兼容就编得过，
 *    但另一语言的结构已经偷偷不一样了。
 * 3. **函数参数个数**：接口只定了签名，实现里多写 / 少写一个形参在 TS 里是允许的
 *    （函数参数可逆变），于是调用时一边少一个插值、界面上出现 `undefined`。
 *
 * 这是**结构**测试，不是翻译质量测试 —— 后者要人读。递归遍历整棵字典，不枚举 key，
 * 这样以后加新 key 自动被覆盖，不用记得回来改测试。
 */
import { describe, expect, it } from "vitest";
import { MESSAGES, type Lang } from "./i18n";

type Entry = unknown;

function shape(value: Entry): string {
  if (typeof value === "function") {
    return `fn/${value.length}`;
  }
  if (Array.isArray(value)) {
    return `array/${value.length}`;
  }
  if (value !== null && typeof value === "object") {
    const keys = Object.keys(value as Record<string, Entry>).sort();
    return `obj(${keys.join(",")})`;
  }
  return typeof value;
}

function collect(
  value: Entry,
  path: string,
  out: Map<string, string>,
  empties: string[],
): void {
  if (typeof value === "string") {
    if (value.length === 0) empties.push(path);
    out.set(path, "string");
    return;
  }
  if (typeof value === "function" || Array.isArray(value) || value === null || typeof value !== "object") {
    out.set(path, shape(value));
    return;
  }
  const record = value as Record<string, Entry>;
  for (const key of Object.keys(record).sort()) {
    collect(record[key], path ? `${path}.${key}` : key, out, empties);
  }
}

const LANGS: Lang[] = ["zh", "en"];

function flattened(lang: Lang): { shapes: Map<string, string>; empties: string[] } {
  const shapes = new Map<string, string>();
  const empties: string[] = [];
  collect(MESSAGES[lang], "", shapes, empties);
  return { shapes, empties };
}

describe("中英文案一致性", () => {
  it("两边都没有空字符串文案", () => {
    for (const lang of LANGS) {
      expect(flattened(lang).empties, `${lang} 的空 key`).toEqual([]);
    }
  });

  it("两边的 key 集合与 value 结构完全一致", () => {
    const zh = flattened("zh").shapes;
    const en = flattened("en").shapes;

    const onlyZh = [...zh.keys()].filter((key) => !en.has(key));
    const onlyEn = [...en.keys()].filter((key) => !zh.has(key));
    expect(onlyZh, "只在中文里的 key").toEqual([]);
    expect(onlyEn, "只在英文里的 key").toEqual([]);

    const drifted = [...zh.keys()].filter((key) => zh.get(key) !== en.get(key));
    expect(drifted.map((key) => `${key}: zh=${zh.get(key)} / en=${en.get(key)}`))
      .toEqual([]);
  });

  it("函数型文案的插值参数个数对齐", () => {
    // 上一条已经比过 fn/N 的形状；这里单独说清楚为什么它重要，免得以后有人
    // 看到 `fn/2` 不一致却当成无关紧要的告警改掉测试。
    for (const key of Object.keys(MESSAGES.zh)) {
      const left = MESSAGES.zh[key as keyof typeof MESSAGES.zh];
      const right = MESSAGES.en[key as keyof typeof MESSAGES.en];
      if (typeof left === "function" && typeof right === "function") {
        expect(left.length, key).toBe(right.length);
      }
    }
  });
});
