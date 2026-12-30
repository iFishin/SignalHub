mod agents;
mod alerts;
mod approval_log;
mod approve_output;
mod approvals;
mod callme;
mod callme_local;
mod collect;
mod devices;
mod diagnose;
mod events;
mod finished;
mod geometry;
mod hookmap;
mod inbox;
mod jump;
mod lang;
mod lamps;
mod manual;
mod menu;
mod mention;
mod notify;
mod open;
mod outbound;
mod panel;
mod proc;
mod receipts;
mod remote;
mod rooms;
mod rules;
mod server;
mod shortcuts;
mod session_titles;
mod shell;
mod stage;
mod state;
mod stats;
mod suggest;
mod sweep;
mod tray;
mod uninstall;
mod update;
mod watches;
mod win_toast;

// CLI (`src/bin/signalhub.rs`) 通过 #[path] 直接包含这几个模块的源码，
// 因此它们是 lib 的公开 API，而不是只给 app 内部用的私有模块。
//
// `pub` 还有个作用：**写入方**（`spool::append`）只有 CLI 用得到，app 这边只读。
// 私有模块的话，那些函数在 lib 里就是「没人用」，而 CI 是 `-D warnings`。
pub mod config;
pub mod hooks;
pub mod spool;

use config::{LampLayout, Settings};
use geometry::{center_grow, keep_on_screen, sign_heights, snap_to_edges, SNAP_SETTLE_MS, SNAP_THRESHOLD_PX};
pub(crate) use geometry::{clamp_to_area, nearest_screen, work_bounds, Bounds};
use notify::Notifier;
use state::{state_ttl, GroupView, Report, Signal, Snapshot, Store};
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::atomic::{AtomicU16, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tauri::{Emitter, LogicalSize, Manager};
use tauri_plugin_autostart::ManagerExt;

type SharedStore = Arc<Mutex<Store>>;
/// 共享的设置。**和 `SharedStore` 一样是 `Arc`，不是裸 `Mutex`** ——
/// HTTP 上报那条路径也要读设置（`group_by` 兜底分组），而 `server::spawn`
/// 拿到的是在那之前就构造好的 ctx，只能靠 Arc 共享同一份，不能再 manage 一个。
///
/// **里层那个 `Arc<Settings>` 是刻意的**：状态推送的热路径（`notify::compose`）
/// 每次都要一份设置来算窗口尺寸和聚合。整份 `Settings` 深拷贝一次是几十个字段
/// 加若干张表，而推送一秒可能好几次 —— 多灯之后还要 ×N（见 docs/plan-lamp-expansion.md
/// 的 P0-2）。所以设置**改**的时候（很少）换一个新的 `Arc`，**读**的时候只克隆
/// 那个 `Arc`（一次指针拷贝）。两条路径都拿得到一份可用、不可变的快照。
type SharedSettings = Arc<Mutex<Arc<Settings>>>;

/// 锁被毒化时取出内部数据继续跑，而不是让整盏灯连锁崩。
///
/// 持锁 panic 会毒化 `Mutex`，之后每次 `lock().expect()` 都 panic —— 灯不动、
/// 托盘点不动，而用户看不到任何提示。对 UI 开关和设置快照这类状态来说，
/// 「用可能旧一点的数据继续」比整盏灯死掉好得多。其余模块按需要接入。
pub(crate) trait PoisonRecover<T> {
    fn lock_or_recover(&self) -> std::sync::MutexGuard<'_, T>;
}

impl<T> PoisonRecover<T> for std::sync::Mutex<T> {
    fn lock_or_recover(&self) -> std::sync::MutexGuard<'_, T> {
        self.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

/// 瞬态的界面开关。**不是设置，所以不落盘** —— 尤其是 `pass_through`：
/// 重启后必须回到可点击状态，否则用户一开机就面对一个点不动、拖不动的圆点。
#[derive(Debug, Default, Clone)]
struct UiFlags {
    /// 点击穿透：整个窗口忽略指针事件
    pass_through: bool,
    /// 穿透的自动恢复截止时刻（Unix 毫秒）。0 = 无限期（默认）。
    ///
    /// 和 `pass_through_gen` 一起解决「忘了关」：开启时按设置里的档位算出一个
    /// 截止时刻，一次性定时器到点后核对 generation 再退出。存时刻而不是存
    /// 「还有几分钟」，是因为笔记本睡一觉醒来后固定 sleep 会把过期的事报到将来。
    pass_through_auto_off_at_ms: u64,
    /// 穿透开关每动一次就 +1。定时器到点时核对它，从而让「手动退出」「再开一次」
    /// 都作废旧的那个定时器 —— 比存 JoinHandle 再 abort 简单，也不会有锁竞争。
    pass_through_gen: u64,
    /// 圆环菜单正开着的那盏灯的 label。
    ///
    /// 记 label 而不是一个 bool：多灯下只有被长按的那一盏该变形，别的灯一动不动
    /// 一次只可能有一盏，所以是 `Option` 不是集合。它让窗口换成**正方形**
    /// （见 `config::menu_window_size`）—— 圆环画在灯牌外面，窗口不放大就会被
    /// `overflow: hidden` 裁掉，和右键菜单当初必须用原生菜单是同一个原因。
    ///
    /// 菜单一关就清空，窗口自然缩回内容尺寸。**不落盘**：菜单是瞬态界面，
    /// 重启后当然不该还开着。
    menu: Option<String>,
    /// 展示模式：独立大屏窗口是否开着。
    ///
    /// **不是设置，不落盘**：它是「我现在要把屏幕给人看一眼」这种一次性动作，
    /// 重启后不该有一整块屏幕自己亮起来。窗口本身在 `tauri.conf.json` 里静态
    /// 声明为 `visible: false`，这里只是「显形 / 收起」的开关。
    stage: bool,
    /// 进入展示模式的时刻（Unix 毫秒）。前端拿它当「离开这段时间」的起点算
    /// 摘要；退出清零。**只是内存里的一个数**，不写进任何文件。
    stage_since_ms: u64,
    /// 进入前被收掉的瞬态状态，退出时按它恢复。
    ///
    /// 为什么必须存快照而不是「退出时全清」：`menu` 记的是某盏灯的
    /// label，清掉就再也猜不回原来是哪一盏；穿透更不能被展示模式悄悄改掉。
    stage_previous: Option<stage::StagePrevious>,
}

type SharedUi = Mutex<UiFlags>;

/// 多信号灯：组名 → 灯窗，加位置 / 尺寸记忆（见 `lamps.rs`）。
///
/// 用 `Mutex` 而不是 `Arc<Mutex>`：只有本模块（`sync_lamps` 和退出时的
/// `save_open_positions`）碰它，不像 `Settings` 那样要跨 HTTP 那条路共享。
type SharedLamps = Mutex<lamps::LampWindows>;

/// 悬浮窗几何的缓存。**存在的理由：热路径上不许问窗口。**
///
/// `apply_window_size` 在每一次状态推送里跑（一秒可能好几次），而
/// `window.scale_factor()` / `inner_size()` 都是**阻塞主线程的同步往返**
/// （tauri-runtime-wry 的 `window_getter!`）。这两样其实都能自己记住：
///
/// - `scale`：窗口创建时取一次，之后跟着 `ScaleFactorChanged` 事件更新
///   （把窗口拖到另一块缩放比不同的屏幕时会触发）；
/// - `size`：**上一次 `set_size` 下去的逻辑尺寸**。要不要 resize 只需拿新算的
///   尺寸和它比，不必回读窗口（`set_size` 是往事件循环投消息，紧接着读到的
///   还是旧值，回读本来也不可靠）。
#[derive(Debug)]
struct Geometry {
    /// 缩放比。默认 1.0 —— 万一 `wire_main_window` 没跑成，也不至于算出一个
    /// 0 倍的物理尺寸把窗口夹到左上角。
    scale: f64,
    /// 上次设下去的逻辑尺寸；`None` = 还没设过（启动后第一次必然重设一次）。
    size: Option<(u16, u16)>,
    /// 上一次为「审批气泡」让出去的横向偏移（**物理像素**，见
    /// `geometry::place_for_bubble`）。
    ///
    /// 牌在窗口里是居中的，窗口为了放气泡而加宽时会往一侧让 —— 让出去多少，
    /// 内容就要在窗口里反向补回多少，牌才不动。这个数必须跨帧记住：下一次
    /// （气泡消失、窗口缩回去）要靠它反算「牌现在到底在什么位置」。
    bubble_shift: i32,
    /// 上一次设下去的尺寸**带不带气泡**。
    ///
    /// 「气泡消失」那一帧必须走补偿路径，但那时 `bubble_h` 和 `bubble_shift`
    /// **都已经是 0 了** —— 只按这两个数判断会掉进 `keep_on_screen`（它只夹紧、
    /// 不补偿），窗口从 320 缩回折叠宽时左边缘不动，牌就永久左移半个差值
    /// （用户报的「点了允许，灯的位置就跑了」）。所以这一位必须跨帧记着。
    bubble_on: bool,
    /// 气泡撑开**之前**窗口的顶边（物理像素），纵向的锚点。
    ///
    /// 纵向补不了（内容往下补会盖住挂在底部的气泡），只能夹紧；而夹紧不幂等 ——
    /// 贴屏幕下边缘时窗口被顶上去一截，收拢那一帧要是拿「已经顶上去的位置」当
    /// 基准，上去的那截就永久留下了。记着撑开前的那一条边，每帧都从它重算。
    bubble_top: Option<i32>,
    /// 最后一次**由我们自己**设下去的窗口位置（物理像素）。
    ///
    /// 窗口的 `Moved` 事件分不出「程序挪的」和「用户拖的」：贴合气泡、菜单居中、
    /// 夹回屏内都会发一条。而 `wire_snap` 靠它判断「用户拖完了，该吸边」——
    /// 把程序挪的那几条也算进去，答完审批 220ms 后就会有一只手把灯吸到边上，
    /// 看着就是「灯自己又挪了一下」。留一份记录，对得上就跳过。
    own_move: Option<(i32, i32)>,
}

impl Default for Geometry {
    fn default() -> Self {
        Self {
            scale: 1.0,
            size: None,
            bubble_shift: 0,
            bubble_on: false,
            bubble_top: None,
            own_move: None,
        }
    }
}

type SharedGeometry = Mutex<Geometry>;

/// 前端算好的「状态名 → `#rrggbb`」颜色表，供托盘图标取色。
///
/// **不在 Rust 里复制一份配色**：颜色是「配色方案 + 用户逐个覆盖」解析出来的，
/// 只存在于前端的 `lib/palettes.ts`。复制一份就意味着两处会漂移，而「用户改了
/// 颜色但托盘不变」是最难注意到的那种 bug。
type SharedPalette = Mutex<BTreeMap<String, String>>;

/// 状态时长统计。按前端给的本地日期分桶，见 stats.rs。
type SharedStats = Arc<Mutex<stats::Stats>>;

/// HTTP 服务**实际**绑到了哪里（`true` = 0.0.0.0，暴露到局域网）。
///
/// 单独记一份而不是直接读设置：设置是「用户想要什么」，这个是「现在到底是什么」。
/// 监听地址只在启动时绑一次（见 `Settings::lan_access`），所以两者在用户改完开关
/// 之后、重启之前**必然不一致** —— 界面靠这个差值决定要不要提示「重启才生效」，
/// 而不是无条件挂一句让人以为一直没生效的说明。
///
/// 和 `SharedStore` 一样是 `Arc`：`server::spawn` 要拿到一个能活过它自己的句柄。
type SharedBind = Arc<Mutex<bool>>;

/// 服务**实际**绑到的端口；`0` = 还没绑好（启动早期）。
///
/// 端口原先只在 `server::spawn` 的局部闭包里活过一次，写完 `port` 文件就丢了 ——
/// 于是「运行期把 port/token 弄丢之后补回来」这件事根本无从下手（issue #35：
/// app 一直在监听，CLI 却一直报「没有在运行」）。现在绑成功就记在这儿，
/// 心跳拿它核对盘上那份。
type SharedPort = Arc<AtomicU16>;

/// 运行中服务手里那个 token 的副本。
///
/// 自愈时**必须写这个值**，不能 `load_or_create_token`：文件被删时后者会生成一个
/// 新的，而服务端校验的仍是旧的那个 —— 从此每条上报都 401，比文件缺失更难查。
type SharedToken = Arc<String>;

/// 当前界面语言的**共享**句柄。
///
/// 要 `Arc` 是因为 HTTP 上报那条路也要它：HTTP 式 hook（`POST /v1/hooks/{agent}`）
/// 由**应用自己**生成「正在执行 npm」那一行（命令式那边是 CLI 生成的），而那句话
/// 得说用户的语言。
type SharedLang = Arc<lang::LocalLang>;

/// 每个信号源「最近一次上报」的凭证（见 `receipts.rs`）。
///
/// 需要 `Arc` 共享：上报路径（HTTP 服务）要写它，接入页要读它 —— 两份真值就会
/// 撒谎，所以只能有一份。
type SharedReceipts = Arc<receipts::Receipts>;

/// 最近几次出站钩子的执行结果。界面上要能回答「我的服务器到底收到没有」——
/// 光看 stderr 是查不出来的（从 Dock 启动的话根本没地方看）。
type SharedOutbound = outbound::OutboundLog;

/// 多机中枢的健康状态（见 `remote.rs`）。
///
/// 和 `SharedReceipts` 同一个道理：轮询线程写它，「多机」页读它。两份真值就会
/// 撒谎，所以只能有一份。
type SharedMachines = remote::Registry;

#[tauri::command]
fn get_state(store: tauri::State<'_, SharedStore>) -> Snapshot {
    store.lock().expect("state store poisoned").snapshot()
}

/// dev 调试入口：等价于一次 HTTP 上报，走完全相同的 Store 路径，
/// 因此能顺带验证聚合、TTL、事件推送三条链路。
///
/// `group` 可选是为了能在 dev 里凑出多分组 —— 灯球是一组一块牌，只报
/// `default` 的话那条渲染路径根本走不到。
#[tauri::command]
fn set_state(
    app: tauri::AppHandle,
    store: tauri::State<'_, SharedStore>,
    state: String,
    session: Option<String>,
    group: Option<String>,
    message: Option<String>,
) -> Result<Snapshot, String> {
    let req = Report {
        state: Signal::parse(&state)?,
        session,
        group,
        agent: Some("debug".into()),
        // 「调试上报」不是智能体报的，是应用自己注入的：归到自定义那一组
        source: Some("custom".into()),
        cwd: None,
        name: None,
        message,
        ttl_ms: None,
        pid: None,
        machine: None,
    };
    let ttl = report_ttl(&app, &req);
    Ok(mutate(&app, &store, |guard, now| guard.apply(now, req, ttl)))
}

/// 测试上报的存活时间。
///
/// **必须短。** 这个按钮的用途是「试一下，看灯有没有反应」—— 留一块要等五到十分钟
/// 才走的牌，比不试还让人困惑：用户会以为那是某个真实项目在报，还会怀疑是不是卡住了。
/// 20 秒够看清灯上发生了什么（换色、闪、窗口变高），又短到转过头就没了。
const TEST_REPORT_TTL_MS: u64 = 20_000;

/// 上限写死成**编译期断言**而不是单测：`const` 比字面量本来就是编译期求值的，
/// 写成 `assert!` 的话 clippy 会说「这个断言是常量」（它等于什么都没测）。
/// 这样写，谁把这个值调过头就是**编译不过**，比跑一次测试才红更早也更硬。
const _: () = assert!(TEST_REPORT_TTL_MS <= 60_000);

/// 从设置面板发一条**测试上报**，用来回答「灯到底通没通」。
///
/// 和 `set_state`（dev 快捷键用的那个）分开，因为两件事的诉求不一样：那个要的是
/// 「立刻切到某个状态」，这个是「试一下就收工」—— 所以 TTL 走上面那个短值。
///
/// 走的是和 HTTP 上报**完全相同的 Store 路径**（`mutate` → `notify`），所以它验证的是
/// 真实链路：聚合、窗口尺寸、今日统计、推给灯球窗口。它**不**验证 HTTP 那一层
/// （服务起没起来、token 对不对）—— 那得用「接入」页给的那条 curl。
#[tauri::command]
fn send_test_report(
    app: tauri::AppHandle,
    store: tauri::State<'_, SharedStore>,
    state: String,
) -> Result<Snapshot, String> {
    let req = Report {
        state: Signal::parse(&state)?,
        session: Some("test".into()),
        // 组名也留成 `test`：灯上会显示「test · 需要授权」，一眼看得出这是试出来的，
        // 而不是某个真实项目在报
        group: Some("test".into()),
        agent: Some("test".into()),
        source: Some("custom".into()),
        cwd: None,
        name: None,
        message: None,
        ttl_ms: Some(TEST_REPORT_TTL_MS),
        pid: None,
        machine: None,
    };
    // 显式给了 `ttl_ms`，所以设置里的值压不过它（`state_ttl` 的第一级）
    let ttl = report_ttl(&app, &req);
    Ok(mutate(&app, &store, |guard, now| guard.apply(now, req, ttl)))
}

/// 开发者工具注入的会话一律带这个前缀，一键清空时按它整批撤走，
/// 不会碰用户真实在用的会话。前端拼 session 名时必须用同一个字符串。
const DEV_SESSION_PREFIX: &str = "dev:";
/// 开发者能设的最长 TTL。面板只给三档（20s / 2min / 10min），这里是 Rust 侧的
/// 兜底：手滑传个天文数字不该让一块假牌永远挂在灯上。
const MAX_DEV_TTL_MS: u64 = 30 * 60 * 1000;

/// 「系统 → 开发者」的模拟上报。和 `set_state` 分开是因为诉求不同：那个是
/// 「立刻切到某状态」的快捷键，这里要一次摆出多个具名会话（多块牌 / 折叠 /
/// `+N` / 收件箱几行），所以 session、group、message、TTL 都由调用方给。
///
/// 走的仍是同一条 `mutate` → `notify` 链路：聚合、窗口几何、事件推送全都验得到。
#[tauri::command]
fn dev_report(
    app: tauri::AppHandle,
    store: tauri::State<'_, SharedStore>,
    state: String,
    session: String,
    group: String,
    message: Option<String>,
    ttl_ms: Option<u64>,
) -> Result<Snapshot, String> {
    let req = Report {
        state: Signal::parse(&state)?,
        session: Some(session),
        group: Some(group),
        agent: Some("dev".into()),
        source: Some("custom".into()),
        cwd: None,
        name: None,
        message,
        ttl_ms: ttl_ms.map(|ms| ms.min(MAX_DEV_TTL_MS)),
        pid: None,
        machine: None,
    };
    let ttl = report_ttl(&app, &req);
    Ok(mutate(&app, &store, |guard, now| guard.apply(now, req, ttl)))
}

/// 清掉所有模拟会话。和 `clear_session` 一样顺手忘掉挂在它们名下的审批 ——
/// 会话没了，那张待批的卡片不能再留在收件箱里。
#[tauri::command]
fn dev_clear_sessions(app: tauri::AppHandle) -> usize {
    let store = app.state::<SharedStore>();
    let (sessions, removed, snapshot) = {
        let mut guard = store.lock().expect("state store poisoned");
        let now = Instant::now();
        let sessions: Vec<String> = guard
            .snapshot()
            .all_sessions()
            .filter(|s| s.id.starts_with(DEV_SESSION_PREFIX))
            .map(|s| s.id.clone())
            .collect();
        let mut removed = 0;
        for session in &sessions {
            let (was_removed, _) = guard.remove_session(session, now);
            if was_removed {
                removed += 1;
            }
        }
        (sessions, removed, guard.snapshot())
    };
    if !sessions.is_empty() {
        notify::push(&app, &snapshot);
    }
    let approvals = app.state::<approvals::SharedApprovals>();
    for session in &sessions {
        approvals.forget_session(session);
    }
    removed
}

/// 往留言页塞一组模拟留言（不配服务器也能看）。文案由前端按当前语言给。
#[tauri::command]
fn dev_callme_inject(
    app: tauri::AppHandle,
    messages: Vec<callme::DevMessage>,
) -> callme::CallMeState {
    let shared = app.state::<callme::SharedCallMe>();
    let snapshot = callme::inject_dev(shared.inner(), messages);
    let _ = app.emit(callme::CALLME_EVENT, snapshot.clone());
    // 开发者面板塞进来的假留言也走同一条重算：不然「灯上那格信」这条新路只能在
    // 真服务器上验，而没有服务器的人根本看不到它。
    relayout_for_mail(&app);
    snapshot
}

/// 打开收件箱并停在指定页签。**先发事件、再 show** —— 反过来用户会看到一次
/// 「收件箱 → 留言」的闪跳；静态窗口的 webview 一直在监听，所以事件不会丢。
///
/// 入口有两个：开发者面板（`dev_open_inbox`）和灯上那格「信」（`open_inbox_tab`）。
/// 行为必须一模一样，所以只留这一份实现。
fn reveal_inbox_tab(app: &tauri::AppHandle, tab: &str) {
    // 只认已知页签：外部（甚至将来的快捷键）传什么进来都不该把面板切进一个
    // 没有对应视图的状态。`InboxWindow` 那边也有一道同样的白名单。
    if tab != "inbox" && tab != "messages" && tab != "rooms" {
        return;
    }
    let _ = app.emit(inbox::TAB_EVENT, tab);
    inbox::show(app);
}

/// 灯上那格「信」点一下：打开留言页。
///
/// 刻意**不顺手把留言标成已读**：已读是「你展开过这一条」的结果（见
/// `InboxMessages` 的 `markRead`）。点开一个列表就清空未读，等于替用户决定
/// 「这些你都看过了」，而他可能只是误点。
#[tauri::command]
fn open_inbox_tab(app: tauri::AppHandle, tab: String) {
    reveal_inbox_tab(&app, &tab);
}

/// 开发者面板：打开收件箱并停在指定页签。
#[tauri::command]
fn dev_open_inbox(app: tauri::AppHandle, tab: String) {
    reveal_inbox_tab(&app, &tab);
}

/// 撤掉模拟留言，把 Call Me 的状态恢复成「什么都没配」。
#[tauri::command]
fn dev_callme_clear(app: tauri::AppHandle) -> callme::CallMeState {
    let shared = app.state::<callme::SharedCallMe>();
    let snapshot = callme::clear_dev(shared.inner());
    let _ = app.emit(callme::CALLME_EVENT, snapshot.clone());
    // 撤掉模拟留言之后那格「信」也要收回去（同上：尺寸不会自己缩）。
    relayout_for_mail(&app);
    snapshot
}

#[tauri::command]
fn set_paused(
    app: tauri::AppHandle,
    store: tauri::State<'_, SharedStore>,
    paused: bool,
) -> Snapshot {
    mutate(&app, &store, |guard, now| guard.set_paused(paused, now))
}

#[tauri::command]
fn get_settings(settings: tauri::State<'_, SharedSettings>) -> Settings {
    settings.lock_or_recover().as_ref().clone()
}

/// 每个状态**内置**的停留时长（毫秒）：`{ "working": 300000, "done": 30000, ... }`。
///
/// **为什么要有这个命令**：「逐个状态覆盖」那张表里，「跟随」那一项如果只写「跟随」两个字，
/// 用户没法知道跟随的是什么 —— 而这一列问的恰恰是「这个状态静默多久算过期」，那是他看这一列
/// 唯一想知道的数。标成「跟随 5m」就得有这个数，而它的真值在 Rust（`Signal::default_ttl`）；
/// 前端硬写一份的话，改了那边这边不会报错，只会**悄悄显示错的**。
///
/// 拿不到就退化成「跟随」两个字，不影响功能（见前端的 `useStateTtls`）。
#[tauri::command]
fn state_ttl_defaults() -> std::collections::HashMap<&'static str, u64> {
    Signal::ALL_NAMES
        .iter()
        .filter_map(|name| {
            let state = Signal::from_name(name)?;
            Some((*name, state.default_ttl().as_millis() as u64))
        })
        .collect()
}

/// 校验前端传来的设置。
///
/// **必须在 `clamped()` 之前调**：`clamped()` 会静默丢掉不合法的项（那是给
/// 手改配置文件用的兜底），如果先 clamp 再校验，用户就永远收不到「你写的
/// 颜色不合法」这条反馈。
fn validate_settings(settings: &Settings) -> Result<(), String> {
    for (name, style) in &settings.styles {
        if !Signal::is_known_name(name) {
            return Err(format!(
                "未知的状态名 {name:?}；可用: {}",
                Signal::ALL_NAMES.join(" ")
            ));
        }
        // 颜色是可选的（没写就是跟随配色方案），所以「写了且不合法」才算错
        if let Some(color) = &style.color
            && !config::is_hex_color(color)
        {
            return Err(format!("{name} 的颜色 {color:?} 不是 #rrggbb 形式"));
        }
    }

    // 钩子自己带过滤条件，所以这里逐条校验，报错要能指出是哪一条
    for hook in &settings.hooks {
        if let Some(problem) = config::hook_problem(hook) {
            return Err(format!("钩子不合法：{problem}"));
        }
    }

    // 通知的状态过滤。界面只会发合法值，所以这里挡的是「导入一份手改过的配置」——
    // 报错要指到具体那个名字，而不是「设置不合法」。
    if let Some(problem) = config::notify_when_problem(&settings.notify_when) {
        return Err(format!("通知状态不合法：{problem}"));
    }

    for device in &settings.devices {
        if let Some(problem) = config::device_problem(device) {
            return Err(format!("物理灯不合法：{problem}"));
        }
    }

    Ok(())
}

#[tauri::command]
fn set_settings(app: tauri::AppHandle, settings: Settings) -> Result<Settings, String> {
    validate_settings(&settings)?;
    persist_settings(&app, settings)
}

/// 导出：把当前设置写到用户选好的路径。
///
/// 路径由前端用 dialog 插件选（那是唯一需要插件的地方）—— **读写都在 Rust**，
/// 前端不碰文件内容。
#[tauri::command]
fn export_settings(app: tauri::AppHandle, path: String) -> Result<(), String> {
    let settings = current_settings(&app);
    let json = serde_json::to_string_pretty(&settings)
        .map_err(|err| format!("序列化设置失败: {err}"))?;
    // 原子写：导出的文件用户多半会留着当备份，写了一半的备份比没有更糟
    config::atomic_write(Path::new(&path), &json, None)
        .map_err(|err| format!("写入 {path} 失败: {err}"))
}

/// 导入：从用户选的文件读设置。
///
/// **必须和设置面板改设置走完全同一条路**（`validate_settings` → `persist_settings`）。
/// 绕过的话，一份手改坏了的文件能把内存里的设置弄成非法状态；而 `persist_settings`
/// 里还有 `clamped()`，所以「超范围的值」是被夹回去、不是整份拒绝 —— 后者对
/// 「从别处拷来的配置」太苛刻了。
#[tauri::command]
fn import_settings(app: tauri::AppHandle, path: String) -> Result<Settings, String> {
    let raw = std::fs::read_to_string(&path).map_err(|err| format!("读取 {path} 失败: {err}"))?;
    let settings: Settings = serde_json::from_str(&raw)
        .map_err(|err| format!("{path} 不像一份设置文件: {err}"))?;
    validate_settings(&settings)?;
    persist_settings(&app, settings)
}

/// 设置变化的广播事件名。前端 `src/lib/useSettings.ts` 里的字面量必须与之一致。
///
/// 改设置的路径有三条（设置面板、托盘、灯上右键菜单），而两个窗口都得跟着变 ——
/// 所以**每条路径都必须广播**，否则设置窗里的开关会显示过时的状态。
const SETTINGS_EVENT: &str = "signalhub://settings";

/// 待审批列表变化的事件名（灯上那个气泡据此刷新）。前端 `src/lib/useApprovals.ts`
/// 里的字面量必须与之一致。
const APPROVALS_EVENT: &str = "signalhub://approvals";

/// 改设置的统一出口：存盘 → 改内存 → 按新设置调整界面 → 广播给两个窗口。
///
/// 三条路径都会改设置，各写一遍迟早会漏掉其中一步（尤其是「广播」，漏了不报错，
/// 只是界面偶尔不对）。收成一处就不会。
pub(crate) fn persist_settings(
    app: &tauri::AppHandle,
    settings: Settings,
) -> Result<Settings, String> {
    let settings = settings.clamped();

    // 切「灯的数量」是**唯一**会建 / 关最多 `lamps::MAX_LAMPS` 个 webview 的操作，
    // 它出过两次「整机卡住」的报告（issue #4 是抱着 lamps 锁建窗；Windows 上那次
    // 是嵌套消息泵，见 [`lamp_worker`]）。而从 Dock 启动的 .app 没有 stderr，
    // 「卡住了」这件事事后完全查不到 —— 于是切换前后各记一行到 `hooks.log`：
    // **有头无尾就是卡在中间**。只在布局真的变了时才写，别的设置改动不会往里灌。
    let switching = {
        let previous = current_settings(app);
        if previous.lamp_layout == settings.lamp_layout {
            None
        } else {
            Some((previous.lamp_layout, std::time::Instant::now()))
        }
    };

    // 先落盘再改内存和界面：保存失败时不该出现「界面变了但重启就没了」
    config::save_settings(&settings).map_err(|err| format!("保存设置失败: {err}"))?;
    // 换一个新的 `Arc` 而不是就地改：读取方（状态热路径）只克隆那个 `Arc`，
    // 拿到的永远是一份**一致**的设置（见 `SharedSettings`）。这里深拷贝一次
    // 无所谓 —— 改设置是用户手点出来的低频操作。
    *app.state::<SharedSettings>().lock_or_recover() = Arc::new(settings.clone());

    let snapshot = current_snapshot(app);
    if let Some((before, _)) = switching {
        config::append_hook_log(&format!(
            "{} [lamp] 开始切换布局 {:?} → {:?}（可见组 {}）\n",
            config::utc_hms(),
            before,
            settings.lamp_layout,
            visible_group_count(&settings, &snapshot),
        ));
    }
    apply_settings(app, &settings, &snapshot);
    if let Some((before, started)) = switching {
        // 只记**同步这一半**的耗时：建窗已经挪到后台线程了（见 [`lamp_worker`]），
        // 它自己的耗时由 `run_lamp_plan` 另记一行。两行合起来才是完整的一次切换。
        config::append_hook_log(&format!(
            "{} [lamp] 布局切换完成 {:?} → {:?}（{} ms）\n",
            config::utc_hms(),
            before,
            settings.lamp_layout,
            started.elapsed().as_millis(),
        ));
    }
    let _ = app.emit(SETTINGS_EVENT, &settings);
    Ok(settings)
}

/// 读出当前设置。
///
/// 返回 `Arc<Settings>`：调用方多半只是拿它看一眼（算尺寸、判断静音），克隆一次
/// `Arc` 比深拷贝整份设置便宜得多，而且是给状态热路径用的（见 `SharedSettings`）。
pub(crate) fn current_settings(app: &tauri::AppHandle) -> Arc<Settings> {
    app.state::<SharedSettings>()
        .lock_or_recover()
        .clone()
}

/// 读一份当前快照。命令里要重算布局、但手上没有快照时用它（`persist_settings`
/// 那种自己顺手取的路径就不必绕这一下）。
fn current_snapshot(app: &tauri::AppHandle) -> Snapshot {
    app.state::<SharedStore>()
        .lock()
        .expect("state store poisoned")
        .snapshot()
}

/// 留言的未读变了之后重算一次布局（灯上那格「信」的尺寸）。
///
/// 窗口尺寸只由 `apply_window_size` 决定，而它平时是被状态推送 / 设置变更带着跑的
/// —— 留言走的是另一条线程（`callme.rs` 的轮询）、不进 `Store`，所以**没有任何
/// 既有路径会顺手重算它**。漏掉这一句的表现很具体：来了一条留言，前端已经把格子
/// 画出来了，窗口却还是旧高度，那格被 `overflow: hidden` 裁掉 —— 也就是「功能做了
/// 但看不见」。
///
/// 广播之后才调（调用方已经放掉了 `SharedCallMe` 的锁）：这里会依次拿设置锁、
/// 状态锁，再回到 `lamp_mail_unread` 拿一次留言锁 —— 持着留言锁进来会绕成环。
pub(crate) fn relayout_for_mail(app: &tauri::AppHandle) {
    let settings = current_settings(app);
    let snapshot = current_snapshot(app);
    sync_layout(app, &settings, &snapshot, false);
}

/// 给设置面板显示「怎么手动调用这个服务」用。端口和 token 都从文件读，
/// 与 CLI 用的是同一份来源，因此界面显示的和 CLI 实际使用的必然一致。
///
/// **给完整的 token，不给前 8 位。** 对接方要拿它去调接口，给一截等于没给；
/// 而且它就是 `~/.signalhub/token` 那个文件的内容，能打开设置面板的人本来就能
/// 读到它 —— 只显示前几位换来的是「看起来安全」而不是安全。
#[tauri::command]
fn get_endpoint(app: tauri::AppHandle) -> serde_json::Value {
    serde_json::json!({
        "port": config::read_port().ok(),
        "token": config::read_token().ok(),
        "dir": config::data_dir()
            .ok()
            .map(|path| path.to_string_lossy().into_owned()),
        // 局域网那几样是给「接入」页显示用的。**`bound_lan` 是「现在真的绑到哪了」
        // 而不是设置里的值** —— 两者在用户改完开关、重启之前必然不一致，界面靠
        // 这个差值决定要不要提示「重启才生效」。
        "lan_access": current_settings(&app).lan_access,
        "bound_lan": *app.state::<SharedBind>().lock().expect("bind poisoned"),
        "lan_ip": server::local_ip(),
        // 「复制接入提示词」要照着这台机器上 CLI 的真实位置写命令。打包版不在 PATH
        // 上、也没法让用户去加（见 `hooks::cli_for_prompt`），所以这个事实只能从
        // 这里给出去 —— 让前端自己拼 `signalhub` 会在免安装版上把人引到死路。
        "cli": hooks::cli_for_prompt(),
    })
}

/// 文档在 GitHub 上。
///
/// **刻意不把 `docs/` 打进 bundle**：那份文档大半是维护者向的设计取舍（为什么
/// 这么决定、踩过什么坑），对只想接个接口的人来说太吵。对接方要的那部分在设置
/// 面板的「接入」页里有一份速查，跟包一起走、不联网也能看。
const DOCS_URL: &str = "https://github.com/iFishin/SignalHub/blob/main/docs/api.md";

/// 下载页。给「这个平台暂不支持自动更新」那条路用 —— 说清楚「请手动下载」之后，
/// 总得给个去处，否则那句话等于把用户丢在原地。
const RELEASES_URL: &str = "https://github.com/iFishin/SignalHub/releases";

#[tauri::command]
fn open_docs() -> Result<(), String> {
    open::open(DOCS_URL).map_err(|err| format!("打开浏览器失败: {err}"))
}

/// 在文件管理器里指出应用自己的文件。
///
/// 接入方最需要的那几样都在 `~/.signalhub/` 里（`token`、`port`、`config.json`），
/// 而「它在哪」这件事从界面上说不清楚，直接打开最省事。
#[tauri::command]
fn open_releases() -> Result<(), String> {
    open::open(RELEASES_URL).map_err(|err| format!("打开浏览器失败: {err}"))
}

/// 当前系统，给界面决定「常驻通知」这类平台相关开关显示成什么样。
///
/// 前端没有平台信息也不该去嗅探 UA —— 一条 IPC 比 `navigator.userAgent` 可靠。
#[tauri::command]
fn get_os() -> &'static str {
    #[cfg(target_os = "macos")]
    return "macos";
    #[cfg(target_os = "windows")]
    return "windows";
    #[cfg(all(unix, not(target_os = "macos")))]
    return "linux";
}

