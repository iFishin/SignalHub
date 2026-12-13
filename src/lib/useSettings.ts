import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { inTauri } from "./env";
import type { SignalState } from "./types";

/**
 * 圆点形状。默认 circle 时 permission / error 会额外画成圆角方（色盲友好）。
 * 0.6.5 从三档扩到六档，旧值仍然是合法的（枚举只往后加）。
 */
export type Shape = "circle" | "rounded" | "ring" | "square" | "diamond" | "capsule";

/** 配色预设。给预设而不是任意取色 —— 红=危险、黄=注意是有语义的。 */
export type Palette = "default" | "colorblind" | "vivid";

/**
 * 牌面质感五档。取值与 Rust `config.rs` 的同名枚举一一对应（`lowercase`），
 * 也和外层 `lamp.css` 的 `[data-sign-*]` 规则一一对应 —— **三处必须同名**，
 * 改名要一起改，否则表现是「设置点了没反应」，界面上看不出任何线索。
 *
 * 为什么是枚举而不是滑杆：这五样各自只有几种「本来就好看」的取值（圆角
 * 0.18 和 0.22 的差别没人看得出来），连续滑杆只会让人反复微调到怀疑自己。
 */
export type SignRadius = "square" | "soft" | "standard" | "round";
export type SignBorder = "none" | "hairline" | "strong";
/**
 * 牌面底色。取值与 Rust `config.rs::SignTint` 一一对应。
 *
 * **前四档是深色牌，后四档是浅色牌，两者不是「同一族里浅一点」的关系**：
 * 浅色档同时把字色、分隔线、内部叠色翻成深色（见 `lamp.css` 的
 * `[data-sign-tint]` 选择器组与 `--sign-ink-rgb`）。四种浅底共用同一组翻片
 * 变量，只各自覆盖基色 —— 所以它们不能和「描边 / 透明度」自由组合出
 * 「浅底浅字」，那是刻意的：两个轴能拼出来的组合里有一半不可读。
 */
export type SignTint =
  | "graphite"
  | "black"
  | "warm"
  | "slate"
  | "paper"
  | "ivory"
  | "frost"
  | "mist";
export type SignText = "compact" | "standard" | "large";
/** `auto` = 需要你动手的那几块牌更实、其余退后一档；`flat` = 所有牌同等分量。 */
export type SignEmphasis = "auto" | "flat";
/** 牌内字体：`system` = 系统无衬线（现状）；`mono` = 整块牌换成等宽。 */
export type SignFont = "system" | "mono";
/**
 * 一条边怎么亮。
 *
 * 0.6.5 之前全局只有一个 `SignEdge`，四档描述的是**一条轨铺多大范围**；现在
 * 上下是两枚独立的行沿短刻线，四档只是同一枚刻线的长短与明暗（0.6.7：不画渐变、
 * 不画发光、不画第二圈线）。**key 一个没改** —— `off` / `line` / `fade` / `glow`
 * 是落盘值，改了旧配置就迁移；变的只是界面上的叫法。
 */
export type EdgeLight = "off" | "line" | "glow" | "fade";

/** 行尾四格里的一枚微记号表达什么。配置键仍是 tl/tr/br/bl（旧设置不迁移）。 */
export type SignCorner =
  | "empty"
  | "state"
  | "pinned"
  | "muted"
  | "stale"
  | "passthrough"
  // 最近完成：条件灯，没有未读回执时整个不画。和 Rust 的 SignCorner::Finished
  // 是同一个键（serde lowercase），两端都要加。
  | "finished";

/** 六个灯位里的一个：画成什么样 + 凭什么亮 + 闪不闪。 */
export interface EdgeSlot {
  kind: EdgeLight;
  trigger: LightTrigger;
  /**
   * 跟着这块牌的**状态节奏**闪。
   *
   * 值是「闪不闪」而不是一个毫秒数：灯珠的节奏已经有一套（逐个状态的
   * `blink_ms`、全局倍率、减少动态效果），这里再存一份时长就会出现两个
   * 互相打架的节奏。默认 `false` = 常亮，和 0.6.5 的观感一致。
   */
  blink: boolean;
}
export interface CornerSlot {
  kind: SignCorner;
  trigger: LightTrigger;
  /** 见 `EdgeSlot.blink`。 */
  blink: boolean;
}

/**
 * 六个独立灯位：上边 / 下边 + 左上 / 右上 / 右下 / 左下。
 * **这是边框光的唯一真值**：外观页管「画成什么样」、行为页管「凭什么现在亮」，
 * 两种设置都存在同一个槽里 —— 拆成两张表的话，换一档画法会把触发条件悄悄重置。
 */
export interface SignLights {
  top: EdgeSlot;
  bottom: EdgeSlot;
  tl: CornerSlot;
  tr: CornerSlot;
  br: CornerSlot;
  bl: CornerSlot;
}
export type SlotId = keyof SignLights;
export type EdgePos = "top" | "bottom";
export type CornerPos = "tl" | "tr" | "br" | "bl";
/** 设置页和渲染共用的顺序，别在两处各写一份数组。 */
export const EDGE_SLOTS: EdgePos[] = ["top", "bottom"];
export const CORNER_SLOTS: CornerPos[] = ["tl", "tr", "br", "bl"];
export const SLOT_IDS: SlotId[] = [...EDGE_SLOTS, ...CORNER_SLOTS];

