import { Fragment, useCallback, useEffect, useMemo, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { formatAge } from "../lib/age";
import {
  latestSeqOf,
  mentionsInRoom,
  roomReadOf,
  type ChatRoomMessage,
  type RoomsState,
} from "../lib/chat";
import { inTauri } from "../lib/env";
import type { Messages } from "../lib/i18n";
import { initialOf, toneClass } from "../lib/identity";
import { PageHeader } from "./settings/SettingsPage";

/**
 * 工作台的「聊天室」页：房间列表 + 选中房间的线程。
 *
 * 阅读语义和「留言」页同一条：**打开房间就把里面的新话标为已读**，不要求再点
 * 「标为已读」。区别在于已读游标按房间存（Rust `chat_read.json`），而灯上只数
 * `@you` 未读 —— 这一页把房间级未读和 @you 未读分开显示，不把日常闲聊变成打扰。
 */

interface Props {
  m: Messages;
  state: RoomsState | null;
  refresh: () => void;
  /** 没配服务器时的出路：跳到「连接 → Call Me」的服务器子页。 */
  goCallMe: (sub: "links" | "server") => void;
  /** 「多久以前」由面板壳里那只只在显示本页时才走的钟提供。 */
  now: number;
}

/** 把缓存里的这份房间发言和点开时补拉的一页按 seq 合并去重、按时间正序。 */
function mergeThread(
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

/** 同一天归到同一个 key，用来决定消息之间要不要插日期分隔。 */
function dayKey(atMs: number): string {
  const date = new Date(atMs);
  return `${date.getFullYear()}-${date.getMonth()}-${date.getDate()}`;
}

/** 线程里的日期分隔：今天 / 昨天 / 同年月日 / 跨年写全。 */
function dayLabelOf(atMs: number, now: number, r: Messages["rooms"]): string {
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

export function ChatRooms({ m, state, refresh, goCallMe, now }: Props) {
  const r = m.rooms;
  const [selected, setSelected] = useState<string | null>(null);
  const [fetched, setFetched] = useState<ChatRoomMessage[]>([]);
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [copied, setCopied] = useState<number | null>(null);
  const requestId = useRef(0);
  // 已发出的最大已读 seq。状态事件回推之前 `read` 还是旧值；不记着它，同一个
  // seq 会在每次重渲染时反复发 IPC。
  const sentRead = useRef<Record<string, number>>({});

  const messages = state?.messages ?? [];
  const read = state?.read ?? {};
  const rooms = state?.rooms ?? [];

  const thread = useMemo(
    () => (selected ? mergeThread(messages, fetched, selected) : []),
    [messages, fetched, selected],
  );

  // 房间列表里每间房的最后一句，做预览用。缓存按全局 seq 排序，倒着找也稳。
  const latestByRoom = useMemo(() => {
    const latest = new Map<string, ChatRoomMessage>();
    for (const message of messages) {
      const previous = latest.get(message.room);
      if (!previous || message.seq > previous.seq) latest.set(message.room, message);
    }
    return latest;
  }, [messages]);

  const markRead = useCallback(
    (room: string, seq: number) => {
      if (!inTauri || seq <= 0) return;
      const known = Math.max(
        roomReadOf(read, room),
        sentRead.current[room] ?? 0,
      );
      if (seq <= known) return;
      sentRead.current[room] = seq;
      invoke("rooms_mark_read", { room, seq }).catch((err) => {
        if (sentRead.current[room] === seq) delete sentRead.current[room];
        setError(String(err));
      });
    },
    [read],
  );

  const loadRoom = useCallback(
    (room: string) => {
      if (!inTauri) return;
      const request = ++requestId.current;
      setLoading(true);
      setError(null);
      invoke<ChatRoomMessage[]>("get_room_messages", { room })
        .then((messages) => {
          if (requestId.current !== request) return;
          setFetched(messages);
          const seq = latestSeqOf(messages, room);
          if (seq > 0) markRead(room, seq);
        })
        .catch((err) => {
          if (requestId.current !== request) return;
          setError(String(err));
        })
        .finally(() => {
          if (requestId.current === request) setLoading(false);
        });
    },
    [markRead],
  );

  // 切房间先清掉上一个房间的补拉结果，再拉新的；不把旧房间的话混进新线程。
  const openRoom = (room: string) => {
    setSelected(room);
    setFetched([]);
    setCopied(null);
    loadRoom(room);
  };

  // 房间开着的时候新到的消息也算「正在看」：轮询把它们并进线程后立刻标已读。
  useEffect(() => {
    if (!selected) return;
    const seq = latestSeqOf(thread, selected);
    if (seq > 0) markRead(selected, seq);
  }, [selected, thread, markRead]);

  const reload = () => {
    refresh();
    if (selected) loadRoom(selected);
  };

  const copy = (message: ChatRoomMessage) => {
    navigator.clipboard
      .writeText(message.text)
      .then(() => {
        setCopied(message.seq);
        window.setTimeout(() => setCopied(null), 1500);
      })
      .catch((err) => setError(String(err)));
  };

  const header = (
    <PageHeader title={m.tabRooms} hint={m.pageHint.rooms}>
      <button type="button" className="btn btn-tiny" onClick={reload}>
        {r.reload}
      </button>
    </PageHeader>
  );

  if (state === null) {
    return (
      <>
        {header}
        <p className="empty">{r.loading}</p>
      </>
    );
  }

  if (!state.enabled) {
    return (
      <>
        {header}
        <div className="section section-flush">
          <p className="empty">{r.emptyNoServer}</p>
          <button
            type="button"
            className="btn btn-tiny"
            onClick={() => goCallMe("server")}
          >
            {r.goConfigure}
          </button>
        </div>
      </>
    );
  }

  // 配了但连不上：先解释原因，别让人以为只是「还没有房间」。
  if (!state.ok && state.error) {
    return (
      <>
        {header}
        <div className="section section-flush">
          <p className="empty">{r.emptyOffline}</p>
          <p className="hint mono">{state.error}</p>
          <button
            type="button"
            className="btn btn-tiny"
            onClick={() => goCallMe("server")}
          >
            {r.checkServer}
          </button>
        </div>
      </>
    );
  }

  if (rooms.length === 0) {
    return (
      <>
        {header}
        <div className="section section-flush">
          <p className="empty">{r.emptyNoRooms}</p>
        </div>
      </>
    );
  }

  const selectedSummary = selected
    ? rooms.find((room) => room.room === selected)
    : undefined;
  const selectedTotal = selectedSummary?.total ?? thread.length;
  const memberAuthors = selected
    ? [...new Set([...(selectedSummary?.authors ?? []), ...thread.map((message) => message.author)])]
    : [];

  return (
    <>
      {header}
      <div className="section section-flush chat-rooms">
        <div className="chat-room-list" aria-label={m.tabRooms}>
          {rooms.map((room) => {
            const mentions = mentionsInRoom(messages, read, room.room);
            const latest = latestByRoom.get(room.room);
            const preview = latest ? latest.text.replace(/\s+/g, " ").trim() : "";
            const active = room.room === selected;
            return (
              <button
                key={room.room}
                type="button"
                className="chat-room-item"
                data-active={active}
                aria-pressed={active}
                aria-label={
                  mentions > 0
                    ? `${room.room} · ${r.messageCount(room.total)} · ${r.unread(mentions)}`
                    : `${room.room} · ${r.messageCount(room.total)}`
                }
                onClick={() => openRoom(room.room)}
              >
                <span
                  className={`chat-room-badge ${toneClass(room.room)}`}
                  aria-hidden="true"
                >
                  #
                </span>
                <span className="chat-room-main">
                  <span className="chat-room-head">
                    <span className="chat-room-name">{room.room}</span>
                    <span className="chat-room-time mono">
                      {formatAge(room.last_at_ms, now)}
                    </span>
                  </span>
                  {latest && (
                    <span className="chat-room-preview">
                      <span
                        className={`chat-room-preview-author ${toneClass(latest.author)}`}
                      >
                        {latest.author}
                      </span>
                      <span className="chat-room-preview-text">{preview}</span>
                    </span>
                  )}
                  <span className="chat-room-foot">
                    <span className="chat-room-meta">
                      {r.messageCount(room.total)}
                      {room.authors.length > 0 &&
                        ` · ${r.members(room.authors.length)}`}
                    </span>
                    {mentions > 0 && (
                      <span className="chat-room-mention">
                        <span
                          className="chat-room-mention-dot"
                          aria-hidden="true"
                        />
                        {r.unread(mentions)}
                      </span>
                    )}
                  </span>
                </span>
              </button>
            );
          })}
        </div>

        <div className="chat-thread">
          {!selected ? (
            <div className="chat-placeholder">
              <span className="chat-placeholder-glyph" aria-hidden="true">
                #
              </span>
              <p className="empty">{r.pickRoom}</p>
            </div>
          ) : (
            <>
              <div className="chat-thread-head">
                <span
                  className={`chat-thread-badge ${toneClass(selected)}`}
                  aria-hidden="true"
                >
                  #
                </span>
                <span className="chat-thread-title">
                  <span className="chat-thread-room">{selected}</span>
                  <span className="chat-thread-meta">
                    {r.messageCount(selectedTotal)}
                    {memberAuthors.length > 0 &&
                      ` · ${r.members(memberAuthors.length)}`}
                  </span>
                </span>
                {memberAuthors.length > 0 && (
                  <span
                    className="chat-members"
                    aria-label={r.members(memberAuthors.length)}
                  >
                    {memberAuthors.slice(0, 4).map((author) => (
                      <span
                        key={author}
                        className={`chat-member ${toneClass(author)}`}
                        title={author}
                      >
                        {initialOf(author)}
                      </span>
                    ))}
                    {memberAuthors.length > 4 && (
                      <span className="chat-member chat-member-more">
                        +{memberAuthors.length - 4}
                      </span>
                    )}
                  </span>
                )}
              </div>
              {loading && thread.length === 0 ? (
                <p className="empty">{r.loading}</p>
              ) : thread.length === 0 ? (
                <div className="chat-placeholder chat-placeholder-inline">
                  <span className="chat-placeholder-glyph" aria-hidden="true">
                    #
                  </span>
                  <p className="empty">{r.emptyRoom}</p>
                </div>
              ) : (
                <div className="chat-msgs">
                  {thread.map((message, index) => {
                    const unread =
                      message.seq > roomReadOf(read, message.room);
                    const previous = index > 0 ? thread[index - 1] : null;
                    const newDay =
                      !previous ||
                      dayKey(previous.at_ms) !== dayKey(message.at_ms);
                    return (
                      <Fragment key={message.seq}>
                        {newDay && (
                          <div className="chat-day">
                            <span>
                              {dayLabelOf(message.at_ms, now, r)}
                            </span>
                          </div>
                        )}
                        <article
                          className="chat-msg"
                          data-unread={unread || undefined}
                          data-mentions={message.mentions_me || undefined}
                        >
                          <span
                            className={`chat-msg-avatar ${toneClass(message.author)}`}
                            aria-hidden="true"
                          >
                            {initialOf(message.author)}
                          </span>
                          <div className="chat-msg-main">
                            <div className="chat-msg-head">
                              <span className="chat-msg-author">
                                {message.author}
                              </span>
                              {message.mentions_me && (
                                <span className="chat-you">{r.youTag}</span>
                              )}
                              <span className="chat-msg-age mono">
                                {formatAge(message.at_ms, now)}
                              </span>
                              <button
                                type="button"
                                className="btn btn-tiny chat-msg-copy"
                                onClick={() => copy(message)}
                              >
                                {copied === message.seq
                                  ? r.copiedText
                                  : r.copyText}
                              </button>
                            </div>
                            <div className="chat-msg-body">{message.text}</div>
                          </div>
                        </article>
                      </Fragment>
                    );
                  })}
                </div>
              )}
            </>
          )}
        </div>
      </div>
      {error && <p className="hook-warn">{error}</p>}
    </>
  );
}
