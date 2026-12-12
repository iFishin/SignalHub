//! 窗口几何：夹紧、贴边、吸附、就近挑屏。
//!
//! 这些判断和 IPC 命令无关，之所以单独成模块，是因为主灯（`lib.rs`）与组灯
//! （`lamps.rs`）必须共用同一套坐标准则：工作区而不是整屏、贴边余量、就近挑屏。
//! 任何一处各写一份，表现都是「主灯拉回来了、组灯还丢在屏外」。
//!
//! 纯函数（只吃数值、不碰 Tauri）都带单测；边界情况在真机上很难摆出来。

use crate::config::{self, Settings};
use crate::state::GroupView;
use tauri::Manager;

/// 这些组在展开态各占多高。有东西可读的牌多占一行，正好是个提示。
///
/// 注意「有没有消息」还要看**用户有没有把消息那段关掉** —— 关掉之后牌永远是
/// 单行，窗口高度也得跟着少一行。两边算不一致就会裁掉最后一块牌。
pub(super) fn sign_heights(settings: &Settings, groups: &[&GroupView]) -> Vec<u16> {
    let heights: Vec<u16> = groups
        .iter()
        .map(|group| {
            config::sign_height(
                settings.size,
                settings.show.message && group.message.is_some(),
                settings.sign_h_mult,
            )
        })
        .collect();

    // 一块牌都没有时也要留一块（表示 offline，或者用户把所有组都藏了），
    // 否则窗口会塌成一条缝 —— 那样既看不见状态，也没法拖它
    if heights.is_empty() {
        vec![config::sign_height(settings.size, false, settings.sign_h_mult)]
    } else {
        heights
    }
}

/// 尺寸变化时让窗口**中心不动**：左上角让出两个方向差值的一半。
///
/// 只在圆环菜单打开 / 关闭时用。为什么要居中而不是像 `grow_away_from_edges`
/// 那样贴边往里长：菜单的圆心是窗口中心，中心一动圆环就跟着跳。居中扩展让
/// 灯看起来是「原地展开」的，关掉时又原路缩回去。
///
/// `previous` 是变化前的逻辑尺寸（`None` = 还没设过，不挪）。最后一步仍然夹回
/// 工作区：灯贴着屏幕右下角时，居中扩展会有一部分长到屏外，而圆环被切掉的那半边
/// 就等于点不到的按钮。
pub(super) fn center_grow(
    window: &tauri::WebviewWindow,
    previous: Option<(u16, u16)>,
    size: (u16, u16),
    scale: f64,
) {
    let Some(previous) = previous else {
        return;
    };
    let Ok(position) = window.outer_position() else {
        return;
    };
    let to_physical = |(w, h): (u16, u16)| {
        (
            (w as f64 * scale).round() as i32,
            (h as f64 * scale).round() as i32,
        )
    };
    let old = to_physical(previous);
    let new = to_physical(size);
    let target = centered_offset((position.x, position.y), old, new);

    let (x, y) = match screen_bounds(window) {
        Some(bounds) => clamp_to_area(target, new, bounds),
        None => target,
    };
    if (x, y) != (position.x, position.y) {
        crate::move_lamp(window, (x, y));
    }
}

/// 让窗口中心不动的那个左上角：新位置 = 旧位置 −（新尺寸 − 旧尺寸）/ 2。
///
/// 差值可能不是偶数（缩放比不是整数时），整除截断会让中心差半个物理像素 ——
/// 肉眼不可见，且每次都朝同一个方向，不会累积漂移。
///
/// 抽成纯函数是为了能单测：菜单一开一关是一次往返，这里算错一点点，
/// 灯就会在屏幕上来回蹭 —— 而那种「用久了灯自己跑偏」的 bug 最难查。
fn centered_offset(position: (i32, i32), previous: (i32, i32), size: (i32, i32)) -> (i32, i32) {
    (
        position.0 - (size.0 - previous.0) / 2,
        position.1 - (size.1 - previous.1) / 2,
    )
}