/** 整块牌的轮廓。只能用 `border-radius`，不能用 `clip-path`（会裁掉角灯）。 */
export type SignOutline = "rect" | "capsule" | "leaf" | "arch";

/**
 * 折叠后那几颗灯往哪个方向排。**默认 `vertical`**：折叠是为了让出横向桌面，
 * 一列点只占一条窄边；`horizontal` 是 0.6.6 那种长条，留给用户自己挑。
 * 落盘值与 Rust `config::FoldAxis` 同名（lowercase）。
 */
export type FoldAxis = "vertical" | "horizontal";

/**
 * 折叠后每颗灯旁边带哪一段文字。**默认 `none` = 只有灯**。
 * 四档单选，宽度由档位固定（长组名省略号截断），窗口尺寸不跟文字长度走；
 * 落盘值与 Rust `config::FoldLabel` 同名（lowercase）。
 */
export type FoldLabel = "none" | "name" | "index" | "state";
/**
 * 动效风格。`breathe` 就是旧「灵动效果」开关开着的样子。
 *
 * 后三档（`double` / `heartbeat` / `strobe`）换的是**灯珠自己的波形**，不动牌面
 * 也不动光晕；它们只覆盖 CSS 里那条 `animation-name`，时长仍来自 `--anim-*`，
 * 所以闪烁节奏和逐状态间隔照旧。取值与 Rust `config::Effect` 一一对应。
 */
export type Effect =
  | "off"
  | "breathe"
  | "pulse"
  | "sweep"
  | "fade"
  | "double"
  | "heartbeat"
  | "strobe";

/**
 * 展示模式：卡片上画到多细。取值与 Rust `config::StageDetail` 一一对应。
 *
 * **这不是一个「信息量滑杆」，是一条脱敏边界**：`state` 只画灯牌本来就有的语义；
 * `message` 会把组最近一次上报的那句话送上投屏（多半是命令或文件名）；
 * `sessions` 再把组里每个会话摊开。
 *
 * 所以后两档必须由用户显式打开，默认必须是 `state`。展示窗口里也照着这个分档
 * 渲染 —— 不要因为「多一行更好看」而把消息塞进默认档。
 */
export type StageDetail = "state" | "message" | "sessions";

/**
 * 展示模式：版式。取值与 Rust `config::StageLayout` 一一对应。
 *
 * `auto` 按组数选（≤3 主次、4–12 网格、≥13 单列），规则在 `lib/stageGrid.ts`。
 * 手动档一旦选过就不再跟着组数变 —— 投影现场改过的版式不该被下一批线上来的
 * 组数悄悄改掉。
 */
export type StageLayout = "auto" | "grid" | "hero" | "list";

/**
 * 展示模式：字号尺度。`far` 约 1.4×，只改 CSS，不动窗口尺寸。
 * 取值与 Rust `config::StageScale` 一一对应。
 */
export type StageScale = "standard" | "far";

/**
 * 边框光**什么时候亮**。**六个灯位各存一份**，但共用这**同一张**九档条件表，放在「行为」页。
 *
 * `always` = 条件成立就一直亮；`attention` = 只在「需要你动手」的三种状态亮；
 * `active` = 空闲 / 完成 / 沉默 / 离线时不亮；`quiet` = 安静模式压暗时一起熄；
 * `state` = 达到 `sign_trigger_state` 指定的状态；`schedule` = 落在
 * `sign_trigger_from` / `sign_trigger_to` 这个本地时段；`stale` = 沉默宽限期过半；
 * `message` = 牌上带着消息文字；`pinned` = 这一组被置顶。
 * 判定在 `lampStyle.ts::lightOn`，有单测。
 */
export type LightTrigger =
  | "always"
  | "attention"
  | "active"
  | "quiet"
  | "state"
  | "schedule"
  | "stale"
  | "message"
  | "pinned";

/**
 * 会话组在牌上叫什么。默认 `session` = **只显示会话 / 项目名，不拼智能体名**：
 * 牌宽固定，那一行还要和状态词分，`SignalHub · workbuddy` 里的 `workbuddy`
 * 几乎每次都被省略号吃掉，留下来的是噪音、被切掉的才是区分度。
 */
export type SignLabel = "session" | "with_agent" | "custom";
export const DEFAULT_SIGN_LABEL_TEMPLATE = "{session} · {agent}";
/** 边框光的粗细：线宽和角灯直径共用（分开调会调出「粗线配小芝麻」）。 */
export type LightScale = "thin" | "normal" | "thick";
/** 边框光的明暗。与粗细分开，浅色桌面常用「细而亮」，深色桌面常用「粗而淡」。 */
export type LightAlpha = "soft" | "normal" | "strong";
/** 边框光取状态色还是近白。取值在 `.sign` 那层完成，不能从窗口根上往下传。 */
export type LightColor = "state" | "neutral";
/**
 * 多块牌之间的间距档位。**唯一影响窗口几何的外观项** —— 牌竖着叠，间距大了
 * 窗口就变高，所以只能是三个离散档（倍率见 `lampStyle.ts::SIGN_GAP_MULT`，
 * Rust 侧 `config::SignGap::px` 是同一个数）。
 */
export type SignGap = "tight" | "standard" | "loose";

