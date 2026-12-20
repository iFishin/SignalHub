/**
 * Call Me 的线上类型与纯函数。
 *
 * 类型与 Rust 侧 `src-tauri/src/callme.rs` 的 `CallMeState` / `SourceView` /
 * `MessageView` 一一对应（snake_case）。纯函数放这里，是为了能用 vitest 盯住
 * 「未读怎么算」「链接怎么拼」这两件容易悄悄错、又不容易在界面上一眼看出来的事。
 */

export interface CallMeSource {
  id: string;
  label: string;
  note: string | null;
  /** URL 里的令牌。只给本人看（来源管理区），不要展示在别处。 */
  token: string;
  /** 服务器给的相对路径（`/c/<token>`）。完整链接要拼自己配的域名。 */
  link: string;
  created_ms: number;
  revoked: boolean;
  /** 名字还是服务器给的占位，等第一条带标题的留言来命名。旧服务器没这个字段。 */
  auto_label?: boolean;
  total: number;
  /** 近 24 小时收到几条（与服务器配额同口径）。 */
  today: number;
  last_received_ms: number;
}

export interface CallMeMessage {
  seq: number;
  id: string;
  source_id: string;
  received_ms: number;
  title: string | null;
  text: string;
  /** 智能体自报的名字，不可信，只当提示。 */
  agent: string | null;
  /** 智能体自报的「从哪读到链接的」。可能是 URL，也可能是一句描述。 */
  context: string | null;
}

export interface CallMeState {
  enabled: boolean;
  ok: boolean;
  last_ok_ms: number;
  latency_ms: number;
  error: string | null;
  sources: CallMeSource[];
  /** 按 seq 升序。 */
  messages: CallMeMessage[];
  /** 每个来源读到第几条（`source_id → last_read_seq`）。 */
  read: Record<string, number>;
}

export interface CallMeProbe {
  ok: boolean;
  latency_ms: number;
  error: string | null;
  version: string | null;
  sources: number;
}

/** 本机服务默认端口。与 Rust `callme_local::DEFAULT_PORT` 必须一致。 */
export const DEFAULT_LOCAL_CALLME_PORT = 43877;

/** 桌面进程内的本机服务。与 Rust `callme_local::LocalStatus` 对应。 */
export interface CallMeLocalStatus {
  running: boolean;
  /** 盘上留着上次启动成功的配置（token 还在）—— 决定面板能否给「一键启用」。 */
  configured: boolean;
  url: string | null;
  token: string | null;
  port: number;
  data_dir: string | null;
  error: string | null;
}

