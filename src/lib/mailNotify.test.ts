/**
 * 留言通知的三处「两处真值」。
 *
 * 这条通路的判断全在 Rust（`callme::should_notify_notes`，那边有单测），前端只负责
 * 一个开关 —— 所以这里盯的是**两边必须一致**的约定，而不是逻辑本身：
 *
 * 1. 默认值：Rust `Settings::default().notify_mail` 与前端 `DEFAULTS.notify_mail`。
 *    两边写成不同值时，界面会显示「开」而后端按「关」工作（反之亦然），而且**没有
 *    任何报错** —— 这正是本项目里 `max_signs` 那类「两处真值」最容易烂掉的方式。
 * 2. 位置：开关必须在「系统通知」总开关**里面**，否则总开关关掉时它还摆在页面上，
 *    看着能点、其实不会弹（判据里 `notify` 是第一个 `&&`）。
 * 3. 文案：必须提到勿扰时段 —— 那是唯一一条**用户能自己控制**、却不在这个页面上
 *    挨着的闸门，不说就会有人以为「关了勿扰还是弹」。
 */
import { describe, expect, it } from "vitest";
import { DEFAULTS } from "./useSettings";
import { MESSAGES, type Lang } from "./i18n";
import settingsSource from "./useSettings.ts?raw";
import configSource from "../../src-tauri/src/config.rs?raw";
import panelSource from "../components/SettingsPanel.tsx?raw";

const LANGS: Lang[] = ["zh", "en"];

/**
 * `from` 处那个括号表达式是不是在 `after` **之后**才闭合。
 *
 * 只看括号、不看别的：JSX 里 `{...}` 那层花括号对判据没有影响，而注释里的中文
 * 全角括号（）、「」 也不在 ASCII 括号的计数里。够用，而且比「找个 `)}` 字面量」
 * 稳 —— 后者会被内层任意一个 `)}` 骗到。
 */
function closesAfter(text: string, from: number, after: number): boolean {
  let depth = 0;
  for (let i = from; i < text.length; i += 1) {
    if (text[i] === "(") depth += 1;
    else if (text[i] === ")") {
      depth -= 1;
      if (depth === 0) return i > after;
    }
  }
  return false;
}

describe("留言通知", () => {
  it("默认值和 Rust 那份一致（默认开）", () => {
    expect(DEFAULTS.notify_mail).toBe(true);
    // Rust 的默认值在 `impl Default for Settings` 里。取那一段来断言，别在整份
    // 文件里搜 —— 字段说明里也写着 `notify_mail`。
    const start = configSource.indexOf("impl Default for Settings");
    expect(start, "找不到 Settings 的 Default 实现").toBeGreaterThan(-1);
    const block = configSource.slice(start, start + 12_000);
    expect(block).toMatch(/notify_mail:\s*true/);
  });

  it("开关摆在「系统通知」总开关里面", () => {
    const at = panelSource.indexOf("label={m.notifyMail}");
    expect(at, "通知页里找不到这一行").toBeGreaterThan(-1);
    // 从这一行往回找最近的那个总开关判据。`settings.notify && (` 在这一页出现多次
    // （状态过滤、常驻、权限都挂在它下面），所以「最近的那一个」就是包住这一行的。
    const gate = panelSource.lastIndexOf("settings.notify && (", at);
    expect(gate, "这一行没挂在总开关里").toBeGreaterThan(-1);
    // 判据本身是一个括号表达式：数一数它什么时候闭合。闭合点必须在这一行**之后**
    // —— 在那之前闭合就说明这一行在块外面，总开关关掉时它还摆在页面上。
    expect(closesAfter(panelSource, gate + "settings.notify && ".length, at), "这一行已经出了总开关的块").toBe(true);
  });

  it("文案点名勿扰时段，并且说清「关掉它留言照旧」", () => {
    for (const lang of LANGS) {
      const hint = MESSAGES[lang].notifyMailHint;
      expect(hint, lang).toMatch(/勿扰|quiet hours/);
      // 关掉只影响「叫醒你」—— 灯上那格和留言页不受影响，得说出来
      expect(hint, lang).toMatch(/灯|unread|lamp/i);
    }
  });
});

// `settingsSource` 只是为了和另外几份 `?raw` 测试保持同一套读法；真正用到的
// 默认值走 `DEFAULTS` 的运行时值。
void settingsSource;