/// 打开系统的通知设置页。macOS 上用来把「横幅」改成「提醒」（常驻的前提）。
///
/// 地址是写死的，不走 `open_url` 的 scheme 白名单：那道白名单是给智能体自报的
/// 不可信 URL 准备的，`x-apple.systempreferences:` / `ms-settings:` 本来就不在
/// http/https 里，也没必要为这两个常量放宽它。
#[tauri::command]
fn open_notification_settings() -> Result<(), String> {
    #[cfg(target_os = "macos")]
    let result = open::open("x-apple.systempreferences:com.apple.preference.notifications");
    #[cfg(target_os = "windows")]
    let result = open::open("ms-settings:notifications");
    // Linux 没有统一入口（各桌面环境自己一套），界面上也不会显示这个按钮。
    #[cfg(all(unix, not(target_os = "macos")))]
    let result = Err(std::io::Error::new(
        std::io::ErrorKind::Unsupported,
        "no unified notification settings page",
    ));

    result.map_err(|err| format!("打开通知设置失败: {err}"))
}

/// 用系统默认浏览器打开一个 http/https 地址。
///
/// 目标是 Call Me 留言里智能体自报的 `context`（「我是在这个页面读到链接的」），
/// **它是不可信输入**：只认 http/https，别的一律拒绝 —— 否则一个 `file://`、
/// `javascript:` 或者自定义 scheme 就可能被 `open` 交给别的程序。`open::open`
/// 本身不过 shell（argv 直传），这里再补一道 scheme 白名单。
#[tauri::command]
fn open_url(url: String) -> Result<(), String> {
    let trimmed = url.trim();
    if !(trimmed.starts_with("http://") || trimmed.starts_with("https://")) {
        return Err("只支持 http / https 链接".to_string());
    }
    open::open(trimmed).map_err(|err| format!("打开浏览器失败: {err}"))
}

#[tauri::command]
fn open_app_dir(what: String) -> Result<(), String> {
    let path = match what.as_str() {
        "config" => config::data_dir(),
        "log" => config::hook_log_path(),
        other => return Err(format!("不认识的目录 {other:?}；可用 config / log")),
    }
    .map_err(|err| format!("找不到目录: {err}"))?;

    // 日志文件可能还不存在（一次 hook 都没跑过）。那就退回到它的父目录 ——
    // 报「文件不存在」对用户没有任何帮助。
    let target = if path.exists() {
        path
    } else {
        path.parent().map(Path::to_path_buf).unwrap_or(path)
    };

    open::reveal(&target.to_string_lossy()).map_err(|err| format!("打开失败: {err}"))
}

#[tauri::command]
fn open_settings(app: tauri::AppHandle) {
    reveal_settings(&app);
}

/// 打开 / 关闭收件箱。灯上圆环菜单、托盘菜单、全局快捷键都走它（见 `inbox.rs`）。
/// v0.5.0 之后灯左键单击是折叠 / 展开，不再直达这里。
#[tauri::command]
fn toggle_inbox(app: tauri::AppHandle) {
    inbox::toggle(&app);
}

/// 收件箱里的 Esc / 关闭按钮。**只隐藏**，不销毁窗口 —— 和设置窗同一个理由。
#[tauri::command]
fn hide_inbox(app: tauri::AppHandle) {
    inbox::hide(&app);
}

/// 静音 / 取消静音某一组（收件箱行内的动作）。
///
/// 和灯右键菜单、通知按钮共用 `set_group_muted` —— 同一件事有三条入口时，
/// 各写一遍行为迟早分叉。
#[tauri::command]
fn mute_group(app: tauri::AppHandle, group: String, muted: bool) -> Result<Settings, String> {
    set_group_muted(&app, &group, muted)
}

/// 把焦点切到某个会话所在的终端（收件箱的「跳转」）。
///
/// `pid` / `cwd` 只在锁里取出来，**出锁之后才跑外部命令** —— 否则一次 osascript
/// 卡住就会把整条上报链路一起堵住。
#[tauri::command]
fn jump_to_session(app: tauri::AppHandle, session: String) -> jump::JumpResult {
    let store = app.state::<SharedStore>();
    let (pid, cwd) = {
        let guard = store.lock().expect("state store poisoned");
        (guard.session_pid(&session), guard.session_cwd(&session))
    };
    jump::to_session(pid, cwd.as_deref())
}

/// 今日各状态的累计时长，按时长从多到少。
///
/// `today` 由前端传本地日期 —— Rust 这边没有时区数据，只有 UTC。
#[derive(serde::Serialize)]
struct StatRow {
    state: Signal,
    label: &'static str,
    seconds: u64,
}

#[tauri::command]
fn get_stats(
    app: tauri::AppHandle,
    stats: tauri::State<'_, SharedStats>,
    today: String,
) -> Vec<StatRow> {
    let lang = current_lang(&app);
    stats
        .lock()
        .expect("stats poisoned")
        .report(Instant::now(), &today)
        .into_iter()
        .map(|(state, duration)| StatRow {
            state,
            label: lang::signal_label(lang, state),
            seconds: duration.as_secs(),
        })
        .collect()
}

/// 历史里的一天。
#[derive(serde::Serialize)]
struct DayRow {
    /// 本地日期 `YYYY-MM-DD`。**原样给前端**，格式化交给它 —— Rust 这边没有时区，
    /// 把 `2026-10-12` 加工成「10月12日」这种事只能由知道怎么显示时间的那边做。
    day: String,
    rows: Vec<StatRow>,
    /// 这一天各状态之和的秒数。
    ///
    /// 可以和，是因为统计记的是**聚合状态占用**的时间：同一时刻只有一个聚合值，
    /// 所以各状态的区间互不重叠，「和」就是这一天灯亮着多久。
    total_seconds: u64,
}

/// 过去 `days` 天（含今天）的每日合计，由近及远。
#[tauri::command]
fn get_history(
    app: tauri::AppHandle,
    stats: tauri::State<'_, SharedStats>,
    today: String,
    days: usize,
) -> Vec<DayRow> {
    /// 落盘只留 30 天（`stats::KEEP_DAYS`），再多要也没有
    const MAX_DAYS: usize = 30;

    let lang = current_lang(&app);
    stats
        .lock()
        .expect("stats poisoned")
        .recent_days(Instant::now(), &today, days.min(MAX_DAYS))
        .into_iter()
        .map(|(day, rows)| DayRow {
            day,
            total_seconds: rows.iter().map(|(_, duration)| duration.as_secs()).sum(),
            rows: rows
                .into_iter()
                .map(|(state, duration)| StatRow {
                    state,
                    label: lang::signal_label(lang, state),
                    seconds: duration.as_secs(),
                })
                .collect(),
        })
        .collect()
}

/// 几个开关类功能的当前状态。做成一个命令是为了让前端**不必知道**
/// 快捷键的文案 —— 那个字符串由 Rust 定义一次，两边不会漂移。
#[derive(serde::Serialize, Clone)]
struct Toggles {
    autostart: bool,
    pass_through: bool,
    pass_through_shortcut: String,
    stage: bool,
    stage_shortcut: String,
    /// 展示模式开启的 Unix 毫秒；0 = 没开。前端拿它当「离开这段时间」的起点，
    /// 所以它是派生值而不是设置 —— 不落盘、重启即清零。
    stage_since_ms: u64,
}

/// 设置面板要跟着变的事件名。**必须发**：穿透和自启也能从托盘菜单和全局
/// 快捷键改，不发的话设置面板里的开关会显示过时的状态。
const TOGGLES_EVENT: &str = "signalhub://toggles";

fn toggles(app: &tauri::AppHandle) -> Toggles {
    Toggles {
        // 开机自启的真值在插件那边（它管着 LaunchAgent plist），不复制进 Settings
        autostart: app.autolaunch().is_enabled().unwrap_or(false),
        pass_through: pass_through_on(app),
        // 没抢到的组合不能报给界面 —— 设置页会拿它拼「按 X 退出」，而那是个
        // 按不出来的键。空串在系统页走「从托盘菜单退出」那一句。
        pass_through_shortcut: if shortcuts::pass_through_registered(app) {
            shortcuts::pass_through_label()
        } else {
            String::new()
        },
        stage: stage_on(app),
        // 同穿透：没抢到的组合不能报给界面，否则大屏上会写着一个按不出来的键
        stage_shortcut: if shortcuts::stage_registered(app) {
            shortcuts::stage_label()
        } else {
            String::new()
        },
        stage_since_ms: stage_since(app),
    }
}

#[tauri::command]
fn get_toggles(app: tauri::AppHandle) -> Toggles {
    toggles(&app)
}

#[tauri::command]
fn set_autostart(app: tauri::AppHandle, enabled: bool) -> Result<bool, String> {
    let result = if enabled {
        app.autolaunch().enable()
    } else {
        app.autolaunch().disable()
    };
    result.map_err(|err| format!("设置开机自启失败: {err}"))?;

    let _ = app.emit(TOGGLES_EVENT, toggles(&app));
    Ok(enabled)
}

/// 点击穿透只覆盖「灯窗」：主灯 + 每组分灯（`lamp-*`）。
///
/// 设置窗和收件箱**必须**保持可点 —— 它们本来就是穿透期间还能操作的两扇窗，
/// 把设置窗也穿透等于拆掉一条逃生通道。多灯模式下用户看到的是好几盏灯，
/// 只穿 `main` 那一盏的话，开了穿透照样被其它灯挡住点击（防误点的目标直接落空）。
fn in_pass_through_scope(label: &str) -> bool {
    label == "main" || label.starts_with(lamps::LABEL_PREFIX)
}

/// 从一份窗口 label 清单里挑出该穿透的目标。
///
/// 抽成纯函数是为了能单测：「开了穿透却还有一盏灯在抢鼠标」不报错、不崩，
/// 也不会有任何日志，只能靠这条筛选本身保证。
fn pass_through_labels(labels: &[String]) -> Vec<String> {
    labels
        .iter()
        .filter(|label| in_pass_through_scope(label))
        .cloned()
        .collect()
}

/// 一条可用的退出通道。穿透下窗口收不到任何指针事件，所以**至少要有一种**
/// 不经过窗口就能退出的方式，否则就是把用户锁在外面。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PassThroughEscape {
    /// 全局快捷键抢到了（托盘当然也还在）。
    Shortcut,
    /// 快捷键没抢到，只剩托盘菜单。
    TrayOnly,
    /// 两条都没有 —— 不许开启。
    None,
}

fn escape_kind(shortcut_ok: bool, tray_ok: bool) -> PassThroughEscape {
    match (shortcut_ok, tray_ok) {
        (true, _) => PassThroughEscape::Shortcut,
        (false, true) => PassThroughEscape::TrayOnly,
        (false, false) => PassThroughEscape::None,
    }
}

fn pass_through_escape(app: &tauri::AppHandle) -> PassThroughEscape {
    escape_kind(
        shortcuts::pass_through_registered(app),
        app.tray_by_id("signalhub").is_some(),
    )
}

/// 此刻是不是在穿透。新建组灯要按它继承，否则「开了穿透」之后状态一变、
/// 新冒出来的那盏灯又会开始抢鼠标。
pub(crate) fn pass_through_on(app: &tauri::AppHandle) -> bool {
    app.state::<SharedUi>()
        .lock_or_recover()
        .pass_through
}

/// 此刻是否开着展示模式。`approval_area`、`set_pass_through_impl` 和托盘都读它，
/// 真值只在 `SharedUi` 一处。
fn stage_on(app: &tauri::AppHandle) -> bool {
    app.state::<SharedUi>()
        .lock_or_recover()
        .stage
}

/// 当前 Unix 毫秒。穿透自动恢复的截止时刻与展示模式的 since 都用它 —— 一处真值。
fn now_unix_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_millis().min(u128::from(u64::MAX)) as u64)
        .unwrap_or(0)
}

fn stage_since(app: &tauri::AppHandle) -> u64 {
    app.state::<SharedUi>()
        .lock_or_recover()
        .stage_since_ms
}

/// 让所有灯窗跟上当前状态（幂等），收掉「切状态」和「建窗」交错时漏掉的那一盏。
///
/// `TauriHost::open` 在建窗时读一次状态、`set_pass_through_impl` 在切换时枚举
/// 一次窗口 —— 两个动作分处不同线程，中间有一小段窗口：切换时枚举早了，建窗时
/// 读到的又是旧值。建窗队列结束时再对齐一次，代价是 N 次窗口调用，而队列只在
/// 真的开 / 关灯窗时才跑（`resize_only` 走的是就地改尺寸那条快路）。
pub(crate) fn sync_pass_through_windows(app: &tauri::AppHandle) {
    let enabled = pass_through_on(app);
    for (label, window) in app.webview_windows() {
        if in_pass_through_scope(&label) {
            let _ = window.set_ignore_cursor_events(enabled);
        }
    }
}

/// 逐个设置窗口的指针忽略，**要么全成、要么全回滚**。
///
/// 原来只改 `main` 一盏，而且先把内存状态写好再调窗口 API：调用失败时 `?`
/// 直接返回，于是「SharedUi 说开着、窗口其实还可点、托盘和设置面板都没收到通知」。
/// 现在把窗口操作集中到这个可注入的函数里：失败时把已经改过的窗按 `previous`
/// 复原，内存状态由调用方在**全部成功之后**才写。
fn apply_cursor_ignore(
    labels: &[String],
    enabled: bool,
    previous: bool,
    mut set: impl FnMut(&str, bool) -> Result<(), String>,
) -> Result<(), String> {
    for (index, label) in labels.iter().enumerate() {
        if let Err(err) = set(label, enabled) {
            for rolled in labels.iter().take(index) {
                let _ = set(rolled, previous);
            }
            return Err(format!("切换点击穿透失败: {err}"));
        }
    }
    Ok(())
}

/// 切换点击穿透的核心逻辑。
///
/// 命令、托盘、全局快捷键三条入口都走它 —— 各写一遍的话，行为迟早会分叉。
/// 执行顺序是刻意的：**先窗口、后状态、最后反馈**，任何一步失败都不留半套状态。
fn set_pass_through_impl(app: &tauri::AppHandle, enabled: bool) -> Result<(), String> {
    let lang = current_lang(app);
    // 架构 §4.4 那条铁律在这里落地：没有退出通道就不许开启。降级要温和 ——
    // 快捷键被别的程序占了、托盘还在时仍然允许开启，只是通知 / 托盘 / 设置页
    // 都不能再教用户按一个按不出来的键。
    let escape = pass_through_escape(app);
    if enabled && escape == PassThroughEscape::None {
        return Err(lang::text(lang).pass_through_no_escape.to_string());
    }
    // 展示模式与穿透互斥。作用域上 stage 不在 `in_pass_through_scope` 里，退出按钮
    // 仍可点，但两件强状态叠在一起会互相踩：开启穿透会清 `menu`，而
    // 展示模式正拿着这个字段的 `stage_previous` 快照准备退出时恢复；用户按了
    // 穿透键也看不出任何变化（灯被大屏盖住了）。直接拒绝，比留半套状态好。
    if enabled && stage_on(app) {
        // 和展示模式那边一样，在**状态机拒绝点**发通知而不是在某一个入口发：
        // 托盘 / 全局快捷键 / 设置页三条路都汇到这里，快捷键那条没有面板可以
        // 显示错误，通知是它唯一的可见反馈。设置页会同时看到页内错误和这条
        // 通知 —— 页内那条是持久的，这条是立刻出现在桌面上的，不算重复。
        let t = lang::text(lang);
        alerts::send_message(app, t.stage_pass_through_blocked_title, t.stage_pass_through_blocked);
        return Err(t.stage_pass_through_blocked.to_string());
    }

    let windows = app.webview_windows();
    if !windows.contains_key("main") {
        return Err("找不到灯球窗口".to_string());
    }
    let labels = pass_through_labels(&windows.keys().cloned().collect::<Vec<_>>());
    let previous = pass_through_on(app);
    apply_cursor_ignore(&labels, enabled, previous, |label, on| {
        // label 来自 windows.keys()，必定存在
        windows[label]
            .set_ignore_cursor_events(on)
            .map_err(|err| err.to_string())
    })?;
    drop(windows);

    let (auto_off_at_ms, generation) = {
        let ui_state = app.state::<SharedUi>();
        let mut ui = ui_state.lock_or_recover();
        ui.pass_through = enabled;
        // 每次切换都 +1：旧的自动恢复定时器据此作废，不用去 abort 它。
        ui.pass_through_gen = ui.pass_through_gen.wrapping_add(1);
        let generation = ui.pass_through_gen;
        if enabled {
            // 只收**临时**放大态：圆环菜单是 UiFlags 里的瞬态，穿透后收不到指针，
            // 既关不掉、又会撑住一块放大的窗口（正方形 196×196）。用户存下来的
            // 外形 / 折叠设置一律不动（§3.15 第 3 条）。
            // 前端收到 TOGGLES_EVENT 后会同步收掉自己的 React 状态。
            ui.menu = None;
            // 截止时刻只在「开启这一刻」按设置算一次：之后用户改了档位也不该
            // 把正在跑的这轮改掉，否则「5 分钟后恢复」会突然变成 60 分钟。
            let minutes = current_settings(app).pass_through_auto_off_min;
            ui.pass_through_auto_off_at_ms = if minutes == 0 {
                0
            } else {
                now_unix_ms().saturating_add(u64::from(minutes) * 60_000)
            };
        } else {
            // 手动退出：清掉截止时刻，旧定时器到点也会因 generation 不符而啥都不做。
            ui.pass_through_auto_off_at_ms = 0;
        }
        (ui.pass_through_auto_off_at_ms, generation)
    };
    // 气泡高度、菜单形态都参与窗口几何，状态一变就得重算一遍。
    // **不重算的例外**：暂停角标 / 穿透角灯都是绝对定位、不占牌身宽度和点位，
    // 曾经按角标数加宽窗口会把整排灯珠推偏，别把它加回来。
    let settings = current_settings(app);
    let snapshot = current_snapshot(app);
    sync_layout(app, &settings, &snapshot, false);

    // 开启时发一条通知说明怎么退出。通知是**补充**不是保证：它可能被系统勿扰
    // 或没给权限静默丢掉（alerts.rs 明说不报错），真正常驻的是下面那条托盘项。
    if enabled {
        let shortcut = (escape == PassThroughEscape::Shortcut)
            .then(shortcuts::pass_through_label);
        alerts::send_message(
            app,
            lang::text(lang).pass_through_title,
            &lang::pass_through_body(lang, shortcut.as_deref()),
        );
    }

    // 托盘那一项在穿透开着时会写成「退出点击穿透 · ⌥⌘S」（没抢到快捷键时
    // 只写「退出点击穿透」）。三条入口都汇到这里，所以菜单只在这一处重建。
    tray::rebuild_menu(app, lang);

    let _ = app.emit(TOGGLES_EVENT, toggles(app));
    // 自动恢复定时器放在**最后**：只有前面每一步都成功、状态真值已写好才排它。
    // 截止时刻为 0 表示无限期，不排任务。
    if enabled && auto_off_at_ms > 0 {
        spawn_pass_through_auto_off(app.clone(), generation, auto_off_at_ms);
    }
    Ok(())
}

/// 到点自动退出穿透。
///
/// 三条不变式，缺一条都会误伤用户：
/// 1. **核对 generation** —— 用户中途手动关了、或又开了一次，旧任务立即作废；
///    这是「不用 abort 句柄」的关键，不会有多个定时器抢着关。
/// 2. **按截止时刻算剩余，不用固定 sleep** —— 笔记本睡一觉醒来，`sleep(5min)`
///    会把过期的事报到将来；用 deadline 减当前时间，醒来立刻到点。
/// 3. **走同一条 `set_pass_through_impl(false)`** —— 窗口 / 状态 / 托盘 / 通知 /
///    事件全部和手动退出走一条路，不会出现「状态说关了、窗口还在穿透」的半套。
///    它内部还会把 generation 再 +1、清掉截止时刻，正好让本任务成为「最后一次」。
fn spawn_pass_through_auto_off(app: tauri::AppHandle, generation: u64, deadline_ms: u64) {
    tauri::async_runtime::spawn(async move {
        let delay_ms = deadline_ms.saturating_sub(now_unix_ms());
        tokio::time::sleep(std::time::Duration::from_millis(delay_ms)).await;

        // 核对：仍开着 + 是排这个任务的那一轮 + 截止时刻没被改过。
        let due = {
            let ui_state = app.state::<SharedUi>();
            let ui = ui_state.lock_or_recover();
            ui.pass_through
                && ui.pass_through_gen == generation
                && ui.pass_through_auto_off_at_ms == deadline_ms
        };
        if due {
            let _ = set_pass_through_impl(&app, false);
        }
    });
}

/// 切换点击穿透。
///
/// 开启后**所有灯窗**忽略指针事件 —— 鼠标再也点不到、拖不动它们，只能靠托盘
/// 菜单或全局快捷键退出。所以开启时会发一条通知告诉用户怎么退出：
/// 一个没有逃生通道的穿透模式就是个陷阱。
#[tauri::command]
fn set_pass_through(app: tauri::AppHandle, enabled: bool) -> Result<bool, String> {
    set_pass_through_impl(&app, enabled)?;
    Ok(enabled)
}

