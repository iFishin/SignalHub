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
  type RoomsState,
} from "../lib/chat";
import type { Messages } from "../lib/i18n";
import { initialOf, toneClass } from "../lib/identity";
import { useRoomThread } from "../lib/useRoomThread";
import { useThreadScroll } from "../lib/useThreadScroll";
import { ChatComposer } from "./ChatComposer";
import { InboxServerEmpty } from "./InboxServerEmpty";

/**
 * 收件箱面板里的「聊天室」页签。
 *
 * 和设置页的 `ChatRooms` 看的是同一份 `RoomsState`，共用 `useRoomThread` 的
 * 「打开即已读 + 补拉一页」逻辑；差异只在密度：面板默认 420px 宽、常驻在屏幕角上，
 * 所以做成**两级**——先房间列表，点进去看线程，返回键回列表。直接塞两栏会把
 * 房间名和正文都挤成省略号。
 *
 * 精确到「@human」的未读和设置页、灯上、左栏同一条判据（`mentionsInRoom`），
 * 普通房间闲聊只在列表里显示条数/预览，不点亮任何未读标记。
 */

interface Props {
  m: Messages;
  state: RoomsState | null;
  /** 「多久以前」由面板壳那只钟提供，和其它页签共用同一个 now。 */
  now: number;
  /** 没配 / 连不上时，把用户送回设置页「连接 → Call Me」的服务器子页。 */
  onConfigure: () => void;
  /** 见 `InboxServerEmpty`：之前开过本机服务时，空态直接给「启用」。 */
  canEnableLocal?: boolean;
  localBusy?: boolean;
  localError?: string | null;
  onEnableLocal?: () => void;
}