/**
 * HTTP 转发的**服务预设**：决定 content-type 和 body 形状。
 *
 * Rust 侧是同名的枚举（`serde(rename_all = "lowercase")`），所以这里的字符串就是
 * 配置文件里那个值。`raw` 是默认 —— 原样发 SignalHub 自己的 JSON 快照。
 *
 * 除了 `raw`，其余每一个都只发**一行文字**：那些服务（ntfy / Bark / Slack /
 * Discord / 飞书 / 企业微信 / 钉钉 / Telegram / PushDeer）的形状本来就是「一个 URL
 * + 一段文字」，服务端自己决定怎么排版。给它们发结构化数据，用户收到的是一坨看不懂的
 * JSON —— 而「转发看起来什么都没发生」正是 R4 要解决的问题。
 */
export type HttpPreset =
  | "raw"
  | "text"
  | "ntfy"
  | "bark"
  | "slack"
  | "discord"
  | "lark"
  | "wecom"
  | "dingtalk"
  | "telegram"
  | "pushdeer"
  | "custom";

/**
 * 预设的选项顺序。**和 Rust 的 `HttpPreset` 枚举顺序一致** —— 两边列出来的顺序
 * 不一样时，用户按记忆去找「上次那个」就会找不到。
 */
export const HTTP_PRESETS: HttpPreset[] = [
  "raw",
  "text",
  "ntfy",
  "bark",
  "slack",
  "discord",
  "lark",
  "wecom",
  "dingtalk",
  "telegram",
  "pushdeer",
  "custom",
];

/** 钩子能做的事。`command` 会执行本地命令，见 docs/api.md 里的安全说明。 */
export type HookAction =
  | {
      type: "http";
      url: string;
      /**
       * 额外请求头 —— 鉴权靠它（`Authorization: Bearer …`、ntfy 的 `X-Token`）。
       * Rust 侧已经规整过：去空白、丢空键、上限 16 条。
       */
      headers: Record<string, string>;
      /** 发什么形状，见 `HttpPreset`。 */
      preset: HttpPreset;
      /**
       * 自定义请求体模板（只对 `preset: "custom"` 有意义）。
       * 占位符见 Rust 的 `TEMPLATE_PLACEHOLDERS`。
       */
      body?: string | null;
      /** 自定义 content-type（只对 `custom` 有意义）。空 = `application/json`。 */
      content_type?: string | null;
    }
  | { type: "command"; command: string };

/**
 * 一条出站钩子：状态变化时执行 `action`。
 *
 * `when` 为空 = 任何状态变化都触发。值是状态名，含 `stale` / `offline` 这类
 * 派生状态（用户可能只想知道「会话沉默了」）。
 *
 * `respect_quiet` = 这条钩子算「打扰我」：勿扰时段内、以及命中的组全被静音时
 * 不发送。**默认 false**（转发穿透勿扰是原有行为，也是很多人「开会时也要收到」
 * 的用法）。开关在每条钩子上，不在全局 —— 同一个人发到手机的那条算打扰，
 * 发到团队群的那条算留档。
 *
 * Rust 侧用 `#[serde(flatten)]`，所以 `type` 是和 `when` 平级的字段，
 * 而不是嵌在 `action` 对象里。
 */
export type Hook = {
  when: string[];
  groups: string[];
  respect_quiet: boolean;
} & HookAction;

/**
 * 一台物理灯（目前只支持 WLED）。
 *
 * **只有地址，没有开关**：填了地址就发、空着就不发，和钩子一个脾气。多一个开关
 * 只会多出一种「配置看起来在、实际不发」的哑谜 —— 要停掉一盏灯就把它删了。
 *
 * 发出去的东西只有颜色（没有组名、会话名、消息内容），见 `devices.rs`。
 */
export interface Device {
  /**
   * 灯的地址。**只填主机**（含端口）：`192.168.1.50`、`wled.local:8080`、
   * `http://192.168.1.50`。带不带 `http://` 都认，路径由 Rust 侧拼
   * （`/json/state`）。
   */
  host: string;
}

/**
 * 另一台机器（多机中枢）。
 *
 * 方向和其他所有配置项都相反：钩子 / 物理灯是**我们往外发**，这个是**我们往外读**
 * —— 每 `machine_poll_ms` 去对端的 `GET /v1/state` 取一次快照，把它的会话按
 * `m:{id}:{会话}` 的名字喂进本机同一个 Store。于是灯、收件箱、统计、物理灯全部
 * 自动看到多机内容。
 *
 * 对端**不用升级**：`GET /v1/state` 从 0.1 就有，只要它开了「允许局域网访问」，
 * 把 token 抄过来就能用。
 */
export interface Machine {
  /**
   * 显示名，同时也是**命名空间**（远程会话的 id 和组名都挂在它下面）。
   *
   * 所以它必须非空、唯一，而且**改了等于换了一台机器** —— 旧会话会以新名字重新
   * 进来，旧的那些在 TTL 到期后自然消失。
   */
  id: string;
  /**
   * 对端地址。`192.168.1.20:41320` / `http://host:port` 都认；顺手把
   * `/v1/state` 粘进来也认。空着 = 「刚添加还没填」，不会发请求。
   */
  url: string;
  /** 对端的 token（对端 `~/.signalhub/token` 的内容）。 */
  token: string;
  /** 关掉但留着配置。 */
  enabled: boolean;
}

