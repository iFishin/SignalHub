import {
  createContext,
  useContext,
  useEffect,
  useId,
  useRef,
  useState,
  type ChangeEvent,
  type KeyboardEvent as ReactKeyboardEvent,
} from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { open, save } from "@tauri-apps/plugin-dialog";
import { inTauri } from "../lib/env";
import {
  clearSettingsTab,
  readSettingsSub,
  readSettingsTab,
  OPEN_TAB_EVENT,
} from "../lib/settingsIntent";
import {
  groupForTab,
  matchesTab,
  tabGroups,
  tabIds,
  type GroupId,
  type Tab,
  type TabGroup,
} from "../lib/settingsNavigation";
import { Icon } from "./Icon";
import { signalLabel } from "../lib/signals";
import { DemoStage } from "./DemoStage";
import { CallMePage } from "./CallMePage";
import { CallMeMessages } from "./CallMeMessages";
import { ChatRooms } from "./ChatRooms";
import { LocalPanel, LocalTabs, PageHeader } from "./settings/SettingsPage";
import { labelOf, labelPrefOf } from "../lib/lampSort";
import { SIGN_OPACITY_MIN, stateOverridden, lampVars, resolveShapes, cornerLights, edgeLightKinds, edgeBlinks, lightBlink, minutesToClock, clockToMinutes, toneOf } from "../lib/lampStyle";
import {
  commitHeader,
  withoutHeader,
  MAX_HOOK_HEADERS,
} from "../lib/hookHeaders";
import { useLang, useMessages, type Lang, type Messages } from "../lib/i18n";
import { plainRich } from "../lib/richText";
import { RichText } from "./RichText";
import { useSettings, updateSettings, DEFAULTS, HTTP_PRESETS, EDGE_SLOTS, CORNER_SLOTS, SLOT_IDS, type Settings, type Shape, type Palette, type SignRadius, type SignBorder, type SignTint, type SignText, type SignFont, type SignGap, type SignEmphasis, type SignCorner, type SignLights, type SlotId, type EdgeLight, type SignOutline, type Effect, type LightTrigger, type LightScale, type LightAlpha, type LightColor, type HttpPreset, type Hook, type Device, type Machine, type MachineHealth, type StateStyle, type GroupMeta, type SignLabel, type StageDetail, type StageLayout, type StageScale } from "../lib/useSettings";
import {
  useToggles,
  setAutostart,
  setPassThrough,
  setStage,
} from "../lib/useToggles";
import { useStats } from "../lib/useStats";
import { useHistory, type DayRow } from "../lib/useHistory";
import { useApprovalLog, type ApprovalRecord } from "../lib/useApprovalLog";
import { useTimeline, type TimelineSegment } from "../lib/useTimeline";
import {
  buildHealth,
  healthCounts,
  healthReport,
  healthVerdict,
  type HealthCheck,
} from "../lib/health";
import { buildDigest, digestMarkdown, type DigestFact } from "../lib/digest";
import { buildInsights, insightsMarkdown, type InsightFact } from "../lib/insights";
import { useInsights } from "../lib/useInsights";
import { useOutboundLog, lastAttemptFor, type Attempt } from "../lib/useOutboundLog";
import { useNow } from "../lib/useNow";
import { formatAge } from "../lib/age";
import { unreadCount } from "../lib/callme";
import { useCallMe } from "../lib/useCallMe";
import { useRooms } from "../lib/useRooms";
import { mentionUnread } from "../lib/chat";
import {
  groupReceipts,
  addCustomAgent,
  openCustomAgents,
  useAgents,
  useCustomAgents,
  useHookLog,
  useReceipts,
  predatingPid,
  wroteSomething,
  type AgentStatus,
  type CustomAgentsInfo,
  type HookChange,
  type Receipt,
} from "../lib/useAgents";
import { useStateTtls } from "../lib/useStateTtls";
import { useShortcuts, type ShortcutStatus } from "../lib/useShortcuts";
import { percent, progressLabel } from "../lib/updateProgress";
import { useUpdate } from "../lib/useUpdate";
import { colorVars, resolveColors } from "../lib/palettes";
import {
  presets,
  isActivePreset,
  stylePresets,
  isActiveStylePreset,
  applyStylePreset,
  skins,
  isActiveSkin,
} from "../lib/presets";
import { nameChanged, withGroupName } from "../lib/groupMeta";
import { HOOK_SCENES, cloneHook, hookSceneLabel } from "../lib/hookPresets";
import { buildOnboardingPrompt } from "../lib/onboardingPrompt";
import { buildApprovalPrompt } from "../lib/approvalPrompt";
import {
  checkAgentDraft,
  EMPTY_AGENT_DRAFT,
  type AgentDraft,
} from "../lib/customAgentForm";
import {
  NOTIFY_STATES,
  SIGNALS,
  REPORTABLE_SIGNALS,
  type GroupView,
  type SignalState,
  type Snapshot,
} from "../lib/types";
import {
  DEV_LIGHT_IDS,
  DEV_LIGHT_PRESETS,
  DEV_SCENARIOS,
  DEV_SESSION_PREFIX,
  DEV_STATES,
  DEV_TTL_MS,
  DEV_TTLS,
  devSessionId,
  type DevTtl,
} from "../lib/devScenarios";

/**
 * 给「在自己的事件钩子里调」那一类智能体抄的那条命令。
 *
 * **不进 i18n**：它就是一条 shell 命令，`--agent <name>` 里的名字是给上报体用的
 * 标识（`claude-code` / `cursor` / `goose` …，接入页里都列着），翻成中文只会让人
 * 抄错。会话 id 留成占位符 —— 那个值只有对方自己知道。
 *
 * 以前这里点名 Pi：Pi 现在有了一键接入（插件式，见 hooks.rs），再拿它当例子会让人
 * 以为 Pi 还得手抄。
 */
const HOOK_AGENT_COMMAND =
  'signalhub working --agent <name> --session "<session-id>"';

/**
 * 「包一条命令」那条 —— **通用适配**，见 api.md §4.13。
 *
 * 它和上面那条的区别值得摆在界面上：这条**不需要对方有任何 hook 支持**，只要它是个
 * 能跑的命令。对「市场上那些没听说过的工具」来说，这是唯一一条确定能走通的路。
 */
const WRAP_COMMAND = 'signalhub run --agent <name> -- <命令>';

/**
 * 能走 **HTTP 式接入**的那几家。
 *
 * 判据在 Rust 侧（`hooks::supports_http`），这里只是界面上的那张名单 ——
 * 两边都写是因为按钮的显隐在前端，而真正的拒绝在后端。**加一家时必须两边一起改**，
 * 漏了前端会让用户看不到那个按钮，漏了后端会让他点了收到一句「只支持…」。
 *
 * CSC 进来的理由：它是 Claude Code 的分支，官方 hooks 指南里有独立的 HTTP hooks
 * 一节，形状与 Claude Code 一致。而 Windows portable 用户那边，命令式要写一条
 * 指向 `signalhub.exe` 的绝对路径 —— portable 目录一移动（或者从 zip 里直接运行、
 * 落到临时目录）就整条失效，而 HTTP 式不依赖任何可执行文件。
 */
const HTTP_AGENTS = new Set(["claude-code", "csc"]);

/**
 * 「试一下」那一排按钮发哪几个状态。
 *
 * 挑的是**视觉上各不相同**的四个：绿闪（在干活）、红闪（等你授权）、红频闪
 * （出错了）、一次性脉冲 + 常亮（完成了）。四种节奏和两种颜色各出现一次，
 * 所以点完这一排，用户对「灯长什么样」就有了完整的印象 —— 比只发一个
 * `working` 有用得多。
 *
 * 顺序按「从没事到有事」排，和状态码表里的优先级大体一致。
 */
const TRY_STATES = ["working", "done", "permission", "error"] as const;

/** 与 Rust 侧 config.rs 的 MIN_SIZE / MAX_SIZE / DEFAULT_SIZE 保持一致。 */
function sizeOptions(m: Messages): { label: string; value: number }[] {
  return [
    { label: m.sizeSmall, value: 16 },
    { label: m.sizeMedium, value: 22 },
    { label: m.sizeLarge, value: 32 },
  ];
}

/**
 * 展示模式的三组选项。三组都单独成行、都用 `seg`：它们各自只有 2–4 档，而且
 * 都是「选一个就是这样」的观感选择，没有连续值可拖。
 *
 * 顺序即界面顺序，也和 Rust 枚举的声明顺序一致（`lowercase` 就是落盘值）——
 * 两边顺序不一样时，按记忆找「上次那一档」会找错位置。
 */
function stageDetailOptions(m: Messages): { label: string; value: StageDetail }[] {
  return [
    { label: m.stage.detailState, value: "state" },
    { label: m.stage.detailMessage, value: "message" },
    { label: m.stage.detailSessions, value: "sessions" },
  ];
}

function stageLayoutOptions(m: Messages): { label: string; value: StageLayout }[] {
  return [
    { label: m.stage.layoutAuto, value: "auto" },
    { label: m.stage.layoutGrid, value: "grid" },
    { label: m.stage.layoutHero, value: "hero" },
    { label: m.stage.layoutList, value: "list" },
  ];
}

function stageScaleOptions(m: Messages): { label: string; value: StageScale }[] {
  return [
    { label: m.stage.scaleStandard, value: "standard" },
    { label: m.stage.scaleFar, value: "far" },
  ];
}

/**
 * 与 Rust 侧 `config::Shape` 一致。
 *
 * 0.6.5 从三档扩到六档：方 / 菱 / 胶囊和原来的圆 / 圆角 / 圆环是同一层东西，
 * 都是「灯珠长什么样」，所以挤在同一个 seg 里，不另开一节。六档全是短词，
 * 窄设置窗里放得下。
 */
function shapeOptions(m: Messages): { label: string; value: Shape }[] {
  return [
    { label: m.shapeCircle, value: "circle" },
    { label: m.shapeRounded, value: "rounded" },
    { label: m.shapeRing, value: "ring" },
    { label: m.shapeSquare, value: "square" },
    { label: m.shapeDiamond, value: "diamond" },
    { label: m.shapeCapsule, value: "capsule" },
  ];
}

/** 牌的**整体轮廓**。和 `sign_radius`（圆角几档）不是一回事：这里换的是外形。 */
function outlineOptions(m: Messages): { label: string; value: SignOutline }[] {
  return [
    { label: m.outlineRect, value: "rect" },
    { label: m.outlineCapsule, value: "capsule" },
    { label: m.outlineLeaf, value: "leaf" },
    { label: m.outlineArch, value: "arch" },
  ];
}

/**
 * 动效风格。第一档 = 旧的「灵动效果：关」，第二档 = 旧的开着。
 *
 * 后三档（双闪 / 心跳 / 硬闪）和前面几档不是同类：前四档给灯**加**一层东西
 * （牌上的扫光、整牌渐隐、灯珠外的光环），后三档只换**灯珠自己怎么闪**。
 * 摆在同一张表里是因为它们互斥 —— 两条轴会拼出「扫光 + 心跳」那种谁也没
 * 设计过的画面（见 config::Effect 的注释）。
 */
function effectOptions(m: Messages): { label: string; value: Effect }[] {
  return [
    { label: m.effectOff, value: "off" },
    { label: m.effectBreathe, value: "breathe" },
    { label: m.effectPulse, value: "pulse" },
    { label: m.effectSweep, value: "sweep" },
    { label: m.effectFade, value: "fade" },
    { label: m.effectDouble, value: "double" },
    { label: m.effectHeartbeat, value: "heartbeat" },
    { label: m.effectStrobe, value: "strobe" },
  ];
}

/** 与 Rust 侧 `config::Palette` 一致。给预设而不是任意取色。 */
function paletteOptions(m: Messages): { label: string; value: Palette }[] {
  return [
    { label: m.paletteDefault, value: "default" },
    { label: m.paletteColorblind, value: "colorblind" },
    { label: m.paletteVivid, value: "vivid" },
  ];
}

/*
 * 质感五档的选项表。
 *
 * 这五个函数和上面几组是同一套东西：**一个枚举 ↔ 一个 seg**，选项顺序就是枚举
 * 在 Rust 里声明的顺序（从最保守到最张扬）。值和 Rust 的 `lowercase` 序列化
 * 一一对应 —— 改名字要两边一起改，否则表现是「点了没反应」。
 */
function radiusOptions(m: Messages): { label: string; value: SignRadius }[] {
  return [
    { label: m.radiusSquare, value: "square" },
    { label: m.radiusSoft, value: "soft" },
    { label: m.radiusStandard, value: "standard" },
    { label: m.radiusRound, value: "round" },
  ];
}

function borderOptions(m: Messages): { label: string; value: SignBorder }[] {
  return [
    { label: m.borderNone, value: "none" },
    { label: m.borderHairline, value: "hairline" },
    { label: m.borderStrong, value: "strong" },
  ];
}

/**
 * 牌底。前四档是深色牌，后四档是浅色牌（翻正负片），**顺序就是两族的分界** ——
 * 浅色档统一排在后面。插在中间会让人以为「米白」只是某个深色同族里再浅一点
 * 的一档，而它连带把字色、分隔线和牌内小块一起翻深了（见 useSettings.ts）。
 *
 * 后三档是 0.6.13 采的：同族的「纸」需要一个更暖、一个偏冷、一个带灰度的，
 * 否则想要浅底的人只有纸白一种可选。
 */
function tintOptions(m: Messages): { label: string; value: SignTint }[] {
  return [
    { label: m.tintGraphite, value: "graphite" },
    { label: m.tintBlack, value: "black" },
    { label: m.tintWarm, value: "warm" },
    { label: m.tintSlate, value: "slate" },
    { label: m.tintPaper, value: "paper" },
    { label: m.tintIvory, value: "ivory" },
    { label: m.tintFrost, value: "frost" },
    { label: m.tintMist, value: "mist" },
  ];
}

function textSizeOptions(m: Messages): { label: string; value: SignText }[] {
  return [
    { label: m.textCompact, value: "compact" },
    { label: m.textStandard, value: "standard" },
    { label: m.textLarge, value: "large" },
  ];
}

function emphasisOptions(m: Messages): { label: string; value: SignEmphasis }[] {
  return [
    { label: m.emphasisAuto, value: "auto" },
    { label: m.emphasisFlat, value: "flat" },
  ];
}

/** 牌内字体。两档：系统无衬线 / 整块等宽。 */
function fontOptions(m: Messages): { label: string; value: SignFont }[] {
  return [
    { label: m.fontSystem, value: "system" },
    { label: m.fontMono, value: "mono" },
  ];
}

/**
 * 牌间距。三档而不是滑杆 —— 它影响窗口高度（牌竖着叠），
 * 而 `config.rs::SignGap` 也只能存三个倍率。见 `lampStyle.ts::SIGN_GAP_MULT`。
 */
function gapOptions(m: Messages): { label: string; value: SignGap }[] {
  return [
    { label: m.gapTight, value: "tight" },
    { label: m.gapStandard, value: "standard" },
    { label: m.gapLoose, value: "loose" },
  ];
}

/**
 * 一条边怎么亮。四档都是同一条 `border` 的变体，不是四条不同的线：
 * `fade` 是两端用 mask 淡出，`glow` 是在牌外补一层 `box-shadow`。
 *
 * 0.6.5 之前这四档描述的是「一条轨铺多大范围」（顶边 / 四边 / 辉光），
 * 上下边永远长得一样；现在每条边是独立灯位，各挑各的这一档。
 * 值和 Rust 的 `EdgeLight` `lowercase` 序列化一一对应。
 */
function edgeOptions(m: Messages): { label: string; value: EdgeLight }[] {
  return [
    { label: m.edgeOff, value: "off" },
    { label: m.edgeLine, value: "line" },
    { label: m.edgeGlow, value: "glow" },
    { label: m.edgeFade, value: "fade" },
  ];
}

/**
 * 角灯能挂什么。**每一项都只回答一个是 / 否**，所以用五档的 `select` 而不是
 * 滑杆：这里没有连续量，只有「挂哪一种」。
 */
function cornerOptions(m: Messages): { label: string; value: SignCorner }[] {
  return [
    { label: m.cornerKind.empty, value: "empty" },
    { label: m.cornerKind.state, value: "state" },
    { label: m.cornerKind.pinned, value: "pinned" },
    { label: m.cornerKind.muted, value: "muted" },
    { label: m.cornerKind.stale, value: "stale" },
    { label: m.cornerKind.passthrough, value: "passthrough" },
    { label: m.cornerKind.finished, value: "finished" },
  ];
}

/**
 * 六灯位共用的一张标签表。**别在「外观」和「行为」两页各写一份**：两页的行名
 * 指的是同一批槽（同一个 `sign_lights` 键），哪边多写一行、少写一行都会让人以为
 * 是两套设置。顺序也由 `SLOT_IDS` 一处给（上 / 下 / 顺时针四角）。
 */
function slotLabel(id: SlotId, m: Messages): string {
  switch (id) {
    case "top":
      return m.slotTop;
    case "bottom":
      return m.slotBottom;
    default:
      return m.cornerPos[id];
  }
}

/**
 * 只替换 `sign_lights` 里的**一个槽**。
 *
 * 六个灯位共用一个 Settings 字段，所以这里不能直接 `resetFor(settings,
 * "sign_lights", patch)` —— 那会把六行一起拉回默认，表现是「我只改了上边的
 * 触发，四个角却全被清空了」。类型上收成 `Record<string, string | boolean>`
 * 是因为 `EdgeSlot.kind` 与 `CornerSlot.kind` 是两个不同的枚举，用联合类型
 * 当值写回时 TS 推不出「这个键属于哪一类」；而 `blink` 是布尔，值域里得容得下
 * 它。最终写回的字段在两个结构体里都同名同义。
 */
function withLightSlot(
  lights: SignLights,
  id: SlotId,
  next: Record<string, string | boolean>,
): SignLights {
  return { ...lights, [id]: { ...lights[id], ...next } } as SignLights;
}

/** 某一行偏离默认时给一个只重置那一格的 ↺。 */
function resetSlotFor(
  settings: Settings,
  id: SlotId,
  field: "kind" | "trigger",
  patch: (next: Partial<Settings>) => void,
): (() => void) | undefined {
  if (settings.sign_lights[id][field] === DEFAULTS.sign_lights[id][field]) return undefined;
  return () =>
    patch({
      sign_lights: withLightSlot(settings.sign_lights, id, {
        [field]: DEFAULTS.sign_lights[id][field],
      }),
    });
}

/**
 * 边框光「什么时候亮」。**六个灯位共用这一张表**，放在「行为」页；「外观」页
 * 那六行管的是画法。0.6.4 之前是「一条轨 + 四角共用一个 gate」，用户想给上边
 * 和下边挑不同条件根本做不到，所以现在每槽各存一份 trigger。
 * 顺序：先是最常用的四档，再是按状态 / 时间 / 牌面事实细挑的五档。
 */
function triggerOptions(m: Messages): { label: string; value: LightTrigger }[] {
  return [
    { label: m.triggerAlways, value: "always" },
    { label: m.triggerAttention, value: "attention" },
    { label: m.triggerActive, value: "active" },
    { label: m.triggerQuiet, value: "quiet" },
    { label: m.triggerState, value: "state" },
    { label: m.triggerSchedule, value: "schedule" },
    { label: m.triggerStale, value: "stale" },
    { label: m.triggerMessage, value: "message" },
    { label: m.triggerPinned, value: "pinned" },
  ];
}

/** 会话标题怎么拼。默认第一项：只显示会话 / 项目名，不拼智能体名。 */
function labelOptions(m: Messages): { label: string; value: SignLabel }[] {
  return [
    { label: m.labelSession, value: "session" },
    { label: m.labelWithAgent, value: "with_agent" },
    { label: m.labelCustom, value: "custom" },
  ];
}

/** 边框光的三把尺子，全部放在「外观」页。边灯与角灯共用，不各给一套。 */
function scaleOptions(m: Messages): { label: string; value: LightScale }[] {
  return [
    { label: m.scaleThin, value: "thin" },
    { label: m.scaleNormal, value: "normal" },
    { label: m.scaleThick, value: "thick" },
  ];
}

function alphaOptions(m: Messages): { label: string; value: LightAlpha }[] {
  return [
    { label: m.alphaSoft, value: "soft" },
    { label: m.alphaNormal, value: "normal" },
    { label: m.alphaStrong, value: "strong" },
  ];
}

function lightColorOptions(m: Messages): { label: string; value: LightColor }[] {
  return [
    { label: m.frameColorState, value: "state" },
    { label: m.frameColorNeutral, value: "neutral" },
  ];
}

/** 牌上可以单独关掉的五段内容。顺序就是它们在牌上出现的顺序。 */
function fieldOptions(m: Messages): { key: keyof Settings["show"]; label: string }[] {
  return [
    { key: "dot", label: m.fieldDot },
    { key: "name", label: m.fieldName },
    { key: "state", label: m.fieldState },
    { key: "age", label: m.fieldAge },
    { key: "message", label: m.fieldMessage },
  ];
}

/** 与 Rust 侧 config.rs 的 MIN_BLINK_SPEED / MAX_BLINK_SPEED 一致。 */
const BLINK_RANGE = { min: 50, max: 200 };

/** 与 Rust 侧 config.rs 的 MIN_SIGN_MULT / MAX_SIGN_MULT 一致。1.0 = 原样。 */
const SIGN_MULT_RANGE = { min: 0.8, max: 2.5 };

/**
 * 单个状态的闪烁间隔选项。`""` = 跟随全局，`"0"` = 常亮。
 *
 * 给一列固定档位而不是让用户敲毫秒：10 个状态各敲一次数字太累，而「快一点 /
 * 慢一点」本来也就那么几档。配置文件里手写的、不在这张表里的值会临时补一个
 * 选项进去（见下面的 `extraBlink`），不会显示成空白。
 */
function blinkOptions(m: Messages): { label: string; value: string }[] {
  return [
    { label: m.follow, value: "" },
    { label: m.solid, value: "0" },
    { label: "2.0s", value: "2000" },
    { label: "1.2s", value: "1200" },
    { label: "0.7s", value: "700" },
    { label: "0.4s", value: "400" },
    { label: "0.2s", value: "200" },
  ];
}

/** 勿扰时段的起止小时。只有小时没有分钟 —— 见 config::QuietHours 的说明。 */
const HOURS = Array.from({ length: 24 }, (_, hour) => hour);

/**
 * 多机中枢的轮询间隔档位（毫秒）。**与 Rust 侧的 1–10 秒区间一致**。
 *
 * 给档位而不是让用户敲数字：这个值的意义是「多久发现一次变化」，1.5 秒和 2 秒
 * 的差别没人分得出来，但敲错一个 0 就变成 20 秒 —— 那时掉线要一分钟才显形。
 */
const MACHINE_POLL_CHOICES = [1000, 2000, 3000, 5000, 10_000];

/**
 * 新加一台机器时用的名字。
 *
 * **必须非空且唯一**：机器名是命名空间，空名字在 Rust 侧会被整条丢掉 ——
 * 用户点了「添加」却什么都没出现是最坏的一种表现。重名则会让两台机器的会话
 * 挤进同一个命名空间，互相覆盖。
 */
function nextMachineId(machines: Machine[]): string {
  const taken = new Set(machines.map((machine) => machine.id));
  for (let n = machines.length + 1; ; n += 1) {
    const id = `machine-${n}`;
    if (!taken.has(id)) return id;
  }
}

/** 「持续多久才提醒」的档位。0 = 立刻。 */
function alertDelayOptions(m: Messages): { label: string; value: number }[] {
  return [
    { label: m.delayNow, value: 0 },
    { label: m.seconds(3), value: 3 },
    { label: m.seconds(5), value: 5 },
    { label: m.seconds(10), value: 10 },
    { label: m.seconds(30), value: 30 },
    { label: m.oneMinute, value: 60 },
  ];
}

/**
 * 页签结构住在 `lib/settingsNavigation.ts`（五组 + 沉底的「系统」），这里只消费。
 *
 * 复杂页面（接入 / Call Me / 系统）再往里分**一层**局部子页（LocalTabs），不再加
 * 第三层，也不把子页升级成全局页签 —— 页签数已经到了搜索有价值的规模。
 */

interface Endpoint {
  port: number | null;
  /** 完整 token，不是前几位 —— 对接方要拿它去调接口。 */
  token: string | null;
  /** `~/.signalhub`，token / port / config.json / hooks.log 都在里面。 */
  dir: string | null;
  /** 「允许局域网访问」这个开关的当前值。 */
  lan_access: boolean;
  /**
   * HTTP 服务**实际**绑到了哪里（`true` = 0.0.0.0）。
   *
   * 和 `lan_access` 分开：监听地址只在启动时绑一次，所以用户改完开关、还没重启
   * 时两者不一致 —— 界面靠这个差值提示「重启才生效」。取不到（服务还没起来）
   * 就是 null，那时不提示。
   */
  bound_lan: boolean | null;
  /** 本机在局域网里的地址。取不到就是 null（完全离线 / 只有回环）。 */
  lan_ip: string | null;
  /**
   * 这台机器上该用哪个程序调 CLI。
   *
   * **打包版给的是绝对路径**（CLI 在 app 旁边、不在 PATH 上），PATH 里有 `signalhub`
   * 时才是裸名。接入提示词照着它写命令 —— 写死裸名会让免安装版用户被引导去改
   * 环境变量，而那条路本来不该走（见 `lib/onboardingPrompt.ts` 的 `cliFacts`）。
   */
  cli: string | null;
}

interface Props {
  snapshot: Snapshot;
}

/**
 * `Row` 把这一行标签的 id 放进来，里面的开关 / 滑杆据此拿到**可访问名称**。
 *
 * 没有它的话，读屏用户听到的是「开关、开关、滑杆、滑杆……」—— 哪个是「允许局域网
 * 访问」完全听不出来，而这个面板就是整个应用的控制面（issue #18）。
 */
const RowLabel = createContext<string | undefined>(undefined);

function Switch({
  on,
  onChange,
  disabled,
  title,
  label,
}: {
  on: boolean;
  onChange: (on: boolean) => void;
  /** 这一行暂时画不出效果时禁用（例如灯位本身没选任何画法）。 */
  disabled?: boolean;
  title?: string;
  /** 覆盖无障碍名字。一行里有几个控件时，默认取整行标签会读错。 */
  label?: string;
}) {
  const labelId = useContext(RowLabel);
  return (
    <button
      type="button"
      className="switch"
      role="switch"
      aria-checked={on}
      {...(label ? { "aria-label": label } : { "aria-labelledby": labelId })}
      data-on={on}
      disabled={disabled}
      title={title}
      onClick={() => onChange(!on)}
    >
      <span className="knob" />
    </button>
  );
}

/**
 * 一行的「当前值偏离默认了吗」。偏离了就给出「恢复默认」的回调，否则 `undefined`。
 *
 * 判据是模块级的 `DEFAULTS`（`lib/useSettings.ts`）—— 导出 / 导入、Rust 的
 * `Default::default()` 用的都是它，所以不存在「第二个默认值」。值可能是数组或
 * 对象（牌上显示哪几段、勿扰时段、分组偏好），所以用 JSON 比 —— 这几个都是
 * 小对象，比一次的代价远小于维护一份「本行对应哪个字段」的映射。
 *
 * **凡是背后是 `Settings` 字段的行都该有它**。没有的只有两类：背后是运行期状态
 * 的（点击穿透、开机自启、通知权限）和「一次改好几个字段」的预设那行 —— 给预设
 * 挂一个 ↺，会让人以为撤销的是「上一个预设」，其实会把那几项一起拉回默认。
 */
function resetFor<K extends keyof Settings>(
  settings: Settings,
  key: K,
  patch: (next: Partial<Settings>) => void,
): (() => void) | undefined {
  if (JSON.stringify(settings[key]) === JSON.stringify(DEFAULTS[key])) return undefined;
  return () => patch({ [key]: DEFAULTS[key] } as Partial<Settings>);
}

/**
 * 折叠形态的实时预览：三行样机，和真灯用**同一套** `.fold-board` / `.fold-row`
 * 类名与 `lampVars` 变量。只有灯的两个档不画板，直接几颗裸点。
 *
 * 这里刻意不复用 `SignalLamp`：那一个组件带着拖拽、通知、审批、悬停展开等
 * 一整套运行时，预览只需要几何与画法。照抄三行 DOM 的代价是结构改了要手动
 * 跟上，收益是预览永远不会被某个运行时开关悄悄改样。
 *
 * 图注不在这里画：`LookPreview` 给两种形态统一配一行小字，两边字号与灰度
 * 才不会各自漂移。这里只负责「图」本身。
 */
function FoldPreview({ settings }: { settings: Settings }) {
  const lang = useLang();
  const m = useMessages();
  const shapes = resolveShapes(settings);
  // 组名走 `m.demoGroup` —— 和演示页同一份文案。原来写死 `review / build / api`，
  // 中文界面的预览里会突然冒出三个英文词，而它偏偏是「让你看清自己配了什么」
  // 的那一段（尤其「折叠内容 = 组名」这一档，看到的就是这三个词）。
  // 第一格的状态**和上面那块展开预览一样用 `attention`**：`permission` 会被
  // 强制画成圆角方，用户选「形状 = 圆」时这一格永远不跟着变。
  const samples: { state: SignalState; name: string }[] = [
    { state: "attention", name: m.demoGroup.review },
    { state: "working", name: m.demoGroup.build },
    { state: "done", name: m.demoGroup.api },
  ];
  const label = settings.fold_label;
  // 状态词走和真灯同一个 `signalLabel`：预览里写死一句中文的话，英文界面
  // 会突然冒出四个汉字 —— 而它偏偏是「让用户看清自己配了什么」的那一段。
  const textFor = (sample: (typeof samples)[number], index: number) =>
    label === "name"
      ? sample.name
      : label === "index"
        ? String(index + 1)
        : label === "state"
          ? signalLabel(lang, sample.state)
          : "";
  return (
    <div className="fold-preview">
      <div
        className="lamp-root"
        style={{ "--size": `${settings.size}px`, ...lampVars(settings) } as React.CSSProperties}
        data-collapsed="true"
        data-fold-axis={settings.fold_axis}
        data-fold-label={label}
        data-sign-radius={settings.sign_radius}
        data-sign-border={settings.sign_border}
        data-sign-tint={settings.sign_tint}
        data-sign-text={settings.sign_text}
        data-sign-font={settings.sign_font}
        data-sign-outline={settings.sign_outline}
      >
        {label === "none" ? (
          samples.map((sample) => (
            <span
              key={sample.state}
              className="dot lamp-dot"
              data-state={sample.state}
              data-shape={shapes[sample.state]}
            />
          ))
        ) : (
          <div className="fold-board" data-axis={settings.fold_axis} data-label={label} data-rows={samples.length}>
            {samples.map((sample, index) => (
              <div key={sample.state} className="fold-row" data-label={label}>
                <span
                  className="dot lamp-dot"
                  data-state={sample.state}
                  data-shape={shapes[sample.state]}
                />
                <span className="fold-text">{textFor(sample, index)}</span>
              </div>
            ))}
          </div>
        )}
      </div>
    </div>
  );
}

/**
 * 预览里的一条合成组。
 *
 * **为什么不用两个写死的字符串**：真灯上组名走 `labelOf(group, meta, labelPref)`，
 * 它要 `sessions` 才能拼出「会话 · 智能体」、才认「会话标题」那三档（只显示会话名 /
 * 会话 · 智能体 / 自定义模板）。预览要是写死一个词，用户调那三档时牌上一个字都不
 * 动 —— 和他的原话「设置了也不生效」是同一类坏体验。造一条真的 `SessionView`，
 * 三档就都能在预览里当场看见。
 */
function previewGroup(
  name: string,
  spec: {
    /** 会话标题。牌上默认显示的就是它（`labelParts` 优先取 `sessions[].name`）。 */
    title: string;
    agent: string;
    cwd: string;
    state: SignalState;
    message: string | null;
    ageMs: number;
  },
  now: number,
): GroupView {
  // `default_label` 就是服务端给会话组的那句「目录末段 · 智能体」，
  // 「会话标题 = 会话 · 智能体」那一档读的正是它。留 `null` 的话预览在那档下
  // 会退回裸组名，而真灯上写的是两个词 —— 又是一处「预览和真灯不一样」。
  // 用标题而不是 cwd 末段：预览里的 cwd 是编的，写死 `orders` / `billing`
  // 会让中文界面的牌上冒出英文词（折叠预览那边踩过同一个坑）。
  return {
    name,
    default_label: `${spec.title} · ${spec.agent}`,
    aggregate: spec.state,
    message: spec.message,
    since_ms: now - spec.ageMs,
    stale_progress: null,
    // 预览不演推迟：推迟是用户对某一组下的令，没有「默认长相」可预览。
    snooze_until_ms: 0,
    sessions: [
      {
        id: name,
        state: spec.state,
        agent: spec.agent,
        cwd: spec.cwd,
        name: spec.title,
        message: spec.message,
        age_ms: spec.ageMs,
        stale_progress: null,
        machine: null,
      },
    ],
  };
}

/**
 * 「牌长这样」的实时预览。
 *
 * **为什么要有它**：改外观的时候你不一定看得见那盏灯 —— 它可能被别的窗口挡住、
 * 可能收成了一排点、可能在你正看着的这块屏之外。没有预览，「牌宽 ×1.4」就是在盲改。
 *
 * 它用的是**真的那套 CSS 变量和类名**（`lampVars` + `.lamp-root` / `.sign` / `.dot`），
 * 所以大小、形态、形状、配色、透明度、闪烁节奏、牌宽高倍率全都跟着变，一个都不用
 * 在这里重算。代价是这份标记是**照着 `SignalLamp` 写的**：那边改了结构，这里要手动
 * 跟上（跟不上的后果止于观感，不会出错）。
 *
 * 0.6.7 起**三条内容也走真灯那几个函数**，不再写死：组名 `labelOf`（认「会话标题」
 * 三档与自定义显示名）、状态词 `shortSignal`、时长 `formatAge`。写死的时候，调
 * 「会话标题」预览一个字都不动 —— 和「设置了也不生效」是同一类坏体验。
 */
