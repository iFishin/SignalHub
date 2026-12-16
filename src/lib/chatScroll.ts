/**
 * 聊天室线程的滚动判据：纯函数，和 DOM / React 分开，边界靠单测钉住。
 *
 * 三个阈值：
 * - 离底部多近还算「贴在最新一条」：范围内来新消息继续自动跟随，不弹跳转按钮；
 * - 离开底部之后新到的消息累计成「N 条新消息」按钮（计数在 `useThreadScroll`）；
 * - 离顶部多近开始向上补一页老历史；插到顶部后按高度差把视口钉回原来那条。
 */

/** 离底部多少像素内算「还在最新一条」。留一点余量给滚动条取整与行高误差。 */
export const THREAD_BOTTOM_SLACK = 36;

/** 离顶部多少像素内开始补拉更早一页。 */
export const THREAD_TOP_SLACK = 120;

/** 滚动位置是否贴在底部（最新一条）。 */
export function isNearBottom(
  scrollHeight: number,
  scrollTop: number,
  clientHeight: number,
  slack = THREAD_BOTTOM_SLACK,
): boolean {
  return scrollHeight - scrollTop - clientHeight <= slack;
}

/** 滚动位置是否到了顶部附近（该补老历史了）。 */
export function isNearTop(scrollTop: number, slack = THREAD_TOP_SLACK): boolean {
  return scrollTop <= slack;
}

/**
 * 顶部插进一截老消息之后，要把 `scrollTop` 补到多少才能让眼前那条消息不动。
 * 新增的高度差全部补进 `scrollTop`；高度没变（比如空页）原样返回。
 */
export function scrollTopAfterPrepend(
  oldTop: number,
  oldHeight: number,
  newHeight: number,
): number {
  return oldTop + Math.max(0, newHeight - oldHeight);
}