/// 这盏灯「属于」哪块屏：**按窗口左上角挑**，不是按 `current_monitor()`。
///
/// **为什么不能用 `current_monitor()`**（0.6.16 修的那条「多屏衔接处灯自己跳」）：
/// 它问的是「窗口盖得最多的那块屏」（macOS 上是 `NSWindow.screen`）。而灯的窗口
/// 尺寸会随内容变 —— 来一条待审批就加宽到 360、悬停展开时更宽。一盏贴在两块屏
/// **接缝**上的灯，加宽之后「盖得最多」的那块换成了邻居屏，于是 `clamp_to_area`
/// 拿邻居屏的边界去夹，整盏灯跳到另一块屏上；审批答完、窗口缩回去，又跳回来。
/// 用户看到的就是「审批弹出来的时候灯跑到另一块屏去了」。
///
/// 左上角不随尺寸变化：`set_size` 不动位置，`grow_away_from_edges` 只会把它往
/// 屏内挪（挪完仍在同一块）。所以用它挑屏，窗口怎么长都不换归属；真的把灯拖到
/// 另一块屏时，左上角跟着过去，归属自然切换。
///
/// 拿不到显示器列表（无头环境、多屏拔插的瞬间）才退回 `current_monitor()` ——
/// 那条路至少还能给出一个边界，比不夹好。
fn anchor_screen(window: &tauri::WebviewWindow) -> Option<(Bounds, f64)> {
    if let Ok(position) = window.outer_position()
        && let Some((bounds, scale)) =
            nearest_screen(window.app_handle(), (position.x, position.y))
    {
        // 左上角落在所有屏之外：坐标留在一块**已经不在了**的屏上（拔掉外接屏、
        // 改分辨率、换布局）。这条平时不走，但「我的灯怎么跑到这边来了」得有个
        // 地方查 —— 就近归到最近的屏之后，至少它还看得见、拖得动。
        let ((left, top), (right, bottom)) = bounds;
        if position.x < left || position.x > right || position.y < top || position.y > bottom {
            config::append_hook_log(&format!(
                "{} [lamp] ({}, {}) 不在任何屏内，就近归到 {bounds:?}\n",
                config::utc_hms(),
                position.x,
                position.y,
            ));
        }
        return Some((bounds, scale));
    }
    let monitor = window.current_monitor().ok().flatten()?;
    Some((work_bounds(&monitor), monitor.scale_factor()))
}

/// 这个窗口现在属于哪块屏的工作区。
///
/// 从 `keep_on_screen` 里提出来：圆环菜单的居中扩展也要夹回同一块屏，
/// 两处判据必须一致（否则会出现「主灯夹在 A 屏、菜单夹在 B 屏」）。
pub(super) fn screen_bounds(window: &tauri::WebviewWindow) -> Option<Bounds> {
    anchor_screen(window).map(|(bounds, _)| bounds)
}

/// 尺寸变化时让**牌在屏幕上不动**（审批气泡那条路，见 `lib.rs` 的 `apply_window_size`）。
///
/// 返回 `(新的窗口左上角, 内容要在窗口内右移多少物理像素)`。
///
/// **为什么不能照搬 `keep_on_screen`**：它保证的是「贴边时那条边不动」（给牌用的，
/// 牌和窗口同宽，所以边不动就等于牌不动）。而气泡是给**折叠态的灯**加宽的 ——
/// 那时窗口比牌宽得多（`folded_size` 按文字容量上限留，牌按实际文字收），牌在窗口里
/// 是**居中**的。窗口一变宽，居中就把牌推走半个差值：那正是用户报的
/// 「审批弹出来灯会移动」（89px）。
///
/// 所以这里换个不变量：**内容在屏幕上的中心 `C`**。
///
/// ```text
/// C = 窗口左边 + 窗口宽/2 + 内容当前的偏移 c     ← 取变化前的那一份
/// 新左边 = C − 新窗口宽/2                         ← 偏移归零的位置
/// 新偏移 = C − 新左边 − 新窗口宽/2                ← 窗口被屏幕挤开多少，就补多少
/// ```
///
/// `c` 就是上一轮算出来的那个偏移，由调用方从 `SharedGeometry` 里取（初值 0）。
/// **窗口能居中就居中**（`c` 归零），只有在工作区装不下时才把它挤到一边，那时把
/// 挤掉的量还给内容 —— 牌子在任何情况下都不动，动的只有那块透明的窗口。
///
/// 纵向补偿不了（内容若往下补就会盖住挂在底部的气泡），只能夹紧 —— 但**夹紧不是
/// 幂等的**：贴到屏幕下边缘时窗口被顶上去一截，收拢那一帧若拿「当前（已经被顶上去
/// 的）位置」当基准，上去的那截就永久留下了，一条审批答完灯就往上爬一截。
///
/// 所以纵向也换成锚点：`anchor_top` 是**气泡撑开之前**窗口的顶边，调用方跨帧记着它
/// （`SharedGeometry::bubble_top`）。撑开、加高、收拢全都从这一个数重算，于是
/// 每一帧都是幂等的，收拢时精确回到原处；真装不下时它也只是被夹紧，不累积。
pub(super) fn place_for_bubble(
    position: (i32, i32),
    previous: (i32, i32),
    size: (i32, i32),
    shift: i32,
    anchor_top: Option<i32>,
    bounds: Bounds,
) -> ((i32, i32), i32) {
    let ((left, top), (right, bottom)) = bounds;
    // 内容此刻在屏幕上的中心。**用变化前的窗口宽和变化前的偏移**：这两样一起
    // 决定了牌现在在哪儿。
    let center = position.0 + previous.0 / 2 + shift;
    let preferred = center - size.0 / 2;
    // 窗口比工作区还宽时 `right - size.0` 会小于 `left`，`clamp` 遇 min > max 会
    // panic —— 和 `clamp_to_area` 同款兜底：至少让左上角可见。
    let x = preferred.clamp(left, (right - size.0).max(left));
    // 没有锚点（这条路上第一次撑开）才退回当前位置：调用方那一帧就是要把它记下来。
    let base = anchor_top.unwrap_or(position.1);
    let y = base.clamp(top, (bottom - size.1).max(top));
    ((x, y), center - x - size.0 / 2)
}