function LampPreview({ settings }: { settings: Settings }) {
  const m = useMessages();
  const shapes = resolveShapes(settings);
  // 三块**不同组**的牌：一块「等你关注」、一块「忙碌 + 说明」、一块「刚跑完」。
  //
  // **第一块用 `attention` 而不是 `permission`**：`permission` / `error` 会被
  // `resolveShapes` 强制画成圆角方（那是形状的一条特判），而这一页顶上就是
  // 「形状」六档 —— 样例牌里放一颗永远不跟随的方点，用户选「圆」时只看到下面
  // 那颗变了，第一反应是「形状这一档没生效」。`attention` 不被特判、颜色是黄，
  // 又和 `permission` 同属 `need` 分量（大点 + 600 字重），该演示的一样没少。
  //
  // **三块**：一组一块牌，两块看不出「多组时的分层」，也演示不了 `done` 那档
  // 的「完成值得看一眼，但不抢前排」（calm）。三个也是灯上最常见的规模
  // （`max_signs` 最小 4），预览不会因为行数超过上限而和真灯对不上。
  //
  // **必须是三个不同的组名**：真灯一组一块牌，同一个名字出现两次是这几块牌
  // 最刺眼的「假」—— 用户拿它和桌面那盏灯一比就说「样式对不上」。
  // **组 id 加 `preview-` 前缀**：`labelOf` 会去 `group_meta` 里查用户给这一组
  // 改的名字，而 `api` / `build` / `review` 都是真项目里常见的目录名 —— 撞上就
  // 会把用户给那一组起的名画进预览（而且只在特定用户那里出现，最难查）。
  // **顺序必须是真灯那个顺序**：`orderVisible` 把要你动手的（permission /
  // attention / error）排在前面，预览倒过来的话「连顺序都对不上」。
  // 时长也用真灯那个 `formatAge`（"12s" 而不是「12 秒」）：两处各写一份，中文界面
  // 就会出现「预览 12 秒、真灯 12s」，这正是「对不上」最容易长出来的地方。
  // 名字用 `m.demoGroup` —— 和演示页、折叠预览同一份文案；写死英文名的话
  // 中文界面的牌上会冒出三个英文词。
  const now = Date.now();
  const groups: GroupView[] = [
    previewGroup(
      "preview-review",
      {
        title: m.demoGroup.review,
        agent: "Claude",
        cwd: "/Users/you/Code/orders",
        state: "attention",
        message: null,
        ageMs: 12_000,
      },
      now,
    ),
    previewGroup(
      "preview-build",
      {
        title: m.demoGroup.build,
        agent: "Codex",
        cwd: "/Users/you/Code/billing",
        state: "working",
        message: m.previewMessage,
        ageMs: 4 * 60_000,
      },
      now,
    ),
    previewGroup(
      "preview-api",
      {
        title: m.demoGroup.api,
        agent: "Gemini",
        cwd: "/Users/you/Code/gateway",
        state: "done",
        message: null,
        ageMs: 40_000,
      },
      now,
    ),
  ];
  const labelPref = labelPrefOf(settings);

  // 预览里的四角**全部画出来**。真灯上「置顶 / 静音 / 沉默」要等条件成立才出现，
  // 而预览的任务恰恰是「让你看清自己配了什么」—— 跟着条件走的话，配完可能一个角
  // 都看不到，然后被当成没生效。条件全给 true，`staleProgress: 1` 让那枚取最实的
  // 一档（它的亮度是随进度变的）。
  // 穿透也是「条件成立才画」的一枚，预览里同样给真：否则用户给某个角挑了
  // 「点击穿透」，预览四角却全是空的，会被当成下拉没生效。
  // 两个函数都**不传 LightContext**：那就是「按常亮画」，六行触发条件一律不参与
  // 预览。判定仍走真灯那两个函数，不在这里另抄一份「什么该画」。
  const previewCorners = cornerLights(settings.sign_lights, {
    pinned: true,
    muted: true,
    staleProgress: 1,
    passThrough: true,
    // 和上面几枚同理：预览里得给真，否则给某格挑了「最近完成」却什么都不画，
    // 会被当成下拉没生效。它只是条件成立时的样子，不代表真灯上此刻有回执。
    finished: true,
  });
  // 上下两条边同理：预览只看画法（line / glow / fade），不看「什么时候亮」。
  const previewEdges = edgeLightKinds(settings.sign_lights);
  // 闪烁是**画法**的一部分（不是触发），所以预览跟着走：在这里打开它，预览里
  // 立刻就能看到那枚灯在闪，不用切回真灯去确认。节奏取这张牌自己的状态。
  const previewBlink = edgeBlinks(settings.sign_lights);

  return (
    <div className="lamp-preview">
      <div
        className="lamp-root"
        style={
          { "--size": `${settings.size}px`, ...lampVars(settings) } as React.CSSProperties
        }
        /* 效果五档和牌的轮廓也跟着走 —— 这一页调的就是它们，预览不跟等于
           让人对着一张不会变的样机调参数。这里只借 CSS 的柔光 / 高光 / 扫光，
           不挂 motion 弹簧：预览是静态示意，不该每帧动。 */
        data-effect={settings.effect}
        data-sign-outline={settings.sign_outline}
        /* 预览必须跟着质感五档一起变 —— 这一页调的就是它们，预览不跟等于
           让人对着一个不会变的样机调参数。 */
        data-sign-radius={settings.sign_radius}
        data-sign-border={settings.sign_border}
        data-sign-tint={settings.sign_tint}
        data-sign-text={settings.sign_text}
        data-sign-emphasis={settings.sign_emphasis}
        /* 字体也跟 —— 等宽档换的是整块牌的字形，预览不跟就看不出区别。 */
        data-sign-font={settings.sign_font}
        /* 边框光三把尺子同理：它们都是「这一页调到的一项」。 */
        data-sign-light-scale={settings.sign_light_scale}
        data-sign-light-alpha={settings.sign_light_alpha}
        data-sign-light-color={settings.sign_light_color}
      >
        {/* 预览必须跟着真灯那层共享外框走：两块示例牌现在是同一块板的两行，
            否则「改了真灯、预览还是两张独立卡片」比没有预览更误导。 */}
        <div className="sign-board" data-rows={groups.length}>
          {groups.map((group) => (
            <div
              key={group.name}
              className="sign"
            /* **视觉分量必须跟真灯同一套**（`toneOf`）。预览画三块牌，而真灯
               恰好是「多块牌才分层」，所以这里恒给 tone。不挂的后果是预览里两颗点
               一样大（need 该 0.72×、默认兜底 0.55×）、calm 行没有那层薄雾、组名
               也还停在 600 字重 —— 「质感 → 分量」那一档调了预览纹丝不动，用户
               只能理解成开关坏了。 */
            data-tone={toneOf(group.aggregate)}
            /* `data-state` 是边灯和角灯取色的唯一入口（`--state` 来自 state.css）。
               预览以前只在 `.dot` 上挂它，于是这两样在预览里会取到透明兜底 ——
               表现是「调了没反应」，而真灯上是好的。 */
            data-state={group.aggregate}
            /* 预览**不套用行为页的触发开关**：那六行管的是「什么时候亮」，而预览
               是一张静态样机，跟着触发走的话设成「只在要你处理时亮」就有一块牌
               什么都不画，会被当成开关没生效。预览始终按常亮画，什么时候亮去
               「行为」页看。上下两条边各挂各的画法。 */
            data-edge-top={previewEdges.top}
            data-edge-bottom={previewEdges.bottom}
            data-blink-top={previewBlink.top || undefined}
            data-blink-bottom={previewBlink.bottom || undefined}
            style={
              { "--light-blink": lightBlink(settings, group.aggregate) } as React.CSSProperties
            }
            data-has-message={settings.show.message && group.message ? "true" : "false"}
          >
            {/* 和真灯同一处判断：关掉圆点之后预览也必须是纯文字卡，
                否则「关掉了却还在」会被当成开关没生效。 */}
            {settings.show.dot && (
              <span
                className="dot"
                data-state={group.aggregate}
                data-shape={shapes[group.aggregate]}
              />
            )}
            <div className="sign-body">
              <div className="sign-line">
                {/* 组名走真灯那条 `labelOf`（自定义显示名 > 会话标题三档 > 默认名），
                    所以「会话标题」「各组的显示」这两项在预览里当场就能看见。 */}
                {settings.show.name && (
                  <span className="sign-name">{labelOf(group, settings.group_meta, labelPref)}</span>
                )}
                {settings.show.state && (
                  /* **短词，不是 `signalLabel`**：真灯上状态词取的是
                     `m.shortSignal`（「授权」「出错」两字），长词「需要授权」
                     会多吃 2 个字宽、把组名挤成「订单…」，于是预览看起来
                     比桌面那盏灯挤得多 —— 这正是「预览和真灯不一致」里最
                     容易被当成预览坏了的一半。 */
                  <span className="sign-state">{m.shortSignal[group.aggregate]}</span>
                )}
              </div>
              {settings.show.message && group.message && (
                <div className="sign-message">{group.message}</div>
              )}
            </div>
            {/* 时长用真灯同一个 `formatAge`（"12s"），不再写一份「12 秒」：两处
                各写一份的结果就是「预览 12 秒、真灯 12s」，而用户拿它一比只会
                得出「预览是假的」。 */}
            {settings.show.age && (
              <span className="sign-age">{formatAge(group.since_ms, now)}</span>
            )}
            {/* 行尾四格：和真灯同一套类名与位置（见 lamp.css 的 `.sign-corner`）。 */}
            {previewCorners.map((corner) => (
              <span
                key={corner.pos}
                className="sign-corner"
                data-pos={corner.pos}
                data-kind={corner.kind}
                data-blink={corner.blink || undefined}
              />
            ))}
            </div>
          ))}
        </div>
      </div>
    </div>
  );
}

/**
 * 外观页**唯一**的一块预览区，**跟着当前形态走**。
 *
 * 以前这里是两张并排的样机：一张「展开后」、一张「折叠后」。优点是调折叠档位
 * 时也能当场看见，缺点是顶着一块自己现在并不长这样的图 —— 灯实际收成一排点，
 * 预览里却还画着三块牌，用户第一眼要自己判断「哪一张才是我现在的样子」。
 * 现在只画当前那张：`settings.collapsed` 为真画折叠窄板，否则画展开牌。
 *
 * **换形态就在下面「形态」那一行**，点完这里立刻跟着换，不用再猜哪张图是对的。
 * 代价是调「折叠排列 / 折叠内容」时必须先切到「单灯」才看得见效果 —— 那两行
 * 的说明里写明了这一点，比留一张当前用不上的图更少误导（§3.35.5 当初担心
 * 「展开态下点折叠档位没反应」，现在由这两句说明回答）。
 *
 * 一块图、一行 11px 居中灰字图注，**不画底色、不加圆角、不给整块描边** ——
 * 设置页的层次靠细线与灰度（见 `settings.css` 文件头），而这块位置曾经因为
 * 一块灰「样品台」被连报三次（见 §3.35.8）。两图同屏时那条 1px 分隔线也随
 * 第二张图一起撤了。
 */
function LookPreview({ settings }: { settings: Settings }) {
  const m = useMessages();
  const collapsed = settings.collapsed;
  return (
    <div className="look-preview">
      <div className="preview-figure">
        <div className="preview-caption">
          {collapsed ? m.foldPreviewTitle : m.previewExpanded}
        </div>
        {collapsed ? <FoldPreview settings={settings} /> : <LampPreview settings={settings} />}
      </div>
    </div>
  );
}

/**
 * 一行设置：左边名字，右边控件。
 *
 * `hint` 是**这一行**的说明，紧跟在名字后面、与名字同一行 —— 堆在页尾的那些说明
 * 和它解释的那一行隔了十几行，读的时候根本连不上。`title` 是鼠标停上去的一句话，
 * 给「一行放不下、又不值得单占一行」的补充。
 *
 * **hint 曾经写在名字下面、独占一整行**（`flex: 1 0 100%`）：那让每一个带说明的
 * 设置项都变成两倍高，一页六七十项里有一半带说明，滚起来就是「堆砌」。窗口有
 * 1000px 宽，说明完全放得进同一行，省下的是整整一屏。
 */
function Row({
  label,
  hint,
  title,
  onReset,
  children,
}: {
  label: string;
  hint?: string;
  title?: string;
  /** 偏离默认时传进来（见 `resetFor`），行尾出现一个 ↺ */
  onReset?: () => void;
  children: React.ReactNode;
}) {
  const m = useMessages();
  const labelId = useId();
  return (
    <div className="row" title={title ?? (hint ? plainRich(hint) : undefined)}>
      <span className="row-label" id={labelId}>
        {label}
        {/* ↺ 紧跟在名字后面，而不是压在右边控件的后面：控件的位置于是不会因为
            「这一行改过没有」而左右跳。 */}
        {onReset && (
          <button
            type="button"
            className="row-reset"
            title={m.resetToDefault}
            aria-label={m.resetToDefault}
            onClick={onReset}
          >
            ↺
          </button>
        )}
      </span>
      {/* 顺序很重要：说明排在控件**之前**，才能留在标签那一行；排到后面就会被
          `justify-content: space-between` 推到最右边、跑到控件右边去。太长时由
          CSS 截断 —— 所以行的 `title` 兜底用 hint 本身：截掉的那半句在悬停里
          还读得到，不用为了「说明要放得下」把每一项都写成小作文。 */}
      {hint && (
        <p className="row-hint" title={plainRich(hint)}>
          <RichText text={hint} />
        </p>
      )}
      <RowLabel.Provider value={labelId}>{children}</RowLabel.Provider>
    </div>
  );
}

/**
 * 连续值的控件。
 *
 * 透明度和闪烁节奏都不适合分段按钮 —— 它们是有意义区间里的任意值，硬切成三档
 * 会让用户觉得「差一点但调不过去」。旁边带一个读数，否则拖完不知道调到了几。
 */
function Slider({
  value,
  min,
  max,
  step = 1,
  onChange,
  format,
}: {
  value: number;
  min: number;
  max: number;
  /** 步进。默认 1（透明度 / 节奏都是整数）；倍率用 0.1。 */
  step?: number;
  onChange: (value: number) => void;
  format: (value: number) => string;
}) {
  const labelId = useContext(RowLabel);
  return (
    <div className="slider">
      <input
        type="range"
        aria-labelledby={labelId}
        min={min}
        max={max}
        step={step}
        value={value}
        // 拖动时连续触发也就连续保存 —— 和取色器同理：调外观必须能实时看到效果
        onChange={(event) => onChange(Number(event.target.value))}
      />
      <span className="slider-value">{format(value)}</span>
    </div>
  );
}

/**
 * 体检里的一次取值失败不该让整份报告出不来 —— 那一条按「读不出来」算就好。
 * 用兜底值而不是 `Promise.all` 直接失败：六个来源里少一个，剩下的仍然有用。
 */
function safeInvoke<T>(call: Promise<T>, fallback: T): Promise<T> {
  return call.catch(() => fallback);
}

/** 把秒数写成人看的时长：45s / 12m / 2h14m。 */
function formatDuration(seconds: number): string {
  if (seconds < 60) return `${seconds}s`;
  const minutes = Math.round(seconds / 60);
  if (minutes < 60) return `${minutes}m`;
  const hours = Math.floor(minutes / 60);
  const rest = minutes % 60;
  return rest === 0 ? `${hours}h` : `${hours}h${rest}m`;
}

/**
 * 上报里的状态名（`working`）→ 界面上的说法（「执行中」）。
 *
 * 认不出来就**照原样显示**：上报方可以自己发明状态名？不 —— `Signal::parse` 只收
 * 那几个。但回执是「盘上读回来的历史」，而状态名随版本增删过，所以旧文件里可能有
 * 一个现在不认得的名字。显示原文（它至少是真的）比显示空白好。
 */
function signalText(m: Messages, state: string): string {
  const names = m.signal as unknown as Record<string, string>;
  return names[state] ?? state;
}

/**
 * 「试一下」的结果 → 一句话。
 *
 * 三种情况分开说，因为**它们的含义不同**：命令跑通了（好）、命令跑起来但失败了
 * （可操作 —— 输出里就是原因）、插件式只能内部注入（如实说明它证不了什么）。
 * 混成一句「已完成」的话，用户就分不出「接对了」和「我们只是自己亮了一下」。
 */
function probeLine(m: Messages, outcome: ProbeOutcome): string {
  if (outcome.kind === "plugin") {
    return m.agentTryPlugin(outcome.states.join(" → "));
  }
  const command = outcome.command ?? "";
  if (outcome.kind === "http") {
    return outcome.ran
      ? m.agentTryHttpOk(command)
      : m.agentTryHttpFailed(command, outcome.output.trim());
  }
  if (outcome.ran && outcome.code === 0) return m.agentTryRanOk(command);
  const code = outcome.code === null ? "" : String(outcome.code);
  return m.agentTryRanFailed(command, code, outcome.output.trim());
}

/**
 * 面板是不是真的在屏幕上。
 *
 * 设置窗的 webview 一直活着，隐藏着也照样收事件、照样重绘 —— 而这个窗口里有几个
 * 每秒级的钟（「多久以前」）。隐藏时把它们停掉，是这块面板唯一需要的省电措施。
 */
function useVisible(): boolean {
  const [visible, setVisible] = useState(() => !document.hidden);

  useEffect(() => {
    const sync = () => setVisible(!document.hidden);
    document.addEventListener("visibilitychange", sync);
    window.addEventListener("focus", sync);
    return () => {
      document.removeEventListener("visibilitychange", sync);
      window.removeEventListener("focus", sync);
    };
  }, []);

  return visible;
}

/**
 * 一条出站结果的一行字：`✓ 200 · 2m前` / `✗ connection refused · 5m前`。
 *
 * 成功时 `detail` 是状态码（命令成功则是空的），失败时是原因 —— 两种都摆出来，
 * 用户要的就是「对方回了几 / 为什么没成」。命令成功没有状态码，那一段就省掉，
 * 不留一个空的分隔点。
 */
function attemptLine(m: Messages, attempt: Attempt, now: number): string {
  const mark = attempt.ok ? "✓" : "✗";
  const detail = attempt.detail.trim();
  const age = m.firedAgo(formatAge(attempt.at_ms, now));
  return detail ? `${mark} ${detail} · ${age}` : `${mark} ${age}`;
}

/** 与 Rust 侧 state::MessageEntry 对应。 */
interface MessageEntry {
  /** epoch 毫秒 */
  at_ms: number;
  session: string;
  group: string;
  state: SignalState;
  message: string;
}

/** 消息流最多渲染这么多行。后端留 200 条，但 420px 的面板里列 200 行没法用，
    而最旧的那些本来也最不重要。 */
const FEED_LIMIT = 50;

/** 兜底刷新间隔。快照一变也会重取，这里只是防止长时间没人上报时列表不动。 */
const FEED_REFRESH_MS = 15_000;

/**
 * 最近上报过的消息，从新到旧。
 *
 * 与 useStats / useTimeline 同构：挂载时取一次 + 定时兜底。这里**另外**跟着
 * `aggregate` 重取 —— 状态一变往往意味着刚有人上报，于是新消息立刻出现，不必
 * 等下一个兜底周期。间隔取 15 秒：比状态慢，但足够让「没改聚合的那一路上报」
 * 也浮上来。
 */
function useMessageFeed(aggregate: SignalState): MessageEntry[] {
  const [entries, setEntries] = useState<MessageEntry[]>([]);

  useEffect(() => {
    if (!inTauri) return;

    const load = () => {
      invoke<MessageEntry[]>("get_messages")
        // 后端给的是从旧到新，这里倒过来 —— 最新的排在最上面
        .then((rows) => setEntries(rows.slice().reverse()))
        .catch((err) => console.error("get_messages 失败", err));
    };

    load();
    const timer = window.setInterval(load, FEED_REFRESH_MS);
    return () => window.clearInterval(timer);
  }, [aggregate]);

  return entries;
}

/**
 * 近 30 分钟的状态条带。
 *
 * 每一段的**宽度就是它的时长** —— 一眼看出这半小时都在干什么，以及哪一段是不是
 * 卡了很久。今日统计回答「一共多久」，这条回答「什么时候」，两个问题不一样。
 */
function TimelineStrip({
  segments,
  m,
  lang,
}: {
  segments: TimelineSegment[];
  m: Messages;
  lang: Lang;
}) {
  if (segments.length === 0) return null;

  return (
    <div className="timeline">
      <div className="timeline-bar">
        {segments.map((segment, index) => (
          <span
            key={index}
            className="timeline-seg"
            data-state={segment.state}
            // 时长决定宽度。极短的一段也留 1px —— 否则它会在视觉上消失，而
            // 「只闪了一下」恰恰可能是要看的东西
            style={{ flexGrow: Math.max(segment.ms, 1) }}
            title={`${signalLabel(lang, segment.state)} · ${formatDuration(
              Math.round(segment.ms / 1000),
            )}`}
          />
        ))}
      </div>
      <div className="timeline-axis">
        <span>{m.timelineStart}</span>
        <span>{m.timelineNow}</span>
      </div>
    </div>
  );
}

/**
 * 最近几天的每日合计：**一天一行** —— 日期 + 一条按状态分段的横条 + 当天合计。
 *
 * 和上面那条 30 分钟条带是同一个想法（**宽度就是时长**），只是粒度从分钟变成天。
 * 刻意只给 7 天、不做趋势线也不做同比：这是「我这几天都在忙什么」的一屏。往
 * 分析工具那个方向走，尽头是另一个应用 —— 而这个应用是一盏灯。
 */
function HistoryList({ days, m }: { days: DayRow[]; m: Messages }) {
  if (days.length === 0) return null;

  // **所有天按同一个尺度画**（最大的那天占满整条），而不是各画各的。
  // 各归一化的话，只用了 10 分钟的那天会和用了 8 小时的那天一样满 —— 而
  // 「哪几天真的忙」正是看这一屏要说的事。补一段透明尾巴就把尺度统一了。
  const maxTotal = Math.max(...days.map((day) => day.total_seconds), 0);

  return (
    <div className="history">
      {days.map((day, index) => (
        <div className="history-day" key={day.day}>
          {/* 「今天」只认下标：Rust 保证今天在最前（它在 totals 里，不在 history 里），
              而两边的「今天」都来自同一个本地时钟 —— 再比一次日期字符串反而多出
              一处可以对不上的地方。 */}
          <span className="history-date">
            {index === 0 ? m.historyToday : shortDay(day.day)}
          </span>
          <span className="history-bar">
            {day.rows.map((row) => (
              <span
                key={row.state}
                className="history-seg"
                data-state={row.state}
                // 时长决定宽度。极短的一段也留 1px，否则它会在视觉上消失
                style={{ flexGrow: Math.max(row.seconds, 1) }}
                title={`${row.label} · ${formatDuration(row.seconds)}`}
              />
            ))}
            {/* 补齐到「最忙的那天」：透明，只是把这一天的条压到它该有的比例 */}
            <span
              className="history-rest"
              style={{ flexGrow: Math.max(maxTotal - day.total_seconds, 0) }}
            />
          </span>
          <span className="history-total">{formatDuration(day.total_seconds)}</span>
        </div>
      ))}
    </div>
  );
}

/**
 * 审批记录（`docs/plan-approval.md` A1）。
 *
 * 一行一条：时间 / 结果 / 工具 / 目标 / 从哪儿点的。**不显示详情全文** ——
 * 盘上留的就是截断过的那份，而且这一页是「扫一眼」用的，不是审案卷。
 */
function ApprovalLogList({
  records,
  m,
}: {
  records: ApprovalRecord[];
  m: Messages;
}) {
  return (
    <div className="approval-log">
      {records.map((record, index) => (
        <div
          className="approval-log-row"
          key={`${record.ts_ms}-${index}`}
          data-decision={record.decision}
        >
          <span className="approval-log-time">{formatWhen(record.ts_ms)}</span>
          <span className="approval-log-decision">
            {m.approvalLogDecision(record.decision)}
          </span>
          <span className="approval-log-tool">{record.tool}</span>
          <span className="approval-log-target" title={record.detail}>
            {record.target || record.detail || "—"}
          </span>
          <span className="approval-log-source">{m.approvalLogSource(record.source)}</span>
        </div>
      ))}
    </div>
  );
}

/** `MM-DD HH:MM`。历史里跨天是常事，所以日期不能省。 */
function formatWhen(tsMs: number): string {
  return new Date(tsMs).toLocaleString(undefined, {
    month: "2-digit",
    day: "2-digit",
    hour: "2-digit",
    minute: "2-digit",
  });
}

/** `2026-10-12` → `10-12`。年份在「最近几天」这种列表里是纯噪音。 */
function shortDay(day: string): string {
  return day.length === 10 ? day.slice(5) : day;
}

/**
 * 系统体检（设置 → 系统）。
 *
 * 只渲染，不取数：判据在 `lib/health.ts`（纯函数 + 单测），取数在
 * `SettingsPanel.runHealth`。**没跑过就只有一句说明和一个按钮** —— 不摆一排
 * 灰色的「未知」，那看起来像坏了而不是「还没查」。
 */
function HealthCard({
  m,
  checks,
  running,
  onRun,
  onCopy,
  copied,
}: {
  m: Messages;
  checks: HealthCheck[] | null;
  running: boolean;
  onRun: () => void;
  onCopy: () => void;
  copied: boolean;
}) {
  const verdict = checks ? healthVerdict(checks) : null;
  const counts = checks ? healthCounts(checks) : null;
  return (
    <div className="section dense">
      <div className="row">
        <span>{m.healthTitle}</span>
        <div className="row-start">
          {checks && (
            <button type="button" className="btn btn-tiny" onClick={onCopy}>
              {copied ? m.copied : m.copy}
            </button>
          )}
          <button
            type="button"
            className="btn btn-tiny"
            disabled={running}
            onClick={onRun}
          >
            {checks ? m.healthRerun : m.healthRun}
          </button>
        </div>
      </div>
      <p className="hint">{m.healthHint}</p>
      {checks && counts && verdict && (
        <>
          <div className="health-verdict" data-level={verdict}>
            <span className="health-dot" data-level={verdict} />
            <span>{m.healthVerdict(verdict)}</span>
            <span className="muted-text">
              · {m.healthSummary(counts.fail, counts.warn)}
            </span>
          </div>
          <ul className="health-checks">
            {checks.map((check) => (
              <li className="health-check" key={check.id} data-level={check.level}>
                <span className="health-dot" data-level={check.level} />
                <span className="health-line">{m.healthLine(check)}</span>
                <span className="health-level mono">{m.healthLevel(check.level)}</span>
              </li>
            ))}
          </ul>
        </>
      )}
    </div>
  );
}

/**
 * 今日复盘（设置 → 历史）。
 *
 * 事实由 `lib/digest.ts` 从三份现成数据里算出来；界面和「复制复盘」共用
 * `m.digestFact`，所以贴到别处的那几句话和卡片上一字不差。
 */
function DigestCard({
  m,
  facts,
  onCopy,
  copied,
}: {
  m: Messages;
  facts: DigestFact[];
  onCopy: () => void;
  copied: boolean;
}) {
  return (
    <div className="section dense">
      <div className="row">
        <span>{m.digestTitle}</span>
        <button type="button" className="btn btn-tiny" onClick={onCopy}>
          {copied ? m.copied : m.copy}
        </button>
      </div>
      <p className="hint">{m.digestHint}</p>
      <ul className="digest-list">
        {facts.map((fact, index) => (
          <li className="digest-fact" key={`${fact.kind}-${index}`}>
            {m.digestFact(fact)}
          </li>
        ))}
      </ul>
    </div>
  );
}

/**
 * 本周洞察（设置 → 历史，紧接今日复盘）。
 *
 * 和 DigestCard 用同一套 `.digest-list` / `.digest-fact`：两张卡问的是同一个
 * 「过去发生了什么」，只是数据源不同，没必要另起一套视觉语言。读盘失败时
 * **不画成「没有记录」** —— 那两种状态对用户完全不是一回事。
 */
function InsightCard({
  m,
  facts,
  failed,
  truncated,
  onCopy,
  onRefresh,
  copied,
}: {
  m: Messages;
  facts: InsightFact[];
  failed: boolean;
  truncated: boolean;
  onCopy: () => void;
  onRefresh: () => void;
  copied: boolean;
}) {
  if (failed) {
    return (
      <div className="section dense">
        <div className="row">
          <span>{m.insightTitle}</span>
          <button type="button" className="btn btn-tiny" onClick={onRefresh}>
            {m.diagRefresh}
          </button>
        </div>
        <p className="empty">{m.insightError}</p>
      </div>
    );
  }
  return (
    <div className="section dense">
      <div className="row">
        <span>{m.insightTitle}</span>
        <button type="button" className="btn btn-tiny" onClick={onCopy}>
          {copied ? m.copied : m.copy}
        </button>
      </div>
      <p className="hint">{m.insightHint}</p>
      {/* 撞到上限时数字只覆盖最近一段，别让它看起来像全量结论。 */}
      {truncated && <p className="hint">{m.insightTruncated}</p>}
      <ul className="digest-list">
        {facts.map((fact, index) => (
          <li className="digest-fact" key={`${fact.kind}-${index}`}>
            {m.insightFact(fact)}
          </li>
        ))}
      </ul>
    </div>
  );
}

/**
 * 逐个状态的外观覆盖：颜色 / 形状 / 节奏，各自可以只覆盖其中几样。
 *
 * 单独提出来而不是内联在「外观」那个 case 里：它自成一块（一组预设 + 一张表 +
 * 两个改表的 helper），塞进去会把那一段撑得没法读。
 *
 * **三样都没设就把整条记录删掉。** 留一条全 null 的空记录会让「当前是哪套预设」
 * 判断不出来（预设比的是整份表），而它本身没有任何作用。
 */
/**
 * 停留时长的可选档位（毫秒）。**没有「永不过期」** —— 理由在 Rust 那边写着
 * （`config::MIN_STATE_TTL_MS`）：一盏不会自己熄灭的灯就是一条永远不撤的告警。
 *
 * 和节奏那一列同一套做法：窄列里放一个数字输入框，既难调（要自己算毫秒）又容易
 * 输错（0 到底是「不过期」还是「立刻」）。档位全部落在后端允许的区间内。
 */
const TTL_CHOICES_MS = [
  30_000,
  60_000,
  120_000,
  180_000,
  300_000,
  600_000,
  1_800_000,
  3_600_000,
  14_400_000,
  86_400_000,
];

/**
 * 开放「停留时长」的状态。
 *
 * `off` / `offline` 永远不会成为会话状态（前者在 `apply` 里等价于清除会话，后者是
 * 汇总产物），拿了也没用；`stale` 是**静默超时之后**的派生状态，它自己那一段宽限期
 * 是固定的，而且细环画的就是那一段的剩余比例 —— 让它可调就得连那个环的算法一起改。
 */
const TTL_STATES: readonly SignalState[] = [
  "idle",
  "done",
  "thinking",
  "working",
  "attention",
  "permission",
  "error",
];

/**
 * 「静默超时」小节里只放这三项。
 *
 * 它们是用户最先抱怨的三件事：完成后很快消失（`done`）、长任务被误判成沉默
 * （`working` / `thinking`）。完整表仍在「外观 → 逐个状态覆盖」—— 这里放多了
 * 会把「行为」页变成第二张十行表，反而更难找。
 */
const TTL_SHORTCUT_STATES = ["done", "working", "thinking"] as const;

/**
 * 把「某个状态的一条覆盖」合并进 `settings.styles`，返回给 `patch` 的补丁。
 *
 * 抽出来是因为它现在有**两个入口**：完整的十行表（「外观 → 逐个状态覆盖」）和
 * 这个三行的快捷小节（「行为 → 静默超时」）。两处必须用同一套「空条目即删除」
 * 的判据，否则摘要会和表对不上（见 `stateOverridden` 的说明）。
 */
function stylePatch(
  settings: Settings,
  state: string,
  next: Partial<StateStyle>,
): Partial<Settings> {
  const merged = { ...(settings.styles[state] ?? {}), ...next };
  const styles = { ...settings.styles };
  const empty =
    merged.color == null &&
    merged.shape == null &&
    merged.blink_ms == null &&
    merged.ttl_ms == null;
  if (empty) delete styles[state];
  else styles[state] = merged;
  return { styles };
}

function PerStateStyles({
  settings,
  patch,
  m,
  lang,
  shapes,
  blinkChoices,
  ttlDefaults,
}: {
  settings: Settings;
  patch: (next: Partial<Settings>) => void;
  m: Messages;
  lang: Lang;
  shapes: { label: string; value: Shape }[];
  blinkChoices: { label: string; value: string }[];
  /** 状态 → 内置停留时长（毫秒）。空表也能跑，只是「跟随」后面不带那个数。 */
  ttlDefaults: Record<string, number>;
}) {
  const resolved = resolveColors(settings);

  // 判据在 `stylePatch` 里，和「行为 → 静默超时」那个快捷小节共用一份 ——
  // 否则会出现「摘要说 3 个状态设过、表里却只有 2 行是彩色的」这种对不上
  // 的现象（见 `lampStyle.ts` 的说明）。
  const setStyle = (state: string, next: Partial<StateStyle>) => {
    patch(stylePatch(settings, state, next));
  };

  const resetStyle = (state: string) => {
    const styles = { ...settings.styles };
    delete styles[state];
    patch({ styles });
  };

  return (
    <>
      <Row label={m.presets}>
        {/* seg 而不是 chip：这是一组里选一个，和下面的形状 / 节奏两列同一件事。
            预设只覆盖**形状和节奏**，颜色与静默超时合并时保留（见
            `applyStylePreset`）—— 整份替换会把用户调好的那两样静默删掉。 */}
        <div className="seg">
          {stylePresets(m).map((preset) => (
            <button
              key={preset.id}
              type="button"
              title={preset.hint}
              data-active={isActiveStylePreset(preset, settings)}
              onClick={() =>
                patch({ styles: applyStylePreset(settings.styles, preset.styles) })
              }
            >
              {preset.label}
            </button>
          ))}
        </div>
      </Row>

      <div className="style-head">
        <span className="style-swatch" />
        <span className="style-name">{m.state}</span>
        <span className="style-col">{m.shape}</span>
        <span className="style-col">{m.rhythm}</span>
        <span className="style-col style-col-tight">{m.stayDuration}</span>
        <span className="style-reset" />
      </div>

      <div className="styles">
        {SIGNALS.map((state) => {
          const style = settings.styles[state] ?? {};
          // 「这一行被改过吗」用共享判据（`stateOverridden`）—— 收起时那行摘要用的
          // 是同一个，两边不一致就会出现摘要和表格对不上的现象。
          const overridden = stateOverridden(style);
          const blink = style.blink_ms == null ? "" : String(style.blink_ms);
          // 手改配置文件可能写出选项里没有的毫秒数，临时补一个选项，
          // 否则 select 会显示成空白 —— 看起来像「没设」，其实设了
          const extraBlink =
            blink !== "" && !blinkChoices.some((o) => o.value === blink) ? blink : null;
          const ttl = style.ttl_ms == null ? "" : String(style.ttl_ms);
          const extraTtl =
            ttl !== "" && !TTL_CHOICES_MS.includes(Number(ttl)) ? ttl : null;
          // 「跟随」后面跟一句内置默认（`跟随 5m`）：这一列问的就是「到底多久」，
          // 只写「跟随」两个字等于没答。数由后端给（`state_ttl_defaults`），拿不到
          // 就退回纯「跟随」。
          const builtinTtl = ttlDefaults[state];
          const ttlLabel =
            builtinTtl == null ? m.follow : `${m.follow} ${formatDuration(builtinTtl / 1000)}`;

          return (
            <div className="style-row" key={state} data-state={state}>
              {/* 原生取色器。onChange 在拖动时连续触发，也就连续保存 ——
                  这是刻意的：改颜色必须能实时看到效果。 */}
              <input
                type="color"
                className="style-swatch"
                title={m.lightColor}
                value={resolved[state]}
                onChange={(event) => setStyle(state, { color: event.target.value })}
              />
              <span className="style-name">{signalLabel(lang, state)}</span>
              <select
                className="select style-col"
                title={m.lightShape}
                value={style.shape ?? ""}
                onChange={(event) =>
                  setStyle(state, {
                    shape: (event.target.value || null) as Shape | null,
                  })
                }
              >
                <option value="">{m.follow}</option>
                {shapes.map((shape) => (
                  <option key={shape.value} value={shape.value}>
                    {shape.label}
                  </option>
                ))}
              </select>
              <select
                className="select style-col"
                title={m.blinkInterval}
                value={blink}
                onChange={(event) =>
                  setStyle(state, {
                    blink_ms:
                      event.target.value === "" ? null : Number(event.target.value),
                  })
                }
              >
                {blinkChoices.map((option) => (
                  <option key={option.value} value={option.value}>
                    {option.label}
                  </option>
                ))}
                {extraBlink && <option value={extraBlink}>{extraBlink}ms</option>}
              </select>
              {/* 停留时长：只对**会被上报的状态**开放，其余三行这一格留白
                  （理由见 `TTL_STATES`）。留白而不是禁用，是因为禁用看起来像
                  「现在不能改」，而事实是「这一档对它没有意义」。 */}
              {TTL_STATES.includes(state) ? (
                <select
                  className="select style-col style-col-tight"
                  title={m.stayDurationHint}
                  value={ttl}
                  onChange={(event) =>
                    setStyle(state, {
                      ttl_ms:
                        event.target.value === "" ? null : Number(event.target.value),
                    })
                  }
                >
                  <option value="">{ttlLabel}</option>
                  {TTL_CHOICES_MS.map((ms) => (
                    <option key={ms} value={String(ms)}>
                      {formatDuration(ms / 1000)}
                    </option>
                  ))}
                  {extraTtl && (
                    <option value={extraTtl}>{formatDuration(Number(extraTtl) / 1000)}</option>
                  )}
                </select>
              ) : (
                <span className="style-col style-col-tight" />
              )}
              <button
                type="button"
                className="btn btn-tiny style-reset"
                title={m.resetToGlobal}
                disabled={!overridden}
                onClick={() => resetStyle(state)}
              >
                ↺
              </button>
            </div>
          );
        })}
      </div>

      <p className="hint">{m.styleHint}</p>
    </>
  );
}

