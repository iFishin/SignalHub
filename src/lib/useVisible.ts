import { useEffect, useState } from "react";

/**
 * 这个窗口现在是不是真的能被看到。
 *
 * 存在的理由很具体：收件箱窗是**启动时就以 `visible: false` 加载好、之后靠
 * show/hide 开关**的（设置窗也一样，只是它还多一层「按需创建」—— 窗口不在的
 * 时候这个 hook 根本不会跑）。藏起来的 webview 仍然是一个活着的页面，里面的
 * `setInterval` 会继续跑 —— 而收件箱那个每秒一次的表，唯一的用处是让「等了
 * 3 分钟」这种数字往前跳。没人看着的时候它一跳一跳纯属白烧电。
 *
 * 判定用 `document.visibilityState`：WebKit 与 WebView2 都会在窗口隐藏时置为
 * `hidden`。额外听 `focus` 是因为 Tauri 的 `show()` 之后系统的可见性通知未必
 * 立刻到达，而焦点事件一定会来 —— 两个一起听，才不会出现「窗口已经摆在眼前、
 * 时间却停着不动」。
 */
export function useVisible(): boolean {
  const [visible, setVisible] = useState(() => document.visibilityState === "visible");

  useEffect(() => {
    const sync = () => setVisible(document.visibilityState === "visible");
    // 焦点事件只往「可见」推：`show()` + `set_focus()` 是 Rust 侧固定的两步，
    // 而隐藏路径一定会补一个 visibilitychange，不需要在这里再猜一次。
    const onShown = () => setVisible(true);
    document.addEventListener("visibilitychange", sync);
    window.addEventListener("focus", onShown);
    sync();
    return () => {
      document.removeEventListener("visibilitychange", sync);
      window.removeEventListener("focus", onShown);
    };
  }, []);

  return visible;
}
