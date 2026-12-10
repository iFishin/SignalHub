import { useCallback, useEffect, useMemo, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { inTauri } from "./env";
import { EMPTY_FINISHED, type FinishedState } from "./finished";
import type { Snapshot } from "./types";

/**
 * 完成回执的拉取与已读推进。
 *
 * **没有专属事件**：回执是从事件流水派生的，而事件流水只落盘、不广播（它是内部
 * 审计，没有订阅方）。所以拉取时机挑了三个必然覆盖变化的点：
 *
 * 1. 挂载 / 窗口显形 —— 对账，和 `useSignal` 同一个理由（隐藏期间 webview 降频）。
 * 2. `snapshot` 变化 —— 进入 `done` 一定先改快照，这一跳就能把新回执拉回来。
 *    代价是每次状态变化多一次轻量 IPC（读两个小文件），可以接受。
 * 3. `ack()` 之后前端自己再拉一次 —— 水位推进是异步的，不能靠下一次快照。
 *
 * 灯窗和收件箱窗各自持有一份。它们只在「显形」和「快照变化」时同步，不实时订阅
 * —— 回执本来就不是实时信息（它就是给「回来之后」看的），秒级延迟无所谓。
 *
 * `enabled` 为假时**一次 IPC 都不发**：`App` 里五个窗口共用同一份调用，而读这份
 * 回执的只有灯窗（挂一颗静态小点）和收件箱（画成一段）。设置窗 / 演示窗 / 展示窗
 * 跟着跑的话，每次状态变化都要各自读两个文件，读完谁也不用。
 */
export function useFinished(
  snapshot: Snapshot,
  enabled = true,
): {
  state: FinishedState | null;
  refresh: () => void;
  ack: () => void;
} {
  const [state, setState] = useState<FinishedState | null>(null);

  const refresh = useCallback(() => {
    if (!inTauri || !enabled) return;
    invoke<FinishedState>("get_finished")
      .then(setState)
      .catch((err) => console.error("get_finished 失败", err));
  }, [enabled]);

  const ack = useCallback(() => {
    if (!inTauri) return;
    invoke<number>("ack_finished")
      .then(() => refresh())
      .catch((err) => console.error("ack_finished 失败", err));
  }, [refresh]);

  useEffect(() => {
    if (!inTauri || !enabled) return;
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
  }, [refresh, enabled]);

  // 快照一变就补拉。`since_ms` / 组数 / 各会话状态都算进去：只要有一次进入
  // done，这几个里至少有一个会变。用签名而不是整个对象，避免无关字段（比如
  // 每 250ms 变的 age）把 IPC 打成高频轮询。
  //
  // **必须 useMemo**：签名是整棵 groups/sessions 的 `JSON.stringify`，而灯窗在
  // 折叠态带「已持续」时每秒都会因为 tick 重渲染一次 —— 写在 render 体里就是
  // 每秒重新序列化一遍全部会话，然后得出和上一秒一模一样的字符串。快照对象本身
  // 在两次推送之间是同一个引用（`useSignal` 只在收到事件时 setState），所以以它
  // 为依赖就够了。
  const signature = useMemo(
    () =>
      JSON.stringify([
        snapshot.aggregate,
        snapshot.groups.map((group) => [
          group.name,
          group.aggregate,
          group.sessions.map((session) => [session.id, session.state]),
        ]),
      ]),
    [snapshot],
  );
  useEffect(() => {
    if (!inTauri || !enabled) return;
    refresh();
  }, [signature, refresh, enabled]);

  return { state: state ?? (inTauri ? null : EMPTY_FINISHED), refresh, ack };
}
