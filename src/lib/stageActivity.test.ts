import { describe, expect, it } from "vitest";
import { ACTIVITY_MINUTES, ACTIVITY_WINDOW_MS, activityBuckets, peakBucket } from "./stageActivity";

/**
 * 活动条的边界全在那一条时间窗上：`(anchor − 15min, anchor]`。
 *
 * 错一格不会报错，只会在投屏上得到一条「第一格永远是满的」或者「窗口其实是
 * 16 格」的条 —— 而那条是被当作「这段时间有多密」来读的，错一格等于说错话。
 */
describe("展示模式的 15 分钟活动条", () => {
  const MINUTE = 60_000;
  const anchor = 1_700_000_000_000;

  it("没有事件时是 15 个空格", () => {
    const buckets = activityBuckets([], anchor);
    expect(buckets).toHaveLength(ACTIVITY_MINUTES);
    expect(buckets.every((count) => count === 0)).toBe(true);
    expect(peakBucket(buckets)).toBe(0);
  });

  it("正好落在锚点上的事件算「刚刚这一分钟」（最后一格）", () => {
    const buckets = activityBuckets([{ ts_ms: anchor }], anchor);
    expect(buckets[ACTIVITY_MINUTES - 1]).toBe(1);
  });

  it("正好 15 分钟前的那条不算（左闭右开）", () => {
    const oldest = activityBuckets([{ ts_ms: anchor - ACTIVITY_WINDOW_MS }], anchor);
    expect(peakBucket(oldest)).toBe(0);
    const justInside = activityBuckets([{ ts_ms: anchor - ACTIVITY_WINDOW_MS + 1 }], anchor);
    expect(justInside[0]).toBe(1);
  });

  it("按分钟分桶，同一分钟里的事件累加", () => {
    const buckets = activityBuckets(
      [
        // 「3 分钟前」这一分钟 = [anchor−3min, anchor−2min)，从右数第 3 格
        { ts_ms: anchor - MINUTE * 3 },
        { ts_ms: anchor - MINUTE * 3 + 1_000 },
        { ts_ms: anchor },
      ],
      anchor,
    );
    expect(buckets[ACTIVITY_MINUTES - 3]).toBe(2);
    expect(buckets[ACTIVITY_MINUTES - 1]).toBe(1);
    expect(peakBucket(buckets)).toBe(2);
  });

  it("未来的事件不画（时钟被改过时不该冒出「还没发生」的密度）", () => {
    const buckets = activityBuckets([{ ts_ms: anchor + MINUTE }], anchor);
    expect(peakBucket(buckets)).toBe(0);
  });

  it("锚点无效时返回空格而不是抛错", () => {
    expect(peakBucket(activityBuckets([{ ts_ms: anchor }], Number.NaN))).toBe(0);
  });

  it("事件顺序不影响结果（流水是倒序给的）", () => {
    const events = [
      { ts_ms: anchor - MINUTE },
      { ts_ms: anchor - MINUTE * 5 },
      { ts_ms: anchor - MINUTE * 2 },
    ];
    expect(activityBuckets(events, anchor)).toEqual(
      activityBuckets([...events].reverse(), anchor),
    );
  });
});
