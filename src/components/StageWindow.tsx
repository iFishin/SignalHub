import { useEffect, useMemo, useState } from "react";
import type { CSSProperties } from "react";
import { invoke } from "@tauri-apps/api/core";
import type { Snapshot } from "../lib/types";
import type { Settings } from "../lib/useSettings";
import { useMessages, useLang } from "../lib/i18n";
import { signalLabel } from "../lib/signals";
import { formatAge } from "../lib/age";
import { labelOf, labelPrefOf, orderVisible } from "../lib/lampSort";
import { buildInbox, formatAge as formatSpan, NEED_STATES } from "../lib/inboxRows";
import { buildAwaySummary, isQuiet, type AwayEvent } from "../lib/awaySummary";
import { useNow } from "../lib/useNow";
import { setStage, useToggles } from "../lib/useToggles";
import { inTauri } from "../lib/env";
import { clipToCapacity, resolveStageLayout, stageColumns } from "../lib/stageGrid";
import {
  ACTIVITY_WINDOW_MS,
  activityBuckets,
  peakBucket,
} from "../lib/stageActivity";
import { lampVars, resolveShapes, rhythmDelay } from "../lib/lampStyle";

/**
 * 展示模式的大屏看板。
 *
 * **这不是被放大的灯牌。** `lamp.css` 的几何全挂在 `--size` 上（22px 档），另外
 * 还有圆环 196px、气泡 132px、1px 描边、14px 留白这些写死的 px；把 `--size`
 * 抬到几百只会得到一块比例崩掉、又被 `overflow:hidden` 裁掉的桌面小牌。这里
 * 另起一套 `stage.css` 网格，只复用 `state.css` 的状态色与 `signalLabel` /
 * `formatAge` / `buildInbox` 这些纯函数。
 *
 * **但那盏灯必须搬上来。** 第一版只画了「组名 + 状态词 + 时长」，看起来像一块
 * 状态表 —— 而这一屏的灵魂是灯珠：颜色、形状（含「全局是圆时 permission / error
 * 画圆角方」的色盲特判）、以及该状态自己的闪烁节奏。所以每张卡里都有一颗
 * `.stage-dot`，它从 `lampVars(settings)` 拿 `--c-*` 与 `--anim-*`、从
 * `resolveShapes` 拿形状、从 `rhythmDelay` 拿呼吸相位 —— 和桌面上的灯**同源**，
 * 不是另画一个圆。尺寸是唯一分开的地方：这里按卡片宽度算（见 `stage.css`），
 * 因为 `--size` 那套 px 抬到这个尺度会全部失衡。
 *
 * **默认只画灯牌本来就有的语义**（组名、状态词、持续时长、`×N`、机器标记），
 * 收件箱详情、审批气泡、命令内容一律不搬上来 —— 会议投屏时这就是天然的脱敏。
 * 0.6.13 起 `stage_detail` 能往上开两档（一句消息 / 会话明细），但**默认仍是
 * 只画状态**，而且那两档也绝不包含审批详情、命令全文、token、文件内容：
 * 它们画的是「组最近一次上报的那句话」和「组里有哪几个会话」，上限就在这里。
 *
 * 顶部两行是「此刻」与「离开这段时间」摘要，复用收件箱那份 `buildAwaySummary`：
 * 起点是**打开展示模式那一刻**（Rust 记在内存里的 `stage_since_ms`，不落盘），
 * 正好对应用户走开的时刻；不足 10 分钟不显示，和收件箱同一条阈值。
 *
 * 0.6.13 接上了事件流水（`get_events`，和收件箱同一条通道、同一份降级写法）：
 * 摘要能数到「离开期间跑完又消失的会话」，活动条能看到这半小时是在推进还是停着。
 * **读不到就安静退回只看快照** —— 不弹错、不空屏。
 */

/** 一张卡最多列几个会话，多的折成 `+N`。 */
const SESSION_ROWS = 3;

/** 「刚更新」的时间窗。只允许短时脉冲，不允许常驻动效（一屏十几张都在呼吸会很烦）。 */
const FRESH_MS = 20_000;