/**
 * 一台机器的健康状态（`list_machines` / `probe_machine` 的返回）。
 *
 * **只读**：轮询线程是唯一写入方。界面上显示它，但改不了它 —— 那是事实，不是设置。
 */
export interface MachineHealth {
  id: string;
  ok: boolean;
  /** 最近一次成功的时间（epoch 毫秒，0 = 从来没成功过）。 */
  last_ok_ms: number;
  /** 最近一次成功拉取的耗时（毫秒）。 */
  latency_ms: number;
  /** 最近一次失败的原因。成功时为 null。 */
  error: string | null;
  /** 这次拉回来几个会话。 */
  sessions: number;
}

/**
 * Call Me —— 用户自部署的收信服务器（见 `docs/callme.md`）。
 *
 * 和 `Machine` 同一方向（**我们往外读**），但拉回来的东西不进 `Store`：
 * 留言不是状态信号，它有自己的页面（设置面板「Call Me」）。
 *
 * 默认全空 = 关闭，轮询线程一个请求都不发。
 */
export interface CallMeConfig {
  /** 服务器地址，例如 `https://callme.example.com`。空 = 关闭。 */
  url: string;
  /** 服务器上的 `CALLME_ADMIN_TOKEN`。 */
  token: string;
  /** 轮询间隔（毫秒，5000–300000）。留言不是实时信号，默认 15 秒。 */
  poll_ms: number;
}

/** 展开的牌上显示哪几段内容。五段都可以单独关掉 —— 有人只要一眼颜色，
 *  有人要看清「卡在哪一步」，也有人只想要一块纯文字卡。 */
export interface SignFields {
  /** 组名 */
  name: boolean;
  /** 状态名（如「需授权」） */
  state: boolean;
  /** 已持续多久 */
  age: boolean;
  /** 消息 —— 关掉之后牌永远是单行高（窗口高度也跟着少一行） */
  message: boolean;
  /** 状态圆点 —— 关掉之后牌就是一块纯文字卡。不影响牌宽高 */
  dot: boolean;
}

/**
 * 某一个状态的个性化外观。三样都可以单独覆盖，**没写的跟随全局**。
 *
 * 用「可选的字段」而不是填满的表格：默认值会随版本演进，存一份填满的表会让
 * 那些改进永远到不了用户那儿。`null` 和缺字段都读作「跟随」。
 */
export interface StateStyle {
  /** 颜色 `#rrggbb`。没写 = 用配色方案里那个状态的默认色 */
  color?: string | null;
  /** 灯珠形状。没写 = 用全局形状（全局是「圆」时 permission / error 仍是圆角方） */
  shape?: Shape | null;
  /** 闪烁周期（毫秒）。**0 = 常亮**。没写 = 按全局节奏倍率算默认周期 */
  blink_ms?: number | null;
  /**
   * 停留时长（毫秒）：这个状态**静默多久算过期**。没写 = 用内置默认
   * （`working` 5 分钟、`idle` 10 分钟…，由后端 `state_ttl_defaults` 提供）。
   *
   * 它不是外观：它决定「智能体不出声之后，这块牌还在灯上待多久」。**只在下次上报时
   * 生效**，不追溯已经亮着的牌（那边 `expires_at` 是上报那一刻写死的）。
   */
  ttl_ms?: number | null;
}

/**
 * 某一组的显示偏好。
 *
 * **只影响灯上怎么显示**，不影响聚合、通知和钩子 —— 组名是上报方给的标识
 * （`build-1`、`ci`），这里改的是「怎么称呼它、排在第几位」。隐藏 / 静音的匹配
 * 也仍然按**原始组名**，不按显示名。
 */
export interface GroupMeta {
  /** 显示名。没写就用上报方给的原始组名。 */
  name?: string | null;
  /**
   * 置顶权重。`number` = 置顶，越小越靠前；`null`/缺省 = 不置顶，按紧急程度排。
   *
   * 用权重而不是一个布尔：置顶的组之间也要有确定的顺序，而「先置顶的排前面」
   * 正是用户按下开关的顺序。
   */
  order?: number | null;
}

/**
 * 勿扰时段。这段时间里不弹通知、不出声，但灯照常显示。
 *
 * 起止都按**本地时间**，只有小时没有分钟。本地时区只有前端知道，所以由前端把
 * 当前小时推给 Rust，**由 Rust 判断在不在窗口内** —— 跨午夜那种边界逻辑只有
 * 一处实现才敢信。
 */
export interface QuietHours {
  enabled: boolean;
  /** 起始小时（0–23） */
  start: number;
  /** 结束小时（0–23），**不含**这一小时 */
  end: number;
}

