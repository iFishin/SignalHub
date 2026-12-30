import { Suspense, lazy, useEffect } from "react";
import { invoke } from "@tauri-apps/api/core";
import { SignalLamp } from "./components/SignalLamp";
import { useSignal } from "./lib/useSignal";
import { useSettingsState } from "./lib/useSettings";
import { useTheme } from "./lib/theme";
import { usePalettePush } from "./lib/palettes";
import { useLocalClock } from "./lib/useLocalClock";
import { useApprovals } from "./lib/useApprovals";
import { useFinished } from "./lib/useFinished";
import { useCallMe } from "./lib/useCallMe";
import { unreadCount } from "./lib/callme";
import { useRooms } from "./lib/useRooms";
import { mentionUnread } from "./lib/chat";
import { useLangPush } from "./lib/i18n";
import { inTauri, windowGroup, windowKind } from "./lib/env";
import { perGroupActive } from "./lib/lampLayout";
import { REPORTABLE_SIGNALS } from "./lib/types";

/**
 * **四个非灯窗口的组件都是懒加载的。**
 *
 * 五个窗口共用同一个 bundle（都是 `index.html`，靠 `?window=` 分流），而灯窗是
 * 唯一常驻、且每次启动第一个画出来的那个 —— 它却要连带解析 `SettingsPanel`
 * 那 7000 行和它拉进来的整张设置页依赖图，然后一个字都用不上。
 *
 * `lazy` 只在**那个窗口真的渲染它**时才去取 chunk：灯窗永远不会渲染这四个，
 * 所以那几次 `import()` 一次都不会发。代价是设置窗 / 收件箱首次打开要多等一次
 * 本地读盘（它们是启动时就加载好、隐藏着的，用户真正打开时早读完了），途中
 * 由 `Suspense` 兜一个空帧。
 */
const SettingsPanel = lazy(() =>
  import("./components/SettingsPanel").then((m) => ({ default: m.SettingsPanel })),
);
const InboxWindow = lazy(() =>
  import("./components/InboxWindow").then((m) => ({ default: m.InboxWindow })),
);
const DemoWindow = lazy(() =>
  import("./components/DemoWindow").then((m) => ({ default: m.DemoWindow })),
);
const StageWindow = lazy(() =>
  import("./components/StageWindow").then((m) => ({ default: m.StageWindow })),
);

/**
 * dev 调试：按 1–8 直接切状态。走的是与 HTTP 上报完全相同的 Store 路径，
 * 所以能顺带验证聚合、TTL、事件推送三条链路。仅 debug 构建、且仅灯球窗口注册。
 *
 * 遍历 REPORTABLE_SIGNALS 而不是全部状态：stale / offline 是派生出来的，
 * 服务端会拒绝上报。
 */