/**
 * 系统通知权限的状态，以及「要一次」的入口。
 *
 * 这一行的理由很具体：**没有权限时通知是静默丢弃的** —— 不弹、不响，也没有任何
 * 地方会报错（从 Dock 启动的话连 stderr 都没地方看）。用户看到的是「通知功能
 * 坏了」，但代码里其实什么都对，只是系统没放行。把状态摆出来，「到底通没通」
 * 才是个能回答的问题。
 *
 * `enabled` 是通知开关：打开开关时 Rust 那边会去申请一次权限，所以这里跟着重取
 * 一次，好让刚点完开关就能看到结果。
 */
function NotifyPermission({ m, enabled }: { m: Messages; enabled: boolean }) {
  const [state, setState] = useState("unknown");
  /** Windows 通知身份的注册结果：`ok` / `n/a` / 具体错误（见 win_toast.rs）。 */
  const [backend, setBackend] = useState("n/a");
  const [tested, setTested] = useState<string | null>(null);
  const [testing, setTesting] = useState(false);
  const [retrying, setRetrying] = useState(false);

  useEffect(() => {
    if (!inTauri) return;
    invoke<string>("get_notify_permission")
      .then(setState)
      .catch(() => setState("unknown"));
    invoke<string>("get_notify_backend")
      .then(setBackend)
      .catch(() => setBackend("n/a"));
  }, [enabled]);

  const labels: Record<string, string> = {
    granted: m.permGranted,
    denied: m.permDenied,
    prompt: m.permPrompt,
    unknown: m.permUnknown,
    // Windows 上「已允许」是插件恒定的返回值，证明不了 Toast 发得出去；
    // AUMID 没注册好时 Rust 会把它换成 unavailable（issue #25）。
    unavailable: m.permUnavailable,
  };

  /** 走的是真实告警同一个出口（带提示音），不改任何状态。
   *  Rust 会把发完之后的权限状态回过来 —— 没权限时通知是静默失败的，
   *  光看「点了没反应」分不清是权限、专注模式还是代码坏了。 */
  const sendTest = () => {
    if (!inTauri) return;
    setTesting(true);
    invoke<string>("test_notification", {
      title: m.notifyTestTitle,
      body: m.notifyTestBody,
    })
      .then((perm) => {
        setTested(perm);
        setState(perm);
      })
      .catch(() => setTested("unknown"))
      .finally(() => setTesting(false));
  };

  /** 注册失败可当场重试，不必重启应用；返回的具体错误原样显示，方便贴进 issue。 */
  const retryRegistration = () => {
    if (!inTauri) return;
    setRetrying(true);
    invoke<string>("ensure_notify_backend")
      .then((result) => {
        setBackend(result);
        setState(result === "ok" || result === "n/a" ? "granted" : "unavailable");
      })
      .catch((err) => {
        setBackend(String(err));
        setState("unavailable");
      })
      .finally(() => setRetrying(false));
  };

  return (
    <div className="section dense">
      <div className="row">
        <span>{m.notifyPermission}</span>
        <span className="badge" data-on={state === "granted"}>
          {labels[state] ?? m.permUnknown}
        </span>
        {state === "prompt" && (
          <button
            type="button"
            className="btn btn-tiny"
            onClick={() =>
              invoke<string>("request_notify_permission")
                .then(setState)
                .catch((err) => console.error("request_notify_permission 失败", err))
            }
          >
            {m.permRequest}
          </button>
        )}
        {state === "unavailable" && (
          <button
            type="button"
            className="btn btn-tiny"
            disabled={retrying}
            onClick={retryRegistration}
          >
            {m.permRetry}
          </button>
        )}
        <button
          type="button"
          className="btn btn-tiny"
          disabled={testing}
          onClick={sendTest}
        >
          {m.notifyTest}
        </button>
      </div>
      {state !== "granted" && (
        <p className="hint">
          {state === "unavailable" ? m.permUnavailableHint : m.permHint}
        </p>
      )}
      {state === "unavailable" && backend !== "n/a" && (
        <p className="hint">{m.permBackendError(backend)}</p>
      )}
      {tested && (
        <p className="hint">
          {m.notifyTestResult(labels[tested] ?? m.permUnknown)}
        </p>
      )}
    </div>
  );
}

/**
 * 请求头输入框的两个按键。
 *
 * **Esc 不失焦**，只把草稿丢掉：失焦会触发 blur → 提交，那就成了「按 Esc 反而把它
 * 存了进去」。丢完草稿后输入框还在焦点上，但显示的是存着的那个值 —— 接着打字就是
 * 一次新的修改。
 *
 * Enter 也不自己提交，只失焦 —— 提交只走 blur 那一条路，免得同一个草稿被提交两次
 * （第一次改完了，第二次还拿着旧的那份去重算）。
 */
function headerKeys(cancel: () => void) {
  return (event: ReactKeyboardEvent<HTMLInputElement>) => {
    if (event.key === "Enter") event.currentTarget.blur();
    if (event.key === "Escape") cancel();
  };
}

/** 与 Rust 侧 lib.rs 的 ProbeOutcome 对应。 */
interface ProbeOutcome {
  /**
   * `command` = 真跑了一遍接入命令；`plugin` = 内部注入；
   * `http` = 真发了一次 HTTP 到本机那个 hook 端点
   */
  kind: "command" | "plugin" | "http";
  ran: boolean;
  code: number | null;
  output: string;
  command: string | null;
  states: string[];
}

/** 与 Rust 侧 collect.rs 的 CollectorView 对应。Rust 只回 supported 的那些。 */
interface CollectorRow {
  id: string;
  /** 它会把状态报到哪个组（跟着界面语言） */
  group: string;
  enabled: boolean;
  interval_secs: number;
}

/** 采集器在开关那一行上的名字。id 是 Rust 那边的稳定标识（见 collect.rs 的 id()）。 */
function collectorLabel(id: string, m: Messages): string {
  switch (id) {
    case "meeting":
      return m.collectMeeting;
    case "backup":
      return m.collectBackup;
    default:
      return m.collectUnknown(id);
  }
}

/** 那一行的说明（秒数是 Rust 给的间隔）。认不出的 id 不硬安一个说法。 */
function collectorHint(id: string, m: Messages, secs: number): string {
  switch (id) {
    case "meeting":
      return m.collectMeetingHint(secs);
    case "backup":
      return m.collectBackupHint(secs);
    default:
      return "";
  }
}