/// 展示模式的核心逻辑。命令、托盘、全局快捷键、设置页（系统 / 演示）都走它。
///
/// 顺序沿用穿透那条「先窗口、后状态、最后反馈」：窗口没摆好就写状态的话，
/// 失败时会留下「托盘说开着、屏幕上什么都没有」的半套状态。
pub(crate) fn set_stage_impl(app: &tauri::AppHandle, enabled: bool) -> Result<(), String> {
    let lang = current_lang(app);
    // 一次性读完，窗口操作期间不持锁：present 会同步问显示器，而状态锁在
    // 热路径上也一直有人要（§ issue #4 的锁序教训）。
    let (active, pass_through, menu, previous) = {
        // `State` 是临时值，直接 `.lock()` 会 E0716（借用活得比它久）。
        let ui_state = app.state::<SharedUi>();
        let ui = ui_state.lock_or_recover();
        (
            ui.stage,
            ui.pass_through,
            ui.menu.clone(),
            ui.stage_previous.clone(),
        )
    };

    match stage::stage_plan(active, pass_through, enabled) {
        stage::StagePlan::Idempotent => {
            // 已开着时再按一次「进入」只把窗口叫回前台：不重置 since_ms，
            // 否则「离开这段时间」的起点会被一次误按抹掉。
            if active {
                stage::present(app, lang)?;
            }
            return Ok(());
        }
        stage::StagePlan::RefusePassThrough => {
            // 在状态机拒绝点发，而不是只给快捷键打日志：命令 / 托盘 / 快捷键 /
            // 设置页四条入口都汇到这里，其中后两条没有面板显示 Err。通知是系统
            // 级横幅，穿透状态下照样弹（穿透只让灯窗忽略指针，不影响通知中心），
            // 而且几秒后自己消失，不用收。文案和 Err 用同一份，不会说两套话。
            let t = lang::text(lang);
            alerts::send_message(app, t.stage_no_pass_through_title, t.stage_no_pass_through);
            return Err(t.stage_no_pass_through.to_string());
        }
        stage::StagePlan::Enter | stage::StagePlan::Exit => {}
    }

    if enabled {
        if let Err(err) = stage::present(app, lang) {
            // 窗口没摆成：把可能已经改过的尺寸 / 可见性收回去，状态一律不写。
            stage::dismiss(app);
            return Err(err);
        }
        let since = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|elapsed| elapsed.as_millis().min(u128::from(u64::MAX)) as u64)
            .unwrap_or(0);
        {
            let ui_state = app.state::<SharedUi>();
            let mut ui = ui_state.lock_or_recover();
            ui.stage = true;
            ui.stage_since_ms = since;
            ui.stage_previous = Some(stage::StagePrevious {
                pass_through,
                menu,
            });
            // 只收圆环：它会撑住一块放大的透明窗口，而展示模式期间没人去点它。
            // 审批气泡由 `approval_area` 归零，数据本身不删。
            ui.menu = None;
        }
    } else {
        // 先收窗口，再按快照恢复。恢复穿透时**不**再走 `set_pass_through_impl`：
        // 那条路会重建托盘、发事件、清 menu，把刚恢复的快照又洗掉一遍。
        stage::dismiss(app);
        let prev = previous.unwrap_or_default();
        {
            let ui_state = app.state::<SharedUi>();
            let mut ui = ui_state.lock_or_recover();
            ui.stage = false;
            ui.stage_since_ms = 0;
            ui.stage_previous = None;
            ui.pass_through = prev.pass_through;
            ui.menu = prev.menu;
        }
        // 按恢复后的穿透值对齐所有灯窗（幂等，且不发第二次事件）。
        sync_pass_through_windows(app);
    }

    // menu / 气泡都参与窗口几何，状态一变就得重算一遍。
    let settings = current_settings(app);
    let snapshot = current_snapshot(app);
    sync_layout(app, &settings, &snapshot, false);

    // 托盘那一项在展示模式开着时写成「退出展示模式 · ⌥⌘P」。四条入口都汇到
    // 这里，所以菜单只在这一处重建。
    tray::rebuild_menu(app, lang);
    let _ = app.emit(TOGGLES_EVENT, toggles(app));
    Ok(())
}

/// 切换展示模式。手动触发（设置页 / 托盘 / 全局快捷键），默认关、不自动、
/// 不写回设置、不阻止系统休眠 —— 见 `docs/architecture.md` §3.35.18。
#[tauri::command]
fn set_stage(app: tauri::AppHandle, enabled: bool) -> Result<bool, String> {
    set_stage_impl(&app, enabled)?;
    Ok(enabled)
}

/// 窗口无边框、不可关闭、不在任务栏显示，所以必须留一个显式的退出命令，
/// 供前端的 Cmd/Ctrl+Q 兜底（主入口是托盘菜单）。
#[tauri::command]
fn quit(app: tauri::AppHandle) {
    app.exit(0);
}

/// 卸载前给用户看的清单。**只读** —— 预览绝不创建目录、不动任何文件。
#[tauri::command]
fn uninstall_preview(app: tauri::AppHandle) -> Result<uninstall::UninstallPreview, String> {
    let autostart = app.autolaunch().is_enabled().unwrap_or(false);
    Ok(uninstall::preview(autostart))
}

/// 执行卸载：摘 hook → 关自启 → 删数据目录。
///
/// 不在这里退出：前端要先拿到报告把失败项显示出来，再调 `quit`。
#[tauri::command]
fn uninstall_app(app: tauri::AppHandle) -> Result<uninstall::UninstallReport, String> {
    let autostart = app.autolaunch().is_enabled().unwrap_or(false);
    Ok(uninstall::execute(&app, autostart))
}

/// 折叠 / 展开外形。
///
/// 三条路径都走它：灯上左键点击、灯上右键菜单、托盘菜单。写两份行为迟早分叉。
pub(crate) fn set_collapsed(app: &tauri::AppHandle, collapsed: bool) -> Result<Settings, String> {
    let current = current_settings(app);
    if current.collapsed == collapsed {
        // 没变就别写盘、别广播 —— 左键连点两下不该产生两次磁盘写入
        return Ok((*current).clone());
    }
    persist_settings(app, Settings { collapsed, ..(*current).clone() })
}

/// 灯上左键点击：折叠 ↔ 展开。前端靠 `signalhub://settings` 广播重画，
/// 这里把新设置返回去只是省掉一次多余的读取。
#[tauri::command]
fn toggle_collapsed(app: tauri::AppHandle) -> Result<Settings, String> {
    let collapsed = !current_settings(&app).collapsed;
    set_collapsed(&app, collapsed)
}

/// 「全部归位」：把散落在桌面各处的组灯摆回默认堆叠，并丢掉拖过的位置记忆。
///
/// 用户要的是「保持自由散落 + 只加一个归位入口」：默认摆放、自定义拖动、位置
/// 记忆一个都不改，只多一条「一键收拾」的路。入口有三处 —— 灯上右键的通用菜单
/// （`menu::show_general`）、灯珠 / 牌面右键的组菜单（`menu::show`，多灯下最顺手
/// 的那一个）和设置页「分组」页（`SettingsPanel`），都走下面这个共用实现，免得
/// 三条路的行为分叉。
///
/// 返回摆了几盏。**清记忆是无条件的**：点「全部归位」本身就是「丢掉我拖过的
/// 位置」这个明确意图，不该因为当下没有开着的组灯而变成空操作。尤其是「每组分灯
/// 但可见组超过 `MAX_LAMPS` 回落单灯」时 `lamp_specs` 为空，而设置页按钮仍在 ——
/// 早退会让它显示「已归位」却什么都没做，下次组数回落解除又照旧散回去。前端按
/// 返回值 0 给另一种回执（「已清空位置」），不谎称归了位。
#[tauri::command]
fn reset_lamp_positions(app: tauri::AppHandle) -> usize {
    reset_lamp_positions_impl(&app)
}

pub(crate) fn reset_lamp_positions_impl(app: &tauri::AppHandle) -> usize {
    let settings = current_settings(app);
    let snapshot = current_snapshot(app);
    // 顺序跟「第一次出现」完全一致：置顶在前、其余按紧急度（和前端渲染同一条
    // `lamp_specs`）。归位完从上往下读到的组，和刚切到多灯时看到的是同一串。
    // 尺寸也用同一份规格，见 `lamps::reset_positions` 的说明。空规格不早退：
    // 下面清记忆那一步仍要做完。
    let specs = lamp_specs(app, &settings, &snapshot);

    // 锁内只清记忆 + 取快照；落盘和动窗口都在锁外（`LampWindows::commit` 那条
    // 纪律）。磁盘也写空表：只清内存的话，用户归位后马上退出，`save_open_positions`
    // 会以旧文件为底把老坐标 merge 回去。
    let positions = {
        let state = app.state::<SharedLamps>();
        let mut lamps = state.lock().expect("lamps poisoned");
        lamps.clear_positions();
        lamps.positions_snapshot()
    };
    lamps::save_positions(&positions);

    lamps::reset_positions(app, &specs)
}

/// 打开 / 关闭某一盏灯上的圆环菜单。
///
/// 打开时窗口换成正方形（`config::menu_window_size`）—— 圆环画在灯牌外面，
/// 窗口不放大就会被 `overflow: hidden` 裁掉。关掉后自动缩回内容尺寸。
///
/// **为什么不用原生菜单**（`menu.rs` 那套）：圆环的形状、动效和「中心那颗灯珠」
/// 原生菜单都做不出来。原生菜单仍然留着（右键短按），两条入口各管一件事 ——
/// 右键短按是「这一组的操作」（改名 / 静音 / 隐藏 / 手动状态），右键按住半秒的
/// 圆环是「灯本身的动作」（收件箱 / 设置 / 暂停 / 退出）。
///
/// `window` 由 Tauri 注入，所以多灯下只有被长按的那一盏会变形，别的灯一动不动。
#[tauri::command]
fn set_lamp_menu(
    app: tauri::AppHandle,
    window: tauri::WebviewWindow,
    open: bool,
) -> Result<(), String> {
    {
        let ui_state = app.state::<SharedUi>();
        let mut ui = ui_state.lock_or_recover();
        if open {
            ui.menu = Some(window.label().to_string());
        } else if ui.menu.as_deref() == Some(window.label()) {
            // 只清自己那一条：另一盏灯的菜单不该被这个窗口关掉
            ui.menu = None;
        }
    }
    let settings = current_settings(&app);
    let snapshot = current_snapshot(&app);
    // 圆环菜单本身就会改变尺寸，增量判断够用，不必强制重设。
    sync_layout(&app, &settings, &snapshot, false);
    Ok(())
}

/// 静音 / 取消静音某一组。
///
/// 两条路径都走它：灯上右键菜单、通知上的「静音该组」按钮。和 `set_collapsed`
/// 一样 —— 同一件事有两条入口时，各写一遍行为迟早分叉。
pub(crate) fn set_group_muted(
    app: &tauri::AppHandle,
    group: &str,
    muted: bool,
) -> Result<Settings, String> {
    let settings = current_settings(app);
    let mut muted_groups = settings.muted_groups.clone();
    if muted {
        if !muted_groups.iter().any(|name| name == group) {
            muted_groups.push(group.to_string());
        }
    } else {
        muted_groups.retain(|name| name != group);
    }

    persist_settings(app, Settings { muted_groups, ..(*settings).clone() })
}

/// 清掉某一组的全部会话。
///
/// 这是「这个组的状态卡住了」的解药：上报方崩了、或者用户直接关掉了那个智能体会话、
/// 没发收尾事件时，灯会一直停在最后一个状态上，等 TTL 到期要好几分钟。清除是立刻的。
///
/// **入口只剩一个**：右键菜单里的「清除该组的状态」（`menu.rs::CLEAR`）。
/// 2026-11-10 之前牌右上角还有一枚悬停出现的 `×`（命令 `clear_group_state`），
/// 那枚撤了 —— 常驻窗口上的一枚 × 读起来是「关掉这块牌」，而它只清一个状态；
/// 何况那个角落现在是四角小灯 `tr` 的落点。命令也一并删掉，免得留下一个没人调的
/// 入口，日后被人当成「还有第二条路」。
///
/// 返回清掉了几个会话，供界面报数。
pub(crate) fn clear_group(app: &tauri::AppHandle, group: &str) -> usize {
    let store = app.state::<SharedStore>();
    let (removed, changed, snapshot) = {
        let mut guard = store.lock().expect("state store poisoned");
        let (removed, changed) = guard.clear_group(group, std::time::Instant::now());
        (removed, changed, guard.snapshot())
    };

    // 一个会话都没清掉就不推前端 —— 和 Store 各处「没变化不推」的规矩一致
    if changed {
        notify::push(app, &snapshot);
    }
    removed
}

/// 「推迟」按多久。写在一处：菜单文案里那个「15 分钟」要是和这里不一致，
/// 用户按下去就会觉得时间不对，而那种错没人会去 commit 里找。
pub(crate) const SNOOZE_MS: u64 = 15 * 60 * 1000;

/// 推迟该组 15 分钟；已经推迟过就取消（菜单里两面同一个 id，见 `menu::SNOOZE`）。
///
/// **只改展示**：会话、设置、统计、钩子、通知一概不碰 —— 理由见
/// [`crate::state::Store::snooze`] 的长注释。因此这里不走 `notify::push`（那条链
/// 会记一遍今日时长），只把新快照推给窗口。
pub(crate) fn toggle_snooze(app: &tauri::AppHandle, group: &str) {
    let store = app.state::<SharedStore>();
    let snapshot = {
        let mut guard = store.lock().expect("state store poisoned");
        let now = std::time::SystemTime::now();
        // 判据和菜单里那句文案是同一处（`snooze_until` 比 `now`），所以不会
        // 出现「写着取消推迟、点了却又推迟 15 分钟」。
        if guard.snooze_until(group).is_some_and(|until| until > now) {
            guard.clear_snooze(group);
        } else {
            // 把「按下那一刻的状态」一起记下来：它一变，这条推迟自己作废
            // （见 `state::Snooze`）。否则一组从「等批准」变成「出错了」还会被
            // 压着不闪，新的事实被一个旧动作藏起来。
            let state = guard.group_state(group);
            guard.snooze(group, state, now + std::time::Duration::from_millis(SNOOZE_MS));
        }
        guard.snapshot()
    };
    notify::push_ui(app, &snapshot);
}

/// 把已配置的转发各发一遍（设置 →「通知转发」里的「发送测试」）。
///
/// 复用**当前**快照，忽略 `when` / 组过滤 / 跃迁判据（见 `outbound::test_all`）——
/// 用户就是想现在验证一次「这条通路通不通」，等下一次真实跃迁可能等一整天。
/// 结果照常进 `OutboundLog`，前端和真实触发读的是同一份（`get_outbound_log`）。
///
/// 返回发了几条，界面据此说「已发出 2 条」还是「还没有配好的转发」。
#[tauri::command]
fn test_hooks(app: tauri::AppHandle) -> usize {
    let settings = current_settings(&app);
    let snapshot = current_snapshot(&app);
    outbound::test_all(
        &settings,
        &snapshot,
        current_lang(&app),
        app.state::<SharedOutbound>().inner(),
    )
}

/// 只测**其中一条**转发（设置页每条钩子自己的「测这条」）。
///
/// 和 `test_hooks` 的差别只在范围。存在的理由：配了五条钩子的人想验证刚改的
/// 那一条，而「发送测试」会把五条全发一遍 —— 团队群里就收到五条测试消息。
///
/// 返回 0 表示这条没填目标或下标越界（界面据此说一句），1 表示发出去了。
#[tauri::command]
fn test_hook(app: tauri::AppHandle, index: usize) -> usize {
    let settings = current_settings(&app);
    let snapshot = current_snapshot(&app);
    outbound::test_one(
        &settings,
        &snapshot,
        current_lang(&app),
        app.state::<SharedOutbound>().inner(),
        index,
    )
}

/// 四个全局快捷键现在的处境（设置 →「系统」页那几行）。
///
/// 注册失败（多半是被别的程序占了）时界面必须**明说哪一个没生效** —— 一个按了
/// 没反应的键，用户只会以为是 SignalHub 坏了。
#[tauri::command]
fn get_shortcuts(
    status: tauri::State<'_, shortcuts::SharedShortcuts>,
) -> Vec<shortcuts::ShortcutStatus> {
    status.lock().expect("shortcut status poisoned").clone()
}

/// 现在有几条审批在等（灯上那个气泡读它）。
///
/// 和 HTTP 的 `GET /v1/approvals` 是同一个函数 —— 那个接口是给脚本的（也是这个
/// 功能唯一能被端到端验证的入口），灯走 IPC，因为前端手上没有 token。
#[tauri::command]
fn get_approvals(
    registry: tauri::State<'_, approvals::SharedApprovals>,
) -> Vec<approvals::PendingView> {
    registry.list()
}

/// 替用户点一下「允许 / 拒绝」。
///
/// **「看不全不给放行」在登记表里挡着**（`Registry::decide`），所以这个命令只是把
/// 失败翻译成一句人话；界面上那个按钮本来也不会画出来。
///
/// `reason` / `custom` 只在拒绝时有意义（`docs/plan-approval.md` A2）：
/// `reason` 是预设键（`unsafe` / `safer` / `explain` / `custom`），`custom` 是
/// 用户自己写的那句话。认不出来的键一律当默认 —— 拒绝不能因为参数写错而失效。
#[tauri::command]
fn decide_approval(
    registry: tauri::State<'_, approvals::SharedApprovals>,
    id: String,
    decision: String,
    reason: Option<String>,
    custom: Option<String>,
) -> Result<(), String> {
    let decision = match decision.as_str() {
        "allow" => approvals::Decision::Allow,
        "deny" => approvals::Decision::Deny(approvals::DenyReason::parse(
            reason.as_deref(),
            custom,
        )),
        other => return Err(format!("decision 只能是 allow 或 deny，收到 {other:?}")),
    };
    match registry.decide(&id, decision, "lamp") {
        approvals::Decided::Done => Ok(()),
        approvals::Decided::NotFound => Err("没有这一条了（多半是刚超时）".to_string()),
        approvals::Decided::NotAllowable => {
            Err("这条在灯上看不全，只能拒绝 —— 要放行请回终端里看".to_string())
        }
    }
}

/// 审批记录（设置 → 历史页读它，见 `docs/plan-approval.md` A1）。
///
/// 直接读盘而不是从内存里取：那份文件才是「跨重启」的那一份，而读它是低频动作
/// （只在打开那一页时）。读不出来就当空 —— 历史坏了不该挡住别的。
///
/// 不给 `since_ms` 就是**最近若干条**（只读最近两个文件，够列表翻的）；给了就
/// 读整个保留期，给「本周洞察」按工具聚合用。两种读法共用一套落盘格式。
#[tauri::command]
fn get_approval_history(
    limit: Option<usize>,
    since_ms: Option<u64>,
) -> Result<Vec<approval_log::Record>, String> {
    match since_ms {
        // 洞察用的这条要区分「读不到」和「没有记录」：前者让前端显示错误态。
        Some(since) => approval_log::since(since, limit.unwrap_or(2000).min(5000))
            .map_err(|err| err.to_string()),
        None => Ok(approval_log::recent(limit.unwrap_or(100).min(500))),
    }
}

/// 某时刻之后的事件流水（收件箱摘要 v2、历史页「本周洞察」读它）。
///
/// `since_ms` 是**前端给的墙上时钟**：Rust 不知道本地时区（和 `stats.rs` 同一个
/// 取舍），而「今天零点」「上次打开收件箱的时刻」都只有前端说得准。上限是硬的 ——
/// 常驻应用攒一天的事件可以有几千条，IPC 不该一次搬一座山；界面如实说明这个
/// 上限，并在真的截断时把「数字可能偏小」说出来，而不是把截断后的数据当全量。
#[tauri::command]
fn get_events(since_ms: u64, limit: Option<usize>) -> Result<Vec<events::Event>, String> {
    events::since(since_ms, limit.unwrap_or(2000).min(5000)).map_err(|err| err.to_string())
}

/// 收件箱里「跑完叫我」。`label` 是那一行的显示名，通知里要能认出是哪个任务。
///
/// 订阅只活在内存里、触发即移除（见 `watches.rs`）：它盯的是这一次运行，
/// 不是一条要跨重启保留的偏好。
#[tauri::command]
fn watch_session(
    watches: tauri::State<'_, watches::Watches>,
    session: String,
    label: String,
) -> Vec<String> {
    watches.add(session, label);
    watches.ids()
}

#[tauri::command]
fn unwatch_session(
    watches: tauri::State<'_, watches::Watches>,
    session: String,
) -> Vec<String> {
    let _ = watches.remove(&session);
    watches.ids()
}

#[tauri::command]
fn get_watches(watches: tauri::State<'_, watches::Watches>) -> Vec<String> {
    watches.ids()
}

/// 清掉某一个会话（设置 →「状态」页每一行末尾的 `×`）。
///
/// 粒度比 [`clear_group`] 细一档：一组里跑着三个会话、卡住一个的时候，
/// 不必把其它两个也清掉。HTTP 的 `DELETE /v1/sessions/{id}` 用的是同一个
/// `Store::remove_session`。
///
/// 清一个不存在的会话**静默幂等**（返回 `false`，不报错）—— HTTP 那条已经在依赖
/// 这个语义，两条入口不该有两种脾气。
#[tauri::command]
fn clear_session(app: tauri::AppHandle, session: String) -> bool {
    let store = app.state::<SharedStore>();
    let (removed, changed, snapshot) = {
        let mut guard = store.lock().expect("state store poisoned");
        let (removed, changed) = guard.remove_session(&session, std::time::Instant::now());
        (removed, changed, guard.snapshot())
    };
    if changed {
        notify::push(&app, &snapshot);
    }
    // 会话没了，挂在它名下的审批也不再作数（和 HTTP 的 DELETE 走的是同一个判断，
    // 见 `server::drop_session`）。**不清整个登记表**：别的会话还在等。
    app.state::<approvals::SharedApprovals>()
        .forget_session(&session);
    removed
}

/// 清掉当前所有会话（设置 →「会话」→「清空全部」）。
///
/// 和 [`clear_session`] 走同一个 `Store::remove_session`，所以 TTL、宽限期、
/// 快照重算、通知推送、审批登记表的清理全都一致 —— 这里只是按当前会话列表
/// 逐条调用。清掉的是**上报中的会话**，不是设置里的分组偏好、隐藏/静音名单
/// 或留言；智能体下一次上报会照常回来。
#[tauri::command]
fn clear_all_sessions(app: tauri::AppHandle) -> usize {
    let store = app.state::<SharedStore>();
    let (sessions, removed, snapshot) = {
        let mut guard = store.lock().expect("state store poisoned");
        let now = Instant::now();
        let sessions: Vec<String> = guard
            .snapshot()
            .all_sessions()
            .map(|session| session.id.clone())
            .collect();
        let mut removed = 0;
        for session in &sessions {
            let (was_removed, _) = guard.remove_session(session, now);
            if was_removed {
                removed += 1;
            }
        }
        (sessions, removed, guard.snapshot())
    };
    if !sessions.is_empty() {
        notify::push(&app, &snapshot);
    }
    let approvals = app.state::<approvals::SharedApprovals>();
    for session in &sessions {
        approvals.forget_session(session);
    }
    removed
}

/// 在文件管理器里打开某个会话的工作目录（设置 →「会话」行尾的目录按钮）。
///
/// 路径来自上报数据，不能假设它还存在：目录被移走、或者会话来自另一台机器
/// （前端会藏起这个按钮，但命令本身仍要挡住）时给出一句人话，而不是让系统
/// 弹一个「找不到路径」。
#[tauri::command]
fn open_session_dir(path: String) -> Result<(), String> {
    let path = Path::new(path.trim());
    if path.as_os_str().is_empty() {
        return Err("这个会话没有上报工作目录".to_string());
    }
    if !path.is_dir() {
        return Err(format!("工作目录不在了：{}", path.display()));
    }
    open::reveal(&path.to_string_lossy()).map_err(|err| format!("打开失败: {err}"))
}

/// 最近上报过的消息，从旧到新。前端要倒序显示就自己 reverse。
#[tauri::command]
fn get_messages(store: tauri::State<'_, SharedStore>) -> Vec<state::MessageEntry> {
    store.lock().expect("state store poisoned").messages()
}

/// 最近几次出站钩子的执行结果，从旧到新。
///
/// 界面按**目标**（网址或命令）去对应钩子，不按下标 —— 钩子列表可以增删排序，
/// 下标会错位，于是会显示成「另一条钩子的结果」，比不显示更糟。
#[tauri::command]
fn get_outbound_log(log: tauri::State<'_, SharedOutbound>) -> Vec<outbound::Attempt> {
    log.lock()
        .expect("outbound log poisoned")
        .iter()
        .cloned()
        .collect()
}

/// 系统通知权限的当前状态（`granted` / `denied` / `prompt` / `unknown` /
/// `unavailable`）。
///
/// 界面上要能回答「通知到底通没通」—— 没权限时通知是静默丢弃的，不弹也不报错，
/// 光看界面和日志都查不出来（见 `alerts::permission_state`）。
///
/// **Windows 上 `unavailable` 优先**：插件的 `permission_state()` 在 Windows 恒返回
/// `Granted`（那里没有 macOS 那种授权弹窗），所以「已允许」根本不能证明 Toast 发得
/// 出去。AUMID 没注册成功时要如实说没注册，否则 portable 版会一直显示「已允许」
/// 却一条都不弹（issue #25）。
#[tauri::command]
fn get_notify_permission(app: tauri::AppHandle) -> &'static str {
    if win_toast::failed(&app) {
        return "unavailable";
    }
    alerts::permission_state(&app)
}

/// Windows 通知身份的注册结果：`ok` / `n/a`（非 Windows）/ 具体错误。
#[tauri::command]
fn get_notify_backend(app: tauri::AppHandle) -> String {
    app.state::<win_toast::ToastBackend>()
        .error()
        .unwrap_or_else(|| {
            if cfg!(windows) {
                "ok".to_string()
            } else {
                "n/a".to_string()
            }
        })
}

/// 设置页的「重新注册」按钮。`ok` 之外一律是能直接贴进 issue 的失败原因。
#[tauri::command]
fn ensure_notify_backend(app: tauri::AppHandle) -> String {
    win_toast::retry(&app)
}

/// 主动要一次通知权限，返回要过之后的状态。
#[tauri::command]
fn request_notify_permission(app: tauri::AppHandle) -> &'static str {
    alerts::request_permission(&app)
}

/// 发一条测试通知，并把发完之后的权限状态回给界面。
///
/// 为什么要有这一条：没权限时 `builder.show()` 是**静默失败**的 —— 不弹、不响、
/// 也不报错（见 `alerts::permission_state`）。用户点完按钮什么都没发生，界面必须
/// 能说清「是系统没放行，还是系统专注模式拦了」。所以这里走的是和真实告警同一个
/// 出口（`send_timer`，跟着 `Settings::sound` 带提示音），并回报权限；标题正文由界面
/// 给，好跟着界面语言走。它不改任何状态，也不记进统计。
///
/// **「已发出」不等于「已显示」**：我们注册了动作按钮，插件因此走 `show_tracked`
/// 的后台线程，那条路径把底层 `show()` 的错误吞掉了，返回值一律是成功。Windows
/// 上尤其如此 —— 能不能弹取决于 AUMID 有没有注册好，界面文案不能替系统打包票。
#[tauri::command]
fn test_notification(app: tauri::AppHandle, title: String, body: String) -> String {
    let sound = current_settings(&app).sound;
    alerts::send_timer(&app, &title, &body, sound);
    alerts::permission_state(&app).to_string()
}

/// 一个智能体在这台机器上的状态。
#[derive(serde::Serialize)]
struct AgentStatus {
    /// CLI 里用的名字（`claude-code`）
    ///
    /// `String` 而不是 `&'static str`：自定义预设（`~/.signalhub/agents.json`）
    /// 的名字是运行期读进来的。
    id: String,
    /// 显示名（`Claude Code`）
    name: String,
    /// 这台机器上有没有它
    detected: bool,
    /// 我们有没有给它装过 hook
    installed: bool,
    /// 配置文件路径，界面上显示用
    config: String,
    /// 配置里**实际写着**的那条命令（不是我们现在会写的那条）。
    /// `None` = 没装，或者那个文件读不出来 / 认不出我们的 handler。
    command: Option<String>,
    /// 那条命令的程序现在还解析得到吗。
    ///
    /// **`installed && !command_ok` 就是一次静默失效的接入** —— 智能体不报错
    /// （它只是执行了一个不存在的程序，然后照常继续），灯也不亮。这是「装了却没
    /// 反应」里最值得主动指出的一种，所以把它算在服务端、摆到界面上。
    command_ok: bool,
    /// 装的是不是**旧版本**写的。
    ///
    /// **`installed && stale`** = 升级后没重装：功能还在，行为停在旧版本 ——
    /// 典型是 Claude Code 的 `SIGNALHUB_PID="$PPID"` 前缀（0.3.2 起才有），
    /// 没重装的人界面上看到「已接入」，灯却回到「沉默」而不是「空闲」。
    /// 和 `command_ok`（程序还跑不跑得起来）是两个不同的问题，所以分开报。
    ///
    /// 判据按接入方式分两套：命令式比「配置里那条命令 vs 当前会写的那条」；
    /// 插件式比「源码里的格式版本 vs 这一版的模板版本」（插件没有一条可比的命令）。
    stale: bool,
    /// 装进去的是 **HTTP 式**（`Some(true)`）还是命令式（`Some(false)`）。
    /// `None` = 没装。
    ///
    /// 两种模式写进同一个配置，界面必须说得出「你在跑哪条路」—— 否则用户看到
    /// 「已接入」却不知道自己改不改 PATH 有没有关系。
    http: Option<bool>,
    /// 这条是用户在 `~/.signalhub/agents.json` 里自己写的。
    ///
    /// 界面据此加一枚「自定义」标记，并**不给它 HTTP / 审批那两个按钮** ——
    /// 那两条建立在「这一家的文档写清了它能回什么」之上，自定义的那一家没人验证过。
    custom: bool,
}