function useDevKeys() {
  useEffect(() => {
    if (!import.meta.env.DEV || !inTauri || windowKind() !== "light") return;

    const onKeyDown = (event: KeyboardEvent) => {
      if (event.metaKey || event.ctrlKey || event.altKey) return;
      const index = Number(event.key) - 1;
      if (!Number.isInteger(index) || index < 0 || index >= REPORTABLE_SIGNALS.length) return;
      event.preventDefault();
      invoke("set_state", { state: REPORTABLE_SIGNALS[index] }).catch(console.error);
    };

    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, []);
}

/** 托盘菜单是主要退出入口，这里只是照顾 Cmd/Ctrl+Q 的键盘习惯。 */
function useQuitShortcut() {
  useEffect(() => {
    if (!inTauri) return;

    const onKeyDown = (event: KeyboardEvent) => {
      if ((event.metaKey || event.ctrlKey) && event.key.toLowerCase() === "q") {
        event.preventDefault();
        invoke("quit").catch(console.error);
      }
    };

    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, []);
}

export default function App() {
  // 窗口种类在挂载时就是定的（`windowKind` / `windowGroup` 只读 URL 和 html 属性），
  // 所以可以放在 hooks 之前，用它们决定**哪些订阅根本不必建立**。
  const kind = windowKind();
  // 多灯：这个灯窗只看自己那一组（`?group=`）。主灯在「每组分灯」生效时退成一颗
  // 全局灯 —— 传空组让 SignalLamp 走它现有的占位 / 全局分支。
  const myGroup = windowGroup();

  // 两个窗口共用这套订阅；hook 必须无条件调用，所以放在分支之前。
  const snapshot = useSignal();
  const { settings, loaded: settingsLoaded } = useSettingsState();
  // 三件「只有前端才知道的事实」推给 Rust：现在几点 + 今天几号（勿扰时段和统计
  // 跨天要用）、每个状态解析出来的颜色（托盘图标要用）。见各自的注释。
  // 主题是第四件，但它不推给 Rust：Rust 只存偏好，系统外观与最终配色都由前端定。
  useLocalClock();
  usePalettePush(settings);
  useLangPush();
  useTheme(settings.theme, settingsLoaded);
  useDevKeys();
  useQuitShortcut();
  // 等着你点的审批（从灯上审批）。**只有会画出它的窗口才订阅**：主灯（组灯不画，
  // 审批是「有没有事要我做」，属于全局那一盏）和收件箱。设置窗 / 演示窗 / 展示窗
  // 一并订阅的话，每次登记、决定、过期都要给它们各发一次事件再各拉一次 IPC ——
  // 而那两份数据它们一个字也不看。
  const { approvals, decide } = useApprovals(
    kind === "inbox" || (kind === "light" && myGroup === null),
  );
  // 完成回执同理：灯窗挂一颗静态小点、收件箱画成一段，其它窗口不读。
  // **ack 只在收件箱窗口调**（见 InboxWindow 的 shown 事件），但 Rust 的水位是
  // 全局的，下一拍刷新灯窗也会看到小点消失。
  const finished = useFinished(snapshot, kind === "inbox" || kind === "light");

  // 留言未读：**只有主灯需要**（组灯不画那一格 —— 一封信不属于任何一组，给每盏
  // 组灯都挂一个信封等于同一件事说 N 遍）。开关关着时连订阅都不建：没有这一格，
  // 也就不需要一个每 15 秒推一次的流。
  const mailOn = kind === "light" && myGroup === null && settings.lamp_show_mail;
  const { state: callmeState } = useCallMe(mailOn);
  const mailUnread = mailOn
    ? unreadCount(callmeState?.messages ?? [], callmeState?.read ?? {})
    : 0;
  // 聊天室和留言共用同一份轮询与同一个灯上开关（「信」和「聊」各占一格）。
  // 灯上**只数 @human**：普通房间闲聊不该把常驻窗口多撑一格。
  const { state: roomsState } = useRooms(mailOn);
  const chatUnread = mailOn
    ? mentionUnread(roomsState?.messages ?? [], roomsState?.read ?? {})
    : 0;

  if (kind === "demo") {
    // 四个懒加载组件各自包一层 `Suspense`，fallback 是 `null`：这些窗口本来
    // 就要么是隐藏着的（设置 / 收件箱，启动时预加载），要么是用户主动打开的
    // 大屏 —— 空一帧比放一个「加载中」更像这个应用（它没有一个能通用的骨架）。
    return (
      <Suspense fallback={null}>
        <DemoWindow />
      </Suspense>
    );
  }

  if (kind === "settings") {
    return (
      <Suspense fallback={null}>
        <SettingsPanel snapshot={snapshot} />
      </Suspense>
    );
  }

  // 展示模式：独立大屏窗口。复用同一份快照 / 设置订阅，但另画一套版式 ——
  // 绝不把灯牌的 --size 抬到几百（那些写死 px 的圆环、气泡、描边会一起崩）。
  if (kind === "stage") {
    return (
      <Suspense fallback={null}>
        <StageWindow snapshot={snapshot} settings={settings} />
      </Suspense>
    );
  }

  // 收件箱：和设置窗共用同一份快照订阅与审批订阅，只是换一个组件画。
  // **审批走同一个 `decide`**，不另开一条 IPC —— 「看不全不给放行」那条规则在
  // Rust 的登记表里，任何入口都得经过它。
  if (kind === "inbox") {
    return (
      <Suspense fallback={null}>
        <InboxWindow
          snapshot={snapshot}
          approvals={approvals}
          decide={decide}
          finished={finished.state}
          onFinishedAck={finished.ack}
        />
      </Suspense>
    );
  }


  // **判断必须和 Rust 的 `per_group_active` 一致**（见 lib/lampLayout.ts）。
  const one = myGroup === null ? undefined : snapshot.groups.find((g) => g.name === myGroup);
  const groups =
    myGroup !== null
      ? snapshot.groups.filter((g) => g.name === myGroup)
      : perGroupActive(settings, snapshot.groups)
        ? []
        : snapshot.groups;

  return (
    <SignalLamp
      // 组灯用**这一组**的聚合（角标 / 底色都该跟着它），主灯才用全局聚合
      aggregate={one ? one.aggregate : snapshot.aggregate}
      groups={groups}
      settings={settings}
      // 暂停是**灯上**要持续可见的状态，而 `off`（暂停时的聚合值）和 `offline`
      // 都是很淡的灰，只靠颜色分不出来。
      paused={snapshot.paused}
      // 待审批的气泡**只在主灯上**（组灯是给「这一组现在怎么样」用的，而审批是
      // 「有没有事要我做」）。多灯模式下主灯仍然是那一盏 —— 它退成全局灯。
      approvals={myGroup === null ? approvals : undefined}
      onDecide={myGroup === null ? decide : undefined}
      // 「刚完成」只在**主灯**上说：这份记忆是全局的（谁最后完成的算谁），
      // 组灯拿它去报「刚完成」就成了替别的组宣布消息。
      lastDoneMs={myGroup === null ? snapshot.last_done_ms : 0}
      // 完成回执：组灯只看自己那组，主灯（含无分组用法）看全局有没有未读。
      finished={finished.state}
      // 未读留言 / 房间 @human：只在主灯上多出来的一格（见 SignalLamp 的 `mail` / `chat`）。
      mailUnread={mailUnread}
      chatUnread={chatUnread}
      groupFilter={myGroup}
    />
  );
}
