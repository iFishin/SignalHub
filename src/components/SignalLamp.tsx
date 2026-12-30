import { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { inTauri } from "../lib/env";
import { requestSettingsTab } from "../lib/settingsIntent";
import { signalLabel, justFinishedLabel } from "../lib/signals";
import { useLang, useMessages, type Messages } from "../lib/i18n";
import { lampVars, resolveShapes, resolveHaloAnimations, toneOf, cornerLights, edgeLightKinds, edgeBlinks, lightBlink, rhythmDelay, type LightContext } from "../lib/lampStyle";
import { transitions, type SignSignature } from "../lib/lampTransitions";
import { whyLines } from "../lib/lampWhy";
import { labelOf, labelPrefOf, orderVisible, worstState, type LabelPref } from "../lib/lampSort";
import { useNow } from "../lib/useNow";
import { formatRemaining } from "../lib/age";
import { useToggles } from "../lib/useToggles";
import { groupHasFinished, hasAnyFinished, type FinishedState } from "../lib/finished";
import { ApprovalBubble, MAX_APPROVAL_BUBBLES } from "./ApprovalBubble";
import { Icon } from "./Icon";
import { LampMenu } from "./LampMenu";
import type { Approval } from "../lib/useApprovals";
import type { GroupMeta, Settings } from "../lib/useSettings";
import type { GroupView, SignalState } from "../lib/types";
import { meetingTint } from "../lib/rules";

/** 超过这个位移就算拖窗口（右键也算「不是一次短按」），否则算点击。 */
const DRAG_THRESHOLD_PX = 4;
/**
 * **右键**按住多久算长按（呼出圆环菜单）。
 *
 * 480ms：比 macOS 的长按（约 500ms）略早一点，压下去到「觉得它该出来了」
 * 之间不用等太久；又明显长于一次有意的右键，不会误触。
 *
 * **左键不参与长按。** 左键上「按住 → 顿一下 → 再移动」就是真实的拖动起手，
 * 而旧的判据只看「480ms 内有没有移动超过 4px」—— 22px 的小目标上几乎每次
 * 拖动都先顿一下，菜单就抢在拖动前面弹出来（issue #42）。现在拖拽独占左键，
 * 长按搬到右键：右键按着不动本来就没有别的含义。
 */
const LONG_PRESS_MS = 480;
/** 跃迁脉冲的时长（ms）。必须和 lamp.css 里 `edge-flash` 的一致。 */
const PULSE_MS = 420;

interface Props {
  aggregate: SignalState;
  groups: GroupView[];
  /**
   * 整份设置都传进来，而不是拆成一堆 prop。
   * 外观（大小 / 形态 / 形状 / 安静 / 透明度 / 节奏）和配色都要用，拆开传只会越来越长。
   */
  settings: Settings;
  /** 监控暂停中。灯上要给一个持续可见的提示 —— 颜色上 `off` 和 `offline` 太近。 */
  paused: boolean;
  /**
   * 等着你点的审批（从灯上审批，见 `useApprovals`）。
   *
   * **只在主灯上传**：气泡是「有没有事要我做」，和某一组无关 —— 而组灯是给
   * 「这一组现在怎么样」用的。多灯模式下主灯仍然是那一盏（它退成全局灯）。
   */
  approvals?: Approval[];
  onDecide?: (id: string, decision: "allow" | "deny") => void;
  /**
   * 最近一次「完成」的墙钟时刻（epoch 毫秒），0 = 没见过。
   *
   * 只在**一组都没有**的时候用：那一刻占位牌说的是「没有智能体在上报」，而刚干完
   * 活的人想看的恰恰是「刚完成」。`done` 的牌到期是被整个删掉的，会话没了之后
   * 这份记忆是唯一还知道「刚完成」的东西（见 `lib/signals.ts`）。
   */
  lastDoneMs: number;
  /**
   * 完成回执。只是「有没有未读完成」这一件事，灯上据此挂一枚**静态**小点。
   *
   * 刻意不做成逐条 / 带数字 / 带动画：那是另一个未读角标，会把「回来能查到」
   * 变成「又被催了一遍」。用户要的只是扫一眼发现「刚才有东西跑完了」。
   */
  finished?: FinishedState | null;
  /**
   * 多灯模式下这一盏的组名。`null` = 主灯看全局。
   * 组灯只认自己那组的回执，否则每盏灯都亮同一个点，点失去了指向。
   */
  groupFilter?: string | null;
  /**
   * 未读留言（Call Me）的条数。0 = 不画那一格。
   *
   * **只在主灯上传**，理由和 `approvals` 一样：一封信不属于任何一组，而组灯是
   * 「这一组现在怎么样」。多灯模式下主灯仍然是那一盏（它退成全局灯）。
   *
   * 它是灯上**唯一不代表「组」的东西**：形状不是状态形状（一个方框 + 信笺图标），
   * 不上状态色、不闪、不参与聚合 —— 它只回答「有人在你的文章下面留了话」。
   * 尺寸是 Rust 按「多一行 / 多一格」算的（`window_size_with_mail` /
   * `collapsed_window_size` 的 badges），所以这里画不画必须和 `mailUnread > 0`
   * 是同一个判断，差一格就会被窗口裁掉。
   */
  mailUnread?: number;
  /**
   * 房间里 **@human** 的未读条数。0 = 不画那一格。
   *
   * 和 `mailUnread` 同一套纪律与同一份几何预算：只在主灯上、共用
   * `lamp_show_mail` 开关、只数点名人类的未读（普通发言不上灯，否则灯会成为
   * 聊天记录计数器）。Rust 的 `lamp_chat_unread` 与这里必须逐字同判据。
   */
  chatUnread?: number;
  /**
   * 演示 / 预览模式：**只画，不动真东西**。
   *
   * 演示窗口和设置里的「演示」页复用这同一个组件，为的是画面永远和真灯一致。
   * 但拖拽、单击折叠、右键菜单、清组这些交互全都得关掉 ——
   * 它们是「操作这个应用」，不是「看这个应用长什么样」。默认 false，真灯一行不改。
   */
  preview?: boolean;
  /**
   * 预览里要不要假装在点击穿透。穿透是这台机器的**瞬态**状态，不进 Settings，
   * 演示剧本却需要画那一枚角灯 —— 所以给一个只在 `preview` 下生效的覆盖值。
   * 不传 = 预览里一律当没穿透。
   */
  previewPassThrough?: boolean;
}

/** 首次启动引导只记一次。存 localStorage 而不是设置里：它纯粹是「这个窗口有没有
 *  打扰过你」，不该进配置导出、也不该跨机器同步。 */
const FIRST_RUN_KEY = "signalhub.firstRunGuideDone";

function useFirstRunGuide(visible: boolean) {
  const [dismissed, setDismissed] = useState(() => {
    try {
      return localStorage.getItem(FIRST_RUN_KEY) === "1";
    } catch {
      return false;
    }
  });
  const dismiss = () => {
    setDismissed(true);
    try {
      localStorage.setItem(FIRST_RUN_KEY, "1");
    } catch {
      // 隐私模式下记不住就算了，这次会话里 setDismissed 仍然生效
    }
  };
  return { show: visible && !dismissed, dismiss };
}

/**
 * 「已持续多久」。牌上那一段短文本，所以只给一个单位、不写秒。
 *
 * `now` 由调用方传进来（见 `useNow`），**不在这里读 `Date.now()`** —— 那样它就只
 * 在重绘时才被求值，而这个组件只在状态变化时重绘，于是永远显示 0s。
 */
function formatAge(sinceMs: number, now: number): string {
  if (!sinceMs) return "";
  const seconds = Math.max(0, Math.round((now - sinceMs) / 1000));
  if (seconds < 60) return `${seconds}s`;
  const minutes = Math.floor(seconds / 60);
  if (minutes < 60) return `${minutes}m`;
  const hours = Math.floor(minutes / 60);
  return hours < 24 ? `${hours}h` : `${Math.floor(hours / 24)}d`;
}

/** 「+N」标记的悬停说明：只说得出「还有几组」，说得出是哪几组。
 *
 *  这是灯上**唯一**保留的原生 `title`。根容器上那条全窗口 tooltip 已移除
 *  （2026-11-17，当时的理由是折叠态 hover 会展开、tooltip 正好盖上去；那个
 *  悬停展开后来也删了，见 issue #42，但这条结论不变：展开后牌面自带组名 /
 *  状态 / 消息，一条盖满整窗的 tooltip 只是冗余遮挡）。这条挂在 `+N` 小标记上，
 *  说的是牌上确实看不见的信息，留着。和已删的那条用途不同 —— 复用一个字符串
 *  会让语义糊掉。 */
function moreGroupsTip(
  m: Messages,
  hidden: GroupView[],
  meta: Record<string, GroupMeta>,
  labelPref: LabelPref,
): string {
  return [m.moreGroups(hidden.length), m.moreGroupsLead + hidden.map((g) => labelOf(g, meta, labelPref)).join(", ")].join(
    "\n",
  );
}

/**
 * 沉默进度 → CSS 变量 `--progress`。
 *
 * `lamp.css` 的 `ring` 形状用它算 `conic-gradient` 的弧长（1.0 = 满圈，
 * 0.0 = 环消失）。只有 `stale` 组才有值，别的状态不设这个变量 —— CSS 那边
 * 有 `var(--progress, 1)` 兜底，缺省就是满圈。
 *
 * **返回 `undefined` 而不是 `{}`**：React 会把 `undefined` 当成「不设 style」，
 * 省掉一个空的 `style` 属性；而在 `{}` 和 `undefined` 之间来回切换会让 React
 * 多碰一次 DOM。
 */
function progressStyle(group: GroupView): React.CSSProperties | undefined {
  if (group.stale_progress === null) return undefined;
  return { "--progress": String(group.stale_progress) } as React.CSSProperties;
}

/** 牌尾那几枚小动作必须**吃掉鼠标事件**。
 *
 *  `useDragOrClick` 挂在 `.lamp-root` 上：事件冒上去，按下会开始记拖拽原点、松开
 *  会被当成「点了一下灯」→ 折叠。所以 mousedown / mouseup / click 三个都要拦。
 */
function stopMouse(event: React.MouseEvent) {
  event.stopPropagation();
}

/**
 * 「交互岛」：挂了这个属性的区域里，按住**既不拖窗口、也不算单击**。
 *
 * 和上面 `stopMouse` 的分工：一个元素一个按钮的拦截适合牌尾那几枚小动作（它们
 * 各自独立、数量固定）；而整块气泡是一串会变的东西（三条审批、每条一排按钮、
 * 还能展开成理由选择器），逐个往上挂 `stopMouse` 迟早漏一个 —— 漏掉的那个就
 * 会「按下去顺手把灯折了」。
 *
 * **为什么必须在 `mousedown` 这一步就判**：`useDragOrClick` 是「按下记原点 →
 * 松手判单击」，按下时不记，后面 mousemove / mouseup 自然都当没发生过。审批那枚
 * 「危险命令的允许」要按住 0.8 秒，按住期间鼠标挪一两像素是常态；如果只在
 * `click` 上拦，那 0.8 秒的按下早把拖拽原点记下了，一口气松手就是「拖完再点一下」。
 */
const ISLAND_SELECTOR = "[data-lamp-island]";

/** 这次按下是不是落在交互岛里。 */
function inIsland(target: EventTarget | null): boolean {
  return target instanceof Element && target.closest(ISLAND_SELECTOR) !== null;
}

/**
 * 左键：拖窗口，或者单击。**没有长按**。
 *
 * 不能用 `data-tauri-drag-region`：它让系统在 mousedown 时接管鼠标，之后的
 * click 事件就不可靠了 —— 于是「点一下折叠」会时灵时不灵。改成自己判断：
 * 按下后位移超过阈值才算拖拽（此时才把拖拽交给系统），否则算点击。
 *
 * **单击是立刻执行的，没有等待窗口。** 这一版之前是「单击等 280ms 看是不是
 * 双击」，因为那时单击开收件箱、双击折叠，两者不能同时发生。现在折叠挪到了
 * 单击、双击取消（单击已经是折叠，双击等于折叠两次，纯属噪音），那 280ms
 * 就没有存在的理由了 —— 去掉它，点一下灯牌立刻就有反应。
 *
 * 只认主键 —— 右键那条时间线在 `useRightPress` 里，两边不共享状态。
 */
function useDragOrClick(onClick: () => void) {
  const origin = useRef<{ x: number; y: number } | null>(null);
  const dragging = useRef(false);

  return {
    onMouseDown: (event: React.MouseEvent) => {
      if (event.button !== 0) return; // 只认主键
      if (inIsland(event.target)) return; // 气泡里：不拖、也不算点灯
      origin.current = { x: event.clientX, y: event.clientY };
      dragging.current = false;
    },
    onMouseMove: (event: React.MouseEvent) => {
      if (!origin.current || dragging.current) return;
      const moved = Math.hypot(
        event.clientX - origin.current.x,
        event.clientY - origin.current.y,
      );
      if (moved < DRAG_THRESHOLD_PX) return;
      dragging.current = true;
      if (inTauri) {
        getCurrentWindow().startDragging().catch(console.error);
      }
    },
    onMouseUp: (event: React.MouseEvent) => {
      const wasClick = origin.current !== null && !dragging.current;
      origin.current = null;
      dragging.current = false;
      // 松手同样要让开气泡：正常情况下原点在 `mousedown` 那步就没记（见上），
      // 但**按下在灯上、松手在气泡上**（或者上次松手落在窗口外，原点留成了旧值）
      // 时，这一下不该被算作「点灯」。
      if (!wasClick || inIsland(event.target)) return;
      onClick();
    },
  };
}

/** 指针下那一格属于哪一组。`""` = 空白处 / 占位牌 → 灯自己那张菜单。 */
function groupAt(target: EventTarget | null): string {
  const element = target instanceof Element ? target.closest("[data-lamp-group]") : null;
  return element instanceof HTMLElement ? (element.dataset.lampGroup ?? "") : "";
}

/**
 * 右键：短按 = 原来那张原生菜单，按住 `LONG_PRESS_MS` = 圆环菜单。
 *
 * **为什么不能让 `contextmenu` 自己决定**：它在 macOS / WebKit 上是**按下**就发，
 * 在 Windows / WebView2 上是**松开**才发。靠它判定的话，macOS 上菜单会在按下的
 * 那一瞬冒出来，永远等不到长按；所以这里一律 `preventDefault`，由这条时间线
 * 自己决定「什么时候弹、弹哪一张」。
 *
 * 挂在 **capture** 阶段（`onMouseDownCapture`）：牌尾那几枚小动作会
 * `stopPropagation` 掉冒泡，但 capture 是从根往下走，照样收得到按下 —— 原来
 * 在它们上面右键也能弹组菜单，这条不能丢。
 *
 * 松开用 `window` 上的监听：鼠标可能在窗口外松开（拖到屏幕上别处），
 * 挂在自己的节点上就永远等不到那一下。
 */
function useRightPress(onShort: (group: string) => void, onHold: () => void) {
  const press = useRef<{
    group: string;
    x: number;
    y: number;
    timer: number;
    moved: boolean;
  } | null>(null);
  // 两个回调每帧都会变（闭包里带着 rows / now 这些）。用 ref 存最新的一份，
  // 定时器与 window 监听只在按下时注册一次，却总调到这一次渲染的函数 ——
  // 菜单里的「为什么在亮」应该反映按下那一刻的事实。
  const latest = useRef({ onShort, onHold });
  latest.current = { onShort, onHold };
  const detach = useRef<(() => void) | null>(null);

  const settle = (deliverShort: boolean) => {
    const state = press.current;
    press.current = null;
    detach.current?.();
    detach.current = null;
    if (!state) return;
    window.clearTimeout(state.timer);
    // 位移超阈值 = 不是一次「原地右键」，什么都不弹（右键本来也没有拖动语义）
    if (!deliverShort || state.moved) return;
    latest.current.onShort(state.group);
  };

  useEffect(
    () => () => {
      // 卸载时收掉定时器与监听：否则 480ms 后会调一个已经卸载的组件（多灯下
      // 关掉一盏灯时正好撞上）。
      if (press.current) window.clearTimeout(press.current.timer);
      detach.current?.();
    },
    [],
  );

  return {
    onMouseDownCapture: (event: React.MouseEvent) => {
      if (event.button !== 2) return;
      // 按下就先挡掉 webview 自己的右键菜单（dev 下是「重新加载」那种）。
      // `contextmenu` 两个平台时机不同，挡在这里最稳。
      event.preventDefault();
      // 上一轮万一没等到 mouseup（窗口失焦、鼠标被系统抢走），别让它残留
      settle(false);
      const state = {
        group: groupAt(event.target),
        x: event.clientX,
        y: event.clientY,
        timer: 0,
        moved: false,
      };
      press.current = state;

      const onMove = (move: MouseEvent) => {
        if (Math.hypot(move.clientX - state.x, move.clientY - state.y) >= DRAG_THRESHOLD_PX) {
          state.moved = true;
        }
      };
      const onUp = (up: MouseEvent) => {
        if (up.button !== 2) return;
        settle(true);
      };
      window.addEventListener("mousemove", onMove);
      window.addEventListener("mouseup", onUp);
      detach.current = () => {
        window.removeEventListener("mousemove", onMove);
        window.removeEventListener("mouseup", onUp);
      };

      state.timer = window.setTimeout(() => {
        // 长按成立：菜单一开窗口就换成正方形，鼠标相对位置跟着变 —— 之后的
        // 位移不再有意义，松手也不再算一次短按（所以这里就收掉这条时间线）。
        press.current = null;
        detach.current?.();
        detach.current = null;
        latest.current.onHold();
      }, LONG_PRESS_MS);
    },
  };
}

/**
 * 弹某一组的右键菜单。菜单本身是原生的，见 Rust 侧的 `menu.rs`。
 *
 * 组名用的是**按下那一刻**命中的那一格（`data-lamp-group`），不是松开那一刻的
 * 位置 —— 菜单该跟着你按的地方走，哪怕手指已经把菜单「拖」出去几像素。
 */
function openGroupMenu(group: string, why: string[] = []) {
  if (!inTauri) return;
  // 占位那块牌的名字是空的，它不对应任何真实的组 —— 组菜单对它只会藏掉一个叫 ""
  // 的组，什么也不会发生。这时弹的是**灯自己那张菜单**：第一次装上、还没接任何
  // 上报方时，这是灯上唯一能进设置的地方。
  if (group) {
    invoke("open_group_menu", { group, why }).catch(console.error);
  } else {
    invoke("open_lamp_menu").catch(console.error);
  }
}

/** 灯自己那张（空白处 / 占位牌 / 小动作那一带）。 */
function openLampMenu() {
  if (!inTauri) return;
  invoke("open_lamp_menu").catch(console.error);
}

export function SignalLamp({
  aggregate,
  groups,
  settings,
  paused,
  approvals,
  onDecide,
  lastDoneMs,
  finished,
  groupFilter = null,
  mailUnread = 0,
  chatUnread = 0,
  preview = false,
  previewPassThrough = false,
}: Props) {
  // 待审批的条数：Rust 的 `approval_area` 按**同一个数**给窗口留高度（见 lamp.css
  // 的 `--bubble-h`）。数错了就是气泡被裁掉一半 —— 而那两个按钮是唯一的出路。
  const pending = approvals?.length ?? 0;
  const { size, quiet, collapsed, show, hidden_groups } = settings;
  // 灯上同时画几块牌：与 Rust `Settings::max_signs` 读同一个值。截断、折叠点数、
  // +N 判据全用它，窗口高度也是按它算的 —— 这里多画一块就会被裁掉。
  const maxSigns = settings.max_signs;
  // 折叠态的两个旋钮。展开态一律不读它们 —— 牌永远是竖着叠的一块板。
  const foldAxis = settings.fold_axis;
  const foldLabel = settings.fold_label;
  const m = useMessages();
  const lang = useLang();
  // 完成回执：这盏灯上有没有还没看过的完成。演示 / 预览里不画 —— 那是这台机器的
  // 真实未读，不是「灯长什么样」。组灯只看自己那组，主灯看全局；`groupFilter`
  // 为 "" 的假组（空格）走全局分支。
  //
  // 它是**灯级**事实，不是组的属性：回执里的组往往已经从灯上消失，而那正是
  // 它要回答的场景。所以下面只挂在最后一块牌上（含没有会话时的占位牌），
  // 不按组名逐块挂 —— 否则多组完成就变成绩分板，和「不数条数」冲突。
  const finishedMark = !preview && (
    groupFilter ? groupHasFinished(finished, groupFilter) : hasAnyFinished(finished)
  );
  // 穿透也能从托盘和全局快捷键改，所以订阅而不是读一次 —— 配了「穿透」角灯的
  // 那一刻必须立刻跟着变。**牌上那枚常驻的 ban 角标已经删掉了**（0.6.4）：现在
  // 它只是四角里可选的一枚灯，用户没挂就不显示；状态本身仍能进托盘菜单和右键菜单。
  const toggles = useToggles();
  // 演示里不继承本机的「点击穿透」：那是这台机器的真实状态，不该出现在一段和
  // 产品无关的剧本里。hook 仍然无条件调用（React 规则），只是读的时候盖掉；
  // 剧本想演示这枚角灯时用 `previewPassThrough` 显式打开。
  const passThrough = preview ? previewPassThrough : toggles.pass_through;
  // 展示模式期间灯被一整块大屏盖住，气泡既看不见也点不到；Rust 的 `approval_area`
  // 同时归零（审批本身还留在登记表里，退出后原样回来）。演示里不继承本机状态。
  const stageOn = preview ? false : toggles.stage;
  // 窗口高度只按**画出来的**条数留（Rust 的 `approval_area` 同样夹到 3 条）。
  // 用真实条数算留白的话，4 条以上时牌子和气泡会叠在一起 —— 多出来的那几条
  // 本来就不画（见 `ApprovalBubble`）。
  // 穿透 / 展示模式时两边一起归零：那两个按钮本来就点不到，白占的高度是纯粹的遮挡。
  const bubbles = passThrough || stageOn ? 0 : Math.min(pending, MAX_APPROVAL_BUBBLES);

  // 形状是逐状态的（一个窗口里多块牌可以不一样），所以先整份算出来，再按每块牌
  // 的状态取。颜色和动画走 lampVars 的 CSS 变量，shape走元素属性 —— 形状不是
  // 「一个值」，没法塞进一个根变量里。
  const shapes = resolveShapes(settings);
  // 牌上的名字和「+N」那一行必须说同一个名字。标题偏好从整份设置里
  // 只取两项，别的组件（收件箱 / 分组页）也走同一个 `labelPrefOf`。
  const labelPref = labelPrefOf(settings);

  // 0.6.5：效果从布尔开关扩成多档。柔光呼吸（`breathe`，也就是旧开关开着的
  // 样子）才有逐状态的 halo animation；其余几档由 CSS 各自的 `[data-effect]`
  // 规则画，不走 `--halo-anim`。挂在每个灯珠上（不是根上），这样一个窗口里
  // 多块牌的节奏可以不同。0.6.13 的三档波形也只覆盖灯珠的 `animation-name`，
  // 所以这里一行都不用改 —— 时长仍由 `--anim-*` 给。
  const effect = settings.effect;
  const haloAnims = effect === "breathe" ? resolveHaloAnimations(settings) : null;
  // 灯珠入场那一下的开关。**「减少动态效果」不再由这里判**：那条改由 CSS 的
  // `@media (prefers-reduced-motion: no-preference)` 圈住（见 lamp.css）——
  // 系统设置一改就立刻生效，不用等 React 重渲染。
  const enterOn = effect !== "off";

  // 折叠就是折叠。**0.6.15 起取消「悬停临时展开」**（`peek`，issue #42）：
  // 那是「hover 改窗口几何、几何又决定 hover」的自激回路 —— 窗口在鼠标底下变大
  // 的那一刻，WebKit 会按新的 tracking area 补发一次 mouseleave，`peek=false`
  // 立刻把窗口缩回去，鼠标又落回灯上 → 240ms 后再展开，如此往复，表现为抽搐。
  // 贴边时更明显：`keep_on_screen` 的 `grow_away_from_edges` 还要把整个窗口
  // 让出一截，连带着内容一起跳。**调延迟治不了**，只能取消这条回路。
  //
  // 折叠态的内容自己够用：`fold_label` 能带组名 / 序号 / 状态，单击切换折叠态，
  // 收件箱是完整事实 —— 没有一个「非悬停不可」的信息。
  const expanded = !collapsed;

  const [flash, setFlash] = useState(false);
  const flashTimer = useRef<number | null>(null);
  const firstRun = useRef(true);

  // 折叠切换的一次性反馈。**只动 opacity**（见 P3：transform 会让这个常驻窗口
  // 每帧重排）。单组时切完连窗口尺寸都不变，没这点反馈等于点了没反应。
  //
  // **开场那一次不闪**：`useEffect` 在挂载时也会跑，不挡掉的话每次启动都白闪一下，
  // 而用户根本没点过 —— 那会读成「应用自己抖了一下」。
  useEffect(() => {
    if (firstRun.current) {
      firstRun.current = false;
      return;
    }
    setFlash(true);
    if (flashTimer.current !== null) window.clearTimeout(flashTimer.current);
    flashTimer.current = window.setTimeout(() => setFlash(false), 420);
    return () => {
      if (flashTimer.current !== null) window.clearTimeout(flashTimer.current);
    };
  }, [collapsed]);

  // 「已持续」是算出来的，所以得有东西让它随时间重绘 —— 否则它永远停在状态刚变化
  // 那一刻，也就是 0s。折叠形态和关掉这一格的牌上没有这个数字，不起定时器。
  //
  // 「刚完成 · N 分钟前」同理：它也在数分钟，**而且不依赖「已持续」开没开**。
  // 只按 `show.age` 决定起不起钟的话，把「已持续」关掉的用户会看到那句话冻在
  // 打开面板那一刻的分钟数上。它只在一组都没有时才需要 —— 有会话时那句话不出现。
  //
  // **有组在推迟时也必须走**：推迟那一格显示的是「还有 14m」这种倒计时，它也是
  // 算出来的；更要紧的是牌在到点那一刻要自己变回满强度 —— 后端到点不推帧
  // （那对后端不是一次变化），没有这个钟，一块被推迟的牌会永远停在淡的那一档。
  // 判据用 `> 0` 而不是和 `now` 比：`now` 正是这里要产出的东西，不能反过来依赖它。
  //
  // 推迟这一档**不受 `expanded` 门控**：折叠形态里那颗还在闪的红点比什么都催人，
  // 收起来之后同样要变暗、同样要到点自己亮回来。别的两种（已持续 / 刚完成）只有
  // 展开态才画，所以它们仍在 `expanded` 里面。
  //
  // **必须在下面那个跃迁 effect 之前求值**：那一帧要拿 `now` 判断「推迟是不是
  // 刚好到点了」，而到点这件事只体现在 `now` 上。
  const snoozeTick = groups.some((group) => group.snooze_until_ms > 0);
  const ticking =
    snoozeTick ||
    (expanded && (show.age || (groups.length === 0 && lastDoneMs > 0)));
  const now = useNow(ticking);

  // 跃迁脉冲：哪一块牌刚**换了状态**就闪一下。判据在 `lib/lampTransitions.ts`
  // （纯函数、有单测）：拿上一帧的每组签名和这一帧比。**首帧不闪** —— ref 初值
  // 是空表，第一帧没有任何组「变了」。
  //
  // 签名里含「是否在推迟」，所以**到点解除推迟那一下也会闪**（牌从淡的一档回到
  // 满强度）。那正是用户说「过十分钟再说」之后要的提示，而推迟刻意不发通知。
  // 依赖里有 `now`：解除推迟不改 `groups`（后端到点不推帧），只有钟在走。
  const prevAggregates = useRef<SignSignature>({});
  const [pulses, setPulses] = useState<string[]>([]);
  const pulseTimer = useRef<number | null>(null);

  useEffect(() => {
    const { changed, next } = transitions(
      prevAggregates.current,
      groups,
      (group) => group.snooze_until_ms > now,
    );
    prevAggregates.current = next;
    if (changed.length === 0) return;

    setPulses(changed);
    if (pulseTimer.current !== null) window.clearTimeout(pulseTimer.current);
    // 到时把 data-pulse 摘掉：一次性动画挂着不放，同一组再变时就不会重新触发
    pulseTimer.current = window.setTimeout(() => {
      pulseTimer.current = null;
      setPulses([]);
    }, PULSE_MS);
    // **没有 cleanup**：这条 effect 只是把「谁刚变了」记下来，摘掉脉冲由上面那个
    // 超时负责。在这里返回清理函数的话，下一帧一进来就把上一个计时器清掉、脉冲
    // 永远摘不掉了。
  }, [groups, now]);

  // 卸载时兜一下，别让计时器在组件没了之后还回调 setState
  useEffect(
    () => () => {
      if (pulseTimer.current !== null) window.clearTimeout(pulseTimer.current);
    },
    [],
  );

  // 这枚角标现在**只表示暂停**。穿透状态搬到角灯里之后，它不再画 `ban`：
  // 一是用户已经在「外观 → 四角」里决定要不要看它，二是两种全局状态抢同一枚
  // 12px 方块，穿透一开就把「暂停」盖掉，反而少了一条信息。
  const flag = !preview && paused;
  const flagTitle = !preview && paused ? m.lampPaused : "";

  /**
   * 一组都没有时，占位牌上那一句话。
   *
   * `off`（暂停）不会走到这里 —— 那时聚合是 `off` 而不是 `offline`，而暂停有它
   * 自己更该说的话（「已暂停监控」）。
   */
  const emptyLabel =
    (aggregate === "offline" && justFinishedLabel(lang, lastDoneMs, now)) ||
    signalLabel(lang, aggregate);

  // 第一次打开、一组都没有时，占位牌自己就是引导入口。真有组上来（或用户点掉）
  // 就自动收起 —— 引导不该赖在已经用起来的灯上。折叠成一颗点时没有牌面可放字，
  // 也就不显示（等用户展开再给）。
  const guide = useFirstRunGuide(
    !preview && !paused && expanded && groups.length === 0,
  );

  const openDemo = () => {
    guide.dismiss();
    // 「打开设置并翻到演示页」的纸条（见 `lib/settingsIntent.ts`）—— 设置窗的组件
    // 启动时就挂载好了，翻页只能靠这张纸。
    requestSettingsTab("demo");
    if (inTauri) {
      invoke("open_settings").catch(console.error);
    } else {
      // 浏览器里没有设置窗，直接去独立演示页 —— 也是录 README 动图走的那条路
      window.location.href = "?window=demo";
    }
  };

  const toggleCollapsed = () => {
    if (!inTauri || preview) return;
    // 窗口尺寸由 Rust 算（它才知道可见牌的高度和设置），前端只负责「点了一下」。
    // 形态存在设置里，所以下次启动还是用户上次选的那个。
    invoke("toggle_collapsed").catch(console.error);
  };

  const openInbox = () => {
    if (!inTauri || preview) return;
    invoke("toggle_inbox").catch(console.error);
  };

  const openSettings = () => {
    if (!inTauri || preview) return;
    invoke("open_settings").catch(console.error);
  };

  /** 暂停 / 恢复监控。走 `set_paused` 而不是 `toggle_monitor`：后者是给托盘和
   *  右键菜单用的「我不知道现在什么状态」，而这里 `paused` 就在手边。 */
  const togglePause = () => {
    if (!inTauri || preview) return;
    invoke("set_paused", { paused: !paused }).catch(console.error);
  };

  const quitApp = () => {
    if (!inTauri || preview) return;
    invoke("quit").catch(console.error);
  };

  // 圆环菜单开着没有。它**不是设置**（不落盘），关掉就缩回原尺寸。
  //
  // 菜单开着时窗口是正方形（Rust 的 `config::menu_window_size`），前端这一帧
  // 只画圆环 + 中心那颗灯珠 —— 牌、气泡、角标全都不画，所以下面所有渲染分支
  // 都走不到。
  const [menuOpen, setMenuOpen] = useState(false);

  // 告诉 Rust 菜单开了 / 关了。它据此把窗口算成正方形或者缩回去。
  // 演示里绝对不能推：它会去改**真灯窗**的尺寸。
  useEffect(() => {
    if (!inTauri || preview) return;
    invoke("set_lamp_menu", { open: menuOpen }).catch(console.error);
  }, [menuOpen, preview]);

  // 切入穿透 / 展示模式时，前端这个临时态要和 Rust 的 UiFlags 一起收掉。
  // 那边已经清了 `ui.menu` 并重算窗口；这里不跟的话，窗口缩回基础尺寸而 React
  // 还在画圆环，内容被裁掉一半，而且穿透下收不到指针、菜单既点不掉也没有
  // 自动超时。展示模式下灯被大屏盖住，同样没有任何指针能把它收回去。
  // 依赖是布尔值，所以托盘 / 快捷键改自启时重发 toggles 事件不会重复触发。
  useEffect(() => {
    if (!preview && (toggles.pass_through || toggles.stage)) {
      setMenuOpen(false);
    }
  }, [toggles.pass_through, toggles.stage, preview]);

  // hook 无条件调用（React 规则），预览时只是不把那组事件挂到根节点上。
  // 单击做什么由设置决定（默认折叠 / 展开）；**右键长按 = 圆环菜单**。
  // 两条时间线互不共享状态：左键只管单击 / 拖拽，右键只管短按菜单 / 长按圆环。
  const onClickLamp = () => {
    if (settings.click_action === "inbox") openInbox();
    else if (settings.click_action === "collapse") toggleCollapsed();
    // "none"：按下 / 松开照常判定，只是不产生动作
  };
  const drag = useDragOrClick(onClickLamp);

  // 牌上原来那枚「清除该组」的 × 已撤（见渲染里 `sign` 上方的说明），这条
  // `invoke("clear_group_state")` 的前端入口也就没有调用方了 —— 清除只剩右键菜单
  // 一条路，走的是 Rust 的原生菜单项 `menu.rs::CLEAR`，不需要前端再包一层。

  // 服务端已按**紧急度**排好，这里只叠一层用户的置顶偏好。规则必须和 Rust 侧的
  // `visible_groups` 逐字一致（窗口高度按「哪几块可见」算，两边算出不同的组就会
  // 裁掉最后一块牌）—— 所以它住在 `lib/lampSort.ts` 里、有单测盯着，见那边的说明。
  const visible = orderVisible(groups, hidden_groups, settings.group_meta);

  const shown = visible.slice(0, maxSigns);
  // 被 `+N` 收起来的组。**必须按同样的规则算** —— 牌数和窗口尺寸都依赖「哪几块可见」，
  // 两边算出不同的组就会裁掉最后一块牌。工具提示里要把这些组列出来。
  const hidden = visible.slice(shown.length);
  // `+N` 汇总牌染成「被折起来的组里最紧急的那一个」的状态色 —— 折叠不能把
  // 「那堆里有人在等你」这件事藏掉。判据用显式优先级表（见 `worstState`），
  // 不看数组顺序：置顶偏好会在 `orderVisible` 里重排，排第一的不一定最紧急。
  const hiddenWorst = worstState(hidden);

  /**
   * 折叠态该不该画「裸点」而不是那条窄板。
   *
   * 一档是用户选的「只有灯」；另一档是**一组都没有**的时候 —— 占位牌没有真实
   * 组名，带文字的三档都没有词可写，只剩一颗灯。这两种情况下窗口也必须按一颗
   * 裸点的尺寸留（Rust 的 `collapsed_window_size` 拿 `dots == 0` 判同一件事），
   * 否则窗口按「组名档」留 `4×size`、内容只有一颗点：板内的 `.fold-text` 空着
   * 仍占一段 `gap`，点于是偏左，两侧还各空一大块 —— 用户报的「折叠后左右间隙
   * 不一样」正是它。
   */
  const foldBare = foldLabel === "none" || shown.length === 0;

  // ---- 未读留言（Call Me）--------------------------------------------------
  //
  // 灯上**唯一不代表「组」的一格**：来一条未读留言就多一格 / 一行，读完就消失。
  // 三条纪律，缺一条它就会被读成「某个组在等我」：
  //   1. **不取状态色**（`--state` 一律不挂），用正文色 + 1px 细边；
  //   2. **不闪、不呼吸**（不挂 `--anim-*` / `--halo-anim`）；
  //   3. **形状不是状态形状**：一个 4px 圆角方块 + 信笺图标，和圆 / 环 / 菱形
  //      那套语言明确不同。
  //
  // 尺寸由 Rust 算（展开态多一行、折叠态多一格），所以这里画不画必须与
  // 「Rust 那边算没算」是同一个判断 —— 唯一的判据就是 `mailUnread > 0`，
  // 而 Rust 读的是同一个未读数 + 同一个开关。
  const mail = mailUnread > 0;
  const mailIcon = <Icon name="mail" size={Math.max(8, Math.round(size * 0.56))} />;
  const openMail = () => {
    // 预览 / 演示里不打开任何东西：那是「看这个应用长什么样」，不是操作它。
    if (!inTauri || preview) return;
    invoke("open_inbox_tab", { tab: "messages" }).catch(console.error);
  };
  // 折叠态的方格（裸点档）：和一颗灯珠同大，所以窗口按「多一格」留宽就够了。
  const mailCell = (
    <button
      key="mail"
      type="button"
      className="lamp-mail-cell"
      title={m.lampMailTitle(mailUnread)}
      aria-label={m.lampMailTitle(mailUnread)}
      onMouseDown={stopMouse}
      onMouseUp={stopMouse}
      onContextMenu={(event) => event.preventDefault()}
      onClick={(event) => {
        stopMouse(event);
        openMail();
      }}
    >
      {mailIcon}
    </button>
  );
  // 折叠态带文字档：和别的行一样是「图标 + 一段词」，只是词是条数。
  const mailRow = (
    <button
      key="mail"
      type="button"
      className="fold-row fold-row-mail"
      title={m.lampMailTitle(mailUnread)}
      aria-label={m.lampMailTitle(mailUnread)}
      onMouseDown={stopMouse}
      onMouseUp={stopMouse}
      onContextMenu={(event) => event.preventDefault()}
      onClick={(event) => {
        stopMouse(event);
        openMail();
      }}
    >
      <span className="lamp-mail-icon" aria-hidden="true">
        {mailIcon}
      </span>
      <span className="fold-text">{m.lampMailShort(mailUnread)}</span>
    </button>
  );

  // ---- 房间 @human 未读（聊天室）---------------------------------------------
  //
  // 和「信」共用同一套三条纪律（不取状态色、不闪、形状是气泡而不是状态形状），
  // 所以它读起来是「有人点名找你」而不是「某个组在等你」。
  //
  // **只数 @human**：`chatUnread` 是 Rust `rooms::unread_mentions` 的结果，普通
  // 聊天不计。几何也多一格 / 多一行，所以这里画不画必须和 `chatUnread > 0`
  // 是同一个判断 —— 差一格就会被窗口裁掉。
  const chat = chatUnread > 0;
  const chatIcon = <Icon name="chat" size={Math.max(8, Math.round(size * 0.56))} />;
  const openChat = () => {
    if (!inTauri || preview) return;
    requestSettingsTab("rooms");
    invoke("open_settings").catch(console.error);
  };
  const chatCell = (
    <button
      key="chat"
      type="button"
      className="lamp-chat-cell"
      title={m.lampChatTitle(chatUnread)}
      aria-label={m.lampChatTitle(chatUnread)}
      onMouseDown={stopMouse}
      onMouseUp={stopMouse}
      onContextMenu={(event) => event.preventDefault()}
      onClick={(event) => {
        stopMouse(event);
        openChat();
      }}
    >
      {chatIcon}
    </button>
  );
  const chatRow = (
    <button
      key="chat"
      type="button"
      className="fold-row fold-row-chat"
      title={m.lampChatTitle(chatUnread)}
      aria-label={m.lampChatTitle(chatUnread)}
      onMouseDown={stopMouse}
      onMouseUp={stopMouse}
      onContextMenu={(event) => event.preventDefault()}
      onClick={(event) => {
        stopMouse(event);
        openChat();
      }}
    >
      <span className="lamp-chat-icon" aria-hidden="true">
        {chatIcon}
      </span>
      <span className="fold-text">{m.lampChatShort(chatUnread)}</span>
    </button>
  );

  // 一组都看不见时也留一块，否则窗口会塌成一条缝 —— 那样既看不见状态，也没法拖它。
  // 名字留空：它不对应任何一个真实的组，右键菜单对它没有意义。
  const rows: GroupView[] =
    shown.length > 0
      ? shown
      : [
          {
            name: "",
            // 占位那块没有对应任何真实分组，自然也没有默认显示名
            default_label: null,
            aggregate,
            message: null,
            since_ms: 0,
            stale_progress: null,
            // 占位牌不对应任何组，也就没有「推迟」可言
            snooze_until_ms: 0,
            sessions: [],
          },
        ];

  /**
   * 一份「逐块牌的灯位事实」。六个灯槽共用它，右键菜单顶部那两行「为什么它在亮」
   * 也用它 —— 两处必须同源，否则菜单会解释出和牌面不一样的原因。
   */
  const lightCtxOf = (group: GroupView): LightContext => ({
    state: group.aggregate,
    quiet: quietDim,
    matchState: settings.sign_trigger_state,
    from: settings.sign_trigger_from,
    to: settings.sign_trigger_to,
    staleProgress: group.stale_progress,
    message: group.message,
    pinned: settings.group_meta[group.name]?.order != null,
  });

  /** 右键菜单顶部那两行。按下那一刻才拼 —— 纯展示，没必要每帧为每块牌拼一遍。 */
  const whyFor = (group: GroupView) =>
    whyLines({ group, settings, ctx: lightCtxOf(group), lang, m, now, passThrough });

  /**
   * 右键时间线：短按弹原来那张原生菜单（组 / 灯自己），按住半秒呼出圆环。
   *
   * 判据和「弹哪一张」都在 `useRightPress` 里，这里只决定**弹什么**。预览里短按
   * 什么都不弹 —— 那张原生菜单会去改这台机器的状态。
   */
  const rightPress = useRightPress(
    (group) => {
      if (preview) return;
      const row = rows.find((item) => item.name === group);
      if (row) openGroupMenu(group, whyFor(row));
      else openLampMenu();
    },
    () => setMenuOpen(true),
  );

  // 圆环菜单形态：窗口已经被 Rust 换成正方形，这一帧**只画圆环**。
  // 牌 / 气泡 / 角标一概不画 —— 它们的几何是给另一个尺寸的窗口算的。
  if (menuOpen) {
    return (
      <div
        className="lamp-root lamp-root-menu"
        // `--size` 也得带过来：中心那颗灯珠是按 `--size` 算直径的，
        // 不带的话用户把灯调大之后，菜单里的灯珠还停在默认大小。
        style={{ "--size": `${size}px`, ...lampVars(settings) } as React.CSSProperties}
        data-aggregate={aggregate}
        data-effect={effect}
        // 菜单形态没有「某一块牌」可右键，但 webview 自己的右键菜单（dev 下是
        // 「重新加载」那种）绝不能冒出来 —— 这个窗口里它一直是关掉的。
        onContextMenu={(event) => event.preventDefault()}
      >
        <LampMenu
          aggregate={aggregate}
          onClose={() => setMenuOpen(false)}
          items={[
            // 顺时针从上开始：上 / 右 / 下 / 左。
            // 收件箱放最上面 —— 它原来是左键单击的主动作，改到折叠之后
            // 得给它一个一眼能找到的位置。
            { id: "inbox", icon: "▤", label: m.lampMenuInbox, onSelect: openInbox },
            { id: "settings", icon: "⚙", label: m.lampMenuSettings, onSelect: openSettings },
            {
              id: "pause",
              icon: paused ? "▶" : "‖",
              label: paused ? m.lampMenuResume : m.lampMenuPause,
              onSelect: togglePause,
            },
            { id: "quit", icon: "✕", label: m.lampMenuQuit, onSelect: quitApp, danger: true },
          ]}
        />
      </div>
    );
  }

  // 边框光「跟随安静模式」那一档要判的是**此刻整盏灯有没有被压暗**，不是开关
  // 本身。CSS 的 `[data-quiet][data-aggregate]` 压暗的是 idle / stale / offline /
  // off 四种聚合（done 刻意不在内，它值得看一眼）—— 判据必须和那边一致，否则
  // 会看到「牌压暗了、边框光还亮着」这种自相矛盾的画面。
  const quietDim =
    quiet &&
    !passThrough &&
    !guide.show &&
    ["idle", "stale", "offline", "off"].includes(aggregate);

  /**
   * 展开态的每一行 / 折叠态的每一格。**同一份数组供三种形态用**：
   * 展开时外面套 `.sign-board`（共享外框、圆角、行间细线）；折叠且「只有灯」
   * 时直接是 `.lamp-root` 的一列 / 一排裸点；折叠且带文字时套 `.fold-board`
   * 变成一条窄板，每行仍是「同一颗灯珠 + 一段词」。
   * 三者的格子数都由 `rows.length + (hidden.length > 0 ? 1 : 0)` 决定，
   * 和 Rust `Settings::folded_size` 的 dots + badges 是同一个数。
   */
  const cards = rows.map((group, index) => {
        // B4 预设 3：会议中那一组画成蓝色。`--state` 是圆点 / 圆环颜色的唯一入口，
    // 覆盖它之后 `--edge`（描边）也跟着派生 —— 见 state.css 的 `[data-state]`。
    // 折叠态同样上色：收起来时那一排点正是「开会」最该被看见的地方。
    const tint = meetingTint(group, settings.rule_meeting);
    // 推迟：用户对**这一组**按了「推迟 15 分钟」（见 Rust `state::Store::snooze`）。
    // 判据是绝对时刻和自己的钟，不是后端推来的布尔值 —— 到点时后端不会推帧
    // （那对后端不是一次变化），牌重新变亮全靠这一行。
    //
    // 它只影响**这一行怎么画**：聚合、排序、通知、转发全都不看它。
    const snoozed = group.snooze_until_ms > now;
    // 这一块牌的呼吸相位（见 `lampStyle.ts::rhythmDelay`）。灯珠、柔光、边框光
    // 三处共用一个变量，所以它们永远同相 —— 它们本来就在说同一句话。
    const rhythm = rhythmDelay(settings, group.name, group.aggregate);
    const dotStyle = {
      ...progressStyle(group),
      ...(tint ? { "--state": tint } : {}),
      // 灵动效果：把该状态的柔光呼吸 animation 挂到灯珠上，CSS 的
      // `.dot::before { animation: var(--halo-anim, none) }` 读它。
      ...(haloAnims ? { "--halo-anim": haloAnims[group.aggregate] } : {}),
      // 同屏多块牌时错开呼吸相位（只有「在干活」两种状态带非零值）。
      // **按组名算**，所以同一块牌每次重渲染、每次重启都停在自己那个相位上。
      "--rhythm-delay": rhythm,
    } as React.CSSProperties;
    // 灯珠入场（`data-enter` → lamp.css 的 `@starting-style`）：只在「效果」不是
    // 「关闭」时挂。**不在这里判「减少动态效果」**，那条归 CSS 的媒体查询管。
    // 只动 transform：不改盒模型，也不触发重排。
    // 六个灯位共用**这一份**逐块牌事实。判据在 `lampStyle.ts::lightOn`
    // （纯函数、有单测）；每个槽各自拿自己的 trigger 去问，所以上边常亮、
    // 下边只在出错时亮、四个角各挂各的是同一帧里判出来的，不会出现
    // 「轨亮着、四枚灯却熄了」这种半套画面。
    // 九档里带参数的档位（指定状态 / 指定时段 / 沉默将尽、有消息、仅置顶）
    // 都从这份 ctx 取值，六个槽共用一份参数。**构造在 `lightCtxOf` 一处** ——
    // 右键菜单顶部那两行解释也读它，两处各写一遍迟早给出不一样的答案。
    const pinned = settings.group_meta[group.name]?.order != null;
    const lightCtx = lightCtxOf(group);
    const edges = edgeLightKinds(settings.sign_lights, lightCtx);
    // 闪不闪和「画成什么样」是两件事，但都按**这块牌自己的**状态节奏走：
    // 同一盏灯里可以有牌在闪、有牌常亮。见 `lampStyle.ts::lightBlink`。
    const edgeBlink = edgeBlinks(settings.sign_lights, lightCtx);

    // 行尾四格：哪几枚该亮。判据在 `lampStyle.ts::cornerLights`（纯函数、有单测）
    // —— 它只返回**该亮**的那些，「不亮」是根本不画，而不是画一个暗点。
    // 每个角先过自己的 trigger，再过这枚灯自己的事实：说「现在别亮」时连
    // 无条件亮的 `state` 那枚也得消失。0.6.5 之前四角共用一个 gate。
    //
    // **占位牌（`name` 为空）不挂其它角灯**：它不对应任何真实的组，也就没有
    // 「置顶 / 静音 / 沉默多久」可言 —— 挂上去的每一枚都会是假的。唯一例外是
    // `finished`：它是灯级事实，而「一组都没有、刚才那个跑完了」正是它最该
    // 出现的场景（见上面 `finishedMark` 的注释）。它只在最后一块牌上出现，
    // 占位牌天然就是那块牌。
    const corners = cornerLights(
      settings.sign_lights,
      {
        pinned,
        muted: settings.muted_groups.includes(group.name),
        staleProgress: group.stale_progress,
        // 全局事实：开着穿透时每块牌都挂这一枚（如果那一角配了它）。
        passThrough,
        finished: finishedMark && index === rows.length - 1,
      },
      lightCtx,
    ).filter((corner) => group.name !== "" || corner.kind === "finished");
    // 折叠内容的四档只改「灯珠旁边那一个词」，灯珠本身一模一样。
    // `name` 走和展开牌同一个 `labelOf`（自定义显示名 / 模板都在里面）；占位牌
    // 没有真实组名，就不写字。`index` 是这一帧可见行从 1 开始的序号。
    //
    // **名字解析成空时回退到状态词**：会话沉默很久后上报方可能不再带 cwd/agent，
    // `labelOf` 就落成空串。折叠板 `.fold-board` 按最宽那行定宽、其余行拉伸到同宽，
    // 空词的那行只剩左边一颗灯珠、右边空一大截 —— 正是用户报的「左右间隙不一致」。
    // 回退成状态词（如「沉默」）让每行仍是「灯 + 词」的完整单元，既填掉空白又顺带
    // 说清这颗灯为什么亮；**不改成居中**，那样中间那行的灯珠会和上下行错开。
    // 占位牌（group.name 为空、一组都没有）仍无词：它没有真实组，状态词会被误读成
    // 「某个组在 X」。**不过这时整块板都不画了**（见 `foldBare`）—— 没有词就没有
    // 「灯 + 词」这件东西，只留一颗裸点，窗口也按一颗点收，两侧不会再有空白。
    const foldText =
      foldLabel === "name"
        ? group.name
          ? labelOf(group, settings.group_meta, labelPref).trim() ||
            signalLabel(lang, group.aggregate)
          : ""
        : foldLabel === "index"
          ? String(index + 1)
          : foldLabel === "state"
            ? signalLabel(lang, group.aggregate)
            : "";
    // 展开态的牌名。牌宽固定（`size × 7`），还要和状态词分行宽，长标题一定被
    // 省略号吃掉；原生 title 让 hover 还能读到全名 —— 和上面折叠行那条
    // `title={foldText}` 是同一个理由。**不为此加宽牌**：宽了就要改
    // `config.rs` 和 `lamp.css` 两处真值，只为一个 hover 不值。
    const signLabel = labelOf(group, settings.group_meta, labelPref);
    // key 用下标：折叠后组名可能为空（占位那块），不能用名字当 key。
    // `data-lamp-group` 是右键时间线的唯一线索：按下时从 `event.target` 往上找
    // 它就等于「按在了哪一组上」。挂在**每一格**上（裸点、窄板行、展开态牌），
    // 空白处找不到 → 弹灯自己那张。
    const dot = (
      <span
        key={index}
        className="dot lamp-dot"
        data-lamp-group={group.name}
        data-state={group.aggregate}
        data-shape={shapes[group.aggregate]}
        /* 推迟期间：同形状、同颜色，只是不再闪、暗一档（见 lamp.css）。
           **形状和颜色都不改** —— 改了就变成「另一个状态」了，而它仍然在等你批准。 */
        data-snoozed={snoozed || undefined}
        data-enter={enterOn ? "1" : undefined}
        style={dotStyle}
        onContextMenu={(event) => event.preventDefault()}
      />
    );

    return !expanded ? (
      foldBare ? (
        dot
      ) : (
        <div
          key={index}
          className="fold-row"
          data-lamp-group={group.name}
          data-label={foldLabel}
          /* 折叠形态也要让人看出「这一组被推迟了」：收起来之后牌上只剩一颗点，
             一颗还在闪的红点比什么都催人。点变暗、词变灰，和展开态同一套。 */
          data-snoozed={snoozed || undefined}
          /* 折叠格宽只留「够认出这一组」的几个字（见 `FOLD_WIDTH_MULT`），
             长组名会被省略号截断。原生 title 让用户 hover 时还能读到全名 ——
             不然「折叠省了宽度」就变成「名字再也看不全」了。 */
          title={foldText || undefined}
          onContextMenu={(event) => event.preventDefault()}
        >
          {dot}
          {/* **没有词就不渲染这个 span**：CSS 的 `gap` 只在两个 flex 项之间生效，
              空 span 留着会让点右侧多出一段 gap、两侧间隙不对称（`+N` 那一格同样）。
              回退逻辑见上面 `foldText` 那段说明。 */}
          {foldText && <span className="fold-text">{foldText}</span>}
        </div>
      )
    ) : (
      <div
        key={group.name || index}
        className="sign"
        data-lamp-group={group.name}
        data-has-message={show.message && group.message ? "true" : "false"}
        /* 视觉分量：`need` = 正在等你动手，`calm` = 只是现在怎么样。
           判据在 `lampStyle.ts::toneOf`（有单测），CSS 按它给点径 / 牌底 /
           字重 —— 三样都不参与布局，牌宽高一个像素都不变。
           **只有一块牌时不分层**（`shown.length > 1`）：分层的用途是在多块
           之间分先后，只有一块时压淡只是让整盏灯退一档、没有换来任何信息。
           而 `group_by` 默认是 `none` —— 所有上报归一组，也就是**一块牌**，
           这正是最常见的用法，不能让它无缘无故变淡。
           **占位牌也不参与**（`name` 为空 = 一个真实的组都没有）：它不是
           「某一块组牌」，是整盏灯的自述，那句「没有智能体在上报 / 刚完成 ·
           N 分钟前」正是回来时最该读的一句话。 */
        data-tone={
          shown.length > 1 && group.name !== ""
            ? toneOf(group.aggregate)
            : undefined
        }
        /* 推迟：这一行暂时不再催。CSS 只做三件事 —— 套上「退后一档」那套
           （点径 / 薄雾 / 灰字）、停掉闪烁、把「已持续」换成倒计时。
           **状态色、形状、消息一个字都不改**：它仍然在等你批准，只是你说过
           「先放一边」。见 Rust `state::Store::snooze` 的注释。 */
        data-snoozed={snoozed || undefined}
        /* 给 `.sign` 挂 data-state，是为了让 state.css 的 `[data-state] { --state }`
           在**牌**这一层也生效 —— 跃迁时描边闪的是这个状态的颜色（见 lamp.css
           的 `edge-flash`）。刻线和四格记号都从这个 `--state` 取色，所以它必须
           挂在牌上，而不是只挂在灯珠上。 */
        data-state={group.aggregate}
        /* 上下两条边**逐块牌、逐条**判定：同一盏灯里可以有的牌亮边、有的不亮，
           同一块牌也可以只亮上边。`off` 时仍然挂属性（而不是不挂），CSS 的
           「中性描边让位」那条 `:not([data-edge-top="off"])` 才不会误伤
           没开边灯的牌。 */
        data-edge-top={edges.top}
        data-edge-bottom={edges.bottom}
        /* 要闪的边 / 角在牌上只挂一个存在性的属性：动画本身是一条 `--light-blink`
           变量（见下面的 `style`），CSS 只负责「挂了才播」。所以关掉闪烁时
           连一条动画声明都不存在，而不是播一条 0 时长的空动画。 */
        data-blink-top={edgeBlink.top || undefined}
        data-blink-bottom={edgeBlink.bottom || undefined}
        /* `--progress` 也挂到牌上：沉默进度那枚角灯要用它，而它原来只挂在
           灯珠的 style 里。同一个变量、同一个来源，两者不会给出不同的答案。
           `--light-blink` 同理挂在牌上：边的两个伪元素和四枚角灯都从这一层
           继承，于是「这一块牌什么节奏」只有一处答案。 */
        style={
          {
            ...progressStyle(group),
            "--light-blink": lightBlink(settings, group.aggregate),
            // 行沿刻线与行尾四格的闪烁也吃这个相位（见 `.sign` 里那条规则）。
            "--rhythm-delay": rhythm,
          } as React.CSSProperties
        }
        // 刚换了状态就闪一下（`pulses` 是这一帧跃迁的组名）。折叠态的点不带
        // 这个 —— 点的状态动画本身就会重放，重复闪反而糊。
        data-pulse={pulses.includes(group.name) || undefined}
        onContextMenu={(event) => event.preventDefault()}
      >
        {/* 圆点也可以关掉（「牌上显示」里的第五个 chip）：有人只想要一块
            纯文字卡。关掉后文字自然左移，牌宽高一个像素都不变 —— 点本来
            就在 flex 行里，不参与 `sign_width` / `sign_height`。 */}
        {show.dot && (
          <span
            className="dot"
            data-state={group.aggregate}
            data-shape={shapes[group.aggregate]}
            data-enter={enterOn ? "1" : undefined}
            style={dotStyle}
          />
        )}
        <div className="sign-body">
          <div className="sign-line">
            {show.name && group.name && (
              /* 组名**只是一段文本**：改名的入口在设置面板（会话 → 各组的显示），
                 也可以从牌的右键菜单「重命名…」直接跳过去。
                 早先点它就能就地改，但那是一次「点一下就进入编辑状态」的交互 ——
                 灯是常驻在桌面上的，误点一下就开始编辑，比改名的便利更碍事。 */
              <span className="sign-name" title={signLabel || undefined}>
                {signLabel}
              </span>
            )}
            {guide.show && group.name === "" ? (
              /* 第一次用：占位牌自己变成入口。**仍然只占一行**（按钮是
                 flex:none 的小 chip），牌高和 Rust 算出来的一行牌完全一致，
                 不会被 overflow:hidden 裁掉。 */
              <>
                <span className="sign-state">{m.lampFirstRun}</span>
                <button
                  type="button"
                  className="sign-guide"
                  title={m.lampFirstRunDemoHint}
                  onMouseDown={stopMouse}
                  onMouseUp={stopMouse}
                  onClick={(event) => {
                    stopMouse(event);
                    openDemo();
                  }}
                >
                  {m.lampFirstRunDemo}
                </button>
              </>
            ) : (
              show.state && (
                /* 占位牌（`name` 为空，见上面 `rows` 的构造）说 `emptyLabel`：
                   一组都没有时它可能是「刚完成 · N 分钟前」。它没有组名要让位，
                   所以用长句。
                   真组用**两字短词**（`shortSignal`，中文「需要授权」→「授权」、
                   「出错 / 阻塞」→「出错」）。牌宽是固定的 154px（22px 档），
                   长词光状态就吃掉 40–53px，组名常被截成五六个字符；短词把
                   省下的宽度还给组名。也不能干脆不显示状态词 —— `working` 和
                   `done` 默认同色，只靠「慢闪 / 常亮」区分，静态一瞥分不出来。 */
                <span className="sign-state">
                  {group.name === "" ? emptyLabel : m.shortSignal[group.aggregate]}
                </span>
              )
            )}
          </div>
          {show.message && group.message && (
            <div className="sign-message">{group.message}</div>
          )}
        </div>
        {/* 「已持续」那一格。推迟期间**同一个位置换一句话**：`45s` 变成
            「14m 后」—— 说的是「还有多久它才会重新开始催」。位置、字号、宽度
            都不用改，所以牌宽一个像素不动（这点很重要：牌宽是 Rust 算的）。
            推迟时这一格即使「已持续」关着也显示 —— 用户刚按下的动作必须有回应，
            否则他会以为没生效。 */}
        {(show.age || snoozed) && (
          <span className="sign-age">
            {snoozed
              ? m.snoozeLeft(formatRemaining(group.snooze_until_ms, now))
              : formatAge(group.since_ms, now)}
          </span>
        )}
        {/* **牌上不再有任何按钮**（2026-11-10）。原来这里挂着一枚悬停出现的
            ×（「清除该组的状态」），撤掉它有两条理由：
            1. 常驻窗口上的一枚 × 读起来就是「关掉这块牌」，而它做的事只是清一个
               状态 —— 形状本身说错了话；
            2. 它所在的右上角正是当年 `tr` 那枚角灯的落点（0.6.7 起挪到行尾
               第 2 格），一悬停就盖住一盏读者刚配好的灯。
            清除没丢：牌上右键 → 「清除」走同一条 `clear_group`（原生菜单
            `menu.rs::CLEAR`）。首启引导那枚「不再提示」也一并撤了 —— 引导本来
            「真有组上报就自动收起」，加上行内的「看演示」按钮，退出路径够用，
            不值得为它在牌角留一颗常驻的 ×。 */}
        {hidden.length > 0 && index === rows.length - 1 && (
          <span
            className="sign-more"
            // 用被折起来那堆里最紧急的状态上色：`--state` 由 state.css 的
            // `[data-state]` 提供，圆点 / 数字都从它取。折叠不能藏掉「有人在等你」。
            data-state={hiddenWorst}
            title={moreGroupsTip(m, hidden, settings.group_meta, labelPref)}
          >
            <i className="sign-more-dot" aria-hidden="true" />
            +{hidden.length}
          </span>
        )}
        {/* 行尾四格：**绝对定位、不参与 flex**，所以行宽高一个像素都不变。
            排在最后是为了让它们压在行底之上 —— 它们本来就画在右内边距里，
            不会盖住字；这里只是保证「画在行上」而不是「被行挡住」。 */}
        {corners.map((corner) => (
          <span
            key={corner.pos}
            className="sign-corner"
            data-pos={corner.pos}
            data-kind={corner.kind}
            // 只有这一枚自己开了闪烁才挂；值不存在 = 常亮（CSS 靠存在性选）。
            data-blink={corner.blink || undefined}
          />
        ))}
      </div>
    );
  });

  return (
    <div
      className="lamp-root"
      style={
        {
          "--size": `${size}px`,
          // 气泡占多高（见 lamp.css）：条数就是下面那个 `bubbles`，而 Rust 的
          // `approval_area` 按**同一个数**给窗口留高度 —— 三个地方一个数。
          "--approvals": bubbles,
          ...lampVars(settings),
        } as React.CSSProperties
      }
      data-aggregate={aggregate}
      data-quiet={quiet && !passThrough && !guide.show}
      /* 质感五档。挂属性而不是内联变量 —— 和上面 `data-*` 同一套做法，
         倍数仍然只有 `lamp.css` 一个出处（见那边「质感」一节）。
         **菜单形态那棵树不挂**：它只画圆环，一块牌都没有。 */
      data-sign-radius={settings.sign_radius}
      data-sign-border={settings.sign_border}
      data-sign-tint={settings.sign_tint}
      data-sign-text={settings.sign_text}
      data-sign-emphasis={settings.sign_emphasis}
      /* 字体也走属性：整块牌换字形，倍率 / 字体栈都只住在 `lamp.css` 一处。
         间距（`--sign-gap`）不在这里 —— 它影响窗口几何，得和 Rust 的
         `window_size` 用同一个倍率，所以和宽高倍率一起走 `lampVars`。 */
      data-sign-font={settings.sign_font}
      // 整块牌的轮廓。四档都只改 border-radius，不改牌宽高。
      data-sign-outline={settings.sign_outline}
      /* 边框光的三把尺子（粗细 / 明暗 / 颜色来源）。和上面几个 `data-sign-*`
         同一个道理 —— 倍数与取色只住在 `lamp.css` 一处。

         **六个灯位的画法不挂在这里**：每个槽的触发条件是逐行判定的（只在
         要你处理时亮 / 只在出错时亮），所以上下两枚刻线由每行 `.sign` 自己带
         `data-edge-top` / `data-edge-bottom`，行尾四格则只画该亮的那些。
         根上挂一个全局值会让整盏灯一起亮灭，等于没有触发开关。 */
      data-sign-light-scale={settings.sign_light_scale}
      data-sign-light-alpha={settings.sign_light_alpha}
      data-sign-light-color={settings.sign_light_color}
      data-paused={(!preview && paused) || undefined}
      // 有气泡时窗口要高出一块（Rust 算的），CSS 按同一个数把内容区收上去
      data-approvals={pending || undefined}
      data-pass-through={passThrough || undefined}
      data-collapsed={!expanded}
      /* 折叠轴与折叠内容：CSS 按它们决定 flex 方向、要不要画窄板、每格最多多宽
         （实际板宽按文字收，见 lamp.css 的 .fold-row）。
         展开态挂了也不会命中任何规则（所有相关选择器都带 `[data-collapsed]`）。 */
      data-fold-axis={foldAxis}
      data-fold-label={foldLabel}
      data-flash={flash || undefined}
      // 多档动效。旧版 `[data-lively]` 那批规则现在归 `[data-effect="breathe"]`，
      // 其余各有一套；0.6.13 的三档（双闪 / 心跳 / 硬闪）只换灯珠的
      // `animation-name`，不画新层。系统「减少动态效果」时 CSS 把各档一律降级成静止。
      data-effect={effect}
      // 根容器上**不挂 title**（2026-11-17）：原来那条全窗口 tooltip 会盖在牌上，
      // 展开后牌面自带组名 / 状态 / 消息，它只是纯冗余遮挡。折起来的组名仍有
      // `+N` 自己那条 title（见下），不是信息全丢。
      //
      // **不再有悬停临时展开**（issue #42）：鼠标停在折叠态的灯上什么都不发生，
      // 要看牌面就单击切换。这一条同时去掉了「hover 改窗口几何」那条自激回路。
      //
      // 右键一律吃掉 webview 自己的菜单。**弹哪一张由 `useRightPress` 在松手时
      // 决定**（短按 → 原生菜单，长按 → 圆环）—— macOS 的 `contextmenu` 在按下
      // 就发、Windows 在松开才发，所以这里只负责挡，判断不交给它。
      onContextMenu={(event) => event.preventDefault()}
      {...(preview ? {} : drag)}
      {...(preview ? {} : rightPress)}
    >
      {expanded ? (
        <div
          className="sign-board"
          data-rows={rows.length + (mail ? 1 : 0) + (chat ? 1 : 0)}
        >
          {cards}
          {/* 未读留言：板尾多一行。**与牌同高**（Rust 的
              `window_size_with_extras` 按同一把尺加行），所以它和别的牌一样
              被 `.sign-board` 的 row-gap 隔开，不用另写几何。 */}
          {mail && (
            <button
              type="button"
              className="sign sign-mail"
              title={m.lampMailTitle(mailUnread)}
              aria-label={m.lampMailTitle(mailUnread)}
              onMouseDown={stopMouse}
              onMouseUp={stopMouse}
              onClick={(event) => {
                stopMouse(event);
                openMail();
              }}
            >
              <span className="sign-mail-icon" aria-hidden="true">
                {mailIcon}
              </span>
              <span className="sign-mail-text">{m.lampMailRow(mailUnread)}</span>
            </button>
          )}
          {chat && (
            <button
              type="button"
              className="sign sign-chat"
              title={m.lampChatTitle(chatUnread)}
              aria-label={m.lampChatTitle(chatUnread)}
              onMouseDown={stopMouse}
              onMouseUp={stopMouse}
              onClick={(event) => {
                stopMouse(event);
                openChat();
              }}
            >
              <span className="sign-chat-icon" aria-hidden="true">
                {chatIcon}
              </span>
              <span className="sign-chat-text">{m.lampChatRow(chatUnread)}</span>
            </button>
          )}
        </div>
      ) : foldBare ? (
        cards
      ) : (
        /* 带文字时 `+N` 也占一格：它本来就是「还有几组」，不该飘在板外。
           Rust 的 folded_size 把它算进 badges，两边必须同数。 */
        <div
          className="fold-board"
          data-axis={foldAxis}
          data-label={foldLabel}
          data-rows={
            rows.length +
            (hidden.length > 0 ? 1 : 0) +
            (mail ? 1 : 0) +
            (chat ? 1 : 0)
          }
        >
          {cards}
          {hidden.length > 0 && (
            <div className="fold-row" data-label={foldLabel}>
              <span
                className="lamp-dot-more"
                data-state={hiddenWorst}
                title={moreGroupsTip(m, hidden, settings.group_meta, labelPref)}
              >
                <i className="sign-more-dot" aria-hidden="true" />
                +{hidden.length}
              </span>
              {/* 这一格本来就没有词（`+N` 自己是那颗圆粒）—— 不要留空 span，
                  否则右侧多出一段 gap、圆粒被挤偏（见上面 `fold-row` 的说明）。 */}
            </div>
          )}
          {mail && mailRow}
          {chat && chatRow}
        </div>
      )}
      {/* 待审批的气泡。**绝对定位**（见 lamp.css）：不参与 flex 布局，所以折叠态
          那种横排也不用另写一套，牌的宽高一个像素都不变。
          穿透时不画：按钮本来就点不到，留着只是多挡一块（Rust 的
          `approval_area` 同一条件下也不给它留高度）。审批本身仍在等，通知照发。 */}
      {pending > 0 && onDecide && !passThrough && (
        <ApprovalBubble approvals={approvals ?? []} onDecide={onDecide} />
      )}
      {/* 暂停角标。绝对定位在窗口右上角那一圈留白里（`top` / `right` = 1px，见
          CSS 的 `.lamp-flag`），既不吃牌身宽度，也不在折叠态占一个点距 ——
          所以 Rust 的窗口尺寸完全不用为它变化。
          用线性的 `Icon` 而不是 `⏸` 字符：那个字形在 9px 下只是一团墨。
          **穿透的 `ban` 角标 0.6.4 起不再画**：它成了「四角挂什么」里可选的一枚
          （`.sign-corner[data-kind="passthrough"]`），挂不挂由用户定；开启穿透时
          那条一次性通知和托盘菜单仍然在。 */}
      {flag && (
        <span className="lamp-flag" data-state={aggregate} title={flagTitle}>
          <Icon name="pause" size={9} />
        </span>
      )}
      {/* 展开态那条同样的提示挂在最后一块牌上；折叠态看不到牌面，**不留这一枚
          就等于「还有几个智能体在跑」被悄悄抹掉了** —— 而那正是这盏灯要回答的。
          条件与 Rust 的 `config::more_badge` 是同一个。带文字的窄板档不在这里画：
          它作为板内的最后一格，`+N` 也要和别的行一样对齐。 */}
      {!expanded && foldLabel === "none" && hidden.length > 0 && (
        <span
          className="lamp-dot-more"
          data-state={hiddenWorst}
          title={moreGroupsTip(m, hidden, settings.group_meta, labelPref)}
        >
          <i className="sign-more-dot" aria-hidden="true" />
          +{hidden.length}
        </span>
      )}
      {/* 折叠态的「信」：裸点档里它就是**最后一格**（排在 `+N` 之后 —— 那枚说的
          是组，这枚说的不是，顺序上把「组的余数」留在前面更说得通）。
          带文字档不在这里：它是窄板内的最后一行（见上面 `fold-board`）。 */}
      {!expanded && foldBare && mail && mailCell}
      {!expanded && foldBare && chat && chatCell}
    </div>
  );
}