/// 扫一遍机器上有哪些智能体、我们接入了哪些。
///
/// 检测只是给界面排个序，**不决定能不能装** —— 没检测到的也照样能一键接入，
/// 因为「检测」看的是痕迹（配置目录、PATH 上的命令），而痕迹可能因为路径变化、
/// 便携安装等原因对不上。宁可让用户看到一个「没检测到」但其实装得了的条目，
/// 也不要因为判错而把路堵死。
#[tauri::command]
fn detect_agents() -> Vec<AgentStatus> {
    let builtin = hooks::ALL_NAMES
        .iter()
        .filter_map(|id| hooks::Preset::parse(id).ok());
    // 自定义预设排在后面：它们多半是长尾里的一家，不该把常见的那几家挤下去。
    // **一条写错不影响别的** —— `agents::load` 是部分成功的（见那个模块的说明）。
    let custom = agents::load()
        .agents
        .into_iter()
        .map(hooks::Preset::Custom);

    builtin.chain(custom).map(|preset| status_of(&preset)).collect()
}

fn status_of(preset: &hooks::Preset) -> AgentStatus {
    // `installed_command` 要读一次配置文件，所以只算一次
    let command = hooks::preset_installed_command(preset);
    let command_ok = command.as_deref().is_some_and(hooks::command_resolves);
    // **HTTP 式没有命令可解析**，所以 `command_ok` 在那种情况下无意义 ——
    // 界面按 `http` 那个字段改口（见 `SettingsPanel` 的 `agentTryHint`）。
    let http = hooks::preset_installed_http(preset);
    let installed = hooks::preset_installed(preset);
    // 装的是不是**旧版本**写的（判据和 `diagnose` 共用一份，见
    // `hooks::installed_is_stale`）。
    let stale = hooks::preset_installed_is_stale(preset);
    AgentStatus {
        id: preset.id().to_string(),
        name: preset.name().to_string(),
        detected: hooks::preset_detect(preset),
        installed,
        config: preset
            .config_path()
            .map(|path| path.to_string_lossy().into_owned())
            .unwrap_or_default(),
        command,
        command_ok,
        stale,
        http,
        custom: preset.is_custom(),
    }
}

/// 最近的 hook 调用记录，**最新的在后**。
///
/// 直接读那个文件的尾巴，不解析成结构体：它本来就是给人看的（`append_hook_log`
/// 写的是定宽的人类可读行），解析一遍只会多出一处会跟格式漂移的地方 —— 而格式
/// 一漂，界面上就会安静地少几行，比不显示更糟。文件本身有 512KB 的轮转上限。
#[tauri::command]
fn get_hook_log(limit: usize) -> Vec<String> {
    /// 一次最多给这么多行：这个文件是给人扫一眼的，不是拿来做分析的
    const MAX_LINES: usize = 200;

    let Ok(path) = config::hook_log_path() else {
        return Vec::new();
    };
    let Ok(text) = std::fs::read_to_string(path) else {
        // 一次都没跑过 hook 时文件还不存在 —— 那是正常状态，不是错误
        return Vec::new();
    };
    let mut lines: Vec<String> = text
        .lines()
        .rev()
        .take(limit.min(MAX_LINES))
        // **界面上的日志也要脱敏**：这一页的文本会被选中复制进 issue，而日志里
        // 记着出站钩子的完整 URL（推送服务的密钥就在查询串上）。和「一键诊断」
        // 用同一份规则 —— 那是另一条复制出去的路，规则不该有两份（issue #15）。
        .map(crate::diagnose::redact)
        .collect();
    lines.reverse();
    lines
}

/// 每个信号源「最近一次上报」的凭证。
///
/// 接入页靠它回答那个真正的问题：**它到底有没有在报**。以前能说的只有「配置文件里
/// 写着我们的命令」，而那只说明我们写过了 —— 「装了却没反应」的接入看起来一模一样
/// （见 `receipts.rs`）。
#[tauri::command]
fn agent_receipts(receipts: tauri::State<'_, SharedReceipts>) -> Vec<receipts::ReceiptView> {
    receipts.view()
}

/// 一键诊断：一段可复制的排查文本（见 `diagnose.rs`）。
///
/// `agent` 给 `Some` 时只写那一个 —— 用户问「opencode 怎么接不上」时，他最想看到
/// 的就是那一段，而不是八个智能体一起。
#[tauri::command]
fn diagnose(
    app: tauri::AppHandle,
    receipts: tauri::State<'_, SharedReceipts>,
    agent: Option<String>,
) -> Result<String, String> {
    let filter = agent
        .map(|name| hooks::Agent::parse(&name))
        .transpose()?;
    let mut out = diagnose::text(&receipts, filter);
    // 通知那一段挂在报告末尾：CLI 也调 `diagnose::text`，但它没有 AppHandle，
    // 不该为了 app 独有的一条状态去改那个共享模块的函数签名。
    out.push_str(&format!("\n== 通知 ==\n{}\n", win_toast::status_line(&app)));
    Ok(out)
}

/// 一次接入 / 卸载改了什么。
///
/// **返回结构而不是一句拼好的话**：文案要分语言，而 Rust 只负责干活（见 lang.rs）。
#[derive(serde::Serialize)]
struct HookChange {
    added: Vec<String>,
    updated: Vec<String>,
    already: Vec<String>,
    removed_handlers: usize,
    config: String,
    backup: Option<String>,
    /// 插件式接入（`hooks::InstallKind::PluginFile`）写下的那个文件。
    ///
    /// 界面据此改口成「已写入 <路径>」：JSON 类是「新增 N 个事件」，而插件类没有
    /// 事件清单这回事，说「新增 1 个事件」对不上用户能去 `cat` 的那个东西。
    plugin: Option<String>,
}

impl From<hooks::Report> for HookChange {
    fn from(report: hooks::Report) -> Self {
        Self {
            added: report.added,
            updated: report.updated,
            already: report.already,
            removed_handlers: report.removed_handlers,
            config: report.path.to_string_lossy().into_owned(),
            backup: report
                .backup
                .map(|path| path.to_string_lossy().into_owned()),
            plugin: report
                .plugin
                .map(|path| path.to_string_lossy().into_owned()),
        }
    }
}

/// 给一个智能体装 hook。
///
/// 与 CLI 的 `install hooks <agent>` **走同一段逻辑**（`hooks::install_preset`）——
/// 界面和命令行两条入口共用实现，行为不会分叉。`agent` 既可以是内置的名字，
/// 也可以是 `~/.signalhub/agents.json` 里自己加的那一条。
///
/// 「从灯上审批」开着时，Claude Code 的 `PermissionRequest` 会被一起写上（见
/// `hooks::install_keeping_approval`）—— 否则「先开开关、后接入」这条顺序会得到
/// 一个「已接入、开关也开着、气泡却永远不出现」的状态。
#[tauri::command]
fn install_agent_hooks(agent: String) -> Result<HookChange, String> {
    hooks::install_preset(&hooks::Preset::parse(&agent)?, false).map(HookChange::from)
}

/// 用 **HTTP 方式**接入（目前只有 Claude Code 支持）。
///
/// 和上面那个分开，而不是加一个「模式」参数：**用户点的是一件事，不是一个选项**。
/// 界面上它是「改用 HTTP 方式」这一句，对应的就是这条命令；而参数化的接口会让人
/// 以为还有第三种组合。
///
/// 端口取**此刻**服务真正在用的那个（`config::read_port`）。拿不到就说明应用还没
/// 起来 —— 那时写进去的 URL 一定是错的，宁可失败也不要留一条打不通的 hook。
///
/// 端口在 **Rust 这边读**，不从界面上传：界面上那个值是打开设置面板时取的，
/// 中途端口可能已经变了（原来那个被占用），而写进用户配置文件的东西不该来自
/// 一份可能过期的快照。
#[tauri::command]
fn install_agent_http_hooks(agent: String) -> Result<HookChange, String> {
    let port = config::read_port()
        .map_err(|err| format!("读不到上报服务的端口（应用还没跑起来？）: {err}"))?;
    // `Some(port)`：上报走 HTTP，审批那条仍是命令式（见 `install_keeping_approval`）
    hooks::install_keeping_approval(hooks::Agent::parse(&agent)?, Some(port), false)
        .map(HookChange::from)
}

/// 「接入」页里那一节：这台机器上做得到的采集器。
#[tauri::command]
fn list_collectors(app: tauri::AppHandle) -> Vec<collect::CollectorView> {
    let settings = current_settings(&app);
    collect::views(current_lang(&app), &settings)
}

/// 打开 / 关掉一条采集器。
///
/// 只改设置：采集线程一直在跑，每一跳自己看开关（见 `collect.rs`）。所以这里
/// 没有「重启线程」这一步，也就没有「线程重启失败但开关已经翻过去了」这种状态。
#[tauri::command]
fn set_collector(app: tauri::AppHandle, id: String, on: bool) -> Result<(), String> {
    let collector = collect::find(&id).ok_or_else(|| format!("认不出这条采集器：{id}"))?;
    let mut settings = (*current_settings(&app)).clone();
    match collector {
        collect::Collector::Meeting => settings.collect_meeting = on,
        collect::Collector::Backup => settings.collect_backup = on,
    }
    persist_settings(&app, settings).map(|_| ())
}

/// 「多机」页：每台对端最近一次拉取的结果。
///
/// **只读**：轮询线程是唯一写入方（见 `remote.rs`）。这里不给前端「改健康状态」的
/// 能力 —— 那个值是事实，不是设置。
#[tauri::command]
fn list_machines(machines: tauri::State<'_, SharedMachines>) -> Vec<remote::Health> {
    machines
        .lock()
        .expect("registry poisoned")
        .values()
        .cloned()
        .collect()
}

/// 「测试连接」：立刻拉一次，就地显示结果。
///
/// 地址和 token 由界面传进来（而不是从设置里读）：用户点测试时那一行**可能还没
/// 保存**，读设置会测到一个刚被改掉的旧值 —— 而「点了测试，结果测的是别的地址」
/// 是这个交互里最坏的一种表现。
#[tauri::command]
async fn probe_machine(id: String, url: String, token: String) -> remote::Health {
    // 拉取是阻塞的（`ureq`），扔进 async 命令里必须挪到阻塞线程池，否则会占着
    // 一个 worker 直到超时（最长 3 秒）—— 那期间这条 IPC 之外的命令也排队。
    tauri::async_runtime::spawn_blocking(move || {
        remote::probe(&config::Machine {
            id,
            url,
            token,
            enabled: true,
        })
    })
    .await
    .unwrap_or_else(|err| remote::Health {
        id: String::new(),
        ok: false,
        last_ok_ms: 0,
        latency_ms: 0,
        error: Some(format!("测试没能跑起来：{err}")),
        sessions: 0,
    })
}

/// 完成回执的拉取。数据源是事件流水（只读）+ 已读水位（只读），所以这里也是
/// 纯读：点开收件箱时前端另调 `ack_finished` 推进水位，再拉一次刷新。
#[tauri::command]
fn get_finished(settings: tauri::State<'_, SharedSettings>) -> Result<finished::FinishedState, String> {
    let (enabled, ttl_hours) = {
        let guard = settings.lock_or_recover();
        (guard.finished_mark, guard.finished_ttl_hours)
    };
    finished::state(enabled, ttl_hours)
}

/// 点开收件箱 / 用户明确点「知道了」时推进已读水位。
#[tauri::command]
fn ack_finished() -> Result<u64, String> {
    finished::ack()
}

/// 「Call Me」页的初始 / 对账拉取。**只读**：轮询线程是唯一写入方（见 `callme.rs`）。
#[tauri::command]
fn get_callme(state: tauri::State<'_, callme::SharedCallMe>) -> callme::CallMeState {
    state.lock().expect("callme state poisoned").clone()
}

/// 「测试连接」：地址和 token 由界面传进来（可能还没保存），理由同 `probe_machine`。
#[tauri::command]
async fn callme_probe(url: String, token: String) -> callme::Probe {
    tauri::async_runtime::spawn_blocking(move || callme::probe(&url, &token))
        .await
        .unwrap_or_else(|err| callme::Probe {
            ok: false,
            error: Some(format!("测试没能跑起来：{err}")),
            ..callme::Probe::default()
        })
}

/// 新建一条来源链接。同样用界面上的地址 / token（可能还没保存）——
/// 「点了新建，结果建到了另一个服务器上」是这个交互里最坏的表现。
#[tauri::command]
async fn callme_add_source(
    url: String,
    token: String,
    label: String,
    note: Option<String>,
) -> Result<callme::SourceView, String> {
    tauri::async_runtime::spawn_blocking(move || {
        callme::add_source(&url, &token, &label, note.as_deref())
    })
    .await
    .map_err(|err| format!("调用没能跑起来：{err}"))?
}

#[tauri::command]
async fn callme_revoke_source(url: String, token: String, id: String) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || callme::revoke_source(&url, &token, &id))
        .await
        .map_err(|err| format!("调用没能跑起来：{err}"))?
}

/// 来源管理的三个动作。和 `add_source` / `revoke_source` 一样用界面当前的
/// 地址 / token（可能还没保存），避免「改到了另一台服务器上」。
#[tauri::command]
async fn callme_rename_source(
    url: String,
    token: String,
    id: String,
    label: String,
) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        callme::rename_source(&url, &token, &id, &label)
    })
    .await
    .map_err(|err| format!("调用没能跑起来：{err}"))?
}

#[tauri::command]
async fn callme_delete_source(url: String, token: String, id: String) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || callme::delete_source(&url, &token, &id))
        .await
        .map_err(|err| format!("调用没能跑起来：{err}"))?
}

#[tauri::command]
async fn callme_restore_source(url: String, token: String, id: String) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || callme::restore_source(&url, &token, &id))
        .await
        .map_err(|err| format!("调用没能跑起来：{err}"))?
}

/// 彻底删除一条已收到的留言：服务端抹掉原文后，立刻把它从本机缓存移除并广播。
/// 地址 / token 取当前设置（留言页不编辑连接信息，和聊天室命令同一套取法）。
#[tauri::command]
async fn callme_delete_message(
    app: tauri::AppHandle,
    state: tauri::State<'_, callme::SharedCallMe>,
    seq: u64,
) -> Result<(), String> {
    let config = current_settings(&app).callme.clone();
    tauri::async_runtime::spawn_blocking(move || {
        callme::delete_message(&config.url, &config.token, seq)
    })
    .await
    .map_err(|err| format!("删除留言失败：{err}"))??;
    {
        let mut current = state.lock().expect("callme state poisoned");
        current.messages.retain(|message| message.seq != seq);
    }
    let snapshot = state.lock().expect("callme state poisoned").clone();
    let _ = app.emit(callme::CALLME_EVENT, snapshot);
    relayout_for_mail(&app);
    Ok(())
}

/// 本机 Call Me 服务的状态。只监听回环地址；公网部署仍走 `server/` 独立服务。
#[tauri::command]
fn callme_local_status(
    local: tauri::State<'_, callme_local::SharedLocal>,
) -> callme_local::LocalStatus {
    callme_local::status(&local)
}

/// 启动本机服务并返回界面需要填写的地址与 token。tokio 任务随应用退出而结束。
#[tauri::command]
async fn callme_local_start(
    local: tauri::State<'_, callme_local::SharedLocal>,
    port: u16,
) -> Result<callme_local::LocalStatus, String> {
    callme_local::start(local.inner().clone(), port).await
}

#[tauri::command]
fn callme_local_stop(
    local: tauri::State<'_, callme_local::SharedLocal>,
) -> callme_local::LocalStatus {
    callme_local::stop(&local)
}

/// 收件箱面板里一键启用本机服务之后立刻拉一拍：不然要等轮询线程睡完
/// `poll_ms`（默认 15 秒）才刷新，按钮点下去像没生效。和轮询线程共用
/// `callme::poll_cycle`，广播 / 灯上重算 / 通知都不会漏。
#[tauri::command]
async fn callme_poll_now(app: tauri::AppHandle) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        let settings = app.state::<SharedSettings>().inner().clone();
        let state = app.state::<callme::SharedCallMe>().inner().clone();
        let rooms = app.state::<rooms::SharedRooms>().inner().clone();
        callme::poll_cycle(&app, &settings, &state, &rooms);
    })
    .await
    .map_err(|err| format!("立刻拉取 Call Me 失败：{err}"))
}

/// 标记某个来源读到第几条。写本地文件，**不回写服务器**（见 `callme.rs` 文件头）。
#[tauri::command]
fn callme_mark_read(
    app: tauri::AppHandle,
    state: tauri::State<'_, callme::SharedCallMe>,
    source_id: String,
    seq: u64,
) -> Result<(), String> {
    callme::mark_read(&state, &source_id, seq)?;
    let snapshot = state.lock().expect("callme state poisoned").clone();
    let _ = app.emit(callme::CALLME_EVENT, snapshot);
    // 读完最后一条，灯上那格「信」就该消失 —— 而窗口尺寸不会自己缩回去。
    relayout_for_mail(&app);
    Ok(())
}

/// 聊天室整份快照（房间列表、最近发言、每个房间读到哪）。和 `get_callme` 同一个形状。
#[tauri::command]
fn get_rooms(state: tauri::State<'_, rooms::SharedRooms>) -> rooms::RoomsState {
    state.lock().expect("rooms state poisoned").clone()
}

/// 拉某个房间的一页线程：`before` 缺省取最近一页，给了就是比它早的最近一页
/// （界面上滑加载老历史）。缓存里只有跨房间的最近 600 条，不一定覆盖这间房的全部。
#[tauri::command]
async fn get_room_messages(
    app: tauri::AppHandle,
    room: String,
    before: Option<u64>,
) -> Result<rooms::ThreadPage, String> {
    let config = current_settings(&app).callme.clone();
    tauri::async_runtime::spawn_blocking(move || rooms::room_messages(&config, &room, before))
        .await
        .map_err(|err| format!("读取房间失败：{err}"))?
}

/// 以用户身份往房间说一句（作者固定为 `human`，智能体回话时 `@human` 就是叫你）。
/// 发成功后立刻广播本机缓存 —— 不用等下一拍轮询界面才看到刚说的话。
#[tauri::command]
async fn rooms_send_message(
    app: tauri::AppHandle,
    state: tauri::State<'_, rooms::SharedRooms>,
    room: String,
    text: String,
) -> Result<rooms::RoomMessage, String> {
    let config = current_settings(&app).callme.clone();
    let shared = state.inner().clone();
    let message = tauri::async_runtime::spawn_blocking(move || {
        rooms::send_message(&config, &shared, &room, &text)
    })
    .await
    .map_err(|err| format!("发送消息失败：{err}"))??;
    let snapshot = state.lock().expect("rooms state poisoned").clone();
    let _ = app.emit(rooms::ROOMS_EVENT, snapshot);
    Ok(message)
}

/// 撤回自己（`human`，旧消息作者可能是 `you`）的一条发言：服务端清空正文并留
/// 占位，本机缓存同步改掉后广播。`author` 由界面传那条消息的真实作者，服务端
/// 要求请求里的作者与消息一致。`seq` 不变，所以线程滚动、已读游标和分页位置
/// 都不用挪。
#[tauri::command]
async fn rooms_revoke_message(
    app: tauri::AppHandle,
    state: tauri::State<'_, rooms::SharedRooms>,
    room: String,
    seq: u64,
    author: Option<String>,
) -> Result<(), String> {
    let config = current_settings(&app).callme.clone();
    let shared = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        rooms::revoke_message(&config, &shared, &room, seq, author.as_deref())
    })
    .await
    .map_err(|err| format!("撤回消息失败：{err}"))??;
    let snapshot = state.lock().expect("rooms state poisoned").clone();
    let _ = app.emit(rooms::ROOMS_EVENT, snapshot);
    Ok(())
}

/// 清空整个房间：服务端抹掉这间房的发言，本机缓存同步移除并广播。
#[tauri::command]
async fn rooms_clear_room(
    app: tauri::AppHandle,
    state: tauri::State<'_, rooms::SharedRooms>,
    room: String,
) -> Result<usize, String> {
    let config = current_settings(&app).callme.clone();
    let shared = state.inner().clone();
    let removed = tauri::async_runtime::spawn_blocking(move || {
        rooms::clear_room(&config, &shared, &room)
    })
    .await
    .map_err(|err| format!("清空房间失败：{err}"))??;
    let snapshot = state.lock().expect("rooms state poisoned").clone();
    let _ = app.emit(rooms::ROOMS_EVENT, snapshot);
    relayout_for_mail(&app);
    Ok(removed)
}

/// 把某个房间标到第 `seq` 条已读。只前进不后退；广播 + 重算布局（灯上那格「聊」）。
#[tauri::command]
fn rooms_mark_read(
    app: tauri::AppHandle,
    state: tauri::State<'_, rooms::SharedRooms>,
    room: String,
    seq: u64,
) -> Result<(), String> {
    rooms::mark_read(&state, &room, seq)?;
    let snapshot = state.lock().expect("rooms state poisoned").clone();
    let _ = app.emit(rooms::ROOMS_EVENT, snapshot);
    relayout_for_mail(&app);
    Ok(())
}

/// 翻「从灯上审批」这个**总开关**，顺手替 Claude Code 装 / 摘审批那条 hook。
///
/// **落盘和写配置放在同一次调用里。** 分开的话会出现「开关开着但没有 hook 会打
/// 过来」或者「hook 装上了但开关还关着」（审批永远不生效）—— 两种都是静默的，
/// 用户只会觉得这个功能坏了。
///
/// 返回值 `Option<HookChange>`：`None` = 这次只翻了开关、没动任何人的配置。
#[tauri::command]
fn set_approval_gate(app: tauri::AppHandle, on: bool) -> Result<Option<HookChange>, String> {
    // 「从灯上审批」是**应用级**的闸门：关着的时候，任何入口来问（Claude Code 的
    // `PermissionRequest`、`signalhub ask`、别家自己写的 wrapper）拿到的都是 `{}`
    // —— 没有决定，调用方按自己的保守默认处理（见 `server.rs` 的
    // `approve_request`）。所以它不属于某一张卡片，界面把它摆在通用段落里。
    //
    // 顺手替 Claude Code 装 / 摘 `PermissionRequest` 那条 —— 那是唯一一家我们能
    // 代劳的（别家的接法是一段提示词，见 `lib/approvalPrompt.ts`）。
    //
    // **它没接入就一个字都不写**：为了关一个开关而凭空往别人的配置里塞一条上报
    // hook，是这一页最不该发生的事。返回值 `None` 就是「这次只翻了开关」。
    let change = if hooks::is_installed(hooks::Agent::ClaudeCode) {
        // **不改用户选的上报方式。** 原来走 HTTP 式就把端口传进去，让上报继续走
        // HTTP —— 只往 `PermissionRequest` 那一条塞审批。
        //
        // 审批本身**永远用命令式**：token 留在 `~/.signalhub/token` 里，不写进
        // 别人的配置。
        let report = if on {
            let http_port = match hooks::installed_http(hooks::Agent::ClaudeCode) {
                Some(true) => Some(config::read_port().map_err(|err| {
                    format!("读不到上报服务的端口（应用还没跑起来？）: {err}")
                })?),
                _ => None,
            };
            hooks::install_approve_command(hooks::Agent::ClaudeCode, http_port, false)?
        } else {
            // 关掉时**摘掉那条审批、把 `PermissionRequest` 装回普通上报**，而不是
            // 连上报一起卸掉：那个「它本来要问你」的事件从此没人上报，灯就瞎了一块。
            hooks::uninstall_approval(hooks::Agent::ClaudeCode, false)?
        };
        Some(HookChange::from(report))
    } else {
        None
    };

    // 开关跟着一起改。**落盘失败就说出来**：配置已经改了而开关没改，比不做还糟。
    let mut settings = (*current_settings(&app)).clone();
    settings.approve_tools = on;
    persist_settings(&app, settings)?;
    Ok(change)
}

#[tauri::command]
fn uninstall_agent_hooks(agent: String) -> Result<HookChange, String> {
    hooks::uninstall_preset(&hooks::Preset::parse(&agent)?, false).map(HookChange::from)
}

/// 自定义预设那本「账」：文件在哪、读不读得懂、现在有几条。
///
/// 单独一条命令而不是塞进 `detect_agents` 的返回里：那个返回值是**一排智能体**，
/// 往里加一个「元信息」字段会让它变成一个既装列表又装错误的杂货袋，而界面里
/// 这两样东西的位置也完全不同（列表在中间，文件入口在下面）。
#[derive(serde::Serialize)]
struct CustomAgentsInfo {
    /// `~/.signalhub/agents.json` 的绝对路径
    path: String,
    /// 读不懂的地方，每条一句话。空 = 没问题。
    ///
    /// **必须报出来**：配置文件最坏的失败方式是被静默忽略 —— 用户改了文件、
    /// 点了接入、什么都没发生，也没有任何提示。
    problems: Vec<String>,
    /// 能当 `family` 用的几个名字（给界面填提示，别让用户去猜）
    families: Vec<String>,
}

#[tauri::command]
fn custom_agents_info() -> CustomAgentsInfo {
    let loaded = agents::load();
    CustomAgentsInfo {
        path: agents::file_path()
            .map(|path| path.to_string_lossy().into_owned())
            .unwrap_or_default(),
        problems: loaded.problems,
        families: agents::families()
            .into_iter()
            .map(|agent| hooks::cli_name(agent).to_string())
            .collect(),
    }
}

/// 打开 `~/.signalhub/agents.json`，**没有就建一份带说明的空文件**。
///
/// 建文件是这一步的重点：让用户先对着一个空目录想「格式是什么」，等于把文档
/// 翻出来这件事也交给他。文件里带一条 `_example`（加载器不看它），照着抄就行。
#[tauri::command]
fn open_custom_agents() -> Result<String, String> {
    let path = agents::ensure_file()?;
    let text = path.to_string_lossy().into_owned();
    open::open(&text).map_err(|err| format!("打不开 {}：{err}", path.display()))?;
    Ok(text)
}

/// 往 `agents.json` 校验并追加一条自定义预设。
///
/// 和 CLI 的 `signalhub add-agent` 共用 `agents::add` —— 同一份字段校验、同一份
/// 原子写。界面目前只提供「打开配置文件」和提示词两个入口，这个命令是给面板里
/// 将来的添加表单、以及本机自动化用的；外部智能体走 CLI（它在终端里，够不到
/// webview 的 IPC）。
///
/// `replace` 默认 false：同 id 已存在且内容不同时**拒绝**，免得一次误操作把用户
/// 手写的一条悄悄改掉。
#[tauri::command]
fn add_custom_agent(
    id: String,
    name: String,
    family: String,
    config: String,
    marker: Option<String>,
    command: Option<String>,
    replace: Option<bool>,
) -> Result<agents::AddResult, String> {
    agents::add(
        agents::AddRequest {
            id,
            name,
            family,
            config,
            marker,
            command,
        },
        replace.unwrap_or(false),
    )
}

/// HTTP 式接入的探测上限。对面就是我们自己、走的是回环，3 秒绰绰有余 ——
/// 而这个数字同时是「点下去界面最多等多久」的上限。
const PROBE_HTTP_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(3);

