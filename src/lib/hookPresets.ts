import type { Hook } from "./useSettings";
import type { Messages } from "./i18n";

/**
 * 「从场景开始」的三个模板。
 *
 * 转发页一开始是原始旋钮：8 个状态 × 组过滤 × 十来个预设 × 自定义模板。
 * 新用户面对一页空白，不知道「我只想让手机响」该怎么配，于是要么配一个
 * `when` 全空的钩子（每次状态变化都响），要么干脆放弃。
 *
 * 模板是**一条预填好的钩子**，不是封闭的预设集合：加进来之后照样能改状态、
 * 换预设、加请求头。它省掉的只是第一遍选择。
 *
 * 三条共同点，都是刻意的：
 *
 * 1. **只报需要你处理的事**。`working` / `thinking` 变化太频繁，`done` 一转
 *    就是噪音 —— 转发一旦变成刷屏，用户会直接关掉整个功能。
 * 2. **不打开 `respect_quiet`**。默认行为必须和「+ 添加钩子」一致，否则点了
 *    「手机推送」会得到一个比自己配的更安静的东西，而用户不会知道为什么。
 * 3. **`groups` 留空**（看全局聚合）。模板不知道用户有哪些组，硬填一个假名字
 *    会让钩子看着像配好了、实际永不触发。
 */
export type HookSceneId = "phone" | "team" | "script";

export interface HookScene {
  id: HookSceneId;
  hook: Hook;
}

export const HOOK_SCENES: readonly HookScene[] = [
  {
    id: "phone",
    hook: {
      when: ["permission", "attention", "error"],
      groups: [],
      respect_quiet: false,
      type: "http",
      url: "",
      headers: {},
      // ntfy 只要一个地址，手机装个 app 就能收到 —— 是「一个人用」最常见的起点
      preset: "ntfy",
    },
  },
  {
    id: "team",
    hook: {
      // 团队群只关心「有人在等」和「出事了」。attention 也去掉：那多半是
      // 智能体在群里的自言自语，值班的人看了会麻木。
      when: ["permission", "error"],
      groups: [],
      respect_quiet: false,
      type: "http",
      url: "",
      headers: {},
      preset: "slack",
    },
  },
  {
    id: "script",
    hook: {
      when: ["error"],
      groups: [],
      respect_quiet: false,
      type: "command",
      // 示例用 macOS 的通知命令：一眼看得出「这里能拿摘要做点什么」，
      // 换成自己的脚本时也知道该替换哪一段。Windows / Linux 的用户会改成
      // 自己的命令 —— 提示里写明了这一点。
      command: 'osascript -e \'display notification "{{summary}}" with title "SignalHub"\'',
    },
  },
];

/** 场景按钮上的字。跟 `Messages` 一起取，避免在 lib 里再存一份文案。 */
export function hookSceneLabel(m: Messages, id: HookSceneId): string {
  switch (id) {
    case "phone":
      return m.hookScenePhone;
    case "team":
      return m.hookSceneTeam;
    case "script":
      return m.hookSceneScript;
  }
}

/**
 * 深拷一层再交给设置。
 *
 * `HOOK_SCENES` 是模块级常量：直接把它的 `when` / `groups` / `headers`
 * 塞进设置，之后用户在界面上增删状态就会**改到常量本身** —— 同一次会话里
 * 再点一次同一个场景，拿到的是被改过的版本，而且刷新后才恢复。
 */
export function cloneHook(hook: Hook): Hook {
  return {
    ...hook,
    when: [...hook.when],
    groups: [...hook.groups],
    ...(hook.type === "http" ? { headers: { ...hook.headers } } : {}),
  };
}
