/**
 * 聊天室（M2）的线上类型与纯函数。
 *
 * 类型与 Rust 侧 `src-tauri/src/rooms.rs` 的 `RoomsState` / `RoomMessage` /
 * `RoomView` 一一对应（snake_case）。`@you` 的识别在 Rust 那边算好放在
 * `mentions_me` 上 —— 这里不再实现一遍边界规则，两处各写一套迟早会对不上。
 */

export interface ChatRoomMessage {
  seq: number;
  room: string;
  author: string;
  text: string;
  at_ms: number;
  /** 这一条有没有 @ 人类（`@you`），Rust 用共享的 `mention::mentions` 算的。 */
  mentions_me: boolean;
}

export interface ChatRoomSummary {
  room: string;
  total: number;
  last_seq: number;
  last_at_ms: number;
  authors: string[];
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
 * 某个房间的未读条数（**所有**没读过的，不只 @you —— 房间列表里那颗点用）。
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
 * 灯上/左栏那格要显示的未读数：**只数 @you 且还没读的**。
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

/** 一间房里还没读的 @you 条数（房间列表那枚小点/数字用）。 */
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