/** 与 Rust 侧 `config::Settings` 对应（JSON 字段名保持 snake_case）。 */
export interface Settings {
  size: number;
  /**
   * 灯上同时显示几块牌（= 几组），超出折成 `+N` 汇总牌。
   * 与 Rust `config::DEFAULT_MAX_SIGNS`（6）同源；clamp 到 [1, 8]。
   * 展开态牌数、折叠态点数、`+N` 判据都读这一个值。
   */
  max_signs: number;
  /**
   * 牌宽倍率。**1.0 = 原样**。展开态作用在牌上；折叠态只有「带文字」的
   * 窄板用到它 —— 光是一排 / 一列正方形点时，长宽倍率没有意义。
   */
  sign_w_mult: number;
  /** 牌高倍率。**1.0 = 原样**（单行 / 带消息两行都乘）。 */
  sign_h_mult: number;
  /** 多灯布局：`single` 一盏灯画一叠牌（默认），`per-group` 每个可见组一盏灯。 */
  lamp_layout: "single" | "per-group";
  always_on_top: boolean;
  /**
   * 有未读留言（Call Me）时，在灯上多一格「信」。默认开。
   *
   * 这是灯上唯一不代表「组」的一格 —— 没有状态色、不参与聚合（见 Rust
   * `Settings::lamp_show_mail`）。关掉之后灯回到原样。
   */
  lamp_show_mail: boolean;
  /**
   * 收到 Call Me 留言时弹一条系统通知。默认开。
   *
   * 和 `notify`（状态告警）是两件事，但受它管辖：留言不来自任何会话，所以不在
   * `notify_when` 那张状态表里（见 Rust `Settings::notify_mail`）。判据还有一道
   * 勿扰时段，在 `callme.rs` 的 `should_notify_notes`。
   */
  notify_mail: boolean;
  /** 拖完之后离屏幕左右边缘 12px 以内就吸附贴齐。默认关。 */
  snap_to_edge: boolean;
  /** 安静模式：空闲 / 沉默 / 离线时圆点几乎透明，悬停恢复。 */
  quiet: boolean;
  /** 需要你注意时弹系统通知。 */
  notify: boolean;
  /**
   * 状态告警常驻到手动关闭（仅 Windows / Linux；macOS 由用户在系统设置里选样式）。
   *
   * 只影响「需要你处理」的状态告警，「已进入穿透模式」这类通告仍会自动消失。
   */
  notify_persistent: boolean;
  /**
   * 重要会话白名单：`notify_persistent` 打开时，只有这些会话的告警常驻。
   *
   * **空数组 = 维持旧行为（所有会话都常驻）**，升级时不能让老用户的重要通知
   * 突然变成一闪而过。会话页行尾的「设为重要」按钮往这里加 id。
   */
  persistent_sessions: string[];
  /**
   * 哪些状态变化时弹系统通知 —— `notify` 总开关之下的一层过滤。
   *
   * **空数组 = 一条都不弹**，和 `hooks[].when` 的「空 = 不过滤」刻意不同：那里
   * 的空当「不过滤」讲是对的，这里的空要是照搬，等于给每个状态都弹通知。
   *
   * 名字取自 `NOTIFY_STATES`（`offline` / `off` 不在里面，见那边的注释）；
   * Rust 侧 `config::NOTIFY_STATES` 是同一份集合。
   */
  notify_when: string[];
  /**
   * `notify_when` 是按哪一版默认值写出来的（Rust `Settings::notify_when_v`）。
   *
   * **不是开关，界面上不出现**，只用来让后端把老配置一次性补上「完成」。
   * 保存时必须原样回传 —— 掉成 0 的话，用户取消「完成」后会被重新补上。
   */
  notify_when_v: number;
  /** 完成回执：灯角的静态小点 + 收件箱的「最近完成」。只留痕，不提醒。 */
  finished_mark: boolean;
  /** 完成回执保留多久（小时）。默认 24，上限跟事件流水一样是 30 天。 */
  finished_ttl_hours: number;
  /** 出站钩子。 */
  hooks: Hook[];
  /**
   * 物理灯（WLED）。聚合变化时把**状态色**发给它们。
   *
   * 默认空 = 一台都不发（新增外发默认关）。
   */
  devices: Device[];
  /**
   * **从灯上审批工具调用**（默认关）。
   *
   * 会改变智能体行为的开关：打开之后，智能体问「这个工具调用可以吗」时确认框会被
   * 搬到灯上。它是**应用级的总闸**，管所有入口（Claude Code 的 hook、`signalhub
   * ask`、别家自己写的 wrapper）；开关本身由 Rust 的 `set_approval_gate` 改
   * （它同时替 Claude Code 写 / 摘配置里那条审批 hook），这里只是读出来画开关。
   */
  approve_tools: boolean;
  /**
   * **Time Machine 备份中**→「备份」组（B2 的内置采集器，默认关）。
   *
   * 开关由 Rust 的 `set_collector` 改；采集线程在 Rust 那边一直跑，每一跳自己
   * 看这个开关，所以前端只有读它这一件事。
   */
  collect_backup: boolean;
  /**
   * **会议中**（麦克风 / 摄像头被占用）→「会议」组（B2 的内置采集器，默认关）。
   *
   * 只有 macOS 有这个采集器；开关同样由 `set_collector` 改。
   */
  collect_meeting: boolean;
  shape: Shape;
  palette: Palette;
  /**
   * 牌面质感：圆角 / 描边 / 底色 / 字号 / 分层。
   *
   * **只改 CSS，不改窗口几何** —— 牌宽高仍由后端按 size 和倍率算，所以这
   * 五项随便调都不会让窗口裁掉最后一块牌。
   */
  sign_radius: SignRadius;
  sign_border: SignBorder;
  sign_tint: SignTint;
  sign_text: SignText;
  sign_emphasis: SignEmphasis;
  /** 牌内字体。只改字形，不改牌宽高（截断位置会跟着变）。 */
  sign_font: SignFont;
  /**
   * 多块牌之间的间距。**唯一影响窗口高度的一项** —— 它和 Rust 的
   * `config::SignGap::px` 是两处同名真值，改档位要一起改。
   */
  sign_gap: SignGap;
  /** 六个独立灯位（见 `SignLights`）。**唯一真值**，纯 CSS，不参与几何。 */
  sign_lights: SignLights;
  /** 触发条件配套的参数，**六个灯位共用一份**（挑哪个状态、时段的起止分钟数）。 */
  sign_trigger_state: SignalState;
  sign_trigger_from: number;
  sign_trigger_to: number;
  /** 会话标题怎么拼（「外观 → 基础」页）。默认只显示会话名。 */
  sign_label: SignLabel;
  sign_label_template: string;
  /** 边框光三把尺子（「外观」页）：粗细、明暗、颜色来源。六个灯位共用一份。 */
  sign_light_scale: LightScale;
  sign_light_alpha: LightAlpha;
  sign_light_color: LightColor;
  /** 整块牌的轮廓（「外观」页）。只改 CSS，不改几何。 */
  sign_outline: SignOutline;
  /**
   * 展示模式：卡片明细程度（见 `StageDetail`）。**默认只画灯牌本来就有的语义。**
   *
   * 它管「往外投多少」，不是「长得好不好看」，所以和上面那堆外观项分开 ——
   * 混在一起迟早会有人为了好看顺手把它调高。
   */
  stage_detail: StageDetail;
  /** 展示模式：版式（见 `StageLayout`）。默认 `auto`。 */
  stage_layout: StageLayout;
  /** 展示模式：字号尺度（见 `StageScale`）。默认 `standard`。 */
  stage_scale: StageScale;
  /** 展示模式：顶部 15 分钟活动条。**默认关**（新增观感层）。 */
  stage_activity: boolean;
  /** 逐个状态的外观覆盖（颜色 / 形状 / 节奏）。没写的项跟随全局。 */
  styles: Record<string, StateStyle>;
  /** 折叠成一颗单纯的灯（只剩灯，没有牌面）。**默认 false = 展开成牌。** */
  collapsed: boolean;
  /** 折叠后 N 颗灯的排列方向。**只影响折叠态**，默认竖排。 */
  fold_axis: FoldAxis;
  /** 折叠后每颗灯旁边带哪一段文字。**只影响折叠态**，默认只有灯。 */
  fold_label: FoldLabel;
  /**
   * 灯上单击的主操作。`collapse` = 折叠 / 展开（默认），`inbox` = 打开收件箱，
   * `none` = 什么都不做。长按圆环菜单与拖拽不受影响。
   */
  click_action: "collapse" | "inbox" | "none";
  /**
   * 点击穿透开多久后自动恢复可点（分钟）。0 = 无限期（默认）。
   * 只接受 0 / 5 / 15 / 30 / 60 五档，和 Rust 的 `snap_auto_off_choice` 同源。
   */
  pass_through_auto_off_min: number;
  /** 展开的牌上显示哪几段内容 */
  show: SignFields;
  /**
   * 牌面背景的不透明度（65–100）。调低能看见桌面。
   *
   * 下限不是随便定的：牌里的浅字全靠这层深色托着，再淡字就落在桌面上（见
   * `lampStyle.ts::SIGN_OPACITY_MIN`，滑杆与 Rust 那边都用同一个 65）。
   */
  sign_opacity: number;
  /**
   * 被右键「隐藏」掉的组。**只影响灯上显示哪几块牌。**
   *
   * 与 `muted_groups` 是两件事：那个管「要不要吵我」，这个管「灯上显不显示」。
   */
  hidden_groups: string[];
  /**
   * 被静音的组。**只影响通知和提示音** —— 灯上照常显示，聚合和钩子也不受影响。
   */
  muted_groups: string[];
  /** 闪烁节奏倍率（50–200，100 = 原始速度）。数字越大闪得越快。对没有单独设节奏的状态生效。 */
  blink_speed: number;
  /**
   * 动效风格（默认 `breathe` = 旧「灵动效果」开着的样子）：柔光呼吸、脉冲、
   * 扫光、渐隐或彻底关闭。纯前端观感，不进任何状态判断、也不影响窗口几何；
   * 系统开了「减少动态效果」时五档一律降级成静止。
   */
  effect: Effect;
  /** 需要你注意时，系统通知是否带提示音。 */
  sound: boolean;
  /** 勿扰时段：这段时间里不弹通知、不出声。 */
  quiet_hours: QuietHours;
  /** 「需要你注意」的状态要**持续**这么多秒才弹通知。0 = 立刻弹。 */
  alert_after_secs: number;
  /**
   * **预设 1**：授权卡住超过 60 秒时，用「转发」里的钩子再推一次手机
   * （Bark / PushDeer / ntfy……）。默认关，没有钩子就没有东西可发。
   */
  rule_stuck_push: boolean;
  /**
   * **预设 2**：有智能体在「思考 / 执行」时暂停通知和重复提醒。
   *
   * 只管「打扰」这一层：灯和上报照常，忙完也不补发（和勿扰时段同一个语义）。
   */
  rule_busy_silence: boolean;
  /**
   * **预设 3**：会议组存在时把它画成蓝色并暂停通知。需要「会议中」采集器。
   */
  rule_meeting: boolean;
  /** 托盘图标是否跟随当前聚合状态变色。 */
  tray_follows_state: boolean;
  /** 界面语言。"auto" = 跟随系统。 */
  locale: "auto" | "zh" | "en";
  /**
   * 设置窗口的亮 / 深色偏好。"auto" = 跟随系统外观。
   *
   * 只作用设置窗和演示页 —— 灯球 / 收件箱是透明窗口的固定深色 HUD，不跟这个开关。
   * 解析成实际外观的活儿在 `lib/theme.ts`（Rust 不知道系统外观）。
   */
  theme: "auto" | "light" | "dark";
  /** 逐组的显示偏好（显示名 / 置顶）。键是**上报方给的原始组名**。 */
  group_meta: Record<string, GroupMeta>;
  /**
   * 上报没带 `group` 时怎么兜底分组。
   *
   * - `"none"` = 不分组（所有上报归 `default`）
   * - `"cwd"` = 按上报里的 `cwd` 分组，一个工作目录一块牌
   * - `"session"` = 按会话分组，**一个会话一块牌** —— 同一个智能体并行开几个
   *   窗口 / worktree 时，只有这样才能看出它们状态各不相同
   *
   * **改这个会立刻改变灯上的牌数**，所以默认是 `"none"`。
   */
  group_by: "none" | "cwd" | "session";
  /**
   * 把 HTTP 服务暴露到局域网，让别的机器 / 容器 / WSL 里的智能体也能上报。
   *
   * **默认关**。打开后网内任何人拿到 token 就能上报 —— 「拒绝带 Origin 的请求」
   * 那道防线挡的是网页偷偷打本机端口，对 curl 这类非浏览器客户端无效。
   * **改完要重启应用才生效**：监听地址只在启动时绑定一次。
   */
  lan_access: boolean;
  /** 只读 Web 面板（`GET /`）：手机 / 平板上打开一个链接就能看灯。**默认关。** */
  web_panel: boolean;
  /**
   * 在 Web 面板上审批（`docs/plan-approval.md` A4）。**默认关。**
   *
   * `approve_tools` 关着时它什么都不做。单独一个开关的理由：面板本来连审批详情
   * 都不拉，打开它就是**明确同意把命令原文 / 文件路径送到那个页面上**。
   * 它不是安全边界 —— 拿到 token 的人本来就能直接 curl。
   */
  web_approve: boolean;
  /**
   * 其他机器 —— **多机中枢**。默认空数组 = 一条请求都不发。
   *
   * 我们是**拉**的一方（见 `Machine`）：轮询器把对端的会话按命名空间喂进本机同一个
   * 状态机，所以灯、收件箱、统计、物理灯全部零改动就看到了多机内容。
   */
  machines: Machine[];
  /**
   * 轮询间隔（毫秒，1000–10000）。远程会话的 TTL 是它的 3 倍 —— 所以这个值同时
   * 决定了「对端掉线后多久在灯上显形」。
   */
  machine_poll_ms: number;
  /** 自定义更新源 `latest.json` 地址。空 = 用内置的 GitHub（与 Rust 侧同源）。 */
  update_endpoint: string;
  /** 更新代理地址，例如 `http://127.0.0.1:7890`。空 = 跟随系统代理。 */
  update_proxy: string;
  /** 更新时忽略系统代理直连。优先于 `update_proxy`。 */
  update_no_proxy: boolean;
  /**
   * Call Me：自部署的收信服务器。**默认空 = 一条请求都不发。**
   *
   * 留言单独成页（不进收件箱）：它在语义上是「有人在你的文章下面留了话」，
   * 不是「哪个智能体卡住了」。
   */
  callme: CallMeConfig;
}