export function SettingsPanel({ snapshot }: Props) {
  const settings = useSettings();
  const toggles = useToggles();
  const shortcuts = useShortcuts();
  const stats = useStats();
  const timeline = useTimeline(snapshot.aggregate);
  const { days: historyDays, refresh: refreshHistory } = useHistory();
  const feed = useMessageFeed(snapshot.aggregate);
  // 「发送测试」点完就加一，逼 `useOutboundLog` 立刻重取一次。没有它的话结果最多
  // 要等 15 秒（定时兜底）才出现 ——「点了没反应」正是这一轮要消灭的那种体验。
  const [outboundNonce, setOutboundNonce] = useState(0);
  const outboundLog = useOutboundLog(snapshot.aggregate, outboundNonce);
  const { agents, refresh: refreshAgents } = useAgents();
  // 自定义预设那本账：文件在哪、读不读得懂。和上面那份清单分开取（理由见
  // `useAgents.ts` 的 `CustomAgentsInfo`）。
  const { info: custom, refresh: refreshCustom } = useCustomAgents();
  // 「它到底有没有在报」——接入页以前回答不了的那个问题。和时间有关，所以跟着
  // 上面那个会走的钟（`useNow`）一起算。
  const { receipts, refresh: refreshReceipts } = useReceipts();
  const { lines: logLines, refresh: refreshLog } = useHookLog();
  const m = useMessages();
  const lang = useLang();
  const sizes = sizeOptions(m);
  const shapes = shapeOptions(m);
  const palettes = paletteOptions(m);
  const fields = fieldOptions(m);
  const radiusChoices = radiusOptions(m);
  const borderChoices = borderOptions(m);
  const tintChoices = tintOptions(m);
  const textSizeChoices = textSizeOptions(m);
  const emphasisChoices = emphasisOptions(m);
  const fontChoices = fontOptions(m);
  const gapChoices = gapOptions(m);
  const edgeChoices = edgeOptions(m);
  const cornerChoices = cornerOptions(m);
  const outlineChoices = outlineOptions(m);
  const effectChoices = effectOptions(m);
  const skinChoices = skins(m);
  const triggerChoices = triggerOptions(m);
  const labelChoices = labelOptions(m);
  // 三档带参数的触发条件共用一个状态选择器 / 一组时段输入：**六个槽里只要有一个
  // 用到就显示**。六份输入框会把这一页撑成一张表，而「六个槽都选了指定状态却
  // 只有一个状态框」反而更好解释 —— 它们判的是同一份本机事实。
  const triggerUsesState = SLOT_IDS.some(
    (id) => settings.sign_lights[id].trigger === "state",
  );
  const triggerUsesSchedule = SLOT_IDS.some(
    (id) => settings.sign_lights[id].trigger === "schedule",
  );
  const scaleChoices = scaleOptions(m);
  const alphaChoices = alphaOptions(m);
  const lightColorChoices = lightColorOptions(m);
  const blinkChoices = blinkOptions(m);
  const alertChoices = alertDelayOptions(m);
  const ttlDefaults = useStateTtls();
  const update = useUpdate();
  const groups = tabGroups(m);
  // Call Me 的拉取状态：页面上用一份，左栏页签的红点也用同一份 —— 两处各调一次
  // hook 会挂两个监听器、拉两次 IPC，而它们看的必须是同一个数字。
  const { state: callmeState, refresh: refreshCallMe } = useCallMe();
  const callmeUnread = unreadCount(
    callmeState?.messages ?? [],
    callmeState?.read ?? {},
  );
  // 聊天室同理：房间列表和左栏「聊天室」页签的红点看同一份状态。灯上只数
  // @human 未读，页签也守同一个判据（见 `mentionUnread` 的说明）。
  const { state: roomsState, refresh: refreshRooms } = useRooms();
  const roomsUnread = mentionUnread(
    roomsState?.messages ?? [],
    roomsState?.read ?? {},
  );
  const pageRef = useRef<HTMLDivElement>(null);
  const [query, setQuery] = useState("");

  // 记住上次翻到哪一页。页签里找东西，重开设置又被送回「状态」最烦人。
  // 存页签 id 而不是下标 —— 以后插一页也不会把人送错地方；认不出来就退回默认。
  // 「打开设置并翻到某页」的纸条（收件箱空态的「接入」、灯上引导的「看演示」）
  // 优先级高于「上次那页」：那是用户刚刚明确要去的方向。
  const [tab, setTab] = useState<Tab>(() => {
    try {
      const requested = readSettingsTab();
      if (requested && tabIds(m).includes(requested as Tab)) return requested as Tab;
      const saved = localStorage.getItem("signalhub.settings.tab");
      return tabIds(m).includes(saved as Tab) ? (saved as Tab) : "status";
    } catch {
      // 隐私模式 / 禁用本地存储：退回默认页，不影响其它功能
      return "status";
    }
  });
  // 复杂页面的局部子页（接入 / Call Me / 系统）。挂在壳上而不是各页里，是因为
  // 「留言」页的空态按钮要能跳进 Call Me 的指定子页；也顺带做到「应用运行期间
  // 记住、重开回主子页」—— 不写 localStorage，重启自然回默认。
  const [connectSub, setConnectSub] = useState<"agents" | "sources" | "network">("agents");
  const [callmeSub, setCallmeSub] = useState<"links" | "server">("links");
  const [systemSub, setSystemSub] = useState<
    "general" | "update" | "data" | "developer"
  >("general");
  /** 开发者面板的 TTL 档位、清空回执。都不是偏好，不落盘。 */
  const [devTtl, setDevTtl] = useState<DevTtl>("short");
  const [devNotice, setDevNotice] = useState("");
  /**
   * 外观页的三个子页。
   *
   * 「基础」= 牌子多大、什么形态、什么配色（含整套皮肤）；「质感」= 牌怎么画
   * （圆角 / 描边 / 底色 / 字号 / 分层）；「边框光」= 边和角上那六个灯位，外加
   * 粗细 / 明暗 / 取色三把尺。
   *
   * 拆开是因为这一页原本已经十五行控件 + 一张十行的逐状态表，一屏完全装不下，
   * 而「预设」和「预览」才是入口。**三个平级子页 + 一条醒目的切换条**，不是
   * 两个子页 + 一段夹在中间的常驻控件：0.6.6 之前边框光常驻、基础 / 质感只是
   * 一个夹在它下面的小标签，用户根本注意不到后半页还有东西（原话：「明明是
   * 大的功能切换，但这里就是普通的按钮，很容易忽略掉」）。
   */
  const [lookSub, setLookSub] = useState<"basic" | "texture" | "lights">("basic");
  // 纸条要在**每次窗口显形时**重读。设置窗启动就以 `visible: false` 建好、之后
  // 只是 `show()`（见 `lib.rs` 的 `reveal_settings`），组件不会重新挂载 —— 只在
  // 初始化时读一次的话，用户点「接入」时写下的纸条永远不会被看到。
  // `focus` 是同一个判据：`reveal_settings` 会 `show()` + `set_focus()`。
  useEffect(() => {
    const ids = tabIds(m);
    const apply = () => {
      const requested = readSettingsTab();
      if (!requested) return;
      const requestedSub = readSettingsSub();
      clearSettingsTab();
      if (!ids.includes(requested as Tab)) return;
      setTab(requested as Tab);
      // 目前只有 Call Me 有可指定的二级子页（链接 / 服务器）。收件箱面板的
      // 「去配置 / 检查服务器」要直接落在「服务器」子页，否则用户还得自己找。
      if (
        requested === "callme" &&
        (requestedSub === "links" || requestedSub === "server")
      ) {
        setCallmeSub(requestedSub);
      }
    };
    apply();
    window.addEventListener("focus", apply);
    return () => window.removeEventListener("focus", apply);
  }, [m]);

  /**
   * 「在本页筛选」——和左栏那个搜索框是**两件事**，别合并：
   *
   * - 左栏搜的是「去哪一页」，命中的是页签名字（`matchesTab`）；
   * - 这里筛的是「这一页里的哪一行」，命中的是每一行渲染出来的文字。
   *
   * 为什么不做全局行搜索：设置项散在十几个页里，只有当前页在 DOM 里（`page()`
   * 是 switch，切页就重挂）。要做全局就得给每一行建一份跨页索引，而那份索引
   * 一旦和真实渲染的文案脱钩，就会「搜到点过去是空的」。两级搜索——先找页、
   * 再筛行——在 67 个设置项这个规模上够用，也不会有第二份真值。
   *
   * 默认收起（`⌘F` 或标题右侧那个放大镜打开）：一条常驻的输入框本身就是这页
   * 想减掉的那种「堆砌」。
   */
  const [rowQuery, setRowQuery] = useState("");
  const [filterOpen, setFilterOpen] = useState(false);
  const [rowHits, setRowHits] = useState(0);
  const rowFilterRef = useRef<HTMLInputElement>(null);

  useEffect(() => {
    if (filterOpen) rowFilterRef.current?.focus();
  }, [filterOpen]);

  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      if ((event.metaKey || event.ctrlKey) && event.key.toLowerCase() === "f") {
        event.preventDefault();
        setFilterOpen(true);
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, []);

  /**
   * 按行过滤，走 DOM 而不是 React state：
   *
   * 设置页是一个 7500 行的巨型组件，每一行都是直接写在 `page()` 里的 JSX，没有
   * 一个统一的列表可以 `filter`。给 67 个 `Row` 各接一个过滤 prop 既改不完，
   * 也会在下次加项时漏掉一个 —— 而漏掉的那一行会**永远显示**，看起来像过滤
   * 失灵。按 `.row` 的真实渲染结果过滤，新加的行天然就被覆盖。
   *
   * 用 `data-` 属性而不是内联 `style.display`：隐藏规则留在 CSS 里，`:has()`
   * 之类的选择器、以及将来可能的动画都还接得上。
   */
  useEffect(() => {
    const root = pageRef.current;
    if (!root) return;
    const rows = Array.from(root.querySelectorAll<HTMLElement>(".row"));
    const sections = Array.from(root.querySelectorAll<HTMLElement>(".section"));
    const marks = Array.from(
      root.querySelectorAll<HTMLElement>(".section-title, .page-header"),
    );

    const clear = (el: HTMLElement, key: "filtered" | "empty") => {
      if (key in el.dataset) delete el.dataset[key];
    };

    const needle = rowQuery.trim().toLowerCase();
    if (!needle) {
      rows.forEach((row) => clear(row, "filtered"));
      sections.forEach((section) => clear(section, "empty"));
      marks.forEach((mark) => clear(mark, "empty"));
      setRowHits(0);
      return;
    }

    let hits = 0;
    for (const row of rows) {
      // 整行的 textContent：名字、说明、以及控件上的读数（36、1.0× 这些）都在里面
      if ((row.textContent ?? "").toLowerCase().includes(needle)) {
        clear(row, "filtered");
        hits += 1;
      } else {
        row.dataset.filtered = "";
      }
    }

    // 一整节都被筛没了，就连节标题一起收起来 —— 否则页面上只剩一串空标题
    for (const section of sections) {
      const visible = section.querySelector(".row:not([data-filtered])");
      if (visible) clear(section, "empty");
      else section.dataset.empty = "";
    }

    // 页头（`.page-header`）和外观页那些散落的小节标题不在 `.section` 里，
    // 单独按「它之后到下一个标题之前还有没有可见行」判断。
    for (const mark of marks) {
      let node = mark.nextElementSibling;
      let visible = false;
      while (node && !node.matches(".section-title, .page-header")) {
        if (node.matches(".row:not([data-filtered])")) visible = true;
        if (node.matches(".section:not([data-empty])")) visible = true;
        node = node.nextElementSibling;
      }
      if (visible) clear(mark, "empty");
      else mark.dataset.empty = "";
    }

    setRowHits(hits);
  }, [rowQuery, tab, lookSub, connectSub, callmeSub, systemSub]);
  // 子页切换（外观的基础 / 质感 / 边框光、接入的三个子页、系统的四段）不重挂内容
  // —— 未提交的草稿要留住 —— 但滚动位置还停在上一页的半截，切完像「从中间开始读」。
  // 换子页回到顶部；切左边页签本来就靠 `key={tab}` 重挂，也会回到顶部。
  useEffect(() => {
    if (pageRef.current) pageRef.current.scrollTop = 0;
  }, [lookSub, connectSub, callmeSub, systemSub]);

  useEffect(() => {
    try {
      localStorage.setItem("signalhub.settings.tab", tab);
    } catch {
      // 写不进去就当没记住，不弹错
    }
  }, [tab]);

  // 「翻到某一页」的第二条通道：Rust 发来的事件（灯上右键的「重命名…」就是）。
  // 和上面那张纸条并存 —— 纸条是前端两个窗口之间递东西，事件是 Rust 往前端递，
  // 各自都没有替代品（见 `lib/settingsIntent.ts` 的说明）。
  //
  // 组件一个窗口生命周期只挂载一次（窗口建出来之后就一直留着，关窗只是 hide），
  // 所以这里不需要处理「窗口隐藏时漏掉事件」——`show()` 之后才可能有人点菜单。
  // **但第一次打开时这条事件是收不到的**：设置窗是 `create: false` 按需建的，
  // Rust 建完窗口就 emit，那一刻这个组件还没挂载、监听还没挂上（见下面取纸条
  // 那一段）。所以首次打开靠取，之后靠听。
  useEffect(() => {
    if (!inTauri) return;
    const ids = tabIds(m);
    const pending = listen<string>(OPEN_TAB_EVENT, (event) => {
      if (ids.includes(event.payload as Tab)) setTab(event.payload as Tab);
      // Rust 那张纸条已经由事件送到，取走清掉 —— 留着的话，将来若窗口被重建，
      // 一个早就过去很久的意图会在挂载时被当成「刚点的」再执行一次。
      invoke("take_pending_settings_tab").catch(() => {});
    });
    return () => {
      pending.then((unlisten) => unlisten());
    };
  }, [m]);

  // Rust 那张纸条（`lib.rs::reveal_settings_tab`）。
  //
  // 它和上面那条事件说的是同一件事，区别只在**送达时机**：事件要求窗口已经挂载完，
  // 而首次按需建窗时窗口是「刚建好、还没加载完」。所以挂载时自己来取一次 ——
  // 两条通道读的是同一份意图，谁先到谁生效，取过就没了。
  useEffect(() => {
    if (!inTauri) return;
    let alive = true;
    const ids = tabIds(m);
    invoke<string | null>("take_pending_settings_tab")
      .then((requested) => {
        if (!alive || !requested) return;
        if (ids.includes(requested as Tab)) setTab(requested as Tab);
      })
      .catch((err) => console.error("take_pending_settings_tab 失败", err));
    return () => {
      alive = false;
    };
  }, [m]);

  // 左栏默认折叠：只展开「在用的」那一组，其余组收成一行标题。切页时自动
  // 归位 —— 手动展开过别的组也不该让十几个页签又摊成一长列。不持久化：
  // 每次打开设置按当前页展开最自然，记一堆展开状态反而要用户自己收拾。
  // 搜索时强制全展开，否则命中的页签会藏在折叠里，搜索就白做了。
  const [expanded, setExpanded] = useState<GroupId[]>(() => {
    const group = groupForTab(tab);
    return group ? [group] : [];
  });
  useEffect(() => {
    const group = groupForTab(tab);
    setExpanded(group ? [group] : []);
  }, [tab]);
  const searching = query.trim() !== "";
  const isOpen = (id: GroupId) => searching || expanded.includes(id);
  const toggleGroup = (id: GroupId) =>
    setExpanded((prev) =>
      prev.includes(id) ? prev.filter((group) => group !== id) : [...prev, id],
    );
  // 折叠后组里那条「留言」的未读不能跟着一起消失：把红点提到组标题上。
  const unreadInGroup = (group: TabGroup) =>
    group.entries.reduce((total, entry) => {
      if (entry.id === "messages") return total + callmeUnread;
      if (entry.id === "rooms") return total + roomsUnread;
      return total;
    }, 0);

  // 页签搜索：标签 + 一张中英别名表（都在 settingsNavigation 里）。不做全文
  // 索引（这个规模不值得，而且动态内容会漏）；搜到的是「去哪一页」，不是
  // 「页面里哪一行」—— 回车跳第一个匹配页。
  const matches = (id: Tab, label: string) => matchesTab(id, label, query);
  const visibleGroups = groups
    .map((group) => ({
      ...group,
      entries: group.entries.filter((entry) => matches(entry.id, entry.label)),
    }))
    .filter((group) => group.entries.length > 0);
  const showSystem = matches("system", m.tabSystem);
  const noMatches = query.trim() !== "" && visibleGroups.length === 0 && !showSystem;
  const onSearchKeyDown = (event: ReactKeyboardEvent<HTMLInputElement>) => {
    if (event.key === "Escape") {
      setQuery("");
      return;
    }
    if (event.key !== "Enter") return;
    const first = visibleGroups[0]?.entries[0]?.id ?? (showSystem ? "system" : null);
    if (first) {
      setTab(first);
      setQuery("");
    }
  };

  // 审批历史（`docs/plan-approval.md` A1）：只在「历史」页打开时读盘
  const { records: approvalLog, refresh: refreshApprovalLog } = useApprovalLog(
    tab === "history",
  );
  // 逐状态那张表默认收起（十行表和上面九行不是一个量级）。它记的是**用户**的
  // 展开意图，所以放在 state 里；切走再切回来会保留（组件没卸载）。
  const [perStateOpen, setPerStateOpen] = useState(false);
  // 六灯位控件**常驻、不折叠**。0.6.3 那轮把四角收在「质感」子页末尾，用户
  // 进「外观」根本找不到（原话：「外观里无法设置和查看」）。0.6.6 给了它们
  // 专属的一页「边框光」，切换条上就有这个名字 —— 一整页，不是子页里的一个小节，
  // 也不再折叠：六行比四行更需要一眼看全。
  // 发布说明默认收起：它是**可选阅读**（想知道改了什么才看），不该把系统页撑长
  const [notesOpen, setNotesOpen] = useState(false);
  // 常驻通知在 macOS 上被系统挡着，界面要如实说明而不是摆一个假开关。
  // 平台从 Rust 问（UA 嗅探不可靠）；非 Tauri 的测试环境留空，按「支持」渲染。
  const [os, setOs] = useState("");
  useEffect(() => {
    if (!inTauri) return;
    invoke<string>("get_os").then(setOs).catch(() => setOs(""));
  }, []);
  // 更新源 / 代理：草稿 + 失焦提交（同机器 / 设备那一套）。半截 URL 不写盘，
  // 免得后台那次每日静默检查读到 `https:/` 这种东西、在日志里留一条看不懂的失败。
  const [updateDraft, setUpdateDraft] = useState({
    endpoint: settings.update_endpoint,
    proxy: settings.update_proxy,
  });
  // 设置从 Rust 回来（首次加载 / 导入配置）时把草稿对齐，否则界面会停在旧值。
  useEffect(() => {
    setUpdateDraft({
      endpoint: settings.update_endpoint,
      proxy: settings.update_proxy,
    });
  }, [settings.update_endpoint, settings.update_proxy]);
  const commitUpdateDraft = (field: "endpoint" | "proxy") => {
    const next = updateDraft[field].trim();
    if (field === "endpoint") {
      if (next === settings.update_endpoint) return;
      patch({ update_endpoint: next });
    } else {
      if (next === settings.update_proxy) return;
      patch({ update_proxy: next });
    }
  };
  // 收起时那一行摘要要用：有几个状态被单独设过。判据和表里那个 `stateOverridden`
  // 是同一个（见它的说明），所以摘要和表格不可能对不上。
  const perStateCount = SIGNALS.filter((state) => stateOverridden(settings.styles[state])).length;

  // 「多久以前」要跟着时间走。**只在真的显示这几段的页签上开钟**（消息流在
  // 「状态」、出站结果在「转发」、回执在「接入」、留言和连接摘要在
  // 「留言」/「Call Me」），其它几页一个定时器都不起 —— 这块面板一秒重绘一次
  // 不便宜，没显示的东西不值得为它重绘。
  const visible = useVisible();
  const now = useNow(
    visible &&
      (tab === "status" ||
        tab === "hooks" ||
        tab === "connect" ||
        tab === "machines" ||
        tab === "messages" ||
        tab === "callme"),
  );

  const [endpoint, setEndpoint] = useState<Endpoint | null>(null);
  const [error, setError] = useState<string | null>(null);
  // 正在接入 / 卸载的那个智能体（按 id），用来禁用按钮。同时只可能有一个在飞。
  const [busyAgent, setBusyAgent] = useState<string | null>(null);
  // 每个智能体最近一次接入 / 卸载改了什么，就地显示一行结果 —— 这是用户唯一
  // 能看到「刚才那下到底做了什么」的地方。
  //
  // **连时刻一起记**：回执里带着上报方的 pid 和「第一次看到这个 pid」的时刻，
  // 两者一比就能判出「它现在跑着的那个进程是在写入之前起的」（见 `predatingPid`）。
  // 没有这个时刻，只能千篇一律地说「重开才生效」—— 而多数时候用户已经重开过了。
  const [agentChanges, setAgentChanges] = useState<
    Record<string, { change: HookChange; at: number }>
  >({});
  // 「试一下」的结果，按 id 就地显示一行 —— 它回答的是「现在这条链路还通不通」，
  // 和上面的回执（「最近有没有在报」）是两个问题。
  const [probeResults, setProbeResults] = useState<Record<string, ProbeOutcome>>({});
  // 配置导出 / 导入的结果，就地显示在按钮下面
  const [backupNotice, setBackupNotice] = useState<string | null>(null);
  // 「全部归位」的结果：按钮上短暂换字，让人知道这一下确实做了事（灯可能正被
  // 设置窗挡着，看不见它们移动）。1.5 秒后收回，和复制按钮同一套反馈。
  // 分两种回执：Rust 返回 0 表示当下没有开着的组灯（比如超过 8 组回落单灯），
  // 但位置记忆仍然清掉了 —— 这时说「已归位」是撒谎，改说「已清空位置」。
  const [lampsReset, setLampsReset] = useState<"moved" | "cleared" | null>(null);
  // 内置采集器（B2）。Rust 只回**这台机器上做得到的**（比如 Time Machine 只有
  // macOS 有）—— 空数组就是「这台机器没有」，那一行不渲染，不是灰着骗人。
  // 开着 / 关着不在 useSettings 里管：拉一次、点完再拉一次（collect.rs 的线程
  // 自己在每一跳看开关，这里不负责重启谁）。
  const [collectors, setCollectors] = useState<CollectorRow[] | null>(null);

  useEffect(() => {
    if (!inTauri) return;
    invoke<Endpoint>("get_endpoint").then(setEndpoint).catch(() => {
      // 端口/token 读不到就是「服务还没起来」，界面上显示为 — 即可
    });
    invoke<CollectorRow[]>("list_collectors").then(setCollectors).catch(() => {
      // 读不到（应用没跑起来）就当没有，和 get_endpoint 同一个答法
    });
  }, []);

  const reported = (err: unknown) => setError(String(err));

  /** 打开 / 关掉一条内置采集器。落盘在 Rust（`set_collector`）——开错了停原处。 */
  const toggleCollector = (id: string, on: boolean) => {
    setError(null);
    invoke<null>("set_collector", { id, on })
      .then(() => invoke<CollectorRow[]>("list_collectors").then(setCollectors))
      .catch(reported);
  };

  /**
   * 导出 / 导入设置。
   *
   * **选文件走 dialog 插件，读写和校验都在 Rust。** 前端只拿一个路径，不碰文件
   * 内容 —— 导入必须过 Rust 的 `validate_settings` → `clamped()`，前端自己读文件
   * 再塞进 `set_settings` 就绕过了那道检查。
   *
   * 用户点「取消」时插件返回 `null`，那不是错误，什么都不做。
   */
  const exportConfig = async () => {
    setError(null);
    setBackupNotice(null);
    try {
      const path = await save({
        title: m.configExportTitle,
        defaultPath: "signalhub-settings.json",
        filters: [{ name: m.configFilterName, extensions: ["json"] }],
      });
      if (!path) return; // 取消
      await invoke("export_settings", { path });
      setBackupNotice(m.exportDone(path));
    } catch (err) {
      reported(err);
    }
  };

  const importConfig = async () => {
    setError(null);
    setBackupNotice(null);
    try {
      const path = await open({
        title: m.configImportTitle,
        multiple: false,
        directory: false,
        filters: [{ name: m.configFilterName, extensions: ["json"] }],
      });
      if (!path) return; // 取消
      // 导入成功后设置会经 `signalhub://settings` 广播回来，两个窗口一起更新，
      // 所以这里不用手动 setSettings
      await invoke("import_settings", { path });
      setBackupNotice(m.importDone);
    } catch (err) {
      reported(err);
    }
  };

  /**
   * 给一个智能体接入 / 卸载 hook。
   *
   * 接入和卸载走同一段逻辑，只换命令名 —— 结果里那行「新增 N 个事件 / 移除 N 个
   * handler」就是它俩的区别。调用返回后重取一次列表：`installed` 变了，状态标记
   * 和按钮文案都得跟着变。
   */
  /**
   * 接入 / 卸载的**收尾**：接入和换模式两条路都走这里。
   *
   * 抽出来是因为两处的收尾每一步都一样，而漏掉任何一步的表现都是「界面在撒谎」：
   * 不回执就不刷新（会一直显示「还没有收到过它的上报」）、不重取列表（徽章还是旧的
   * 「未接入」）。
   */
  const finishAgentChange = (agent: AgentStatus) => (change: HookChange) => {
    setAgentChanges((prev) => ({ ...prev, [agent.id]: { change, at: Date.now() } }));
    refreshAgents();
    // 回执也要重取：装完之后那一行该立刻从「没有回执」变成真实状态，而
    // 「刚接入」这几秒里它多半还是「还没有收到过它的上报」——那正是实话。
    refreshReceipts();
  };

  const changeAgent = (agent: AgentStatus, install: boolean) => {
    setError(null);
    setBusyAgent(agent.id);
    const command = install ? "install_agent_hooks" : "uninstall_agent_hooks";
    invoke<HookChange>(command, { agent: agent.id })
      .then(finishAgentChange(agent))
      .catch(reported)
      .finally(() => setBusyAgent(null));
  };

  /**
   * 换成 **HTTP 方式**接入（目前只有 Claude Code）。
   *
   * 和 `changeAgent` 是同一件事的另一条路：对用户来说就是「再点一次接入，只是写法
   * 不同」，所以 busyAgent、结果行、回执刷新全都共用 —— 两条路各写一套状态，迟早
   * 会出现「换完模式界面还停在旧文字上」。
   */
  const changeAgentHttp = (agent: AgentStatus) => {
    setError(null);
    setBusyAgent(agent.id);
    invoke<HookChange>("install_agent_http_hooks", { agent: agent.id })
      .then(finishAgentChange(agent))
      .catch(reported)
      .finally(() => setBusyAgent(null));
  };

  /**
   * 翻**「从灯上审批」的总开关**（它不属于某一张卡片，见下面那一节）。
   *
   * 走的是 Rust 的 `set_approval_gate` —— 它一次做完两件事（改 Claude Code 配置里
   * 那条 `PermissionRequest`、改设置里这个开关），**而且开关由它落盘**。所以这里
   * 不 `patch({approve_tools})`：那样会出现「设置里开着、配置里没 hook」（点了没反应）
   * 或者反过来，两种都是静默的。
   *
   * 返回值可能是 `null`：Claude Code 没接入时它只翻开关、一个字都不写别人的配置。
   * 那种情况下没有任何「写入结果」可显示，界面也就不该冒出一行「新增 0 个事件」。
   *
   * 失败时**开关会停在原处**（Rust 是先改配置、后落盘，任何一步失败都返回 Err）——
   * 界面只需要把那句话说给用户听。
   */
  const toggleApprovalGate = (on: boolean) => {
    setError(null);
    invoke<HookChange | null>("set_approval_gate", { on })
      .then((change) => {
        if (!change) return;
        // 能替用户写配置的只有 Claude Code 一家，所以结果就记在它名下。
        setAgentChanges((prev) => ({
          ...prev,
          "claude-code": { change, at: Date.now() },
        }));
      })
      .finally(() => {
        // 无论改没改配置，列表和回执都要重取：`installed` / `http` / 回执那一行
        // 都可能因为这一步变了（开关打开会改写它的配置）。
        refreshAgents();
        refreshReceipts();
      })
      .catch(reported);
  };

  /**
   * 试一下这条接入：让 Rust 把配置里**实际写着**的那条命令跑一遍。
   *
   * 它比回执更能回答「现在通不通」——尤其是那个最隐蔽的成因：应用从 Dock 起来时
   * PATH 和用户 shell 里的不一样，而配置里写的偏偏是裸命令名。
   */
  const tryAgent = (agent: AgentStatus) => {
    setError(null);
    setBusyAgent(agent.id);
    invoke<ProbeOutcome>("try_agent", { agent: agent.id })
      .then((outcome) => {
        setProbeResults((prev) => ({ ...prev, [agent.id]: outcome }));
        // 命令真的跑起来后，回执那边**应该**马上就有一条；顺手刷一次，用户就能看到
        // 「最近上报 0s 前」和这一行同时出现 —— 那是最有说服力的一刻。
        window.setTimeout(refreshReceipts, 600);
      })
      .catch(reported)
      .finally(() => setBusyAgent(null));
  };

  /**
   * 清掉某一个会话。
   *
   * 清一个**不存在**的会话是幂等的（Rust 侧返回 false、不报错）—— 和 HTTP 的
   * `DELETE /v1/sessions/{id}` 一个脾气。清完不用手动刷新列表：Rust 会把新快照
   * 广播回来，两个窗口一起更新。
   */
  const clearSession = (session: string) => {
    setError(null);
    invoke<boolean>("clear_session", { session }).catch(reported);
  };

  const sessionCount = snapshot.groups.reduce(
    (sum, group) => sum + group.sessions.length,
    0,
  );

  const patch = (next: Partial<Settings>) => {
    setError(null);
    updateSettings({ ...settings, ...next }).catch(reported);
  };

  // ---- 多机中枢 -------------------------------------------------------------
  //
  // 和物理灯同一套交互：**草稿 + 失焦提交**。机器名是命名空间、地址是网络端点，
  // 每敲一个字存一次意味着「192.168.1.2」这个半截地址会在存盘的瞬间被轮询器拿去
  // 拉一次 —— 那台机器可能真的存在，只是不是你想连的那台。
  const [machineDraft, setMachineDraft] = useState<{
    index: number;
    field: "id" | "url" | "token";
    value: string;
  } | null>(null);

  const setMachines = (machines: Machine[]) => patch({ machines });

  const addMachine = () => {
    // 增删一台之后下标就全变了，按 index 存的测试结果会挂到别人身上 ——
    // 宁可直接清空（最坏是多点一次「测试」）。
    setMachineProbe({});
    setMachines([
      ...settings.machines,
      // 名称先给一个不会重名的占位：命名空间必须非空，而空名字那一行在 Rust 侧
      // 会被整条丢掉 —— 用户点了「添加」却什么都没出现是最坏的一种表现。
      { id: nextMachineId(settings.machines), url: "", token: "", enabled: true },
    ]);
  };

  const commitMachineDraft = () => {
    if (!machineDraft) return;
    const { index, field, value } = machineDraft;
    setMachineDraft(null);
    const machine = settings.machines[index];
    if (!machine) return;
    const next = value.trim();
    if (next === machine[field].trim()) return; // 没改就别白存一次
    setMachines(
      settings.machines.map((item, i) =>
        i === index ? { ...item, [field]: next } : item,
      ),
    );
  };

  /**
   * 「测试连接」：拿**界面上现在这一份**（含还没提交的草稿）去拉一次。
   *
   * 不读设置：用户点测试时那一行往往还没失焦保存，读设置会测到一个旧地址 ——
   * 「点了测试，结果测的是别的机器」是这个交互里最坏的一种表现。
   */
  const [machineProbe, setMachineProbe] = useState<
    Record<number, MachineHealth | "testing">
  >({});

  const probeMachine = (index: number) => {
    const machine = settings.machines[index];
    if (!machine) return;
    const draft = machineDraft?.index === index ? machineDraft : null;
    const field = (name: "id" | "url" | "token") =>
      draft?.field === name ? draft.value : machine[name];
    setMachineProbe((prev) => ({ ...prev, [index]: "testing" }));
    invoke<MachineHealth>("probe_machine", {
      id: field("id"),
      url: field("url"),
      token: field("token"),
    })
      .then((health) =>
        setMachineProbe((prev) => ({ ...prev, [index]: health })),
      )
      .catch((err) =>
        setMachineProbe((prev) => ({
          ...prev,
          [index]: {
            id: machine.id,
            ok: false,
            last_ok_ms: 0,
            latency_ms: 0,
            error: String(err),
            sessions: 0,
          },
        })),
      );
  };

  /** 轮询线程写、这里读。只在这页停留时刷，别的地方不需要这份数据。 */
  const [machineHealth, setMachineHealth] = useState<MachineHealth[]>([]);
  useEffect(() => {
    if (!inTauri || tab !== "machines") return;
    let alive = true;
    const load = () => {
      invoke<MachineHealth[]>("list_machines")
        .then((rows) => {
          if (alive) setMachineHealth(rows);
        })
        .catch(() => {
          // 读不到就当没有：这一页显示的是一份「现在怎么样」，读不到时留空比
          // 编一个「未连接」更诚实（那条也是它自己的状态，不是读失败）。
        });
    };
    load();
    // 3 秒一次：轮询间隔最小 1 秒、健康状态本身就是「最近一次结果」，
    // 比它刷得更勤只是白白重绘这一页。
    const timer = window.setInterval(load, 3000);
    return () => {
      alive = false;
      window.clearInterval(timer);
    };
  }, [tab]);

  /** 单独改「牌上显示哪几段」里的一段。 */
  const setField = (key: keyof Settings["show"], on: boolean) =>
    patch({ show: { ...settings.show, [key]: on } });

  /** 把某一组在灯上隐藏 / 重新显示。 */
  const setHidden = (group: string, hidden: boolean) =>
    patch({
      hidden_groups: hidden
        ? [...settings.hidden_groups, group]
        : settings.hidden_groups.filter((name) => name !== group),
    });

  /**
   * 「各组的显示」那一节要列出的组。
   *
   * **不能只取 `snapshot.groups`** —— 那是「此刻正在上报的组」。一组被隐藏之后
   * 可能再也不上报，而恰恰是那时候最需要能把它单独放回来：只列上报中的组，它就
   * 从界面上彻底消失，只剩「全部恢复」那条把所有组一起清掉的路。
   * 所以并上设置里记过的所有组名（改过名的、钉过的、隐藏的、静音的）。
   */
  const knownGroups = [
    ...new Set([
      ...snapshot.groups.map((group) => group.name),
      ...Object.keys(settings.group_meta),
      ...settings.hidden_groups,
      ...settings.muted_groups,
    ]),
  ].sort();

  /**
   * 组名 → 服务端给的默认显示名，给下面那一节用。
   *
   * `knownGroups` 只是名字（要并上已经不上报的组），而默认名在 `GroupView` 上，
   * 所以这里单建一张表。不在表里的组没有默认名，退回原始组名 —— 那正是
   * 「留空就用 X」该显示的东西。
   */
  const defaultLabels = new Map(
    snapshot.groups.map((group) => [group.name, group.default_label]),
  );

  /**
   * 静音 / 取消静音某一组。
   *
   * 与「隐藏」是两件事：静音只让通知和提示音不再因为这一组响起，灯上照常显示；
   * 隐藏只是让它不占灯上的位置。所以两个状态可以同时成立，也各自独立。
   */
  const setMuted = (group: string, muted: boolean) =>
    patch({
      muted_groups: muted
        ? [...settings.muted_groups, group]
        : settings.muted_groups.filter((name) => name !== group),
    });

  /** 改某一组的显示偏好。两样都清空就把整条删掉 —— 空条目没有任何作用。 */
  const setGroupMeta = (group: string, next: GroupMeta) => {
    const group_meta = { ...settings.group_meta };
    const empty = (next.name ?? null) === null && (next.order ?? null) === null;
    if (empty) delete group_meta[group];
    else group_meta[group] = next;
    patch({ group_meta });
  };

  /** 清空显示名 = 回到「跟随上报方给的原始组名」。
   *
   *  改名的算法住在 `lib/groupMeta.ts` 里，不在这里：它有三条规则（空串 = 删、
   *  空条目整条删、只动一个键），值得一份单测，而且和「界面长什么样」无关。 */
  const setGroupName = (group: string, name: string) =>
    patch({ group_meta: withGroupName(settings.group_meta, group, name) });

  /**
   * 置顶 / 取消置顶。
   *
   * 权重取「现有最大值 + 1」，于是置顶组之间的顺序就是用户按下开关的顺序 ——
   * 不必再做一个拖拽界面，而用户心里本来也是「先钉的先看」。
   */
  const setPinned = (group: string, pinned: boolean) => {
    const highest = Math.max(
      -1,
      ...Object.values(settings.group_meta).map((meta) => meta.order ?? -1),
    );
    setGroupMeta(group, {
      ...settings.group_meta[group],
      order: pinned ? highest + 1 : null,
    });
  };

  // 显示名也用「草稿 + 失焦提交」，理由同钩子的输入框：每敲一个字就存一次会把
  // 半截名字写进配置。
  //
  // `seed` 是**聚焦那一刻填进框里的值**，也就是这一组此刻显示的名字（用户起的 →
  // 探测出来的 → 原始组名）。以前填的是「用户自定义名」那个字段本身，没改过名时
  // 是空的 —— 于是用户得照着右边灰色占位里的名字重敲一遍。
  const [nameDraft, setNameDraft] = useState<{ group: string; value: string; seed: string } | null>(
    null,
  );

  const commitNameDraft = () => {
    if (!nameDraft) return;
    const { group, value, seed } = nameDraft;
    setNameDraft(null);
    // 「动没动过」的判据集中在 `lib/groupMeta.ts::nameChanged`：框里的初值和
    // 提交值一样就当没改，否则一次误触就把一个探测出来的名字**钉成**用户自定义名，
    // 之后上报方的项目 / 智能体变了牌上也不跟着变。
    const current = settings.group_meta[group]?.name ?? "";
    if (!nameChanged(seed, value.trim(), current)) return;
    setGroupName(group, value.trim());
  };

  // 钩子的文本输入用「草稿 + 失焦提交」：每敲一个字就存一次会把半截 URL
  // 写进配置（而且会被校验拒掉）。颜色不一样 —— 取色器要的就是即时反馈。
  const [hookDraft, setHookDraft] = useState<{ index: number; value: string } | null>(null);
  // 自定义模板同样「草稿 + 失焦提交」：一段 JSON 边敲边存，每次都会先存下一个
  // 半截 body，而那一瞬间正是「发送测试」最容易点的时候。
  const [templateDraft, setTemplateDraft] = useState<{
    index: number;
    field: "body" | "content_type";
    value: string;
  } | null>(null);

  const setHooks = (hooks: Hook[]) => patch({ hooks });

  const updateHook = (index: number, next: Partial<Hook>) =>
    setHooks(
      settings.hooks.map((hook, i) =>
        i === index ? ({ ...hook, ...next } as Hook) : hook,
      ),
    );

  const commitTemplateDraft = () => {
    if (!templateDraft) return;
    const { index, field, value } = templateDraft;
    setTemplateDraft(null);
    const hook = settings.hooks[index];
    if (!hook || hook.type !== "http") return;
    const current = (field === "body" ? hook.body : hook.content_type) ?? "";
    // body 保留换行和缩进（那是一段模板），content-type 只去两头空白
    const next = field === "body" ? value : value.trim();
    if (next === current) return;
    updateHook(index, field === "body" ? { body: next } : { content_type: next });
  };

  const addHook = (seed?: Hook) =>
    setHooks([
      ...settings.hooks,
      // 场景模板要先拷一层：`HOOK_SCENES` 是模块级常量，直接把它塞进设置之后
      // 一次 `when` 的增删就会改到那个常量 —— 同一次会话里再点一次同一个场景，
      // 拿到的是被改过的版本。深拷一层就断了这个联系。
      seed
        ? cloneHook(seed)
        : // 目标先留空：空目标不算错（不触发），用户填了才开始工作。
          // groups 也先空着 = 看全局聚合，这是原有语义，新钩子不该默认变成按组过滤
          // preset / headers 写成默认值：从 command 切过来的钩子没有这两样，写全了
          // 界面就不用到处 `?? {}` 兜底（Rust 侧也有 serde(default) 兜着）。
          {
            when: ["permission", "attention", "error"],
            groups: [],
            respect_quiet: false,
            type: "http",
            url: "",
            headers: {},
            preset: "raw",
          },
    ]);

  const commitHookDraft = () => {
    if (!hookDraft) return;
    const { index, value } = hookDraft;
    setHookDraft(null);
    const hook = settings.hooks[index];
    if (!hook) return;
    const next = value.trim();
    const current = hook.type === "http" ? hook.url : hook.command;
    if (next === (current ?? "").trim()) return; // 没改就别白存一次
    updateHook(index, hook.type === "http" ? { url: next } : { command: next });
  };

  // ---- 物理灯（WLED）--------------------------------------------------------
  //
  // 和钩子目标一样是「草稿 + 失焦提交」：每敲一个字存一次会把半截地址写进配置，
  // 而半截地址（`192.168.1.5`）指向的是**另一台设备** —— 比半截 URL 更糟。
  const [deviceDraft, setDeviceDraft] = useState<{
    index: number;
    value: string;
  } | null>(null);

  const setDevices = (devices: Device[]) => patch({ devices });

  // 地址先留空：空地址不算错（不发），用户填了才开始工作 —— 和钩子一个脾气。
  const addDevice = () => setDevices([...settings.devices, { host: "" }]);

  const commitDeviceDraft = () => {
    if (!deviceDraft) return;
    const { index, value } = deviceDraft;
    setDeviceDraft(null);
    const device = settings.devices[index];
    if (!device) return;
    const next = value.trim();
    if (next === device.host.trim()) return; // 没改就别白存一次
    setDevices(
      settings.devices.map((item, i) => (i === index ? { host: next } : item)),
    );
  };

  // ---- 请求头 ---------------------------------------------------------------
  //
  // 和钩子目标一样是「草稿 + 失焦提交」：每敲一个字存一次会把半截头名写进配置，
  // 而半截的头名（`Authoriz`）是一个**真的会被发出去**的请求头 —— 比半截 URL
  // 更糟，因为那个只是发不出去。
  //
  // 这里只留草稿**怎么来、往哪去**；「能不能提交」那几条规则都在 `lib/hookHeaders.ts`
  // 里（改名 = 删旧插新、头名不区分大小写、空名字 = 删行），有单测。
  // `from` 是这一行的**原键名**，新加的一行是 `null`。
  const [headerDraft, setHeaderDraft] = useState<{
    index: number;
    from: string | null;
    name: string;
    value: string;
  } | null>(null);

  const headersOf = (index: number): Record<string, string> => {
    const hook = settings.hooks[index];
    return hook?.type === "http" ? hook.headers : {};
  };

  const setHeaders = (index: number, headers: Record<string, string>) =>
    updateHook(index, { headers });

  const addHeader = (index: number) => {
    setError(null);
    // 已经有一行新行杵在那儿了就别再加第二行 —— 两行空名字谁也分不清哪行是哪个
    if (headerDraft?.index === index && headerDraft.from === null) return;
    setHeaderDraft({ index, from: null, name: "", value: "" });
  };

  const commitHeaderDraft = () => {
    if (!headerDraft) return;
    const { index, from, name, value } = headerDraft;
    setHeaderDraft(null);
    const result = commitHeader(headersOf(index), from, { name, value });
    // 撞名：报一句，**保持原样** —— 悄悄丢掉用户刚敲的那个头名比报错更糟
    if (!result) {
      setError(m.headerDuplicate);
      return;
    }
    // `changed: false`（名字空着的新行、或者什么都没改）就不必白跑一趟 set_settings
    if (result.changed) setHeaders(index, result.headers);
  };

  // 「发送测试」：让 Rust 把所有已配置的转发各发一遍（忽略 when / 组过滤 / 跃迁），
  // 再立刻重取日志。就地显示「发出几条」——「点了什么都不显示」和「真的没配转发」
  // 从外面看是一样的。
  const [testNotice, setTestNotice] = useState<string | null>(null);

  const sendTest = () => {
    setError(null);
    invoke<number>("test_hooks")
      .then((sent) => {
        setTestNotice(sent === 0 ? m.testNothing : m.testSent(sent));
        setOutboundNonce((nonce) => nonce + 1);
      })
      .catch(reported);
  };

  // 「测这条」：只发这一条。为什么需要它 —— 配了五条钩子的人验证刚改的那条时，
  // 上面那颗「发送测试」会让团队群收到五条。提示就地显示在按钮旁边，因为
  // 「点了没反应」和「这条没填目标」从外面看是一样的。
  const [hookTestNotice, setHookTestNotice] = useState<{
    index: number;
    text: string;
  } | null>(null);

  const testHook = (index: number) => {
    setError(null);
    invoke<number>("test_hook", { index })
      .then((sent) => {
        setHookTestNotice({
          index,
          text: sent === 0 ? m.testThisNone : m.testThisSent,
        });
        setOutboundNonce((nonce) => nonce + 1);
      })
      .catch(reported);
  };

  const setPaused = (paused: boolean) => {
    setError(null);
    invoke("set_paused", { paused }).catch(reported);
  };

  // 示例里**填真实的端口和 token**，而不是 `$(cat ~/.signalhub/token)`：
  // 后者在 Windows 的 PowerShell 里跑不了，而这一页的主要读者是「想粘一条命令
  // 试一下」的对接方。代价是 token 会进 shell 历史 —— 它是本机接口的凭据，
  // 能读到它的本来就只有这台机器上的人。
  const curlExample = endpoint?.port
    ? [
        `curl -s -X POST "http://127.0.0.1:${endpoint.port}/v1/state" \\`,
        `  -H "Authorization: Bearer ${endpoint.token ?? "<token>"}" \\`,
        `  -H 'Content-Type: application/json' \\`,
        `  -d '{"state":"working","session":"demo","message":"hi"}'`,
      ].join("\n")
    : null;

  /**
   * 只读 Web 面板的完整链接（含 token）。
   *
   * **地址取的是「实际绑到哪了」**（`bound_lan`）而不是开关：用户刚打开局域网
   * 访问、还没重启时，那个开关是 `true` 而服务仍绑在回环 —— 这时给一个
   * `http://192.168.x.x:…` 的链接是**给不出去的东西**（手机上打不开）。宁可先给
   * 回环那条（本机能用），旁边那句「重启才生效」会告诉他为什么。
   *
   * token 放 query 而不是 header：这是给人**点开**的链接，浏览器里只有 URL 可带。
   */
  const panelUrl =
    endpoint?.port && endpoint.token
      ? `http://${
          endpoint.bound_lan && endpoint.lan_ip ? endpoint.lan_ip : "127.0.0.1"
        }:${endpoint.port}/?t=${endpoint.token}`
      : null;

  // 复制反馈。1.5 秒后自动收回，否则用户不知道刚才那下有没有生效。
  const [copied, setCopied] = useState<string | null>(null);
  const copy = (what: string, text: string) => {
    navigator.clipboard
      .writeText(text)
      .then(() => {
        setCopied(what);
        window.setTimeout(() => setCopied(null), 1500);
      })
      .catch(reported);
  };
  const copyLabel = (what: string) => (copied === what ? m.copied : m.copy);

  /**
   * 复制诊断信息。**先取再复制**：那段文本是现拼的（要读配置文件、日志、回执），
   * 所以不能像别的复制按钮那样把字面量直接递给 `copy`。
   *
   * 不带 `agent`：一次给全部。用户问「opencode 怎么接不上」时，贴出去的这段里
   * 也带着别的信号源的状态 —— 那恰好能区分「只有它不行」和「全都不行」。
   */
  const copyDiagnosis = () => {
    setError(null);
    invoke<string>("diagnose", { agent: null })
      .then((text) => copy("diag", text))
      .catch(reported);
  };

  /**
   * 复制「让智能体自己接上报」的提示词。
   *
   * **不用再 invoke**：清单、family、路径、端口都已经在组件的几份 hook 里了
   * （`detect_agents` / `custom_agents_info` / `get_endpoint`），拼一下就行。这也
   * 顺手保证提示词里没有第二份会漂移的内置清单 —— 加一家适配只改 Rust 一处。
   */
  const copySetupPrompt = () => {
    copy(
      "setup",
      buildOnboardingPrompt({
        lang,
        builtin: agents.filter((a) => !a.custom).map((a) => a.id),
        families: custom?.families ?? [],
        agentsFile: custom?.path ?? null,
        dataDir: endpoint?.dir ?? null,
        port: endpoint?.port ?? null,
        // 实际程序路径也一起来自 IPC —— 免安装版写死 `signalhub` 会指向一个
        // 不存在于 PATH 的名字，提示词里每条命令都会跑不起来。
        cli: endpoint?.cli ?? null,
      }),
    );
  };

  /** 接入页和指南页共用一枚按钮：文案、复制态、生成逻辑都不该分叉。 */
  const setupPromptButton = () => (
    <button type="button" className="btn" onClick={copySetupPrompt}>
      {copied === "setup" ? m.copiedSetupPrompt : m.setupPromptCopy}
    </button>
  );

  /**
   * 复制「让智能体自己接审批」的提示词。
   *
   * 和接入提示词同一批事实来源（`onboardingPrompt` 导出的 `factPaths` /
   * `cliFacts`），只是不问「你叫什么、配置在哪」而问「你的权限 hook 能不能被
   * 当成决定读回去」。**同样不带 token**：这段要粘进聊天框。
   */
  const copyApprovalPrompt = () => {
    copy(
      "approval",
      buildApprovalPrompt({
        lang,
        dataDir: endpoint?.dir ?? null,
        port: endpoint?.port ?? null,
        cli: endpoint?.cli ?? null,
      }),
    );
  };

  /**
   * 审批提示词：**行内小按钮**，不再套 `.setup-prompt` 那块三段式版式。
   *
   * 接入页上有两段提示词（这个和「自定义智能体」里的接入提示词），原来是同一个
   * 版式、同一句「复制…提示词」，看着像同一个东西点两遍。这一段自己降成和旁边
   * 开关同一行的控件，复制反馈也自带名称（`copiedApprovalPrompt`）。
   */
  const approvalPromptButton = () => (
    <button type="button" className="btn btn-tiny" onClick={copyApprovalPrompt}>
      {copied === "approval" ? m.copiedApprovalPrompt : m.approvalPromptCopy}
    </button>
  );

  // ---- 面板里直接添加一条自定义预设 ----------------------------------------
  // 和「打开配置文件」写的是同一份文件，但走 `add_custom_agent` IPC：校验、保留
  // 已有条目、拒绝覆盖坏 JSON 全在 Rust 那边，前端不碰文件内容。
  // 默认收起 —— 这一节已经有提示词、说明、路径和错误列表，再摊开六个输入框会把
  // 「复制提示词」这条主路挤到下面去。
  const [showAgentForm, setShowAgentForm] = useState(false);
  const [agentDraft, setAgentDraft] = useState<AgentDraft>(EMPTY_AGENT_DRAFT);
  const [agentReplace, setAgentReplace] = useState(false);
  const [agentFormBusy, setAgentFormBusy] = useState(false);
  // 预校验文案和 Rust 的 Err(String) 共用一行；后者是中文，原样摆出来就好
  const [agentFormError, setAgentFormError] = useState<string | null>(null);
  const [agentFormNotice, setAgentFormNotice] = useState<string | null>(null);

  const setDraft = (field: keyof AgentDraft, value: string) =>
    setAgentDraft((draft) => ({ ...draft, [field]: value }));

  const submitCustomAgent = () => {
    setAgentFormError(null);
    setAgentFormNotice(null);
    const problem = checkAgentDraft(agentDraft, custom?.families ?? []);
    if (problem) {
      setAgentFormError(m.customAgentProblems[problem]);
      return;
    }
    setAgentFormBusy(true);
    addCustomAgent({
      id: agentDraft.id,
      name: agentDraft.name,
      family: agentDraft.family,
      config: agentDraft.config,
      marker: agentDraft.marker.trim() || null,
      command: agentDraft.command.trim() || null,
      replace: agentReplace,
    })
      .then((result) => {
        // 两份列表都得补拉：新条目出现在 detect_agents 那张表里（custom: true），
        // 而 path / problems / families 来自 custom_agents_info。
        refreshCustom();
        refreshAgents();
        setAgentFormNotice(m.customAgentOutcome(result.outcome, result.id));
        setAgentDraft(EMPTY_AGENT_DRAFT);
        setAgentReplace(false);
      })
      .catch((err) => setAgentFormError(String(err)))
      .finally(() => setAgentFormBusy(false));
  };

  // ---- 系统体检 ----
  //
  // 判据全在 lib/health.ts，这里只负责取数。刻意**直接 invoke 一次**而不是复用
  // 上面那些 hook 的缓存：体检要的是「此刻」，而 `detect_agents` / `agent_receipts`
  // 是打开设置那一刻取的，用户可能刚在别处改完配置文件切回来。
  const [healthChecks, setHealthChecks] = useState<HealthCheck[] | null>(null);
  const [healthRunning, setHealthRunning] = useState(false);
  const runHealth = () => {
    if (!inTauri || healthRunning) return;
    setHealthRunning(true);
    setError(null);
    Promise.all([
      safeInvoke(invoke<string>("get_notify_permission"), "unknown"),
      safeInvoke(invoke<AgentStatus[]>("detect_agents"), []),
      safeInvoke(invoke<Receipt[]>("agent_receipts"), []),
      safeInvoke(invoke<CustomAgentsInfo | null>("custom_agents_info"), null),
      safeInvoke(invoke<ShortcutStatus[]>("get_shortcuts"), []),
      safeInvoke(invoke<string[]>("get_hook_log", { limit: 40 }), []),
    ])
      .then(([permission, agentsNow, receiptsNow, customNow, shortcutsNow, logNow]) => {
        setHealthChecks(
          buildHealth({
            permission,
            notify: settings.notify,
            sound: settings.sound,
            alertAfterSecs: settings.alert_after_secs,
            quietHours: settings.quiet_hours.enabled,
            mutedGroups: settings.muted_groups.length,
            approveTools: settings.approve_tools,
            agents: agentsNow,
            receipts: receiptsNow,
            custom: customNow,
            shortcuts: shortcutsNow,
            hookLogLines: logNow,
            sessionCount: snapshot.groups.reduce(
              (count, group) => count + group.sessions.length,
              0,
            ),
            nowMs: Date.now(),
          }),
        );
        // 顺手让接入页那几份缓存也跟上，切过去不用再等一次窗口显形。
        refreshAgents();
        refreshReceipts();
        refreshLog();
      })
      .catch(reported)
      .finally(() => setHealthRunning(false));
  };
  const copyHealth = () => {
    if (!healthChecks) return;
    copy(
      "health",
      healthReport(
        healthChecks,
        m.healthLine,
        m.healthLevel,
        m.healthReportHeader(
          new Date().toLocaleString(),
          update.state.current || "-",
        ),
      ),
    );
  };

  // ---- 今日复盘 ----
  // 三份数据本来就常驻在面板里（统计 / 近 7 天 / 审批记录），不额外取数。
  // 每次重绘重算一遍很便宜，也不必为它引一个会过期的 memo。
  const todayKey = new Date().toLocaleDateString("sv");
  const todayStart = new Date();
  todayStart.setHours(0, 0, 0, 0);
  const digestFacts = buildDigest({
    stats,
    days: historyDays,
    approvals: approvalLog,
    today: todayKey,
    todayStartMs: todayStart.getTime(),
    nowMs: Date.now(),
  });
  const copyDigest = () =>
    copy(
      "digest",
      digestMarkdown(digestFacts, m.digestFact, m.digestReportHeader(todayKey)),
    );

  // ---- 本周洞察 ----
  // 只在「历史」页打开时读盘。日期分桶用本地日期（和 todayKey 同一套 sv 格式），
  // 纯函数自己不碰时区 —— 见 insights.ts 文件头。
  const { data: insightData, refresh: refreshInsights } = useInsights(tab === "history");
  const insightFacts = buildInsights({
    events: insightData.events,
    approvals: insightData.approvals,
    sinceMs: insightData.sinceMs,
    nowMs: Date.now(),
    days: insightData.days,
    dayKey: (ts) => new Date(ts).toLocaleDateString("sv"),
  });
  const copyInsights = () =>
    copy(
      "insights",
      insightsMarkdown(
        insightFacts,
        m.insightFact,
        m.insightReportHeader(insightData.days),
      ),
    );

  /**
   * 会话列表的共用渲染。「状态」页只回答「现在发生了什么」（紧凑、只有清除
   * 按钮），「会话」页管这些会话（多两枚行尾动作）。两处看的是同一批会话，
   * 分成两段 JSX 就会在改状态点 / 消息截断时漏掉一边，而用户看不出区别。
   */
  const renderSessionGroups = (full: boolean) =>
    snapshot.groups.length === 0 ? (
      <div className="section dense">
        <p className="empty">{full ? m.sessionListEmpty : m.emptySessions}</p>
        {!full && (
          <>
            {/* 空态是「第一次用」最可能撞上的地方，所以手册的入口放在这里 ——
                只挂在左栏里等于等人自己去找。 */}
            <div className="row">
              <span>{m.guideEntry}</span>
              <button type="button" className="btn" onClick={() => setTab("guide")}>
                {m.tabGuide}
              </button>
            </div>
            {/* 还没接上任何东西的时候，「先看一遍」比「先读一遍」门槛低。 */}
            <div className="row">
              <span className="muted-text">{m.demoCtaHint}</span>
              <button type="button" className="btn" onClick={() => setTab("demo")}>
                {m.demoCta}
              </button>
            </div>
          </>
        )}
      </div>
    ) : (
      snapshot.groups.map((group) => {
        const hidden = settings.hidden_groups.includes(group.name);
        const label = labelOf(group, settings.group_meta, labelPrefOf(settings));
        return (
          <div className="group" key={group.name} data-hidden={hidden}>
            <div className="group-head" data-state={group.aggregate}>
              <span className="state-dot" />
              <span className="group-name" title={group.name}>
                {label}
              </span>
              {/* 显示名和原始组名不一样时就把原始组名也标出来 —— 用户得知道
                  它对应的是哪一路上报，否则灯上那个名字到底是谁就说不清了。
                  两种情况下会不一样：用户自己改过名，或者这是按会话分组
                  自动起的默认名（原始名是个会话 id）。 */}
              {label !== group.name && (
                <span className="group-raw" title={group.name}>
                  {group.name}
                </span>
              )}
              <span className="group-meta">
                {signalLabel(lang, group.aggregate)} · {m.sessions(group.sessions.length)}
              </span>
            </div>
            <ul className="sessions">
              {group.sessions.map((session) => (
                <li key={session.id} className="session" data-state={session.state}>
                  <span className="state-dot" />
                  {/* 窄面板里挤成一行会把 id 压没，所以状态/来源单独放上行 */}
                  <div className="session-body">
                    <div className="session-line">
                      {/* 有会话标题就显示标题：同目录开多个会话时，一串 UUID 谁也
                          认不出。id 仍在悬停提示和右侧复制按钮里。 */}
                      <span
                        className={`id${session.name ? "" : " mono"}`}
                        title={session.name ? `${session.name} — ${session.id}` : session.id}
                      >
                        {session.name || session.id}
                      </span>
                      <span className="meta">
                        {signalLabel(lang, session.state)}
                        {session.agent ? ` · ${session.agent}` : ""}
                        {session.machine ? ` · ${session.machine}` : ""}
                      </span>
                    </div>
                    {session.message && <div className="message">{session.message}</div>}
                  </div>
                  {full && (
                    <>
                      {/* 重要会话：只让这几条的通知常驻（在「提醒 → 重要告警
                          常驻」打开时）。空名单是升级兼容的「全部常驻」，一旦
                          勾了任意一条就收窄到名单里的会话。按钮只在会话页出现，
                          状态页保持紧凑。 */}
                      <button
                        type="button"
                        className={
                          settings.persistent_sessions.includes(session.id)
                            ? "btn btn-tiny session-action is-important"
                            : "btn btn-tiny session-action"
                        }
                        title={
                          settings.persistent_sessions.includes(session.id)
                            ? m.sessionUnmarkImportant
                            : m.sessionMarkImportant
                        }
                        aria-label={
                          settings.persistent_sessions.includes(session.id)
                            ? m.sessionUnmarkImportant
                            : m.sessionMarkImportant
                        }
                        aria-pressed={settings.persistent_sessions.includes(session.id)}
                        onClick={() => {
                          const current = settings.persistent_sessions;
                          const next = current.includes(session.id)
                            ? current.filter((id) => id !== session.id)
                            : [...current, session.id];
                          patch({ persistent_sessions: next });
                        }}
                      >
                        <Icon name="bell" size={12} />
                      </button>
                      <button
                        type="button"
                        className="btn btn-tiny session-action"
                        title={
                          copied === `session:${session.id}`
                            ? m.sessionCopied
                            : m.sessionCopyId
                        }
                        aria-label={m.sessionCopyId}
                        onClick={() => copy(`session:${session.id}`, session.id)}
                      >
                        <Icon name="copy" size={12} />
                      </button>
                      {/* 远程会话的 cwd 在对端机器上，在本机打开只会指向一个碰巧
                          同名的目录（或者什么都不打开）—— 和收件箱里那条
                          「跳转到终端」用同一个判据。 */}
                      {session.cwd && !session.machine && (
                        <button
                          type="button"
                          className="btn btn-tiny session-action"
                          title={m.sessionOpenDir}
                          aria-label={m.sessionOpenDir}
                          onClick={() => {
                            setError(null);
                            invoke("open_session_dir", { path: session.cwd }).catch(reported);
                          }}
                        >
                          <Icon name="external" size={12} />
                        </button>
                      )}
                    </>
                  )}
                  {/* 会话粒度的清除。比牌上那枚细一档：一组里跑着三个会话、
                      卡住一个时，不必把另外两个也清掉。 */}
                  <button
                    type="button"
                    className="btn btn-tiny session-clear"
                    title={m.clearSessionHint}
                    onClick={() => clearSession(session.id)}
                  >
                    ×
                  </button>
                </li>
              ))}
            </ul>
          </div>
        );
      })
    );

  /**
   * 「各组的显示」整节。原先在「分组」页，随会话管理一起搬到「会话」页 ——
   * 改名的右键菜单也跟着改了落点（menu.rs 的 RENAME）。两页各放一份会让
   * 置顶 / 隐藏 / 静音的判据分叉，所以只留这一个渲染函数。
   */
  const renderGroupDisplay = () => (
    <div className="section dense">
      <div className="section-title">{m.groupDisplayTitle}</div>
      {knownGroups.length === 0 ? (
        <p className="muted-text">{m.groupDisplayEmpty}</p>
      ) : (
        <>
          {(settings.hidden_groups.length > 0 || settings.muted_groups.length > 0) && (
            <div className="row hidden-summary">
              <span className="muted-text">
                {settings.hidden_groups.length > 0 &&
                  m.hiddenOnLamp(settings.hidden_groups.length)}
                {settings.hidden_groups.length > 0 &&
                  settings.muted_groups.length > 0 &&
                  " · "}
                {settings.muted_groups.length > 0 &&
                  m.mutedGroups(settings.muted_groups.length)}
              </span>
              <button
                type="button"
                className="btn btn-tiny"
                onClick={() => patch({ hidden_groups: [], muted_groups: [] })}
              >
                {m.restoreAll}
              </button>
            </div>
          )}

          {knownGroups.map((name) => {
            const meta = settings.group_meta[name];
            // 这一组在灯上实际会显示成什么 —— 用户得先看见它，才知道自己在改什么
            const label = meta?.name ?? defaultLabels.get(name) ?? name;
            return (
              <div className="group" key={name}>
                <div className="group-head">
                  <span className="group-name" title={name}>
                    {label}
                  </span>
                  {/* 显示名和原始组名不一样时就把原始组名标出来，理由同状态页 */}
                  {label !== name && (
                    <span className="group-raw" title={name}>
                      {name}
                    </span>
                  )}
                </div>
                <div className="group-edit">
                  <input
                    className="input input-tiny"
                    spellCheck={false}
                    placeholder={m.displayNamePlaceholder(label)}
                    value={
                      nameDraft?.group === name
                        ? nameDraft.value
                        : (meta?.name ?? "")
                    }
                    /* 聚焦时把**此刻显示的名字**填进框里。它就在右边的灰色
                       占位里明摆着，不填的话用户得照着它重敲一遍。填进来的
                       这个值同时充当「动没动过」的判据（`nameChanged`）。 */
                    onFocus={() =>
                      setNameDraft((draft) =>
                        draft?.group === name
                          ? draft
                          : { group: name, value: label, seed: label },
                      )
                    }
                    onChange={(event) =>
                      setNameDraft((draft) => ({
                        group: name,
                        value: event.target.value,
                        seed: draft?.group === name ? draft.seed : label,
                      }))
                    }
                    onBlur={commitNameDraft}
                    onKeyDown={(event) => {
                      if (event.key === "Enter") event.currentTarget.blur();
                    }}
                  />
                  <label className="pin" title={m.pinHint}>
                    <span className="muted-text">{m.pin}</span>
                    <Switch on={meta?.order != null} onChange={(on) => setPinned(name, on)} />
                  </label>
                  {/* 「隐藏」和「静音」各是一个开关 —— 原先它们在状态页上是
                      两个「点一下恢复」的徽标加一个「静音」按钮，三种控件
                      表达两个布尔量。 */}
                  <label className="pin" title={m.hiddenBadgeHint}>
                    <span className="muted-text">{m.hidden}</span>
                    <Switch
                      on={settings.hidden_groups.includes(name)}
                      onChange={(on) => setHidden(name, on)}
                    />
                  </label>
                  <label className="pin" title={m.muteHint}>
                    <span className="muted-text">{m.muted}</span>
                    <Switch
                      on={settings.muted_groups.includes(name)}
                      onChange={(on) => setMuted(name, on)}
                    />
                  </label>
                </div>
              </div>
            );
          })}
        </>
      )}
    </div>
  );

  // 清空全部是**两段式**：第一下只翻到确认，第二下才真清。一屏几十行里
  // 混着「× 清单个」，紧挨着的「清空全部」若一点就执行，误触的代价太大。
  const [clearAllArmed, setClearAllArmed] = useState(false);
  const [clearAllNotice, setClearAllNotice] = useState("");
  useEffect(() => {
    setClearAllArmed(false);
    setClearAllNotice("");
  }, [tab]);

  // 退出也是两段式（2026-11-20）：它和「暂停监控」只隔一条细线，误点一次就
  // 中断所有灯。第一下只翻文案，第二下才真退；4 秒后自己复位，不会一直停在
  // 确认态吓人。和 clearAllArmed 同一个模式，不另起一套交互。
  const [quitArmed, setQuitArmed] = useState(false);
  useEffect(() => {
    if (!quitArmed) return;
    const timer = window.setTimeout(() => setQuitArmed(false), 4000);
    return () => window.clearTimeout(timer);
  }, [quitArmed]);

  // 彻底卸载是三段式：先看清单 → 确认 → 再确认。它和「退出」隔着一整份数据，
  // 误点的代价不可恢复，所以比退出多一道。每一步都留在界面上，直到用户取消
  // 或卸载完成，不用 4 秒自动复位把它收掉（那反而让人以为自己没点过）。
  interface UninstallPreviewData {
    data_dir: string;
    entries: string[];
    hooks: string[];
    autostart: boolean;
  }
  interface UninstallReportData {
    hooks_removed: string[];
    hooks_failed: [string, string][];
    autostart_off: boolean;
    data_dir_removed: boolean;
    data_dir: string;
  }
  const [uninstallStage, setUninstallStage] = useState<
    "closed" | "preview" | "confirm" | "working" | "done"
  >("closed");
  const [uninstallPreview, setUninstallPreview] =
    useState<UninstallPreviewData | null>(null);
  const [uninstallReport, setUninstallReport] =
    useState<UninstallReportData | null>(null);
  const [uninstallFailure, setUninstallFailure] = useState("");

  const openUninstall = () => {
    setError(null);
    setUninstallFailure("");
    setUninstallReport(null);
    setUninstallStage("working");
    void invoke<UninstallPreviewData>("uninstall_preview")
      .then((preview) => {
        setUninstallPreview(preview);
        setUninstallStage("preview");
      })
      .catch((err) => {
        setUninstallFailure(String(err));
        setUninstallStage("closed");
        reported(err);
      });
  };

  const runUninstall = () => {
    setUninstallStage("working");
    void invoke<UninstallReportData>("uninstall_app")
      .then((report) => {
        setUninstallReport(report);
        setUninstallStage("done");
      })
      .catch((err) => {
        setUninstallFailure(String(err));
        setUninstallStage("preview");
        reported(err);
      });
  };

  // 每个页签的内容。写成函数而不是子组件，是为了免去把十几个 prop 一路传下去。
  const page = () => {
    switch (tab) {
      case "history":
        return (
          <>
            <PageHeader title={m.tabHistory} hint={m.pageHint.history} />

            {/* 「今日各状态时长」从全局顶部搬来这一页：它是回顾数据，不该在
                每页都占一行（见 docs/settings-redesign-plan.md 4.2）。 */}
            {stats.length > 0 && (
              <p className="stats">
                {m.today}{" "}
                {stats
                  .map((row) => `${row.label} ${formatDuration(row.seconds)}`)
                  .join(" · ")}
              </p>
            )}

            {/* 先给一句「今天发生了什么」，再让人去翻条形图和审批流水。
                两张表都在，但回来的人第一眼要的不是表。 */}
            <DigestCard
              m={m}
              facts={digestFacts}
              onCopy={copyDigest}
              copied={copied === "digest"}
            />

            <InsightCard
              m={m}
              facts={insightFacts}
              failed={insightData.failed}
              truncated={insightData.truncated}
              onCopy={copyInsights}
              onRefresh={refreshInsights}
              copied={copied === "insights"}
            />

            <div className="section dense">
              <div className="row">
                <span>{m.historyTitle}</span>
                <button type="button" className="btn btn-tiny" onClick={refreshHistory}>
                  {m.diagRefresh}
                </button>
              </div>
              <p className="hint">{m.historyHint}</p>
              {historyDays.length === 0 ? (
                <p className="empty">{m.historyEmpty}</p>
              ) : (
                <HistoryList days={historyDays} m={m} />
              )}
            </div>

            {/* 审批记录（A1）：和时长统计同页 —— 都是「过去发生了什么」 */}
            <div className="section dense">
              <div className="row">
                <span>{m.approvalLogTitle}</span>
                <button
                  type="button"
                  className="btn btn-tiny"
                  onClick={refreshApprovalLog}
                >
                  {m.diagRefresh}
                </button>
              </div>
              <p className="hint">{m.approvalLogHint}</p>
              {approvalLog.length === 0 ? (
                <p className="empty">{m.approvalLogEmpty}</p>
              ) : (
                <ApprovalLogList records={approvalLog} m={m} />
              )}
            </div>
          </>
        );

      case "status":
        return (
          <>
            <PageHeader title={m.tabStatus} hint={m.pageHint.status} />
            <TimelineStrip segments={timeline} m={m} lang={lang} />

            {/* 这一页只回答「现在发生了什么」。改显示名、置顶、隐藏、静音这些都是
                **写入偏好**，和这里只读的实时状态刷新频率、心智模型都不同 ——
                它们搬去了「会话」页。会话列表本身仍留在这里一眼可读，管理动作
                （复制 / 打开目录 / 清空全部）才去那一页。 */}
            {renderSessionGroups(false)}

            {/* 最近消息：灯上只有每个会话**当前**那条，这一节回答「刚才发生了什么」。
                放在最后 —— 它是回顾，不如上面的实时状态要紧。 */}
            <div className="section dense">
              <div className="section-title">{m.feedTitle}</div>
              {feed.length === 0 ? (
                <p className="muted-text">{m.feedEmpty}</p>
              ) : (
                <ul className="feed">
                  {feed.slice(0, FEED_LIMIT).map((entry, index) => (
                    <li className="feed-item" key={`${entry.at_ms}-${index}`}>
                      <span className="state-dot" data-state={entry.state} />
                      <div className="feed-body">
                        <div className="feed-line">
                          <span className="muted-text">{formatAge(entry.at_ms, now)}</span>
                          <span className="muted-text">{entry.group}</span>
                          <span className="feed-session mono">{entry.session}</span>
                        </div>
                        <div className="feed-message">{entry.message}</div>
                      </div>
                    </li>
                  ))}
                </ul>
              )}
            </div>
          </>
        );

      // 「灯怎么动」——这些是**行为**，不是外观：安静模式怎么压暗、拖到边上吸不吸、
      // 鼠标能不能点到它、它在别的窗口上面还是下面、托盘图标跟不跟状态走。
      //
      // 它们原先一半在「外观」、一半在「系统」，而「安静模式」和「点击穿透」是同层
      // 概念（都决定鼠标碰到灯时发生什么）却被拆到两页 —— 想找「点击穿透」的人不会
      // 想到去「系统」里翻。
      case "behavior":
        return (
          <>
            <PageHeader title={m.tabBehavior} hint={m.pageHint.behavior} />
            {/* 静默超时：用户最先抱怨的两件事 —— 完成后很快消失、长任务被误判
                成沉默 —— 都在这里。完整表在「外观 → 逐个状态覆盖」，这里只放
                最常用的三项，免得这一页也变成第二张十行表。 */}
            <div className="section-title">{m.silenceTimeouts}</div>
            <p className="hint">{m.silenceTimeoutsHint}</p>
            {TTL_SHORTCUT_STATES.map((state) => {
              const style = settings.styles[state] ?? {};
              const ttl = style.ttl_ms == null ? "" : String(style.ttl_ms);
              const extra =
                ttl !== "" && !TTL_CHOICES_MS.includes(Number(ttl)) ? ttl : null;
              const builtin = ttlDefaults[state];
              const followLabel =
                builtin == null
                  ? m.follow
                  : `${m.follow} ${formatDuration(builtin / 1000)}`;
              const label =
                state === "done"
                  ? m.ttlDone
                  : state === "working"
                    ? m.ttlWorking
                    : m.ttlThinking;
              return (
                <Row
                  key={state}
                  label={label}
                  onReset={
                    style.ttl_ms == null
                      ? undefined
                      : () => patch(stylePatch(settings, state, { ttl_ms: null }))
                  }
                >
                  <select
                    className="select"
                    value={ttl}
                    onChange={(event) =>
                      patch(
                        stylePatch(settings, state, {
                          ttl_ms:
                            event.target.value === ""
                              ? null
                              : Number(event.target.value),
                        }),
                      )
                    }
                  >
                    <option value="">{followLabel}</option>
                    {TTL_CHOICES_MS.map((ms) => (
                      <option key={ms} value={String(ms)}>
                        {formatDuration(ms / 1000)}
                      </option>
                    ))}
                    {extra && (
                      <option value={extra}>{formatDuration(Number(extra) / 1000)}</option>
                    )}
                  </select>
                </Row>
              );
            })}
            <p className="hint">{m.silenceTimeoutsMore}</p>

            {/* ---- 完成回执 --------------------------------------------------------
                和上面的静默超时是两件事：那个管「牌在灯上待多久」，这个管「牌消失
                之后还留不留痕」。不合并 —— 调大 done 的 TTL 会让绿牌赖着不走，
                而回执只是角落一枚点，两者该能独立选择。 */}
            <div className="section-title">{m.finishedMark}</div>
            <p className="hint">{m.finishedMarkHint}</p>
            <Row label={m.finishedMark}>
              <Switch
                on={settings.finished_mark}
                onChange={(on) => patch({ finished_mark: on })}
              />
            </Row>
            {settings.finished_mark && (
              <Row label={m.finishedTtl}>
                <select
                  className="select"
                  value={String(settings.finished_ttl_hours)}
                  onChange={(event) =>
                    patch({ finished_ttl_hours: Number(event.target.value) })
                  }
                >
                  {[1, 6, 12, 24, 72, 168, 720].map((hours) => (
                    <option key={hours} value={String(hours)}>
                      {m.finishedTtlHours(hours)}
                    </option>
                  ))}
                </select>
              </Row>
            )}

            {/* ---- 六个灯位什么时候亮 --------------------------------------------
                和「外观」页那六行是**同一批槽**：那边管画法，这边管触发，两处都写进
                `sign_lights[id]`。拆开是刻意的 —— 想调「平时别亮、要我批准时上边
                亮」的人不该去外观页里翻，而只想换个颜色的人也不该被触发条件拦住。

                0.6.4 只有「边灯 / 角灯」两个下拉：上下边永远一样、四角共用一个
                gate，用户说的「整合在一起了，不好个性化设置」正是这个。现在六行
                各存一份 trigger，但**共用同一张九档表**（`lightOn` 只有一份判定）。
                九档塞不进 seg，所以沿用 `.select-wide` 那套扁平下拉。
                **放在静默超时之后、窗口交互之前**：上一轮「外观里无法设置和查看」
                的教训是藏太深，这一节不能沉到页尾。 */}
            <div className="section-title">{m.lightBehavior}</div>
            <p className="hint"><RichText text={m.lightBehaviorHint} /></p>
            {SLOT_IDS.map((id) => (
              <Row
                key={id}
                label={slotLabel(id, m)}
                onReset={resetSlotFor(settings, id, "trigger", patch)}
              >
                <select
                  className="select select-wide"
                  value={settings.sign_lights[id].trigger}
                  onChange={(event) =>
                    patch({
                      sign_lights: withLightSlot(settings.sign_lights, id, {
                        trigger: event.target.value,
                      }),
                    })
                  }
                >
                  {triggerChoices.map((choice) => (
                    <option key={choice.value} value={choice.value}>
                      {choice.label}
                    </option>
                  ))}
                </select>
              </Row>
            ))}
            {triggerUsesState && (
              <Row
                label={m.triggerStatePick}
                onReset={resetFor(settings, "sign_trigger_state", patch)}
              >
                <select
                  className="select select-wide"
                  value={settings.sign_trigger_state}
                  onChange={(event) =>
                    patch({ sign_trigger_state: event.target.value as SignalState })
                  }
                >
                  {SIGNALS.map((state) => (
                    <option key={state} value={state}>
                      {signalLabel(lang, state)}
                    </option>
                  ))}
                </select>
              </Row>
            )}
            {triggerUsesSchedule && (
              <Row
                label={m.triggerSchedule}
                onReset={
                  settings.sign_trigger_from !== DEFAULTS.sign_trigger_from ||
                  settings.sign_trigger_to !== DEFAULTS.sign_trigger_to
                    ? () =>
                        patch({
                          sign_trigger_from: DEFAULTS.sign_trigger_from,
                          sign_trigger_to: DEFAULTS.sign_trigger_to,
                        })
                    : undefined
                }
              >
                <div className="time-range">
                  <span className="muted-text">{m.triggerScheduleFrom}</span>
                  <input
                    type="time"
                    className="input input-time"
                    value={minutesToClock(settings.sign_trigger_from)}
                    onChange={(event) => {
                      const next = clockToMinutes(event.target.value);
                      if (next !== null) patch({ sign_trigger_from: next });
                    }}
                  />
                  <span className="muted-text">{m.triggerScheduleTo}</span>
                  <input
                    type="time"
                    className="input input-time"
                    value={minutesToClock(settings.sign_trigger_to)}
                    onChange={(event) => {
                      const next = clockToMinutes(event.target.value);
                      if (next !== null) patch({ sign_trigger_to: next });
                    }}
                  />
                </div>
              </Row>
            )}
            {(triggerUsesState || triggerUsesSchedule) && (
              <p className="hint">{m.triggerParamsHint}</p>
            )}

            <div className="section-title">{m.behaviorWindowTitle}</div>
            {/* 单击是灯上最便宜的手势。v0.5.0 把它给了折叠，收件箱被挤进
                「长按 → 圆环 → 点图标」三步；这里让用户自己把主操作换回来。
                沿用页里其它单选的 seg（浅灰底 + 正文字色 + 500 字重），不另起一套。 */}
            <Row label={m.clickAction} onReset={resetFor(settings, "click_action", patch)}>
              <div className="seg">
                {(["collapse", "inbox", "none"] as const).map((action) => (
                  <button
                    key={action}
                    type="button"
                    data-active={settings.click_action === action}
                    onClick={() => patch({ click_action: action })}
                  >
                    {m.clickActionLabels[action]}
                  </button>
                ))}
              </div>
            </Row>
            <p className="hint">{m.clickActionHint}</p>
            {settings.click_action === "none" && (
              <p className="hint">{m.clickActionNoneHint}</p>
            )}
            <Row label={m.quietMode} onReset={resetFor(settings, "quiet", patch)}>
              <Switch on={settings.quiet} onChange={(on) => patch({ quiet: on })} />
            </Row>
            <Row
              label={m.snapToEdge}
              hint={m.snapToEdgeHint}
              onReset={resetFor(settings, "snap_to_edge", patch)}
            >
              <Switch on={settings.snap_to_edge} onChange={(on) => patch({ snap_to_edge: on })} />
            </Row>
            <Row label={m.clickThrough}>
              <Switch
                on={toggles.pass_through}
                onChange={(on) => {
                  setError(null);
                  setPassThrough(on).catch(reported);
                }}
              />
            </Row>
            <Row label={m.alwaysOnTop} onReset={resetFor(settings, "always_on_top", patch)}>
              <Switch
                on={settings.always_on_top}
                onChange={(on) => patch({ always_on_top: on })}
              />
            </Row>
            <Row label={m.trayFollowsState} onReset={resetFor(settings, "tray_follows_state", patch)}>
              <Switch
                on={settings.tray_follows_state}
                onChange={(on) => patch({ tray_follows_state: on })}
              />
            </Row>

          </>
        );

      case "look":
        return (
          <>
            <PageHeader title={m.tabLook} hint={m.pageHint.look} />
            {/* 唯一的预览区常驻在三个子页之上：无论调「有多大」「怎么画」还是
                「边和角上放什么灯」，改的都是它。展开与折叠两种形态都画在这里，
                不再一张在页顶、一张夹在「基础」子页的设置项中间。
                **说明在上、切换条紧贴在下**，中间不再有第二行文字：用户要的就是
                「一块预览，下面直接是设置的按钮」。 */}
            <div className="section-title">{m.previewTitle}</div>
            <p className="hint">{m.previewHint}</p>
            <LookPreview settings={settings} />

            {/* 三个子页是这一页的**入口**，就贴在预览下面：预览之上没有任何控件，
                所以它是第一屏里第一个能点的地方。0.6.6 之前它夹在「边框光」那六行
                之后，长得又是一排 12.5px 的透明文字 —— 用户原话「明明是大的功能
                切换，但这里就是普通的按钮，很容易忽略掉」。
                三个子页各自回答一个问题：多大、什么形态（基础）；牌怎么画（质感）；
                边和角上的灯（边框光）。标签用各自的节标题，点上去和页里的标题是
                同一个词，不用猜。 */}
            <LocalTabs
              label={m.tabLook}
              value={lookSub}
              onChange={setLookSub}
              items={[
                { id: "basic" as const, label: m.lookTabBasic, hint: m.lookTabBasicHint },
                { id: "texture" as const, label: m.lookTabTexture, hint: m.lookTabTextureHint },
                { id: "lights" as const, label: m.frameLight, hint: m.lookTabLightsHint },
              ]}
            />

            {lookSub === "basic" && (
              <LocalPanel id="basic">
                {/* ---- 皮肤 ----------------------------------------------------------
                    放在「基础」页最上面：一次改十一项，是这一页「动作最大」的一
                    下，也是所有细调的起点 —— 先挑一套，再进另外两页改。它横跨三页
                    的内容（大小 / 圆角 / 描边 / 牌底 / 字号 / 六灯位的画法与触发），
                    所以只能挂在其中一页；挂「基础」是因为「换一套样子」本来就是这
                    一页的主语。和下面那四套「外观预设」不是一回事：预设只管大小 /
                    透明度 / 显示哪几段。换肤会覆盖六个灯位的触发条件 —— 这句写在
                    文案里，不让它变成一次静默覆盖。 */}
                <div className="section-title">{m.skinTitle}</div>
                <p className="hint"><RichText text={m.skinHint} /></p>
                <div className="seg">
                  {skinChoices.map((skin) => (
                    <button
                      key={skin.id}
                      type="button"
                      title={skin.hint}
                      data-active={isActiveSkin(skin, settings)}
                      onClick={() => patch(skin.apply)}
                    >
                      {skin.label}
                    </button>
                  ))}
                </div>

                <Row label={m.presets}>
                  {/* 同上：一组里选一个，所以是 seg 不是 chip。 */}
                  <div className="seg">
                    {presets(m).map((preset) => (
                      <button
                        key={preset.id}
                        type="button"
                        title={preset.hint}
                        data-active={isActivePreset(preset, settings)}
                        onClick={() => patch(preset.apply)}
                      >
                        {preset.label}
                      </button>
                    ))}
                  </div>
                </Row>
                <Row
                  label={m.form}
                  hint={m.formHint}
                  onReset={resetFor(settings, "collapsed", patch)}
                >
                  <div className="seg">
                    <button
                      type="button"
                      data-active={!settings.collapsed}
                      onClick={() => patch({ collapsed: false })}
                    >
                      {m.expanded}
                    </button>
                    <button
                      type="button"
                      data-active={settings.collapsed}
                      onClick={() => patch({ collapsed: true })}
                    >
                      {m.singleLight}
                    </button>
                  </div>
                </Row>
                {/* 折叠态的两个旋钮。**和「形态」并排成一组三行**：它们只在
                    「一颗灯」下有作用，放在紧挨着的下一行才不会被当成另一类
                    设置。都是单选，所以沿用平整的 `.seg`，不另起一套控件。
                    两个字段互不覆盖 —— 选了横排也照样能带文字（横排会变成
                    一整条窄板），用户不用猜哪个开关会悄悄改掉另一个。 */}
                <Row
                  label={m.foldAxis}
                  hint={m.foldAxisHint}
                  onReset={resetFor(settings, "fold_axis", patch)}
                >
                  <div className="seg">
                    <button
                      type="button"
                      data-active={settings.fold_axis === "vertical"}
                      onClick={() => patch({ fold_axis: "vertical" })}
                    >
                      {m.foldVertical}
                    </button>
                    <button
                      type="button"
                      data-active={settings.fold_axis === "horizontal"}
                      onClick={() => patch({ fold_axis: "horizontal" })}
                    >
                      {m.foldHorizontal}
                    </button>
                  </div>
                </Row>
                <Row
                  label={m.foldLabel}
                  hint={m.foldLabelHint}
                  onReset={resetFor(settings, "fold_label", patch)}
                >
                  <div className="seg">
                    {([
                      ["none", m.foldNone],
                      ["name", m.foldName],
                      ["index", m.foldIndex],
                      ["state", m.foldState],
                    ] as const).map(([value, label]) => (
                      <button
                        key={value}
                        type="button"
                        data-active={settings.fold_label === value}
                        onClick={() => patch({ fold_label: value })}
                      >
                        {label}
                      </button>
                    ))}
                  </div>
                </Row>
                {/* 「折叠后」的样机在页顶那块统一预览区里（见 `LookPreview`），
                    **跟着当前形态走**：形态是「单灯」时那三行就画在预览里，
                    展开时画的则是牌。所以这两行只在折叠态下能在预览里看到效果 ——
                    说明文案里写明了「切到单灯再看」。这里不再插第二张图：它原先
                    正好把「折叠内容」和「有多大」两行设置从中间截断。 */}
                <Row label={m.size} onReset={resetFor(settings, "size", patch)}>
                  <div className="seg">
                    {sizes.map((size) => (
                      <button
                        key={size.value}
                        type="button"
                        data-active={settings.size === size.value}
                        onClick={() => patch({ size: size.value })}
                      >
                        {size.label}
                      </button>
                    ))}
                  </div>
                </Row>
                {/* 灯牌上限紧跟「大小」：两者都在回答「这盏灯占多少地方」。
                    选项就是数字本身（1..8），沿用 seg 的浅灰底选中态，不加装饰。
                    Rust 的 `Settings::max_signs` 读同一个值算窗口几何。 */}
                <Row
                  label={m.maxSigns}
                  hint={m.maxSignsHint}
                  onReset={resetFor(settings, "max_signs", patch)}
                >
                  <div className="seg">
                    {[4, 5, 6, 7, 8].map((n) => (
                      <button
                        key={n}
                        type="button"
                        data-active={settings.max_signs === n}
                        onClick={() => patch({ max_signs: n })}
                      >
                        {n}
                      </button>
                    ))}
                  </div>
                </Row>
                <Row
                  label={m.shape}
                  hint={m.lookHint}
                  onReset={resetFor(settings, "shape", patch)}
                >
                  <div className="seg">
                    {shapes.map((shape) => (
                      <button
                        key={shape.value}
                        type="button"
                        data-active={settings.shape === shape.value}
                        onClick={() => patch({ shape: shape.value })}
                      >
                        {shape.label}
                      </button>
                    ))}
                  </div>
                </Row>
                {/* 配色方案和形状、节奏倍率是一类东西：都是「没被逐个状态覆盖时用哪个」。
                    所以放这一页，逐状态的覆盖在「灯效」页。 */}
                <Row label={m.palette} onReset={resetFor(settings, "palette", patch)}>
                  <div className="seg">
                    {palettes.map((palette) => (
                      <button
                        key={palette.value}
                        type="button"
                        data-active={settings.palette === palette.value}
                        onClick={() => patch({ palette: palette.value })}
                      >
                        {palette.label}
                      </button>
                    ))}
                  </div>
                </Row>
                <Row
                  label={m.signOpacity}
                  hint={m.signOpacityHint}
                  onReset={resetFor(settings, "sign_opacity", patch)}
                >
                  <Slider
                    value={settings.sign_opacity}
                    min={SIGN_OPACITY_MIN}
                    max={100}
                    onChange={(sign_opacity) => patch({ sign_opacity })}
                    format={(value) => `${value}%`}
                  />
                </Row>
                {/* 长宽倍率：只放大 / 缩小**展开态**的牌本身（字号、点径、间距仍由
                    「大小」决定）。窗口尺寸照旧按内容算，所以这两个滑杆不会把窗口
                    拖成一块空白。折叠态是一排正方形点，不受影响。 */}
                <Row label={m.signWidth} onReset={resetFor(settings, "sign_w_mult", patch)}>
                  <Slider
                    value={settings.sign_w_mult}
                    min={SIGN_MULT_RANGE.min}
                    max={SIGN_MULT_RANGE.max}
                    step={0.1}
                    onChange={(sign_w_mult) => patch({ sign_w_mult })}
                    format={(value) => `×${value.toFixed(1)}`}
                  />
                </Row>
                <Row label={m.signHeight} onReset={resetFor(settings, "sign_h_mult", patch)}>
                  <Slider
                    value={settings.sign_h_mult}
                    min={SIGN_MULT_RANGE.min}
                    max={SIGN_MULT_RANGE.max}
                    step={0.1}
                    onChange={(sign_h_mult) => patch({ sign_h_mult })}
                    format={(value) => `×${value.toFixed(1)}`}
                  />
                </Row>
                {/* 间距放在两个倍率下面，因为它们是一类东西：都在改牌本身的几何。
                    区别是这一项**会改窗口高度**（牌竖着叠），所以只能给三档 ——
                    Rust 的 `SignGap` 也只认三个倍率，两边必须同一个数。 */}
                <Row
                  label={m.signGap}
                  hint={m.signGapHint}
                  onReset={resetFor(settings, "sign_gap", patch)}
                >
                  <div className="seg">
                    {gapChoices.map((choice) => (
                      <button
                        key={choice.value}
                        type="button"
                        data-active={settings.sign_gap === choice.value}
                        onClick={() => patch({ sign_gap: choice.value })}
                      >
                        {choice.label}
                      </button>
                    ))}
                  </div>
                </Row>
                <Row label={m.blinkSpeed} onReset={resetFor(settings, "blink_speed", patch)}>
                  <Slider
                    value={settings.blink_speed}
                    min={BLINK_RANGE.min}
                    max={BLINK_RANGE.max}
                    onChange={(blink_speed) => patch({ blink_speed })}
                    format={(value) => `${value}%`}
                  />
                </Row>
                {/* 动效是「怎么动」的总闸，和闪烁节奏同一层，放在节奏下面：改完节奏
                    立刻能换一档看得出两者是同步的。0.6.5 从「开 / 关」换成下拉：
                    「柔光呼吸」就是原来开着的样子，「关闭」连 motion 弹簧都不挂。
                    0.6.13 末尾三档换成「灯珠的闪法」，和上面几档同一张表里互斥 ——
                    两轴会拼出「扫光 + 心跳」。各档各有自己的 CSS（见 lamp.css）。 */}
                <Row
                  label={m.effect}
                  hint={m.effectHint}
                  onReset={resetFor(settings, "effect", patch)}
                >
                  <select
                    className="select select-wide"
                    value={settings.effect}
                    onChange={(event) =>
                      patch({ effect: event.target.value as Effect })
                    }
                  >
                    {effectChoices.map((choice) => (
                      <option key={choice.value} value={choice.value}>
                        {choice.label}
                      </option>
                    ))}
                  </select>
                </Row>
                <Row label={m.onSign} onReset={resetFor(settings, "show", patch)}>
                  <div className="chips chips-tight">
                    {fields.map((field) => (
                      <button
                        key={field.key}
                        type="button"
                        className="chip"
                        data-active={settings.show[field.key]}
                        onClick={() => setField(field.key, !settings.show[field.key])}
                      >
                        {field.label}
                      </button>
                    ))}
                  </div>
                </Row>
                {/* 留言未读**不放进上面那排 chip**：那五个是同一种东西（这块牌上
                    要写哪几段字），而这一项是「灯上要不要多出一格」—— 它改的是
                    窗口几何（来消息时长一行），不是牌的排版。混在 chip 里会让人
                    以为它和「显示时长」一样只是少写一段字。 */}
                <Row
                  label={m.lampMailShow}
                  hint={m.lampMailShowHint}
                  onReset={resetFor(settings, "lamp_show_mail", patch)}
                >
                  <Switch
                    on={settings.lamp_show_mail}
                    onChange={(on) => patch({ lamp_show_mail: on })}
                  />
                </Row>

                {/* ---- 会话标题 ------------------------------------------------------
                    紧挨着「牌上显示」：那一排 chip 决定**有没有名字**，这一节决定
                    **名字里写什么**。默认只显示会话 / 项目名 —— `SignalHub · workbuddy`
                    在固定牌宽里几乎每次都被截成 `SignalHub · w…`，留下的是噪音、
                    切掉的才是区分度。想看智能体名或自己写模板都在这儿，逐组改名
                    仍然优先（见「会话 → 各组的显示」）。 */}
                <div className="section-title">{m.signLabelTitle}</div>
                <p className="hint">{m.signLabelHint}</p>
                <Row
                  label={m.signLabel}
                  onReset={resetFor(settings, "sign_label", patch)}
                >
                  <select
                    className="select select-wide"
                    value={settings.sign_label}
                    onChange={(event) =>
                      patch({ sign_label: event.target.value as SignLabel })
                    }
                  >
                    {labelChoices.map((choice) => (
                      <option key={choice.value} value={choice.value}>
                        {choice.label}
                      </option>
                    ))}
                  </select>
                </Row>
                {settings.sign_label === "custom" && (
                  <Row
                    label={m.labelTemplate}
                    hint={m.labelTemplateHint}
                    onReset={resetFor(settings, "sign_label_template", patch)}
                  >
                    <input
                      className="input"
                      value={settings.sign_label_template}
                      placeholder={m.labelTemplatePlaceholder}
                      maxLength={80}
                      onChange={(event) =>
                        patch({ sign_label_template: event.target.value })
                      }
                    />
                  </Row>
                )}

                {/* 逐状态覆盖和上面的全局项是**两层**：上面是「没被覆盖时用哪个」，
                    这里是「某个状态单独长什么样」。默认收起 —— 十行表和上面那九行
                    不是一个量级，全摊开会把这一页淹掉，而它回答的其实是「外观」的
                    一个子问题。收起时留一行摘要，免得让人以为这里什么都没有。 */}
                <button
                  type="button"
                  className="disclosure"
                  aria-expanded={perStateOpen}
                  onClick={() => setPerStateOpen((open) => !open)}
                >
                  <span className="caret" aria-hidden="true">
                    {perStateOpen ? "▾" : "▸"}
                  </span>
                  <span className="disclosure-title">{m.perStateStyle}</span>
                  <span className="disclosure-note">
                    {perStateCount > 0 ? m.perStateSome(perStateCount) : m.perStateNone}
                  </span>
                </button>
                {perStateOpen && (
                  <PerStateStyles
                    settings={settings}
                    patch={patch}
                    m={m}
                    lang={lang}
                    shapes={shapes}
                    blinkChoices={blinkChoices}
                    ttlDefaults={ttlDefaults}
                  />
                )}
              </LocalPanel>
            )}

            {lookSub === "texture" && (
              <LocalPanel id="texture">
                <p className="hint">{m.textureHint}</p>

                <Row
                  label={m.signRadius}
                  hint={m.signRadiusHint}
                  onReset={resetFor(settings, "sign_radius", patch)}
                >
                  <div className="seg">
                    {radiusChoices.map((choice) => (
                      <button
                        key={choice.value}
                        type="button"
                        data-active={settings.sign_radius === choice.value}
                        onClick={() => patch({ sign_radius: choice.value })}
                      >
                        {choice.label}
                      </button>
                    ))}
                  </div>
                </Row>

                <Row
                  label={m.signBorder}
                  onReset={resetFor(settings, "sign_border", patch)}
                >
                  <div className="seg">
                    {borderChoices.map((choice) => (
                      <button
                        key={choice.value}
                        type="button"
                        data-active={settings.sign_border === choice.value}
                        onClick={() => patch({ sign_border: choice.value })}
                      >
                        {choice.label}
                      </button>
                    ))}
                  </div>
                </Row>

                {/* 牌的**整体轮廓**：和上面「圆角」是两层 —— 圆角只管四个角各弯多少，
                    这里换的是整块牌的外形（胶囊 / 对角圆 / 拱形）。只用 `border-radius`
                    画，绝不能用 `clip-path`（会裁掉四角的小灯）。紧挨圆角放，因为
                    两者改的是同一条边；顺序上先圆角后轮廓，后者是一档更大的改动。 */}
                <Row
                  label={m.outlineTitle}
                  hint={m.outlineHint}
                  onReset={resetFor(settings, "sign_outline", patch)}
                >
                  <div className="seg">
                    {outlineChoices.map((choice) => (
                      <button
                        key={choice.value}
                        type="button"
                        data-active={settings.sign_outline === choice.value}
                        onClick={() => patch({ sign_outline: choice.value })}
                      >
                        {choice.label}
                      </button>
                    ))}
                  </div>
                </Row>

                {/* 六灯位原先挤在这儿（紧跟「描边」），角灯还折叠在本页末尾。
                    现在整节搬到了上面的「边框光」小节 —— 它们画的是牌边那条轨，
                    和圆角 / 描边 / 牌底不是一层东西，混在「质感」里既找不到也说不清。 */}

                <Row
                  label={m.signTint}
                  hint={m.signTintHint}
                  onReset={resetFor(settings, "sign_tint", patch)}
                >
                  <div className="seg">
                    {tintChoices.map((choice) => (
                      <button
                        key={choice.value}
                        type="button"
                        data-active={settings.sign_tint === choice.value}
                        onClick={() => patch({ sign_tint: choice.value })}
                      >
                        {choice.label}
                      </button>
                    ))}
                  </div>
                </Row>

                <Row
                  label={m.signTextSize}
                  onReset={resetFor(settings, "sign_text", patch)}
                >
                  <div className="seg">
                    {textSizeChoices.map((choice) => (
                      <button
                        key={choice.value}
                        type="button"
                        data-active={settings.sign_text === choice.value}
                        onClick={() => patch({ sign_text: choice.value })}
                      >
                        {choice.label}
                      </button>
                    ))}
                  </div>
                </Row>

                {/* 字体紧跟字号：两样都在决定「字长什么样」，一个大小一个字形。 */}
                <Row
                  label={m.signFont}
                  hint={m.signFontHint}
                  onReset={resetFor(settings, "sign_font", patch)}
                >
                  <div className="seg">
                    {fontChoices.map((choice) => (
                      <button
                        key={choice.value}
                        type="button"
                        data-active={settings.sign_font === choice.value}
                        onClick={() => patch({ sign_font: choice.value })}
                      >
                        {choice.label}
                      </button>
                    ))}
                  </div>
                </Row>

                <Row
                  label={m.signEmphasis}
                  hint={m.emphasisHint}
                  onReset={resetFor(settings, "sign_emphasis", patch)}
                >
                  <div className="seg">
                    {emphasisChoices.map((choice) => (
                      <button
                        key={choice.value}
                        type="button"
                        data-active={settings.sign_emphasis === choice.value}
                        onClick={() => patch({ sign_emphasis: choice.value })}
                      >
                        {choice.label}
                      </button>
                    ))}
                  </div>
                </Row>

                {/* 「角灯」也搬走了，理由同上。这一子页现在只管牌面本身的质感。 */}
              </LocalPanel>
            )}

            {/* 「边框光」单列一页，而不是塞回「质感」：0.6.3 把它收在「质感」子页
                末尾，用户的反馈是「外观里无法设置和查看」。现在切换条上就有这个词，
                它是与「基础 / 质感」平级的一页，六行 + 三把尺正好一屏。 */}
            {lookSub === "lights" && (
              <LocalPanel id="lights">
                {/* ---- 六个灯位画成什么样 --------------------------------------------
                    0.6.4 的「一条轨 + 四个角共用一个 gate」让用户没法分别给上下边、
                    四个角挑东西（原话：「整合在一起了，不好个性化设置」）。这一页
                    就是六行常驻的地方：控件与预览里的边、角同屏。
                    不再写一行「边框光」节标题 —— 上面那格切换已经写着这个词了。
                    「什么时候亮」不在这儿，在「行为」页 —— 那是另一类问题。 */}
                <p className="hint">{m.frameLightHint}</p>
                {EDGE_SLOTS.map((pos) => (
                  <Row
                    key={pos}
                    label={slotLabel(pos, m)}
                    onReset={resetSlotFor(settings, pos, "kind", patch)}
                  >
                    {/* 画法 + 闪烁并排：两样都是「这条边画成什么样」，分到两行会让
                        六行变十二行，而它们回答的是同一个问题。 */}
                    <span className="slot-ctl">
                      <select
                        className="select"
                        value={settings.sign_lights[pos].kind}
                        onChange={(event) =>
                          patch({
                            sign_lights: withLightSlot(settings.sign_lights, pos, {
                              kind: event.target.value,
                            }),
                          })
                        }
                      >
                        {edgeChoices.map((choice) => (
                          <option key={choice.value} value={choice.value}>
                            {choice.label}
                          </option>
                        ))}
                      </select>
                      {/* 不亮的那条边没有「闪」这回事，开关直接禁用 —— 打开一个
                          毫无反应的开关，正是这一版要修的那类问题。 */}
                      <Switch
                        on={settings.sign_lights[pos].blink}
                        onChange={(on) =>
                          patch({
                            sign_lights: withLightSlot(settings.sign_lights, pos, {
                              blink: on,
                            }),
                          })
                        }
                        disabled={settings.sign_lights[pos].kind === "off"}
                        label={`${slotLabel(pos, m)} · ${m.slotBlink}`}
                        title={m.slotBlinkHint}
                      />
                    </span>
                  </Row>
                ))}
                {CORNER_SLOTS.map((pos) => (
                  <Row
                    key={pos}
                    label={slotLabel(pos, m)}
                    onReset={resetSlotFor(settings, pos, "kind", patch)}
                  >
                    <span className="slot-ctl">
                      <select
                        className="select"
                        value={settings.sign_lights[pos].kind}
                        onChange={(event) =>
                          patch({
                            sign_lights: withLightSlot(settings.sign_lights, pos, {
                              kind: event.target.value,
                            }),
                          })
                        }
                      >
                        {cornerChoices.map((choice) => (
                          <option key={choice.value} value={choice.value}>
                            {choice.label}
                          </option>
                        ))}
                      </select>
                      <Switch
                        on={settings.sign_lights[pos].blink}
                        onChange={(on) =>
                          patch({
                            sign_lights: withLightSlot(settings.sign_lights, pos, {
                              blink: on,
                            }),
                          })
                        }
                        disabled={settings.sign_lights[pos].kind === "empty"}
                        label={`${slotLabel(pos, m)} · ${m.slotBlink}`}
                        title={m.slotBlinkHint}
                      />
                    </span>
                  </Row>
                ))}
                <p className="hint">{m.slotsHint}</p>

                {/* 三把尺子：刻线高度和四格记号大小**共用一档**，取色和明暗也共用。
                    分开设四行只会让人调出「一条粗线配四颗小芝麻」。 */}
                <Row
                  label={m.lightScale}
                  hint={m.lightScaleHint}
                  onReset={resetFor(settings, "sign_light_scale", patch)}
                >
                  <div className="seg">
                    {scaleChoices.map((choice) => (
                      <button
                        key={choice.value}
                        type="button"
                        data-active={settings.sign_light_scale === choice.value}
                        onClick={() => patch({ sign_light_scale: choice.value })}
                      >
                        {choice.label}
                      </button>
                    ))}
                  </div>
                </Row>

                <Row
                  label={m.lightAlpha}
                  onReset={resetFor(settings, "sign_light_alpha", patch)}
                >
                  <div className="seg">
                    {alphaChoices.map((choice) => (
                      <button
                        key={choice.value}
                        type="button"
                        data-active={settings.sign_light_alpha === choice.value}
                        onClick={() => patch({ sign_light_alpha: choice.value })}
                      >
                        {choice.label}
                      </button>
                    ))}
                  </div>
                </Row>

                <Row
                  label={m.frameColor}
                  hint={m.frameColorHint}
                  onReset={resetFor(settings, "sign_light_color", patch)}
                >
                  <div className="seg">
                    {lightColorChoices.map((choice) => (
                      <button
                        key={choice.value}
                        type="button"
                        data-active={settings.sign_light_color === choice.value}
                        onClick={() => patch({ sign_light_color: choice.value })}
                      >
                        {choice.label}
                      </button>
                    ))}
                  </div>
                </Row>

              </LocalPanel>
            )}
          </>
        );

      // 「会话」页：会话管理 + 各组显示。左栏入口紧挨「状态」—— 看到某条会话
      // 不对劲，下一步就在这里处理它，不必去「灯 → 分组」翻名字和开关。
      case "sessions": {
        const currentCount = snapshot.groups.reduce(
          (sum, group) => sum + group.sessions.length,
          0,
        );
        return (
          <>
            <PageHeader title={m.tabSessions} hint={m.pageHint.sessions} />

            <div className="section section-flush dense">
              <div className="row">
                <span>
                  {m.sessionListTitle} · {m.sessions(currentCount)}
                </span>
                <button
                  type="button"
                  className="btn btn-tiny"
                  disabled={currentCount === 0}
                  onClick={() => {
                    setError(null);
                    if (!clearAllArmed) {
                      setClearAllArmed(true);
                      return;
                    }
                    invoke<number>("clear_all_sessions")
                      .then((removed) => {
                        setClearAllArmed(false);
                        setClearAllNotice(m.sessionClearAllDone(removed));
                        window.setTimeout(() => setClearAllNotice(""), 2500);
                      })
                      .catch(reported);
                  }}
                >
                  {clearAllArmed
                    ? m.sessionClearAllConfirm(currentCount)
                    : m.sessionClearAll}
                </button>
              </div>
              <p className="hint">{clearAllNotice || m.sessionClearAllHint}</p>
            </div>

            {/* 重要会话白名单要能在这里整览和移除：被标记的会话离线后，行尾那枚
                铃铛就跟着消失了，不给一个入口的话用户没法取消一个已经不在的会话。
                空名单是升级兼容的「全部常驻」，这里如实说明。 */}
            {settings.persistent_sessions.length > 0 && (
              <div className="section dense">
                <div className="row">
                  <span>{m.persistentSessionsTitle}</span>
                  <span className="meta">{m.persistentSessionsCount(settings.persistent_sessions.length)}</span>
                </div>
                <p className="hint">{m.persistentSessionsHint}</p>
                <div className="chips chips-tight">
                  {settings.persistent_sessions.map((id) => (
                    <button
                      key={id}
                      type="button"
                      className="chip"
                      title={m.persistentSessionsRemove(id)}
                      aria-label={m.persistentSessionsRemove(id)}
                      onClick={() =>
                        patch({
                          persistent_sessions: settings.persistent_sessions.filter(
                            (item) => item !== id,
                          ),
                        })
                      }
                    >
                      <span className="mono">{id}</span>
                      <span aria-hidden="true">×</span>
                    </button>
                  ))}
                </div>
              </div>
            )}

            {renderSessionGroups(true)}
            {renderGroupDisplay()}
          </>
        );
      }

      case "groups":
        return (
          <>
            <PageHeader title={m.tabGroups} hint={m.pageHint.groups} />
            {/* ---- 怎么分组、怎么摆 ----
                这两项原先挂在「接入」页，理由是「它管的是上报进来之后怎么解读」。
                但**用户找不到它们**：左侧导航明明有一页就叫「分组」，而这两项一个
                决定「有哪些组」、一个决定「这些组摆成几盏灯」，正是这一页的主题；
                「接入」页该回答的是「别人怎么报给我」（端点、token、局域网、智能体）。

                两项都用 `seg` 而不是开关：从「按目录」到「按会话」不是「开 / 关」，
                「一盏灯 / 每组分灯」也不是「开 / 关多灯」，而是换一种摆法 —— 开关
                表达不了「换一种」。

                放在这一页**最上面**：下面那串组会随会话数变长，沉底就等于被埋掉。 */}
            <div className="section section-flush dense">
              <div className="row">
                <span>{m.groupBy}</span>
                <div className="seg">
                  {(["none", "cwd", "session"] as const).map((mode) => (
                    <button
                      key={mode}
                      type="button"
                      data-active={settings.group_by === mode}
                      onClick={() => patch({ group_by: mode })}
                    >
                      {mode === "none"
                        ? m.groupByNone
                        : mode === "cwd"
                          ? m.groupByCwd
                          : m.groupBySession}
                    </button>
                  ))}
                </div>
              </div>
              <p className="hint"><RichText text={m.groupByHint} /></p>

              {/* 和上面那一行挨着，但不是同一件事：上面定「有哪些组」，这一行定
                  「这些组摆成几盏灯」。两句提示里都各写了半句，免得被读成重复项。 */}
              <div className="row">
                <span>{m.lampLayout}</span>
                <div className="seg">
                  <button
                    type="button"
                    data-active={settings.lamp_layout === "single"}
                    onClick={() => patch({ lamp_layout: "single" })}
                  >
                    {m.layoutSingle}
                  </button>
                  <button
                    type="button"
                    data-active={settings.lamp_layout === "per-group"}
                    onClick={() => patch({ lamp_layout: "per-group" })}
                  >
                    {m.layoutPerGroup}
                  </button>
                </div>
              </div>
              <p className="hint">{m.layoutHint}</p>

              {/* 归位是「每组分灯」专属的动作，单灯模式连一行都不该占：那时候
                  根本没有可归的组灯，摆一行灰按钮只会让人去找一个不存在的功能。
                  可见组超过 8 个时会临时回落单灯，这一行仍在 —— Rust 那头会把
                  位置记忆照样清掉，按钮上给「已清空位置」而不是「已归位」。 */}
              {settings.lamp_layout === "per-group" && (
                <>
                  <div className="row">
                    <span>{m.resetLamps}</span>
                    <button
                      type="button"
                      className="btn btn-tiny"
                      onClick={() => {
                        setError(null);
                        invoke<number>("reset_lamp_positions")
                          .then((moved) => {
                            setLampsReset(moved > 0 ? "moved" : "cleared");
                            window.setTimeout(() => setLampsReset(null), 1500);
                          })
                          .catch(reported);
                      }}
                    >
                      {lampsReset === "moved"
                        ? m.resetLampsDone
                        : lampsReset === "cleared"
                          ? m.resetLampsEmpty
                          : m.resetLampsAction}
                    </button>
                  </div>
                  <p className="hint">{m.resetLampsHint}</p>
                </>
              )}
            </div>

            {/* 「各组的显示」（改名 / 置顶 / 隐藏 / 静音）随会话管理一起搬去了
                「会话」页：它是唯一会随会话数变长的一节，留在这一页会把上面
                三项固定控件越推越远。 */}
          </>
        );

      case "alert": {
        // 阈值给一列固定档位而不是滑块：这是个粗选择（「立刻」还是「等一会儿」），
        // 秒级的精调没有意义。配置文件里手写的不在表里的值会补一个选项进来。
        const extraDelay = alertChoices.some((d) => d.value === settings.alert_after_secs)
          ? null
          : settings.alert_after_secs;
        // 预设 3 依赖「会议中」采集器。还没加载出来时先按「能做到」显示（避免
        // 行在眼前跳出来又消失）；加载完发现这台机器没有这个采集器，就不显示 ——
        // 做不到的开关不摆出来。
        const canMeet = !collectors || collectors.some((c) => c.id === "meeting");

        return (
          <>
            <PageHeader title={m.tabAlert} hint={m.pageHint.alert} />
            <Row label={m.notifyWhenNeeded} onReset={resetFor(settings, "notify", patch)}>
              <Switch on={settings.notify} onChange={(on) => patch({ notify: on })} />
            </Row>

            {/* 状态过滤。紧跟在总开关下面 —— 它是同一个问题的第二层（「什么时候弹」
                里的「哪些状态」），和「转发」页那排 chip 是同一套控件、同一套语义。 */}
            {settings.notify && (
              <>
                <Row
                  label={m.notifyWhen}
                  onReset={resetFor(settings, "notify_when", patch)}
                >
                  <div className="chips chips-in-row">
                    {NOTIFY_STATES.map((state) => (
                      <button
                        key={state}
                        type="button"
                        className="chip"
                        data-active={settings.notify_when.includes(state)}
                        onClick={() =>
                          patch({
                            notify_when: settings.notify_when.includes(state)
                              ? settings.notify_when.filter((name) => name !== state)
                              : [...settings.notify_when, state],
                          })
                        }
                      >
                        {m.shortSignal[state]}
                      </button>
                    ))}
                  </div>
                </Row>
                <p className="hint">{m.notifyWhenHint}</p>
              </>
            )}

            <Row label={m.soundWithNotify} onReset={resetFor(settings, "sound", patch)}>
              <Switch on={settings.sound} onChange={(on) => patch({ sound: on })} />
            </Row>

            {/* 留言（Call Me）：**从另一条通路来** —— 不来自任何会话，所以不在
                上面「在哪些状态下提醒」那张表里，却有自己的一行。总开关共用：
                用户把「弹通知」关掉，就是不想被任何东西弹，不该漏掉这一条。
                所以它跟着总开关一起出现 / 消失：关掉时留一个点了不会弹的开关，
                比不显示更让人困惑（判据见 `callme::should_notify_notes`）。 */}
            {settings.notify && (
              <>
                <Row label={m.notifyMail} onReset={resetFor(settings, "notify_mail", patch)}>
                  <Switch
                    on={settings.notify_mail}
                    onChange={(on) => patch({ notify_mail: on })}
                  />
                </Row>
                <p className="hint">{m.notifyMailHint}</p>
              </>
            )}

            {/* 常驻只给「需要你处理」的状态告警。macOS 上系统不让 app 决定
                通知停留方式，不摆一个点了没反应的假开关，只说清楚 + 给入口。 */}
            {os === "macos" ? (
              <>
                <p className="hint">{m.notifyPersistentMac}</p>
                <div className="row-start">
                  <button
                    type="button"
                    className="btn btn-tiny"
                    onClick={() =>
                      invoke("open_notification_settings").catch((err) =>
                        console.error("open_notification_settings 失败", err)
                      )
                    }
                  >
                    {m.openNotificationSettings}
                  </button>
                </div>
              </>
            ) : (
              settings.notify && (
                <>
                  <Row
                    label={m.notifyPersistent}
                    onReset={resetFor(settings, "notify_persistent", patch)}
                  >
                    <Switch
                      on={settings.notify_persistent}
                      onChange={(on) => patch({ notify_persistent: on })}
                    />
                  </Row>
                  <p className="hint">{m.notifyPersistentHint}</p>
                  {os === "windows" && (
                    <div className="row-start">
                      <button
                        type="button"
                        className="btn btn-tiny"
                        onClick={() =>
                          invoke("open_notification_settings").catch((err) =>
                            console.error("open_notification_settings 失败", err)
                          )
                        }
                      >
                        {m.openNotificationSettings}
                      </button>
                    </div>
                  )}
                </>
              )
            )}

            {/* 通知关着的时候不显示权限状态 —— 那时候它不说明任何问题 */}
            {settings.notify && <NotifyPermission m={m} enabled={settings.notify} />}

            <Row label={m.alertAfter} onReset={resetFor(settings, "alert_after_secs", patch)}>
              <select
                className="select"
                title={m.alertAfterHint}
                value={settings.alert_after_secs}
                onChange={(event) =>
                  patch({ alert_after_secs: Number(event.target.value) })
                }
              >
                {alertChoices.map((delay) => (
                  <option key={delay.value} value={delay.value}>
                    {delay.label}
                  </option>
                ))}
                {extraDelay !== null && (
                  <option value={extraDelay}>{m.seconds(extraDelay)}</option>
                )}
              </select>
            </Row>
            <Row label={m.quietHours} onReset={resetFor(settings, "quiet_hours", patch)}>
              <div className="hours">
                <Switch
                  on={settings.quiet_hours.enabled}
                  onChange={(on) =>
                    patch({ quiet_hours: { ...settings.quiet_hours, enabled: on } })
                  }
                />
                <select
                  className="select"
                  disabled={!settings.quiet_hours.enabled}
                  value={settings.quiet_hours.start}
                  onChange={(event) =>
                    patch({
                      quiet_hours: {
                        ...settings.quiet_hours,
                        start: Number(event.target.value),
                      },
                    })
                  }
                >
                  {HOURS.map((hour) => (
                    <option key={hour} value={hour}>
                      {String(hour).padStart(2, "0")}:00
                    </option>
                  ))}
                </select>
                <span className="muted-text">→</span>
                <select
                  className="select"
                  disabled={!settings.quiet_hours.enabled}
                  value={settings.quiet_hours.end}
                  onChange={(event) =>
                    patch({
                      quiet_hours: {
                        ...settings.quiet_hours,
                        end: Number(event.target.value),
                      },
                    })
                  }
                >
                  {HOURS.map((hour) => (
                    <option key={hour} value={hour}>
                      {String(hour).padStart(2, "0")}:00
                    </option>
                  ))}
                </select>
              </div>
            </Row>
            <p className="hint">{m.alertHint}</p>

            {/* B4：三条写死的预设规则。**不是规则编辑器** —— 每条一个开关，
                说明写清楚它什么时候会改变打扰行为。 */}
            <div className="section dense">
              <div className="section-title">{m.rulesTitle}</div>
              <p className="hint">{m.rulesHint}</p>
              <Row
                label={m.ruleStuckPush}
                hint={m.ruleStuckPushHint}
                onReset={resetFor(settings, "rule_stuck_push", patch)}
              >
                <Switch
                  on={settings.rule_stuck_push}
                  onChange={(on) => patch({ rule_stuck_push: on })}
                />
              </Row>
              <Row
                label={m.ruleBusySilence}
                hint={m.ruleBusySilenceHint}
                onReset={resetFor(settings, "rule_busy_silence", patch)}
              >
                <Switch
                  on={settings.rule_busy_silence}
                  onChange={(on) => patch({ rule_busy_silence: on })}
                />
              </Row>
              {canMeet && (
                <Row
                  label={m.ruleMeeting}
                  hint={m.ruleMeetingHint}
                  onReset={resetFor(settings, "rule_meeting", patch)}
                >
                  <Switch
                    on={settings.rule_meeting}
                    onChange={(on) => patch({ rule_meeting: on })}
                  />
                </Row>
              )}
            </div>

            {/* 想去「转发到服务器」的人多半先来提醒页找，给一条通往「通知转发」的路 */}
            <div className="row">
              <span className="muted-text">{m.alertForwardHint}</span>
              <button
                type="button"
                className="btn btn-tiny"
                onClick={() => setTab("hooks")}
              >
                {m.configure}
              </button>
            </div>
          </>
        );
      }

      case "connect": {
        // 已接入的排最前，其次检测到的，最后没检测到的 —— 有用的在上面。
        // 同组内保持后端给的顺序（Array.sort 是稳定的）。
        const agentRank = (agent: AgentStatus) =>
          agent.installed ? 0 : agent.detected ? 1 : 2;
        const sortedAgents = [...agents].sort(
          (a, b) => agentRank(a) - agentRank(b),
        );
        // 「回执」按信号源名字查：上报方给的名字（`claude-code`）和清单里的 id
        // 是同一套拼写。
        const receiptFor = (id: string) => receipts.find((r) => r.agent === id);
        // 收到过上报、但不在上面清单里的信号源，**不能扔掉**：用户自己的脚本、
        // 另一台机器、手写的一条 curl 都在这一类里，而它们恰恰证明上报通道是通的。
        const knownIds = new Set(agents.map((a) => a.id));
        // 非智能体的信号源按**上报方声明**的那一类分两组：系统 / 自定义。见
        // `groupReceipts` —— 判定放在那边是为了能单测，而「是不是我们认识的智能体」
        // 仍由上面那张清单决定。
        const { system: systemSources, custom: otherSources } = groupReceipts(
          receipts,
          knownIds,
        );

        return (
          <>
            <PageHeader title={m.tabConnect} hint={m.pageHint.connect} />
            <LocalTabs
              label={m.tabConnect}
              value={connectSub}
              onChange={setConnectSub}
              items={[
                { id: "agents" as const, label: m.connectTabAgents },
                { id: "sources" as const, label: m.connectTabSources },
                { id: "network" as const, label: m.connectTabNetwork },
              ]}
            />

            {connectSub === "agents" && (
              <LocalPanel id="agents">
                {/* ---- 智能体接入 ----
                    这一页现在只做一件事：把智能体接上。接口速查、状态词表那些「查
                    细节」的内容搬去了「指南」—— 它们是给已经接好的人读的，混在这里
                    会把「点哪个按钮」淹没掉（原来这一页有两倍于可视区的内容）。 */}
                <div className="section dense">
                  <div className="section-title">{m.agentsTitle}</div>
                  <p className="hint"><RichText text={m.agentsHint} /></p>
                  {sortedAgents.map((agent) => {
                    const busy = busyAgent === agent.id;
                    const written = agentChanges[agent.id];
                    const change = written?.change;
                    const receipt = receiptFor(agent.id);
                    // 有 pid 做证据时那句提示会更具体（「它现在跑着的那个进程」），
                    // 没有就退回原理层的那一句。判据在 `predatingPid`（带单测）：
                    // 只能证伪，判不出来就闭嘴。
                    const stalePid = predatingPid(receipt, written?.at ?? 0, now);
                    const status = agent.installed
                      ? m.agentInstalled
                      : agent.detected
                        ? m.agentDetected
                        : m.agentMissing;
                    return (
                      <div className="agent" key={agent.id}>
                        <div className="agent-info">
                          <div className="agent-line">
                            <span className="agent-name">{agent.name}</span>
                            {/* 「自定义」这枚说的是「不在我们维护的清单里」—— 它同时
                                解释了为什么下面没有 HTTP / 审批那两个按钮。 */}
                            {agent.custom && <span className="tag">{m.agentCustom}</span>}
                            <span className="badge" data-on={agent.installed}>
                              {status}
                            </span>
                          </div>
                          {/* 路径就是「要写哪儿」，摆出来这条操作才可信 */}
                          {agent.config && (
                            <span className="agent-config mono">{agent.config}</span>
                          )}
                          {/* DeepSeek Harness 的 hook 靠官方桥接插件触发，我们只写
                              hooks.json。不把这一步说清楚，用户点了「接入」会看到
                              「已接入」却永远没有上报 —— 静默失效最难排查。 */}
                          {agent.id === "deepseek-harness" && (
                            <p className="hint">{m.deepseekHarnessHint}</p>
                          )}
                          {/* 装了、但配置里那条命令现在跑不起来了 —— 最该主动指出来的
                              一种「装了却没反应」：智能体执行一个不存在的程序**不会报错**，
                              灯也不会亮，两边都很安静。命令原文也摆出来，用户能自己看出
                              它指向哪（多半是个已经被挪走的旧路径）。 */}
                          {agent.installed && !agent.command_ok && agent.http !== true && (
                            <span className="agent-broken">
                              {m.agentCommandBroken}
                              {agent.command && <code className="mono">{agent.command}</code>}
                            </span>
                          )}
                          {/* 装的是**旧版本**写的命令 —— 界面和正常的「已接入」一模一样，
                              行为却停在上一版（典型：Claude Code 的 `SIGNALHUB_PID` 前缀）。
                              只提示、不自动改：写入仍然由「重新接入」按钮触发。 */}
                          {agent.installed && agent.stale && (
                            <span className="agent-result">
                              {m.agentUpdateAvailable}
                              {agent.command && <code className="mono">{agent.command}</code>}
                            </span>
                          )}
                          {change && (
                            <span className="agent-result muted-text">
                              {/* 插件式接入：说「写到哪个文件」而不是「几个事件」——
                                  插件没有事件清单，那个数字对不上任何东西。 */}
                              {change.plugin
                                ? agent.installed
                                  ? m.hookPluginWritten(change.plugin)
                                  : m.hookPluginRemoved(change.plugin)
                                : m.hookResult({
                                    added: change.added.length,
                                    updated: change.updated.length,
                                    already: change.already.length,
                                    removed: change.removed_handlers,
                                  })}
                            </span>
                          )}
                          {/* **写进去了，但它还没读到。** 这是「点了接入不生效、
                              重启一下就对了」的全部原因：我们只往配置文件里写，而智能体
                              只在**启动时**读一次 hooks（进程里存的是启动那一刻的快照，
                              外面改了它看不见）。而徽章读的是「文件里有没有我们的命令」，
                              所以这一刻它已经在说「已接入」了 —— 不把加载时机讲出来，
                              界面就是在撒谎。
                              挂着 `agent.installed`：卸载之后不能再劝人重开。 */}
                          {change && agent.installed && wroteSomething(change) && (
                            <span className="agent-result muted-text">
                              {stalePid !== null
                                ? m.hookRestartSeen(agent.name, stalePid)
                                : m.hookRestartHint(agent.name)}
                            </span>
                          )}
                          {/* **卸载的另一半**：我们只把命令从文件里摘掉了，还开着的
                              窗口留着启动时的快照，会继续调用它、继续上报。不说这一句，
                              用户会看到「未接入」的徽章和还在亮的灯，然后以为卸载没成功。 */}
                          {change && !agent.installed && change.removed_handlers > 0 && (
                            <span className="agent-result muted-text">
                              {stalePid !== null
                                ? m.hookUninstallSeen(agent.name, stalePid)
                                : m.hookUninstallHint(agent.name)}
                            </span>
                          )}
                          {/* **「它到底有没有在报」—— 这一页此前唯一缺的东西。**
                              装好和装坏以前长得一模一样（都只是「配置里写着我们的
                              命令」），而智能体执行一条不存在的命令是**不会报错**的。
                              有回执才是真的通了。 */}
                          {agent.installed && (
                            <span className="agent-receipt" data-on={!!receipt}>
                              {receipt
                                ? `${m.agentReceiptAgo(formatAge(receipt.last_epoch_ms, now), signalText(m, receipt.state))} · ${m.agentReceiptCount(receipt.count)}`
                                : m.agentReceiptNever}
                            </span>
                          )}
                          {/* **在跑哪条路。** 两种模式写进同一个配置文件，而它们的行为
                              不同（HTTP 式不怕路径 / 挪目录问题、但开局域网时会关掉）—— 用户
                              看得见才谈得上换一种。只有文档里写明了 HTTP hooks 的那几家
                              有两种可选（见 HTTP_AGENTS）。 */}
                          {HTTP_AGENTS.has(agent.id) && agent.installed && (
                            <span className="agent-result muted-text">
                              {agent.http ? m.agentModeHttp : m.agentModeCommand}
                            </span>
                          )}
                          {/* 「试一下」的结果：和回执是两个问题 —— 回执问「最近有没有在报」，
                              这一行答「现在这条链路还通不通」。 */}
                          {probeResults[agent.id] && (
                            <span
                              className="agent-result"
                              data-on={probeResults[agent.id].ran}
                            >
                              {probeLine(m, probeResults[agent.id])}
                            </span>
                          )}
                        </div>
                        <div className="agent-buttons">
                          {/* 「试一下」只在已接入时有意义：没接入就没有那条命令可跑。 */}
                          {agent.installed && (
                            <button
                              type="button"
                              className="btn btn-tiny"
                              disabled={busy}
                              onClick={() => tryAgent(agent)}
                            >
                              {busy ? m.agentTryBusy : m.agentTry}
                            </button>
                          )}
                          {/* 旧版本写的命令：单独给一个「重新接入」，不用先卸载。
                              安装本身是幂等的（同一条事件原地更新），所以这一步只改
                              命令原文，不动事件清单。 */}
                          {agent.installed && agent.stale && (
                            <button
                              type="button"
                              className="btn btn-tiny"
                              disabled={busy}
                              onClick={() => changeAgent(agent, true)}
                            >
                              {m.agentReinstall}
                            </button>
                          )}
                          {/* **HTTP 方式**（Claude Code 与 CSC）。放在「接入」左边：
                              它是同一个动作的另一条路，而不是另一个功能。已接入时它
                              变成「换一种写法」—— 两种模式共用一个配置，换过去是原地
                              改写，不需要先卸载。 */}
                          {HTTP_AGENTS.has(agent.id) && (
                            <button
                              type="button"
                              className="btn btn-tiny"
                              disabled={busy}
                              onClick={() =>
                                !agent.installed || !agent.http
                                  ? changeAgentHttp(agent)
                                  : changeAgent(agent, true)
                              }
                            >
                              {!agent.installed
                                ? m.agentConnectHttp
                                : agent.http
                                  ? m.agentSwitchCommand
                                  : m.agentSwitchHttp}
                            </button>
                          )}
                          <button
                            type="button"
                            className="btn btn-tiny"
                            disabled={busy}
                            onClick={() => changeAgent(agent, !agent.installed)}
                          >
                            {agent.installed ? m.agentDisconnect : m.agentConnect}
                          </button>
                        </div>
                      </div>
                    );
                  })}
                </div>

                {/* ---- 从灯上审批 ----
                    **不挂在任何一张卡片上。** 开关是应用级的闸门，管的是所有入口
                    （Claude Code 的 `PermissionRequest`、`signalhub ask`、别家自己
                    写的 wrapper）。原来它只在 Claude Code 那一行、而且要「HTTP 方式
                    接入」过才出现 —— 别家的用户翻遍这一页只会以为这个功能自己用不了。

                    「能替用户写配置的只有 Claude Code 一家」这一条写在 hint 里，
                    **不摆支持清单**：别家的接法是一段提示词，清单发一版就过期。 */}
                <div className="section dense">
                  <div className="section-title">{m.approveSectionTitle}</div>
                  <p className="hint"><RichText text={m.approveSectionHint} /></p>
                  <div className="row">
                    <span>{m.approveTools}</span>
                    {/* 拨这一下会**改写 Claude Code 的配置**（如果它接入着），
                        所以收尾要重取列表与回执 —— 见 `toggleApprovalGate`。 */}
                    <Switch on={settings.approve_tools} onChange={toggleApprovalGate} />
                  </div>
                  <p className="hint"><RichText text={m.approveToolsHint} /></p>

                  {/* 和上面那个开关**排成同一行**的控件，不走 `.setup-prompt`
                      那套「标题 + 说明 + 大按钮」的版式 —— 那一页上还有一段接入
                      提示词用的就是它，两段长得一样的话，用户分不清手上复制的
                      是哪一个（这一段只讲审批，接入另一段）。 */}
                  <div className="row">
                    <span>{m.approvalPromptTitle}</span>
                    {approvalPromptButton()}
                  </div>
                  <p className="hint"><RichText text={m.approvalPromptHint} /></p>
                </div>

                {/* ---- 自定义智能体 ----
                     `Agent` 是一张编译期写死的表，而「冷门智能体」的长尾极长 —— 但它们
                    里的大多数是 Claude Code 的同构克隆，差异只有配置路径和名字。那种
                    情况不该等我们发一版：写进配置文件就出现在上面那张表里。

                    **这一节必须自己说清能力边界**：格式真不一样的还是得加代码。否则
                    用户会以为「写个配置就能接任何东西」，然后在事件名对不上的地方
                    卡住，而且不知道卡在哪儿。 */}
                <div className="section dense">
                  <div className="section-title">{m.customAgentsTitle}</div>

                  {/* ---- 让智能体自己接上报 ----
                       「打开配置文件」是给已经懂的人准备的：得知道 agents.json 长什么样、
                       知道自己跟哪一家同构。第一次用的人恰恰卡在这一步，而他手上就有
                       一个最清楚答案的东西 —— 他正在用的那个智能体。把说明反过来写给
                       agent，人只做复制 + 粘贴。放在这一节最前面：手写 JSON 退成第二条路。 */}
                  <div className="setup-prompt">
                    <div className="setup-prompt-title">{m.setupPromptTitle}</div>
                    <p className="hint"><RichText text={m.setupPromptHint} /></p>
                    <div className="row">{setupPromptButton()}</div>
                  </div>

                  <p className="hint">{m.customAgentsHint((custom?.families ?? []).join(" / "))}</p>
                  <p className="hint">{m.customAgentsLimit}</p>
                  {custom?.path && <span className="agent-config mono">{custom.path}</span>}
                  {/* 读不懂的地方**必须摆出来**：配置文件最坏的失败方式是被静默忽略 ——
                      用户改了文件、点了接入、什么都没发生，也没有任何提示。 */}
                  {(custom?.problems ?? []).map((problem) => (
                    <span className="agent-broken" key={problem}>
                      {problem}
                    </span>
                  ))}
                  <div className="agent-buttons">
                    <button
                      type="button"
                      className="btn btn-tiny"
                      onClick={() => {
                        openCustomAgents()
                          // 建完 / 打开之后补拉一次：文件可能是这一步才创建的
                          .then(() => {
                            refreshCustom();
                            refreshAgents();
                          })
                          .catch((err) => console.error("open_custom_agents 失败", err));
                      }}
                    >
                      {m.customAgentsOpen}
                    </button>
                    <button
                      type="button"
                      className="btn btn-tiny"
                      onClick={() => {
                        setShowAgentForm((open) => !open);
                        setAgentFormError(null);
                        setAgentFormNotice(null);
                      }}
                    >
                      {m.customAgentAddToggle}
                    </button>
                  </div>

                  {/* 字段顺序和 Rust 的 AddRequest 一致。family 的选项取自运行时的
                      `custom_agents_info`，不另抄一份清单 —— 加一家适配只改 Rust 一处。 */}
                  {showAgentForm && (
                    <div className="custom-agent-form">
                      <div className="custom-agent-form-title">{m.customAgentAddTitle}</div>
                      <p className="hint">{m.customAgentAddHint}</p>
                      <div className="custom-agent-grid">
                        {(
                          [
                            ["id", m.customAgentFieldId],
                            ["name", m.customAgentFieldName],
                            ["family", m.customAgentFieldFamily],
                            ["config", m.customAgentFieldConfig],
                            ["marker", m.customAgentFieldMarker],
                            ["command", m.customAgentFieldCommand],
                          ] as const
                        ).map(([key, label]) => (
                          <label className="custom-agent-field" key={key}>
                            <span>{label}</span>
                            {key === "family" ? (
                              <select
                                className="select custom-agent-select"
                                value={agentDraft.family}
                                onChange={(event) => setDraft("family", event.target.value)}
                              >
                                <option value="">—</option>
                                {(custom?.families ?? []).map((family) => (
                                  <option key={family} value={family}>
                                    {family}
                                  </option>
                                ))}
                              </select>
                            ) : (
                              <input
                                className={key === "name" ? "input" : "input mono"}
                                value={agentDraft[key]}
                                spellCheck={false}
                                onChange={(event) => setDraft(key, event.target.value)}
                              />
                            )}
                          </label>
                        ))}
                      </div>
                      <label className="custom-agent-replace">
                        <input
                          type="checkbox"
                          checked={agentReplace}
                          onChange={(event) => setAgentReplace(event.target.checked)}
                        />
                        {m.customAgentReplace}
                      </label>
                      <div className="row-start">
                        <button
                          type="button"
                          className="btn"
                          disabled={agentFormBusy}
                          onClick={submitCustomAgent}
                        >
                          {m.customAgentSubmit}
                        </button>
                        <button
                          type="button"
                          className="btn btn-tiny"
                          onClick={() => {
                            setShowAgentForm(false);
                            setAgentDraft(EMPTY_AGENT_DRAFT);
                            setAgentFormError(null);
                          }}
                        >
                          {m.customAgentCancel}
                        </button>
                      </div>
                      {agentFormError && <p className="agent-broken">{agentFormError}</p>}
                      {agentFormNotice && <p className="hint">{agentFormNotice}</p>}
                    </div>
                  )}
                </div>

              </LocalPanel>
            )}

            {connectSub === "sources" && (
              <LocalPanel id="sources">
                {/* ---- 系统信号源 ----
                     这一节**空着也显示**：它是「信号源不只有智能体」这个概念唯一的
                     落点，藏起来的话，用户在采集器做出来之前根本不知道有这条路。
                     而且它顺手把用法写出来了 —— 一句话就能把自己的脚本报进来。 */}
                <div className="section dense">
                  <div className="section-title">{m.systemSourcesTitle}</div>
                  <p className="hint">{m.systemSourcesHint}</p>
                  {/* ---- 内置采集器（B2）----
                      开关放在「系统信号源」这一节里，而不是单开一节：打开之后它们的
                      上报（source=system）就出现在下面那张表里，开关和结果在一处，
                      「点了有没有反应」不用翻页。Rust 只回 supported 的 —— 空数组
                      就一行都不渲染。Row 的用法和「安静模式」那些开关一致。 */}
                  {(collectors ?? []).map((collector) => (
                    <Row
                      key={collector.id}
                      label={collectorLabel(collector.id, m)}
                      hint={collectorHint(collector.id, m, collector.interval_secs)}
                    >
                      <Switch
                        on={collector.enabled}
                        onChange={(on) => toggleCollector(collector.id, on)}
                      />
                    </Row>
                  ))}
                  {systemSources.length === 0 ? (
                    <p className="hint">{m.systemSourcesEmpty}</p>
                  ) : (
                    systemSources.map((source) => (
                      <div className="agent" key={source.agent}>
                        <div className="agent-info">
                          <div className="agent-line">
                            <span className="agent-name mono">{source.agent}</span>
                          </div>
                          <span className="agent-receipt" data-on>
                            {m.agentReceiptAgo(
                              formatAge(source.last_epoch_ms, now),
                              signalText(m, source.state),
                            )}{" "}
                            · {m.agentReceiptCount(source.count)}
                          </span>
                        </div>
                      </div>
                    ))
                  )}
                </div>

                {/* ---- 收到过上报、但不在清单里的信号源 ----
                    单独一节而不是并进上面的列表：那一排每一行都有「接入 / 卸载」
                    按钮，而这一类我们无从接入（它不是我们认识的智能体）——混进去
                    会让人以为按钮没渲染出来。它有它自己的价值：**它是「上报通道是通的」
                    的活证据**，用户自己写的脚本、另一台机器、手抄的一条 curl 都在这里。 */}
                {otherSources.length > 0 && (
                  <div className="section dense">
                    <div className="section-title">{m.otherSourcesTitle}</div>
                    <p className="hint">{m.otherSourcesHint}</p>
                    {otherSources.map((source) => (
                      <div className="agent" key={source.agent}>
                        <div className="agent-info">
                          <div className="agent-line">
                            <span className="agent-name mono">{source.agent}</span>
                          </div>
                          <span className="agent-receipt" data-on>
                            {m.agentReceiptAgo(
                              formatAge(source.last_epoch_ms, now),
                              signalText(m, source.state),
                            )}{" "}
                            · {m.agentReceiptCount(source.count)}
                          </span>
                        </div>
                      </div>
                    ))}
                  </div>
                )}

                {/* ---- 只用命令行的智能体 ----
                    单独一节、不混进上面那个列表：那一排每一行都有「接入 / 卸载」
                    按钮，而这一类没有能写 hook 的配置文件，也就没有可接入、可卸载的
                    东西。混进去会让人以为按钮没渲染出来。 */}
                <div className="section dense">
                  <div className="section-title">{m.cliAgentsTitle}</div>
                  <p className="hint">{m.cliAgentsHint}</p>
                  {/* 「包一条命令」放在 Pi Agent 上面：它是**通用**那条，而 Pi Agent 是
                      具体的一个例子。用户先看到「任何工具都能这么接」，再看到例子，
                      顺序才顺。 */}
                  <div className="agent">
                    <div className="agent-info">
                      <div className="agent-line">
                        <span className="agent-name">{m.cliAgentsWrap}</span>
                      </div>
                      <span className="agent-config mono">{WRAP_COMMAND}</span>
                    </div>
                    <button
                      type="button"
                      className="btn btn-tiny"
                      onClick={() => copy("wrap", WRAP_COMMAND)}
                    >
                      {copyLabel("wrap")}
                    </button>
                  </div>
                  {/* 第二行不点名具体的智能体：点名的那家迟早会有一键接入（Pi 就是
                      这么从这一节毕业的），而那句代码抄过去就对不上了。 */}
                  <div className="agent">
                    <div className="agent-info">
                      <div className="agent-line">
                        <span className="agent-name">{m.cliAgentsHookName}</span>
                      </div>
                      <span className="agent-config mono">{HOOK_AGENT_COMMAND}</span>
                    </div>
                    <button
                      type="button"
                      className="btn btn-tiny"
                      onClick={() => copy("hooks", HOOK_AGENT_COMMAND)}
                    >
                      {copyLabel("hooks")}
                    </button>
                  </div>
                  <p className="hint">{m.cliAgentsHint}</p>
                </div>

              </LocalPanel>
            )}

            {connectSub === "network" && (
              <LocalPanel id="network">
                {/* ---- 一键诊断 ----
                    放在智能体列表之后、试一下之前：上面两节是「怎么接」和「接完怎么看」，
                    这一节回答的是「接不上时拿什么去问」——把散在三个页签里的东西一次
                    拼成一段可以复制出去的文本。 */}
                <div className="section dense">
                  <div className="row">
                    <span>{m.diagnoseCopy}</span>
                    <button type="button" className="btn btn-tiny" onClick={copyDiagnosis}>
                      {copyLabel("diag")}
                    </button>
                  </div>
                  <p className="hint">{m.diagnoseHint}</p>
                </div>

                {/* ---- 试一下 ----
                    放在「配好之后怎么验证」的位置：上面是「怎么接」，下面是「接完怎么
                    分」，而这一节回答的是两者之间那个问题 —— 灯到底通没通。

                    它跑的是和 HTTP 上报完全相同的 Store 链路，所以看到灯亮了就说明
                    聚合、窗口尺寸、推送这几段都是活的。**但 HTTP 那一层它测不到**，
                    所以说明里明确指向「指南」页那条 curl，免得有人以为这就等于测通了。 */}
                <div className="section dense">
                  <div className="section-title">{m.tryItTitle}</div>
                  <div className="row-start">
                    {TRY_STATES.map((state) => (
                      <button
                        key={state}
                        type="button"
                        className="btn btn-tiny"
                        onClick={() => {
                          setError(null);
                          invoke("send_test_report", { state }).catch(reported);
                        }}
                      >
                        {signalLabel(lang, state)}
                      </button>
                    ))}
                  </div>
                  <p className="hint">{m.tryItHint}</p>
                </div>

                {/* ---- 局域网访问 ----
                    留在「接入」页：它回答的正是这一页的问题 —— 「从哪能报进来」。
                    （「怎么分组 / 摆成几盏灯」原先也挂在这一页，现在搬去了「分组」页：
                    那两项管的是上报进来之后怎么解读和怎么摆，和这一页不是一件事。）

                    独立一节而不再缩进一层：这是一个**改变安全模型**的开关，混在
                    别的行里会被划过去。说明分成两段也是这个原因 —— 代价那一段得
                    单独成句，不能藏在操作说明的尾巴上。

                    「重启才生效」只在**真的不一致**时才说：`bound_lan` 是服务实际
                    绑到哪了，无条件挂一句会让人以为一直没生效。 */}
                <div className="section dense">
                  <div className="row">
                    <span>{m.lanAccess}</span>
                    <Switch
                      on={settings.lan_access}
                      onChange={(on) => patch({ lan_access: on })}
                    />
                  </div>
                  {endpoint !== null && endpoint.bound_lan !== settings.lan_access && (
                    <p className="hint">{m.lanRestart}</p>
                  )}
                  {settings.lan_access && endpoint?.lan_ip && (
                    <div className="kv">
                      <span className="k">{m.lanAddress}</span>
                      <span className="mono">{`http://${endpoint.lan_ip}:${endpoint.port ?? "—"}`}</span>
                      <button
                        type="button"
                        className="btn btn-tiny kv-copy"
                        onClick={() =>
                          copy("lan", `http://${endpoint.lan_ip}:${endpoint.port ?? ""}`)
                        }
                      >
                        {copyLabel("lan")}
                      </button>
                    </div>
                  )}
                  <p className="hint">{m.lanAccessHint}</p>
                </div>

                {/* ---- 只读 Web 面板 ----
                    紧挨着「局域网访问」：这两个开关合起来才决定「手机上能不能看到灯」
                    —— 一个管从哪能连进来，一个管那边能看到什么。分成两节也是因为
                    它们是**两件事**：面板开着、但只绑回环时，就只有本机能看。 */}
                <div className="section dense">
                  <div className="row">
                    <span>{m.webPanel}</span>
                    <Switch
                      on={settings.web_panel}
                      onChange={(on) => patch({ web_panel: on })}
                    />
                  </div>
                  {settings.web_panel && panelUrl && (
                    <div className="kv">
                      <span className="k">{m.webPanelUrl}</span>
                      <span className="mono">{panelUrl}</span>
                      <button
                        type="button"
                        className="btn btn-tiny kv-copy"
                        onClick={() => copy("panel", panelUrl)}
                      >
                        {copyLabel("panel")}
                      </button>
                    </div>
                  )}
                  <p className="hint">{m.webPanelHint}</p>
                  {/* 两个开关都开着才提示代价 —— 只在面板开着时说「同一 WiFi 下
                      任何设备都能看」会吓到只在本机看的人 */}
                  {settings.web_panel && settings.lan_access && (
                    <p className="hint">{m.webPanelLanWarning}</p>
                  )}

                  {/* 面板审批（A4）。**挂在面板下面**：没有面板就没有地方点。
                      单独一个开关而不是跟着面板一起开 —— 它把命令原文送到浏览器
                      里去了，那是一个该被单独问一次的代价。 */}
                  {settings.web_panel && (
                    <>
                      <div className="row">
                        <span>{m.webApprove}</span>
                        <Switch
                          on={settings.web_approve}
                          onChange={(on) => patch({ web_approve: on })}
                        />
                      </div>
                      <p className="hint">{m.webApproveHint}</p>
                      {settings.web_approve && !settings.approve_tools && (
                        <p className="hint">{m.webApproveNeedsTools}</p>
                      )}
                    </>
                  )}
                </div>

                {/* ---- 通知转发入口 ----
                    放在「接入」页靠上的位置、接口速查之前：想「完成后 POST 到我的
                    服务器」的人不会去翻「钩子」，得在接入流程里就看见它。 */}
                <div className="section dense">
                  <div className="row">
                    <span>{m.outboundHooks}</span>
                    <button type="button" className="btn" onClick={() => setTab("hooks")}>
                      {m.configure}
                    </button>
                  </div>
                  <p className="hint">{m.connectHookHint}</p>
                </div>

              </LocalPanel>
            )}
          </>
        );
      }

      case "machines": {
        // 健康状态按机器名查。轮询器是唯一写入方（见 remote.rs），这里只读。
        const healthOf = (id: string) =>
          machineHealth.find((row) => row.id === id);

        return (
          <>
            <PageHeader title={m.tabMachines} hint={m.pageHint.machines} />
            <p className="hint">{m.machines.hint}</p>

            <div className="section dense">
              <div className="section-title">{m.machines.title}</div>
              {settings.machines.length === 0 && (
                <p className="empty">{m.machines.empty}</p>
              )}
              {settings.machines.map((machine, index) => {
                const probe = machineProbe[index];
                const health = healthOf(machine.id);
                // 界面上现在这一份（含还没失焦的草稿）—— 三个输入框共用这一套，
                // 否则「改了地址但还没保存」时状态那一行说的还是旧地址的事。
                const draft = machineDraft?.index === index ? machineDraft : null;
                const shown = (field: "id" | "url" | "token") =>
                  draft?.field === field ? draft.value : machine[field];
                const configured = machine.url.trim().length > 0;
                const result =
                  probe === "testing"
                    ? m.machines.testing
                    : probe
                      ? probe.ok
                        ? m.machines.connected(probe.latency_ms, probe.sessions)
                        : probe.error
                      : health
                        ? health.ok
                          ? m.machines.connected(health.latency_ms, health.sessions)
                          : (health.error ??
                            (health.last_ok_ms > 0
                              ? m.machines.lastOk(
                                  formatAge(health.last_ok_ms, now),
                                )
                              : m.machines.never))
                        : configured
                          ? m.machines.never
                          : null;
                const resultOk =
                  probe && probe !== "testing" ? probe.ok : (health?.ok ?? false);

                return (
                  <div className="hook" key={index}>
                    <div className="hook-head">
                      <span className="hook-title">
                        {machine.id.trim() || m.machines.name}
                        {!configured && (
                          <span className="hook-warn">{m.noTarget}</span>
                        )}
                      </span>
                      <Switch
                        on={machine.enabled}
                        onChange={(on) =>
                          setMachines(
                            settings.machines.map((item, i) =>
                              i === index ? { ...item, enabled: on } : item,
                            ),
                          )
                        }
                      />
                      <button
                        type="button"
                        className="btn btn-tiny"
                        onClick={() => {
                          setMachineProbe({});
                          setMachines(
                            settings.machines.filter((_, i) => i !== index),
                          );
                        }}
                      >
                        {m.machines.remove}
                      </button>
                    </div>

                    {/* 名称 / 地址 / Token 三行。名称允许中文和空格 —— 它只出现在
                        界面上和组名里，从不进 URL。地址和 token 用等宽字体：
                        抄错一个字符是这一页最常见的失败。 */}
                    <input
                      className="input"
                      spellCheck={false}
                      placeholder={m.machines.name}
                      aria-label={m.machines.name}
                      title={m.machines.nameHint}
                      value={shown("id")}
                      onChange={(event) =>
                        setMachineDraft({
                          index,
                          field: "id",
                          value: event.target.value,
                        })
                      }
                      onBlur={commitMachineDraft}
                      onKeyDown={(event) => {
                        if (event.key === "Enter") event.currentTarget.blur();
                      }}
                    />
                    <input
                      className="input mono"
                      spellCheck={false}
                      placeholder={m.machines.url}
                      aria-label={m.machines.url}
                      title={m.machines.urlHint}
                      value={shown("url")}
                      onChange={(event) =>
                        setMachineDraft({
                          index,
                          field: "url",
                          value: event.target.value,
                        })
                      }
                      onBlur={commitMachineDraft}
                      onKeyDown={(event) => {
                        if (event.key === "Enter") event.currentTarget.blur();
                      }}
                    />
                    <input
                      className="input mono"
                      spellCheck={false}
                      type="password"
                      placeholder={m.machines.token}
                      aria-label={m.machines.token}
                      title={m.machines.tokenHint}
                      value={shown("token")}
                      onChange={(event) =>
                        setMachineDraft({
                          index,
                          field: "token",
                          value: event.target.value,
                        })
                      }
                      onBlur={commitMachineDraft}
                      onKeyDown={(event) => {
                        if (event.key === "Enter") event.currentTarget.blur();
                      }}
                    />

                    <div className="row-start">
                      <button
                        type="button"
                        className="btn btn-tiny"
                        disabled={!configured || probe === "testing"}
                        onClick={() => probeMachine(index)}
                      >
                        {probe === "testing" ? m.machines.testing : m.machines.test}
                      </button>
                      {/* 「现在通不通」和「上次什么时候通」是两个问题，都要答。
                          没配地址时不渲染 —— 那时无从测起，写「还没连上过」会
                          让人以为配好了但连不上。 */}
                      {result && (
                        <span className="hook-result mono" data-ok={resultOk}>
                          {result}
                        </span>
                      )}
                    </div>
                  </div>
                );
              })}
              <button type="button" className="btn" onClick={addMachine}>
                {m.machines.add}
              </button>
            </div>

            {/* 轮询间隔。**和「多久发现掉线」是同一个旋钮**：远程会话的存活时间是
                它的三倍，所以调慢一半，掉线在灯上显形也慢一半。 */}
            <div className="section dense">
              <Row label={m.machines.poll}>
                <select
                  className="input input-tiny"
                  value={settings.machine_poll_ms}
                  onChange={(event) =>
                    patch({ machine_poll_ms: Number(event.target.value) })
                  }
                >
                  {MACHINE_POLL_CHOICES.map((ms) => (
                    <option key={ms} value={ms}>
                      {m.machines.pollSeconds(ms / 1000)}
                    </option>
                  ))}
                </select>
              </Row>
              <p className="hint">{m.machines.pollHint}</p>
            </div>

            <p className="hint">{m.machines.peerHint}</p>
            <p className="hint">{m.machines.note}</p>
          </>
        );
      }

      case "callme":
        return (
          <CallMePage
            settings={settings}
            patch={patch}
            m={m}
            state={callmeState}
            refresh={refreshCallMe}
            sub={callmeSub}
            setSub={setCallmeSub}
            now={now}
          />
        );

      // 工作台的「留言」：阅读那一半。配置（链接 / 服务器）在
      // 「连接 → Call Me」，这页只看 + 已读 + 打开出处。
      case "messages":
        return (
          <CallMeMessages
            m={m}
            state={callmeState}
            refresh={refreshCallMe}
            now={now}
            goCallMe={(sub) => {
              setCallmeSub(sub);
              setTab("callme");
            }}
          />
        );

      case "rooms":
        return (
          <ChatRooms
            m={m}
            state={roomsState}
            refresh={refreshRooms}
            now={now}
            goCallMe={(sub) => {
              setCallmeSub(sub);
              setTab("callme");
            }}
          />
        );

      case "demo":
        return (
          <div className="demo-tab">
            <PageHeader title={m.tabDemo} hint={m.pageHint.demo} />
            <p className="hint">{m.demoIntro}</p>
            <DemoStage compact />
            {/* 演示页演的是剧本，不是用户的灯 —— 这两件事在同一个页面上很容易
                被当成一回事（尤其「用光说话」里那些牌真的很像自己的）。所以
                下面接一个出口：按下去走的是和托盘 / ⌥⌘P 同一条 `set_stage`，
                铺开的是屏幕上真实那一份。
                放在舞台**下面**而不是页头旁边：这一页的主角是那个自己会播的
                舞台，把入口摆到最上面会让人先想「我要不要开全屏」而不是先看
                演示；而看完的人正好滚到这里，语义是「演的看完了，看真的」。 */}
            <div className="demo-real">
              <span className="demo-real-title">{m.stage.title}</span>
              <p className="demo-real-hint">{m.demoRealHint}</p>
              <div className="demo-real-actions">
                <button
                  type="button"
                  className="btn"
                  onClick={() => {
                    setError(null);
                    setStage(!toggles.stage).catch(reported);
                  }}
                >
                  {toggles.stage ? m.stage.exit : m.stage.enter}
                </button>
                {/* 抢不到快捷键时不写键名：那会教用户按一个按不出来的键，
                    和系统页那份同样的判断。 */}
                {toggles.stage_shortcut && (
                  <span className="mono">{toggles.stage_shortcut}</span>
                )}
              </div>
            </div>
          </div>
        );

      case "guide": {
        // 端点表跟着接口速查一起搬过来了 —— 它就长在这四节里
        const endpoints: [string, string, string][] = [
          ["POST", "/v1/state", m.apiEndpointReport],
          ["GET", "/v1/state", m.apiEndpointState],
          ["GET", "/v1/sessions", m.apiEndpointSessions],
          ["DELETE", "/v1/sessions/{id}", m.apiEndpointClear],
          ["GET", "/v1/health", m.apiEndpointHealth],
        ];

        return (
          <>
            <PageHeader title={m.tabGuide} hint={m.pageHint.guide} />
            {/* 手册的顺序：先说这是什么，再说怎么接上，然后才是查细节用的速查表，
                最后是「不工作了怎么办」。倒过来写的话，第一次用的人得先读一份
                接口规范才知道这软件是干嘛的。 */}
            <div className="section dense">
              <div className="section-title">{m.guideWhatTitle}</div>
              <p className="doc">{m.guideWhat}</p>
            </div>

            <div className="section dense">
              <div className="section-title">{m.guideStepsTitle}</div>
              <ol className="steps">
                <li>{m.guideStep1}</li>
                <li>{m.guideStep2}</li>
                <li>{m.guideStep3}</li>
              </ol>
              {/* 三步之外的那条岔路：清单里没有你用的智能体。放在这里而不是埋进
                  「接入」页 —— 第一次用的人是从这一页出发的，正是他最迷茫的时候。 */}
              <div className="row">
                <span className="muted-text">{m.setupPromptGuide}</span>
                {setupPromptButton()}
              </div>
              <div className="row">
                <span>{m.agentsTitle}</span>
                <button
                  type="button"
                  className="btn"
                  onClick={() => setTab("connect")}
                >
                  {m.tabConnect}
                </button>
              </div>
            </div>

            {/* ---- 接口速查 ----
                接入方最需要的那几样都在这一页：端口、token、端点表、状态词表、
                能直接粘的示例。**这一份是跟着包走的** —— 装了 .app 的人手上没有
                仓库，而 docs/ 刻意没打进 bundle（见 lib.rs 的 DOCS_URL）。 */}
            <div className="section dense">
              <div className="section-title">{m.apiTitle}</div>
              <div className="kv">
                <span className="k">{m.port}</span>
                <span className="mono">{endpoint?.port ?? "—"}</span>
                {endpoint?.port != null && (
                  <button
                    type="button"
                    className="btn btn-tiny kv-copy"
                    onClick={() => copy("port", String(endpoint.port))}
                  >
                    {copyLabel("port")}
                  </button>
                )}
              </div>
              <div className="kv">
                <span className="k">{m.apiToken}</span>
                <span className="mono token">{endpoint?.token ?? "—"}</span>
                {endpoint?.token && (
                  <button
                    type="button"
                    className="btn btn-tiny kv-copy"
                    onClick={() => copy("token", endpoint.token!)}
                  >
                    {copyLabel("token")}
                  </button>
                )}
              </div>
              <div className="row">
                <span className="muted-text mono">{endpoint?.dir ?? "—"}</span>
                <button
                  type="button"
                  className="btn btn-tiny"
                  onClick={() =>
                    invoke("open_app_dir", { what: "config" }).catch(reported)
                  }
                >
                  {m.openConfigDir}
                </button>
              </div>
              <p className="hint">{m.apiAuthHint}</p>
            </div>

            <div className="section dense">
              <div className="section-title">{m.apiEndpoints}</div>
              {endpoints.map(([method, path, note]) => (
                <div className="kv endpoint" key={method + path}>
                  <span className="method mono">{method}</span>
                  <span className="mono">{path}</span>
                  <span className="muted-text">{note}</span>
                </div>
              ))}
            </div>

            <div className="section dense">
              <div className="section-title">{m.apiStates}</div>
              <p className="mono states">{REPORTABLE_SIGNALS.join("  ")}</p>
              <p className="hint">{m.apiStatesHint}</p>
            </div>

            <div className="section dense">
              <div className="section-title">{m.apiExamples}</div>
              {curlExample && (
                <>
                  <pre className="code">{curlExample}</pre>
                  <div className="row">
                    <button
                      type="button"
                      className="btn btn-tiny"
                      onClick={() => copy("curl", curlExample)}
                    >
                      {copyLabel("curl")}
                    </button>
                  </div>
                </>
              )}
              <pre className="code">{m.cliExample}</pre>
              <div className="row">
                <button
                  type="button"
                  className="btn btn-tiny"
                  onClick={() => copy("cli", m.cliExample)}
                >
                  {copyLabel("cli")}
                </button>
                <button
                  type="button"
                  className="btn btn-tiny"
                  onClick={() => invoke("open_docs").catch(reported)}
                >
                  {m.openDocs}
                </button>
              </div>
            </div>

            <div className="section dense">
              <div className="section-title">{m.guideFaqTitle}</div>
              <p className="faq-q">{m.guideFaqNoLightQ}</p>
              <p className="doc">{m.guideFaqNoLightA}</p>
              <p className="faq-q">{m.guideFaqNoNotifyQ}</p>
              <p className="doc">{m.guideFaqNoNotifyA}</p>
            </div>
          </>
        );
      }

      case "hooks": {
        // 组过滤的选项：当前在上报的组，外加钩子上挂着、此刻没上报的组（下面补
        // chip，见 extraGroups）。没有它，一个暂时消失的组会从选项里静默溜走。
        const reporting = snapshot.groups.map((group) => group.name);

        return (
          <>
            <PageHeader title={m.tabHooks} hint={m.pageHint.hooks} />
            {settings.hooks.length === 0 && <p className="empty">{m.noHooks}</p>}

            {/* 从场景开始：一页空白 + 8 个状态 chip + 十来个预设，新用户不知道
                「我只想让手机响」该怎么配。这三个按钮各预填一条，加进来照样能改
                —— 它们不是封闭的预设，只省掉第一遍选择。 */}
            <div className="hook-groups">
              <span className="hook-groups-label">{m.hookScenes}</span>
              <div className="chips">
                {HOOK_SCENES.map((scene) => (
                  <button
                    key={scene.id}
                    type="button"
                    // 用 `btn` 而不是 `chip`：这里点一下是**执行**（添加一条），
                    // 不是「选中这个场景」。chip 在这页里已经全是过滤条件了。
                    className="btn btn-tiny"
                    onClick={() => addHook(scene.hook)}
                  >
                    {hookSceneLabel(m, scene.id)}
                  </button>
                ))}
              </div>
            </div>
            <p className="hint">{m.hookScenesHint}</p>

            {settings.hooks.map((hook, index) => {
              const target = hook.type === "http" ? hook.url : hook.command;
              const shown =
                hookDraft?.index === index ? hookDraft.value : (target ?? "");
              const configured = (target ?? "").trim().length > 0;

              // 钩子上挂着、当前没上报的组：补一个 chip 让它可见可删，而不是
              // 静默留着（同「灯效」页给表外的 blink_ms 补选项的做法）。
              const extraGroups = hook.groups.filter(
                (name) => !reporting.includes(name),
              );
              const groupChoices = [...reporting, ...extraGroups];

              // 按**目标**找最近一次结果，不按下标 —— 钩子可增删排序，下标会错位，
              // 那会显示成「另一条钩子的结果」，比不显示更糟。目标为空则无从匹配。
              const attempt = configured
                ? lastAttemptFor(outboundLog, target)
                : undefined;

              // 正在新加的那一行请求头（还没进设置 —— 空名字的行存了也会被 Rust 丢掉）
              const pendingHeader =
                headerDraft && headerDraft.index === index && headerDraft.from === null
                  ? headerDraft
                  : null;

              return (
                <div className="hook" key={index}>
                  <div className="hook-head">
                    <span className="hook-title">
                      {m.hookN(index + 1)}
                      {!configured && <span className="hook-warn">{m.noTarget}</span>}
                    </span>
                    <button
                      type="button"
                      className="btn btn-tiny"
                      onClick={() => {
                        // 删掉一条之后后面的下标会前移：不清提示的话，「已发出」
                        // 会跟着挪到上一个钩子身上 —— 比不显示更糟。
                        setHookTestNotice(null);
                        setHooks(settings.hooks.filter((_, i) => i !== index));
                      }}
                    >
                      {m.delete}
                    </button>
                  </div>

                  <div className="chips">
                    {SIGNALS.map((state) => (
                      <button
                        key={state}
                        type="button"
                        className="chip"
                        data-active={hook.when.includes(state)}
                        onClick={() =>
                          updateHook(index, {
                            when: hook.when.includes(state)
                              ? hook.when.filter((name) => name !== state)
                              : [...hook.when, state],
                          })
                        }
                      >
                        {m.shortSignal[state] ?? state}
                      </button>
                    ))}
                  </div>

                  {/* 一个都没选时**就地**说清楚：视觉上「全灭」读起来像「什么都不发」，
                      而这个值的语义恰好相反 —— 任何变化都触发，包括完成和空闲。
                      说明原来只在页面最底下的 `hooksHint` 里，操作点在上面。 */}
                  {hook.when.length === 0 && (
                    <p className="hint hook-no-states">{m.hookNoStates}</p>
                  )}

                  {/* 组过滤。和上面的状态过滤是两回事，所以单独一行带个小标题，
                      免得两排 chip 看起来像同一组条件。不选 = 看全局聚合。 */}
                  <div className="hook-groups">
                    <span className="hook-groups-label">{m.hookGroups}</span>
                    <div className="chips">
                      {groupChoices.map((name) => {
                        const stale = !reporting.includes(name);
                        return (
                          <button
                            key={name}
                            type="button"
                            className="chip"
                            title={stale ? m.groupNotReporting : undefined}
                            data-active={hook.groups.includes(name)}
                            onClick={() =>
                              updateHook(index, {
                                groups: hook.groups.includes(name)
                                  ? hook.groups.filter((group) => group !== name)
                                  : [...hook.groups, name],
                              })
                            }
                          >
                            {name}
                          </button>
                        );
                      })}
                    </div>
                  </div>

                  <Row label={m.type}>
                    <div className="seg">
                      <button
                        type="button"
                        data-active={hook.type === "http"}
                        onClick={() =>
                          updateHook(index, {
                            type: "http",
                            url: "",
                            headers: {},
                            preset: "raw",
                          })
                        }
                      >
                        HTTP
                      </button>
                      <button
                        type="button"
                        data-active={hook.type === "command"}
                        onClick={() => updateHook(index, { type: "command", command: "" })}
                      >
                        {m.command}
                      </button>
                    </div>
                  </Row>

                  <input
                    className={hook.type === "http" ? "input" : "input mono"}
                    spellCheck={false}
                    placeholder={
                      hook.type === "http"
                        ? // 占位符**按预设给**：每个服务的地址形状都不一样（PushDeer
                          // 的 `…/message/push?pushkey=…` 尤其猜不出来），而填错地址
                          // 是这一列里最常见的失败
                          m.presetUrls[hook.preset]
                        : m.commandPlaceholder
                    }
                    value={shown}
                    onChange={(event) =>
                      setHookDraft({ index, value: event.target.value })
                    }
                    onBlur={commitHookDraft}
                    onKeyDown={(event) => {
                      if (event.key === "Enter") event.currentTarget.blur();
                    }}
                  />

                  {/* 服务预设：决定发出去的 body 长什么样。默认「原样 JSON」是
                      原先那条路 —— 老钩子升级过来一个字都不用改。 */}
                  {hook.type === "http" && (
                    <>
                      <Row label={m.hookPreset}>
                        <select
                          className="select hook-preset"
                          value={hook.preset}
                          onChange={(event) =>
                            updateHook(index, {
                              preset: event.target.value as HttpPreset,
                            })
                          }
                        >
                          {HTTP_PRESETS.map((preset) => (
                            <option key={preset} value={preset}>
                              {m.presetNames[preset]}
                            </option>
                          ))}
                        </select>
                      </Row>

                      {/* 自定义请求体：模板 + content-type。只在选中「自定义」时出现
                          —— 其余预设的 body 形状是固定的，给它们也摆一个输入框只会
                          让人以为「填了会生效」。 */}
                      {hook.preset === "custom" && (
                        <div className="hook-template">
                          <span className="hook-headers-label">{m.hookBody}</span>
                          <textarea
                            className="input mono hook-body"
                            spellCheck={false}
                            placeholder={m.hookBodyPlaceholder}
                            value={
                              templateDraft?.index === index &&
                              templateDraft.field === "body"
                                ? templateDraft.value
                                : (hook.body ?? "")
                            }
                            onChange={(event) =>
                              setTemplateDraft({
                                index,
                                field: "body",
                                value: event.target.value,
                              })
                            }
                            onBlur={commitTemplateDraft}
                          />
                          <span className="hook-headers-label hook-content-type-label">
                            {m.hookContentType}
                          </span>
                          <input
                            className="input mono hook-content-type"
                            spellCheck={false}
                            placeholder="application/json"
                            value={
                              templateDraft?.index === index &&
                              templateDraft.field === "content_type"
                                ? templateDraft.value
                                : (hook.content_type ?? "")
                            }
                            onChange={(event) =>
                              setTemplateDraft({
                                index,
                                field: "content_type",
                                value: event.target.value,
                              })
                            }
                            onBlur={commitTemplateDraft}
                            onKeyDown={(event) => {
                              if (event.key === "Enter") event.currentTarget.blur();
                            }}
                          />
                          <p className="hint">{m.hookBodyHint}</p>
                        </div>
                      )}
                      {/* 请求头：鉴权靠它。**空名字的行只活在草稿里**（见 addHeader）
                          —— 存进设置的话会被 Rust 的 clamp 丢掉，表现出来就是
                          「刚点出来的那一行自己没了」。 */}
                      <div className="hook-headers">
                        <span className="hook-headers-label">{m.hookHeaders}</span>
                        {Object.entries(hook.headers).map(([name, value]) => {
                          const draft =
                            headerDraft?.index === index &&
                            headerDraft.from === name
                              ? headerDraft
                              : null;
                          const onEdit = (field: "name" | "value") => (
                            event: ChangeEvent<HTMLInputElement>,
                          ) => {
                            // 从这一行的原值出发改一个字段，另一个字段保持用户
                            // 当前看到的那个（否则点了名字再点值会把名字改回去）
                            setHeaderDraft({
                              index,
                              from: name,
                              name:
                                field === "name"
                                  ? event.target.value
                                  : (draft?.name ?? name),
                              value:
                                field === "value"
                                  ? event.target.value
                                  : (draft?.value ?? value),
                            });
                          };
                          return (
                            <div className="hook-header" key={name}>
                              <input
                                className="input mono hook-header-name"
                                spellCheck={false}
                                placeholder={m.headerNamePlaceholder}
                                value={draft ? draft.name : name}
                                onChange={onEdit("name")}
                                onFocus={() =>
                                  setHeaderDraft({ index, from: name, name, value })
                                }
                                onBlur={commitHeaderDraft}
                                onKeyDown={headerKeys(() => setHeaderDraft(null))}
                              />
                              <input
                                className="input hook-header-value"
                                spellCheck={false}
                                placeholder={m.headerValuePlaceholder}
                                value={draft ? draft.value : value}
                                onChange={onEdit("value")}
                                onFocus={() =>
                                  setHeaderDraft({ index, from: name, name, value })
                                }
                                onBlur={commitHeaderDraft}
                                onKeyDown={headerKeys(() => setHeaderDraft(null))}
                              />
                              <button
                                type="button"
                                className="btn btn-tiny"
                                onClick={() =>
                                  updateHook(index, {
                                    headers: withoutHeader(hook.headers, name),
                                  })
                                }
                              >
                                {m.delete}
                              </button>
                            </div>
                          );
                        })}

                        {/* 正在新加的那一行 */}
                        {pendingHeader && (
                          <div className="hook-header">
                            <input
                              className="input mono hook-header-name"
                              spellCheck={false}
                              autoFocus
                              placeholder={m.headerNamePlaceholder}
                              value={pendingHeader.name}
                              onChange={(event) =>
                                setHeaderDraft({
                                  ...pendingHeader,
                                  name: event.target.value,
                                })
                              }
                              onBlur={commitHeaderDraft}
                              onKeyDown={headerKeys(() => setHeaderDraft(null))}
                            />
                            <input
                              className="input hook-header-value"
                              spellCheck={false}
                              placeholder={m.headerValuePlaceholder}
                              value={pendingHeader.value}
                              onChange={(event) =>
                                setHeaderDraft({
                                  ...pendingHeader,
                                  value: event.target.value,
                                })
                              }
                              onBlur={commitHeaderDraft}
                              onKeyDown={headerKeys(() => setHeaderDraft(null))}
                            />
                          </div>
                        )}
                        {/* 到上限就禁用：Rust 的 clamp 是按键的字典序截断的（确定，
                            但用户看不见），先在这里挡住 —— 不然「加了一条，存下去之后
                            它自己没了」会是一个查不出来的现象。 */}
                        <button
                          type="button"
                          className="btn btn-tiny"
                          disabled={
                            Object.keys(hook.headers).length >= MAX_HOOK_HEADERS
                          }
                          onClick={() => addHeader(index)}
                        >
                          {m.addHeader}
                        </button>
                      </div>
                    </>
                  )}

                  {/* 勿扰与静音挡不挡这一条。**钩子级**而不是全局：同一个人可以有
                      两条相反用途的钩子 —— 发到手机的那条算打扰，发到团队群的
                      那条算留档。默认关，保持「转发穿透勿扰」的原有行为。 */}
                  <Row label={m.respectQuiet} hint={m.respectQuietHint}>
                    <Switch
                      on={hook.respect_quiet}
                      onChange={(on) => updateHook(index, { respect_quiet: on })}
                    />
                  </Row>

                  <div className="hook-foot">
                    {/* 只测这一条。上面那颗「发送测试」会把每条已配置的各发一遍，
                        配了五条的时候，点一下团队群就收到五条。 */}
                    <button
                      type="button"
                      className="btn btn-tiny"
                      onClick={() => testHook(index)}
                    >
                      {m.testThis}
                    </button>
                    {hookTestNotice?.index === index && (
                      <span className="hint">{hookTestNotice.text}</span>
                    )}
                    {/* 最近一次结果。目标为空时无从匹配，不渲染 —— 宁可什么都不显示，
                        也不要拿别的钩子的结果显示在这里。 */}
                    {configured && (
                      <span className="hook-result mono">
                        {attempt ? attemptLine(m, attempt, now) : m.neverFired}
                      </span>
                    )}
                  </div>
                </div>
              );
            })}

            {/* 「发送测试」是这一轮补上的**关键**一件：没有它，用户配完只能等
                下一次真实跃迁，而「等不到」和「发失败」从外面看一模一样。 */}
            <div className="row">
              <button type="button" className="btn" onClick={sendTest}>
                {m.sendTest}
              </button>
              {testNotice && <span className="hint">{testNotice}</span>}
            </div>
            <button type="button" className="btn" onClick={() => addHook()}>
              {m.addHook}
            </button>
            <p className="hint">{m.hooksHint}</p>
            <p className="hint">{m.commandHint}</p>
            <p className="hint">{m.presetHint}</p>
            <p className="hint">{m.hookGroupsHint}</p>
            <p className="hint">{m.headersHint}</p>

            {/* ---- 物理灯（WLED）----
                挂在「转发」页里而不是新开一个页签：它和出站钩子是同一件事 ——
                SignalHub 主动往外发，区别只是发的东西不一样（那边发一段文字，
                这边发一个颜色）。为一个功能多开一个页签的成本比这个功能本身还大。 */}
            <div className="section dense">
              <div className="section-title">{m.devicesTitle}</div>
              {settings.devices.length === 0 && (
                <p className="empty">{m.noDevices}</p>
              )}
              {settings.devices.map((device, index) => {
                const shown =
                  deviceDraft?.index === index ? deviceDraft.value : device.host;
                const configured = device.host.trim().length > 0;
                // 日志里认一台灯用的话（`devices::target`）—— 两边必须一模一样，
                // 不然这里会显示成「还没触发过」，而日志里明明有记录。
                const attempt = configured
                  ? lastAttemptFor(outboundLog, `WLED ${device.host.trim()}`)
                  : undefined;

                return (
                  <div className="hook" key={index}>
                    <div className="hook-head">
                      <span className="hook-title">
                        {m.deviceN(index + 1)}
                        {!configured && (
                          <span className="hook-warn">{m.noTarget}</span>
                        )}
                      </span>
                      <button
                        type="button"
                        className="btn btn-tiny"
                        onClick={() =>
                          setDevices(
                            settings.devices.filter((_, i) => i !== index),
                          )
                        }
                      >
                        {m.delete}
                      </button>
                    </div>

                    <input
                      className="input mono"
                      spellCheck={false}
                      placeholder={m.devicePlaceholder}
                      value={shown}
                      onChange={(event) =>
                        setDeviceDraft({ index, value: event.target.value })
                      }
                      onBlur={commitDeviceDraft}
                      onKeyDown={(event) => {
                        if (event.key === "Enter") event.currentTarget.blur();
                      }}
                    />

                    {/* 最近一次结果。地址空着时无从匹配，不渲染。 */}
                    {configured && (
                      <span className="hook-result mono">
                        {attempt ? attemptLine(m, attempt, now) : m.neverFired}
                      </span>
                    )}
                  </div>
                );
              })}
              <button type="button" className="btn" onClick={addDevice}>
                {m.addDevice}
              </button>
              <p className="hint">{m.devicesHint}</p>
            </div>
          </>
        );
      }

      case "system": {
        // 「现在什么情况」一句话，优先级从上到下：正在装的优先级最高（它最不可
        // 打断），然后是下载中、失败、检查中、有新版本、已是最新。没查过就什么都不
        // 说 —— 空着好过写一句「未知」。
        const updateNote = update.installing
          ? m.updateInstalling
          : update.progress
            ? m.updateDownloading(progressLabel(update.progress))
            : update.failure
              ? m.updateFailed(update.failure)
              : update.checking
                ? m.checkingUpdate
                : update.state.error
                  ? m.updateFailed(update.state.error)
                  : update.state.available
                    ? m.updateAvailable(update.state.available.version)
                    : update.state.checked_at_ms > 0
                      ? m.updateLatest
                      : null;
        const updatePercent = update.progress
          ? update.progress.installing
            ? 100
            : (percent(update.progress) ?? 0)
          : 0;
        return (
          <>
            <PageHeader title={m.tabSystem} hint={m.pageHint.system} />
            <LocalTabs
              label={m.tabSystem}
              value={systemSub}
              onChange={setSystemSub}
              items={[
                { id: "general" as const, label: m.systemTabGeneral },
                { id: "update" as const, label: m.systemTabUpdate },
                { id: "data" as const, label: m.systemTabData },
                { id: "developer" as const, label: m.systemTabDeveloper },
              ]}
            />

            {systemSub === "general" && (
              <LocalPanel id="general">
                <Row label={m.launchAtLogin}>
                  <Switch
                    on={toggles.autostart}
                    onChange={(on) => {
                      setError(null);
                      setAutostart(on).catch(reported);
                    }}
                  />
                </Row>
                {/* 语言：auto 跟随系统，由前端把 navigator.language 解析成 zh / en 后推给 Rust */}
                <Row label={m.language} onReset={resetFor(settings, "locale", patch)}>
                  <div className="seg">
                    <button
                      type="button"
                      data-active={settings.locale === "auto"}
                      onClick={() => patch({ locale: "auto" })}
                    >
                      {m.langAuto}
                    </button>
                    <button
                      type="button"
                      data-active={settings.locale === "zh"}
                      onClick={() => patch({ locale: "zh" })}
                    >
                      {m.langZh}
                    </button>
                    <button
                      type="button"
                      data-active={settings.locale === "en"}
                      onClick={() => patch({ locale: "en" })}
                    >
                      {m.langEn}
                    </button>
                  </div>
                </Row>

                {/* 主题：与语言同构，auto 跟随系统，实际外观由 lib/theme.ts 解析。
                    下面那行 hint 不能删 —— 灯和收件箱故意不跟主题，不写清楚的话
                    用户切了开关会以为灯没变色是坏了。 */}
                <Row label={m.theme} onReset={resetFor(settings, "theme", patch)}>
                  <div className="seg">
                    <button
                      type="button"
                      data-active={settings.theme === "auto"}
                      onClick={() => patch({ theme: "auto" })}
                    >
                      {m.themeAuto}
                    </button>
                    <button
                      type="button"
                      data-active={settings.theme === "light"}
                      onClick={() => patch({ theme: "light" })}
                    >
                      {m.themeLight}
                    </button>
                    <button
                      type="button"
                      data-active={settings.theme === "dark"}
                      onClick={() => patch({ theme: "dark" })}
                    >
                      {m.themeDark}
                    </button>
                  </div>
                </Row>
                <p className="hint">{m.themeHint}</p>

                <p className="hint">{m.systemHintTray}</p>
                {/* 空串 = 快捷键没抢到 / 还没读到。这时候**不能**用「快捷键」三个字
                    兜底，那会教用户按一个按不出来的键（穿透下窗口点不到，没法自查）。 */}
                <p className="hint">
                  {m.systemHintPassThrough(toggles.pass_through_shortcut)}
                </p>

                {/* 全局快捷键。**抢不到的那一个必须说出来** —— 一个按了没反应的键，
                    用户只会以为是 SignalHub 坏了（注册失败只写 stderr，从 Dock 启动
                    的话根本没地方看）。 */}
                <div className="section dense">
                  <div className="section-title">{m.shortcutsTitle}</div>
                  {shortcuts.map((shortcut) => (
                    <div className="row" key={shortcut.action}>
                      <span>
                        {m.shortcutActions[shortcut.action] ?? shortcut.action}
                        {/* 认不出来的动作名照原样显示：多一个动作不该让这一行消失 */}
                        {!shortcut.ok && (
                          <span className="hook-warn">{m.shortcutTaken}</span>
                        )}
                      </span>
                      <span className="mono">{shortcut.label}</span>
                    </div>
                  ))}
                  <p className="hint">{m.shortcutsHint}</p>
                </div>

                {/* 展示模式：手动触发的独立大屏窗口。放在「常规」而不是「外观」，
                    因为它和穿透、快捷键同属全局动作；按钮文案跟着 toggles.stage 走
                    —— 托盘菜单和全局快捷键也能改这个状态。 */}
                <div className="section dense">
                  <div className="section-title">{m.stage.title}</div>
                  <div className="row-start">
                    <button
                      type="button"
                      className="btn"
                      onClick={() => {
                        setError(null);
                        setStage(!toggles.stage).catch(reported);
                      }}
                    >
                      {toggles.stage ? m.stage.exit : m.stage.enter}
                    </button>
                    {toggles.stage_shortcut && (
                      <span className="mono">{toggles.stage_shortcut}</span>
                    )}
                  </div>
                  <p className="hint">{m.stage.hint}</p>

                  {/* 四项全部只影响大屏那一屏，不改窗口几何。前三项是「投出去
                      多少 / 怎么排 / 多大字」，第四项是纯新增的一层观感。
                      放在按钮下面而不是另起一页：它们只在打开展示模式后才看得见，
                      单独一页会让人以为不打开也能调出效果。 */}
                  <Row
                    label={m.stage.detail}
                    hint={m.stage.detailHint}
                    onReset={resetFor(settings, "stage_detail", patch)}
                  >
                    <div className="seg">
                      {stageDetailOptions(m).map((choice) => (
                        <button
                          key={choice.value}
                          type="button"
                          data-active={settings.stage_detail === choice.value}
                          onClick={() => patch({ stage_detail: choice.value })}
                        >
                          {choice.label}
                        </button>
                      ))}
                    </div>
                  </Row>

                  <Row
                    label={m.stage.layout}
                    hint={m.stage.layoutHint}
                    onReset={resetFor(settings, "stage_layout", patch)}
                  >
                    <div className="seg">
                      {stageLayoutOptions(m).map((choice) => (
                        <button
                          key={choice.value}
                          type="button"
                          data-active={settings.stage_layout === choice.value}
                          onClick={() => patch({ stage_layout: choice.value })}
                        >
                          {choice.label}
                        </button>
                      ))}
                    </div>
                  </Row>

                  <Row
                    label={m.stage.scale}
                    hint={m.stage.scaleHint}
                    onReset={resetFor(settings, "stage_scale", patch)}
                  >
                    <div className="seg">
                      {stageScaleOptions(m).map((choice) => (
                        <button
                          key={choice.value}
                          type="button"
                          data-active={settings.stage_scale === choice.value}
                          onClick={() => patch({ stage_scale: choice.value })}
                        >
                          {choice.label}
                        </button>
                      ))}
                    </div>
                  </Row>

                  <Row
                    label={m.stage.activityOn}
                    hint={m.stage.activityHint}
                    onReset={resetFor(settings, "stage_activity", patch)}
                  >
                    <Switch
                      on={settings.stage_activity}
                      onChange={(on) => patch({ stage_activity: on })}
                    />
                  </Row>
                </div>
              </LocalPanel>
            )}

            {/* 更新和体检同属「这台机器现在好不好」：体检回答「有没有坏」，
                更新回答「是不是旧了」。放在同一子页比散在两处更容易想起来查。 */}
            {systemSub === "update" && (
              <LocalPanel id="update">
                {/* 发版前自检摆在最上面：这一子页剩下的都是「改设置」，而体检是
                    「先看一眼有没有坏」，顺序不该倒过来。 */}
                <HealthCard
                  m={m}
                  checks={healthChecks}
                  running={healthRunning}
                  onRun={runHealth}
                  onCopy={copyHealth}
                  copied={copied === "health"}
                />

                {/* 自动更新。**只在 macOS 上真的能用**（原因见 Rust 侧 update.rs 顶部），
                    别的平台如实说「请手动下载」，而不是摆一个点了没反应的按钮。
                    另：**装永远由用户点** —— 检查可以自动，装不行。 */}
                <div className="section dense">
                  <div className="row">
                    <span>{m.updateTitle}</span>
                    {/* 版本号是 Rust 那边读的运行时常量。第一帧还没回来时**不画** ——
                        宁可暂时空着，也不要闪一个「当前版本 v」。 */}
                    <span className="mono">
                      {update.state.current && m.updateCurrent(update.state.current)}
                    </span>
                  </div>
                  {update.state.supported ? (
                    <>
                      {updateNote && <p className="hint">{updateNote}</p>}
                      {update.progress && (
                        <div
                          className="update-line"
                          data-installing={update.progress.installing}
                        >
                          <div
                            className="update-bar"
                            data-installing={update.progress.installing}
                          >
                            <span style={{ width: `${updatePercent}%` }} />
                          </div>
                        </div>
                      )}
                      <div className="row-start">
                        <button
                          type="button"
                          className="btn btn-tiny"
                          disabled={update.checking || update.installing}
                          onClick={update.check}
                        >
                          {update.checking ? m.checkingUpdate : m.checkUpdate}
                        </button>
                        {update.state.available && !update.installing && (
                          <button
                            type="button"
                            className="btn btn-tiny"
                            onClick={update.install}
                          >
                            {m.updateDownloadInstall}
                          </button>
                        )}
                      </div>
                      <p className="hint">{m.updateHint}</p>
                      {update.state.available?.notes && (
                        <>
                          <button
                            type="button"
                            className="disclosure"
                            aria-expanded={notesOpen}
                            onClick={() => setNotesOpen((open) => !open)}
                          >
                            <span className="caret" aria-hidden="true">
                              {notesOpen ? "▾" : "▸"}
                            </span>
                            <span className="disclosure-title">{m.updateNotes}</span>
                          </button>
                          {notesOpen && (
                            <pre className="updatenotes mono">
                              {update.state.available.notes}
                            </pre>
                          )}
                        </>
                      )}
                    </>
                  ) : (
                    <>
                      {/* 原因由 Rust 按平台 / 安装版给出：portable 说「换安装版」，
                          Linux 说「没验过」，而不是一句笼统的「不支持」。 */}
                      <p className="hint">
                        {m.updateUnsupported}
                        {update.state.unsupported_reason}
                      </p>
                      <div className="row-start">
                        <button
                          type="button"
                          className="btn btn-tiny"
                          onClick={() => invoke("open_releases").catch(reported)}
                        >
                          {m.openReleases}
                        </button>
                      </div>
                    </>
                  )}
                </div>

                {/* 内网 / 代理：连不上 GitHub、或公司给了更新镜像时用。公网三项全空，
                    和加这些设置之前一字不差。放在更新区下面而不是「接入」页 —— 它改的是
                    更新这一个出口，不是上报。 */}
                <div className="section dense">
                  <div className="row">
                    <span>{m.updateSourceTitle}</span>
                  </div>
                  <input
                    className="input mono"
                    spellCheck={false}
                    placeholder={m.updateEndpoint}
                    aria-label={m.updateEndpoint}
                    title={m.updateEndpointHint}
                    value={updateDraft.endpoint}
                    onChange={(event) =>
                      setUpdateDraft((draft) => ({
                        ...draft,
                        endpoint: event.target.value,
                      }))
                    }
                    onBlur={() => commitUpdateDraft("endpoint")}
                    onKeyDown={(event) => {
                      if (event.key === "Enter") event.currentTarget.blur();
                    }}
                  />
                  <p className="hint">{m.updateEndpointHint}</p>
                  <input
                    className="input mono"
                    spellCheck={false}
                    placeholder={m.updateProxy}
                    aria-label={m.updateProxy}
                    title={m.updateProxyHint}
                    value={updateDraft.proxy}
                    onChange={(event) =>
                      setUpdateDraft((draft) => ({
                        ...draft,
                        proxy: event.target.value,
                      }))
                    }
                    onBlur={() => commitUpdateDraft("proxy")}
                    onKeyDown={(event) => {
                      if (event.key === "Enter") event.currentTarget.blur();
                    }}
                  />
                  <p className="hint">{m.updateProxyHint}</p>
                  <Row label={m.updateNoProxy} hint={m.updateNoProxyHint}>
                    <Switch
                      on={settings.update_no_proxy}
                      onChange={(on) => patch({ update_no_proxy: on })}
                      disabled={!settings.update_endpoint && !settings.update_proxy}
                      title={m.updateNoProxyHint}
                      label={m.updateNoProxy}
                    />
                  </Row>
                  <p className="hint">{m.updateSourceHint}</p>
                </div>
              </LocalPanel>
            )}

            {systemSub === "data" && (
              <LocalPanel id="data">
                {/* 这两个原先挂在顶部栏上。搬到这一子页是因为它们是**诊断入口**
                    （看配置、看日志），而这一页本来就是「系统层面的事」——
                    而顶部栏那个位置现在归左栏了，留在那儿等于占着每一页。
                    用 `row-start` 而不是 `row`：后者是「标签在左、控件在右」的
                    两端分布，两个并列按钮用它会被拆到两头。 */}
                <div className="section section-flush dense">
                  <div className="row-start">
                    <button
                      type="button"
                      className="btn btn-tiny"
                      onClick={() =>
                        invoke("open_app_dir", { what: "config" }).catch(reported)
                      }
                    >
                      {m.openConfigDir}
                    </button>
                    <button
                      type="button"
                      className="btn btn-tiny"
                      onClick={() =>
                        invoke("open_app_dir", { what: "log" }).catch(reported)
                      }
                    >
                      {m.openLogs}
                    </button>
                  </div>
                  {/* 把日志的尾巴直接摆出来，省掉「打开文件、拉到最后、找时间」那一串。
                      它回答的是「接了但灯不亮」里最难自己查到的那一半：**事件到底有没有
                      从智能体那边打过来**。
                      和「接入」页那个「试一下」是互补的 —— 那个测的是 app 内部那一段
                      （亮得起来就说明聚合、窗口、推送都是活的），这一段测的是智能体 →
                      HTTP 那一段。两边都通才是真的通。 */}
                  <div className="row">
                    <span>{m.diagLogTitle}</span>
                    <button type="button" className="btn btn-tiny" onClick={refreshLog}>
                      {m.diagRefresh}
                    </button>
                  </div>
                  <p className="hint">{m.diagLogHint}</p>
                  {logLines.length === 0 ? (
                    <p className="hint">{m.diagLogEmpty}</p>
                  ) : (
                    <pre className="hooklog mono">{logLines.join("\n")}</pre>
                  )}
                </div>

                {/* 配置备份。和上面那节是同一类（文件层面的事），但单独一节 ——
                    它有一句要读的说明，而上面那两个只是两个诊断入口。 */}
                <div className="section dense">
                  <div className="row-start">
                    <button type="button" className="btn btn-tiny" onClick={exportConfig}>
                      {m.exportConfig}
                    </button>
                    <button type="button" className="btn btn-tiny" onClick={importConfig}>
                      {m.importConfig}
                    </button>
                  </div>
                  <p className="hint">{backupNotice ?? m.configBackupHint}</p>
                </div>

                {/* 彻底卸载。和「退出」的区别写清楚：退出只是停，这里会删。
                    三段式把「会删什么」摆在确认按钮之前 —— 不可恢复的操作，
                    让用户自己看清清单比一句警告有用。 */}
                <div className="section dense">
                  <div className="row">
                    <span>{m.uninstall}</span>
                    <button
                      type="button"
                      className="btn btn-tiny"
                      onClick={openUninstall}
                      disabled={uninstallStage === "working"}
                    >
                      {m.uninstallReview}
                    </button>
                  </div>
                  <p className="hint">{m.uninstallHint}</p>

                  {uninstallFailure && (
                    <p className="error">{m.uninstallFailed(uninstallFailure)}</p>
                  )}

                  {uninstallStage === "preview" && uninstallPreview && (
                    <div className="uninstall-box">
                      <p className="hint">{m.uninstallPreviewTitle}</p>
                      <p className="mono">{uninstallPreview.data_dir || m.uninstallPreviewEmpty}</p>
                      {uninstallPreview.entries.length > 0 && (
                        <ul className="uninstall-list mono">
                          {uninstallPreview.entries.map((entry) => (
                            <li key={entry}>{entry}</li>
                          ))}
                        </ul>
                      )}
                      {uninstallPreview.hooks.length > 0 && (
                        <p className="hint">
                          {m.uninstallHookLabel}: {uninstallPreview.hooks.join(", ")}
                        </p>
                      )}
                      <p className="hint">
                        {uninstallPreview.autostart
                          ? m.uninstallAutostartOn
                          : m.uninstallAutostartOff}
                      </p>
                      <div className="row-start">
                        <button
                          type="button"
                          className="btn danger"
                          onClick={() => setUninstallStage("confirm")}
                        >
                          {m.uninstallConfirm}
                        </button>
                        <button
                          type="button"
                          className="btn btn-tiny"
                          onClick={() => setUninstallStage("closed")}
                        >
                          {m.uninstallCancel}
                        </button>
                      </div>
                    </div>
                  )}

                  {uninstallStage === "confirm" && (
                    <div className="uninstall-box">
                      <div className="row-start">
                        <button
                          type="button"
                          className="btn danger armed"
                          onClick={runUninstall}
                        >
                          {m.uninstallConfirmAgain}
                        </button>
                        <button
                          type="button"
                          className="btn btn-tiny"
                          onClick={() => setUninstallStage("preview")}
                        >
                          {m.uninstallCancel}
                        </button>
                      </div>
                    </div>
                  )}

                  {uninstallStage === "working" && (
                    <p className="hint">{m.uninstallWorking}</p>
                  )}

                  {uninstallStage === "done" && uninstallReport && (
                    <div className="uninstall-box">
                      <p>{m.uninstallDone}</p>
                      <p className="hint">{m.uninstallDoneHint}</p>
                      {(!uninstallReport.data_dir_removed ||
                        uninstallReport.hooks_failed.length > 0) && (
                        <>
                          <p className="error">{m.uninstallPartial}</p>
                          <ul className="uninstall-list">
                            {uninstallReport.hooks_failed.map(([id, reason]) => (
                              <li key={id}>
                                {id}: {reason}
                              </li>
                            ))}
                            {!uninstallReport.data_dir_removed && (
                              <li>{uninstallReport.data_dir}</li>
                            )}
                          </ul>
                        </>
                      )}
                      <div className="row-start">
                        <button
                          type="button"
                          className="btn btn-tiny"
                          onClick={() => invoke("quit").catch(reported)}
                        >
                          {m.uninstallDoneQuit}
                        </button>
                      </div>
                    </div>
                  )}
                </div>
              </LocalPanel>
            )}

            {/* 开发者面板。所有按钮走的是产品自己的上报 / 设置 / 面板链路，
                不是另画一层假界面 —— 看到的就是真实行为。模拟会话一律带
                `dev:` 前缀（Rust 侧按它整批清），用完一键撤走。 */}
            {systemSub === "developer" && (
              <LocalPanel id="developer">
                <p className="hint">{m.dev.caution}</p>

                <div className="section dense">
                  <div className="section-title">{m.dev.stateTitle}</div>
                  <div className="row-start">
                    {DEV_STATES.map((state) => (
                      <button
                        key={state}
                        type="button"
                        className="btn btn-tiny"
                        onClick={() => {
                          setError(null);
                          setDevNotice("");
                          invoke("dev_report", {
                            state,
                            // 同一个 session 反复上报 = 一个会话在切状态；若每个
                            // 状态各占一个 session，旧的还没到期时聚合取最高，点
                            // working 看到的仍是之前 error 的红色。
                            session: `${DEV_SESSION_PREFIX}state`,
                            group: "dev",
                            message: signalLabel(lang, state),
                            ttlMs: DEV_TTL_MS[devTtl],
                          }).catch(reported);
                        }}
                      >
                        {signalLabel(lang, state)}
                      </button>
                    ))}
                  </div>
                  <Row label={m.dev.ttlLabel}>
                    <div className="seg">
                      {DEV_TTLS.map((id) => (
                        <button
                          key={id}
                          type="button"
                          data-active={devTtl === id}
                          onClick={() => setDevTtl(id)}
                        >
                          {id === "short"
                            ? m.dev.ttlShort
                            : id === "medium"
                              ? m.dev.ttlMedium
                              : m.dev.ttlLong}
                        </button>
                      ))}
                    </div>
                  </Row>
                  <p className="hint">{m.dev.stateHint}</p>
                </div>

                <div className="section dense">
                  <div className="section-title">{m.dev.scenarioTitle}</div>
                  <div className="row-start">
                    {DEV_SCENARIOS.map((scenario) => (
                      <button
                        key={scenario.id}
                        type="button"
                        className="btn btn-tiny"
                        onClick={() => {
                          setError(null);
                          setDevNotice("");
                          Promise.all(
                            scenario.sessions.map((spec) =>
                              invoke("dev_report", {
                                state: spec.state,
                                session: devSessionId(spec),
                                group: spec.group,
                                message: spec.message,
                                ttlMs: DEV_TTL_MS[devTtl],
                              }),
                            ),
                          ).catch(reported);
                        }}
                      >
                        {m.dev.scenarioNames[scenario.id] ?? scenario.id}
                      </button>
                    ))}
                  </div>
                  <p className="hint">{m.dev.scenarioHint}</p>
                </div>

                <div className="section dense">
                  <div className="section-title">{m.dev.lightsTitle}</div>
                  <div className="row-start">
                    {DEV_LIGHT_IDS.map((id) => (
                      <button
                        key={id}
                        type="button"
                        className="btn btn-tiny"
                        onClick={() => patch({ sign_lights: DEV_LIGHT_PRESETS[id]! })}
                      >
                        {m.dev.lightNames[id] ?? id}
                      </button>
                    ))}
                  </div>
                  <p className="hint">{m.dev.lightsHint}</p>
                </div>

                <div className="section dense">
                  <div className="section-title">{m.dev.inboxTitle}</div>
                  <div className="row-start">
                    <button
                      type="button"
                      className="btn btn-tiny"
                      onClick={() => {
                        setError(null);
                        invoke("dev_open_inbox", { tab: "inbox" }).catch(reported);
                      }}
                    >
                      {m.dev.openInbox}
                    </button>
                  </div>
                  <p className="hint">{m.dev.inboxHint}</p>
                </div>

                <div className="section dense">
                  <div className="section-title">{m.dev.messagesTitle}</div>
                  <div className="row-start">
                    <button
                      type="button"
                      className="btn btn-tiny"
                      onClick={() => {
                        setError(null);
                        invoke("dev_callme_inject", {
                          messages: m.dev.messageEntries,
                        })
                          .then(() =>
                            invoke("dev_open_inbox", { tab: "messages" }),
                          )
                          .catch(reported);
                      }}
                    >
                      {m.dev.injectMessages}
                    </button>
                    <button
                      type="button"
                      className="btn btn-tiny"
                      onClick={() => {
                        setError(null);
                        invoke("dev_callme_clear").catch(reported);
                      }}
                    >
                      {m.dev.clearMessages}
                    </button>
                  </div>
                  <p className="hint">{m.dev.messagesHint}</p>
                </div>

                <div className="section dense">
                  <div className="row-start">
                    <button
                      type="button"
                      className="btn btn-tiny"
                      onClick={() => {
                        setError(null);
                        invoke<number>("dev_clear_sessions")
                          .then((count) => setDevNotice(m.dev.clearedSessions(count)))
                          .catch(reported);
                      }}
                    >
                      {m.dev.clearSessions}
                    </button>
                    {devNotice && <span className="hint">{devNotice}</span>}
                  </div>
                </div>
              </LocalPanel>
            )}
          </>
        );
      }

      default: {
        // 在 `settingsNavigation.ts` 里登记了页签、却忘了在这里写内容时，
        // 这一行会编译不过 —— 比「点进去一片空白」好查得多。加页签时顺手写。
        const missing: never = tab;
        return missing;
      }
    }
  };

  return (
    // 颜色变量挂在根上，会话列表里的状态点因此和灯球一致
    <div className="settings" style={colorVars(settings)}>
      <h1 data-state={snapshot.aggregate}>
        <span className="state-dot" />
        {signalLabel(lang, snapshot.aggregate)}
        {/* 右端这一簇整体靠右：计数和放大镜各自 `margin-left: auto` 的话，
            两者会平分空白，计数就跑到中间去了。 */}
        <span className="headline-tools">
          {snapshot.groups.length > 0 && (
            <span className="headline-count">
              {m.groupsAndSessions(snapshot.groups.length, sessionCount)}
            </span>
          )}
          {/* 找设置项：放在标题这一行的右端，因为它属于「整个面板」而不属于某一页。
              默认收起，按一下才在内容区顶上长出那条输入框 —— 常驻一个输入框，本身
              就是这页要减掉的那种堆砌。⌘F 也能叫出来（见上面的 keydown）。 */}
          <button
            type="button"
            className="row-filter-toggle"
            data-active={filterOpen || undefined}
            title={m.rowFilterHint}
            aria-label={m.rowFilterHint}
            aria-expanded={filterOpen}
            onClick={() => {
              setFilterOpen((open) => !open);
              if (filterOpen) setRowQuery("");
            }}
          >
            <Icon name="search" size={12} />
          </button>
        </span>
      </h1>
      {/* 没有提示文本时整段不渲染 —— 否则会白占一行高度 */}
      {(snapshot.paused || snapshot.message) && (
        <p className="headline-message">
          {snapshot.paused ? m.pausedBanner : snapshot.message}
        </p>
      )}

      {/* 「今日各状态时长」搬去了「历史」页顶部：它是回顾数据，不该在每页占一行
          （见 docs/settings-redesign-plan.md 4.2）。顶部只留全局状态。 */}

      {/* 两栏：左栏是「去哪儿」（五组默认折叠的页签 + 沉底的「系统」 + 底部的
          全局开关），右栏是内容。
          原先页签横排在顶部、内容区写死 495px 高 —— 那个高度得手写一个「够大
          又不过分大」的数，改内容就得重新量。改成 flex 之后这条性质由结构保证。 */}
      <div className="settings-body">
        <nav className="rail">
          {/* 十几个页签里找东西，靠肉眼扫太慢。搜索只过滤左栏，回车跳第一个
              匹配项，Esc 清空 —— 不抢焦点、不改右栏内容。
              它放在 `.rail-nav` **外面**：页签再多，搜索框也钉在顶上，
              不会跟着列表一起被滚走。 */}
          <input
            className="rail-search"
            type="search"
            value={query}
            placeholder={m.railSearch}
            aria-label={m.railSearch}
            onChange={(event) => setQuery(event.target.value)}
            onKeyDown={onSearchKeyDown}
          />
          <div className="rail-nav">
            {noMatches && <p className="rail-empty">{m.railSearchEmpty}</p>}
            {visibleGroups.map((group) => {
              const open = isOpen(group.id);
              const unread = unreadInGroup(group);
              return (
                <div className="rail-group" key={group.id}>
                  {/* 组标题现在**是按钮**，但只做一件事：展开 / 收起自己那几页。
                      它仍然不导航 —— 点一下「灯」直接跳到某一页会让人以为漏了
                      一层。折叠时组里的未读点提到标题上，免得提醒一起被收走。 */}
                  <button
                    type="button"
                    className="rail-group-toggle"
                    aria-expanded={open}
                    aria-controls={open ? `rail-group-${group.id}` : undefined}
                    onClick={() => {
                      if (!searching) toggleGroup(group.id);
                    }}
                  >
                    <Icon name="chevron" size={11} className="rail-chevron" />
                    <span>{group.title}</span>
                    {!open && unread > 0 && (
                      <span className="rail-dot" aria-hidden="true" />
                    )}
                  </button>
                  {open && (
                    <div className="rail-group-items" id={`rail-group-${group.id}`}>
                      {group.entries.map((entry) => {
                        // 未读只挂在「留言」和「聊天室」上（阅读的那两页），不挂在
                        // 配置页 —— 提醒要指向用户真正要读的地方。它是纯视觉提示，
                        // 所以并进按钮的可读名里，不单独发音。
                        const itemUnread =
                          entry.id === "messages"
                            ? callmeUnread
                            : entry.id === "rooms"
                              ? roomsUnread
                              : 0;
                        return (
                          <button
                            key={entry.id}
                            type="button"
                            className="rail-item"
                            data-active={tab === entry.id}
                            aria-current={tab === entry.id ? "page" : undefined}
                            aria-label={
                              itemUnread > 0
                                ? `${entry.label} · ${m.callme.unread(itemUnread)}`
                                : undefined
                            }
                            onClick={() => setTab(entry.id)}
                          >
                            <Icon name={entry.icon} size={13} />
                            <span>{entry.label}</span>
                            {itemUnread > 0 && (
                              <span className="rail-dot" aria-hidden="true" />
                            )}
                          </button>
                        );
                      })}
                    </div>
                  )}
                </div>
              );
            })}

          </div>

          {/* 系统沉在最下面：它不属于上面任何一组，塞进去就得为它编一个它并不
              属于的标题。它和下面的暂停开关都在滚动区**外面**，所以页签再多
              也不会被挤到「退出」上面去（0.4.4 就是这么叠上的）。 */}
          {showSystem && (
            <div className="rail-bottom">
              <button
                type="button"
                className="rail-item"
                data-active={tab === "system"}
                aria-current={tab === "system" ? "page" : undefined}
                onClick={() => setTab("system")}
              >
                <Icon name="sliders" size={13} />
                <span>{m.tabSystem}</span>
              </button>
            </div>
          )}

          {/* 全局入口压在最下面：它不是一个页签，是一个开关 —— 放在这一组里
              会让人以为切过去能看到别的东西。 */}
          <div className="rail-foot">
            <label className="row" title={m.pauseHint}>
              <span className="muted-text">{m.pauseMonitoring}</span>
              <Switch on={snapshot.paused} onChange={setPaused} />
            </label>
          </div>
        </nav>

        {/* key 让切页时重挂内容：滚动回到顶部，顺带重播 page-in 入场。
            表单都是受控的（值来自 settings / draft），重挂不会丢输入。 */}
        <div className="page dense" key={tab} ref={pageRef}>
          {/* 筛选条吸在内容区顶端：往下翻的时候还得能改关键字，否则「筛完」和
              「翻页」就不能同时做。背景必须不透明 —— 它要盖住滚上来的内容。 */}
          {filterOpen && (
            <div className="row-filter">
              <Icon name="search" size={11} className="row-filter-icon" />
              <input
                ref={rowFilterRef}
                className="row-filter-input"
                type="search"
                value={rowQuery}
                placeholder={m.rowFilterPlaceholder}
                aria-label={m.rowFilterPlaceholder}
                onChange={(event) => setRowQuery(event.target.value)}
                onKeyDown={(event) => {
                  if (event.key !== "Escape") return;
                  // Esc 先清空再关：一次 Esc 就从「筛着」回到「没筛」，不用按两下
                  if (rowQuery) setRowQuery("");
                  else setFilterOpen(false);
                }}
              />
              {rowQuery && (
                <span className="row-filter-count">
                  {rowHits > 0 ? m.rowFilterCount(rowHits) : m.rowFilterNone}
                </span>
              )}
              <button
                type="button"
                className="row-filter-close"
                title={m.rowFilterClose}
                aria-label={m.rowFilterClose}
                onClick={() => {
                  setFilterOpen(false);
                  setRowQuery("");
                }}
              >
                ×
              </button>
            </div>
          )}
          {page()}
        </div>
      </div>

      {error && <p className="error">{error}</p>}

      <div className="footer">
        <label className="quit-row" title={m.quitHint}>
          <button
            type="button"
            className={quitArmed ? "btn danger armed" : "btn danger"}
            onClick={() => {
              if (!quitArmed) {
                setQuitArmed(true);
                return;
              }
              void invoke("quit").catch(reported);
            }}
          >
            {quitArmed ? m.quitConfirm : m.quit}
          </button>
          {quitArmed && <span className="muted-text">{m.quitHint}</span>}
        </label>
        {/* 没有保存按钮：每改一项就写盘。这句常驻在页脚右侧，省得有人改完还在找
            「确定」；退出按钮留在左边，和前面那条状态栏的灰色说明保持一个气质。 */}
        <span className="footer-note">{m.autosaveNote}</span>
      </div>
    </div>
  );
}
