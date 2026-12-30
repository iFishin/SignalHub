/**
 * 聊天室（M2）的线上类型与纯函数。
 *
 * 类型与 Rust 侧 `src-tauri/src/rooms.rs` 的 `RoomsState` / `RoomMessage` /
 * `RoomView` 一一对应（snake_case）。`@human` 的识别在 Rust 那边算好放在
 * `mentions_me` 上 —— 这里不再实现一遍边界规则，两处各写一套迟早会对不上。
 */

import type { Messages } from "./i18n";

/**
 * 界面以用户身份发言时用的作者名。**必须与 Rust `mention::HUMAN_HANDLE` 一致**：
 * 智能体回话用 `@human` 点名人类，客户端另起一个名字（比如电脑用户名）就对不上了。
 */
export const SELF_AUTHOR = "human";

/** 旧版的人类句柄（改名前叫 `you`）：历史消息的作者、正文里的 `@you` 仍按人类认。 */
export const LEGACY_SELF_AUTHOR = "you";

/** 作者名是不是人类（新句柄 `human` 或旧别名 `you`）。 */
export function isSelfAuthor(author: string): boolean {
  return author === SELF_AUTHOR || author === LEGACY_SELF_AUTHOR;
}

/** 展示 / 比较用的规范作者名：旧别名归一成 `human`，其余原样。 */
export function normalizeAuthor(author: string): string {
  return author === LEGACY_SELF_AUTHOR ? SELF_AUTHOR : author;
}

/** 服务端 `CALLME_MAX_TEXT` 的默认上限。输入框只在接近它时显示计数，真正的校验仍在服务端。 */
export const CHAT_MAX_TEXT = 4000;
/** 超过这个字数才显示计数：打字时一直挂着「x / 4000」只会添噪音。 */
export const CHAT_MAX_TEXT_WARN = 3600;

/** 「上次打开的房间」的 localStorage 键。运行期记录，不进配置导出。 */
const LAST_ROOM_KEY = "signalhub.chat.lastRoom";

/** 上次在聊天室里打开的房间（设置页与收件箱面板共用同一个记忆）。 */
export function readLastRoom(): string | null {
  try {
    return window.localStorage.getItem(LAST_ROOM_KEY) || null;
  } catch {
    return null;
  }
}

/** 记下当前打开的房间；传 `null` 表示清掉（房间被清空 / 已不在列表里）。 */
export function rememberLastRoom(room: string | null): void {
  try {
    if (room) window.localStorage.setItem(LAST_ROOM_KEY, room);
    else window.localStorage.removeItem(LAST_ROOM_KEY);
  } catch {
    // 隐私模式 / 存储被禁用：记不住就不记，不影响聊天。
  }
}

/** 同一天归到同一个 key，用来决定消息之间要不要插日期分隔。 */
export function dayKey(atMs: number): string {
  const date = new Date(atMs);
  return `${date.getFullYear()}-${date.getMonth()}-${date.getDate()}`;
}

/** 线程里的日期分隔：今天 / 昨天 / 同年月日 / 跨年写全。 */
export function dayLabelOf(
  atMs: number,
  now: number,
  r: Messages["rooms"],
): string {
  const date = new Date(atMs);
  const current = new Date(now);
  const startOf = (value: Date) =>
    new Date(value.getFullYear(), value.getMonth(), value.getDate()).getTime();
  const days = Math.round((startOf(current) - startOf(date)) / 86400000);
  if (days === 0) return r.today;
  if (days === 1) return r.yesterday;
  const month = date.getMonth() + 1;
  const day = date.getDate();
  if (date.getFullYear() !== current.getFullYear()) {
    return `${date.getFullYear()}-${String(month).padStart(2, "0")}-${String(day).padStart(2, "0")}`;
  }
  return r.dayLabel(month, day);
}

/** 展示用的作者名：自己发的那条（含改名前的老消息 `you`）显示成界面语言的「你 / You」，其余原样。 */
export function authorLabel(author: string, selfLabel: string): string {
  return isSelfAuthor(author) ? selfLabel : author;
}

export interface ChatRoomMessage {
  seq: number;
  room: string;
  author: string;
  text: string;
  at_ms: number;
  /** 这一条有没有 @ 人类（`@human`，旧的 `@you` 也算），Rust 用 `mention::mentions_human` 算的。 */
  mentions_me: boolean;
  /** 已撤回：正文已清空，界面用占位替换。旧服务端 / 旧缓存没有这个字段时为 false。 */
  revoked?: boolean;
}