/// 尺寸变了之后，把窗口推回屏幕内。
///
/// **为什么需要**：位置是记住的（`tauri-plugin-window-state`），而尺寸由内容决定
/// （`apply_window_size`）。组一多、或者从旧版本升上来（默认从一颗灯变成一叠牌），
/// 窗口就会长大 —— 一个原本贴着屏幕右下角的点会长到屏幕外面去。用户看到的是一块
/// 被裁掉一半的牌子，而且多半想不到是尺寸变了。
///
/// **只在尺寸真的变了之后调**，所以不会和用户拖动打架：用户把窗口拖到哪就是哪，
/// 只要它没越界，这里一个像素都不动。
///
/// `width`/`height` 是**刚设下去的逻辑尺寸**，不是读回来的 —— `set_size` 是往事件
/// 循环投一条消息，紧接着读 `outer_size()` 拿到的还是旧值，用它算会把窗口夹到错的
/// 位置。所以这里自己换算成物理像素。
///
/// `scale` 由调用方传入（缓存的那份），这里不再问窗口 —— 见 `SharedGeometry`。
///
/// 用工作区（`work_area`）而不是整块屏幕：任务栏 / Dock 占掉的那一条不算可用空间，
/// 按整屏算的话，贴着底边的窗口会有一截压在任务栏底下。
///
/// `previous` 是**变化前**的逻辑尺寸。贴着右 / 下边缘的窗口按它把位置让出来，好让
/// 窗口**往屏幕里长**（而不是从左上角长出去、再被这里夹回来）—— 见
/// `grow_away_from_edges`。
pub(super) fn keep_on_screen(
    window: &tauri::WebviewWindow,
    width: u16,
    height: u16,
    previous: Option<(u16, u16)>,
    scale: f64,
) {
    let Ok(position) = window.outer_position() else {
        // 拿不到位置就什么都不做 —— 这只是个兜底，失败不该有任何副作用
        return;
    };
    // 归属哪块屏按**左上角**挑（见 `anchor_screen`）：尺寸一变窗口可能跨过接缝，
    // 而 `current_monitor()` 会跟着「盖得最多的那块」换屏 —— 那正是「审批弹出来
    // 的时候灯跑到另一块屏上」的原因。
    //
    // **这一条的退路必须有**：拔掉外接屏之后，窗口的坐标还留在那块不存在的屏上，
    // 而 `current_monitor()` 对「一块屏都没盖住」的窗口给 `None` —— 原来这里是直接
    // `return`，于是这条兜底在**最需要它的时候**（正是屏没了的时候）恰好失效，
    // 灯永远留在屏幕外，用户再也点不到它。
    let bounds = match screen_bounds(window) {
        Some(bounds) => bounds,
        None => return,
    };

    let to_physical = |size: (u16, u16)| {
        (
            (size.0 as f64 * scale).round() as i32,
            (size.1 as f64 * scale).round() as i32,
        )
    };
    let size = to_physical((width, height));

    // 先按「贴边就往里长」挪，再夹回区内兜底（窗口比工作区还大时只有夹这一步管用）
    let anchored = match previous {
        Some(previous) => grow_away_from_edges(
            (position.x, position.y),
            to_physical(previous),
            size,
            bounds,
            EDGE_ANCHOR_PX,
        ),
        None => (position.x, position.y),
    };
    let (x, y) = clamp_to_area(anchored, size, bounds);
    if (x, y) != (position.x, position.y) {
        crate::move_lamp(window, (x, y));
    }
}

/// 尺寸变了之后，把左上角挪一下，让窗口**往屏幕里长**：本来贴着右 / 下边缘的窗口，
/// 保持那条边不动（内容就不会长到屏幕外），**缩回去时再挪回来**。
///
/// `previous` / `size` 是变化前 / 后的物理尺寸。只挪贴边的那一维；不在边缘的窗口
/// 一个像素都不动（照旧从左上角长）。
///
/// **为什么不能只靠 `clamp_to_area` 兜底**：夹只会把越界的窗口推回区内，而**缩回去
/// 时它不会推回来** —— 于是「悬停临时展开」这种一伸一缩的操作会一次比一次把灯往屏幕
/// 里挪（第一次悬停就往左跳几百像素，之后再也不回去）。让伸缩对称，就不会有这种漂移。
fn grow_away_from_edges(
    position: (i32, i32),
    previous: (i32, i32),
    size: (i32, i32),
    bounds: ((i32, i32), (i32, i32)),
    margin: i32,
) -> (i32, i32) {
    let ((_left, _top), (right, bottom)) = bounds;
    let (mut x, mut y) = position;
    let delta_w = size.0 - previous.0;
    let delta_h = size.1 - previous.1;
    // 贴着右边缘：右边不动 ⇒ 左上角让出宽度变化
    if delta_w != 0 && x + previous.0 >= right - margin {
        x -= delta_w;
    }
    // 贴着下边缘：底边不动
    if delta_h != 0 && y + previous.1 >= bottom - margin {
        y -= delta_h;
    }
    (x, y)
}