/// 打一次自己的 hook 端点，确认它活着、也认得这个 payload。
///
/// **必须真发一次 HTTP**，不能直接调 handler：这条路上要验证的恰恰是「端点在不在」
/// ——路由挂上去没有、是不是真的绑在回环上、body 限长有没有把正常的 payload 挡掉。
/// 直接调函数把这些全都跳过去了，那正是最需要证明的部分。
///
/// 阻塞式的（ureq），调用方负责挪到线程上（见 `try_agent`）。
fn probe_http(url: &str, payload: &str) -> Result<String, String> {
    let config = ureq::Agent::config_builder()
        .timeout_connect(Some(PROBE_HTTP_TIMEOUT))
        .timeout_per_call(Some(PROBE_HTTP_TIMEOUT))
        .build();

    // ureq 把 4xx/5xx 也当成 Err，所以 Ok 就意味着 2xx。这里唯一的非 2xx 是
    // 「开了局域网访问」时的 403，而它的原因写在响应体里 —— 由 err 带出去。
    let mut response = ureq::Agent::new_with_config(config)
        .post(url)
        .header("Content-Type", "application/json")
        .send(payload)
        .map_err(|err| err.to_string())?;
    let status = response.status().as_u16();
    let body = response
        .body_mut()
        .with_config()
        .limit(1024)
        .lossy_utf8(true)
        .read_to_string()
        .unwrap_or_default();
    Ok(format!("HTTP {status} {body}").trim().to_string())
}

/// 「试一下」的结果。**返回结构而不是一句话**：文案分语言（见 `lang.rs`），
/// Rust 这边只负责干活。
#[derive(serde::Serialize)]
struct ProbeOutcome {
    /// 走的是哪条路：`command` = 真跑了一遍接入命令；`plugin` = 插件式，内部注入
    kind: &'static str,
    /// 命令起来了没有（只有 `command` 那条路有意义）
    ran: bool,
    /// 退出码
    code: Option<i32>,
    /// 命令的输出（stdout + stderr）。失败时它就是原因。
    output: String,
    /// 跑的是哪条命令 —— 界面上要能看见「我们替你跑的是这一条」
    command: Option<String>,
    /// 内部注入时报了哪几个状态
    states: Vec<String>,
}

/// 「试一下」的等待上限。
///
/// 命令自己带网络超时（钩子那条约几秒），这里只是兜底：**绝不能让界面转不完**。
const PROBE_TIMEOUT: Duration = Duration::from_secs(8);

/// 试一下这条接入：**真的把配置里那条命令跑一遍**。
///
/// 这是「装了却没反应」最直接的自证。它验证的东西比回执（`receipts.rs`）更多：
/// 回执回答「最近有没有在报」，这里回答「**现在**这条链路还通不通」——包括那个
/// 最隐蔽的成因：app 从 Dock / LaunchAgent 起来时 PATH 和用户 shell 里的不一样，
/// 而配置里写的偏偏是裸命令名 `signalhub`。
///
/// 插件式接入（opencode / Pi / Hermes）没有能单独运行的东西 —— 它的代码跑在对方
/// 的进程里。那时退化成内部注入一条测试信号，**证不了对方会不会调我们**（那正是
/// 回执要回答的问题），所以 `kind` 要如实告诉界面走了哪条路。
#[tauri::command]
async fn try_agent(app: tauri::AppHandle, agent: String) -> Result<ProbeOutcome, String> {
    let agent = hooks::Agent::parse(&agent)?;
    // 两条路都在事后清理探测信号（见 `sweep_probe`）。放在最前面：命令式那条路
    // 是从这里返回的，它报上来的会话名同样是 `signalhub-probe`。
    sweep_probe(app.clone());

    if hooks::installed_http(agent) == Some(true) {
        // **HTTP 式那条路跑不了命令**（配置里根本没有命令），所以要单独探一次：
        // 真发一个 HTTP 过去，看那个端点认不认得我们的 payload。
        let port = config::read_port()
            .map_err(|err| format!("读不到上报服务的端口（应用还没跑起来？）: {err}"))?;
        let url = format!("http://127.0.0.1:{port}/v1/hooks/{}", hooks::cli_name(agent));
        let payload = hooks::probe_payload(agent)
            .ok_or_else(|| "这个智能体没有可用的探测事件".to_string())?;

        // **不能就地发**：ureq 是阻塞的，而这里是 async 上下文 —— 就地发会把整个
        // 异步运行时（上报服务也在上面）卡住最多 3 秒。这正是「界面卡住」和
        // 「上报超时」一起出现的那种怪现象的来源。
        let target = url.clone();
        let outcome = tauri::async_runtime::spawn_blocking(move || probe_http(&target, &payload))
            .await
            .map_err(|err| err.to_string())?;
        return Ok(match outcome {
            Ok(text) => ProbeOutcome {
                kind: "http",
                ran: true,
                code: Some(200),
                output: text,
                command: Some(url),
                states: Vec::new(),
            },
            Err(err) => ProbeOutcome {
                kind: "http",
                ran: false,
                code: None,
                output: err,
                command: Some(url),
                states: Vec::new(),
            },
        });
    }

    if let Some(payload) = hooks::probe_payload(agent) {
        let command = hooks::installed_command(agent)
            .ok_or_else(|| "配置里没有我们的命令（先点「接入」）".to_string())?;

        let (tx, rx) = std::sync::mpsc::channel();
        let program = command.clone();
        // 单独一个线程 + 有上限的等待：**界面不能被一条卡住的命令吊住**。
        std::thread::spawn(move || {
            use std::io::Write;

            let spawned = shell::command(&program)
                .stdin(std::process::Stdio::piped())
                .stdout(std::process::Stdio::piped())
                .stderr(std::process::Stdio::piped())
                .spawn();
            let mut child = match spawned {
                Ok(child) => child,
                Err(err) => {
                    let _ = tx.send(Err(err.to_string()));
                    return;
                }
            };
            if let Some(stdin) = child.stdin.as_mut() {
                let _ = stdin.write_all(payload.as_bytes());
            }
            // 关掉 stdin：有些命令会一直等 EOF，不关就是白等一次超时
            drop(child.stdin.take());
            let _ = tx.send(child.wait_with_output().map_err(|err| err.to_string()));
        });

        let outcome = rx.recv_timeout(PROBE_TIMEOUT);
        return Ok(match outcome {
            Ok(Ok(output)) => ProbeOutcome {
                kind: "command",
                ran: true,
                code: output.status.code(),
                output: combined_output(&output),
                command: Some(command),
                states: Vec::new(),
            },
            Ok(Err(err)) => ProbeOutcome {
                kind: "command",
                ran: false,
                code: None,
                output: err,
                command: Some(command),
                states: Vec::new(),
            },
            Err(_) => ProbeOutcome {
                kind: "command",
                ran: false,
                code: None,
                output: "超时".to_string(),
                command: Some(command),
                states: Vec::new(),
            },
        });
    }

    // ---- 插件式：内部注入三条状态 ----
    //
    // 它证明的是「应用这一头是好的」：状态机、分组、窗口、灯。**不证明对方会调我们**——
    // 那句只能靠回执里的「最近上报」。
    let store = app.state::<SharedStore>();
    let states = ["idle", "working", "done"];
    for state in states {
        let req = Report {
            state: Signal::parse(state)?,
            // 会话名固定：它一出现就说明这是试出来的，而不是某个真实项目在报
            session: Some(PROBE_SESSION.into()),
            // 组名也留成探测名：灯上会显示「signalhub-probe · 执行中」，一眼认得出
            group: Some(PROBE_SESSION.into()),
            agent: Some("test".into()),
            source: Some("custom".into()),
            cwd: None,
            name: None,
            message: None,
            // 短停留：试出来的东西不该在灯上赖着
            ttl_ms: Some(PROBE_TTL_MS),
            pid: None,
            machine: None,
        };
        let ttl = report_ttl(&app, &req);
        mutate(&app, &store, |guard, now| guard.apply(now, req, ttl));
        tokio::time::sleep(Duration::from_millis(400)).await;
    }
    clear_session(app.clone(), PROBE_SESSION.to_string());

    Ok(ProbeOutcome {
        kind: "plugin",
        ran: true,
        code: None,
        output: String::new(),
        command: hooks::installed_command(agent),
        states: states.iter().map(|state| (*state).to_string()).collect(),
    })
}

/// 探测用的会话名。**两条路共用同一个名字**，这样：
///
/// - 灯上出现的这块牌一眼看得出是试出来的，而不是某个真实项目在报；
/// - 命令式那条路（真跑了一遍接入命令）报上来的会话名是同一个，所以收工时的清理
///   对两条路都管用。
const PROBE_SESSION: &str = "signalhub-probe";

/// 探测信号停留多久。
///
/// 命令式那条路带不了 TTL（钩子命令是装在对方配置里的字符串，不该为「试一下」改它），
/// 所以两条路都靠**跑完等一会儿再清掉**来收尾（见 [`sweep_probe`]）。
const PROBE_TTL_MS: u64 = 30_000;

/// 探测信号在灯上留多久，然后清掉。
///
/// 不留着它是有实际理由的：命令式接入报上来的那条用的是**默认停留时长**（`working`
/// 是 5 分钟），而一块亮五分钟的牌会让人以为真有个叫 `signalhub-probe` 的项目在跑。
/// 清一个不存在的会话是幂等的，所以这里不需要先判断它在不在。
fn sweep_probe(app: tauri::AppHandle) {
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(Duration::from_millis(PROBE_TTL_MS)).await;
        clear_session(app, PROBE_SESSION.to_string());
    });
}

/// 命令的输出，stdout 和 stderr 拼起来。
///
/// 合并而不是只取一边：这条命令成功时**什么都不说**（钩子不许往 stdout 写东西，
/// 见 `bin/signalhub.rs` 顶部），失败时原因可能在任意一边。
fn combined_output(output: &std::process::Output) -> String {
    combined_bytes(&output.stdout, &output.stderr)
}

/// [`combined_output`] 的本体。拆出来只为让截断能在单测里直接喂字节 ——
/// 造一个 `std::process::Output` 需要先跑一个真进程，而这条规则和进程无关。
fn combined_bytes(stdout: &[u8], stderr: &[u8]) -> String {
    let mut text = String::from_utf8_lossy(stdout).into_owned();
    let err = String::from_utf8_lossy(stderr);
    if !err.trim().is_empty() {
        if !text.trim().is_empty() {
            text.push('\n');
        }
        text.push_str(&err);
    }
    // **按字符截**，判据也是字符数：一段 666 个汉字（1998 字节）加几个 ASCII 的
    // 输出只有 672 个字符，本来就该原样显示 —— 旧的按**字节** `truncate(2000)`
    // 既会在 UTF-8 中间 panic，也会把这种其实不长的中文输出截掉半截（issue #6）。
    // 复用 hookmap 里那条已经按字符走的实现，别再写一份。
    hookmap::clip(&text, 2000)
}

/// 时间线的窗口长度。近半小时够看出「刚才卡了多久」，又不至于挤成一条线。
const TIMELINE_WINDOW: Duration = Duration::from_secs(30 * 60);

/// 近 30 分钟的状态时间线，从旧到新，供设置面板画那条小色带。
#[tauri::command]
fn get_timeline(stats: tauri::State<'_, SharedStats>) -> Vec<stats::Segment> {
    stats
        .lock()
        .expect("stats poisoned")
        .timeline(Instant::now(), TIMELINE_WINDOW)
}

/// 某一组的「项目目录」：决定聚合那个会话的 `cwd`，且必须**还是个真目录**。
///
/// 两个用途共用这一条判断：组右键菜单里那一项要不要置灰（`menu.rs`），以及点下去
/// 时打开哪儿。`None` = 这一组没有可打开的项目目录。
pub(crate) fn group_project_dir(app: &tauri::AppHandle, group: &str) -> Option<String> {
    let store = app.state::<SharedStore>();
    let cwd = store.lock().expect("state store poisoned").winner_cwd_in(group)?;
    std::path::Path::new(&cwd).is_dir().then_some(cwd)
}

/// 在灯上某一组的位置弹出右键菜单。
///
/// `window` 是**发起右键的那个灯窗**（多灯模式下可能是某个组灯）。Tauri 会把调用
/// 来源窗口注入进来，菜单因此弹在用户真正点的那盏灯上。
#[tauri::command]
fn open_group_menu(
    app: tauri::AppHandle,
    window: tauri::WebviewWindow,
    group: String,
    why: Option<Vec<String>>,
) -> Result<(), String> {
    menu::show(&app, &window, &group, why.as_deref().unwrap_or_default())
}

/// 在灯的空白处（或还没接上报方时那块占位牌）弹出通用菜单。
///
/// 与 `open_group_menu` 分开是必须的：占位牌不对应任何真实的组，传一个空组名
/// 过去只会得到一张「隐藏/静音/清除那个叫 "" 的组」的菜单，点哪个都不会发生
/// 任何事 —— 而它恰恰是首次安装时灯上唯一能右键的地方。
#[tauri::command]
fn open_lamp_menu(app: tauri::AppHandle, window: tauri::WebviewWindow) -> Result<(), String> {
    menu::show_general(&app, &window)
}

/// 前端推过来的**解析后**的界面语言（`"auto"` 由前端解析 —— Rust 不知道系统语言）。
///
/// 原生界面（托盘菜单、右键菜单、通知按钮、窗口标题）不经过 webview，前端换不了，
/// 所以语言一变就得把这几样重建一遍。收在 `apply_lang` 一个函数里，免得以后新增
/// 一处原生文案时忘了加进来 —— 漏掉的表现是界面上混着两种语言，而那只有肉眼能发现。
#[tauri::command]
fn set_lang(app: tauri::AppHandle, lang: String) -> Result<(), String> {
    let Some(lang) = config::Lang::parse(&lang) else {
        return Err(format!("不认识的语言 {lang:?}；可用 zh / en"));
    };
    app.state::<SharedLang>().set(lang);
    // 落一份给 CLI 读：它是独立进程，挑不了自己那些文案的语言（`auto` 的解析只有
    // 前端做得了）。见 `config::lang_file`。
    if let Err(err) = config::write_lang(lang) {
        eprintln!("[signalhub] 写语言文件失败: {err}（CLI 的文案会退回按环境变量猜）");
    }
    apply_lang(&app);
    Ok(())
}

/// 把语言应用到所有原生界面。语言变了就调它。
pub(crate) fn apply_lang(app: &tauri::AppHandle) {
    let lang = app.state::<SharedLang>().get();
    // 托盘菜单是启动时建好就一直挂着的，换语言得整个重建
    tray::rebuild_menu(app, lang);
    // 通知的动作按钮也带文案，重新注册一次（同 id 覆盖）
    alerts::wire_actions(app);
    // 设置窗的标题在 tauri.conf.json 里，是静态的，只能运行时改
    if let Some(window) = app.get_webview_window("settings") {
        let _ = window.set_title(lang::text(lang).settings_window_title);
    }
}

/// 当前语言。命令和托盘菜单共用。
pub(crate) fn current_lang(app: &tauri::AppHandle) -> config::Lang {
    app.state::<SharedLang>().get()
}

/// 前端把算好的颜色表推过来 —— 托盘图标用它取色。
///
/// 由前端推而不是 Rust 自己算，是因为配色是「配色方案 + 逐个状态覆盖」解析出来的
/// 结果，只存在于前端（见 `SharedPalette` 的说明）。
#[tauri::command]
fn set_palette_colors(app: tauri::AppHandle, colors: BTreeMap<String, String>) {
    *app.state::<SharedPalette>().lock().expect("palette poisoned") = colors;
    // 立刻重画一次：否则用户改完颜色要等下一次状态变化才在托盘上看到
    refresh_tray(&app);
}

/// 前端推过来的「现在几点 + 今天几号（本地时间）」。
///
/// Rust 只有 UTC，没有时区数据，所以这两个**事实**只能由前端提供；但「在不在勿扰
/// 窗口内」的判断留在 Rust（`config::QuietHours::covers`），跨午夜那种边界逻辑
/// 只有一处实现才敢信，而且那边能单测。
///
/// **日期也要推（而不只是在 `get_stats` 时带过来）**，是为了让统计能及时跨天结算：
/// 那条查询只在设置面板开着时才发生，而灯球是常驻应用 —— 整天不开面板是常态，
/// 于是「今日时长」会横跨多天一路累加。前端每分钟推一次，跨天因此在分钟级被发现。
///
/// **顺手落盘**：这条心跳是「应用还活着」的现成节拍，拿它当统计的保存点，不必再
/// 起一个定时器。代价是崩掉最多丢一分钟的时长 —— 对一个「今天等了多久」的数字
/// 完全够用。（两个窗口都在推，所以实际是每分钟写两次；文件几百字节，无妨。）
#[tauri::command]
fn set_local_clock(app: tauri::AppHandle, hour: u8, today: String) {
    app.state::<alerts::LocalHour>().set(hour.min(23));

    {
        // 先把 `State` 句柄绑出来：`app.state::<T>()` 返回的是个临时值，直接接 `.lock()`
        // 会让那个临时值在这一句结束时就被释放，而锁还借着它 —— 借用检查过不了。
        let handle = app.state::<SharedStats>();
        let mut stats = handle.lock().expect("stats poisoned");
        let now = Instant::now();
        stats.rollover(now, &today);
        if let Err(err) = stats.save(now) {
            eprintln!("[signalhub] 保存统计失败: {err}");
        }
        // 出了这个块就把统计的锁放掉，再去做文件核对 —— 别持着锁等磁盘
    }

    // 同一条心跳再干一件事：核对 CLI 靠什么找到服务（issue #35）。用这条现成的
    // 节拍而不是另起定时器，理由和上面落盘一样；而且「port 文件不见了」的后果是
    // 每一条 hook 都失败，需要在分钟级被发现，不是小时级。
    heal_discovery(&app);
}

/// 核对 `~/.signalhub/port` 与 `token` 还在不在，缺了 / 被改了就用**运行中的值**
/// 补回来。
///
/// 端口为 `0` 表示还没绑好（启动早期），那时没有可信的端口可写，等下一分钟。
/// 写失败只记一行：下一分钟还会再来，不值得为一次写盘失败去打扰用户。
fn heal_discovery(app: &tauri::AppHandle) {
    let port = app.state::<SharedPort>().load(Ordering::Acquire);
    if port == 0 {
        return;
    }
    let token = app.state::<SharedToken>();
    match config::ensure_discovery(port, token.as_str()) {
        Ok(true) => eprintln!(
            "[signalhub] 补写了 ~/.signalhub 的 port / token（app 运行期间被删掉了）"
        ),
        Ok(false) => {}
        Err(err) => eprintln!("[signalhub] 补写 port / token 失败: {err}"),
    }
}

/// 按当前状态重画托盘图标。
///
/// 三条路径都要走它：状态变了（notify 里）、颜色表变了、`tray_follows_state`
/// 开关变了。少走一条的表现是「托盘图标偶尔不更新」，很难归因。
pub(crate) fn refresh_tray(app: &tauri::AppHandle) {
    let settings = current_settings(app);
    let state = app
        .state::<SharedStore>()
        .lock()
        .expect("state store poisoned")
        .snapshot()
        .aggregate;
    let colors = app
        .state::<SharedPalette>()
        .lock()
        .expect("palette poisoned")
        .clone();
    tray::sync(app, state, settings.tray_follows_state, &colors);
}

fn apply_settings(app: &tauri::AppHandle, settings: &Settings, snapshot: &Snapshot) {
    // 主灯和每个组灯都要跟着「总在最前」走 —— 只改主灯的话，切到多灯之后
    // 组灯会一直是最前的（它们是按建窗时的设置建的）。
    for (label, window) in app.webview_windows() {
        if label == "main" || label.starts_with(lamps::LABEL_PREFIX) {
            let _ = window.set_always_on_top(settings.always_on_top);
        }
    }
    // `force = true`：**用户主动改了设置**（以及启动后第一次按落盘设置摆放）。
    // 前端收到广播就立刻重画，窗口尺寸必须同一轮真的落地，不能靠增量缓存判断。
    sync_layout(app, settings, snapshot, true);
    // 开关可能刚被改过，所以尺寸之外还要重画一次托盘
    refresh_tray(app);
    // 灯可能刚被加上 / 刚被改过地址 / 刚换了配色 —— 立刻按**当前**状态发一次，
    // 那是「填完了到底通不通」唯一一次能马上看到的回答（见 `devices::sync`）。
    devices::sync(app, settings, snapshot);
    // 用户刚把通知打开时也要能申请到权限 —— 只在启动时申请的话，启动时通知是关着的
    // 用户永远不会被问一次，而没权限时通知是静默丢弃的（见 alerts::ensure_permission）。
    alerts::ensure_permission(app, settings);
    // 刚把「从灯上审批」关掉：**当场把还在等的那几条放掉**（对面立刻收到「没有决定」，
    // 回到终端里的询问框）。等 45 秒超时也是一种放掉，但那是「我已经关了它，它却还
    // 挡着智能体」—— 用户刚表达过「别管这件事」，就不该再等。
    if !settings.approve_tools {
        app.state::<approvals::SharedApprovals>().clear();
    }
}

/// 灯上真正会画出来的组：右键隐藏掉的不算，再按优先级截断到 `settings.max_signs`。
///
/// 牌的**顺序**由服务端定（最紧急在前，见 `Store::snapshot_at`），所以这里只截断、
/// 不重排。超出的组不丢弃，只是不在牌面上单独占一格 —— 它们仍进 `+N` 汇总，
/// 收件箱里也一列都在。
///
/// **前端渲染和窗口高度都依赖同一个判断。** 两边算出不同的组，窗口要么裁掉最后
/// 一块牌，要么底下空一条。前端读同一个 `settings.max_signs`。
fn visible_groups<'a>(settings: &Settings, snapshot: &'a Snapshot) -> Vec<&'a GroupView> {
    let mut groups: Vec<&GroupView> = snapshot
        .groups
        .iter()
        .filter(|group| settings.shows_group(&group.name))
        .collect();

    // 置顶的排前面。**用稳定排序**：没置顶的组保持 `snapshot.groups` 原有的紧急度
    // 顺序，置顶组之间按权重、同权重时也保持原顺序 —— 一条规则说清两件事。
    //
    // 顺序为什么在这里算而不是在 `Store` 里：`snapshot.groups` 的顺序是**紧急度**，
    // 那是状态语义（`/v1/state` 也按它返回）；而置顶是**显示偏好**。混进 Store 就得
    // 让 Store 知道 Settings，而它们是分开的两块状态。
    groups.sort_by_key(|group| match settings.group_order(&group.name) {
        Some(order) => (0, order),
        None => (1, 0),
    });

    groups.truncate(settings.max_signs);
    groups
}

/// 可见组的名字，**不截断**到 `max_signs` —— 多灯模式下每组一盏灯，截断没有意义。
///
/// 顺序和 `visible_groups` 一致（置顶在前），只是这里要的是名字。
fn visible_group_names(settings: &Settings, snapshot: &Snapshot) -> Vec<String> {
    let mut groups: Vec<&GroupView> = snapshot
        .groups
        .iter()
        .filter(|group| settings.shows_group(&group.name))
        .collect();
    groups.sort_by_key(|group| match settings.group_order(&group.name) {
        Some(order) => (0, order),
        None => (1, 0),
    });
    groups.into_iter().map(|group| group.name.clone()).collect()
}

/// 这一帧是否走「每组分灯」。
///
/// 两个条件缺一不可：布局选的是 `PerGroup`，且可见组数没超过硬上限。超过就**回落
/// 单灯**（各组仍画在主灯上）—— 8 个 webview 已经不少了，再多不该默默开下去。
///
/// **前端必须按同一条规则算**（`src/lib/lampLayout.ts` 的 `perGroupActive`），否则
/// 主灯一边以为要画全局、一边以为要画各组，窗口尺寸就会对不上。
fn per_group_active(settings: &Settings, snapshot: &Snapshot) -> bool {
    // 先看便宜的枚举，隔开一次不必要的计数 —— 默认的单灯模式下这里是零成本
    settings.lamp_layout == LampLayout::PerGroup
        && visible_group_count(settings, snapshot) <= lamps::MAX_LAMPS
}

/// 可见组**个数**。只数不排队、不拷名字：`per_group_active` 在热路径上被问好几次，
/// 为了数个数去排序 + 拷一串 `String` 不值当。
fn visible_group_count(settings: &Settings, snapshot: &Snapshot) -> usize {
    snapshot
        .groups
        .iter()
        .filter(|group| settings.shows_group(&group.name))
        .count()
}

/// 主灯这一帧该画哪些组。
///
/// 每组分灯时主灯退出「一叠牌」的角色，只留全局 —— 传空就等于走 `SignalLamp` 现有
/// 的占位 / 全局分支（和前端 `App.tsx` 的同一判断对齐）。
fn main_window_groups<'a>(settings: &Settings, snapshot: &'a Snapshot) -> Vec<&'a GroupView> {
    if per_group_active(settings, snapshot) {
        Vec::new()
    } else {
        visible_groups(settings, snapshot)
    }
}

/// 每个可见组该有的灯窗：组名 + 这一帧的尺寸。
///
/// 一盏组灯的几何 = 「只有这一组的单灯」：展开态是一块牌，折叠态是一个点（外加
/// 被截断的组那枚 `+N`）。暂停角标是绝对定位在灯体内部最上沿的徽标，
/// **不占点位、不进几何**。**必须和前端渲染对齐** —— 多一块牌或少一枚角标，
/// 窗口就会裁掉内容。
fn lamp_specs(app: &tauri::AppHandle, settings: &Settings, snapshot: &Snapshot) -> Vec<lamps::LampSpec> {
    if !per_group_active(settings, snapshot) {
        return Vec::new();
    }
    visible_group_names(settings, snapshot)
        .into_iter()
        .map(|name| {
            let label = lamps::label_for(&name);
            // 这一盏的圆环菜单开着时，窗口换成正方形（和主灯同一条规则）。
            // **不按折叠 / 展开算** —— 菜单形态是第三种，和那两种都无关。
            if lamp_menu_open(app, &label) {
                return lamps::LampSpec {
                    group: name,
                    size: config::menu_window_size(),
                };
            }
            // 折叠 / 展开只看设置。**折叠态没有「临时展开」了**（issue #42）：
            // 那套 hover 会改窗口几何，而几何变化又反过来改 hover，自激抽搐。
            // 窗口和前端读同一个 `settings.collapsed`，不会出现「窗口是大的、
            // 内容只有点」。
            let collapsed = settings.collapsed;
            let has_message = !collapsed
                && settings.show.message
                && snapshot
                    .groups
                    .iter()
                    .find(|group| group.name == name)
                    .is_some_and(|group| group.message.is_some());
            let size = if collapsed {
                settings.folded_size(1, config::more_badge(1, settings.max_signs))
            } else {
                settings.window_size(&[config::sign_height(settings.size, has_message, settings.sign_h_mult)])
            };
            lamps::LampSpec { group: name, size }
        })
        .collect()
}

/// 让灯窗集合跟上这一帧。单灯模式下 `lamps::MAX_LAMPS` 那个分支不成立，`specs` 为空，
/// 于是所有组灯被关掉 —— 从多灯切回单灯自然也走这条路。
///
/// **锁里只算计划，窗口操作一律在锁外**。`open` 最终会调
/// `WebviewWindowBuilder::build()`，从非主线程发起时会阻塞等主事件循环；而主线程上
/// 的 `set_lamp_menu` / `set_settings` 也要调进这里抢同一把锁 —— 抱着锁建窗，两边就是
/// 互等（issue #4）。所以固定三步：锁内 `plan` → 锁外动窗口 → 锁内 `commit`。
///
/// **建 / 关还要再离开调用方的栈**（见 [`lamp_worker`]）：在 Windows 上就地建窗会
/// 整机冻住，而在 macOS 上完全看不出来。
fn sync_lamps(
    app: &tauri::AppHandle,
    settings: &Settings,
    snapshot: &Snapshot,
    force: bool,
) {
    let specs = lamp_specs(app, settings, snapshot);
    let handle = app.state::<SharedLamps>();

    // 只有改尺寸就够时**就地做**：那是热路径（折叠态悬停临时展开），晚一帧就能
    // 看见窗口跟不上鼠标。
    let resize_only = {
        let mut lamps = handle.lock().expect("lamps poisoned");
        // 用户改设置时丢掉尺寸记账，`plan` 就会对每个开着的窗重新生成 resize。
        // 理由见 `LampWindows::invalidate_sizes`：乐观记账一旦领先真实窗口，
        // 后续同尺寸的帧会一直跳过 `set_size`，灯被裁在旧窗口里。
        if force {
            lamps.invalidate_sizes();
        }
        let plan = lamps.plan(&specs);
        if plan.open.is_empty() && plan.close.is_empty() {
            Some(plan.resize)
        } else {
            // **在锁里投递**：这样队列顺序就是计划算出来的顺序。`send` 是不阻塞的
            // （无界通道），所以抱着锁投递没问题。乱序的代价见 [`lamp_worker`]。
            let _ = lamp_worker().send((app.clone(), plan));
            None
        }
    };

    if let Some(resize) = resize_only {
        use lamps::LampHost;

        let host = lamps::TauriHost(app);
        for (label, size) in &resize {
            host.resize(label, *size);
        }
    }
}

