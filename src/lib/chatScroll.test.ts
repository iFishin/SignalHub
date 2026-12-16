import { describe, expect, it } from "vitest";
import {
  isNearBottom,
  isNearTop,
  scrollTopAfterPrepend,
  THREAD_BOTTOM_SLACK,
  THREAD_TOP_SLACK,
} from "./chatScroll";

describe("聊天室线程的滚动判据", () => {
  it("只有贴在底部才算在最新一条，阈值内留余量", () => {
    // 内容 1000、视口 300：scrollTop 700 正好到底
    expect(isNearBottom(1000, 700, 300)).toBe(true);
    expect(isNearBottom(1000, 700 - THREAD_BOTTOM_SLACK, 300)).toBe(true);
    expect(isNearBottom(1000, 700 - THREAD_BOTTOM_SLACK - 1, 300)).toBe(false);
    expect(isNearBottom(1000, 0, 300)).toBe(false);
    // 内容比视口矮时（无法滚动）也算贴底
    expect(isNearBottom(200, 0, 300)).toBe(true);
  });

  it("滑到顶部附近才触发补拉老历史", () => {
    expect(isNearTop(0)).toBe(true);
    expect(isNearTop(THREAD_TOP_SLACK)).toBe(true);
    expect(isNearTop(THREAD_TOP_SLACK + 1)).toBe(false);
    expect(isNearTop(400)).toBe(false);
  });

  it("顶部插进老消息后按高度差把视口钉回原位", () => {
    // 原来在 100，顶上多出 7 张卡片（+560px），就要滚到 660
    expect(scrollTopAfterPrepend(100, 2000, 2560)).toBe(660);
    // 空页 / 高度没变：不动
    expect(scrollTopAfterPrepend(100, 2000, 2000)).toBe(100);
    // 高度反而变小（异常情况）不往回拽
    expect(scrollTopAfterPrepend(100, 2000, 1800)).toBe(100);
  });
});