/**
 * 与 Rust 侧 `config::Settings::default()` 一致。
 *
 * **导出给单测用**：`lampStyle` / `lampSort` 那些纯函数要一份设置当输入，而手抄一份
 * 默认值会随着真值演进悄悄漂移 —— 那正是这个仓库反复在防的那类 bug（见
 * `config.rs` 里「两个常量漂移」的注释）。测试里用 `{...DEFAULTS, ...覆盖}` 就够了。
 */
export const DEFAULTS: Settings = {
  size: 22,
  // 与 Rust `config::DEFAULT_MAX_SIGNS` 是两处真值，改一处必须同步另一处。
  max_signs: 6,
  sign_w_mult: 1,
  sign_h_mult: 1,
  lamp_layout: "single",
  always_on_top: true,
  // 与 Rust `Settings::default().lamp_show_mail` 同一处语义：默认显示。
  lamp_show_mail: true,
  // 与 Rust 同一处语义：默认开 —— 有留言一定是有人特意写给你。
  notify_mail: true,
  snap_to_edge: false,
  quiet: true,
  notify: true,
  notify_persistent: false,
  persistent_sessions: [],
  // 和 Rust 的 `config::DEFAULT_NOTIFY_STATES` 必须一致：四个「需要你处理 + 完成」，
  // 也是界面上 ↺ 要回到的那一组。
  notify_when: ["permission", "attention", "error", "done"],
  /** 迁移闸门（Rust `Settings::notify_when_v`）：1 = 已按新默认迁过。
   *
   *  界面上不出现，但**保存时必须原样回传** —— 丢了它，后端会把「用户取消了
   * 完成」误当成「从没迁过」，下次启动再补一次。 */
  notify_when_v: 1,
  // 完成回执默认开：它只是灯角一枚静态点，不会弹通知或闪
  finished_mark: true,
  finished_ttl_hours: 24,
  hooks: [],
  devices: [],
  approve_tools: false,
  collect_backup: false,
  collect_meeting: false,
  shape: "circle",
  palette: "default",
  // 五项默认全等于「加这些开关之前」的样子 —— 和后端 `Settings::default` 一致
  sign_radius: "standard",
  sign_border: "hairline",
  sign_tint: "graphite",
  sign_text: "standard",
  sign_emphasis: "auto",
  // 字体 / 间距同样等于「加这两个字段之前」的样子
  sign_font: "system",
  sign_gap: "standard",
  // 六个灯位：上下两条边和另外三角默认全关 / 全空，等于「加这些字段之前」。
  // 第一格挂默认那枚「最近完成」—— 它是条件灯，没有回执时不画，所以不会让
  // 升级上来的用户忽然看到牌角多出一颗点。和 Rust 的 SignLights::default 同步。
  sign_lights: {
    top: { kind: "off", trigger: "always", blink: false },
    bottom: { kind: "off", trigger: "always", blink: false },
    tl: { kind: "finished", trigger: "always", blink: false },
    tr: { kind: "empty", trigger: "always", blink: false },
    br: { kind: "empty", trigger: "always", blink: false },
    bl: { kind: "empty", trigger: "always", blink: false },
  },
  // 触发参数与标题档。标题的默认值**是观感改动**（不再拼智能体名），
  // 其余四项都等于「没加过」。
  sign_trigger_state: "permission",
  sign_trigger_from: 9 * 60,
  sign_trigger_to: 18 * 60,
  sign_label: "session",
  sign_label_template: DEFAULT_SIGN_LABEL_TEMPLATE,
  sign_light_scale: "normal",
  sign_light_alpha: "normal",
  sign_light_color: "state",
  sign_outline: "rect",
  // 展示模式四项。前三个等于「加这些字段之前」的样子；`auto` 的「≤3 组走主次」
  // 是这一版定的默认（会议里最常见的就是只有一个东西在跑）。活动条默认关。
  stage_detail: "state",
  stage_layout: "auto",
  stage_scale: "standard",
  stage_activity: false,
  styles: {},
  collapsed: false,
  // 折叠默认竖排、只有灯：方向是用户明确要的改动，内容保持 0.6.6 的裸点。
  // 和 Rust `Settings::default` 是两处真值，改一处必须同步另一处。
  fold_axis: "vertical",
  fold_label: "none",
  click_action: "collapse",
  pass_through_auto_off_min: 0,
  show: { name: true, state: true, age: true, message: true, dot: true },
  sign_opacity: 86,
  hidden_groups: [],
  muted_groups: [],
  blink_speed: 100,
  effect: "breathe",
  sound: true,
  quiet_hours: { enabled: false, start: 22, end: 8 },
  alert_after_secs: 5,
  rule_stuck_push: false,
  rule_busy_silence: false,
  rule_meeting: false,
  tray_follows_state: true,
  locale: "auto",
  theme: "auto",
  group_meta: {},
  group_by: "none",
  lan_access: false,
  web_panel: false,
  web_approve: false,
  machines: [],
  machine_poll_ms: 2000,
  update_endpoint: "",
  update_proxy: "",
  update_no_proxy: false,
  callme: { url: "", token: "", poll_ms: 15_000 },
};

