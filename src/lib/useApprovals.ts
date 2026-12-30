import { useCallback, useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { inTauri } from "./env";

/**
 * 一条等着你点的审批（从灯上审批，见 `approvals.rs`）。
 *
 * `detail` 是「这次调用到底要干什么」（命令全文 / 文件路径 / 输入 JSON），
 * **只进这个本地界面**：状态上报用的是 `target` 那个短词，通知和出站钩子都不带它。
 * 命令里可能有 `API_KEY=…`，而那是「只发状态」那条红线的范围。
 */
export interface Approval {
  id: string;
  session: string;
  tool: string;
  /** 牌上那行短词（`执行 npm`），和灯上的「正在做什么」是同一句话。 */
  target: string;
  detail: string;
  /** `detail` 被截断过。 */
  truncated: boolean;
  /**
   * 危险分类的键（`delete` / `force-push` / `sql` …），没认出来是 `null`。
   * **只影响强调**（红横幅 + 按住确认），不影响 `allowable` —— 两者是两件事。
   */
  danger?: string | null;
  /**
   * 能不能在灯上放行。**看不全就不给放行**（长命令只能拒绝、或者回终端自己看）——
   * 这条规则在 Rust 的登记表里挡着，这里只是照它画不画那个按钮。
   */
  allowable: boolean;
  age_ms: number;
}

/** 拒绝理由的预设键（`docs/plan-approval.md` A2）。 */
export type DenyReason = "unsafe" | "safer" | "explain" | "custom";

/** 事件名必须和 Rust 的 `APPROVALS_EVENT` 一致。 */
const APPROVALS_EVENT = "signalhub://approvals";

/**
 * 待审批列表 + 一个「替用户点一下」的动作。
 *
 * 为什么**不能**把这个列表塞进状态快照里（那样就不用这套订阅了）：快照是
 * `/v1/state` 的返回，也就是只读 Web 面板在手机上看到的东西 —— 而 `detail` 是
 * 命令全文。它只该出现在本机这个窗口里。
 *
 * 变化由 Rust 主动推（`Registry::on_change`），不轮询：这是**有时限**的东西
 * （最多 45 秒），一秒的延迟就意味着少一秒的思考时间。
 *
 * `enabled` 为假时**不订阅、也不拉取**：`App` 里五个窗口共用同一份调用，
 * 而真正画审批的只有主灯和收件箱。设置窗 / 演示窗 / 展示窗跟着订阅是纯浪费 ——
 * 每次登记、决定、过期都会给它们各发一次事件，再各拉一次 IPC，结果只用不上。
 */
export function useApprovals(enabled = true): {
  approvals: Approval[];
  decide: (
    id: string,
    decision: "allow" | "deny",
    reason?: DenyReason,
    custom?: string,
  ) => void;
} {
  const [approvals, setApprovals] = useState<Approval[]>([]);

  const refresh = useCallback(() => {
    if (!inTauri) return;
    invoke<Approval[]>("get_approvals")
      .then(setApprovals)
      .catch((err) => console.error("get_approvals 失败", err));
  }, []);

  useEffect(() => {
    if (!inTauri || !enabled) return;
    // 挂载时取一次：窗口比登记表活得久的情况是存在的（灯窗重建、切换多灯布局），
    // 只靠事件的话那一刻会漏掉已经挂着的那一条。
    refresh();
    const unlisten = listen(APPROVALS_EVENT, refresh);
    // 重新显形时补拉一次：睡眠 / 锁屏期间 webview 会被降频，过期事件的广播可能
    // 丢掉 —— 不补拉的话醒来后灯上还挂着早就过期、点了也没反应的气泡。
    // 和 `useSignal` 听同一对事件（`focus` + `visibilitychange`）。
    const onMaybeShown = () => {
      if (document.visibilityState === "visible") refresh();
    };
    document.addEventListener("visibilitychange", onMaybeShown);
    window.addEventListener("focus", onMaybeShown);
    return () => {
      document.removeEventListener("visibilitychange", onMaybeShown);
      window.removeEventListener("focus", onMaybeShown);
      unlisten.then((off) => off());
    };
  }, [refresh, enabled]);

  const decide = useCallback(
    (id: string, decision: "allow" | "deny", reason?: DenyReason, custom?: string) => {
      invoke("decide_approval", {
        id,
        decision,
        // Rust 那边是 `Option<String>`：给 `null` 比给 `undefined` 稳
        reason: reason ?? null,
        custom: custom ?? null,
      }).catch((err) => {
        // 失败多半是「没有这一条了」（刚超时 / 被同会话的新请求顶掉）。
        // **失败要重新拉一次列表**：不拉的话那条气泡会一直画在灯上、点多少次都
        // 没反应，只能重启应用 —— 用户报的就是这个。Rust 那边过期会广播一次
        // 变化，这里是兜一道：万一那次广播错过了（休眠、事件恰好在窗口隐藏时发），
        // 这一下也能把陈旧的条目清掉。
        // 「看不全不能放行」那种拒绝不需要刷新（条目还在、状态本来就没变），
        // 重拉一次得到的也是同一份列表，没有副作用。
        console.error("decide_approval 失败", err);
        refresh();
      });
    },
    [refresh],
  );

  return { approvals, decide };
}