/// 把一个窗口位置夹进工作区。返回夹紧后的左上角。
///
/// `bounds` 是 `((左, 上), (右, 下))`。抽成纯函数是为了能单测 —— 边界情况（窗口
/// 比工作区还大、副屏在左侧时的负坐标）是这里最容易写错的地方，而它们在真机上
/// 很难复现。
///
/// **组灯也用它**（`lamps.rs::TauriHost::clamp_to_visible`）：那边记着的位置同样会
/// 落在已经不在了的屏幕上，判据必须和主灯的 `keep_on_screen` 是同一套，否则会出现
/// 「主灯拉回来了、组灯还丢在屏外」。
pub(crate) fn clamp_to_area(
    position: (i32, i32),
    size: (i32, i32),
    bounds: ((i32, i32), (i32, i32)),
) -> (i32, i32) {
    let ((left, top), (right, bottom)) = bounds;
    // 窗口比工作区还大时 `right - width` 会小于 `left`，`clamp` 遇到 min > max 会
    // panic。取 max 保证区间非空，此时结果就是「贴到左上角」—— 那也是唯一合理的
    // 位置（屏幕装不下它，至少让左上角可见）。
    let max_x = (right - size.0).max(left);
    let max_y = (bottom - size.1).max(top);
    (position.0.clamp(left, max_x), position.1.clamp(top, max_y))
}

/// 一块屏的工作区，`((左, 上), (右, 下))`，物理像素 —— 和 `clamp_to_area` /
/// `snap_to_edges` 是同一套坐标准则。
pub(crate) type Bounds = ((i32, i32), (i32, i32));

/// 某块屏的工作区（物理像素）。任务栏 / Dock 占掉的那条不算可用空间。
pub(crate) fn work_bounds(monitor: &tauri::Monitor) -> Bounds {
    let area = monitor.work_area();
    (
        (area.position.x, area.position.y),
        (
            area.position.x + area.size.width as i32,
            area.position.y + area.size.height as i32,
        ),
    )
}

/// 点到矩形（闭区间）的距离平方。点在矩形内为 0。用来「挑离它最近的那块屏」。
fn distance_to_bounds(((left, top), (right, bottom)): Bounds, (x, y): (i32, i32)) -> i64 {
    let dx = i64::from((left - x).max(0).max(x - right));
    let dy = i64::from((top - y).max(0).max(y - bottom));
    dx * dx + dy * dy
}

/// 在若干块屏里挑离 `at` 最近的那块，返回下标（并列时取先出现的）。
fn nearest_index(areas: &[Bounds], at: (i32, i32)) -> Option<usize> {
    (0..areas.len()).min_by_key(|index| distance_to_bounds(areas[*index], at))
}

/// 离 `at` 最近的那块屏的工作区 + 缩放比。
///
/// **为什么不直接用 `current_monitor()`**：那个函数问的是「窗口盖在哪块屏上」，而
/// 窗口的坐标可能落在一块**已经不在了**的屏上（拔掉外接屏 / 改分辨率 / 换布局）——
/// 那一刻它给 `None`，于是「把窗口拉回屏幕内」这条兜底会整条失效，灯就永远留在
/// 屏幕外。这里换成「点到矩形的距离」，任何坐标都挑得出一块最近的屏。
///
/// 主灯（`keep_on_screen`）和组灯（`lamps.rs`）共用它，两边的判据必须一致。
/// 拿不到显示器信息（无头环境、多屏拔插的瞬间）返回 `None`。
pub(crate) fn nearest_screen(app: &tauri::AppHandle, at: (i32, i32)) -> Option<(Bounds, f64)> {
    let monitors = app.available_monitors().ok()?;
    let areas: Vec<Bounds> = monitors.iter().map(work_bounds).collect();
    let index = nearest_index(&areas, at)?;
    Some((areas[index], monitors[index].scale_factor()))
}

/// 吸附判定：窗口边缘离工作区边缘这么近就贴齐（物理像素）。
pub(super) const SNAP_THRESHOLD_PX: i32 = 12;

/// 贴边判定的余量：窗口边和屏幕边差这么多以内就算「贴着那条边」（物理像素）。
const EDGE_ANCHOR_PX: i32 = 24;

/// 停多久算「拖完了」。`WindowEvent::Moved` 在拖动过程中一路都在发，所以不能一收到
/// 就吸 —— 得等它安静下来。见 `wire_snap`。
pub(super) const SNAP_SETTLE_MS: u64 = 220;