/// 建 / 关灯窗交给一条专门的线程，**按计划算出来的顺序**执行。
///
/// 为什么不能就地建窗：`WebviewWindowBuilder::build()` 在 Windows 上会走
/// `webview2_com::wait_with_pump` —— 那是一个**嵌套的 Windows 消息泵**。而 Windows
/// 上的 IPC（`set_settings` 就是从那儿来的）本身跑在 WebView2 的消息回调里，于是我们
/// 在它的回调内部又泵起一层消息循环去等它自己：回调不返回，它就不返回；它不返回，
/// 回调就不返回。**点一下「每组分灯」就整机冻住，而且和几盏灯无关 —— 建第一盏时
/// 就已经卡死了。**（用户报的就是这个：Windows、只能强制退出、一个组多个组都一样。）
///
/// macOS 上恰好不会：那里的 IPC 不在主线程，`build()` 走的是「投递给事件循环 +
/// 阻塞等回执」，事件循环是空闲的，所以这条 bug 只在 Windows 上现形。
///
/// 关窗（`destroy`）和改尺寸（`set_size`）都是直接投递、不等回执的，本来安全；
/// 但**关也必须排在同一条队列里**：乐观记账让「切过去」和「切回来」两份计划可以紧挨
/// 着算出来，乱序执行会留下一个谁也不认的孤儿灯窗（关的时候窗还没建出来，
/// 建完就没人记得它了）。
fn lamp_worker() -> &'static std::sync::mpsc::Sender<(tauri::AppHandle, lamps::Plan)> {
    use std::sync::{mpsc, OnceLock};

    static QUEUE: OnceLock<mpsc::Sender<(tauri::AppHandle, lamps::Plan)>> = OnceLock::new();

    QUEUE.get_or_init(|| {
        let (tx, rx) = mpsc::channel::<(tauri::AppHandle, lamps::Plan)>();
        std::thread::spawn(move || {
            // 通道一直活到进程结束（`QUEUE` 是静态的），所以这里不会提前退出
            for (app, plan) in rx {
                run_lamp_plan(&app, &plan);
            }
        });
        tx
    })
}

/// 真正动窗口的那一段：关 → 改尺寸 → 建 → 记账。
///
/// 跑在 [`lamp_worker`] 的线程上，**不是** IPC / 事件循环那条线程。
fn run_lamp_plan(app: &tauri::AppHandle, plan: &lamps::Plan) {
    use lamps::LampHost;

    let started = std::time::Instant::now();
    let host = lamps::TauriHost(app);
    let closed: Vec<(String, Option<(i32, i32)>)> = plan
        .close
        .iter()
        .map(|label| (label.clone(), host.close(label)))
        .collect();
    for (label, size) in &plan.resize {
        host.resize(label, *size);
    }
    let failed: Vec<String> = plan
        .open
        .iter()
        .filter(|open| !host.open(&open.label, &open.group, open.at, open.size))
        .map(|open| open.label.clone())
        .collect();

    // 记账 + 取快照都在这一小段里；落盘放到锁外。
    let state = app.state::<SharedLamps>();
    let (dirty, positions) = {
        let mut lamps = state.lock().expect("lamps poisoned");
        let dirty = lamps.commit(&closed, &failed);
        (dirty, lamps.positions_snapshot())
    };
    if dirty {
        lamps::save_positions(&positions);
    }

    // 只在**真建了窗**的时候记一行：这是唯一会创建 webview 的操作，也是最慢、
    // 最出过事的一步（Windows 上它曾经把整机冻住，见 [`lamp_worker`]）。关灯窗
    // 和改尺寸不值得各记一行 —— 这个文件同时装着 hook 事件，不能变成流水账。
    if !plan.open.is_empty() {
        // 建窗和切换穿透分处两个线程，交错时可能有一盏既没被枚举到、又读到了旧
        // 状态。队列收尾时按当前真值再对齐一次（见 `sync_pass_through_windows`）。
        sync_pass_through_windows(app);
        config::append_hook_log(&format!(
            "{} [lamp] 建窗完成：成功 {} 盏 / 共 {} 盏（{} ms）\n",
            config::utc_hms(),
            plan.open.len() - failed.len(),
            plan.open.len(),
            started.elapsed().as_millis(),
        ));
    }
}

/// 一次状态 / 设置变化之后，把**所有**窗口的布局同步一遍：主灯尺寸 + 各组的灯。
/// 待审批气泡要占的**高度**。没有待审批时是 0。
///
/// 单独一个函数，因为它读的是**和快照无关**的一份状态（审批登记表）。窗口尺寸本来
/// 只由「牌」决定，现在多了一个来源 —— 而它在 `apply_window_size` 里，那是热路径，
/// 所以这里只做一次加锁 + 取长度。
///
/// **只返回高度，宽度不归它管**：折叠态那份宽度下限在 `apply_window_size` 里加
/// （`config::APPROVAL_BUBBLE_W`），而「窗口变宽时牌子不许动」由
/// `geometry::place_for_bubble` 保证 —— 这里是热路径，只做一次加锁 + 取长度。
fn approval_area(app: &tauri::AppHandle) -> u16 {
    // 穿透下气泡里那两个按钮本来就点不到，却还白占一截窗口高度 —— 那是纯粹的
    // 遮挡。前端同时不画（`SignalLamp.tsx` 的 `bubbles`），两边一个数；审批本身
    // 还在 `SharedApprovals` 里等着，通知也照发，不是把它们丢掉。
    //
    // 展示模式同理：灯已经被一整块大屏盖住，气泡既看不见也点不到；而且大屏
    // 只画灯牌本来就有的语义，不把审批详情搬上去。退出后数据还在，原样回来。
    if pass_through_on(app) || stage_on(app) {
        return 0;
    }
    let count = app
        .state::<approvals::SharedApprovals>()
        .list()
        .len()
        .min(MAX_APPROVAL_BUBBLES);
    config::APPROVAL_BUBBLE_H * count as u16
}

/// 一次最多画几条待审批。多出来的**不画**（也不占窗口高度）—— 它们不会丢：那几条
/// 的牌在灯上是黄的，而每答完一条，下一条会自己冒出来。真堆到三条以上时，
/// 「先把眼前这条处理掉」本来就是对的顺序。
const MAX_APPROVAL_BUBBLES: usize = 3;

/// 灯上那格「信」要显示的未读数：**开关关着、或者一条未读都没有，就是 0**。
///
/// 0 在这里的意思是「不画这一格 / 这一行」，几何那边直接拿它判，前端拿同一个数
/// 判 —— 两边差一格，窗口就会把那格裁掉（折叠态尤其看不出来，因为被裁的是
/// 灯点后面那一格）。
///
/// 读的是 Call Me 的共享状态，**不碰 `Store`**：留言不参与状态机（见 `callme.rs`
/// 文件头的分叉说明）。这里只取一个长度，和 `approval_area` 同一种做法。
///
/// `show` 由调用方传（它手上已经有那份设置）：`apply_window_size` 是热路径，
/// 每次状态推送都会跑，**不能再为这一个布尔值加一次设置锁**。
fn lamp_mail_unread(app: &tauri::AppHandle, show: bool) -> usize {
    if !show {
        return 0;
    }
    callme::unread(&app.state::<callme::SharedCallMe>())
}

/// 灯上那格「聊」的未读数：**只数房间里 @human 且还没读的**（见 `rooms.rs`）。
///
/// 和留言那格同一个总开关 `lamp_show_mail`：两格是一类东西（「有消息要你看」），
/// 拆两个开关只会让人关了一格发现另一格还在。开关关着、或者没有 @human 就是 0 ——
/// 前端按同一个数决定画不画，两边差一格窗口就会裁内容。
fn lamp_chat_unread(app: &tauri::AppHandle, show: bool) -> usize {
    if !show {
        return 0;
    }
    rooms::unread_mentions(&app.state::<rooms::SharedRooms>())
}

/// `force` = 用户**主动改了设置**（`apply_settings`）。热路径传 false。
///
/// 两处尺寸都是「缓存里记着上次设下去的值，一样就跳过」的增量判断：主灯是
/// `SharedGeometry.size`，组灯是 `LampWindows.sizes`。它们对状态推送（每秒好几次）
/// 是必要的优化，但前端在设置广播到达时**立刻**按新设置重画了 DOM —— 只要缓存与
/// 真实窗口失步（圆环菜单开合、hover 临时展开、某次 `set_size` 没落地，或新设置
/// 恰好算出同尺寸），Rust 这边就会跳过 `set_size`，窗口停在旧尺寸、内容被
/// `overflow: hidden` 裁掉。改设置是低频且必须生效的操作，所以这条路径强制重设
/// 主灯尺寸、并让组灯重新生成 resize；状态热路径仍走增量，别把那段也拖慢。
fn sync_layout(
    app: &tauri::AppHandle,
    settings: &Settings,
    snapshot: &Snapshot,
    force: bool,
) {
    apply_window_size(app, settings, snapshot, force);
    sync_lamps(app, settings, snapshot, force);
}


/// 按可见牌的个数（折叠时是点的个数）调整窗口尺寸。
///
/// 暂停角标不在这儿：它是绝对定位的徽标，不占点位，切换它不该改窗口尺寸。
/// 只在尺寸真的变了才 `set_size`：状态变化一秒可能好几次，每次都 resize
/// 是没必要的系统调用。
///
/// **热路径上不问窗口**（见 `SharedGeometry`）：缩放比和上次设下去的尺寸都
/// 从缓存读，一次 `inner_size` / `scale_factor` 的同步往返都不做。
///
/// `force` 的由来看 [`sync_layout`]：用户改设置时跳过「和上次一样就收工」，
/// 但**仍然更新缓存与 `previous`**，所以 `keep_on_screen` / `center_grow` 拿到的
/// 旧尺寸照旧是对的，不会因为强制重设而把灯挪偏。
fn apply_window_size(
    app: &tauri::AppHandle,
    settings: &Settings,
    snapshot: &Snapshot,
    force: bool,
) {
    let Some(window) = app.get_webview_window("main") else {
        return;
    };

    // 圆环菜单开着时窗口换成正方形 —— 这一条必须**先判**：下面那套「牌 / 点」
    // 的几何对菜单形态没有意义，而菜单一关就该回到它。
    let menu_open = lamp_menu_open(app, "main");

    // 展开态是一叠牌，折叠态是一列 / 一排格 —— 两套几何，见 config.rs。
    // 多灯模式下主灯只看全局（各组交给各自的灯），所以这里拿的是「主灯该画的组」。
    let groups = main_window_groups(settings, snapshot);
    // 折叠只看设置（同 `lamp_specs`）：折叠态没有悬停临时展宽这回事了。
    // 前端按同一个 `settings.collapsed` 渲染，两边不一致就会裁内容。
    let collapsed = settings.collapsed;
    // 待审批的气泡挂在牌子下面（见 `approval_area`）：有多条就多占一份高度。
    let bubble_h = approval_area(app);
    // 有未读留言 / 房间 @human 就多一格 / 一行（见 `lamp_mail_unread` 与
    // `lamp_chat_unread`）。**菜单形态下不画**：那一帧前端只画圆环，多留的
    // 高度会让圆环不在窗口中心。
    let mail = !menu_open && lamp_mail_unread(app, settings.lamp_show_mail) > 0;
    let chat = !menu_open && lamp_chat_unread(app, settings.lamp_show_mail) > 0;
    let extras = usize::from(mail) + usize::from(chat);
    let (width, height) = if menu_open {
        // 菜单形态：正方形，圆环居中。牌和气泡都不画（前端也只画圆环 + 中心那颗
        // 灯珠），所以**不叠** approval_area —— 叠上去圆环就不在窗口中心了。
        config::menu_window_size()
    } else {
        let (width, height) = if collapsed {
            // 折叠态里没有牌面，被截断的组那枚 `+N` 得自己占一个点位。
            // 少算一枚，那枚角标就落在窗口外面 —— 而折叠态最不该出的就是这种错：
            // 看不见的东西，人不会想到去查。
            // 暂停角标不在这里：它是灯体内部最上沿的绝对定位徽标
            // （`.lamp-flag`），不占点位，所以切换穿透不该让窗口变宽、把整排灯珠推偏。
            //
            // **点数和角标都按未截断的可见组数算**：`groups` 已经被 `max_signs` 截过，
            // 拿它的长度喂 `more_badge` 会恒得 0 —— 超过上限时那枚 `+N` 就被裁掉了
            // （issue #7）。`folded_size` 内部按同一个上限夹点数、`more_badge` 按它判角标。
            // 多灯模式下主灯只剩一颗全局灯，没有「多出来几组」可言。
            let visible = if per_group_active(settings, snapshot) {
                0
            } else {
                visible_group_names(settings, snapshot).len()
            };
            // 信格、聊格和 `+N` 都是「额外一格」，三枚可能同时在，所以一起数
            // （见 `MAX_BADGES`）。前端按同一个条件决定画不画，差一格就被窗口裁掉。
            let badges = config::more_badge(visible, settings.max_signs) + extras;
            settings.folded_size(visible, badges)
        } else {
            settings.window_size_with_extras(&sign_heights(settings, &groups), extras)
        };

        // **折叠态要一份宽度下限**：折叠窗口的宽是「折叠格宽 + 留白」（22 档只有
        // 50、带组名也就 130 上下），卡片会被挤成一条 —— 见
        // `config::APPROVAL_BUBBLE_W` 那段，用户报的原话是「审批卡片有点小」。
        //
        // **展开态不加**：`size × 7 + 留白` 本来就放得下，而那里的卡片是用户
        // 已经认可的样子。加宽本身不让灯跑 —— 位移由 `place_for_bubble` 精确补偿。
        let width = if bubble_h > 0 && collapsed {
            width.max(config::APPROVAL_BUBBLE_W)
        } else {
            width
        };
        (width, height + bubble_h)
    };

    // 和上次设下去的尺寸一样就收工。**这是热路径**：拿缓存比，不问窗口。
    // `force` 只在用户主动改设置时为 true —— 那条路上「缓存说没变」不可信，
    // 前端已经重画了，必须再设一次（见 `sync_layout`）。
    let (previous, scale, shift, bubble_on, bubble_top) = {
        let handle = app.state::<SharedGeometry>();
        let mut geometry = handle.lock().expect("geometry poisoned");
        // 「这一帧有没有气泡」要在早退之前记下来：尺寸没变的那一帧什么都不做，
        // 但状态位必须跟当前事实一致，否则下一帧会照着旧结论选错路径。
        let was_bubble = geometry.bubble_on;
        geometry.bubble_on = bubble_h > 0;
        if !force && geometry.size == Some((width, height)) {
            return;
        }
        let previous = geometry.size;
        geometry.size = Some((width, height));
        (previous, geometry.scale, geometry.bubble_shift, was_bubble, geometry.bubble_top)
    };

    let _ = window.set_size(LogicalSize::new(width, height));
    // 尺寸变了才可能越界，所以放在这个分支里。
    //
    // **`was_menu` 这一半不能省**：菜单关掉那一帧 `menu_open` 已经是 false 了，
    // 只按它判断的话，关闭会走 `keep_on_screen` 的「贴边往里长」—— 而打开走的是
    // 居中扩展，两者不对称，灯就会往左上偏一截（196→174 差 22 宽，一半是 11px；
    // 高度差 141，一半是 70px）。一次偏这么多，用户一眼就看得出来。
    // 判据用「上一次设下去的尺寸是不是菜单尺寸」，而不是再加一个状态位。
    let was_menu = previous == Some(config::menu_window_size());
    if menu_open || was_menu {
        // 菜单是**以窗口中心为基准**扩大的：灯原地展开成一个圆环，而不是从左上角
        // 长出去（那样圆环会整体偏向右下，看着像灯跳了一下）。
        // 不能走 `keep_on_screen` —— 它的 `grow_away_from_edges` 会按「贴边就往里
        // 长」再挪一次，和这里的居中偏移叠起来，圆环就歪了。
        center_grow(&window, previous, (width, height), scale);
        // 菜单形态不画气泡，内容偏移必须归零：否则下次退出菜单，那块内容会被
        // 上一次审批留下的偏移顶着、牌不在窗口正中。
        set_bubble_shift(app, &window, 0, scale);
    } else if needs_bubble_geometry(bubble_h, shift, bubble_on) {
        // 审批气泡这条：窗口可以为卡片加宽，但**牌在屏幕上不许动**（判据见
        // `needs_bubble_geometry`）。`bubble_top` 是撑开前记下的那条顶边，
        // 收拢时靠它把纵向也还原。
        place_bubble(
            app,
            &window,
            BubbleFrame {
                size: (width, height),
                previous,
                shift,
                open: bubble_h > 0,
                top: bubble_top,
            },
            scale,
        );
    } else {
        keep_on_screen(&window, width, height, previous, scale);
    }
}

/// 一帧气泡几何的输入。凑成一个结构体只是为了让 `place_bubble` 的参数不至于
/// 长到 clippy 也要说话（8 个），并不是「有状态的东西」。
#[derive(Clone, Copy)]
struct BubbleFrame {
    /// 这一帧要设下去的逻辑尺寸。
    size: (u16, u16),
    /// 上一帧设下去的（用来反算牌现在在哪儿）。
    previous: Option<(u16, u16)>,
    /// 上一帧让出去的内容偏移（物理像素）。
    shift: i32,
    /// 这一帧还有没有气泡（纵向锚点留着还是作废）。
    open: bool,
    /// 撑开前窗口的顶边（物理像素）。
    top: Option<i32>,
}

/// 这一帧要不要走「气泡」那条几何路径（`place_bubble`）而不是 `keep_on_screen`。
///
/// 判据是**三个「或」**，缺一个就有一类漏网：
/// - `bubble_h > 0`：气泡刚出现 / 又多了一条，窗口要长；
/// - `shift != 0`：上一次撑开时窗口被屏幕挤过，牌正被偏移顶着；
/// - `was_bubble`：**气泡刚消失的那一帧**。这时 `bubble_h` 和 `shift` 都已经归零，
///   前两条全不成立 —— 0.6.16 就漏在这里：它掉进 `keep_on_screen`，而那一条只夹紧
///   不改原点，窗口从 320 缩回折叠宽时左边缘不动，牌就永久左移半个差值。
///   （中段最明显，因为贴边时 `shift != 0` 恰好把那一路救了回来。）
fn needs_bubble_geometry(bubble_h: u16, shift: i32, was_bubble: bool) -> bool {
    bubble_h > 0 || shift != 0 || was_bubble
}

/// 气泡把窗口加宽 / 缩回时，**牌在屏幕上不动**。几何在
/// `geometry::place_for_bubble`，这里只负责「告诉谁」。
///
/// 顺序有讲究：
/// 1. **先**把新偏移写进前端（CSS 变量 `--bubble-shift`）；
/// 2. 再移动窗口；
/// 3. 最后把物理偏移记回 `SharedGeometry`，下一次靠它反算牌在哪儿。
///
/// 第 1 步必须用 `eval` 而不是事件：事件走 IPC，落地时窗口早就移完了 —— 中间那
/// 一两帧牌会先跳出去再补回来，正是用户报的「审批弹出来灯会移动」。
/// `evaluateJavaScript` 在 WKWebView 上是同步执行的，排在 `set_position` 之前
/// 就能保证同一帧里「窗口让开 + 内容补上」一起生效。
fn place_bubble(
    app: &tauri::AppHandle,
    window: &tauri::WebviewWindow,
    frame: BubbleFrame,
    scale: f64,
) {
    let (Some(previous), Ok(position)) = (frame.previous, window.outer_position()) else {
        return;
    };
    let Some(bounds) = geometry::screen_bounds(window) else {
        return;
    };
    let to_physical = |(w, h): (u16, u16)| {
        (
            (w as f64 * scale).round() as i32,
            (h as f64 * scale).round() as i32,
        )
    };
    // 纵向的锚点是**撑开前**那条边。第一次撑开时还没有，就拿当下的位置充当 ——
    // 并且立刻记下来：后面每一帧（加高一条、收拢）都从这一个数重算，不层层传递。
    let anchor = frame.top.unwrap_or(position.y);
    let ((x, y), next) = geometry::place_for_bubble(
        (position.x, position.y),
        to_physical(previous),
        to_physical(frame.size),
        frame.shift,
        Some(anchor),
        bounds,
    );
    // 先补内容、再动窗口：见上面那段的第 1 步。
    set_bubble_shift(app, window, next, scale);
    {
        let handle = app.state::<SharedGeometry>();
        let mut geometry = handle.lock().expect("geometry poisoned");
        // 撑着的期间记锚点（`true`），收拢之后就作废（`false`）—— 下次撑开
        // 重新取一次当下的位置，不会用到上一轮气泡留下的旧数。
        geometry.bubble_top = if frame.open { Some(anchor) } else { None };
    }
    if (x, y) != (position.x, position.y) {
        move_lamp(window, (x, y));
    }
}

/// 移动主灯窗，**并记下「这个位置是我们自己设的」**（见 `Geometry::own_move`）。
///
/// 所有程序性移动都走这里：贴合审批气泡、菜单居中、夹回屏内、贴边吸附。用户拖动
/// 走的是系统原生拖动，不经过这儿 —— 那份记录正是两者的分界线。
fn move_lamp(window: &tauri::WebviewWindow, position: (i32, i32)) {
    window
        .app_handle()
        .state::<SharedGeometry>()
        .lock_or_recover()
        .own_move = Some(position);
    let _ = window.set_position(tauri::PhysicalPosition::new(position.0, position.1));
}

/// 把「内容要在窗口里右移多少」写进 CSS 变量 `--bubble-shift`（见 `lamp.css`）。
///
/// 0 的时候**删掉那条属性**而不是写 `0px`：CSS 那边本来就有 `0px` 的缺省值，
/// 删掉之后这块内容回到它自然的居中位置，不留一个可能过期的内联变量。
fn set_bubble_shift(app: &tauri::AppHandle, window: &tauri::WebviewWindow, physical: i32, scale: f64) {
    app.state::<SharedGeometry>().lock_or_recover().bubble_shift = physical;
    let css = (physical as f64 / scale).round() as i32;
    let script = if css == 0 {
        "document.documentElement.style.removeProperty('--bubble-shift')".to_string()
    } else {
        format!("document.documentElement.style.setProperty('--bubble-shift','{css}px')")
    };
    // 失败要说一声：这个数直接决定「牌有没有动」，静默失败只会表现成「灯偶尔跳一下」，
    // 没有一行日志根本查不到是哪一步没写进去。
    if let Err(err) = window.eval(script) {
        eprintln!("[signalhub] 写 --bubble-shift 失败: {err}");
    }
}

/// 某一盏灯上的圆环菜单是不是开着（记 label，多灯下各算各的）。
fn lamp_menu_open(app: &tauri::AppHandle, label: &str) -> bool {
    app.state::<SharedUi>()
        .lock_or_recover()
        .menu
        .as_deref()
        == Some(label)
}


/// 设置窗的 label。`tauri.conf.json` 与 `capabilities/default.json` 里必须一致。
const SETTINGS_LABEL: &str = "settings";

/// 按需建窗的专用线程。
///
/// **为什么不在调用方就地建**：`WebviewWindowBuilder::build()` 在 Windows 上会走
/// `webview2_com::wait_with_pump` —— 一个**嵌套的 Windows 消息泵**。而 `open_settings`
/// 是一条 IPC 命令，它就跑在 WebView2 的消息回调里：在回调内部再泵一层消息循环去等
/// 它自己，回调不返回它就不返回，两边互等 —— **点一下「设置」整机冻住**。这条和
/// 灯窗那一条是同一个坑（见 [`lamp_worker`]），解法也一样：把建窗挪到一条没人借的
/// 线程上。macOS 上不会冻，但也没有理由为它留一条只有那个平台安全的路径。
fn window_worker() -> &'static std::sync::mpsc::Sender<Box<dyn FnOnce() + Send>> {
    use std::sync::{mpsc, OnceLock};

    static QUEUE: OnceLock<mpsc::Sender<Box<dyn FnOnce() + Send>>> = OnceLock::new();

    QUEUE.get_or_init(|| {
        let (tx, rx) = mpsc::channel::<Box<dyn FnOnce() + Send>>();
        std::thread::spawn(move || {
            // 通道一直活到进程结束（`QUEUE` 是静态的），所以这里不会提前退出
            for job in rx {
                job();
            }
        });
        tx
    })
}

/// 从 `tauri.conf.json` 里那份窗口配置建一个窗口。
///
/// **几何、URL、capability 的 label 全都还是配置里那一份**：`create: false` 只是
/// 「启动时别建」，不是「另写一份 builder」—— 否则窗口尺寸就有了两处真值
/// （见 §4.1 那条「灯窗不能顺手也开 resizable」的教训）。
fn build_window_from_config(app: &tauri::AppHandle, label: &str) -> Option<tauri::WebviewWindow> {
    let config = app
        .config()
        .app
        .windows
        .iter()
        .find(|window| window.label == label)?
        .clone();
    match tauri::WebviewWindowBuilder::from_config(app, &config) {
        Ok(builder) => match builder.build() {
            Ok(window) => Some(window),
            Err(err) => {
                eprintln!("[signalhub] 建窗 {label} 失败: {err}");
                None
            }
        },
        Err(err) => {
            eprintln!("[signalhub] 读窗口配置 {label} 失败: {err}");
            None
        }
    }
}

/// 拿到设置窗；没有就先建出来，再在新线程之外执行 `after`。
///
/// 三件事是有序的、缺一不可：
/// 1. **已经建过就直接用** —— 关窗只是 hide，所以这只在第一次是真的。
/// 2. **建窗和「用它」在同一个 worker 上串行**：`show()` / `set_focus()` 要等窗口
///    真的存在，而它是异步建出来的。
/// 3. **连带把事件挂上**（`wire_settings_window`）—— 关窗只隐藏这条规则以前在
///    `setup` 里挂，现在窗口那时还不存在，必须跟着创建走。
fn with_settings_window(
    app: &tauri::AppHandle,
    after: impl FnOnce(&tauri::AppHandle, &tauri::WebviewWindow) + Send + 'static,
) {
    if let Some(window) = app.get_webview_window(SETTINGS_LABEL) {
        after(app, &window);
        return;
    }
    let handle = app.clone();
    let job = window_worker().send(Box::new(move || {
        // worker 上再查一次：连点两下「设置」会排两个任务，第二个进来时窗口已经在了
        let window = match handle.get_webview_window(SETTINGS_LABEL) {
            Some(window) => window,
            None => {
                let Some(window) = build_window_from_config(&handle, SETTINGS_LABEL) else {
                    return;
                };
                wire_settings_window(&window);
                // 标题在配置里是中文，是静态的 —— 第一次建出来时按当前语言改一次
                // （之后语言再变由 `apply_lang` 兜）。
                let _ = window
                    .set_title(lang::text(current_lang(&handle)).settings_window_title);
                window
            }
        };
        after(&handle, &window);
    }));
    if job.is_err() {
        eprintln!("[signalhub] 建窗任务投递失败（worker 线程已经没了）");
    }
}

/// 「下次设置窗建出来时先翻到这一页」。
///
/// **为什么需要它，而不是只发一个事件**：设置窗是 `create: false` 按需建的，第一次
/// 打开时窗口刚建好、React 还没挂载，那一刻 `emit(SETTINGS_TAB_EVENT)` 会送给一个
/// 还没有监听者的 webview —— 事件就丢了。表现正是「点了『重命名…』，设置窗开了但
/// 停在原来那页」，而且不报任何错。所以 Rust 这边替它留一张纸条（和前端那张
/// localStorage 纸条同一个思路，方向反过来），前端挂载时用
/// `take_pending_settings_tab` 取走。窗口已经挂载之后的翻页仍然走事件，快且不用取。
type PendingSettingsTab = std::sync::Mutex<Option<String>>;

#[tauri::command]
fn take_pending_settings_tab(state: tauri::State<'_, PendingSettingsTab>) -> Option<String> {
    // `take` 而不是读：同一次意图只该被执行一次
    state.lock_or_recover().take()
}

/// 「打开设置，并且翻到某一页」那个事件的 id。
///
/// **与前端 `src/lib/settingsIntent.ts::OPEN_TAB_EVENT` 逐字一致** —— 两边各写
/// 一份字符串是刻意的（Rust 读不到 TS 常量），改名要一起改，否则表现是「点了
/// 重命名，设置窗开了但停在原来那页」，没有任何报错。
const SETTINGS_TAB_EVENT: &str = "signalhub://settings-tab";

