import { useCallback, useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { inTauri } from "./env";
import type { CallMeLocalStatus } from "./callme";

/**
 * 本机 Call Me 服务在不在跑 / 之前有没有配过。
 *
 * 收件箱面板的空态要据此决定给「启用」按钮还是送人去设置页；设置页里启动或
 * 停止本机服务不会广播事件，所以和 `useCallMe` 同一个节奏：挂载拉一次，窗口
 * 显形 / 聚焦时再对账一次（面板窗口平时只是隐藏、不销毁）。
 *
 * `start` 直接走 `callme_local_start`，成功后的状态由这里更新；把地址 token
 * 写回设置是调用方的事（面板那里要和写设置 / 立刻拉一拍的顺序一起处理）。
 */
export function useCallMeLocal(): {
  status: CallMeLocalStatus | null;
  refresh: () => void;
  start: (port: number) => Promise<CallMeLocalStatus>;
} {
  const [status, setStatus] = useState<CallMeLocalStatus | null>(null);

  const refresh = useCallback(() => {
    if (!inTauri) return;
    invoke<CallMeLocalStatus>("callme_local_status")
      .then(setStatus)
      .catch((err) => console.error("callme_local_status 失败", err));
  }, []);

  const start = useCallback((port: number) => {
    return invoke<CallMeLocalStatus>("callme_local_start", { port }).then(
      (next) => {
        setStatus(next);
        return next;
      },
    );
  }, []);

  useEffect(() => {
    if (!inTauri) return;
    refresh();
    const onMaybeShown = () => {
      if (document.visibilityState === "visible") refresh();
    };
    document.addEventListener("visibilitychange", onMaybeShown);
    window.addEventListener("focus", onMaybeShown);
    return () => {
      document.removeEventListener("visibilitychange", onMaybeShown);
      window.removeEventListener("focus", onMaybeShown);
    };
  }, [refresh]);

  return { status, refresh, start };
}
