/**
 * 「接入完了要不要重开那个智能体」这两句话的兜底。
 *
 * 起因是用户反馈：点了「接入」看着一切正常（徽章写着「已接入」），灯却永远不亮，
 * **重启一下智能体就好了**。原因不在我们这边 —— 我们只往配置文件里写，而智能体
 * 只在启动时读一次 hooks，进程里存的是启动那一刻的快照，外面改了它看不见。
 * 也就是说：那一刻界面说的是实话（文件里确实有我们的命令），但它答错了问题
 * （那个进程到底知不知道）。
 *
 * 这是**文案**问题，所以不能用结构测试兜住，只能钉住两件事：
 *
 * 1. 那句话必须点名「重开」，并且说明为什么（启动时读一次）—— 少了后半句，
 *    它读起来像一句免责声明，用户会当成「大概要重启吧」而先去做别的；
 * 2. 那句话必须**只在已接入时**出现，卸载完还劝人重开就是在说瞎话。
 *
 * 顺带钉住回执那行：原来写的是「用它一次」，而反馈里的场景恰恰是「用它一次没用」
 * —— 已经在跑的会话里根本没有这条 hook，用一百次也不会有上报。
 */
import { describe, expect, it } from "vitest";
import { MESSAGES, type Lang } from "./i18n";
import { predatingPid, wroteSomething, type HookChange, type Receipt } from "./useAgents";
import panelSource from "../components/SettingsPanel.tsx?raw";

const LANGS: Lang[] = ["zh", "en"];

/** 一条「什么都没改」的接入结果，各条用例只覆盖自己关心的字段。 */
function change(patch: Partial<HookChange> = {}): HookChange {
  return {
    added: [],
    updated: [],
    already: [],
    removed_handlers: 0,
    config: "/tmp/x.json",
    backup: null,
    plugin: null,
    ...patch,
  };
}

const NOW = 1_700_000_000_000;

/** 一条正常的回执（刚报过），各条用例只覆盖自己关心的字段。 */
function receipt(patch: Partial<Receipt> = {}): Receipt {
  return {
    agent: "claude-code",
    last_epoch_ms: NOW - 1_000,
    state: "working",
    source: "agent",
    count: 5,
    pid: 4242,
    pid_since_ms: NOW - 60_000,
    ...patch,
  };
}