/// 打开设置并翻到某一页。
///
/// 为什么要事件：`reveal_settings` 只是 `show()`（组件一个窗口生命周期只挂载一次），
/// 翻页只能靠「窗口显形之后再告诉它」。前端自己的入口走 localStorage 那张纸条
/// （同源两窗口共享），而灯上的原生右键菜单在 Rust 这边，写不了 localStorage，
/// 只能走事件 + 那份额外的 `PendingSettingsTab`。
pub(crate) fn reveal_settings_tab(app: &tauri::AppHandle, tab: &str) {
    // **先存纸条再建窗**：建窗和挂载是异步的，前端挂载时来取必须已经取得到。
    *app.state::<PendingSettingsTab>().lock_or_recover() = Some(tab.to_string());
    let tab = tab.to_string();
    with_settings_window(app, move |app, window| {
        present_settings(app, window);
        // 已经挂载过的情况（第二次以后打开）靠这条事件，快；第一次那条会被
        // 挂载时取的纸条兜住，两者读的是同一份意图。
        let _ = app.emit(SETTINGS_TAB_EVENT, tab);
    });
}

/// 由命令和托盘菜单共用。
pub(crate) fn reveal_settings(app: &tauri::AppHandle) {
    with_settings_window(app, present_settings);
}

/// 把设置窗显示到前台。
///
/// 灯球应用是 Accessory 策略（不占 Dock），这种策略下窗口不会主动到前台 ——
/// 打开设置时临时切回 Regular，关掉时再切回去（见 `inbox::restore_activation`）。
///
/// **`app` 在非 macOS 上确实用不到**（那一句 `set_activation_policy` 被 cfg 掉了）。
/// 不写成 `_app`：改名要跟着改 macOS 那一行，读起来像「参数没人要」。用
/// `cfg_attr` 放行更准确 —— 注意这是**编译期才看得见的分支**，本机（macOS）
/// 跑 clippy 永远绿，Linux / Windows 的 CI 才会红。
#[cfg_attr(not(target_os = "macos"), allow(unused_variables))]
fn present_settings(app: &tauri::AppHandle, window: &tauri::WebviewWindow) {
    #[cfg(target_os = "macos")]
    let _ = app.set_activation_policy(tauri::ActivationPolicy::Regular);

    let _ = window.show();
    let _ = window.set_focus();
}

/// 这次上报该活多久：**显式给的 > 用户为这个状态设的 > 内置默认**（见 `state_ttl`）。
///
/// 单独一个函数而不是把设置传进 `apply`：`apply` 是在**持着状态锁**的时候调的，
/// 而设置是另一个锁 —— 在那里再去拿它，就多了一处锁序要维护。
fn report_ttl(app: &tauri::AppHandle, req: &Report) -> Duration {
    state_ttl(req.state, req.ttl_ms, &current_settings(app))
}

/// 改状态 -> 有变化才推前端。返回最新快照，省掉前端再拉一次。
fn mutate(
    app: &tauri::AppHandle,
    store: &tauri::State<'_, SharedStore>,
    f: impl FnOnce(&mut Store, Instant) -> bool,
) -> Snapshot {
    let now = Instant::now();
    let (changed, snapshot) = {
        let mut guard = store.lock().expect("state store poisoned");
        let changed = f(&mut guard, now);
        (changed, guard.snapshot())
    };
    if changed {
        notify::push(app, &snapshot);
    }
    snapshot
}

/// 记下主窗口的缩放比，之后跟着 DPI 变化更新。
///
/// 缩放比原本每次推送都要问窗口（`scale_factor()` 是**阻塞主线程的同步往返**），
/// 而 `apply_window_size` 在状态热路径上。取一次、随 `ScaleFactorChanged` 更新，
/// 热路径上就再也不用问窗口了（见 `SharedGeometry`）。
///
/// 只在启动时调一次；`apply_settings` 必须排在它后面 —— 否则第一次算尺寸时缓存里
/// 还是默认的 1.0，在 2× 屏上会把窗口的物理尺寸算错一半。
fn wire_main_window(app: &tauri::App) {
    let Some(window) = app.get_webview_window("main") else {
        return;
    };

    let scale = window.scale_factor().unwrap_or(1.0);
    app.state::<SharedGeometry>()
        .lock()
        .expect("geometry poisoned")
        .scale = scale;

    let app_handle = app.handle().clone();
    window.on_window_event(move |event| {
        if let tauri::WindowEvent::ScaleFactorChanged { scale_factor, .. } = event {
            app_handle
                .state::<SharedGeometry>()
                .lock()
                .expect("geometry poisoned")
                .scale = *scale_factor;
        }
    });

    wire_snap(app.handle(), &window);
}

/// 拖完之后贴边吸附。**只吸左右**，且要用户在设置里打开（见 `Settings::snap_to_edge`）。
///
/// 「拖完了」为什么不用前端 mouseup：原生拖动（`startDragging`）由系统接管鼠标，
/// mouseup 会被拖动自己的事件循环吃掉、未必回得到 webview。改成听 `Moved` —— 拖动
/// 过程中它一路都在发，那就**等它安静 `SNAP_SETTLE_MS`**：这期间没有新的 `Moved`
/// 才动手（靠后台线程醒来后比一次「位置还是不是刚才那个」来判断）。
///
/// **同一条事件还兼管两件事**（都在吸边判断之前）：把「程序自己挪的」筛掉，
/// 以及让气泡的纵向锚点跟着用户拖动走。前者是必须的：贴合气泡、菜单居中这些
/// 移动也会发 `Moved`，被当成「用户拖完了」，220ms 后就会把灯吸到边上 —— 用户
/// 看到的正是「点了允许，灯自己挪了一下」。
fn wire_snap(app: &tauri::AppHandle, window: &tauri::WebviewWindow) {
    let app = app.clone();
    // 闭包里要用 `window`，但调用 `on_window_event` 本身又借着它 —— 所以先单独克隆
    // 一份给闭包用，别去动外面的 `window`。
    let handle = window.clone();
    window.on_window_event(move |event| {
        let tauri::WindowEvent::Moved(moved) = event else {
            return;
        };
        let moved = (moved.x, moved.y);
        {
            let state = app.state::<SharedGeometry>();
            let mut geometry = state.lock_or_recover();
            // 这个位置是我们自己刚设下去的：不是用户在拖，两件事都跳过。
            if geometry.own_move == Some(moved) {
                return;
            }
            // 用户在拖。气泡正撑着的时候，收拢时要回到的那条顶边得跟着走 ——
            // 否则答完那条审批，灯会跳回拖动之前的高度。
            if geometry.bubble_on {
                geometry.bubble_top = Some(moved.1);
            }
            // 之前那一次程序移动的记录作废：用户已经把它挪到别处了。
            geometry.own_move = None;
        }
        if !current_settings(&app).snap_to_edge {
            return;
        }
        // 先记下候选位置、丢到后台线程去等：事件回调在事件循环上，在这儿 `sleep`
        // 会把整个界面卡住。
        let app = app.clone();
        let window = handle.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(SNAP_SETTLE_MS));
            // 这段里又移动过 = 还在拖，放过这一次（等下一轮安静下来）
            let Ok(current) = window.outer_position() else {
                return;
            };
            if (current.x, current.y) != moved {
                return;
            }
            // 设置可能就在这 220ms 里被关掉了
            if !current_settings(&app).snap_to_edge {
                return;
            }
            snap_window(&window);
        });
    });
}

/// 把这个窗口吸到最近的左 / 右工作区边缘（够近才吸）。几何判断在 `snap_to_edges`。
fn snap_window(window: &tauri::WebviewWindow) {
    let (Ok(Some(monitor)), Ok(position), Ok(size)) = (
        window.current_monitor(),
        window.outer_position(),
        window.outer_size(),
    ) else {
        // 拿不到显示器信息（多屏拔插的瞬间、无头环境）就什么都不做
        return;
    };

    let area = monitor.work_area();
    let bounds = (
        (area.position.x, area.position.y),
        (
            area.position.x + area.size.width as i32,
            area.position.y + area.size.height as i32,
        ),
    );
    let size = (size.width as i32, size.height as i32);
    let snapped = snap_to_edges((position.x, position.y), size, bounds, SNAP_THRESHOLD_PX);
    if snapped != (position.x, position.y) {
        // 这一步也算「程序挪的」：否则它自己又会给自己排一次吸边（虽然结果是同一个
        // 位置，但白等 220ms、还多一次 `Moved`）。
        move_lamp(window, snapped);
    }
}

/// 一盏灯窗现在的矩形是否真的和某块屏有交集。
///
/// **不能只看 `is_visible()`**：窗口的坐标落在一块已经不在了的屏上时，NSWindow
/// 在 AppKit 眼里仍然是「可见」的 —— 托盘菜单的切换会先走「隐藏」那一支，
/// 用户点一下只看到什么都没发生的暗状态切换。加上这一条，第一下就能走「显示」
/// 那条路（夹回屏内 + 置前），不用点两次。
pub(crate) fn lamp_hits_any_screen(window: &tauri::WebviewWindow) -> bool {
    let (Ok(position), Ok(size)) = (window.outer_position(), window.outer_size()) else {
        // 拿不到几何信息时按「在屏上」处理：别把一次正常的隐藏误判成要显示
        return true;
    };
    let Some((bounds, _scale)) =
        geometry::nearest_screen(window.app_handle(), (position.x, position.y))
    else {
        // 拿不到显示器信息时同上
        return true;
    };
    let ((left, top), (right, bottom)) = bounds;
    let x1 = position.x.max(left);
    let x2 = (position.x + size.width as i32).min(right);
    let y1 = position.y.max(top);
    let y2 = (position.y + size.height as i32).min(bottom);
    x1 < x2 && y1 < y2
}

/// 把窗口夹回最近一块屏的工作区。
///
/// **为什么「显示灯」之前要做这件事**：长期运行中窗口坐标会被环境改掉 —— 睡眠
/// 唤醒、拔掉外接屏、改分辨率，都会让记着的坐标落到一块已经不存在的屏上。Tauri
/// 的 `show()` 只会按原坐标把它排到前面：窗口确实「显示了」，只是还在那块看不见的
/// 地方。`keep_on_screen` 只在尺寸变化时才跑，而这条路上尺寸根本没变，所以得在
/// 显示的入口自己夹一次。
fn clamp_window_on_screen(window: &tauri::WebviewWindow) {
    let (Ok(position), Ok(size)) = (window.outer_position(), window.outer_size()) else {
        return;
    };
    let Some((bounds, _scale)) =
        geometry::nearest_screen(window.app_handle(), (position.x, position.y))
    else {
        return;
    };
    let clamped = geometry::clamp_to_area(
        (position.x, position.y),
        (size.width as i32, size.height as i32),
        bounds,
    );
    if clamped != (position.x, position.y) {
        move_lamp(window, clamped);
    }
}

/// 把灯窗亮出来 —— `toggle_lamp` 的「显示」那一半。
///
/// 比 `show()` + `set_focus()` 多做三件事，分别对应「灯球消失后点显示也回不来」
/// 的三种真实状态：
/// 1. 窗口在屏外 —— 见 [`clamp_window_on_screen`]；
/// 2. 应用被隐藏了 —— Accessory 应用没有 Dock 图标，`NSApp` 隐藏时
///    `makeKeyAndOrderFront` 不会把它拉出来，而 tao 的 `set_focus()` 见到
///    `isVisible == false` 会直接跳过（见 `tao::...::set_focus`）；
/// 3. 窗口被 Mission Control /「显示桌面」挪走或不在全屏 Space 上 —— 建窗时补的
///    `Stationary | FullScreenAuxiliary` 在显示时再确认一次。
pub(crate) fn reveal_lamp(window: &tauri::WebviewWindow) {
    clamp_window_on_screen(window);
    let _ = window.show();
    let _ = window.set_focus();
    #[cfg(target_os = "macos")]
    macos_finish_reveal(window);
}

/// 给悬浮灯补上 AppKit 的集合行为（macOS）。
///
/// `set_visible_on_all_workspaces(true)` 只加了 `CanJoinAllSpaces`：它挡不住
/// Mission Control /「显示桌面」把窗口挪走，也压不到别的 App 的全屏 Space 上。
/// 这里补两枚：
/// - `Stationary`：Mission Control / 显示桌面 不移动它；
/// - `FullScreenAuxiliary`：允许它和全屏应用出现在同一个 Space。
///
/// `hidesOnDeactivate` 也显式设为 false：NSWindow 默认就是 false，但这条窗口一旦
/// 被系统换过类型（或被谁改成 panel），失焦自动隐藏会让它「自己消失」。显式写死
/// 比依赖默认值可靠。
#[cfg(target_os = "macos")]
fn apply_lamp_behavior(ns_window: &objc2_app_kit::NSWindow) {
    use objc2_app_kit::NSWindowCollectionBehavior as Behavior;
    let behavior = ns_window.collectionBehavior()
        | Behavior::CanJoinAllSpaces
        | Behavior::Stationary
        | Behavior::FullScreenAuxiliary;
    ns_window.setCollectionBehavior(behavior);
    ns_window.setHidesOnDeactivate(false);
}

/// 把上面那份集合行为套到一盏灯窗上。主灯在 `setup`、组灯在 `lamps::TauriHost::open`
/// 建完窗之后各调一次。
#[cfg(target_os = "macos")]
pub(crate) fn harden_lamp_window(window: &tauri::WebviewWindow) {
    let handle = window.clone();
    on_main_for_lamp(window.app_handle(), move || {
        let Ok(ptr) = handle.ns_window() else { return };
        if ptr.is_null() {
            return;
        }
        // SAFETY: Tauri 返回的正是这扇窗的 NSWindow，只在主线程上读写。
        let ns_window: &objc2_app_kit::NSWindow =
            unsafe { &*ptr.cast::<objc2_app_kit::NSWindow>() };
        apply_lamp_behavior(ns_window);
    });
}

#[cfg(not(target_os = "macos"))]
pub(crate) fn harden_lamp_window(_window: &tauri::WebviewWindow) {}

/// macOS 的「显示」收尾：取消隐藏 → 激活 → 置前 → 再确认集合行为。
///
/// 必须在主线程做（AppKit 的要求）；`toggle_lamp` 可能从托盘菜单事件（主线程）
/// 或全局快捷键（另一条线程）进来，所以统一走 [`on_main_for_lamp`]。
#[cfg(target_os = "macos")]
fn macos_finish_reveal(window: &tauri::WebviewWindow) {
    let handle = window.clone();
    on_main_for_lamp(window.app_handle(), move || {
        let Some(mtm) = objc2::MainThreadMarker::new() else { return };
        let app = objc2_app_kit::NSApplication::sharedApplication(mtm);
        // Accessory 应用被隐藏时 show() 是出不来的：先取消隐藏，再激活。
        // `activateIgnoringOtherApps` 虽已标记弃用，但它仍是最稳的「不管前台是谁
        // 都把应用带到前面」的写法；新接口 `activate()` 在旧系统上没有。
        if app.isHidden() {
            app.unhide(None);
        }
        #[allow(deprecated)]
        app.activateIgnoringOtherApps(true);
        let Ok(ptr) = handle.ns_window() else { return };
        if ptr.is_null() {
            return;
        }
        // SAFETY: 同 `harden_lamp_window`：主线程上操作这扇窗的 NSWindow。
        let ns_window: &objc2_app_kit::NSWindow =
            unsafe { &*ptr.cast::<objc2_app_kit::NSWindow>() };
        apply_lamp_behavior(ns_window);
        // 应用没抢到激活时，makeKeyAndOrderFront 可能不把窗口提到最前；
        // orderFrontRegardless 不看应用是否活跃，一定排到同层级最前。
        ns_window.orderFrontRegardless();
    });
}

/// 把 AppKit 调用投到主线程。已经在主线程时直接执行（同步），否则排队。
#[cfg(target_os = "macos")]
fn on_main_for_lamp(app: &tauri::AppHandle, f: impl FnOnce() + Send + 'static) {
    if objc2::MainThreadMarker::new().is_some() {
        f();
        return;
    }
    if let Err(err) = app.run_on_main_thread(f) {
        eprintln!("[signalhub] 投递到主线程失败: {err}");
    }
}

/// 设置窗被关掉时只隐藏、不销毁，下次打开不用重建；同时把激活策略切回
/// Accessory，免得应用一直占着 Dock 图标。
///
/// **在窗口建出来之后调**（见 `with_settings_window`），不再是 `setup` 里一次挂好：
/// 设置窗是 `create: false` 按需创建的，`setup` 那一刻它还不存在。这条规则必须
/// 跟着创建走 —— 漏了它的表现是「关掉设置窗之后应用一直留在 Dock 里」。
fn wire_settings_window(window: &tauri::WebviewWindow) {
    let window_handle = window.clone();
    window.on_window_event(move |event| {
        if let tauri::WindowEvent::CloseRequested { api, .. } = event {
            api.prevent_close();
            let _ = window_handle.hide();
            // 收件箱可能还开着 —— 那个窗口也需要 Regular / 焦点，不能在这里
            // 无条件退回 Accessory。判断收在 `inbox::restore_activation` 一处。
            inbox::restore_activation(window_handle.app_handle());
        }
    });
}

/// 崩了要留下一条记录。
///
/// **为什么需要**：release 用 `panic = "abort"`（理由见 Cargo.toml），进程会直接
/// 消失 —— 而灯球没有 Dock 图标、也没有窗口，用户看到的只是圆点不见了。没有这条
/// 记录的话，「应用为什么自己退了」就完全查不出来；而它是常驻应用，静默退出是
/// 最容易被当成「我没注意到」的那类故障。
///
/// `panic = "abort"` 下 hook **照样会跑**，跑完才 abort，所以这里来得及落盘。
///
/// 写进 `~/.signalhub/hooks.log`（和 hook 事件共用那份带轮转的日志）—— 那是用来
/// 排查的地方，多一种条目比多一个文件好找。同时打一份到 stderr，从终端启动时
/// 一眼能看见。
fn install_panic_hook() {
    std::panic::set_hook(Box::new(|info| {
        // hook 里**绝不能再 panic**（双 panic 直接 abort，且什么都来不及记），
        // 所以全程 `let _ =` / `unwrap_or_else`，不给它第二次出错的机会。
        let message = info
            .payload()
            .downcast_ref::<&str>()
            .map(|text| (*text).to_string())
            .or_else(|| info.payload().downcast_ref::<String>().cloned())
            .unwrap_or_else(|| "（读不出 panic 信息）".to_string());
        let place = info
            .location()
            .map(|location| format!("{}:{}", location.file(), location.line()))
            .unwrap_or_else(|| "未知位置".to_string());

        config::append_hook_log(&format!(
            "{} [panic] {message} @ {place}\n",
            config::utc_hms()
        ));
        eprintln!("[signalhub] 崩溃：{message} @ {place}");
    }));
}

/// macOS / iOS：WebKit 的内容进程（`com.apple.WebKit.WebContent`）被系统回收之后
/// 把 webview 重新载入。
///
/// **为什么必须要这一条**：灯球是「透明无边框 + 无 Dock 图标」的常驻窗口，它的内容
/// 全在 WebKit 的内容进程里。那个进程在**长时间空闲 / 内存压力 / 睡眠唤醒**之后会被
/// macOS 杀掉。内容进程一死，透明窗口里剩下的就只有透明 —— 视觉上等于「悬浮窗自己
/// 消失了」；窗口和进程都还在（托盘里点隐藏 / 显示只是把一个空壳来回排到前面，
/// 所以怎么点都看不到东西），只有重启应用才回得来。
///
/// wry 会把系统的 `webViewWebContentProcessDidTerminate:` 转成这个可选钩子，**但
/// 不会自己重载**（`wry/src/wkwebview/navigation.rs` 里没有处理器就什么都不做）。
/// 所以这里必须显式挂上：重新载入相当于把灯的一次性初始化再走一遍 —— 页面重新挂载、
/// 重新拉 `get_state` / `get_approvals`，内容（和设置）原样回来。
#[cfg(any(target_os = "macos", target_os = "ios"))]
fn recover_terminated_webview<R: tauri::Runtime>(webview: &tauri::Webview<R>) {
    let label = webview.label().to_string();
    config::append_hook_log(&format!(
        "{} [webview] 内容进程被系统终止，重载 {}\n",
        config::utc_hms(),
        label
    ));
    if let Err(err) = webview.reload() {
        eprintln!("[signalhub] 重载 {label} 失败: {err}");
    }
}

/// 给 Builder 链上补「内容进程终止 → 重载」。
///
/// 写成扩展 trait 而不是在链里直接写 `#[cfg]`：别的平台（Linux / Windows）没有
/// `on_web_content_process_terminate` 这个方法，直接写会让那两边编不过。
trait WebviewRecovery {
    fn recover_webview_crashes(self) -> Self;
}

impl<R: tauri::Runtime> WebviewRecovery for tauri::Builder<R> {
    #[cfg(any(target_os = "macos", target_os = "ios"))]
    fn recover_webview_crashes(self) -> Self {
        self.on_web_content_process_terminate(recover_terminated_webview)
    }

    #[cfg(not(any(target_os = "macos", target_os = "ios")))]
    fn recover_webview_crashes(self) -> Self {
        self
    }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    // 第一件事就装它：后面任何一步崩了都要留下记录
    install_panic_hook();

    // 设置**必须在窗口创建之前**读好并注册，不能等到 `setup` 里（issue #24）。
    //
    // 前端一挂载就 `invoke("get_settings")`（见 `useSettings.ts`），而 `setup` 是在
    // 窗口创建**之后**才跑的 —— 中间有一段窗口期。Windows 上 WebView2 起得比后端快
    // （冷启动、盘慢、杀毒扫描）时，前端会抢在 `setup` 的 `manage()` 之前调用命令，
    // `state::<SharedSettings>()` 找不到状态，Tauri 直接 panic：
    //
    //   state() called before manage() for Arc<Mutex<Arc<Settings>>>   (tauri 2.12.2)
    //
    // `load_settings()` 不依赖 `AppHandle`，所以能提到这里；`.manage()` 在 `build()`
    // 里、窗口创建之前执行，前端再快也只能在那之后才拿得到 webview。
    let settings = config::load_settings();

