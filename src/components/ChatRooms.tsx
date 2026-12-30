import { Fragment, useEffect, useMemo, useRef, useState } from "react";
import { formatAbsoluteTime, formatAge } from "../lib/age";
import {
  authorLabel,
  canRevoke,
  dayKey,
  dayLabelOf,
  latestMessagesByRoom,
  mentionsInRoom,
  normalizeAuthor,
  readLastRoom,
  rememberLastRoom,
  unreadInRoom,
  type ChatRoomMessage,
  type RoomsState,
} from "../lib/chat";
import type { Messages } from "../lib/i18n";
import { initialOf, toneClass } from "../lib/identity";
import { useRoomThread } from "../lib/useRoomThread";
import { useThreadScroll } from "../lib/useThreadScroll";
import { ChatComposer } from "./ChatComposer";
import { PageHeader } from "./settings/SettingsPage";

/**
 * 工作台的「聊天室」页：房间列表 + 选中房间的线程。
 *
 * 阅读语义和「留言」页同一条：**打开房间就把里面的新话标为已读**，不要求再点
 * 「标为已读」。区别在于已读游标按房间存（Rust `chat_read.json`），而灯上只数
 * `@human` 未读 —— 这一页把房间级未读和 @human 未读分开显示，不把日常闲聊变成打扰。
 *
 * 线程按聊天软件的样子滚（逻辑在 `useThreadScroll`，和收件箱面板共用）：点开房间
 * 直接落在最新一条；往上翻之后来了新消息不抢滚动位置，而是给一枚「N 条新消息 ↓」
 * 按钮；滑到顶部再按 `before` 补一页老历史，插进顶部时视口钉在原地。线程底部有
 * 发言框，消息以用户身份（`human`）发出去 —— 智能体回话时的 `@human` 就是叫你。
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

/** 同一天归到同一个 key，用来决定消息之间要不要插日期分隔。 */

