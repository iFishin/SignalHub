/**
 * 完成回执的界面模型。
 *
 * 与 Rust `finished::FinishedState` / `FinishedRow` 一一对应。数据源是事件流水，
 * 不是状态机 —— 所以这里的行可以在会话早就消失之后仍然存在。
 *
 * 它是**旁路信息**：不参与 `buildInbox` 的分段、不进 `Snapshot`、不参与灯的颜色
 * 或排序。灯上只从 `groups` 派生一枚静态小点，收件箱把 `rows` 画成一段。
 */

export interface FinishedRow {
  session: string;
  /** 原始组名。显示时走 `labelOf`（和收件箱其它行一致）。 */
  group: string;
  agent: string;
  cwd: string;
  message: string;
  /** 进入 done 的墙钟时刻（epoch 毫秒）。 */
  done_ms: number;
  /** 空串 = 本机。 */
  machine: string;
}

export interface FinishedState {
  enabled: boolean;
  rows: FinishedRow[];
  /** 有未读回执的原始组名，已排序去重。 */
  groups: string[];
  read_at_ms: number;
}

export const EMPTY_FINISHED: FinishedState = {
  enabled: false,
  rows: [],
  groups: [],
  read_at_ms: 0,
};

/**
 * 这块牌要不要挂「最近完成」的小点。
 *
 * 判据是**组级 + 二元**：只要这个组有未读回执就挂，不数条数、不算年龄、不闪。
 * 用户要的是「回来时扫一眼能发现刚才有东西跑完」，不是再做一个未读计数器 ——
 * 数字和动画都会把这条路变成新的打扰源。
 *
 * `done_ms` 的年龄筛选由 Rust 侧按 `finished_ttl_hours` 做掉了，前端不重复算时钟。
 */
export function groupHasFinished(
  state: FinishedState | null | undefined,
  group: string,
): boolean {
  if (!state?.enabled || !group) return false;
  return state.groups.includes(group);
}

/** 有任何未读回执吗。占位牌（组名为空）用它挂点。 */
export function hasAnyFinished(state: FinishedState | null | undefined): boolean {
  return Boolean(state?.enabled && state.rows.length > 0);
}
