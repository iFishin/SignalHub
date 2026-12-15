/**
 * 「打开设置，并且直接翻到某一页」。
 *
 * `open_settings` 是个不带参数的命令 —— 它只负责「把设置窗亮出来」（窗口本身是
 * `create: false` 按需建的，见 `lib.rs::with_settings_window`），所以「翻到哪一页」
 * 没法走命令参数。同一份 localStorage 是同源的两个窗口唯一共享的通道，于是用它
 * 递一张**一次性纸条**：写的一方在打开之前写，读的一方读到就翻页。
 *
 * **为什么读的时机不能只在挂载时**：设置窗的组件一个窗口生命周期只挂载一次，
 * 而纸条是在用户点「接入」/「看演示」时才写的 —— 第二次打开时组件早挂载过了。
 * 所以设置面板除了初始化读一次，还要在窗口每次重新显形（`focus`）时再读一次 ——
 * 这和 `useVisibleRefresh` 处理「只在 mount 取一次」那类数据用的是同一个判据。
 *
 * 键只在这个文件里出现。早先它写在灯组件里、由设置面板反向 import，两处真值
 * 迟早会漂；现在写的一方、读的一方都只认这里的常量。
 */

/** 纸条的键。值是设置面板的页签 id（`connect` / `demo` / `history` …）。 */
export const OPEN_TAB_KEY = "signalhub.settings.openTab";

/**
 * 同一张纸条上的**子页**（目前只有 Call Me 的 `links` / `server` 用得到）。
 *
 * 单独一个键而不是把 `callme/server` 拼进页签值：设置面板拿 `tabIds` 校验页签 id，
 * 拼进去会被当成不认识的页签整条丢掉；分开之后老调用方只写页签键的用法完全不变。
 */
export const OPEN_SUB_KEY = "signalhub.settings.openSub";

/**
 * 「翻到某一页」的**第二条通道**：Tauri 事件。
 *
 * 纸条只能由前端的另一个窗口写，而有些入口在 **Rust** 那边 —— 灯上右键菜单的
 * 「重命名…」就是（菜单是原生的，见 `menu.rs`）。那边写不了 localStorage，只好
 * 由它 `emit` 一个事件，设置窗在这里收。
 *
 * 两条通道并存而不是二选一：纸条是「同源窗口之间递东西」的做法（灯窗 → 设置窗
 * 都在前端），事件是「Rust → 前端」的做法。用事件去做前者要多绕一层 IPC，
 * 用纸条去做后者根本做不到。
 */
export const OPEN_TAB_EVENT = "signalhub://settings-tab";

/**
 * 写纸条。存储被禁用时安静失败 —— 设置照常打开，只是停在「上次那页」。
 *
 * 没传 `sub` 时顺手清掉旧子页意图：上一次「去检查 Call Me 服务器」留下的
 * `server` 不该让这一次普通跳转的「Call Me」页稀里糊涂停在服务器子页。
 */
export function requestSettingsTab(tab: string, sub?: string) {
  try {
    window.localStorage.setItem(OPEN_TAB_KEY, tab);
    if (sub) window.localStorage.setItem(OPEN_SUB_KEY, sub);
    else window.localStorage.removeItem(OPEN_SUB_KEY);
  } catch {
    /* 隐私模式：翻不了页不影响用 */
  }
}

/**
 * 读纸条。**不删** —— 同一个值会被读两次（组件初始化和第一次 `focus`），
 * 删掉的话第二次就落回「上次那页」，表现成「点了接入却停在状态页」。
 * 删由 `clearSettingsTab` 负责。
 */
export function readSettingsTab(): string | null {
  try {
    return window.localStorage.getItem(OPEN_TAB_KEY);
  } catch {
    return null;
  }
}

/** 读纸条上的子页。和 `readSettingsTab` 一样**不删**，由 `clearSettingsTab` 收尾。 */
export function readSettingsSub(): string | null {
  try {
    return window.localStorage.getItem(OPEN_SUB_KEY);
  } catch {
    return null;
  }
}

export function clearSettingsTab() {
  try {
    window.localStorage.removeItem(OPEN_TAB_KEY);
    window.localStorage.removeItem(OPEN_SUB_KEY);
  } catch {
    /* 删不掉不影响使用，只是下次可能再翻一次 */
  }
}
