import React from "react";
import ReactDOM from "react-dom/client";
import App from "./App";
import { ErrorBoundary } from "./components/ErrorBoundary";
import { windowKind } from "./lib/env";

// 两个窗口共用一个 bundle，靠 <html> 上的属性给各自的全局样式定锚，
// 这样 CSS 的覆盖关系不依赖打包顺序。
document.documentElement.dataset.window = windowKind();

// 顺序有意为之：主题与配色 tokens 先于用到它们的样式表
import "./styles/theme.css";
import "./styles/state.css";
import "./styles/lamp.css";
import "./styles/settings.css";
import "./styles/inbox.css";
import "./styles/demo.css";
import "./styles/stage.css";

// 兜底包在 App 外层：灯窗是透明无边框的，React 一旦卸载整棵树，用户看到的就是
// 「灯没了」而不是一条报错。见 `components/ErrorBoundary.tsx`。
ReactDOM.createRoot(document.getElementById("root") as HTMLElement).render(
  <React.StrictMode>
    <ErrorBoundary>
      <App />
    </ErrorBoundary>
  </React.StrictMode>,
);