describe("接入之后要不要重开智能体", () => {
  it("两种语言都点名「重开」，并说清为什么是重开", () => {
    for (const lang of LANGS) {
      const text = MESSAGES[lang].hookRestartHint("Cursor");
      // 插值真的发生了（不是把 agent 名写死在文案里）
      expect(text, lang).toContain("Cursor");
      // 为什么是「重开」而不是「等一下」：hook 在它启动时读一次
      expect(text, lang).toMatch(/startup|启动时/);
    }
    expect(MESSAGES.zh.hookRestartHint("Cursor")).toContain("重开");
    expect(MESSAGES.en.hookRestartHint("Cursor")).toMatch(/restart/i);
  });

  it("把它挂在接入结果下面，并且只在已接入时挂", () => {
    const at = panelSource.indexOf("m.hookRestartHint(");
    expect(at, "接入结果那一块里找不到这句话").toBeGreaterThan(-1);
    // 判据必须是同一个 JSX 条件、紧贴在那一行上方：拆到别处去就会在
    // 「刚卸载完」的行上劝人重开。
    const gate = panelSource.lastIndexOf(
      "change && agent.installed && wroteSomething(change) && (",
      at,
    );
    expect(gate, "这句话没挂在「已接入」的判据里").toBeGreaterThan(-1);
    // 两种说法（有 pid 证据 / 只说原理）必须挂在同一个判据里：漏一个，用户就会在
    // 同一种情形下看到两种强度的提示，还找不到规律。
    const block = panelSource.slice(gate, gate + 400);
    expect(block, "确凿版没挂进同一块").toContain("m.hookRestartSeen(");
    expect(block, "原理版没挂进同一块").toContain("m.hookRestartHint(");
  });

  it("只有真的写了东西才劝人重开", () => {
    // 新增 / 原地更新事件、写插件文件 —— 三种都是「文件变了」，都要重开
    expect(wroteSomething(change({ added: ["PreToolUse"] }))).toBe(true);
    expect(wroteSomething(change({ updated: ["Stop"] }))).toBe(true);
    expect(wroteSomething(change({ plugin: "/tmp/p.js" }))).toBe(true);
    // 「已是最新、无需改动」：再劝一次重开会让人以为刚才那一下没生效
    expect(wroteSomething(change({ already: ["PreToolUse", "Stop"] }))).toBe(false);
    // 卸载不算：那是把命令摘掉，`agent.installed` 也已变 false
    expect(wroteSomething(change({ removed_handlers: 12 }))).toBe(false);
  });

  it("卸载那一面也要说：还开着的窗口会继续上报", () => {
    for (const lang of LANGS) {
      const text = MESSAGES[lang].hookUninstallHint("Cursor");
      expect(text, lang).toContain("Cursor");
      expect(text, lang).toMatch(/restart|重开/);
    }
    const at = panelSource.indexOf("m.hookUninstallHint(");
    expect(at, "卸载结果那一块里找不到这句话").toBeGreaterThan(-1);
    // 反向判据：这句只在**未接入**时出现，装好了还劝人重开就自相矛盾
    const gate = panelSource.lastIndexOf("change && !agent.installed", at);
    expect(gate, "这句话没挂在「已卸载」的判据里").toBeGreaterThan(-1);
    const block = panelSource.slice(gate, gate + 400);
    expect(block, "确凿版没挂进同一块").toContain("m.hookUninstallSeen(");
    expect(block, "原理版没挂进同一块").toContain("m.hookUninstallHint(");
  });

  /**
   * **判据只能证伪，不能证实。**
   *
   * 回执里有 pid 和「第一次看到这个 pid」的时刻，两者一比就能判出「它现在跑着的
   * 那个进程是不是在写入之前就起来了」。判不出来的所有分支都必须回 `null`
   * （默默用原理版那句），因为「我说不清」不是「它读不到」。
   */
  it("先起的进程才认，判不出来就闭嘴", () => {
    // 这个进程在写入前 60 秒就在报了 → 确实是旧的，指名道姓说出来
    expect(predatingPid(receipt(), NOW - 30_000, NOW)).toBe(4242);

    // 写入之后才第一次见到这个 pid：可能重开过，也可能只是老 CLI 第一次带 pid。
    // 两种都不该劝人重开。
    expect(predatingPid(receipt({ pid_since_ms: NOW - 10_000 }), NOW - 30_000, NOW)).toBeNull();
    // 中间那条边界：正同一刻不算「之前」
    expect(predatingPid(receipt({ pid_since_ms: NOW }), NOW, NOW)).toBeNull();

    // 三个「不知道」：没回执、没 pid、起算时刻是 0（老文件 / 老 CLI）
    expect(predatingPid(undefined, NOW - 30_000, NOW)).toBeNull();
    expect(predatingPid(receipt({ pid: 0 }), NOW - 30_000, NOW)).toBeNull();
    expect(predatingPid(receipt({ pid_since_ms: 0 }), NOW - 30_000, NOW)).toBeNull();

    // 早就不报了：那个进程可能早就退了，pid 甚至可能已经被系统给了别人
    const stale = receipt({ last_epoch_ms: NOW - 11 * 60 * 1000 });
    expect(predatingPid(stale, NOW - 30_000, NOW)).toBeNull();
  });

  it("确凿版也要点名重开，并且把 pid 说出来", () => {
    for (const lang of LANGS) {
      const text = MESSAGES[lang].hookRestartSeen("Cursor", 4242);
      expect(text, lang).toContain("4242");
      expect(text, lang).toContain("Cursor");
      expect(text, lang).toMatch(/restart|重开/i);
    }
  });

  it("回执那行不再说「用它一次」—— 那种情形用它没用", () => {
    const zh = MESSAGES.zh.agentReceiptNever;
    expect(zh).not.toContain("用它一次");
    expect(zh).toContain("发一句话");
    for (const lang of LANGS) {
      // 下一句仍要指出往哪儿看：hook 调用记录是唯一能分辨「没触发」和「触发了没通」的地方
      expect(MESSAGES[lang].agentReceiptNever, lang).toMatch(/hook/i);
    }
  });

  it("审批开关那段也要讲重开 —— 它同样只写配置", () => {
    for (const lang of LANGS) {
      expect(MESSAGES[lang].approveToolsHint, lang).toMatch(/restart|重开/);
    }
  });
});