export function InboxRooms({
  m,
  state,
  now,
  onConfigure,
  canEnableLocal = false,
  localBusy = false,
  localError = null,
  onEnableLocal,
}: Props) {
  const r = m.rooms;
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
  const latestByRoom = useMemo(() => latestMessagesByRoom(messages), [messages]);
  const query = roomQuery.trim().toLowerCase();
  const visibleRooms = query
    ? rooms.filter((room) => room.room.toLowerCase().includes(query))
    : rooms;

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

  const openRoom = (room: string) => {
    setSelected(room);
    rememberLastRoom(room);
    setCopied(null);
    loadRoom(room);
  };

  /** 回到房间列表：同时忘掉「上次打开的房间」，否则切走页签再回来又被送回这里。 */
  const backToRooms = () => {
    setSelected(null);
    rememberLastRoom(null);
    setCopied(null);
  };

  const copy = (seq: number, text: string) => {
    navigator.clipboard
      .writeText(text)
      .then(() => {
        setCopied(seq);
        window.setTimeout(() => setCopied(null), 1500);
      })
      .catch((err) => setError(String(err)));
  };

  const clear = () => {
    if (!window.confirm(r.clearRoomConfirm)) return;
    void (async () => {
      const ok = await clearRoom();
      if (!ok) return;
      backToRooms();
    })();
  };

  const recall = (seq: number, author: string) => {
    if (!window.confirm(r.revokeConfirm)) return;
    void revokeMessage(seq, author);
  };

  const emptyState = (label: string, detail?: string, action?: string) => (
    <div className="inbox-scroll">
      <div className="inbox-empty">
        <p className="inbox-empty-hint">{label}</p>
        {detail && <p className="inbox-empty-error">{detail}</p>}
        {action && (
          <div className="inbox-empty-actions">
            <button type="button" className="inbox-btn" onClick={onConfigure}>
              {action}
            </button>
          </div>
        )}
      </div>
    </div>
  );

  // 服务器不可用时：之前开启过本机服务就直接在面板里「启用」；从没配过才送去
  // 设置页（Call Me → 服务器）。和留言页签同一套判据、同一个 `InboxServerEmpty`。
  const quickEnable = canEnableLocal && !!onEnableLocal;
  const serverEmpty = (
    hint: string,
    detail?: string | null,
    configureLabel: string = r.goConfigure,
  ) => (
    <div className="inbox-scroll">
      <div className="inbox-empty">
        <InboxServerEmpty
          m={m}
          hint={hint}
          detail={detail}
          error={localError}
          canEnable={quickEnable}
          busy={localBusy}
          configureLabel={configureLabel}
          onConfigure={onConfigure}
          onEnable={onEnableLocal ?? (() => {})}
        />
      </div>
    </div>
  );

  if (state === null) return emptyState(r.loading);
  if (!state.enabled) {
    return quickEnable
      ? serverEmpty(m.callme.localOfflineEnable)
      : serverEmpty(r.emptyNoServer);
  }
  if (!state.ok && state.error) {
    return quickEnable
      ? serverEmpty(m.callme.localOfflineEnable, state.error)
      : serverEmpty(r.emptyOffline, state.error, r.checkServer);
  }
  if (rooms.length === 0) return emptyState(r.emptyNoRooms);

  const selectedSummary = selected
    ? rooms.find((room) => room.room === selected)
    : undefined;
  const memberAuthors = selected
    ? [
        ...new Set(
          [...(selectedSummary?.authors ?? []), ...thread.map((message) => message.author)].map(
            normalizeAuthor,
          ),
        ),
      ]
    : [];
  const selectedTotal = selectedSummary?.total ?? thread.length;

  if (selected) {
    return (
      <div className="inbox-chat">
        <div className="inbox-chat-head">
          <button
            type="button"
            className="inbox-icon inbox-chat-back"
            aria-label={r.back}
            title={r.back}
            onClick={backToRooms}
          >
            ←
          </button>
          <span
            className={`inbox-chat-badge ${toneClass(selected)}`}
            aria-hidden="true"
          >
            #
          </span>
          <span className="inbox-chat-title">
            <span className="inbox-chat-room">{selected}</span>
            <span className="inbox-chat-meta">
              {r.messageCount(selectedTotal)}
              {memberAuthors.length > 0 &&
                ` · ${r.members(memberAuthors.length)}`}
            </span>
          </span>
          {memberAuthors.length > 0 && (
            <span
              className="inbox-chat-members"
              aria-label={r.members(memberAuthors.length)}
            >
              {memberAuthors.slice(0, 3).map((author) => (
                <span
                  key={author}
                  className={`inbox-chat-member ${toneClass(normalizeAuthor(author))}`}
                  title={authorLabel(author, r.selfName)}
                >
                  {initialOf(authorLabel(author, r.selfName))}
                </span>
              ))}
              {memberAuthors.length > 3 && (
                <span className="inbox-chat-member inbox-chat-member-more">
                  +{memberAuthors.length - 3}
                </span>
              )}
            </span>
          )}
          <button
            type="button"
            className="inbox-chat-clear"
            disabled={clearing}
            onClick={clear}
          >
            {clearing ? r.clearing : r.clearRoom}
          </button>
        </div>

        <div className="inbox-chat-body">
          <div
            className="inbox-chat-scroll"
            ref={scrollRef}
            onScroll={onScroll}
          >
            {loadingOlder && (
              <p className="inbox-chat-note" role="status">
                {r.loadingOlder}
              </p>
            )}
            {reachedOldest && !loadingOlder && (
              <p className="inbox-chat-note">{r.noMoreOlder}</p>
            )}
            {loading && thread.length === 0 ? (
              <div className="inbox-empty inbox-chat-empty">
                <p className="inbox-empty-hint">{r.loading}</p>
              </div>
            ) : thread.length === 0 ? (
              <div className="inbox-empty inbox-chat-empty">
                <p className="inbox-empty-hint">{r.emptyRoom}</p>
              </div>
            ) : (
              <div className="inbox-chat-msgs">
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
                        <div className="inbox-chat-day">
                          <span>{dayLabelOf(message.at_ms, now, r)}</span>
                        </div>
                      )}
                      {firstUnread && (
                        <div className="inbox-chat-new">
                          <span>{r.newDivider}</span>
                        </div>
                      )}
                      <article
                        className="inbox-chat-msg"
                        data-unread={unread || undefined}
                        data-mentions={message.mentions_me || undefined}
                        data-revoked={message.revoked || undefined}
                      >
                        <span
                          className={`inbox-chat-avatar ${toneClass(normalizeAuthor(message.author))}`}
                          aria-hidden="true"
                        >
                          {initialOf(authorLabel(message.author, r.selfName))}
                        </span>
                        <div className="inbox-chat-main">
                          <div className="inbox-chat-msg-head">
                            <span className="inbox-chat-author">
                              {authorLabel(message.author, r.selfName)}
                            </span>
                            {!message.revoked && message.mentions_me && (
                              <span className="inbox-chat-you">{r.youTag}</span>
                            )}
                            <span
                              className="inbox-chat-age"
                              title={formatAbsoluteTime(message.at_ms)}
                            >
                              {formatAge(message.at_ms, now)}
                            </span>
                            {!message.revoked && (
                              <button
                                type="button"
                                className="inbox-chat-copy"
                                onClick={() => copy(message.seq, message.text)}
                              >
                                {copied === message.seq
                                  ? r.copiedText
                                  : r.copyText}
                              </button>
                            )}
                            {canRevoke(message) && (
                              <button
                                type="button"
                                className="inbox-chat-revoke"
                                disabled={revokingSeq === message.seq}
                                onClick={() => recall(message.seq, message.author)}
                              >
                                {revokingSeq === message.seq
                                  ? r.revoking
                                  : r.revoke}
                              </button>
                            )}
                          </div>
                          {message.revoked ? (
                            <div className="inbox-chat-body inbox-chat-revoked">
                              {r.revoked}
                            </div>
                          ) : (
                            <div className="inbox-chat-body">{message.text}</div>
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
              className="inbox-chat-jump"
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
          variant="inbox"
          sending={sending}
          onSend={sendMessage}
          onSent={jumpToLatest}
        />
        {error && (
          <p className="inbox-rooms-error" role="alert">
            {error}
          </p>
        )}
      </div>
    );
  }

  return (
    <div className="inbox-scroll">
      <div className="inbox-rooms">
        <div className="inbox-room-filter">
          <input
            className="inbox-room-filter-input"
            type="search"
            value={roomQuery}
            placeholder={r.filterPlaceholder}
            aria-label={r.filterPlaceholder}
            onChange={(event) => setRoomQuery(event.target.value)}
          />
        </div>
        {visibleRooms.length === 0 ? (
          <p className="inbox-room-empty">{r.filterNoRooms}</p>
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
            const unreadLabel =
              mentions > 0
                ? r.unread(mentions)
                : unread > 0
                  ? r.unreadPlain(unread)
                  : null;
            return (
              <button
                type="button"
                className="inbox-room-row"
                key={room.room}
                aria-label={
                  unreadLabel
                    ? `${room.room} · ${r.messageCount(room.total)} · ${unreadLabel}`
                    : `${room.room} · ${r.messageCount(room.total)}`
                }
                onClick={() => openRoom(room.room)}
              >
                <span
                  className={`inbox-room-badge ${toneClass(room.room)}`}
                  aria-hidden="true"
                >
                  #
                </span>
                <span className="inbox-room-main">
                  <span className="inbox-room-line">
                    <span className="inbox-room-name">{room.room}</span>
                    <span
                      className="inbox-age"
                      title={formatAbsoluteTime(room.last_at_ms)}
                    >
                      {formatAge(room.last_at_ms, now)}
                    </span>
                  </span>
                  {latest && (
                    <span className="inbox-room-preview">
                      <span
                        className={`inbox-room-author ${toneClass(normalizeAuthor(latest.author))}`}
                      >
                        {authorLabel(latest.author, r.selfName)}
                      </span>
                      {preview}
                    </span>
                  )}
                  <span className="inbox-room-foot">
                    <span className="inbox-room-meta">
                      {r.messageCount(room.total)}
                      {room.authors.length > 0 &&
                        ` · ${r.members(room.authors.length)}`}
                    </span>
                    {mentions > 0 ? (
                      <span className="inbox-room-mention">
                        <span
                          className="inbox-room-mention-dot"
                          aria-hidden="true"
                        />
                        {r.unread(mentions)}
                      </span>
                    ) : unread > 0 ? (
                      <span className="inbox-room-unread">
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
      {error && (
        <p className="inbox-rooms-error" role="alert">
          {error}
        </p>
      )}
    </div>
  );
}
