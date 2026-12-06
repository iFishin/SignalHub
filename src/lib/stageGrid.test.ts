import { describe, expect, it } from "vitest";
import { clipToCapacity, resolveStageLayout, stageColumns, STAGE_CAPACITY } from "./stageGrid";

/**
 * 这组断言的用处不是「算得对」，而是**别退化回 auto-fit**：列数一旦交给 CSS，
 * 5 组会排成 4 + 1、9 组排成 4 + 4 + 1，而这两种排法在真机上都很难看，却不会有
 * 任何报错。
 */
describe("展示模式的列数", () => {
  it("1..12 组各自排成挑好的那一种", () => {
    const expected = [1, 1, 2, 3, 2, 3, 3, 4, 4, 3, 5, 4, 4];
    for (let count = 0; count < expected.length; count += 1) {
      expect(stageColumns(count)).toBe(expected[count]);
    }
  });

  it("12 组以内不留孤零零一张", () => {
    for (let count = 4; count <= 12; count += 1) {
      // 「最后一行恰好 1 张」= count % cols === 1
      expect(count % stageColumns(count)).not.toBe(1);
    }
  });

  it("列数永远不超过组数", () => {
    for (let count = 1; count <= 60; count += 1) {
      expect(stageColumns(count)).toBeGreaterThanOrEqual(1);
      expect(stageColumns(count)).toBeLessThanOrEqual(count);
    }
  });

  it("长尾组数按方阵走，不是一条窄带", () => {
    expect(stageColumns(16)).toBe(4);
    expect(stageColumns(25)).toBe(5);
    expect(stageColumns(30)).toBe(6);
  });

  it("拿到脏数据不抛错", () => {
    expect(stageColumns(Number.NaN)).toBe(1);
    expect(stageColumns(Number.POSITIVE_INFINITY)).toBe(1);
    expect(stageColumns(-3)).toBe(1);
    expect(stageColumns(2.7)).toBe(2);
  });
});

/**
 * `auto` 是默认值，所以它落错档没人会去设置里改 —— 只会觉得「投屏那张板怪怪的」。
 * 三条阈值对着会议里的真实组数：1–3 组很常见（就一个东西在跑），4–12 组是正常
 * 并行，13 组以上格子已经小到读不出组名。
 */
describe("展示模式的版式", () => {
  it("auto 在 1 / 5 / 12 组是主次 / 网格 / 网格，13 组才切单列", () => {
    expect(resolveStageLayout("auto", 1)).toBe("hero");
    expect(resolveStageLayout("auto", 3)).toBe("hero");
    expect(resolveStageLayout("auto", 4)).toBe("grid");
    expect(resolveStageLayout("auto", 9)).toBe("grid");
    // 10–12 组网格还放得下、字也还读得出：提前切单列只会凭白截掉两三组
    expect(resolveStageLayout("auto", 12)).toBe("grid");
    expect(resolveStageLayout("auto", 13)).toBe("list");
  });

  it("手动档不被组数覆盖", () => {
    // 用户按下的那一档是对现场判断，不该被下一批线上来的组数悄悄改掉
    expect(resolveStageLayout("grid", 1)).toBe("grid");
    expect(resolveStageLayout("hero", 12)).toBe("hero");
    expect(resolveStageLayout("list", 2)).toBe("list");
  });

  it("0 组与脏数据落到网格（那时画的是空态）", () => {
    expect(resolveStageLayout("auto", 0)).toBe("grid");
    expect(resolveStageLayout("auto", Number.NaN)).toBe("grid");
    expect(resolveStageLayout("auto", -4)).toBe("grid");
  });

  it("每档容量都真的画得下（截断只发生在超出时）", () => {
    for (const [layout, capacity] of Object.entries(STAGE_CAPACITY)) {
      const exact = Array.from({ length: capacity }, (_, i) => i);
      expect(clipToCapacity(exact, layout as keyof typeof STAGE_CAPACITY).hidden).toBe(0);
    }
  });

  /**
   * 截断必须发生在排序**之后**：被砍掉的永远是离用户最远的那几组。这里用一个
   * 递增序模拟 `orderVisible` 的结果，确认留下的是**前缀**而不是随机子集。
   */
  it("超容量时留前缀并报出被截掉的条数", () => {
    const cards = Array.from({ length: 12 }, (_, i) => i);
    const clipped = clipToCapacity(cards, "list");
    expect(clipped.shown).toEqual([0, 1, 2, 3, 4, 5, 6]);
    expect(clipped.hidden).toBe(5);
    // 总数守恒 —— 底部那行「另有 N 组」用的是这个数
    expect(clipped.shown.length + clipped.hidden).toBe(cards.length);
  });
});
