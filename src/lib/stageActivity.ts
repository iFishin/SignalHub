/**
 * 展示模式顶部那条「最近 15 分钟」活动条的数据。
 *
 * 它回答的是一个**一句话说不清、一张小图一眼就懂**的问题：这段时间是在密集
 * 推进，还是整屏已经停了半小时。单纯看「已持续 12m」分不出这两种状态 ——
 * 每一组都停着，和每一组都在动，如果只看当前快照，画面可以一模一样。
 *
 * **输入只是事件流水**（`get_events`，和收件箱同一条通道）。事件里只有
 * `ts_ms` / `session` / `state` / `kind`，没有命令内容 —— 所以这一层天生不碰
 * 脱敏边界，不需要再给它一个开关之外的限制。
 */

/** 一格一分钟，一共 15 格。改这个数要同时改 `stage.css` 的 `.stage-bar` 宽度。 */
export const ACTIVITY_MINUTES = 15;

const MINUTE_MS = 60_000;

/** 活动条的时间窗（毫秒）。只留窗口内的事件，原始数组用完即丢。 */
export const ACTIVITY_WINDOW_MS = ACTIVITY_MINUTES * MINUTE_MS;

/**
 * 把事件分到 15 个一分钟的桶里，**最后一格是「刚刚这一分钟」**。
 *
 * `anchorMs` 由调用方给（展示窗口每 30 秒拉一次事件时顺手记下 `Date.now()`），
 * 这里**不读时钟** —— 这是 issue #34 验收第 3 条：桶不能跟着每秒的 `useNow`
 * 重算。一秒重排一次整条，既白烧 CPU，也会让那条刚稳定下来的图形抖动。
 *
 * 边界取左闭右开：`(anchor − 15min, anchor]`。正好落在锚点上的事件算「现在」，
 * 正好落在 15 分钟前的那个不算 —— 否则窗口永远是 16 格，第一格还总是 1。
 */
export function activityBuckets(
  events: readonly { ts_ms: number }[],
  anchorMs: number,
): number[] {
  const buckets = new Array<number>(ACTIVITY_MINUTES).fill(0);
  if (!Number.isFinite(anchorMs)) return buckets;
  const start = anchorMs - ACTIVITY_WINDOW_MS;
  for (const event of events) {
    const ts = event.ts_ms;
    if (!Number.isFinite(ts) || ts <= start || ts > anchorMs) continue;
    // 理论上 `index` 落在 0..14，但 `ts` 是墙钟：系统时间被改过时可能出现
    // 略超出的值。夹一下比抛错好 —— 这条图是纯装饰性的。
    const index = Math.min(ACTIVITY_MINUTES - 1, Math.floor((ts - start) / MINUTE_MS));
    buckets[index] += 1;
  }
  return buckets;
}

/** 一条活动条里最密的那个桶。全空时返回 0（渲染侧据此画一条淡底线）。 */
export function peakBucket(buckets: readonly number[]): number {
  return buckets.reduce((max, count) => (count > max ? count : max), 0);
}