/** 地址是不是指向本机回环。和设置页启动本机服务前的覆盖确认、面板一键启用共用。 */
export function isLoopbackUrl(raw: string): boolean {
  return /^(https?:\/\/)?(127\.0\.0\.1|localhost|\[::1\])([:/?#]|$)/i.test(raw.trim());
}

/**
 * 收件箱面板的空态能不能直接给「启用」按钮（而不是把人送去设置页）。
 *
 * 两条同时成立：
 * - `local.configured`：盘上留着上次启动成功的本机配置（`callme-local.json`），
 *   所以确实有东西可以一键拉起来；从没开过的人只能去设置页配。
 * - 当前服务器地址空着或指向回环：防的是用户后来改用 VPS、只是盘里还留着旧
 *   的本机配置 —— 不判地址的话一点「启用」就会把 VPS 地址覆盖成 `127.0.0.1`。
 *
 * 正在跑的时候也不必再给「启用」：那时空态要么已经消失，要么是别的错误。
 */
export function canEnableLocalServer(
  configuredUrl: string,
  local: Pick<CallMeLocalStatus, "configured" | "running"> | null,
): boolean {
  if (!local?.configured || local.running) return false;
  const url = configuredUrl.trim();
  return url === "" || isLoopbackUrl(url);
}

/** 启动本机服务用哪个端口：沿用上次保存的合法端口，没有就回默认。 */
export function localServerPort(local: Pick<CallMeLocalStatus, "port"> | null): number {
  return local && local.port >= 1024 ? local.port : DEFAULT_LOCAL_CALLME_PORT;
}

/**
 * 服务器地址归一化 —— 与 Rust 侧 `callme::endpoint` 同一套规矩。
 *
 * 默认补 **https**：这是公网服务，和多机中枢（默认局域网、补 http）不同。
 */
export function normalizeBase(raw: string): string {
  const trimmed = raw.trim().replace(/\/+$/, "");
  const base = trimmed.replace(/\/v1\/callme$/, "").replace(/\/+$/, "");
  if (/^https?:\/\//.test(base)) return base;
  return `https://${base}`;
}

/** 完整可复制的链接：自己配的域名 + 服务器给的相对路径。 */
export function fullLink(base: string, source: CallMeSource): string {
  const root = normalizeBase(base);
  const path = source.link.startsWith("/") ? source.link : `/${source.link}`;
  return `${root}${path}`;
}

/** 某个来源读到第几条（没记过 = 0）。 */
export function readOf(read: Record<string, number>, sourceId: string): number {
  return read[sourceId] ?? 0;
}

/**
 * 未读条数。`seq > 已读游标` 的都算未读 —— 游标是「读到第几条」，
 * 比逐条记 id 集合更省、也不会因为消息被服务端修剪而漂移。
 */
export function unreadCount(
  messages: CallMeMessage[],
  read: Record<string, number>,
  sourceId?: string,
): number {
  return messages.filter(
    (message) =>
      (sourceId === undefined || message.source_id === sourceId) &&
      message.seq > readOf(read, message.source_id),
  ).length;
}

/** 每个来源各自的未读条数（给筛选 chip 上的数字用）。 */
export function unreadBySource(
  messages: CallMeMessage[],
  read: Record<string, number>,
): Record<string, number> {
  const out: Record<string, number> = {};
  for (const message of messages) {
    if (message.seq <= readOf(read, message.source_id)) continue;
    out[message.source_id] = (out[message.source_id] ?? 0) + 1;
  }
  return out;
}

/** 某个来源已收到的最大 seq（「全部已读」要写这个值）。 */
export function lastSeqOf(
  messages: CallMeMessage[],
  sourceId: string,
): number {
  let max = 0;
  for (const message of messages) {
    if (message.source_id === sourceId && message.seq > max) max = message.seq;
  }
  return max;
}

/** 按来源过滤（`null` = 全部）。顺序保持不变（新→旧由调用方决定）。 */
export function filterBySource(
  messages: CallMeMessage[],
  sourceId: string | null,
): CallMeMessage[] {
  if (sourceId === null) return messages;
  return messages.filter((message) => message.source_id === sourceId);
}

export interface MessageFilter {
  /** 只看某个来源（`null` = 全部）。 */
  sourceId?: string | null;
  /** 只看还没读的（`seq > 该来源已读游标`）。 */
  unreadOnly?: boolean;
  /** 文本搜索：正文 / 标题 / 智能体名 / 出处，大小写不敏感。 */
  query?: string;
}

/** 留言页的筛选：来源 + 只看未读 + 文本搜索，三个条件同时成立才留下。 */
export function filterMessages(
  messages: CallMeMessage[],
  read: Record<string, number>,
  filter: MessageFilter,
): CallMeMessage[] {
  const sourceId = filter.sourceId ?? null;
  const unreadOnly = filter.unreadOnly ?? false;
  const query = filter.query?.trim().toLowerCase() ?? "";
  return messages.filter((message) => {
    if (sourceId !== null && message.source_id !== sourceId) return false;
    if (unreadOnly && message.seq <= readOf(read, message.source_id)) return false;
    if (!query) return true;
    const haystack = [message.title, message.text, message.agent, message.context]
      .filter(Boolean)
      .join("\n")
      .toLowerCase();
    return haystack.includes(query);
  });
}

/**
 * 从 `context` 里取一个可打开的地址。
 *
 * **只认 http/https**：它是智能体自报的不可信输入，`file://` / `javascript:` 之类
 * 不该被交给系统去「打开」。Rust 侧 `open_url` 还有一道同样的校验，两道都留着 ——
 * 这一道决定按钮要不要显示。
 */
export function openableUrl(context: string | null | undefined): string | null {
  if (!context) return null;
  const trimmed = context.trim();
  return /^https?:\/\//.test(trimmed) ? trimmed : null;
}

/** 留言列表展示顺序：新→旧。服务端给的是旧→新（游标语义需要）。 */
export function newestFirst(messages: CallMeMessage[]): CallMeMessage[] {
  return [...messages].sort((a, b) => b.seq - a.seq);
}

/** 留言按「天」分的三段。 */
export type MailBucket = "today" | "yesterday" | "earlier";

/**
 * 面板里的一个折叠单位：**同一天 + 同一个来源**的若干条留言。
 *
 * 为什么合并：同一个链接被连着留言三条时，平铺会把「来源 · 时间」重复三遍，
 * 而这三条本来就该一起读。合并之后组头说一次「谁、几条、多久以前」，下面只
 * 展开最新那条，其余收成「还有 N 条」。
 */
export interface MailGroup {
  bucket: MailBucket;
  sourceId: string;
  /** 组内最新一条，默认展开正文。 */
  latest: CallMeMessage;
  /** 组内更早的，收起时只显示标题。 */
  rest: CallMeMessage[];
  /** 组内未读条数（不是「是否未读」——组里可能只读了其中一条）。 */
  unread: number;
}

/**
 * 分段 + 同源合并。
 *
 * 输入必须是 `newestFirst` 之后的：合并靠「第一次遇到的那条就是最新」，
 * 排序变了会静默把最旧的一条当成主条展开。
 *
 * 跨天不合并：最上面一段是「今天」时，昨天的同一条链接仍单独成组 —— 否则
 * 「今天」这个分段标题就不再成立（有一条会跑到它下面却属于昨天）。
 */
export function groupMessages(
  messages: CallMeMessage[],
  read: Record<string, number>,
  now: number,
): MailGroup[] {
  const startOfToday = new Date(now);
  startOfToday.setHours(0, 0, 0, 0);
  const today = startOfToday.getTime();
  // 用日期加减而不是减去 86_400_000：夏令时那天少一小时，减法会让「昨天」
  // 从 23:00 就开始。
  const startOfYesterday = new Date(today);
  startOfYesterday.setDate(startOfYesterday.getDate() - 1);
  const yesterday = startOfYesterday.getTime();

  const bucketOf = (ms: number): MailBucket =>
    ms >= today ? "today" : ms >= yesterday ? "yesterday" : "earlier";

  const groups = new Map<string, MailGroup>();
  const order: string[] = [];

  for (const message of messages) {
    const bucket = bucketOf(message.received_ms);
    const key = `${bucket}:${message.source_id}`;
    let group = groups.get(key);
    if (!group) {
      group = {
        bucket,
        sourceId: message.source_id,
        latest: message,
        rest: [],
        unread: 0,
      };
      groups.set(key, group);
      order.push(key);
    } else {
      group.rest.push(message);
    }
    if (message.seq > readOf(read, message.source_id)) group.unread += 1;
  }

  return order.map((key) => groups.get(key)!);
}