/**
 * 这条消息能不能由界面发起撤回：**只能撤回自己（`human`，或改名前的 `you`）的、
 * 还没撤回的**。服务端会再校验一次 author（同一条口径），这里控的是按钮出不出来。
 */
export function canRevoke(message: ChatRoomMessage): boolean {
  return isSelfAuthor(message.author) && !message.revoked;
}

export interface ChatRoomSummary {
  room: string;
  total: number;
  last_seq: number;
  last_at_ms: number;
  authors: string[];
}

/** `get_room_messages` 的返回：一页线程 + 还有没有更早的历史。 */
export interface ChatRoomPage {
  messages: ChatRoomMessage[];
  has_older: boolean;
}

export interface RoomsState {
  enabled: boolean;
  ok: boolean;
  last_ok_ms: number;
  latency_ms: number;
  error: string | null;
  rooms: ChatRoomSummary[];
  messages: ChatRoomMessage[];
  read: Record<string, number>;
}

/** 某个房间读到第几条（没记过 = 0）。 */
export function roomReadOf(read: Record<string, number>, room: string): number {
  return read[room] ?? 0;
}

/**
 * 某个房间的未读条数（**所有**没读过的，不只 @human —— 房间列表里那颗点用）。
 * 判据与 Rust `unread_mentions` 同样的 `seq > 该房间游标`。
 *
 * 依赖 `state.messages`（跨房间最近 600 条）—— 更早的消息不在缓存里，所以这里
 * 给的是「缓存里能算出的」未读；房间总数看 `total` / `last_seq`。
 */
export function unreadInRoom(
  messages: ChatRoomMessage[],
  read: Record<string, number>,
  room: string,
): number {
  const cursor = roomReadOf(read, room);
  return messages.filter((message) => message.room === room && message.seq > cursor)
    .length;
}

/**
 * 灯上/左栏那格要显示的未读数：**只数 @human 且还没读的**。
 * 判据必须和 Rust `rooms::unread_mentions` 逐字一致 —— 灯上数 2、页签数 3
 * 会让人以为有一个数字是假的。
 */
export function mentionUnread(
  messages: ChatRoomMessage[],
  read: Record<string, number>,
): number {
  return messages.filter(
    (message) => message.mentions_me && message.seq > roomReadOf(read, message.room),
  ).length;
}

/** 一间房里还没读的 @human 条数（房间列表那枚小点/数字用）。 */
export function mentionsInRoom(
  messages: ChatRoomMessage[],
  read: Record<string, number>,
  room: string,
): number {
  const cursor = roomReadOf(read, room);
  return messages.filter(
    (message) =>
      message.room === room && message.mentions_me && message.seq > cursor,
  ).length;
}

/** 某个房间最新一条的 seq（「已读」要写到这个值）；没有消息就是 0。 */
export function latestSeqOf(messages: ChatRoomMessage[], room: string): number {
  let max = 0;
  for (const message of messages) {
    if (message.room === room && message.seq > max) max = message.seq;
  }
  return max;
}

/**
 * 把缓存里的跨房间消息和点开房间时补拉的一页按 seq 合并去重、按时间正序。
 * 设置页「聊天室」和收件箱里的紧凑聊天室视图共用这一份，免得两处合并规则漂移。
 */
export function mergeRoomThread(
  cached: ChatRoomMessage[],
  fetched: ChatRoomMessage[],
  room: string,
): ChatRoomMessage[] {
  const bySeq = new Map<number, ChatRoomMessage>();
  for (const message of cached) {
    if (message.room === room) bySeq.set(message.seq, message);
  }
  for (const message of fetched) {
    if (message.room === room) bySeq.set(message.seq, message);
  }
  return [...bySeq.values()].sort((a, b) => a.seq - b.seq);
}

/** 某间房里 seq 比 `cursor` 新的条数（离开底部后提示「N 条新消息」用）。 */
export function countMessagesAfter(
  messages: ChatRoomMessage[],
  room: string,
  cursor: number,
): number {
  return messages.filter(
    (message) => message.room === room && message.seq > cursor,
  ).length;
}

/** 每间房最后一条消息（房间列表拿它做预览）。 */
export function latestMessagesByRoom(
  messages: ChatRoomMessage[],
): Map<string, ChatRoomMessage> {
  const latest = new Map<string, ChatRoomMessage>();
  for (const message of messages) {
    const previous = latest.get(message.room);
    if (!previous || message.seq > previous.seq) latest.set(message.room, message);
  }
  return latest;
}
