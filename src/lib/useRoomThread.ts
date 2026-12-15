import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { inTauri } from "./env";
import { useVisible } from "./useVisible";
import {
  latestSeqOf,
  mergeRoomThread,
  roomReadOf,
  type ChatRoomMessage,
  type RoomsState,
} from "./chat";

/**
 * 打开某间房的线程状态：合并缓存 + 补拉一页、打开即推进该房间已读游标、
 * 房间仍开着时新到的消息也立刻标已读。
 *
 * 设置页「聊天室」和收件箱面板的聊天室页共用它 —— 「打开就算读」的判据
 * 和防重复 IPC 的 `sentRead` 只能有一份，否则两个入口会互相把游标写乱。
 */
export function useRoomThread(state: RoomsState | null, selected: string | null) {
  const [fetched, setFetched] = useState<{
    room: string;
    messages: ChatRoomMessage[];
  } | null>(null);
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const requestId = useRef(0);
  // 窗口藏起来时轮询仍会推新消息 —— 那不算「正在看」，不能替用户把未读吞掉。
  const visible = useVisible();
  // 已发出的最大已读 seq。状态事件回推之前 `read` 还是旧值；不记着它，同一个
  // seq 会在每次重渲染时反复发 IPC。
  const sentRead = useRef<Record<string, number>>({});

  const messages = state?.messages ?? [];
  const read = state?.read ?? {};
  const fetchedMessages =
    fetched && fetched.room === selected ? fetched.messages : null;
  const thread = useMemo(
    () =>
      selected
        ? mergeRoomThread(messages, fetchedMessages ?? [], selected)
        : [],
    [messages, fetchedMessages, selected],
  );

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
        .then((page) => {
          if (requestId.current !== request) return;
          setFetched({ room, messages: page });
          const seq = latestSeqOf(page, room);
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

  // 房间开着且窗口真的在屏幕上时，新到的消息才算「正在看」：轮询把它们并进
  // 线程后标已读。窗口藏起来时（收件箱 / 设置窗只隐藏不销毁）绝不能代读。
  useEffect(() => {
    if (!selected || !visible) return;
    const seq = latestSeqOf(thread, selected);
    if (seq > 0) markRead(selected, seq);
  }, [selected, thread, markRead, visible]);

  const reload = useCallback(() => {
    if (selected) loadRoom(selected);
  }, [selected, loadRoom]);

  return { thread, loading, error, setError, loadRoom, reload };
}
