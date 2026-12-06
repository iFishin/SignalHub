import { describe, expect, it } from "vitest";
import { HOOK_SCENES, cloneHook, hookSceneLabel } from "./hookPresets";
import { MESSAGES } from "./i18n";

/**
 * 场景模板是「转发页第一眼看到的东西」。
 *
 * 这几条测试盯的是两类静默问题：
 *
 * 1. **模板里混进了会刷屏的状态**（`working` / `thinking` / `done`）。转发一旦
 *    变成刷屏，用户会直接关掉整个功能 —— 而模板是他第一次见到的东西。
 * 2. **模板把 `respect_quiet` 打开了**。那样「点场景」得到的钩子会比「+ 添加钩子」
 *    更安静，用户不会知道为什么，只会觉得手机漏了消息。
 */
describe("转发的场景模板", () => {
  const noisy = ["working", "thinking", "done", "idle"];

  it("每个场景都停在「需要你处理的事」上", () => {
    expect(HOOK_SCENES.map((scene) => scene.id)).toEqual(["phone", "team", "script"]);
    for (const scene of HOOK_SCENES) {
      expect(scene.hook.when.length, scene.id).toBeGreaterThan(0);
      for (const state of scene.hook.when) {
        expect(noisy, `${scene.id} 不该带上 ${state}`).not.toContain(state);
      }
    }
  });

  it("场景不替用户打开勿扰开关", () => {
    for (const scene of HOOK_SCENES) {
      expect(scene.hook.respect_quiet, scene.id).toBe(false);
    }
  });

  it("组过滤留空：模板不知道用户有哪些组，填个假名字等于永不触发", () => {
    for (const scene of HOOK_SCENES) {
      expect(scene.hook.groups, scene.id).toEqual([]);
    }
  });

  it("只有脚本场景是命令，且命令里真的用了占位符", () => {
    const script = HOOK_SCENES.find((scene) => scene.id === "script");
    expect(script?.hook.type).toBe("command");
    if (script?.hook.type === "command") {
      // 双花括号 —— 和保存期校验、展开使用的是同一套。单花括号在 shell 里
      // 有 ${HOME}、{a,b} 这些正常写法，模板里用了它就会被判成错误。
      expect(script.hook.command).toMatch(/\{\{summary\}\}/);
      expect(script.hook.command).not.toMatch(/(?<!\{)\{summary\}/);
    }

    for (const scene of HOOK_SCENES.filter((item) => item.id !== "script")) {
      expect(scene.hook.type, scene.id).toBe("http");
      // 目标留空：空目标不触发，也不会拿一个假地址去骚扰别人
      if (scene.hook.type === "http") expect(scene.hook.url).toBe("");
    }
  });

  /**
   * 拷贝必须**断开**与模块常量的联系。
   *
   * 不拷的话，界面上给钩子增删一个状态会直接改到 `HOOK_SCENES` 里的那个数组；
   * 同一次会话里再点一次同一个场景，拿到的是被改过的版本。
   */
  it("cloneHook 深拷了那三个可变字段", () => {
    const scene = HOOK_SCENES[1];
    const copy = cloneHook(scene.hook);
    expect(copy).not.toBe(scene.hook);

    copy.when.push("done");
    copy.groups.push("ci");
    if (copy.type === "http" && scene.hook.type === "http") {
      copy.headers["X-Test"] = "1";
      expect(scene.hook.headers).toEqual({});
    }
    expect(scene.hook.when).not.toContain("done");
    expect(scene.hook.groups).toEqual([]);
  });

  it("三个场景在中英文里都有名字", () => {
    for (const scene of HOOK_SCENES) {
      for (const lang of ["zh", "en"] as const) {
        const label = hookSceneLabel(MESSAGES[lang], scene.id);
        expect(label.length, `${lang}/${scene.id}`).toBeGreaterThan(0);
      }
    }
  });
});