const SETTINGS_EVENT = "signalhub://settings";

/** 设置本身 + 「真值到没到」。浏览器里没有 IPC，DEFAULTS 就是真值，直接算已加载。 */
export interface SettingsState {
  settings: Settings;
  loaded: boolean;
}

/**
 * 带加载时序的那一份。首屏脚本（见 `index.html`）先按缓存定主题，而 React 一开始
 * 手里只有 DEFAULTS —— 主题得等 IPC 回来才能覆盖，否则用户选的「深色」会被默认
 * 的「跟随系统」盖掉，闪一帧白。`useTheme` 用这里的 `loaded` 卡住那一刻。
 */
export function useSettingsState(): SettingsState {
  const [state, setState] = useState<SettingsState>({
    settings: DEFAULTS,
    loaded: !inTauri,
  });

  useEffect(() => {
    if (!inTauri) return;

    // 先订阅再拉取：反过来的话，两步之间发生的变更会被永久丢掉。
    const pending = listen<Settings>(SETTINGS_EVENT, (event) =>
      setState({ settings: event.payload, loaded: true }),
    );
    invoke<Settings>("get_settings")
      .then((settings) => setState({ settings, loaded: true }))
      .catch((err) => console.error("get_settings 失败", err));

    return () => {
      pending.then((unlisten) => unlisten());
    };
  }, []);

  return state;
}

/** 只要设置本身；绝大多数组件用这个，不必关心加载时序。 */
export function useSettings(): Settings {
  return useSettingsState().settings;
}

export function updateSettings(next: Settings): Promise<Settings> {
  return invoke<Settings>("set_settings", { settings: next });
}
