import { useCallback, useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { inTauri } from "./env";
import type { RoomsState } from "./chat";

/** 与 Rust 侧 `rooms::ROOMS_EVENT` 必须一致。 */
const ROOMS_EVENT = "signalhub://rooms";

/**
 * 聊天室的拉取状态。和 `useCallMe` 同一套「先订阅再拉取」：
 * 轮询线程是唯一写入方，这里只读；窗口显形 / 聚焦时对账一次。
 */
export function useRooms(enabled = true): {
  state: RoomsState | null;
  refresh: () => void;
} {
  const [state, setState] = useState<RoomsState | null>(null);

  const refresh = useCallback(() => {
    if (!inTauri || !enabled) return;
    invoke<RoomsState>("get_rooms")
      .then(setState)
      .catch((err) => console.error("get_rooms 失败", err));
  }, [enabled]);

  useEffect(() => {
    if (!inTauri || !enabled) return;

    const pending = listen<RoomsState>(ROOMS_EVENT, (event) =>
      setState(event.payload),
    );
    refresh();

    const onMaybeShown = () => {
      if (document.visibilityState === "visible") refresh();
    };
    document.addEventListener("visibilitychange", onMaybeShown);
    window.addEventListener("focus", onMaybeShown);

    return () => {
      document.removeEventListener("visibilitychange", onMaybeShown);
      window.removeEventListener("focus", onMaybeShown);
      pending.then((unlisten) => unlisten());
    };
  }, [refresh]);

  return { state, refresh };
}
