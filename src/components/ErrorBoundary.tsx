import React from "react";
import { detectLang, MESSAGES } from "../lib/i18n";
import { windowKind } from "../lib/env";

/**
 * 渲染兜底：**一处异常不再等于整个窗口变空白**。
 *
 * 为什么必须有它：灯窗是 `transparent: true` 的无边框窗口，React 19 在渲染抛异常时
 * 会卸载整棵树 —— 表现不是「报错」，而是**灯直接消失**。用户看不到任何线索，只会
 * 以为应用挂了。设置窗 / 收件箱同理，白成一片。
 *
 * 兜底页刻意**不用任何可能再抛一次的东西**：
 * - 语言走 `detectLang()`（纯函数，读 `navigator.language`），不走 `useLang()` ——
 *   后者要 `useSettings()`，那会碰 IPC 和外部 store，正是可能出问题的地方。
 * - 样式全内联，不吃 CSS 是否加载成功。
 *
 * 于是最坏情况也只是「一颗灰点 + 点一下重载」，而不是一块看不见的透明窗口。
 */
interface Props {
  children: React.ReactNode;
}

interface State {
  failed: boolean;
}

export class ErrorBoundary extends React.Component<Props, State> {
  state: State = { failed: false };

  static getDerivedStateFromError(): State {
    return { failed: true };
  }

  componentDidCatch(error: unknown, info: React.ErrorInfo): void {
    // 没有 stderr 可看的发行版也得留一条痕迹：这条会进 WebView 的控制台。
    console.error("[signalhub] 界面渲染失败", error, info.componentStack);
  }

  render(): React.ReactNode {
    return this.state.failed ? <CrashScreen /> : this.props.children;
  }
}

function CrashScreen() {
  const m = MESSAGES[detectLang()];
  const reload = () => window.location.reload();

  // 灯窗：只画一颗灰点。这里**不挂 `data-tauri-drag-region`** —— 崩了的灯拖不动
  // 是小事，点一下能回来才是要紧的；恢复之后照常可以拖。
  if (windowKind() === "light") {
    return (
      <div
        onClick={reload}
        title={`${m.crashTitle} · ${m.crashReload}`}
        style={{
          position: "fixed",
          inset: 0,
          display: "grid",
          placeItems: "center",
          cursor: "pointer",
        }}
      >
        <span
          style={{
            display: "block",
            width: 10,
            height: 10,
            borderRadius: "50%",
            background: "#7c828c",
            boxShadow: "0 0 0 2px rgba(0,0,0,0.18)",
          }}
        />
      </div>
    );
  }

  return (
    <div
      style={{
        position: "fixed",
        inset: 0,
        display: "flex",
        flexDirection: "column",
        alignItems: "center",
        justifyContent: "center",
        gap: 12,
        padding: 24,
        background: "#1c1d21",
        color: "#e6e8ec",
        fontFamily: "system-ui, -apple-system, sans-serif",
        fontSize: 13,
        textAlign: "center",
      }}
    >
      <strong style={{ fontSize: 15 }}>{m.crashTitle}</strong>
      <p style={{ margin: 0, opacity: 0.72, maxWidth: 420, lineHeight: 1.55 }}>
        {m.crashHint}
      </p>
      <button
        type="button"
        onClick={reload}
        style={{
          marginTop: 4,
          padding: "6px 14px",
          borderRadius: 6,
          border: "1px solid rgba(255,255,255,0.22)",
          background: "transparent",
          color: "inherit",
          font: "inherit",
          cursor: "pointer",
        }}
      >
        {m.crashReload}
      </button>
    </div>
  );
}
