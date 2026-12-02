/**
 * 可以上报的状态 —— 与 Rust 侧 `Signal::parse` 接受的集合一致。
 *
 * `stale` / `offline` 不在这里：它们是聚合派生出来的结果，不是外部程序该声称的
 * 状态。dev 调试快捷键也只该遍历这一个列表。
 */
export const REPORTABLE_SIGNALS = [
  "idle",
  "thinking",
  "working",
  "done",
  "attention",
  "permission",
  "error",
  "off",
] as const;

export type ReportableSignal = (typeof REPORTABLE_SIGNALS)[number];

/**
 * 聚合可能出现的全部状态，含派生状态。灯球按这个取色。
 *
 * 注意 `off` 只出现一次 —— 它既是一个可上报的状态（上报它等于清除该会话），
 * 也是暂停时的聚合值。早先这里把它在派生前缀和可上报列表里各写了一遍，
 * 于是颜色页多出一行重复的取色器。
 */
export const SIGNALS = [
  "offline",
  "stale",
  ...REPORTABLE_SIGNALS,
] as const;

export type SignalState = (typeof SIGNALS)[number];

/**
 * 能给**系统通知**挑的状态：`SIGNALS` 去掉 `offline` / `off`。
 *
 * 那两个不代表「发生了什么」——`offline` 是「一个组都没有 / 全被静音」时的兜底，
 * `off` 是「用户自己按了暂停」。勾上只会得到「你暂停时提醒你暂停了」这种噪音。
 *
 * Rust 侧是 `config::NOTIFY_STATES`，两边集合必须一致：界面能勾的项在那边被丢掉
 * 的话，用户点了半天没反应。这里是**推导**出来的，不是另抄一份表 —— 所以只有
 * 那条「去掉两个」的规则需要两边同步。
 */
export const NOTIFY_STATES: readonly SignalState[] = SIGNALS.filter(
  (state) => state !== "offline" && state !== "off",
);

export interface SessionView {
  id: string;
  state: SignalState;
  agent: string | null;
  cwd: string | null;
  /**
   * 会话标题。内置智能体从 transcript 里读用户改的名字（见 Rust `session_titles.rs`），
   * 外部上报方也可以直接带。缺省表示没拿到，不是「名字就是空」。
   */
  name?: string | null;
  message: string | null;
  age_ms: number;
  /**
   * 仅 `stale` 会话有值：距被删除还剩多少宽限期，1.0 = 刚转 stale，0.0 = 即将消失。
   * 由服务端算好，前端不必复刻 TTL 常量。
   */
  stale_progress: number | null;
  /**
   * 这条会话来自哪台远程机器（多机中枢）。`null` / 缺省 = 本机会话。
   *
   * 前端靠它做两件事：收件箱那一行加机器徽章、**把「跳转到终端」关掉** ——
   * 那个 `cwd` 在对端机器上，在本机打开只会是一个不存在的目录。
   */
  machine?: string | null;
}

/**
 * 一个组在灯球上的样子：一块牌。
 *
 * `groups` 由服务端按优先级排好（最紧急在最前），前端**不要再排** ——
 * 窗口高度取决于「哪几块牌可见」，两边必须算出同一批。
 */
export interface GroupView {
  name: string;
  /**
   * 默认显示名。**只有「按会话分组」出来的组才有** —— 那种组的 `name` 是一个
   * 会话 id（多半是 UUID），直接画在牌上没法看，所以服务端给出「目录末段 · 智能体」。
   *
   * 顺序是「项目在前」：牌宽固定、名字一定被截断，而同一个智能体开好几个窗口时
   * 智能体名是重复的，能区分的只有项目名。
   *
   * 优先级：用户在「会话 → 各组的显示」里改的名字 > 这个 > `name`。
   * 见 `lib/lampSort.ts` 的 `labelOf`。
   */
  default_label: string | null;
  aggregate: SignalState;
  message: string | null;
  /** 这一组进入当前状态的时间（epoch 毫秒），牌上的「已持续」由它算 */
  since_ms: number;
  /**
   * 这一组沉默到哪一步了。1.0 = 刚转 `stale`，0.0 = 即将被删除。
   *
   * **取的是决定聚合那个会话的**（灯上的圆点就是因为它才变 `stale`）。只有这一组
   * 的聚合真是 `stale` 时才有值 —— 组内还有更高优先级的会话时，画不出环来。
   *
   * 由服务端算好：要自己算就得复刻一遍 TTL 与宽限期常量。
   */
  stale_progress: number | null;
  /**
   * 这一组被「推迟」到哪个时刻（epoch 毫秒），0 = 没推迟。
   *
   * **只影响这一行怎么画**：牌变淡、不闪、「已持续」那一格换成倒计时。聚合、
   * 排序、通知、转发、统计都不看它 —— 推迟不是状态，它描述的是「用户此刻想不想
   * 被打扰」，不是「智能体在干什么」。见 Rust 侧 `state::Store::snooze`。
   *
   * 给的是绝对时刻而不是剩余毫秒：前端自己有时钟，比一个会在传输途中变旧的长度
   * 可靠（快照不是每次变化都推）。
   */
  snooze_until_ms: number;
  sessions: SessionView[];
}

/** 与 Rust 侧 state::Snapshot 对应。 */
export interface Snapshot {
  /** 所有组里最高的那个 —— 与分组无关，通知和钩子用它 */
  aggregate: SignalState;
  paused: boolean;
  since_ms: number;
  message: string | null;
  /**
   * 最近一次「完成」的墙钟时刻（epoch 毫秒），从没完成过是 0。
   *
   * 只在**一个会话都没有**的时候有用：那一刻灯要说「没有智能体在上报」，而这句话
   * 对「三分钟前刚干完活」的人是错的。`done` 的牌到期是被整个删掉的，会话一没，
   * 这份记忆就是唯一还记得「刚完成」的东西（见 `signals.ts` 的 `justFinishedLabel`）。
   */
  last_done_ms: number;
  groups: GroupView[];
}