export function ChatRooms({ m, state, refresh, goCallMe, now }: Props) {
  const r = m.rooms;
  // 记得上次看的是哪间房：切到别的设置页再回来（组件会被卸载）时，
  // 直接落回那间房，不用每次都重新找一遍。
  const [selected, setSelected] = useState<string | null>(() => readLastRoom());
  const [roomQuery, setRoomQuery] = useState("");
  const [copied, setCopied] = useState<number | null>(null);
  const restoredRef = useRef(false);
  const {
    thread,
    loading,
    loadingOlder,
    sending,
    clearing,
    revokingSeq,
    hasOlder,
    reachedOldest,
    openedReadSeq,
    error,
    setError,
    loadRoom,
    loadOlder,
    sendMessage,
    revokeMessage,
    clearRoom,
    reload: reloadThread,
  } = useRoomThread(state, selected);
  const { scrollRef, onScroll, pendingNew, jumpToLatest } = useThreadScroll({
    room: selected,
    thread,
    hasOlder,
    loadingOlder,
    onLoadOlder: loadOlder,
  });

  const messages = state?.messages ?? [];
  const read = state?.read ?? {};
  const rooms = state?.rooms ?? [];

  // 房间列表里每间房的最后一句，做预览用。
  const latestByRoom = useMemo(() => latestMessagesByRoom(messages), [messages]);
  const query = roomQuery.trim().toLowerCase();
  const visibleRooms = query
    ? rooms.filter((room) => room.room.toLowerCase().includes(query))
    : rooms;

  // 挂载后（或状态刚到）恢复上次打开的房间：还在列表里才载入，否则忘掉它。
  useEffect(() => {
    if (!state || restoredRef.current) return;
    restoredRef.current = true;
    if (!selected) return;
    if (state.rooms.some((room) => room.room === selected)) {
      loadRoom(selected);
    } else {
      setSelected(null);
      rememberLastRoom(null);
    }
  }, [state, selected, loadRoom]);

  // 切房间先清掉上一个房间的补拉结果由 hook 按房间名隔离；这里只需重置复制反馈。
  const openRoom = (room: string) => {
    setSelected(room);
    rememberLastRoom(room);
    setCopied(null);
    loadRoom(room);
  };

  const reload = () => {
    refresh();
    reloadThread();
  };

  const clear = () => {
    if (!window.confirm(r.clearRoomConfirm)) return;
    void (async () => {
      const ok = await clearRoom();
      if (!ok) return;
      setSelected(null);
      rememberLastRoom(null);
      setCopied(null);
      refresh();
    })();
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

  const recall = (message: ChatRoomMessage) => {
    if (!window.confirm(r.revokeConfirm)) return;
    void revokeMessage(message.seq, message.author);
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
    ? [
        ...new Set(
          [...(selectedSummary?.authors ?? []), ...thread.map((message) => message.author)].map(
            normalizeAuthor,
          ),
        ),
      ]
    : [];

  return (
    <div className="chat-rooms-page">
      {header}
      <div className="section section-flush chat-rooms">
        <div className="chat-room-list" aria-label={m.tabRooms}>
          <div className="chat-room-filter">
            <input
              className="input"
              type="search"
              value={roomQuery}
              placeholder={r.filterPlaceholder}
              aria-label={r.filterPlaceholder}
              onChange={(event) => setRoomQuery(event.target.value)}
            />
          </div>
          {visibleRooms.length === 0 ? (
            <p className="chat-room-empty">{r.filterNoRooms}</p>
          ) : (
            visibleRooms.map((room) => {
              const unread = unreadInRoom(messages, read, room.room);
              const mentions = mentionsInRoom(messages, read, room.room);
              const latest = latestByRoom.get(room.room);
              const preview = latest
                ? latest.revoked
                  ? r.revoked
                  : latest.text.replace(/\s+/g, " ").trim()
                : "";
              const active = room.room === selected;
              const unreadLabel =
                mentions > 0
                  ? r.unread(mentions)
                  : unread > 0
                    ? r.unreadPlain(unread)
                    : null;
              return (
                <button
                  key={room.room}
                  type="button"
                  className="chat-room-item"
                  data-active={active}
                  aria-pressed={active}
                  aria-label={
                    unreadLabel
                      ? `${room.room} · ${r.messageCount(room.total)} · ${unreadLabel}`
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
                      <span
                        className="chat-room-time mono"
                        title={formatAbsoluteTime(room.last_at_ms)}
                      >
                        {formatAge(room.last_at_ms, now)}
                      </span>
                    </span>
                    {latest && (
                      <span className="chat-room-preview">
                        <span
                          className={`chat-room-preview-author ${toneClass(normalizeAuthor(latest.author))}`}
                        >
                          {authorLabel(latest.author, r.selfName)}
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
                      {mentions > 0 ? (
                        <span className="chat-room-mention">
                          <span
                            className="chat-room-mention-dot"
                            aria-hidden="true"
                          />
                          {r.unread(mentions)}
                        </span>
                      ) : unread > 0 ? (
                        <span className="chat-room-unread">
                          {r.unreadPlain(unread)}
                        </span>
                      ) : null}
                    </span>
                  </span>
                </button>
              );
            })
          )}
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
                        className={`chat-member ${toneClass(normalizeAuthor(author))}`}
                        title={authorLabel(author, r.selfName)}
                      >
                        {initialOf(authorLabel(author, r.selfName))}
                      </span>
                    ))}
                    {memberAuthors.length > 4 && (
                      <span className="chat-member chat-member-more">
                        +{memberAuthors.length - 4}
                      </span>
                    )}
                  </span>
                )}
                <button
                  type="button"
                  className="btn btn-tiny chat-thread-clear"
                  disabled={clearing}
                  onClick={clear}
                >
                  {clearing ? r.clearing : r.clearRoom}
                </button>
              </div>
              <div className="chat-thread-body">
                <div
                  className="chat-thread-scroll"
                  ref={scrollRef}
                  onScroll={onScroll}
                >
                {loadingOlder && (
                  <p className="chat-thread-note" role="status">
                    {r.loadingOlder}
                  </p>
                )}
                {reachedOldest && !loadingOlder && (
                  <p className="chat-thread-note">{r.noMoreOlder}</p>
                )}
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
                    const unread = message.seq > openedReadSeq;
                    const previous = index > 0 ? thread[index - 1] : null;
                    const newDay =
                      !previous ||
                      dayKey(previous.at_ms) !== dayKey(message.at_ms);
                    const firstUnread =
                      unread && (!previous || previous.seq <= openedReadSeq);
                    return (
                      <Fragment key={message.seq}>
                        {newDay && (
                          <div className="chat-day">
                            <span>
                              {dayLabelOf(message.at_ms, now, r)}
                            </span>
                          </div>
                        )}
                        {firstUnread && (
                          <div className="chat-new">
                            <span>{r.newDivider}</span>
                          </div>
                        )}
                        <article
                          className="chat-msg"
                          data-unread={unread || undefined}
                          data-mentions={message.mentions_me || undefined}
                          data-revoked={message.revoked || undefined}
                        >
                          <span
                            className={`chat-msg-avatar ${toneClass(normalizeAuthor(message.author))}`}
                            aria-hidden="true"
                          >
                            {initialOf(authorLabel(message.author, r.selfName))}
                          </span>
                          <div className="chat-msg-main">
                            <div className="chat-msg-head">
                              <span className="chat-msg-author">
                                {authorLabel(message.author, r.selfName)}
                              </span>
                              {!message.revoked && message.mentions_me && (
                                <span className="chat-you">{r.youTag}</span>
                              )}
                              <span
                                className="chat-msg-age mono"
                                title={formatAbsoluteTime(message.at_ms)}
                              >
                                {formatAge(message.at_ms, now)}
                              </span>
                              {canRevoke(message) && (
                                <button
                                  type="button"
                                  className="btn btn-tiny chat-msg-revoke"
                                  disabled={revokingSeq === message.seq}
                                  onClick={() => recall(message)}
                                >
                                  {revokingSeq === message.seq
                                    ? r.revoking
                                    : r.revoke}
                                </button>
                              )}
                              {!message.revoked && (
                                <button
                                  type="button"
                                  className="btn btn-tiny chat-msg-copy"
                                  onClick={() => copy(message)}
                                >
                                  {copied === message.seq
                                    ? r.copiedText
                                    : r.copyText}
                                </button>
                              )}
                            </div>
                            {message.revoked ? (
                              <div className="chat-msg-body chat-msg-revoked">
                                {r.revoked}
                              </div>
                            ) : (
                              <div className="chat-msg-body">{message.text}</div>
                            )}
                          </div>
                        </article>
                      </Fragment>
                      );
                    })}
                  </div>
                )}
                </div>
                {pendingNew > 0 && (
                  <button
                    type="button"
                    className="chat-jump"
                    title={r.jumpLatest}
                    aria-label={r.jumpLatest}
                    onClick={jumpToLatest}
                  >
                    {r.jumpNew(pendingNew)}
                  </button>
                )}
              </div>
              <ChatComposer
                r={r}
                key={selected}
                draftKey={selected}
                variant="settings"
                sending={sending}
                onSend={sendMessage}
                onSent={jumpToLatest}
              />
            </>
          )}
        </div>
      </div>
      {error && <p className="hook-warn">{error}</p>}
    </div>
  );
}