/// 把 `position` 吸到最近的**左 / 右**工作区边缘，够近才吸。`size` / `bounds` 与
/// `clamp_to_area` 是同一套（物理像素、工作区）。
///
/// **只动 `x`**：上下不吸 —— 任务栏 / Dock 在上下，吸过去会和 `keep_on_screen` 抢
/// 地方。窗口比工作区还宽时贴左，和 `clamp_to_area` 的兜底一致。
///
/// 抽成纯函数是为了能单测：左右都够近、都不够近、窗口有一半在屏外这些边界，真机上
/// 很难摆出来。
///
/// **必须吸到工作区边缘**（`clamp_to_area` 用的也是工作区）：吸到一个它不认可的
/// 位置，尺寸一变就会被拉回来 —— 那就是要避免的「吸过去又被弹开」。
pub(super) fn snap_to_edges(
    position: (i32, i32),
    size: (i32, i32),
    bounds: ((i32, i32), (i32, i32)),
    threshold: i32,
) -> (i32, i32) {
    let ((left, _top), (right, _bottom)) = bounds;
    let (x, y) = position;
    if (x - left).abs() <= threshold {
        // 左边缘够近（含已经拖出屏外一点的情况，此时把它拉回来贴齐）
        (left, y)
    } else if (right - (x + size.0)).abs() <= threshold {
        // 右边缘够近。(right - width).max(left) 与 clamp_to_area 的兜底同款
        ((right - size.0).max(left), y)
    } else {
        (x, y)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // ---- 把窗口夹回工作区 -----------------------------------------------------

    /// 一块 1920×1080、任务栏占掉底部 40px 的屏幕
    const SCREEN: ((i32, i32), (i32, i32)) = ((0, 0), (1920, 1040));
    /// 一块 200×160 的窗口
    const WINDOW: (i32, i32) = (200, 160);

    #[test]
    fn a_window_that_fits_is_left_alone() {
        for position in [(0, 0), (960, 520), (100, 100)] {
            assert_eq!(clamp_to_area(position, WINDOW, SCREEN), position, "{position:?}");
        }
    }

    /// 贴着右下边缘是允许的 —— 夹的是「不许整块出去」，不是「必须留出边距」
    #[test]
    fn hugging_the_bottom_right_corner_is_fine() {
        assert_eq!(clamp_to_area((1720, 880), WINDOW, SCREEN), (1720, 880));
    }

    /// 尺寸变大之后跑到右/下边外面 —— 这就是这个函数存在的理由
    #[test]
    fn a_window_hanging_off_the_right_or_bottom_is_pulled_back() {
        assert_eq!(clamp_to_area((1900, 500), WINDOW, SCREEN), (1720, 500));
        assert_eq!(clamp_to_area((500, 1200), WINDOW, SCREEN), (500, 880));
        assert_eq!(clamp_to_area((1900, 1200), WINDOW, SCREEN), (1720, 880));
    }

    /// 左/上越界也要管：副屏摆在左侧时坐标是负的，主屏在右侧，窗口可能被推到
    /// 主屏左边之外
    #[test]
    fn a_window_hanging_off_the_left_or_top_is_pulled_back() {
        assert_eq!(clamp_to_area((-500, 100), WINDOW, SCREEN), (0, 100));
        assert_eq!(clamp_to_area((100, -500), WINDOW, SCREEN), (100, 0));
    }

    /// 窗口比工作区还大：`clamp` 在 min > max 时会 panic，所以这条既是行为测试
    /// 也是「别 panic」的测试
    #[test]
    fn a_window_bigger_than_the_screen_goes_to_the_top_left() {
        assert_eq!(clamp_to_area((500, 500), (4000, 3000), SCREEN), (0, 0));
    }

    /// 工作区不一定从 (0,0) 开始（副屏在主屏左边/上边时是负的）
    #[test]
    fn an_area_with_a_negative_origin_is_respected() {
        let area = ((-1920, -200), (0, 880));
        assert_eq!(clamp_to_area((-1900, 700), WINDOW, area), (-1900, 700), "区内不动");
        assert_eq!(clamp_to_area((-2000, 900), WINDOW, area), (-1920, 720), "越界拉回");
    }

    // ---- 圆环菜单的居中扩展 ---------------------------------------------------

    /// 变大时中心不动：左上角让出两个方向差值的一半。
    ///
    /// 例：174×55 的灯长到 196×196，宽差 22 → x 减 11，高差 141 → y 减 70
    /// （整除截断）。中心仍然是原来那个点，所以圆环看起来是「原地展开」的。
    #[test]
    fn growing_keeps_the_center_still() {
        assert_eq!(
            centered_offset((100, 200), (174, 55), (196, 196)),
            (100 - 11, 200 - 70)
        );
    }

    /// **一开一关必须回到原点** —— 这是「灯会不会用久了慢慢跑偏」的判据。
    ///
    /// 菜单是高频操作（每次长按都开一次），只要往返差一个像素，用几百次之后
    /// 灯就从屏幕角落挪走了。所以这条测试盯的是「对称性」，不只是「方向对」。
    #[test]
    fn closing_the_menu_returns_to_the_same_place() {
        let start = (640, 480);
        let small = (174, 55);
        let big = (196, 196);
        let opened = centered_offset(start, small, big);
        let closed = centered_offset(opened, big, small);
        assert_eq!(closed, start, "开→关必须回到原位");
    }

    /// 尺寸没变就一个像素都不动（状态推送会让 `apply_window_size` 反复跑，
    /// 这里多挪一下灯就会自己走）。
    #[test]
    fn an_unchanged_size_does_not_move_the_window() {
        assert_eq!(centered_offset((300, 400), (196, 196), (196, 196)), (300, 400));
    }

    // ---- 气泡把窗口加宽，但牌不许动 -------------------------------------------

    /// 屏幕中间：窗口以**牌为中心**对称长大，内容偏移为 0。
    #[test]
    fn a_bubble_in_the_middle_grows_around_the_sign() {
        let ((x, _), shift) =
            place_for_bubble((800, 400), (100, 60), (320, 192), 0, None, SCREEN);
        // 窗口中心仍然是 850（原来 800 + 50）
        assert_eq!(x + 320 / 2, 850, "窗口中心要留在原处");
        assert_eq!(shift, 0, "能对称长时不该让内容挪");
    }

    /// 贴右边缘：窗口只能往左长，**长出去多少就让内容补回多少**。
    ///
    /// 这就是那个 89px 的 bug 的判据：没有补偿的话，牌会跟着窗口中心一起左移
    /// 半个加宽量。
    #[test]
    fn a_bubble_at_the_right_edge_pushes_the_content_back() {
        let ((x, _), shift) =
            place_for_bubble((1820, 400), (100, 60), (320, 192), 0, None, SCREEN);
        assert_eq!(x + 320, 1920, "右边贴齐工作区");
        assert_eq!(shift, 110, "被挤开的 110px 要还给内容");
        // 牌（原来中心 1870）一步都没动
        assert_eq!(x + 320 / 2 + shift, 1870);
    }

    /// 贴左边缘同理，只是方向反过来 —— 偏移可以是**负**的（内容往左补）。
    #[test]
    fn a_bubble_at_the_left_edge_shifts_the_content_left() {
        let ((x, _), shift) = place_for_bubble((0, 400), (100, 60), (320, 192), 0, None, SCREEN);
        assert_eq!(x, 0);
        assert_eq!(shift, -110);
        assert_eq!(x + 320 / 2 + shift, 50, "牌仍停在原来的中心 50");
    }

    /// **一伸一缩必须回到原位**：审批答完窗口缩回去，牌不能停在补偿过的位置上。
    ///
    /// 这是「用久了灯自己跑偏」的判据 —— 和圆环菜单那条 `closing_the_menu_returns`
    /// 同一个道理，只是这里的不变量是「内容中心」。
    #[test]
    fn shrinking_back_after_a_bubble_returns_to_the_same_place() {
        let start = (1820, 400);
        let small = (100, 60);
        let big = (320, 192);
        let (grown, shift) = place_for_bubble(start, small, big, 0, None, SCREEN);
        assert_eq!(shift, 110);
        let (back, back_shift) = place_for_bubble(grown, big, small, shift, Some(400), SCREEN);
        assert_eq!(back, start, "缩回去必须回到原来那个位置");
        assert_eq!(back_shift, 0, "回到能对称的状态，偏移要归零");
    }

    /// **屏幕中间那一圈最难**：那里 `shift` 一直是 0（窗口能对称长），于是「收拢」
    /// 那一帧从数值上看和「本来就没有气泡」长得一模一样 —— 0.6.16 的版本就靠这两个
    /// 数判断要不要走补偿路径，判断掉了，窗口只缩不改原点，牌永久左移半个差值
    /// （用户报的「点了允许灯就跑了」）。
    ///
    /// 这条盯的是「这一趟往返在任何起始位置都是恒等」：不带偏移、中段那一大片都要
    /// 一分不差地回去，而不只是贴边的那几个点。
    #[test]
    fn a_bubble_visit_is_a_round_trip_anywhere_on_the_screen() {
        let small = (100, 60);
        let big = (320, 192);
        for x in (0..=1820).step_by(7) {
            for y in [0, 300, 1040 - 60, 1040 - 192] {
                let start = (x, y);
                let (grown, shift) = place_for_bubble(start, small, big, 0, None, SCREEN);
                // 撑开时内容中心必须一点没动
                assert_eq!(
                    grown.0 + big.0 / 2 + shift,
                    start.0 + small.0 / 2,
                    "撑开就动了：{start:?}"
                );
                // 收拢那一帧带着撑开前记下的锚点回来
                let (back, back_shift) = place_for_bubble(grown, big, small, shift, Some(y), SCREEN);
                assert_eq!(back.0, start.0, "横向没回到原位：{start:?}");
                assert_eq!(back.1, start.1, "纵向没回到原位：{start:?}");
                assert_eq!(back_shift, 0, "偏移要归零：{start:?}");
            }
        }
    }

    /// 贴下边缘：窗口为气泡长高会被顶上去，**顶上去的那截只在那期间存在**。
    ///
    /// 只夹紧、不记锚点的版本在这里会「一条审批答完，灯就往上爬一截」（爬 132px，
    /// 答三条就爬到屏幕中间了）。
    #[test]
    fn a_bubble_at_the_bottom_edge_comes_back_down() {
        let start = (800, 1040 - 60);
        let small = (100, 60);
        let big = (320, 192);
        let (grown, shift) = place_for_bubble(start, small, big, 0, Some(start.1), SCREEN);
        assert_eq!(grown.1, 1040 - 192, "气泡得完整可见，窗口顶上去");
        assert_eq!(shift, 0);
        let (back, _) = place_for_bubble(grown, big, small, shift, Some(start.1), SCREEN);
        assert_eq!(back, start, "答完要回到原来那个位置");
    }

    /// 同一帧反复算（状态推送一秒好几次）必须**幂等**：拿上一帧的结果当输入，
    /// 位置和偏移都不许再变。不然「每推送一次就挪一点」，看着就是灯自己在走。
    #[test]
    fn placing_the_bubble_twice_is_the_same_as_placing_it_once() {
        let small = (100, 60);
        let big = (320, 192);
        for start in [(800, 400), (1820, 400), (0, 400), (800, 1040 - 60)] {
            let (first, shift) = place_for_bubble(start, small, big, 0, Some(start.1), SCREEN);
            let (again, again_shift) = place_for_bubble(first, big, big, shift, Some(start.1), SCREEN);
            assert_eq!(again, first, "{start:?}");
            assert_eq!(again_shift, shift, "{start:?}");
        }
    }

    /// 窗口比工作区还宽：`clamp` 在 min > max 时会 panic，这条盯的是「别 panic」，
    /// 结果贴左上角、剩下的差额全给内容（牌至少还能看见）。
    #[test]
    fn a_bubble_wider_than_the_area_does_not_panic() {
        let ((x, y), shift) =
            place_for_bubble((500, 400), (100, 60), (4000, 300), 0, None, SCREEN);
        assert_eq!((x, y), (0, 400));
        assert_eq!(shift, 550 - 2000, "中心 550 减去半个新宽度");
    }

    // ---- 贴边吸附 -------------------------------------------------------------

    /// 离边缘还远就不动 —— 吸附是「够近才吸」，不是「总要贴一个边」。
    #[test]
    fn nothing_snaps_far_from_the_edges() {
        assert_eq!(snap_to_edges((960, 500), WINDOW, SCREEN, 12), (960, 500));
        // 差一像素超过阈值也不吸（阈值是「以内」）
        assert_eq!(snap_to_edges((13, 500), WINDOW, SCREEN, 12), (13, 500));
    }

    /// 够近就贴齐，而且**只动 x** —— 上下不吸（任务栏 / Dock 在那儿）。
    #[test]
    fn near_the_left_or_right_edge_snaps_flat() {
        assert_eq!(snap_to_edges((5, 500), WINDOW, SCREEN, 12), (0, 500));
        assert_eq!(snap_to_edges((12, 500), WINDOW, SCREEN, 12), (0, 500), "正好在阈值上也吸");
        assert_eq!(snap_to_edges((1712, 500), WINDOW, SCREEN, 12), (1720, 500), "右边贴齐");
        assert_eq!(snap_to_edges((100, 7), WINDOW, SCREEN, 12), (100, 7), "上下不吸");
    }

    /// 拖出屏外一点（左 / 右）也拉回来贴齐，而不是留在外面。
    #[test]
    fn a_window_hanging_off_an_edge_is_snapped_back_in() {
        assert_eq!(snap_to_edges((-8, 500), WINDOW, SCREEN, 12), (0, 500));
        assert_eq!(snap_to_edges((1732, 500), WINDOW, SCREEN, 12), (1720, 500));
    }

    /// 窗口比工作区还宽时贴左，和 `clamp_to_area` 的兜底一致（别 panic）。
    #[test]
    fn a_window_wider_than_the_area_snaps_left() {
        assert_eq!(snap_to_edges((5, 500), (4000, 3000), SCREEN, 12), (0, 500));
    }

    /// 吸完的位置必须**同时**是 `clamp_to_area` 的不动点 —— 否则尺寸一变，
    /// `keep_on_screen` 就会把窗口从吸好的边上拉走，变成「吸过去又弹开」。
    #[test]
    fn a_snapped_window_is_not_pulled_back_by_keep_on_screen() {
        for position in [(-8, 300), (5, 300), (1712, 300), (1732, 300), (700, 300)] {
            let snapped = snap_to_edges(position, WINDOW, SCREEN, 12);
            assert_eq!(
                clamp_to_area(snapped, WINDOW, SCREEN),
                snapped,
                "{position:?} 吸到 {snapped:?} 之后又被夹了"
            );
        }
    }

    // ---- 挑屏（灯不能丢在屏幕外）----------------------------------------------

    /// 挑最近的屏靠这个：点在矩形内为 0，在外就是到最近边的平方距离。
    #[test]
    fn distance_to_bounds_is_zero_inside_and_squared_outside() {
        let area = ((0, 0), (1920, 1080));
        assert_eq!(distance_to_bounds(area, (500, 500)), 0, "区内为 0");
        assert_eq!(distance_to_bounds(area, (0, 0)), 0, "边界也算在内");
        assert_eq!(distance_to_bounds(area, (1920, 1080)), 0);
        assert_eq!(distance_to_bounds(area, (-30, 500)), 900, "左边出去 30 → 30²");
        assert_eq!(distance_to_bounds(area, (1950, 500)), 900, "右边出去 30");
        assert_eq!(distance_to_bounds(area, (500, -20)), 400, "上边出去 20");
        assert_eq!(distance_to_bounds(area, (500, 1100)), 400, "下边出去 20");
        assert_eq!(distance_to_bounds(area, (-3, -4)), 25, "角上按勾股");
    }

    /// 一块**已经不在了**的屏上那个坐标，必须挑一块最近的屏 —— 这就是「灯丢在
    /// 屏幕外」那条 bug 的判据本身：`current_monitor()` 对这种情况给 `None`，
    /// 而 `nearest_index` 总给得出一块。
    #[test]
    fn nearest_index_picks_the_closest_screen() {
        // 主屏 (0,0)-(1920,1080)，副屏挂在**左边** (-1920,0)-(0,1080)
        let areas = [((0, 0), (1920, 1080)), ((-1920, 0), (0, 1080))];
        assert_eq!(nearest_index(&areas, (500, 500)), Some(0), "主屏正中");
        assert_eq!(nearest_index(&areas, (-500, 500)), Some(1), "左副屏正中");
        assert_eq!(nearest_index(&areas, (-1900, 540)), Some(1), "左副屏边缘内");
        // 右边那块拔掉之后留下的坐标：离主屏最近，于是被夹回主屏
        assert_eq!(nearest_index(&areas, (9000, 500)), Some(0));
        assert_eq!(nearest_index(&areas, (-2000, 540)), Some(1), "只出界一点，还是副屏");
        assert_eq!(nearest_index(&areas, (-3000, 540)), Some(1), "更左仍然是副屏最近");
        assert_eq!(nearest_index(&[], (0, 0)), None, "一块屏都没有");
    }

    /// **多屏接缝**：一条加宽的灯跨在两块屏之间时，归属看**左上角**，不看面积。
    ///
    /// 这是「审批弹出来的时候灯跳到另一块屏」那条 bug 的判据本身：窗口从 154 宽
    /// 加宽到 360 之后，大半面积伸进了右屏，`current_monitor()` 会答右屏，于是
    /// 用右屏的边界去夹 —— 灯整体跳到接缝右侧。`nearest_index` 只看那一个角，
    /// 尺寸怎么变都留在左屏。
    ///
    /// 「真的把灯拖过去」的反方向也钉住：左上角过了接缝就该换屏，否则灯会被
    /// 一直拽回原来的屏、拖不走。
    #[test]
    fn a_window_straddling_the_seam_belongs_to_the_screen_under_its_top_left() {
        let areas = [((0, 0), (1920, 1080)), ((1920, 0), (3840, 1080))];
        // 贴在左屏右缘展开：左上角还在左屏内（(1860, 500)），右半已经伸进右屏
        assert_eq!(nearest_index(&areas, (1860, 500)), Some(0), "接缝左侧归左屏");
        // 再往右一个像素就过界了 —— 归属立刻切到右屏，灯才拖得走
        assert_eq!(nearest_index(&areas, (1921, 500)), Some(1), "过了接缝归右屏");
        // 左屏在左边时坐标是负的，接缝是 0：不能把负数四舍五入成「左屏」
        let areas = [((-1920, 0), (0, 1080)), ((0, 0), (1920, 1080))];
        assert_eq!(nearest_index(&areas, (-10, 500)), Some(0), "负坐标那一侧");
        assert_eq!(nearest_index(&areas, (10, 500)), Some(1), "越过 0 就该换屏");
    }

    // ---- 贴边生长 -------------------------------------------------------------

    /// 贴右边缘的窗口变大时，左上角往左让，右边不动 —— 内容不会长到屏幕外。
    #[test]
    fn growing_at_the_right_edge_keeps_the_right_edge_still() {
        // 收起态在右边缘，右边 1920 贴着屏幕右边
        let grown = grow_away_from_edges((1860, 500), (60, 60), (400, 60), SCREEN, 24);
        assert_eq!(grown, (1520, 500));
        assert_eq!(grown.0 + 400, 1920, "右边必须还在屏幕边上");
    }

    /// **缩回去必须挪回来**：不然「悬停临时展开」一次就把灯往屏幕里推一次。
    #[test]
    fn shrinking_back_returns_to_where_it_was() {
        let there = (1860, 500);
        let grown = grow_away_from_edges(there, (60, 60), (400, 60), SCREEN, 24);
        let shrunk = grow_away_from_edges(grown, (400, 60), (60, 60), SCREEN, 24);
        assert_eq!(shrunk, there, "一伸一缩必须回到原地");
    }

    /// 不在边缘的窗口一个像素都不动 —— 既有行为不变。
    #[test]
    fn growing_away_from_the_edges_does_not_move() {
        assert_eq!(
            grow_away_from_edges((700, 300), WINDOW, (400, 200), SCREEN, 24),
            (700, 300)
        );
    }

    /// 贴下边缘同理（底边不动）。
    #[test]
    fn growing_at_the_bottom_edge_keeps_the_bottom_still() {
        let grown = grow_away_from_edges((500, 980), (60, 60), (60, 260), SCREEN, 24);
        assert_eq!(grown, (500, 780));
    }
}
