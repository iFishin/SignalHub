import { useCallback, useEffect, useLayoutEffect, useRef, useState } from "react";
import {
  countMessagesAfter,
  latestSeqOf,
  type ChatRoomMessage,
} from "./chat";
import { isNearBottom, isNearTop, scrollTopAfterPrepend } from "./chatScroll";

interface Options {
  /** 当前打开的房间（null = 在房间列表 / 还没选）。 */
  room: string | null;
  thread: ChatRoomMessage[];
  /** 这间房还有没有更早的历史可补。 */
  hasOlder: boolean;
  loadingOlder: boolean;
  /** 请求更早一页；返回 false 表示这次没发起（还没准备好 / 已经到头）。 */
  onLoadOlder: () => boolean;
}

export interface ThreadScroll {
  /** 挂在线程滚动容器上的 callback ref（`.chat-thread-scroll` / `.inbox-chat-scroll`）。 */
  scrollRef: (node: HTMLDivElement | null) => void;
  onScroll: () => void;
  /** 离开最新一条之后累计到了多少条新消息；贴底 / 跳转之后归零。 */
  pendingNew: number;
  /** 滚回最底部并恢复自动跟随。 */
  jumpToLatest: () => void;
}

/**
 * 聊天室线程的滚动行为，设置页与收件箱面板共用：
 *
 * 1. **点开房间就落到最新一条**：进房间那一帧 `scrollTop = scrollHeight`；首次
 *    补拉回来也在同一支 effect 里贴底，不需要用户再往下滚。
 * 2. **贴在底部时来新消息就继续贴着**；如果用户往上翻过（不在底部），新消息
 *    不改滚动位置，只累计 `pendingNew`，界面据此显示「N 条新消息 ↓」按钮。
 * 3. **滑到顶部附近补老历史**：触发 `onLoadOlder`，插进顶部后按高度差把
 *    `scrollTop` 补回去，眼前那条旧消息不跳。
 *
 * 只管视口，不管已读游标 —— 已读仍由 `useRoomThread` 按「房间开着且窗口可见」
 * 推进，翻历史不影响它。
 */
export function useThreadScroll({
  room,
  thread,
  hasOlder,
  loadingOlder,
  onLoadOlder,
}: Options): ThreadScroll {
  const [scroller, setScroller] = useState<HTMLDivElement | null>(null);
  const scrollRef = useCallback((node: HTMLDivElement | null) => {
    setScroller(node);
  }, []);
  const [pendingNew, setPendingNew] = useState(0);

  // 下面这些都是生命周期内要读最新值、但不想因为它们重建回调和重跑 effect 的。
  const scrollerRef = useRef<HTMLDivElement | null>(null);
  scrollerRef.current = scroller;
  const stickRef = useRef(true);
  const roomRef = useRef<string | null>(null);
  const seenSeqRef = useRef(0);
  const threadRef = useRef(thread);
  threadRef.current = thread;
  const hasOlderRef = useRef(hasOlder);
  hasOlderRef.current = hasOlder;
  const loadingOlderRef = useRef(loadingOlder);
  loadingOlderRef.current = loadingOlder;
  const onLoadOlderRef = useRef(onLoadOlder);
  onLoadOlderRef.current = onLoadOlder;

  // 已经把一次补拉发出去了、但 `loadingOlder` 还没回推的那一两帧里别再发第二次。
  const askingRef = useRef(false);
  // 补历史前的高度 / 位置：React 把老消息插到顶部之后，在 layout 阶段把视口钉回去。
  const prependRef = useRef<{
    room: string;
    firstSeq: number;
    height: number;
    top: number;
  } | null>(null);

  // 进房间、切房间、线程更新（新消息 / 补回老历史）都在同一支 effect 里算清。
  useLayoutEffect(() => {
    if (!room) {
      roomRef.current = null;
      stickRef.current = true;
      seenSeqRef.current = 0;
      prependRef.current = null;
      askingRef.current = false;
      setPendingNew(0);
      return;
    }
    if (!scroller) return;

    if (roomRef.current !== room) {
      roomRef.current = room;
      stickRef.current = true;
      seenSeqRef.current = latestSeqOf(thread, room);
      prependRef.current = null;
      askingRef.current = false;
      setPendingNew(0);
      // 点进房间默认就在最新一条：首屏和补拉回来那一帧都落到底。
      scroller.scrollTop = scroller.scrollHeight;
      return;
    }

    const pendingPrepend = prependRef.current;
    if (
      pendingPrepend &&
      pendingPrepend.room === room &&
      thread.length > 0 &&
      thread[0].seq < pendingPrepend.firstSeq
    ) {
      scroller.scrollTop = scrollTopAfterPrepend(
        pendingPrepend.top,
        pendingPrepend.height,
        scroller.scrollHeight,
      );
      prependRef.current = null;
    }

    const maxSeq = latestSeqOf(thread, room);
    if (maxSeq > seenSeqRef.current) {
      const fresh = countMessagesAfter(thread, room, seenSeqRef.current);
      seenSeqRef.current = maxSeq;
      if (stickRef.current) {
        scroller.scrollTop = scroller.scrollHeight;
        setPendingNew(0);
      } else if (fresh > 0) {
        setPendingNew((count) => count + fresh);
      }
    } else if (maxSeq < seenSeqRef.current) {
      // 理论上只在换房间边界出现；跟着新线程回基线，别把旧房间的号算成新消息。
      seenSeqRef.current = maxSeq;
    }

    if (stickRef.current) scroller.scrollTop = scroller.scrollHeight;
  }, [room, thread, scroller]);

  // 补拉结束后松开本地的重复请求闸门。
  useLayoutEffect(() => {
    if (!loadingOlder) askingRef.current = false;
  }, [loadingOlder]);

  // 窗口大小变了会重排文本、改变内容高度：贴底的人不该被留在半路上。
  useEffect(() => {
    if (!scroller) return;
    const pin = () => {
      if (stickRef.current) scroller.scrollTop = scroller.scrollHeight;
    };
    window.addEventListener("resize", pin);
    return () => window.removeEventListener("resize", pin);
  }, [scroller]);

  const onScroll = useCallback(() => {
    const el = scrollerRef.current;
    const activeRoom = roomRef.current;
    if (!el || !activeRoom) return;
    const nearBottom = isNearBottom(el.scrollHeight, el.scrollTop, el.clientHeight);
    stickRef.current = nearBottom;
    if (nearBottom) setPendingNew(0);

    if (
      isNearTop(el.scrollTop) &&
      hasOlderRef.current &&
      !loadingOlderRef.current &&
      !askingRef.current
    ) {
      const first = threadRef.current.find(
        (message) => message.room === activeRoom,
      );
      if (!first) return;
      askingRef.current = true;
      prependRef.current = {
        room: activeRoom,
        firstSeq: first.seq,
        height: el.scrollHeight,
        top: el.scrollTop,
      };
      if (onLoadOlderRef.current() === false) {
        askingRef.current = false;
        prependRef.current = null;
      }
    }
  }, []);

  const jumpToLatest = useCallback(() => {
    stickRef.current = true;
    setPendingNew(0);
    const el = scrollerRef.current;
    if (el) el.scrollTop = el.scrollHeight;
  }, []);

  return { scrollRef, onScroll, pendingNew, jumpToLatest };
}
