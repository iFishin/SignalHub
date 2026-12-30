import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { inTauri } from "./env";
import { useVisible } from "./useVisible";
import {
  latestSeqOf,
  mergeRoomThread,
  roomReadOf,
  type ChatRoomMessage,
  type ChatRoomPage,
  type RoomsState,
} from "./chat";

/**
 * 打开某间房的线程状态：合并缓存 + 补拉最新一页、打开即推进该房间已读游标、
 * 房间仍开着时新到的消息也立刻标已读；再往上滑时按 `before` 分页补更早的历史。
 *
 * 设置页「聊天室」和收件箱面板的聊天室页共用它 —— 「打开就算读」的判据
 * 和防重复 IPC 的 `sentRead` 只能有一份，否则两个入口会互相把游标写乱。
 */
export function useRoomThread(state: RoomsState | null, selected: string | null) {
  const [fetched, setFetched] = useState<{
    room: string;
    messages: ChatRoomMessage[];
    hasOlder: boolean;
  } | null>(null);
  // 往上滑补回来的老历史（只属于当前这间房；换房间 / 刷新就清掉）。
  const [older, setOlder] = useState<{
    room: string;
    messages: ChatRoomMessage[];
    hasOlder: boolean;
    loaded: boolean;
  } | null>(null);
  const [loading, setLoading] = useState(false);
  const [loadingOlder, setLoadingOlder] = useState(false);
  const [sending, setSending] = useState(false);
  const [clearing, setClearing] = useState(false);
  const [revokingSeq, setRevokingSeq] = useState<number | null>(null);
  const [error, setError] = useState<string | null>(null);
  // 打开这间房那一刻的已读游标：线程里的「新消息」高亮和分隔线按它算。
  // 不能直接拿实时 `read` —— 打开房间会立刻把游标推到最新，高亮会被自己
  // 的已读推进抹掉，等于什么都看不见。
  const [openedRead, setOpenedRead] = useState<{
    room: string;
    seq: number;
  } | null>(null);
  const requestId = useRef(0);
  const olderRequestId = useRef(0);
  const olderLoadingRef = useRef(false);
  // 窗口藏起来时轮询仍会推新消息 —— 那不算「正在看」，不能替用户把未读吞掉。
  const visible = useVisible();
  // 已发出的最大已读 seq。状态事件回推之前 `read` 还是旧值；不记着它，同一个
  // seq 会在每次重渲染时反复发 IPC。
  const sentRead = useRef<Record<string, number>>({});

  const messages = state?.messages ?? [];
  const read = state?.read ?? {};
  const fetchedMessages =
    fetched && fetched.room === selected ? fetched.messages : null;
  const activeOlder = older && older.room === selected ? older : null;
  const thread = useMemo(
    () =>
      selected
        ? mergeRoomThread(
            messages,
            [
              ...(activeOlder ? activeOlder.messages : []),
              ...(fetchedMessages ?? []),
            ],
            selected,
          )
        : [],
    [messages, activeOlder, fetchedMessages, selected],
  );

  const hasOlder = activeOlder
    ? activeOlder.hasOlder
    : fetched && fetched.room === selected
      ? fetched.hasOlder
      : false;
  // 用户真的翻过老历史、并且已经翻到头了：界面可以在列表顶端说一句「已经是最早」。
  const reachedOldest = !!activeOlder?.loaded && !activeOlder.hasOlder;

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
      // 重新打开 / 刷新这间房：把之前翻过的老历史清掉，从最新一页重新开始；
      // 也作废还在路上的旧「往老翻」请求，免得晚回来的又把状态写回去。
      olderRequestId.current += 1;
      olderLoadingRef.current = false;
      setOlder(null);
      setLoadingOlder(false);
      setLoading(true);
      setError(null);
      invoke<ChatRoomPage>("get_room_messages", { room, before: null })
        .then((page) => {
          if (requestId.current !== request) return;
          setFetched({
            room,
            messages: page.messages,
            hasOlder: page.has_older,
          });
          const seq = latestSeqOf(page.messages, room);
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

  /** 往上滑时补更早的一页；返回 false 表示这次没发起（还没到头 / 已在拉）。 */
  const loadOlder = useCallback((): boolean => {
    if (!inTauri || !selected || olderLoadingRef.current) return false;
    const room = selected;
    const currentOlder = older && older.room === room ? older : null;
    const latest = fetched && fetched.room === room ? fetched : null;
    const canOlder = currentOlder
      ? currentOlder.hasOlder
      : latest
        ? latest.hasOlder
        : false;
    if (!canOlder) return false;
    const first = thread.find((message) => message.room === room);
    if (!first) return false;
    const request = ++olderRequestId.current;
    olderLoadingRef.current = true;
    setLoadingOlder(true);
    setError(null);
    invoke<ChatRoomPage>("get_room_messages", { room, before: first.seq })
      .then((page) => {
        if (olderRequestId.current !== request) return;
        // 只收比当前最旧还早的。没升级的服务端不认 `before` 时会原样回最新一页 ——
        // 过滤后为空，视为翻到头，避免在顶部每滑一次又去要同一页。
        const earlier = page.messages.filter(
          (message) => message.room === room && message.seq < first.seq,
        );
        setOlder((prev) => {
          const base = prev && prev.room === room ? prev.messages : [];
          return {
            room,
            messages: mergeRoomThread(base, earlier, room),
            hasOlder: page.has_older && earlier.length > 0,
            loaded: true,
          };
        });
      })
      .catch((err) => {
        if (olderRequestId.current === request) setError(String(err));
      })
      .finally(() => {
        if (olderRequestId.current === request) {
          olderLoadingRef.current = false;
          setLoadingOlder(false);
        }
      });
    return true;
  }, [selected, older, fetched, thread]);

  /**
   * 以用户身份（`human`）在当前房间说一句。成功返回 true（界面据此清空输入框并
   * 回到底部）；失败把服务器的原话放进 `error` 并返回 false（保留草稿）。
   * 发成功的那条由 Rust 直接并进缓存并广播回来，这里不用乐观插入。
   */
  const sendMessage = useCallback(
    async (text: string): Promise<boolean> => {
      const room = selected;
      const body = text.trim();
      if (!inTauri || !room || !body) return false;
      setSending(true);
      setError(null);
      try {
        await invoke("rooms_send_message", { room, text: body });
        return true;
      } catch (err) {
        setError(String(err));
        return false;
      } finally {
        setSending(false);
      }
    },
    [selected],
  );

  /**
   * 撤回自己（`human`，改名前的旧消息作者是 `you`）的一条消息。服务端要求请求
   * 里的作者与那条消息一致，所以 `author` 由界面传该条的真实作者。服务端清空
   * 正文并留占位；成功后把本机 `fetched` / `older` 里那条也换成撤回态（全局
   * 缓存由 Rust 同步广播回来）。失败把服务器的话放进 `error` 并返回 false。
   */
  const revokeMessage = useCallback(
    async (seq: number, author: string): Promise<boolean> => {
      const room = selected;
      if (!inTauri || !room) return false;
      setRevokingSeq(seq);
      setError(null);
      try {
        await invoke("rooms_revoke_message", { room, seq, author });
        const patch = (list: ChatRoomMessage[]) =>
          list.map((message) =>
            message.room === room && message.seq === seq
              ? { ...message, text: "", revoked: true, mentions_me: false }
              : message,
          );
        setFetched((prev) =>
          prev && prev.room === room
            ? { ...prev, messages: patch(prev.messages) }
            : prev,
        );
        setOlder((prev) =>
          prev && prev.room === room
            ? { ...prev, messages: patch(prev.messages) }
            : prev,
        );
        return true;
      } catch (err) {
        setError(String(err));
        return false;
      } finally {
        setRevokingSeq(null);
      }
    },
    [selected],
  );

  // 房间开着且窗口真的在屏幕上时，新到的消息才算「正在看」：轮询把它们并进
  // 线程后标已读。窗口藏起来时（收件箱 / 设置窗只隐藏不销毁）绝不能代读。
  useEffect(() => {
    if (!selected || !visible) return;
    const seq = latestSeqOf(thread, selected);
    if (seq > 0) markRead(selected, seq);
  }, [selected, thread, markRead, visible]);

  // 每次切换房间时快照一次当时的已读游标（只记一次；后续轮询/已读推进不改它）。
  // 清掉选中（返回列表 / 自动已读期间）时一并清空，下次打开同一间房重新取。
  useEffect(() => {
    if (!selected || !state) {
      setOpenedRead((previous) => (previous === null ? previous : null));
      return;
    }
    setOpenedRead((previous) =>
      previous && previous.room === selected
        ? previous
        : { room: selected, seq: roomReadOf(state.read ?? {}, selected) },
    );
  }, [selected, state]);

  const openedReadSeq =
    openedRead && openedRead.room === selected ? openedRead.seq : 0;

  /** 清空整个房间：服务端抹掉这间房的所有消息，本机缓存同步移除。成功返回 true。 */
  const clearRoom = useCallback(async (): Promise<boolean> => {
    const room = selected;
    if (!inTauri || !room) return false;
    setClearing(true);
    setError(null);
    try {
      await invoke("rooms_clear_room", { room });
      setFetched(null);
      setOlder(null);
      setOpenedRead(null);
      return true;
    } catch (err) {
      setError(String(err));
      return false;
    } finally {
      setClearing(false);
    }
  }, [selected]);

  const reload = useCallback(() => {
    if (selected) loadRoom(selected);
  }, [selected, loadRoom]);

  return {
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
    reload,
  };
}