    tauri::Builder::default()
        // 单实例要最先注册：多开会让端口文件和状态互相打架，表现为「灯球
        // 偶尔不动」这种极难排查的现象。
        .plugin(tauri_plugin_single_instance::init(|app, _argv, _cwd| {
            // 第二个实例起来时打开收件箱 —— 用户多半是点了应用图标 / `open -a`
            // 想看看「现在有什么要处理」。灯球本身一直可见，再把它 show 一遍没有信息量。
            crate::inbox::show(app);
        }))
        // 只记位置、不记尺寸：尺寸由设置和会话数决定，是程序自己管的，
        // 让插件跟着恢复会和 apply_window_size 打架。
        .plugin(
            tauri_plugin_window_state::Builder::default()
                .with_state_flags(tauri_plugin_window_state::StateFlags::POSITION)
                .build(),
        )
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_autostart::init(
            tauri_plugin_autostart::MacosLauncher::LaunchAgent,
            None,
        ))
        .plugin(tauri_plugin_global_shortcut::Builder::new().build())
        // 只用来选文件（拿路径）。读写和校验都在 Rust 侧的命令里。
        .plugin(tauri_plugin_dialog::init())
        // 自动更新。macOS 与 Windows 的 NSIS 安装版生效（见 update.rs 顶部）。
        .plugin(tauri_plugin_updater::Builder::new().build())
        // WebKit 内容进程被系统回收后要把页面重新载回来（见上面的
        // `WebviewRecovery`）：不挂的话透明灯窗会变成一块永远透明的壳。
        .recover_webview_crashes()
        // 设置排在最前：前端发出的第一条命令就是 `get_settings`，它必须已经在了
        // （issue #24，见 `run()` 开头那段注释）
        .manage(Arc::new(Mutex::new(Arc::new(settings))))
        .manage(SharedStore::new(Mutex::new(Store::default())))
        .manage(SharedUi::default())
        .manage(SharedGeometry::default())
        // 位置记忆从盘上读回来（`LampWindows::load`），这样组灯一开就在上次的位置
        .manage(Mutex::new(lamps::LampWindows::load()))
        .manage(SharedBind::default())
        // 实际监听端口 + 运行中的 token：心跳拿这两个核对盘上的 `port` / `token`
        // 还在不在（见 `SharedPort` 的注释与 issue #35）
        .manage(SharedPort::default())
        // 每个信号源「最近一次上报」的凭证：接入页要能回答「到底有没有在报」，
        // 而不是只说一句「文件写进去了」。
        .manage(Arc::new(receipts::Receipts::load()))
        // 统计从盘上读回来：灯球是常驻的，但「常驻」不等于「永不重启」——
        // 改设置、升级、崩了重来，用户对「今天等了多久」的期待是跨重启的。
        .manage(Arc::new(Mutex::new(stats::Stats::load())))
        // 启动时把上次的转发结果读回来：日志原来是纯内存的，重启一次界面就显示
        // 「从未触发」—— 用户重启一次就会以为转发坏了。
        .manage(outbound::load_log())
        // 每台物理灯「上一次成功发出去的颜色」（不落盘，重启后重新发一次）
        .manage(devices::SharedDevices::default())
        .manage(SharedPalette::default())
        .manage(alerts::LocalHour::default())
        .manage(Arc::new(lang::LocalLang::default()))
        // 最近一条告警通知说的是谁 —— 动作按钮回调时要用，见 alerts::LastAlert
        .manage(alerts::LastAlert::default())
        // 更新检查的结果（不联网，纯粹给界面读的一张快照）
        .manage(update::SharedUpdate::default())
        // 右键菜单只记「刚点的是哪一组」，见 menu.rs
        .manage(menu::Target::default())
        // 四个全局快捷键抢到了没有 —— 注册时算一次，设置 →「系统」页读它
        .manage(shortcuts::SharedShortcuts::default())
        // 专注倒计时的代号（取消上一个线程用，见 manual.rs）
        .manage(manual::SharedManual::default())
        // 「首次建出设置窗时先翻到哪页」，见 `PendingSettingsTab`
        .manage(PendingSettingsTab::default())
        .manage(watches::Watches::default())
        // 等用户点的那些审批（灯上的气泡读它，见 approvals.rs）。
        // 历史落到 `~/.signalhub/approvals/`；拿不到目录就只在内存里 —— 功能不受影响。
        .manage(std::sync::Arc::new(approvals::Registry::new(
            approval_log::dir().ok(),
        )))
        // 多机中枢的健康状态（轮询线程写，「多机」页读，见 remote.rs）
        .manage(remote::registry())
        // Call Me 的拉取状态（轮询线程写，「留言」页读，见 callme.rs）
        .manage(callme::state())
        // 聊天室（M2）：房间列表、最近发言与 @human 未读（同一个轮询线程写，见 rooms.rs）
        .manage(rooms::state())
        // 可选的本机收信服务。默认不开，只有用户在「Call Me → 服务器」点启动。
        .manage(callme_local::state())
        // Windows 通知身份注册的结果。放进 manage 链而不是 setup 里，是为了让
        // 前端抢在 setup 跑完之前调 `get_notify_permission` 也读得到一份确定的状态。
        .manage(win_toast::ToastBackend::new(None))
        .invoke_handler(tauri::generate_handler![
            get_state,
            set_state,
            send_test_report,
            dev_report,
            dev_clear_sessions,
            dev_callme_inject,
            dev_callme_clear,
            dev_open_inbox,
            set_paused,
            get_settings,
            state_ttl_defaults,
            set_settings,
            export_settings,
            import_settings,
            get_endpoint,
            open_docs,
            open_releases,
            open_notification_settings,
            get_os,
            open_url,
            open_app_dir,
            open_settings,
            take_pending_settings_tab,
            toggle_inbox,
            hide_inbox,
            open_inbox_tab,
            jump_to_session,
            mute_group,
            get_toggles,
            set_autostart,
            uninstall_preview,
            uninstall_app,
            set_pass_through,
            set_stage,
            get_stats,
            get_history,
            get_timeline,
            get_messages,
            get_outbound_log,
            get_shortcuts,
            get_approvals,
            get_approval_history,
            get_events,
            watch_session,
            unwatch_session,
            get_watches,
            decide_approval,
            get_notify_permission,
            get_notify_backend,
            ensure_notify_backend,
            request_notify_permission,
            test_notification,
            detect_agents,
            custom_agents_info,
            open_custom_agents,
            add_custom_agent,
            agent_receipts,
            get_hook_log,
            update::get_update_state,
            update::check_update,
            update::install_update,
            install_agent_hooks,
            install_agent_http_hooks,
            set_approval_gate,
            list_collectors,
            set_collector,
            list_machines,
            probe_machine,
            get_finished,
            ack_finished,
            get_callme,
            callme_probe,
            callme_add_source,
            callme_revoke_source,
            callme_rename_source,
            callme_delete_source,
            callme_restore_source,
            callme_delete_message,
            callme_local_status,
            callme_local_start,
            callme_local_stop,
            callme_poll_now,
            callme_mark_read,
            get_rooms,
            get_room_messages,
            rooms_send_message,
            rooms_revoke_message,
            rooms_clear_room,
            rooms_mark_read,
            uninstall_agent_hooks,
            try_agent,
            diagnose,
            toggle_collapsed,
            reset_lamp_positions,
            set_lamp_menu,
            clear_session,
            clear_all_sessions,
            open_session_dir,
            test_hooks,
            test_hook,
            open_group_menu,
            open_lamp_menu,
            set_palette_colors,
            set_local_clock,
            set_lang,
            quit
        ])
        .setup(|app| {
            // macOS：变成「配件应用」，不出现在 Dock 和 Cmd-Tab 里。
            // 配置里的 skipTaskbar 在 macOS 上无效，隐藏 Dock 图标只能靠这个。
            #[cfg(target_os = "macos")]
            app.set_activation_policy(tauri::ActivationPolicy::Accessory);

            // 设置已经在 Builder 链上注册过了（见 `run()` 开头，issue #24）。
            // 这里从状态里读回来，而不是再 `load_settings()` 一次 —— 读两次会让
            // 内存里这份和 `server::Shared` 拿到的那个 `Arc` 各走各的。
            let settings = current_settings(app.handle());

            // **先取一次缩放比**（唯一的同步查询），再套用尺寸：否则
            // `apply_window_size` 会拿默认的 1.0 去算物理尺寸，在 2× 屏上把
            // 窗口夹到错的位置。之后热路径只用缓存的值。
            wire_main_window(app);

            // 先套用尺寸和置顶，再显示：否则会先按配置里的默认尺寸闪一下
            let initial = app
                .state::<SharedStore>()
                .lock()
                .expect("state store poisoned")
                .snapshot();
            apply_settings(app.handle(), &settings, &initial);
            if let Some(window) = app.get_webview_window("main") {
                window.set_visible_on_all_workspaces(true)?;
                harden_lamp_window(&window);
                window.show()?;
            }

            // 审批历史超过保留期的文件删掉。启动时做一次就够 —— 它不是实时要求。
            let now_ms = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|duration| duration.as_millis() as u64)
                .unwrap_or(0);
            approval_log::prune(now_ms);
            events::prune(now_ms);

            // token 建不出来说明 ~/.signalhub 不可写。这是无法降级的配置问题，
            // 让启动直接失败并打出来，好过一个「能启动但上报接口静默不工作」的 app。
            let token = config::load_or_create_token()?;
            // 自愈用的副本：心跳要拿**运行中这个值**把 token 写回去，而不是让
            // `load_or_create_token` 在读不到时另生成一个（那会全线 401）。
            app.manage(Arc::new(token.clone()));

            // 通知器只有一个构造入口（notify::compose），它把窗口尺寸、统计、
            // 托盘图标、系统通知、出站钩子、推事件这几件事一起管起来。
            let notify: Notifier = notify::compose(app.handle().clone());
            app.manage(notify.clone());

            // Windows 的通知身份必须在**第一条通知之前**注册好：插件会把通知发给
            // `tauri.conf.json` 的 identifier，而这个 AUMID 只有开始菜单快捷方式
            // 带着它时系统才肯投递。portable zip 没有安装器，缺的正是这一步
            // （见 win_toast.rs 与 issue #25）。失败不阻断启动，记进状态让设置页
            // 说清楚，并提供「重新注册」。
            if let Err(err) = win_toast::ensure(&app.config().identifier) {
                eprintln!("[signalhub] Windows 通知身份注册失败：{err}");
                app.state::<win_toast::ToastBackend>().set(Some(err));
            }

            alerts::ensure_permission(app.handle(), &settings);
            // 通知上的动作按钮（已知晓 / 静音该组）。注册类型和挂处理函数
            // 必须一起做，只做一半的表现是「按钮从来没见过」且不报错。
            alerts::wire_actions(app.handle());

            // 全局快捷键。**不阻断启动**：抢不到一个组合不该让 app 起不来，
            // 而且抢不到这件事会记进状态、在设置 →「系统」页明说出来 —— 一个
            // 按了没反应的键比一个「这一个没生效」的说明糟得多。
            let registered = shortcuts::register_all(app.handle());
            // 打一行：不开设置窗口时，这是唯一能确认「快捷键到底抢到了没有」的地方。
            // 文案从注册结果派生，所以不会和真正生效的那个组合漂移。
            eprintln!(
                "[signalhub] 全局快捷键: {}",
                registered
                    .iter()
                    .map(|status| if status.ok {
                        status.label.clone()
                    } else {
                        format!("{}（没抢到）", status.label)
                    })
                    .collect::<Vec<_>>()
                    .join(" / ")
            );
            *app.state::<shortcuts::SharedShortcuts>()
                .lock()
                .expect("shortcut status poisoned") = registered;

            // 设置窗不在这里挂：它是 `create: false` 按需创建的，此刻还不存在。
            // 关窗只隐藏那条规则跟着创建走（`with_settings_window`）。
            inbox::wire(app);
            stage::wire(app);
            // 右键菜单是运行时构造的，`Menu` 自己没有事件回调 —— 只能挂在应用上，
            // 靠 id 分派。托盘菜单有它自己的回调，两边的 id 不重合，互不打扰。
            app.on_menu_event(|app, event| {
                menu::handle(app, event.id().as_ref());
            });
            tray::init(app.handle().clone())?;
            sweep::spawn(notify.clone(), app.state::<SharedStore>().inner().clone());
            // 内置采集器（B2）：一条采集器一条线程，自己在每一跳看开关。
            // 做不到的（不是 macOS）在 `spawn` 里直接返回，不会起空转的线程。
            for collector in collect::Collector::ALL {
                collector.spawn(app.handle().clone());
            }
            // 预设规则（B4）：一条线程、5 秒一拍，只读快照和设置。
            rules::spawn(app.handle().clone());
            // 更新检查是**静默**的后台任务（见 update.rs 顶部）：失败只写日志，
            // 绝不在用户没点过「检查更新」的时候弹东西。
            update::spawn_auto_check(app.handle().clone());
            // 审批列表变了就广播一次：灯上的气泡据此刷新。服务器那边**不持有
            // AppHandle**（见 `server::spawn` 的注释），所以这件事在这里挂进去。
            //
            // **还要重算布局**：气泡是挂在牌子下面的（见 `approval_area`），而
            // 「没人点、超时了」这条路上一次状态推送都没有 —— 只广播不重算的话，
            // 窗口会一直留着一块空出来的地方。
            {
                let handle = app.handle().clone();
                app.state::<approvals::SharedApprovals>()
                    .inner()
                    .on_change(std::sync::Arc::new(move || {
                        let _ = handle.emit(APPROVALS_EVENT, ());
                        let settings = current_settings(&handle);
                        let snapshot = current_snapshot(&handle);
                        // 审批条数变化只改高度，走增量即可。
                        sync_layout(&handle, &settings, &snapshot, false);
                    }));
            }

            // 审批过期得有人定时收，而且**收的时候要通知**（见 `expire_stale` 的
            // 注释）。正常超时由 `approve_request` 自己 `expire`；这条兜的是请求方
            // 中途断开那条路 —— handler 的 future 被丢掉，`expire` 永远不执行。
            // 一秒一扫：条目最多多留一秒，同时不会和 45 秒的精确边界抢跑。
            {
                let handle = app.handle().clone();
                tauri::async_runtime::spawn(async move {
                    loop {
                        tokio::time::sleep(std::time::Duration::from_secs(1)).await;
                        handle
                            .state::<approvals::SharedApprovals>()
                            .inner()
                            .expire_stale();
                    }
                });
            }
            server::spawn(
                notify.clone(),
                server::Shared {
                    // 全部取自 app 里 manage 的那几份 —— 各写一遍真值迟早会漂移
                    store: app.state::<SharedStore>().inner().clone(),
                    settings: app.state::<SharedSettings>().inner().clone(),
                    bind: app.state::<SharedBind>().inner().clone(),
                    receipts: app.state::<SharedReceipts>().inner().clone(),
                    lang: app.state::<SharedLang>().inner().clone(),
                    approvals: app.state::<approvals::SharedApprovals>().inner().clone(),
                    titles: Arc::new(session_titles::SharedTitleCache::default()),
                    port: app.state::<SharedPort>().inner().clone(),
                },
                token,
            );

            // 多机中枢（见 `remote.rs`）。**排在 `server::spawn` 之后**：它是纯
            // 出站轮询，不依赖本机的监听端口；而且 `notify` 已经被上面那个 move
            // 吃掉了，所以这里传的是克隆 —— 同一个组合版通知器（记统计、发通知、
            // 转发都在里面），不是另造一个。
            remote::spawn(
                app.state::<SharedStore>().inner().clone(),
                app.state::<SharedSettings>().inner().clone(),
                app.state::<SharedMachines>().inner().clone(),
                notify,
            );

            // Call Me（见 `callme.rs`）。纯出站轮询，不依赖 `notify`，所以放在
            // remote 之后；没配置服务器时线程只是空转，一个请求都不发。
            callme::spawn(
                app.handle().clone(),
                app.state::<SharedSettings>().inner().clone(),
                app.state::<callme::SharedCallMe>().inner().clone(),
                app.state::<rooms::SharedRooms>().inner().clone(),
            );

            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("error while building tauri application")
        .run(|app, event| {
            // 退出前把灯窗的位置落盘：用户拖完最后一个动作就退出时，那点位移还只在
            // 窗口里（见 `lamps::save_open_positions`）。
            if let tauri::RunEvent::Exit = event {
                // 卸载时目录已经删掉了：再落盘会把 lamp-positions.json 写回来，
                // 用户看到的就是「卸载完还留着一个文件夹」。
                if !uninstall::is_uninstalling() {
                    lamps::save_open_positions(app);
                }
            }
        });
}

#[cfg(test)]
mod tests {
    use super::{
        apply_cursor_ignore, combined_bytes, escape_kind, in_pass_through_scope,
        pass_through_labels, state_ttl_defaults, validate_settings, visible_groups,
        PassThroughEscape, SETTINGS_LABEL, TEST_REPORT_TTL_MS,
    };
    use crate::config::{GroupMeta, Settings, StateStyle, MAX_STATE_TTL_MS, MIN_STATE_TTL_MS};
    use crate::state::{state_ttl, GroupView, Report, Signal, Snapshot, Store};
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};
    use super::PoisonRecover;
    use super::needs_bubble_geometry;

    /// 审批气泡「收拢」那一帧必须走补偿路径 —— 而那一帧**两个数都是 0**。
    ///
    /// 这是「点了允许，灯的位置就跑了」的判据：少了 `was_bubble` 这一位，
    /// 收拢会掉进 `keep_on_screen`（只夹紧、不改原点），窗口缩回折叠宽时左边缘
    /// 不动，牌就停在半个差值以外。
    #[test]
    fn the_closing_frame_still_needs_the_bubble_path() {
        // 撑开 / 加高：气泡高度还在
        assert!(needs_bubble_geometry(132, 0, false), "刚撑开");
        // 撑着、且窗口被屏幕挤过
        assert!(needs_bubble_geometry(132, 96, true));
        // 收拢：两个数都归零，只有「上一帧撑着」这一位能救回来
        assert!(
            needs_bubble_geometry(0, 0, true),
            "收拢那一帧不能掉进 keep_on_screen"
        );
        // 真的没有气泡，就该走原来那条（夹紧 + 贴边长）
        assert!(!needs_bubble_geometry(0, 0, false));
    }

    /// 持锁 panic 毒化之后仍要能读出数据。UI 开关和设置快照都是「读多写少的快照」，
    /// 旧一点的数据远比整盏灯连锁崩好 —— issue #24 就是这么死的。
    #[test]
    fn a_poisoned_lock_still_hands_out_its_data() {
        let shared = Arc::new(Mutex::new(7u8));
        let clone = Arc::clone(&shared);
        let _ = std::thread::spawn(move || {
            let _guard = clone.lock().unwrap();
            panic!("poison on purpose");
        })
        .join();

        assert!(shared.is_poisoned(), "先把锁毒化，别测了个寂寞");
        assert_eq!(*shared.lock_or_recover(), 7);
        *shared.lock_or_recover() = 9;
        assert_eq!(*shared.lock_or_recover(), 9, "恢复后还能继续写");
    }

    // ---- 窗口声明 -------------------------------------------------------------

    /// 设置窗必须是 `create: false`（按需创建），其它窗口必须是静态创建。
    ///
    /// 这条只能这么测（没有 app 也能跑）：两个方向都是**静默**错的 ——
    /// - 设置窗被改回 `true`：启动时又建一个 126 MB 的 WebView，内存白省了，
    ///   而 `wire_settings_window` 那次挂载也就不会再被执行（它现在跟着创建走），
    ///   关窗只隐藏那条规则随之失效 —— 表现是「关掉设置窗后应用一直留在 Dock 里」。
    /// - 收件箱 / 展示窗被改成 `false`：`inbox::wire` / `stage::wire` 在 `setup` 里
    ///   拿到的是 `None`，直接返回，关窗 / 失焦 / Esc 全都不挂 —— 收件箱会一直
    ///   置顶挡在终端前面（见 `inbox.rs::wire` 里 `Focused(false)` 那条）。
    ///
    /// 两者的共同点是**编译过、跑起来、单测绿**，只在真机上错。
    #[test]
    fn only_the_settings_window_is_created_on_demand() {
        const CONF: &str = include_str!("../tauri.conf.json");
        let conf: serde_json::Value = serde_json::from_str(CONF).expect("tauri.conf.json 解析失败");
        let windows = conf["app"]["windows"]
            .as_array()
            .expect("app.windows 不是数组");

        let create_of = |label: &str| -> bool {
            windows
                .iter()
                .find(|window| window["label"] == label)
                .unwrap_or_else(|| panic!("配置里找不到窗口 {label}"))["create"]
                .as_bool()
                // 缺省是 `true`（见 tauri-utils 的 `default_true`）
                .unwrap_or(true)
        };

        assert!(
            !create_of(SETTINGS_LABEL),
            "设置窗必须写 \"create\": false —— 否则启动时会白建一个有 100 MB 量级 WebView 的窗口"
        );
        for label in ["main", crate::inbox::LABEL, crate::stage::LABEL] {
            assert!(
                create_of(label),
                "{label} 必须静态创建：它的关窗 / 失焦规则在 setup 里挂，窗口不存在时那段会静默什么都不做"
            );
        }
    }

    // ---- 点击穿透 -------------------------------------------------------------

    /// 「开了穿透却还有一盏灯在抢鼠标」不报错、不崩、也没有日志，只能靠这条筛选
    /// 钉住。设置窗和收件箱必须留在作用域外 —— 它们本来就是穿透期间的逃生/操作入口。
    #[test]
    fn pass_through_scope_covers_every_lamp_but_not_the_interactive_windows() {
        let labels: Vec<String> = [
            "main",
            "lamp-orders-a1b2c3d4",
            "lamp-__-deadbeef",
            "settings",
            "inbox",
            "main-backup",
            "lamp",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        assert_eq!(
            pass_through_labels(&labels),
            vec!["main", "lamp-orders-a1b2c3d4", "lamp-__-deadbeef"]
        );
        assert!(in_pass_through_scope("main"));
        assert!(in_pass_through_scope("lamp-"));
        assert!(!in_pass_through_scope("settings"));
        assert!(!in_pass_through_scope("inbox"));
    }

    /// 两条逃生通道至少有一条才准开启；快捷键抢不到时降级到托盘，而不是拒绝服务。
    #[test]
    fn pass_through_escape_requires_at_least_one_route() {
        assert_eq!(escape_kind(true, true), PassThroughEscape::Shortcut);
        // 注册还没跑完时 SharedShortcuts 是空表：托盘在，允许开启但不许宣传快捷键
        assert_eq!(escape_kind(false, true), PassThroughEscape::TrayOnly);
        assert_eq!(escape_kind(true, false), PassThroughEscape::Shortcut);
        assert_eq!(escape_kind(false, false), PassThroughEscape::None);
    }

    /// 窗口操作是「全成或全回滚」：第 3 盏失败时，前两盏必须按**切换前**的值复原，
    /// 第 4 盏碰都不该碰。内存状态由调用方在成功之后才写，这里不碰它。
    #[test]
    fn cursor_ignore_rolls_back_every_window_it_touched() {
        use std::cell::RefCell;

        let labels: Vec<String> = ["main", "lamp-a", "lamp-b", "lamp-c"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        let calls: RefCell<Vec<(String, bool)>> = RefCell::new(Vec::new());
        let result = apply_cursor_ignore(&labels, true, false, |label, on| {
            calls.borrow_mut().push((label.to_string(), on));
            if label == "lamp-b" {
                return Err("boom".to_string());
            }
            Ok(())
        });
        assert!(result.is_err());
        assert_eq!(
            calls.borrow().as_slice(),
            &[
                ("main".to_string(), true),
                ("lamp-a".to_string(), true),
                ("lamp-b".to_string(), true),
                ("main".to_string(), false),
                ("lamp-a".to_string(), false),
            ]
        );
    }

    /// 已经是穿透态时重复开启（previous=true）失败，回滚也必须回到 true ——
    /// 复原成 false 会把一屋子灯「悄悄解除穿透」，比失败本身更糟。
    #[test]
    fn cursor_ignore_rollback_uses_the_previous_value_not_the_opposite() {
        use std::cell::RefCell;

        let labels: Vec<String> = ["main", "lamp-a", "lamp-b"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        let calls: RefCell<Vec<(String, bool)>> = RefCell::new(Vec::new());
        let result = apply_cursor_ignore(&labels, true, true, |label, on| {
            calls.borrow_mut().push((label.to_string(), on));
            if label == "lamp-b" {
                return Err("boom".to_string());
            }
            Ok(())
        });
        assert!(result.is_err());
        // 前两条是正向设置，第三条失败，后两条是回滚 —— 回滚必须是 true
        assert_eq!(
            &calls.borrow()[3..],
            &[("main".to_string(), true), ("lamp-a".to_string(), true)]
        );
        assert!(calls.borrow().iter().all(|(_, on)| *on));
    }

    #[test]
    fn cursor_ignore_applies_to_every_target_in_one_pass() {
        let labels: Vec<String> = ["main", "lamp-a", "lamp-b"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        let mut seen = Vec::new();
        let result = apply_cursor_ignore(&labels, false, true, |label, on| {
            seen.push((label.to_string(), on));
            Ok(())
        });
        assert!(result.is_ok());
        assert_eq!(
            seen,
            vec![
                ("main".to_string(), false),
                ("lamp-a".to_string(), false),
                ("lamp-b".to_string(), false),
            ]
        );
    }

    // ---- 测试上报 -------------------------------------------------------------

    /// 命令输出截断**必须按字符走**：`String::truncate` 落在 UTF-8 中间会 panic，
    /// 而这条路径喂的是用户命令的原始输出 —— 中文帮助文本超过 2 KB 太容易了，
    /// 用户把 `--help` 误写进 hook 命令时正好会走到（issue #6）。
    #[test]
    fn a_long_multibyte_output_is_clipped_without_panicking() {
        // 6000 个汉字 = 18000 字节，第 2000 个字节必定落在某个汉字中间
        let stdout = "汉".repeat(6000);
        let text = combined_bytes(stdout.as_bytes(), b"");
        assert_eq!(text.chars().count(), 2001, "2000 个字符 + 一个省略号");
        assert!(text.ends_with('…'));
    }

    /// 反过来也要钉住：**字符数少、字节数多**的中文输出不该被当成超长。
    /// 666 个汉字 + 6 个 ASCII 是 2004 字节、672 个字符 —— 按旧实现会被截掉。
    #[test]
    fn a_short_multibyte_output_is_left_alone() {
        let mut stdout = "汉".repeat(666);
        stdout.push_str("abcdef");
        assert!(stdout.len() > 2000, "字节数确实过线了");
        assert_eq!(combined_bytes(stdout.as_bytes(), b""), stdout);
    }

    /// stdout 和 stderr 都要带上：命令成功时什么都不说，失败的原因可能在任意一边。
    #[test]
    fn both_streams_are_kept() {
        assert_eq!(combined_bytes(b"out", b"err"), "out\nerr");
        // 一边为空时不留一个多余的空行
        assert_eq!(combined_bytes(b"out", b""), "out");
        assert_eq!(combined_bytes(b"", b"err"), "err");
    }

    /// 测试上报**不能留下**：点完「试一下」之后，那块牌要在半分钟量级自己走掉，
    /// 而不是拖五到十分钟。
    ///
    /// 钉的是 `TEST_REPORT_TTL_MS` 那个值 —— 谁把它随手调大，这个按钮就从
    /// 「试一下」变成了「留下一块看不懂的牌」。同时钉住「它自己占一组」，
    /// 因为用户要靠组名看出那是试出来的、不是某个真实项目在报。
    #[test]
    fn a_test_report_gets_its_own_group_and_expires_quickly() {
        let mut store = Store::default();
        let t = Instant::now();
        store.apply(
            t,
            Report {
                state: Signal::Permission,
                session: Some("test".into()),
                group: Some("test".into()),
                agent: Some("test".into()),
                source: None,
                cwd: None,
                name: None,
                message: None,
                ttl_ms: Some(TEST_REPORT_TTL_MS),
                pid: None,
                machine: None,
            },
            // 显式 TTL 是最高那一级，所以这里给个空设置也走它
            state_ttl(Signal::Permission, Some(TEST_REPORT_TTL_MS), &Settings::default()),
        );

        let snapshot = store.snapshot_at(t);
        assert_eq!(snapshot.groups.len(), 1);
        assert_eq!(snapshot.groups[0].name, "test", "自己占一组，一眼看得出");
        assert_eq!(snapshot.groups[0].aggregate, Signal::Permission);

        // 半分钟后就不该还在报 permission 了。**要显式跑一次 `expire`** ——
        // 快照只是读，超时是 sweep 那条心跳做的事。
        store.expire(t + Duration::from_secs(30));
        let later = store.snapshot_at(t + Duration::from_secs(30));
        assert_eq!(
            later.groups[0].aggregate,
            Signal::Stale,
            "测试上报要很快过期，否则它会变成一块看不懂的牌"
        );
    }

    // ---- 停留时长的内置默认 ---------------------------------------------------

    /// 「跟随 5m」里那个 `5m` 由后端给（`state_ttl_defaults`），前端不存第二份。
    ///
    /// 钉两件事：**每个状态都有**（漏一个，那一格就只能显示成「跟随」两个字 ——
    /// 而这一列问的恰恰是「到底多久」），以及**每个内置值都落在用户能选的区间里**
    /// （否则「跟随」和手选档位分属两个世界：一个被 `clamped()` 夹过，一个夹不到）。
    #[test]
    fn ttl_defaults_cover_every_state_and_fit_the_range() {
        let defaults = state_ttl_defaults();
        assert_eq!(defaults.len(), Signal::ALL_NAMES.len(), "每个状态都要有一档");
        // 从 `default_ttl()` 推，不写死毫秒数 —— 这两个默认值正是会被产品调优
        // 改来改去的东西（`done` 30s → 180s、`working` 600s → 180s）。
        assert_eq!(
            defaults["working"],
            Signal::Working.default_ttl().as_millis() as u64
        );
        assert_eq!(
            defaults["done"],
            Signal::Done.default_ttl().as_millis() as u64
        );
        for (name, ms) in &defaults {
            assert!(
                (u64::from(MIN_STATE_TTL_MS)..=u64::from(MAX_STATE_TTL_MS)).contains(ms),
                "{name} 的内置停留时长 {ms}ms 不在用户可选的区间里"
            );
        }
    }

    // ---- 导入的校验 -----------------------------------------------------------

    /// 导入走 `validate_settings`，所以**我们自己导出的文件必须过得了它** ——
    /// 过不了的话，导出功能就是坏的：用户导出一份、在另一台机器导入，得到的是
    /// 一条报错。
    ///
    /// 顺带锁住「两类错误会被明确报出来」：状态名不认识、颜色格式不对。这两条是
    /// 用户手改配置文件时最可能犯的错，而它们的兜底（`clamped`）是**静默丢掉**、
    /// 只在启动读配置时合适。
    #[test]
    fn import_validation_accepts_our_own_output_and_rejects_junk() {
        assert!(
            validate_settings(&Settings::default()).is_ok(),
            "默认设置必须过得了校验"
        );

        let mut unknown_state = Settings::default();
        unknown_state
            .styles
            .insert("teleporting".into(), StateStyle::default());
        assert!(
            validate_settings(&unknown_state).is_err(),
            "不认识的状态名要报错"
        );

        let mut bad_color = Settings::default();
        bad_color.styles.insert(
            "error".into(),
            StateStyle {
                color: Some("red".into()),
                ..Default::default()
            },
        );
        assert!(validate_settings(&bad_color).is_err(), "非 #rrggbb 要报错");
    }


    // ---- 置顶排序 -------------------------------------------------------------

    fn group(name: &str, aggregate: Signal) -> GroupView {
        GroupView {
            name: name.to_string(),
            // 这些用例只关心牌的**顺序**，不关心牌上显示成什么
            default_label: None,
            aggregate,
            message: None,
            since_ms: 0,
            stale_progress: None,
            snooze_until_ms: 0,
            sessions: Vec::new(),
        }
    }

    /// 快照里各组的顺序就是**紧急度**顺序（`Store::snapshot_at` 排好的）
    fn snapshot(groups: Vec<GroupView>) -> Snapshot {
        Snapshot {
            aggregate: Signal::Error,
            paused: false,
            since_ms: 0,
            message: None,
            last_done_ms: 0,
            groups,
        }
    }

    fn names(settings: &Settings, snapshot: &Snapshot) -> Vec<String> {
        visible_groups(settings, snapshot)
            .iter()
            .map(|group| group.name.clone())
            .collect()
    }

    /// 置顶的组排最前，**其余保持紧急度顺序** —— 那才是灯的本职，不该被排序偏好
    /// 整个盖掉
    #[test]
    fn pinned_groups_come_first_and_the_rest_keep_urgency_order() {
        let snapshot = snapshot(vec![
            group("ci", Signal::Error),
            group("work", Signal::Working),
            group("docs", Signal::Idle),
        ]);

        assert_eq!(names(&Settings::default(), &snapshot), ["ci", "work", "docs"]);

        let mut settings = Settings::default();
        settings
            .group_meta
            .insert("docs".into(), GroupMeta { name: None, order: Some(0) });
        assert_eq!(
            names(&settings, &snapshot),
            ["docs", "ci", "work"],
            "置顶的排最前，另外两组相对顺序不变"
        );
    }

    /// 多个置顶组按权重排；权重相同时**保持原顺序**（稳定排序）
    #[test]
    fn pinned_groups_sort_by_weight_and_ties_keep_their_order() {
        let snapshot = snapshot(vec![
            group("a", Signal::Error),
            group("b", Signal::Working),
            group("c", Signal::Idle),
        ]);
        let mut settings = Settings::default();
        for (name, order) in [("c", 1), ("b", 0), ("a", 0)] {
            settings
                .group_meta
                .insert(name.into(), GroupMeta { name: None, order: Some(order) });
        }

        assert_eq!(names(&settings, &snapshot), ["a", "b", "c"], "权重小的在前，平局保持原顺序");
    }

    /// 置顶不越过别的规则：它能让一组挤进可见名单，但仍然只留 `max_signs` 块；
    /// 而**隐藏优先于置顶** —— 藏起来的组不显示，哪怕置顶了。
    /// 这里显式把上限设成 4（默认已是 6），让「置顶也不越界」这条在这个边界上成立。
    #[test]
    fn pinning_does_not_bypass_hiding_or_the_limit() {
        let snapshot = snapshot(vec![
            group("a", Signal::Error),
            group("b", Signal::Working),
            group("c", Signal::Idle),
            group("d", Signal::Idle),
            group("e", Signal::Idle),
        ]);
        let mut settings = Settings { max_signs: 4, ..Settings::default() };
        settings
            .group_meta
            .insert("e".into(), GroupMeta { name: None, order: Some(0) });

        assert_eq!(
            names(&settings, &snapshot),
            ["e", "a", "b", "c"],
            "置顶能让它挤进可见名单，但上限仍是 4"
        );

        settings.hidden_groups = vec!["e".into()];
        assert_eq!(names(&settings, &snapshot), ["a", "b", "c", "d"], "隐藏优先于置顶");
    }
}