/** 活动条开着时多久拉一次事件。默认档只在进入时拉一次（见下方的 `poll`）。 */
const POLL_MS = 30_000;

export function StageWindow({ snapshot, settings }: {
  snapshot: Snapshot;
  settings: Settings;
}) {
  const m = useMessages();
  const lang = useLang();
  const toggles = useToggles();
  // 窗口是**启动时就加载、只是不显示**的静态窗口，所以这一页在没有展示时会一直
  // 挂在后台。`useNow` 的定时器只在真正开着时才起，别让一个隐藏窗口每秒算一次
  // 「已持续」。
  const now = useNow(toggles.stage);

  // 颜色（`--c-*`）与逐状态节奏（`--anim-*`）都由这一份变量提供，挂在 `.stage`
  // 根上 —— 和灯球用的是同一个 `lampVars`，用户在外观里改的配色 / 闪烁速度
  // 会原样反映到大屏，不用第二套映射。
  const vars = useMemo(() => lampVars(settings), [settings]);
  const shapes = useMemo(() => resolveShapes(settings), [settings]);

  // 键盘逃生。静态窗口配的是 focus:false，Rust 在 `present()` 里主动 set_focus；
  // 这里仍保留托盘与全局快捷键两条不依赖焦点的通道（见 stage.rs / tray.rs）。
  useEffect(() => {
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key !== "Escape") return;
      event.preventDefault();
      if (inTauri) setStage(false).catch((err) => console.error("退出展示模式失败", err));
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, []);

  const leave = () => {
    if (inTauri) setStage(false).catch((err) => console.error("退出展示模式失败", err));
  };

  /**
   * 事件流水。**增强，不是依赖**：读不到就保留空数组，摘要退回只看快照、
   * 活动条不画 —— 和收件箱的 `computeAway` 同一套降级。
   *
   * 起点是 `stage_since_ms`（进入展示模式的时刻）：展示模式本来就为「你走开的
   * 这段时间」服务，所以这里不需要另一条基准。`stage_since_ms` 为 0 时（Rust 还
   * 没记上、或非 Tauri 预览）直接用此刻，避免拿一个史前时间点把整份流水拉下来。
   */
  const [events, setEvents] = useState<AwayEvent[]>([]);
  /** 活动条的时间锚点。只在拉事件时更新，**不跟 `now` 走**（见 stageActivity）。 */
  const [anchor, setAnchor] = useState(0);

  useEffect(() => {
    if (!toggles.stage || !inTauri) {
      setEvents([]);
      return;
    }
    let disposed = false;
    const since = toggles.stage_since_ms || Date.now();
    // 活动条要持续新鲜才看得出「在推进」，所以它开着时每 30 秒补一次；默认档
    // 只在进来时拉一次 —— 摘要只需要「离开期间」那一段，之后不必再问。
    const poll = settings.stage_activity;
    const load = () => {
      invoke<AwayEvent[]>("get_events", { sinceMs: since, limit: 5000 })
        .then((list) => {
          if (disposed) return;
          // 只留展示窗口内的：开会半小时也不会把这个数组撑大（原始流水最多
          // 5000 条，用完即丢）。
          const edge = Date.now() - ACTIVITY_WINDOW_MS;
          setEvents(list.filter((event) => event.ts_ms >= edge));
          setAnchor(Date.now());
        })
        .catch((err) => {
          // 不 setState —— 保留上一批（可能是空），摘要与活动条自然降级。
          console.error("get_events 失败，展示模式只看快照", err);
        });
    };
    load();
    const timer = poll ? window.setInterval(load, POLL_MS) : null;
    return () => {
      disposed = true;
      if (timer !== null) window.clearInterval(timer);
    };
  }, [toggles.stage, toggles.stage_since_ms, settings.stage_activity]);

  // 顺序和隐藏都跟灯牌一致（`orderVisible` 与 Rust 的 visible_groups 同一套规则），
  // 不另排一次 —— 大屏上最要紧的那组必须仍然在最前面。截断也发生在这一步之后：
  // 被砍掉的永远是离用户最远的组，而不是随机一组。
  const cards = useMemo(
    () =>
      orderVisible(snapshot.groups, settings.hidden_groups, settings.group_meta).map((group) => {
        // 机器标记只对远程会话有意义。去重后取一台显示，多台补 `+N` —— 一台机器
        // 名字就够长了，全列出来会把组名挤掉。
        const machines = [
          ...new Set(
            group.sessions
              .map((session) => session.machine)
              .filter((machine): machine is string => !!machine),
          ),
        ];
        return {
          key: group.name,
          name: labelOf(group, settings.group_meta, labelPrefOf(settings)),
          state: group.aggregate,
          // 形状与灯珠一致：含色盲特判，不能在大屏上简化成「一律圆形」。
          shape: shapes[group.aggregate],
          sinceMs: group.since_ms,
          // 沉默进度：空心环用它画那截逐渐缩短的弧（和灯珠同一条 `--progress`）。
          progress: group.stale_progress,
          // 呼吸相位按组名散开，多组同时「在干活」时不会整块板同频闪。
          rhythm: rhythmDelay(settings, group.name, group.aggregate),
          message: group.message,
          /** 组里的会话数。`1` 时不画 `×N` —— 那本来就是默认的样子。 */
          count: group.sessions.length,
          machines,
          sessions: group.sessions.slice(0, SESSION_ROWS).map((session) => ({
            id: session.id,
            // 「谁」比「哪次调用」重要：agent 通常最短也最能区分。没有时退到
            // 会话标题，再没有就取 id 前几位（截断的 uuid 仍能区分两个会话）。
            agent: session.agent || session.name || session.id.slice(0, 6),
            state: session.state,
          })),
          moreSessions: Math.max(0, group.sessions.length - SESSION_ROWS),
          // 「有人在等你」的判据和收件箱同一份（NEED_STATES），不是另写一遍。
          need: NEED_STATES.includes(group.aggregate),
        };
      }),
    [snapshot.groups, settings, shapes],
  );

  // 「此刻」这一行与离开摘要共用同一份摊平后的行，不新增 IPC：
  // buildInbox 是纯函数，AwaySummary 只读它的分段数组。
  const model = useMemo(
    () => buildInbox(snapshot, [], settings.group_meta, labelPrefOf(settings)),
    [snapshot, settings],
  );

  // 措辞直接复用收件箱那套：`nowParts` 和下面的离开摘要读的是同一份分段，
  // 不该一处写「条」一处写「个」。
  const nowParts = useMemo(() => {
    const parts: string[] = [];
    if (model.need.length > 0) parts.push(m.inbox.awayNeed(model.need.length));
    if (model.done.length > 0) parts.push(m.inbox.awayDone(model.done.length));
    if (model.running.length > 0) parts.push(m.inbox.awayRunning(model.running.length));
    if (parts.length === 0) parts.push(m.inbox.awayQuiet);
    return parts;
  }, [model, m.inbox]);

  // 事件流水是增强：读不到时 `buildAwaySummary` 会安静地只数快照里还在的行
  // （见 awaySummary.ts 的降级）。拿到时它能数到「跑完就被删掉」的那批会话 ——
  // 而那种会话恰恰是「你不在的时候到底干完了几个」最想要的那部分答案。
  const away = useMemo(
    () => buildAwaySummary(model, now, toggles.stage_since_ms || null, events),
    [model, now, toggles.stage_since_ms, events],
  );
  const awayParts = useMemo(() => {
    if (!away) return [];
    if (isQuiet(away)) return [m.inbox.awayQuiet];
    const parts: string[] = [];
    // 顺序和收件箱一致：等你 > 失败 > 完成 > 在跑
    if (away.need > 0) parts.push(m.inbox.awayNeed(away.need));
    if (away.failed > 0) parts.push(m.inbox.awayFailed(away.failed));
    if (away.done > 0) parts.push(m.inbox.awayDone(away.done));
    if (away.running > 0) parts.push(m.inbox.awayRunning(away.running));
    return parts;
  }, [away, m.inbox]);

  // 版式与容量。`auto` 在 `lib/stageGrid.ts` 里落成一档具体版式；超容量按优先级
  // 截断，底部写一行「另有 N 组」—— 投屏上不出现滚动条。
  const layout = resolveStageLayout(settings.stage_layout, cards.length);
  const clip = clipToCapacity(cards, layout);
  const shown = clip.shown;
  // 主次版式里首卡要跨过右侧所有行。行数只能是整数，所以走内联样式而不是
  // `span var(--x)`（后者在多数引擎里不生效，且不报错）。
  const heroRows = Math.max(1, shown.length - 1);

  // 列数按组数算，不交给 `auto-fit`：它只认「一格至少多宽」，于是 5 组会排出
  // 4 + 1、9 组排出 4 + 4 + 1，最后一行永远填不满。规则与取舍见 `lib/stageGrid.ts`。
  const cols = useMemo(() => stageColumns(shown.length), [shown.length]);

  // 活动条：分桶只依赖「事件 + 锚点」，不读 `now` —— 否则整条每秒重排一次。
  const buckets = useMemo(() => activityBuckets(events, anchor), [events, anchor]);
  const peak = useMemo(() => peakBucket(buckets), [buckets]);

  return (
    <div
      className="stage"
      data-state={snapshot.aggregate}
      data-scale={settings.stage_scale}
      style={vars}
    >
      <header className="stage-head">
        <div className="stage-head-main">
          {/* 总览灯：整屏最差的那一档。真实灯球上主要就是看这一颗 —— 远处先
              知道「是红是绿」，再低头找是哪一组。它和有组灯珠共用同一套形状 /
              节奏规则，只是尺寸小一档（见 stage.css 的 `.stage-head-dot`）。 */}
          <span
            aria-hidden="true"
            className="stage-dot stage-head-dot"
            data-shape={shapes[snapshot.aggregate]}
            data-state={snapshot.aggregate}
          />
          <span className="stage-title">{m.stage.title}</span>
          <span className="stage-count">{m.stage.groups(cards.length)}</span>
        </div>
        <div className="stage-head-actions">
          <span className="stage-hint">{m.stage.exitHint(toggles.stage_shortcut)}</span>
          <button type="button" className="stage-exit" onClick={leave}>
            {m.stage.exit}
          </button>
        </div>
      </header>

      <div className="stage-summary" role="status">
        <div className="stage-summary-row">
          <span className="stage-summary-label">{m.stage.now}</span>
          <span className="stage-summary-parts">{nowParts.join(" · ")}</span>
        </div>
        {away && awayParts.length > 0 && (
          <div className="stage-summary-row">
            {/* 复用收件箱那句「你离开的 12m 里」，不另造一份措辞 */}
            <span className="stage-summary-label">
              {m.inbox.awayFor(formatSpan(away.awayMs))}
            </span>
            <span className="stage-summary-parts">{awayParts.join(" · ")}</span>
          </div>
        )}
      </div>

      {settings.stage_activity && (
        <div className="stage-activity">
          <span className="stage-activity-label">{m.stage.activity}</span>
          {/* 纯图形：这 15 格说的是「密不密」，读屏念一遍数字没有意义。 */}
          <span className="stage-bars" aria-hidden="true">
            {buckets.map((count, index) => (
              <span
                className="stage-bar"
                key={index}
                style={
                  {
                    // 归一化成 0..1，最密的格子满亮度。全空时 `peak` 为 0，
                    // 所有格子都落在「空」那一档（见 stage.css 的 .stage-bar）。
                    "--v": peak > 0 ? count / peak : 0,
                  } as CSSProperties
                }
              />
            ))}
          </span>
        </div>
      )}

      <main
        className="stage-grid"
        data-layout={layout}
        style={{ "--stage-cols": cols } as CSSProperties}
      >
        {shown.length === 0 ? (
          <div className="stage-empty">
            <p className="stage-empty-title">{m.stage.empty}</p>
            {/* 一屏全空时，光有一句「没有组」分不清「没在跑」和「坏了 / 没连上」。
                最近一次完成的时刻是唯一能回答这个问题的东西（`last_done_ms`）。 */}
            {snapshot.last_done_ms > 0 && (
              <p className="stage-empty-last">
                {m.stage.lastDone(formatAge(snapshot.last_done_ms, now))}
              </p>
            )}
          </div>
        ) : (
          shown.map((card, index) => (
            <article
              className="stage-card"
              data-state={card.state}
              // 空串而不是 `true`：React 对 `data-*` 会把 true 转成 "true"，
              // CSS 的 `[data-need]` 匹配的是「存在」，两种都行，但空串更干净。
              data-need={card.need ? "" : undefined}
              key={card.key}
              style={layout === "hero" && index === 0 ? { gridRow: `span ${heroRows}` } : undefined}
            >
              {/* 灯珠。`aria-hidden` 是因为它和右边那行状态词是同一件事 ——
                  读屏时念两遍没有意义。
                  `key` 带上 `sinceMs`：这一组刚变过状态时重建一次节点，好让那圈
                  一次性的脉冲从头上重播（连续事件只会有一轮，不叠加）。 */}
              <span
                aria-hidden="true"
                className="stage-dot"
                data-shape={card.shape}
                data-state={card.state}
                data-fresh={
                  card.sinceMs > 0 && now - card.sinceMs < FRESH_MS ? "" : undefined
                }
                key={`${card.key}:${card.sinceMs}`}
                style={
                  {
                    "--rhythm-delay": card.rhythm,
                    ...(card.progress != null ? { "--progress": card.progress } : {}),
                  } as CSSProperties
                }
              />
              <span className="stage-card-body">
                <span className="stage-card-state">{signalLabel(lang, card.state)}</span>
                <span className="stage-card-title">
                  <span className="stage-card-name" title={card.name}>
                    {card.name}
                  </span>
                  {/* 多会话组原本和单会话组长得一模一样，而「这个组里挂着 6 个
                      会话」本身就是信息。它不含任何内容，所以默认档就画。 */}
                  {card.count > 1 && (
                    <span className="stage-card-count">×{card.count}</span>
                  )}
                  {card.machines.length > 0 && (
                    <span className="stage-card-machine" title={card.machines.join(" · ")}>
                      {card.machines[0]}
                      {card.machines.length > 1 ? ` +${card.machines.length - 1}` : ""}
                    </span>
                  )}
                </span>
                {/* 明细第一档：组最近一次上报的那句话。**只有用户显式打开才画** ——
                    那一行多半是命令或文件名，投屏时整间会议室都看得见。 */}
                {settings.stage_detail !== "state" && card.message && (
                  <span className="stage-card-message" title={card.message}>
                    {card.message}
                  </span>
                )}
                {/* 明细第二档：组里的会话（最多三条 + `+N`），每条带智能体名与
                    状态色点。仍然只有「谁 / 在干什么状态的什么」，没有命令内容。 */}
                {settings.stage_detail === "sessions" && card.sessions.length > 0 && (
                  <span className="stage-card-sessions">
                    {card.sessions.map((session) => (
                      <span className="stage-session" key={session.id}>
                        <span
                          aria-hidden="true"
                          className="stage-session-dot"
                          data-state={session.state}
                        />
                        <span className="stage-session-agent">{session.agent}</span>
                      </span>
                    ))}
                    {card.moreSessions > 0 && (
                      <span className="stage-session-more">+{card.moreSessions}</span>
                    )}
                  </span>
                )}
                {/* 「12m」在投屏语境下说的是「它已经这样 12 分钟了」；「已等 12m」
                    说的是「有人在等你，而且已经等了 12 分钟」—— 同一件事，但后者
                    才是需要被看见的那句。 */}
                <span className="stage-card-age">
                  {card.need
                    ? m.stage.waitedFor(formatAge(card.sinceMs, now))
                    : formatAge(card.sinceMs, now)}
                </span>
              </span>
            </article>
          ))
        )}
      </main>

      {/* 截断的诚实交代。不说的话，屏幕上少了几组是看不出来的 —— 而投屏上
          「少了一组在等你」正是最不该被静默吞掉的错误。 */}
      {clip.hidden > 0 && <p className="stage-more">{m.stage.moreGroups(clip.hidden)}</p>}

      <footer className="stage-foot">{m.stage.foot}</footer>
    </div>
  );
}
