use serde::{Deserialize, Deserializer, Serialize};
use std::collections::{HashMap, HashSet, VecDeque};
use std::str::FromStr;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crate::config::Settings;

/// 会话静默超时后转入 `stale`（而不是直接消失）并再保留多久。
///
/// 这一段存在的意义是把「智能体不说话了」和「智能体空闲待命」分开显示。
/// 直接删掉的话，智能体崩溃/被强杀（SessionEnd 没触发）会表现为灯保持原状
/// 直到 TTL 到期，用户看不出区别。
///
/// **从 5 分钟放宽到 30 分钟**：5 分钟太短了 —— 一个正在跑长任务的智能体只要
/// 超过这个时间没有事件，就会从灯上彻底消失，用户看到的是「没有智能体上报」，
/// 而它其实还在干活。`stale` 本身已经是「它不说话了」这个信息，没必要那么快
/// 升级成「它不存在」。半小时足够人从别的窗口切回来看到它。
///
/// ⚠️ 细环（`stale_progress`）画的就是这一段的剩余比例，所以这个值同时决定了
/// 环缩短得多慢。
const STALE_GRACE: Duration = Duration::from_secs(30 * 60);

/// 活着但没上报的会话多久复查一次进程。到点只续期、不改变可见状态 ——
/// 进程死没死由 [`Store::refresh_liveness`] 每一跳的探活决定。
const LIVENESS_RECHECK: Duration = Duration::from_secs(60);

/// 一帧上报的 TTL 到了这个长度，就当作**长任务帧**：工具正在跑，跑完之前不会
/// 再有事件（`PreToolUse` 就是这件事的声明，见 `hookmap::in_tool_ttl_ms`）。
///
/// **探活续期只给长任务帧**。早先的规则是「进程活着就一直保持最后的状态」，
/// 那在长构建上是对的，但代价被后来的一类现象暴露了：一次 API 请求超时 / 智能体
/// 卡在重试里，进程还活着、却一个事件都不再发，灯于是**无限期**显示「执行中」——
/// 用户在界面上看到的和真实发生的完全对不上，而设置里的「静默容忍」对它一点
/// 作用都没有（探活根本不看 TTL）。现在普通的工作态到点就转 `stale`（「沉默」），
/// 长任务靠这一帧自带的 30 分钟 TTL 续命 —— 两种情形终于分开了。
pub const LONG_TASK_TTL: Duration = Duration::from_secs(15 * 60);

/// 长任务帧在自带 TTL 之外**最多还能续多久**。
///
/// 续期本身是为了盖住「工具跑得比 30 分钟还久」，但它不能是无限的：进程僵死
/// （窗口还在、事件循环挂住）时 pid 照样「活着」，没有这条上限就会退回
/// 「永远显示执行中」。一次构建/测试超过一小时已经不常见，60 分钟是
/// 「足够宽容」和「别撒谎太久」之间的线：超过就转 `stale`，用户至少知道
/// 这盏灯已经一小时没听到动静了。
const RENEW_GRACE: Duration = Duration::from_secs(30 * 60);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Signal {
    /// 一个会话都没有。派生状态，不可上报。
    Offline,
    /// 监控被全局暂停。派生状态，不可上报。
    Off,
    /// 会话静默超过 TTL。派生状态，不可上报。
    Stale,
    Idle,
    Done,
    Thinking,
    Working,
    Attention,
    Permission,
    Error,
}

impl Signal {
    /// 别名表只存在于这一处，CLI 与 HTTP 共用（见下面的 Deserialize 实现）。
    ///
    /// `stale` / `offline` / `off` 之外的派生状态**不在**这里，因此无法被上报：
    /// 它们是聚合出来的结果，不是外部程序该声称的状态。
    pub fn parse(s: &str) -> Result<Self, String> {
        let key = s.trim().to_ascii_lowercase().replace('-', "_");
        Ok(match key.as_str() {
            "off" | "pause" | "paused" | "disabled" => Signal::Off,
            "idle" | "ready" | "empty" => Signal::Idle,
            "done" | "completed" | "complete" | "success" | "finished" => Signal::Done,
            "thinking" | "reasoning" | "processing" => Signal::Thinking,
            "working" | "tool_done" | "tool_use" | "active" | "running" => Signal::Working,
            "attention" | "notification" | "needs_attention" => Signal::Attention,
            "permission" | "permission_request" | "needs_permission" => Signal::Permission,
            "error" | "blocked" | "fail" | "failure" | "stuck" => Signal::Error,
            "stale" | "offline" => {
                return Err(format!(
                    "{key:?} 是聚合派生出来的状态，不能上报；\
                     可上报的状态: idle thinking working done attention permission error off"
                ));
            }
            other => {
                return Err(format!(
                    "unknown state {other:?}；\
                     可上报的状态: idle thinking working done attention permission error off"
                ));
            }
        })
    }

    /// 聚合时取 max。数值本身无意义，只有相对顺序有意义。
    ///
    /// `stale` 刻意排在 `idle` 之下：一路会话在报 idle（活着）时，不该被另一路
    /// 已经沉默的会话盖成灰的。
    pub fn priority(self) -> u8 {
        match self {
            Signal::Offline | Signal::Off => 0,
            Signal::Stale => 1,
            Signal::Idle => 2,
            Signal::Done => 6,
            Signal::Thinking => 15,
            Signal::Working => 20,
            Signal::Attention => 30,
            Signal::Permission => 40,
            Signal::Error => 50,
        }
    }

    /// 规范的小写状态名。与 `serde` 序列化出来的字符串一致 ——
    /// 有单测盯着这一点，免得两处漂移（钩子的 `when` 过滤、配置里的颜色键
    /// 都按这个名字匹配）。
    pub fn name(self) -> &'static str {
        match self {
            Signal::Offline => "offline",
            Signal::Off => "off",
            Signal::Stale => "stale",
            Signal::Idle => "idle",
            Signal::Done => "done",
            Signal::Thinking => "thinking",
            Signal::Working => "working",
            Signal::Attention => "attention",
            Signal::Permission => "permission",
            Signal::Error => "error",
        }
    }

    /// 全部状态名，含派生状态。
    ///
    /// `parse` 刻意**不接受** `stale` / `offline`（它们是聚合产物，不能被上报），
    /// 但用户配置颜色时需要能指定它们。所以校验配置用这个，不用 `parse`。
    pub const ALL_NAMES: [&'static str; 10] = [
        "offline", "off", "stale", "idle", "done", "thinking", "working",
        "attention", "permission", "error",
    ];

    pub fn is_known_name(name: &str) -> bool {
        Self::ALL_NAMES.contains(&name)
    }

    /// `name()` 的反向，**接受全部状态名**（含派生状态）。
    ///
    /// 和 `parse` 的区别正是这一点：`parse` 是给**外部上报**用的，刻意拒绝
    /// `stale` / `offline`（它们是聚合产物，不该被外部声称）；这个读的是
    /// **自己落盘的数据** —— 统计里那两个恰恰要有，灯灰着的那段时间也是时间。
    pub fn from_name(name: &str) -> Option<Self> {
        Some(match name {
            "offline" => Signal::Offline,
            "off" => Signal::Off,
            "stale" => Signal::Stale,
            "idle" => Signal::Idle,
            "done" => Signal::Done,
            "thinking" => Signal::Thinking,
            "working" => Signal::Working,
            "attention" => Signal::Attention,
            "permission" => Signal::Permission,
            "error" => Signal::Error,
            _ => return None,
        })
    }

    /// 静默多久后该状态视为过期。
    ///
    /// 现在**每个状态都有 TTL**（早先 `idle` 没有，导致一个忘关的会话能一直
    /// 显示「空闲」长达半小时）。工作类状态的窗口刻意很短：干活时每次工具调用
    /// 都会触发 hook，静默 60–90 秒基本可以断定不在工作了。这决定了「智能体
    /// 消失后灯还会错多久」。
    pub fn default_ttl(self) -> Duration {
        match self {
            // 这两个永远不会成为会话状态（Off 在 apply 里转成 clear，
            // Offline 是聚合产物），取值无实际意义。
            Signal::Off | Signal::Offline => Duration::from_secs(600),
            Signal::Stale => STALE_GRACE,
            Signal::Idle => Duration::from_secs(600),
            // **30 秒太短了。** 用户离开座位回来，牌已经变成「没有智能体在上报」，
            // 于是「刚才那个任务完成了吗」这个问题反而答不上来。3 分钟足够看一眼，
            // 又不至于让一块绿牌赖着不走；想更久可以在「行为 → 静默超时」里调。
            Signal::Done => Duration::from_secs(180),
            // 「推理中」和「执行中」的静默期要**明显长于一次事件间隔**，但也不能
            // 长到「卡住了还装作在干活」。
            //
            // 钩子挂在**事件**上（`UserPromptSubmit` → thinking、`PreToolUse` →
            // working…），所以「模型在思考 / 在写一段长回答」时确实一个事件都没有。
            // 早先这两个是 60s / 90s，一次稍长的思考就闪成「沉默」；后来一口气
            // 放宽到 600s，却又把另一头搞坏了：API 超时、智能体卡在重试里时进程
            // 还活着，灯会一直亮着「执行中」（配合探活续期就是无限期）。
            //
            // 现在的分工：
            // - **工具正在跑**（`PreToolUse` 那一帧）自带 30 分钟 TTL，并且允许
            //   探活续期，长构建不会被误判 —— 见 [`LONG_TASK_TTL`]；
            // - **其余工作态**按这张表到期转 `stale`（「沉默」）。3 分钟够盖住
            //   一轮工具之后的思考与回答，又让「卡住了」在几分钟内就看得见。
            //
            // 用户想让某台机器更宽容，在「行为 → 静默超时」里调；那是真的生效了，
            // 不再被探活绕过（见 [`Store::refresh_liveness`]）。
            Signal::Thinking => Duration::from_secs(300),
            Signal::Working => Duration::from_secs(180),
            Signal::Attention => Duration::from_secs(300),
            Signal::Permission => Duration::from_secs(600),
            Signal::Error => Duration::from_secs(300),
        }
    }
}

impl FromStr for Signal {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Signal::parse(s)
    }
}

// 手写 Deserialize 而非逐变体 `#[serde(alias = ...)]`，这样别名表只存在于
// Signal::parse 一处，CLI 与 HTTP 不会各自漂移。
impl<'de> Deserialize<'de> for Signal {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        Signal::parse(&String::deserialize(d)?).map_err(serde::de::Error::custom)
    }
}

/// 消息流最多记多少条。
///
/// 一轮工具调用就能产生十几条不同的消息，200 条约等于十几轮 —— 够回答「刚才到底
/// 发生了什么」，又不会让一个常驻应用无限长胖。
const MESSAGE_HISTORY: usize = 200;

/// 会话表的上限。**正常用法的会话数是个位数** —— 触到上限基本只有一种可能：
/// 上报方在造（每次运行换一个 session id）。到顶时丢「最快过期」的那条。
const MAX_SESSIONS: usize = 512;

/// 一条消息最多留多少字符。**在入口处截断**：它会进灯、通知、历史流，
/// 而 HTTP body 本身可以到 2 MB。
const MAX_MESSAGE_CHARS: usize = 200;

/// 一条上报过的消息。
///
/// 灯上只显示每个会话**当前**那条；这个流是用来回答「刚才发生了什么」的 ——
/// 「十分钟前灯为什么红了」这种事，当前状态答不了。
#[derive(Debug, Clone, Serialize)]
pub struct MessageEntry {
    /// epoch 毫秒
    pub at_ms: u64,
    pub session: String,
    pub group: String,
    /// 上报时的状态
    pub state: Signal,
    pub message: String,
}

/// 这次上报的状态该活多久。
///
/// **三级优先**：上报方显式给的 `ttl_ms`（CLI 的 `--ttl`、HTTP 字段）>
/// 用户在「逐个状态覆盖」里为这个状态设的 `ttl_ms` > 内置默认（`Signal::default_ttl`）。
///
/// 用户设的为什么排在显式之后：显式值来自**那一次调用**（`signalhub report --ttl 30s`、
/// 包装器心跳、测试上报），它比「我一般想让工作态活 5 分钟」更具体。反过来就是
/// 「设置里改过之后 `--ttl` 再也不生效」—— 那是个很难查的坑。
///
/// 它只在**上报进来的那一刻**算一次：已存在的会话不会被追溯（`expires_at` 是上报时
/// 写死的）。追溯会让「刚才还亮着的牌突然消失」，而它消失的理由（你改了配置）在灯上
/// 根本看不见。
pub fn state_ttl(state: Signal, explicit_ms: Option<u64>, settings: &Settings) -> Duration {
    if let Some(ms) = explicit_ms {
        return Duration::from_millis(ms);
    }
    settings
        .styles
        .get(state.name())
        .and_then(|style| style.ttl_ms)
        .map(|ms| Duration::from_millis(u64::from(ms)))
        .unwrap_or_else(|| state.default_ttl())
}

/// 一次状态上报。HTTP 请求体与 CLI 参数都归一化成它。
#[derive(Debug, Clone, Deserialize)]
pub struct Report {
    pub state: Signal,
    pub session: Option<String>,
    /// 归属的组。不传就是 `default` —— 单组用户完全不用管这个字段。
    ///
    /// 分组是为了「多组状态灯」：灯球上每组一块牌，各自聚合。
    pub group: Option<String>,
    pub agent: Option<String>,
    /// 上报方声明的**信号源类型**（`agent` / `system` / `custom`），缺省 `agent`。
    ///
    /// **只影响「接入」页怎么分组**，不参与分组聚合、TTL、通知、托盘任何决策 ——
    /// 它是纯粹的**描述**，所以缺省值选什么都改不了灯的行为。
    ///
    /// 存字符串而不是枚举是刻意的：多一个取值不该让老版本 app 解析失败（服务端没有
    /// `deny_unknown_fields`），而认不出来的一律落到「自定义」那一组。
    pub source: Option<String>,
    pub cwd: Option<String>,
    /// 会话标题。内置 agent 从 transcript 里读（见 `session_titles.rs`），
    /// 外部上报方也可以直接带。没带就沿用上一次的（不回落成 `cwd · agent`，
    /// 否则每次工具事件都可能闪一下名字）。
    pub name: Option<String>,
    pub message: Option<String>,
    pub ttl_ms: Option<u64>,
    /// 上报方（智能体）的进程号。**可选，只有内置集成会带。**
    ///
    /// 用途只有一个：TTL 到期时区分「只是没上报」和「进程真的没了」——
    /// 前者转成 `idle` 留在灯上，后者立刻清掉。不带的会话完全按老路走
    /// （到期转 `stale`）。
    ///
    /// **两个平台都认**（Unix 用 `kill(pid, 0)`，Windows 用 `OpenProcess` +
    /// `WaitForSingleObject`，见 `proc.rs`）；0 会被丢掉，行为与没带一样。
    pub pid: Option<u32>,
    /// 这条会话来自哪台远程机器（多机中枢，见 `docs/plan-multi-machine.md`）。
    ///
    /// **`serde(skip)` 是刻意的**：HTTP 上报**不能**声称自己来自某台机器 —— 这个
    /// 字段只由轮询器（`remote.rs`）在 Rust 侧设置。于是接口契约一个字都没变，
    /// `docs/api.md` 也不用为它加一节；别人在 body 里写 `"machine": "x"` 会被
    /// 静默忽略（服务端没有 `deny_unknown_fields`）。
    #[serde(skip)]
    pub machine: Option<String>,
}

impl Report {
    /// 只给单测用的紧凑构造器；生产路径上的 Report 都来自反序列化。
    #[cfg(test)]
    pub fn new(state: Signal) -> Self {
        Report {
            state,
            session: None,
            group: None,
            agent: None,
            source: None,
            cwd: None,
            name: None,
            message: None,
            ttl_ms: None,
            pid: None,
            machine: None,
        }
    }

    pub fn session_id(&self) -> &str {
        self.session.as_deref().unwrap_or("default")
    }

    pub fn group_id(&self) -> &str {
        self.group.as_deref().map(str::trim).filter(|g| !g.is_empty()).unwrap_or(DEFAULT_GROUP)
    }

    /// 声明的那一类，缺省 [`DEFAULT_SOURCE`]。
    ///
    /// 缺省给 `agent` 而不是 `custom`：**老版本 CLI 和手写 curl 都不带这个字段**，
    /// 而它们报的多半就是某个智能体（老 CLI 装的 hook 正是这么报的）。反过来，
    /// 用户自己的脚本要落到「自定义」那一组，由 CLI 显式声明（`--source` 或按
    /// `--agent` 推出来的缺省），不靠这里猜。
    pub fn source_id(&self) -> &str {
        self.source
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(DEFAULT_SOURCE)
    }
}

/// 没指定 `source` 时的类型。见 [`Report::source_id`]。
pub const DEFAULT_SOURCE: &str = "agent";

/// 入库前把进程号收拾干净（见 [`Report::pid`]）。
///
/// 只做两件事：丢掉 0（它不是进程号，见下）和保留正值。**两个平台都认** ——
/// `proc::alive` 在 Windows 上也有实现（`OpenProcess` + `WaitForSingleObject`），
/// 所以这里不再需要平台闸。
fn effective_pid(pid: Option<u32>) -> Option<u32> {
    // 0 在 `kill(0, …)` 里表示「当前进程组」、在 Windows 上也不是合法 pid。
    // 存下来只会让这个会话在下一拍被当成「进程没了」直接清掉 —— 当作没给更诚实。
    pid.filter(|pid| *pid > 0)
}

/// 没指定组时的组名。
pub const DEFAULT_GROUP: &str = "default";

#[derive(Debug, Clone)]
struct Session {
    /// 冗余存一份 id，让聚合平局时的排序确定（HashMap 迭代顺序不确定）。
    id: String,
    /// 归属的组。灯球上每组一块牌。
    group: String,
    state: Signal,
    agent: Option<String>,
    cwd: Option<String>,
    /// 会话标题，见 [`Report::name`]。
    name: Option<String>,
    message: Option<String>,
    /// 单调时钟，用于 TTL 判定。每个状态都有 TTL，所以这里必定有值。
    expires_at: Instant,
    /// 进入当前状态的时间，用于 UI 的「已持续多久」。
    /// 转入 `stale` 时刻意不改它，这样它读起来就是「沉默多久了」。
    since: SystemTime,
    /// 上报方进程号。**没有就用不上探活**，到期照旧转 `stale`。
    /// 见 [`Report::pid`] 与 [`Store::refresh_liveness`]。
    pid: Option<u32>,
    /// 探活到期时**能不能续期**。只有长任务帧（TTL ≥ [`LONG_TASK_TTL`] 的工作态）
    /// 为 true。见 [`Store::refresh_liveness`] 里那段「进程活着 ≠ 在干活」。
    renew: bool,
    /// 续期最多续到这里。长任务也可能僵死，`RENEW_GRACE` 之外一律不再续。
    /// `renew` 为 false 时它等于 `expires_at`，无人读。
    renew_until: Instant,
    /// 来自哪台远程机器（见 [`Report::machine`]）。`None` = 本机会话。
    machine: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct SessionView {
    pub id: String,
    pub state: Signal,
    pub agent: Option<String>,
    pub cwd: Option<String>,
    /// 会话标题（用户改的优先）。前端 `labelOf` 在用户手动名之下用它。
    pub name: Option<String>,
    pub message: Option<String>,
    pub age_ms: u64,
    /// 仅 `stale` 会话有值：距被删除还剩多少宽限期，1.0 = 刚转 stale，0.0 = 即将消失。
    ///
    /// 由服务端算好给前端画细环。不在前端算是因为那要求前端也复刻一遍 TTL 常量
    /// —— 而 `age_ms` 是「距上次状态变化」，并不等于「沉默多久」。
    pub stale_progress: Option<f32>,
    /// 来自哪台远程机器（多机中枢）。`None` = 本机会话。
    ///
    /// 前端靠它做两件事：收件箱那一行加机器徽章、**把「跳转到终端」关掉** ——
    /// 那个 `cwd` 在对端机器上，在本机打开只会是一个不存在的目录。
    pub machine: Option<String>,
}

/// 一个组在灯球上的样子：一块牌。
#[derive(Debug, Clone, Serialize)]
pub struct GroupView {
    pub name: String,
    /// 默认显示名。**只在「按会话分组」出来的组上有值** —— 那种组的组名是一个
    /// 会话 id（多半是 UUID），直接画在牌上没法看。这里给出「目录末段 · 智能体」，
    /// 一眼能认出是哪个窗口、在哪个项目里。见 [`session_label`]。
    ///
    /// **只是默认**：用户在「外观 → 各组的显示」里改的名字优先于它（见
    /// `lampSort.ts` 的 `labelOf`）。而隐藏 / 静音 / 通知动作的目标匹配的仍然是
    /// 原始的 `name` —— 和自定义显示名一样，这个字段不参与任何匹配。
    ///
    /// `None` = 这个组没有更好读的名字，前端退回 `name`。
    pub default_label: Option<String>,
    /// 这一组自己的聚合（组内取最高优先级）
    pub aggregate: Signal,
    /// 这一组里决定聚合的那个会话的说明，用作牌上的消息行
    pub message: Option<String>,
    /// 这一组里最早进入当前状态的时间，用于牌上的「已持续多久」
    pub since_ms: u64,
    /// 这一组沉默到哪一步了，灯上画细环用。
    ///
    /// **取的是决定聚合那个会话的**，不是组内第一个：那颗圆点正是因为那个会话
    /// 才变成 `stale`，要缩短的自然也是它。组内没有会话时是 `None`（那一组的
    /// 聚合是 `offline` 而不是 `stale`，画不出环来）。
    pub stale_progress: Option<f32>,
    /// 这一组被用户「推迟」到哪个时刻（epoch 毫秒），0 = 没推迟。
    ///
    /// **只给渲染用。** 聚合、排序、通知、转发、统计、CLI 查询一律不看它 ——
    /// 推迟是个展示层的动作（「这一行别再催我」），不是一个新的状态。这意味着
    /// 一块牌被推迟时仍然是 `permission`、仍然是红的，只是不再呼吸、不再抢眼。
    /// 见 `Store::snooze`。
    ///
    /// 给的是**绝对时刻**而不是剩余毫秒：前端自己有时钟，拿绝对值比拿一个会在
    /// 传输途中变旧的长度可靠（快照不一定每次变化都推）。
    pub snooze_until_ms: u64,
    pub sessions: Vec<SessionView>,
}

impl GroupView {
    /// 「要不要通知」该看的状态：**按会话**取最高优先级，不看牌面覆盖。
    ///
    /// 和 [`GroupView::aggregate`] 分开是后来补上的：牌面会被用户手动设的状态
    /// 覆盖（见 `Store::winner_in`），而通知问的是「有没有真的在等你」——
    /// 拿牌面来答，一次「手动设成空闲」就会把底下「等授权」的提醒整个吞掉。
    /// 所以这里只从 `sessions` 算（手动那条也是会话，照常参与取最大值），
    /// 不看 `aggregate`。
    ///
    /// 没有会话视图时退回 `aggregate`：那种紧凑快照是单测和外部构造的
    /// （`alerts.rs` 的用例就是），生产路径上组名本来就来自会话，不会走到。
    pub fn alert_state(&self) -> Signal {
        self.sessions
            .iter()
            .map(|session| session.state)
            .max_by_key(|state| state.priority())
            .unwrap_or(self.aggregate)
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct Snapshot {
    /// 所有组里最高的那个 —— 通知、钩子、托盘都用它，与分组无关
    pub aggregate: Signal,
    pub paused: bool,
    pub since_ms: u64,
    pub message: Option<String>,
    /// 最近一次「完成」的墙钟时刻（epoch 毫秒），从没完成过是 0。
    ///
    /// 只在**一个会话都没有**的时候有用：那一刻灯要说「没有智能体在上报」，
    /// 而这句话对「三分钟前刚干完活」的人是错的。前端据此改说「刚完成 · N 分钟前」。
    /// 它和 `aggregate` 无关 —— 有会话时前端不看它。
    pub last_done_ms: u64,
    /// 每组的聚合结果，按组名排序（顺序稳定，牌不会跳）
    pub groups: Vec<GroupView>,
}

impl Snapshot {
    /// 摊平所有组里的会话。通知文案、会话列表这类「与分组无关」的用途走它。
    pub fn all_sessions(&self) -> impl Iterator<Item = &SessionView> {
        self.groups.iter().flat_map(|group| group.sessions.iter())
    }
}

/// 前端真正会渲染的那部分。用它做前后比对，避免「message 变了但聚合没变」
/// 这类更新被当成无变化而丢掉。
///
/// 只放**离散**的东西。静默进度是个连续的 0.0–1.0，直接放进来会让每次快照都
/// 「有变化」（`now` 每 tick 都在动），于是每秒推几十次、灯球窗口跟着抖。
/// 放的是它的**档位**，见 `progress_step`。
#[derive(Debug, PartialEq)]
struct Visible {
    aggregate: Signal,
    paused: bool,
    message: Option<String>,
    /// 带上组名和标题 —— 换组会改变牌的分组，改名要即时反映到牌上，都是可见变化。
    sessions: Vec<(String, String, Signal, Option<String>)>,
    /// 每个会话的静默进度档位。跨档才算变化 —— 理由见上面那段。
    progress: Vec<(String, u8)>,
}

#[derive(Debug, Default)]
pub struct Store {
    sessions: HashMap<String, Session>,
    /// 「这一组的状态是用户手动设的」那些会话的 id。
    ///
    /// 手动状态仍然是一条普通会话（统计、历史、只读面板、钩子全都照旧认它），
    /// 只是它**在这一组的牌面上说了算** —— 否则用户从灯上右键设了「空闲」，
    /// 组里恰好有个正在干活的智能体会话，按优先级一对，牌上什么都不会变，
    /// 表现就是「点了没反应」。见 `winner_in`。
    ///
    /// 不落盘：会话本身也不落盘，`settle` 会顺手把已经不在会话表里的 id 清掉，
    /// 所以「清除该组」/ 到期 / 会话上限淘汰都不会留下悬空的标记。
    manual_sessions: HashSet<String>,
    paused: bool,
    /// 聚合值最后一次发生变化的时间
    since: Option<SystemTime>,
    /// 最近上报过的消息，从旧到新。满了丢最旧的。
    messages: VecDeque<MessageEntry>,
    /// 上一次「前端收到的那一帧」长什么样。
    ///
    /// **必须有这份基线**，否则细环动不起来：`expire` 的一次调用里前后两个瞬间是
    /// 同一个 `now`，进度档位当然一样，于是永远比不出「跨档」—— 而 `sweep` 每
    /// 250ms 调一次 `expire`、期间什么都不改，环就停在刚转 `stale` 那一刻的长度上，
    /// 直到会话被删掉。有了基线，`expire` 拿「现在」和「上次推出去的那一帧」比，
    /// 跨档才被发现。
    last_pushed: Option<Visible>,
    /// 最近一次上报「完成」的墙钟时刻。
    ///
    /// **它比任何一条会话都活得久，这是它存在的全部理由。** `done` 到期时
    /// `expire` 是把会话整个删掉（不是转 `stale`），会话一没，灯上就只剩一句
    /// 「没有智能体在上报」—— 「刚才那个任务完成了吗」反而答不上来。这份记忆
    /// 不参与聚合、不参与过期、不影响 `Visible` 的比对，只用来给**空状态**补
    /// 一句话（前端在 `JUST_FINISHED_MS` 之内显示「刚完成 · N 分钟前」）。
    ///
    /// 用墙钟而不是 `Instant`：它要跨进程序列化给前端，`Instant` 没有绝对零点。
    /// 进程重启后归零 —— 那是对的，重启之后「刚才」已经无从谈起。
    last_done: Option<SystemTime>,
    /// 组名 → 「推迟到什么时候」。见 [`Store::snooze`]。
    ///
    /// 同样用墙钟：这个时刻要原样交给前端做倒计时。**不落盘** —— 重启后所有
    /// 推迟自动失效、该催的重新催。宁可多提醒一次，也不要漏掉一次。
    snooze: HashMap<String, Snooze>,
}

/// 一条推迟记录：到什么时候 + **按下那一刻这一组是什么状态**。
///
/// 带 `state` 是这次设计里最关键的一处：推迟的语义是「这件事我知道了，过会儿
/// 再说」，**不是**「这一组从现在起安安静静十五分钟」。少了这个字段，一组从
/// 「等批准」变成「出错了」时还会被压着不闪 —— 新的事实被一个旧动作藏了起来，
/// 这盏灯就开始撒谎了。
///
/// 所以状态一变，推迟自动作废（见 `Store::snooze_until` / `prune_snooze`）。
/// 用户得到的是「它换了个说法，所以又能催我了」，而不是「它怎么一直不动」。
#[derive(Debug, Clone, Copy)]
struct Snooze {
    until: SystemTime,
    state: Signal,
}

impl Store {
    /// 记一次上报。
    ///
    /// `ttl` 由调用方算好（`state_ttl`），不在这里读设置：生产路径上设置是**另一个
    /// 锁**（`SharedSettings`），在这个已经持着状态锁的地方再去拿它会多一对锁序，
    /// 而算它只需要一次不涉及状态的纯计算。
    pub fn apply(&mut self, now: Instant, req: Report, ttl: Duration) -> bool {
        self.apply_tagged(now, req, ttl)
    }

    /// 记一次**审批**带过来的状态：**只有这个会话已经在灯上才更新**。
    ///
    /// **为什么要单独一个入口**：审批常常是一个会话的第一个事件（Claude Code 一
    /// 启动就问「能不能跑这条」很正常）。照普通上报那样「没见过就新建」，灯上就
    /// 凭空多出一块牌，而那块牌的全部内容就是「有人等你点」—— 气泡里已经写着它，
    /// 会话名、工具、命令一行不缺。用户的原话是「审批单独占据一个信号灯会话，
    /// 太挤占信号灯了」。
    ///
    /// 丢掉这一条不会丢审批本身：气泡、通知、`/v1/approvals` 都还在登记表里
    /// （那是另一份状态）。答完之后会话照常由 `PreToolUse` 之类报上来，那时才
    /// 占一格 —— 顺序上也就成了「先有会话，才有它的状态」。
    pub fn apply_approval(&mut self, now: Instant, req: Report, ttl: Duration) -> bool {
        if !self.sessions.contains_key(req.session_id()) {
            return false;
        }
        self.apply_tagged(now, req, ttl)
    }

    /// 记一次**用户手动设的状态**（`manual.rs` 用：托盘那三个 + 灯上右键那一组）。
    ///
    /// 和普通上报走同一条 `apply_tagged`，只多一步：把这条会话标成「本组牌面由
    /// 它说了算」。**不改 `Report`** —— 那个结构是 HTTP 的请求体，加一个只有本地
    /// 能写的字段会让接口契约多一处要解释；而「谁说了算」本来就是 Store 内部的事。
    pub fn apply_manual(&mut self, now: Instant, req: Report, ttl: Duration) -> bool {
        self.manual_sessions.insert(req.session_id().to_string());
        self.apply_tagged(now, req, ttl)
    }

    /// 记一次**来自远程机器**的上报（多机中枢，见 `remote.rs`）。
    ///
    /// 和 [`Store::apply`] 走的是同一段逻辑，只是先给这条上报盖上机器戳 —— 这是
    /// 「远程会话就是普通会话」这条决定的落地方式：不另立数据结构，于是灯、收件箱、
    /// 托盘、通知、统计、物理灯、只读面板全部零改动就看到了多机内容。
    ///
    /// `machine` 由轮询器给，**不来自 HTTP**（见 [`Report::machine`] 的 `serde(skip)`）。
    pub fn apply_remote(
        &mut self,
        now: Instant,
        mut req: Report,
        ttl: Duration,
        machine: &str,
    ) -> bool {
        req.machine = Some(machine.to_string());
        self.apply_tagged(now, req, ttl)
    }

    fn apply_tagged(&mut self, now: Instant, req: Report, ttl: Duration) -> bool {
        // 先取出会话名和组名，之后就只移动 req 的各个字段，不再整体借用它
        let session = req.session_id().to_string();
        let group = req.group_id().to_string();
        // `off` 作用在会话上等价于清除该会话；全局暂停走 set_paused。
        //
        // `now` 顺手传下去：清理路径也要做前后比对，而比对包含静默进度档位。
        if req.state == Signal::Off {
            return self.clear(&session, now);
        }

        let prev = self.sessions.get(&session);

        // agent / cwd / name 是身份信息，沿用上一次；message 是事件细节，每次替换。
        let agent = req.agent.or_else(|| prev.and_then(|s| s.agent.clone()));
        let cwd = req.cwd.or_else(|| prev.and_then(|s| s.cwd.clone()));
        // 名字同理：不是每次事件都从 transcript 读，读不到时也不抹掉已记住的。
        let name = req.name.or_else(|| prev.and_then(|s| s.name.clone()));
        // 进程号只在**这次带了**的时候更新：HTTP 审批钩子、手写 curl 都不带它，
        // 那些上报不该把已经记住的进程号抹掉。
        let pid = effective_pid(req.pid).or_else(|| prev.and_then(|s| s.pid));
        // 机器戳同理只在这次带了的时候更新 —— 轮询器每次都带，所以实际上只有
        // 「本机上报 vs 远程会话」这两种来源各自稳定。
        let machine = req.machine.or_else(|| prev.and_then(|s| s.machine.clone()));
        let since = match prev {
            Some(p) if p.state == req.state => p.since,
            _ => SystemTime::now(),
        };
        let expires_at = now + ttl;
        // **这一帧到底是不是「长任务」**，只看上报方**显式**给的 TTL：`PreToolUse`
        // 会给 30 分钟（见 `hookmap::in_tool_ttl_ms`），普通事件不带。
        //
        // 刻意不看算好的 `ttl`：那个还可能来自用户在「静默超时」里的设置。用户
        // 把 `working` 调到 20 分钟，意思是「别太快说它沉默」，不是「进程活着就
        // 永远别沉默」—— 拿设置去开续期会把这条修正整个绕过去。
        //
        // 也不沿用上一次：工具结束后的那一帧（`PostToolUse`）本来就该回到短 TTL，
        // 它代表「工具跑完了，接下来是模型的事」；此时若再无限续期，就又回到
        // 「卡住也显示执行中」那个老问题上了。
        let renew = req
            .ttl_ms
            .map(Duration::from_millis)
            .is_some_and(|explicit| explicit >= LONG_TASK_TTL)
            && matches!(req.state, Signal::Thinking | Signal::Working);
        let renew_until = expires_at + RENEW_GRACE;

        // 消息流只在**消息真的变了**时记一笔。一轮工具调用里同一条说明会被反复
        // 上报（每次 PreToolUse 都带同一个 message），每次都记就成了噪音。
        //
        // 在 insert 之前算好：`prev` 是 `self.sessions` 的不可变借用，而下面那次
        // insert 要可变借用，两者不能重叠。
        let state = req.state;
        // 记一笔「什么时候完成的」。放在这里而不是 `expire` 里：完成的**那一刻**
        // 才是最准的，而且这一帧本来就要推给前端，不必额外再找时机。
        if state == Signal::Done {
            self.last_done = Some(SystemTime::now());
        }
        // **消息在入口处截断**，不指望上报方自觉：`/v1/state` 的 body 可以到 2 MB，
        // 而这条会上灯、进通知、进 200 条的历史流 —— 一个把文件内容当 message
        // 发的脚本就能把内存撑到几百 MB（issue #16）。
        let message = req
            .message
            .as_deref()
            .map(|text| crate::hookmap::clip(text, MAX_MESSAGE_CHARS));
        let previous_message = prev.and_then(|s| s.message.clone());
        let feed = message
            .as_deref()
            .filter(|text| !text.trim().is_empty())
            .filter(|text| previous_message.as_deref() != Some(*text))
            .map(|text| MessageEntry {
                at_ms: epoch_ms(SystemTime::now()),
                session: session.clone(),
                group: group.clone(),
                state,
                message: text.to_string(),
            });

        self.sessions.insert(
            session.clone(),
            Session {
                id: session,
                // 组和状态一样是后写覆盖：换个组上报就把这个会话挪过去
                group,
                state,
                agent,
                cwd,
                name,
                message,
                expires_at,
                since,
                pid,
                renew,
                renew_until,
                machine,
            },
        );
        self.enforce_session_cap();

        if let Some(entry) = feed {
            self.record_message(entry);
        }

        self.settle(now)
    }

    /// 会话表满了先丢「最快过期」的那一条。
    ///
    /// 正常用法的会话数是个位数；触到上限只可能是上报方在造（例如每次运行换一个
    /// 时间戳当 session id）。不这样的话一张表能一直涨到进程退出（issue #16）。
    ///
    /// 选「最快过期」而不是「最久没动」：前者本来也快自己走掉了，丢它造成的可见
    /// 变化最小。
    fn enforce_session_cap(&mut self) {
        while self.sessions.len() > MAX_SESSIONS {
            let Some(id) = self
                .sessions
                .iter()
                .min_by_key(|(_, session)| session.expires_at)
                .map(|(id, _)| id.clone())
            else {
                break;
            };
            self.sessions.remove(&id);
        }
    }

    /// 记一条消息进历史流。满了丢最旧的 —— 常驻应用不该无界增长。
    fn record_message(&mut self, entry: MessageEntry) {
        self.messages.push_back(entry);
        while self.messages.len() > MESSAGE_HISTORY {
            self.messages.pop_front();
        }
    }

    /// 最近上报过的消息，**从旧到新**。前端要倒序显示就自己 reverse。
    pub fn messages(&self) -> Vec<MessageEntry> {
        self.messages.iter().cloned().collect()
    }

    /// `now` 的唯一用途是算静默进度档位（前后比对要用），见 `progress_step`。
    pub fn clear(&mut self, session: &str, now: Instant) -> bool {
        self.remove_session(session, now).1
    }

    /// 返回 `(是否真的移除了会话, 可见状态是否变化)`。
    ///
    /// 第二个值指的是「前端渲染的东西变了」，即聚合值、会话列表或 tooltip 文本
    /// 任一发生变化 —— 不只是聚合值。移除非当前决定聚合的那一路会话时，聚合不变
    /// 但会话列表变了，多会话列表 UI 需要知道。
    ///
    /// HTTP 的 DELETE 需要区分这两者：清除一个本就不存在的会话要幂等地回
    /// `removed: false`，且不该被当成变化去推前端。
    ///
    /// `now` 同 `clear`：只用于静默进度档位。
    pub fn remove_session(&mut self, session: &str, now: Instant) -> (bool, bool) {
        let removed = self.sessions.remove(session).is_some();
        (removed, self.settle(now))
    }

    /// 某个会话的进程号。**只给本机界面用**（收件箱的「跳过去」）——
    /// `SessionView` 刻意不带 pid：那东西也是 `/v1/state` 的返回，会去只读面板
    /// 和手机，进程号没有理由跟着出门。
    pub fn session_pid(&self, id: &str) -> Option<u32> {
        self.sessions.get(id).and_then(|session| session.pid)
    }

    /// 某个会话的工作目录（同样只给「跳过去」用）。会话已经过期时返回 `None`。
    pub fn session_cwd(&self, id: &str) -> Option<String> {
        self.sessions
            .get(id)
            .and_then(|session| session.cwd.clone())
    }

    /// 清掉某一组的全部会话（用户从灯上右键「清除该组」）。
    ///
    /// 返回 `(移除了几个会话, 可见状态是否变化)` —— 两个值要分开报，理由同
    /// `remove_session`：清一个空的组不该被当成变化去推前端。
    ///
    /// `now` 同 `clear`：只用于静默进度档位。
    pub fn clear_group(&mut self, group: &str, now: Instant) -> (usize, bool) {
        // 两趟处理，同 `expire`：先只读地收集要删的 id，再动手删。
        // 一趟里边迭代边删要跟借用检查绕，反而更难看。
        let ids: Vec<String> = self
            .sessions
            .values()
            .filter(|s| s.group == group)
            .map(|s| s.id.clone())
            .collect();

        for id in &ids {
            self.sessions.remove(id);
        }

        (ids.len(), self.settle(now))
    }

    /// 把某一组「推迟」到 `until`：牌上不再催，状态一点不改。
    ///
    /// **为什么这是展示层的事，而不是一种新状态。** 开会时 billing 在等你批准，
    /// 你能做的只有「静音该组」（永久的、粗的）或者一直红着。中间那一档不存在，
    /// 而它恰恰是最常见的需求：「我知道，过十分钟再说」。把它做成一个状态
    /// （`snoozed`）会污染三处 —— 聚合要算它、通知要判它、统计要记它 ——
    /// 而它根本不描述智能体在干什么。所以它只是一个**截止时刻**：
    ///
    /// - 聚合、排序、通知、转发、统计、CLI 全部看不见它（它们读 `aggregate`，
    ///   而 `aggregate` 里没有这个字段）；
    /// - 前端拿它把这一行画淡、把「已持续」换成倒计时（见 `SignalLamp`）。
    ///
    /// `state` 是按下那一刻这一组的聚合，**它一变推迟就作废**（见 [`Snooze`]）。
    ///
    /// 到点自动失效，**不发通知**：用户说的是「过十分钟再说」，不是「十分钟后
    /// 叫我一次」。灯自己会重新变亮 —— 那已经够了。
    ///
    /// 不落盘，见 `snooze` 字段的注释。
    pub fn snooze(&mut self, group: &str, state: Signal, until: SystemTime) {
        self.snooze
            .insert(group.to_string(), Snooze { until, state });
    }

    /// 取消推迟（用户又点了一次菜单）。
    pub fn clear_snooze(&mut self, group: &str) {
        self.snooze.remove(group);
    }

    /// 这一组推迟到什么时候。**不判过期** —— 过期的判断留给读的人做：
    /// 前端拿绝对时刻和自己的钟比，后端在 `expire` 里回收。
    ///
    /// 但**状态已经变了的一律当作没推迟**：那一刻在等的是批准，现在它在报错，
    /// 后者是个新事实，不该被旧动作压住。菜单和快照都走这里，所以两处不会
    /// 出现「菜单写着取消推迟、牌上却一点没淡」（或者反过来）。
    pub fn snooze_until(&self, group: &str) -> Option<SystemTime> {
        let snooze = self.snooze.get(group)?;
        (self.group_state(group) == snooze.state).then_some(snooze.until)
    }

    /// 回收已经到点、或者状态已经变过的推迟项。由 `expire` 每拍调用。
    ///
    /// 返回值**不参与「有没有可见变化」**：到点这件事对后端不是状态变化（聚合
    /// 从头到尾没动过），而牌重新变亮是前端自己按秒算出来的。把它算成变化只会
    /// 让每个到点的组各推一帧，前端拿到的东西和它已经画出来的一模一样。
    pub fn prune_snooze(&mut self, now: SystemTime) {
        // 两趟，同 `expire`：`retain` 的闭包里不能再借 `self`（`group_state` 要）。
        let dead: Vec<String> = self
            .snooze
            .iter()
            .filter(|(group, snooze)| {
                snooze.until <= now || self.group_state(group) != snooze.state
            })
            .map(|(group, _)| group.clone())
            .collect();
        for group in dead {
            self.snooze.remove(&group);
        }
    }

    /// 清掉某台远程机器的全部会话（多机中枢）。
    ///
    /// 用户把一台机器从设置里删掉、或者把它关掉时调用 —— 否则那些会话会一直挂在
    /// 灯上直到 TTL 到期，而「配置里已经没有这台机器了，牌还在」是最难解释的一种
    /// 不一致。**关掉也算删掉**：`enabled: false` 的语义就是「我不要看它」。
    ///
    /// 返回 `(移除了几个, 可见状态是否变化)`，理由同 [`Store::clear_group`]。
    pub fn clear_machine(&mut self, machine: &str, now: Instant) -> (usize, bool) {
        let ids: Vec<String> = self
            .sessions
            .values()
            .filter(|s| s.machine.as_deref() == Some(machine))
            .map(|s| s.id.clone())
            .collect();

        for id in &ids {
            self.sessions.remove(id);
        }

        (ids.len(), self.settle(now))
    }

    /// 当前快照里出现过的所有远程机器名。
    ///
    /// 轮询器拿它和设置里的列表求差集，用来清掉「配置里已经没有的机器」。不从设置
    /// 反推：会话可能来自一次已经改掉的配置，唯一可信的来源是状态本身。
    pub fn remote_machines(&self) -> Vec<String> {
        let mut names: Vec<String> = self
            .sessions
            .values()
            .filter_map(|s| s.machine.clone())
            .collect();
        names.sort();
        names.dedup();
        names
    }

    /// `now` 只用于静默进度档位（见 `progress_step`）—— 暂停本身不改变进度，
    /// 但前后比对要用同一个时钟，否则切换暂停的瞬间会凭空多出一次「有变化」。
    pub fn set_paused(&mut self, paused: bool, now: Instant) -> bool {
        self.paused = paused;
        self.settle(now)
    }

    /// 用「进程还在不在」修正会话 —— **必须在 [`Store::expire`] 之前调用**
    /// （`sweep` 里就是这么排的）。
    ///
    /// 两件事：
    ///
    /// 1. **进程没了就立刻删。** 不等 TTL：智能体被 `kill -9` 时不会再发
    ///    `SessionEnd`，而灯上还要错 5–10 分钟（再沉默 30 分钟）才消失。
    /// 2. **进程还在、且这一帧是长任务 → 续期。** 一次跑 20 分钟的构建在这期间
    ///    **一个事件都不会触发**；它自带的 30 分钟 TTL 到期后由这里续上。
    ///
    /// ⚠️ **进程活着不等于在干活** —— 这是后来才纠正的一条。早先这里对
    /// `working` / `thinking` 一律续期，于是 API 超时、卡在重试、界面停在那儿
    /// 不动的会话会**永远**显示「执行中」：探活绕过了 TTL，用户连「静默超时」
    /// 都调不动它。现在只有长任务帧能续（见 [`LONG_TASK_TTL`]），其余工作态
    /// 到点老实转 `stale` —— 灯宁可说「它没动静了」，也不要假装还在跑。
    ///
    /// `permission` / `attention` / `error` 是「有人在等」，进程活着**不能**说明
    /// 那件事已经过去了，照旧走沉默那条路（TTL → stale → 宽限期后删除）。
    /// `done` 也一样 —— 它本来就会按时消失。
    pub fn refresh_liveness(&mut self, now: Instant, alive: &dyn Fn(u32) -> bool) -> bool {
        // 两趟处理，理由同 `expire`：先只读地判定，再动手改。
        let mut to_remove = Vec::new();
        let mut to_extend = Vec::new();
        for (id, session) in &self.sessions {
            let Some(pid) = session.pid else {
                continue;
            };
            if !alive(pid) {
                to_remove.push(id.clone());
                continue;
            }
            if now < session.expires_at || session.state == Signal::Done {
                continue;
            }
            // 三档可续期：
            // - `idle`：「待命」本来就不产生事件，进程活着它就还是待命；
            // - `thinking` / `working`：**只有长任务帧**，且不超过 `renew_until`
            //   —— 见上面那段警告与 `RENEW_GRACE`。
            let extendable = match session.state {
                Signal::Idle => true,
                Signal::Thinking | Signal::Working => {
                    session.renew && now < session.renew_until
                }
                _ => false,
            };
            if extendable {
                to_extend.push(id.clone());
            }
        }

        for id in to_remove {
            self.sessions.remove(&id);
        }
        for id in to_extend {
            if let Some(session) = self.sessions.get_mut(&id) {
                session.expires_at = now + LIVENESS_RECHECK;
            }
        }

        self.settle(now)
    }

    /// 处理静默超时的会话：转入 `stale`，而不是直接删掉。
    ///
    /// 由 sweep 任务定期调用。这是「智能体消失后灯还会错多久」的唯一闸门。
    ///
    /// **进度跨档也算变化**：一个 `stale` 会话在宽限期内什么都不发生（状态不变、
    /// 集合不变），但细环每分每秒都在缩短。不把它算成变化的话，环会停在刚转
    /// `stale` 那一刻画好的长度上，直到会话被删掉 —— 比不画更误导。
    /// 分档而不逐次推的理由见 `progress_step`。
    pub fn expire(&mut self, now: Instant) -> bool {

        // 两趟处理：先只读地判定谁该走哪条路，再改动。
        // 一趟里同时 retain + 改字段需要绕借用检查，反而更难看。
        let mut to_remove = Vec::new();
        let mut to_stale = Vec::new();
        for (id, session) in &self.sessions {
            if now < session.expires_at {
                continue;
            }
            // done 的语义就是「完成，回到常态」，直接消失；
            // 已经是 stale 的再到期就真删掉。
            //
            // **手动设的状态也直接收掉，不转 stale**：它又不是智能体，「它沉默了」
            // 对一枚用户自己按出来的牌子毫无意义；更要紧的是 `STALE_GRACE` 有
            // 30 分钟，一条 stale 的手动会话会一直压着底下真实会话，灯在半个
            // 小时里既不说实话、也不把控制权还回去。想继续用就再设一次。
            if matches!(session.state, Signal::Done | Signal::Stale)
                || self.is_manual(session)
            {
                to_remove.push(id.clone());
            } else {
                to_stale.push(id.clone());
            }
        }

        for id in to_remove {
            self.sessions.remove(&id);
        }
        for id in to_stale {
            if let Some(session) = self.sessions.get_mut(&id) {
                session.state = Signal::Stale;
                session.expires_at = now + STALE_GRACE;
                // since 保持不动，于是面板里的 age 读起来是「沉默多久了」
            }
        }

        // 到点的推迟项在这里回收（每拍一次，够廉价）。**不算变化** —— 理由见
        // `prune_snooze`：牌重新变亮是前端按自己的钟画的，后端推一帧只会推一份
        // 前端已经画出来的东西。
        self.prune_snooze(SystemTime::now());

        self.settle(now)
    }

    /// 一条会话都没有 —— 巡检可以放慢。
    ///
    /// 判据刻意是「会话表空不空」，**不是**「最近有没有变化」：后者会把「有会话、
    /// 但正好安静待着」的灯也拖进慢档，而那时 TTL 正在倒计时（`done` 只活 180 秒），
    /// 慢一拍就等于过期晚一拍，细环的进度也跟着跳。会话表空了才是真没事可做 ——
    /// 没有东西会过期，也没有 pid 要探。
    ///
    /// 推迟项（`snooze`）的倒计时也跟着放慢，但那是前端按自己的钟画的，后端只在
    /// 到点那一拍回收，晚一秒回收不会让牌一直亮着。
    pub fn is_idle(&self) -> bool {
        self.sessions.is_empty()
    }

    /// 聚合：跨会话取最高优先级 —— 「红 > 黄 > 绿」就实现在这里。
    /// 这样别的会话报绿不会顶掉正在等授权的那一路红，而等授权的那一路
    /// 自己恢复工作后红又自然消失，不会卡在红上。
    pub fn aggregate(&self) -> Signal {
        if self.paused {
            return Signal::Off;
        }
        // 没有任何会话时给 Offline 而不是 Idle：后者会被读成
        // 「智能体在待命」，那是错的。
        self.winner().map(|s| s.state).unwrap_or(Signal::Offline)
    }

    pub fn snapshot(&self) -> Snapshot {
        self.snapshot_at(Instant::now())
    }

    /// 时间可注入的版本。`stale_progress` 依赖「现在」，用真实时钟就没法单测。
    pub fn snapshot_at(&self, now: Instant) -> Snapshot {
        let mut groups: Vec<GroupView> = self
            .group_names()
            .into_iter()
            .map(|name| {
                let winner = self.winner_in(&name);
                let sessions = self.views_in(&name, now);
                // 远程组（多机中枢）优先：`mac-mini/ci` 要读成 `mac-mini · ci`。
                // 再退回「按会话分组」那种 UUID → 「目录 · 智能体」的翻译。
                let default_label = remote_label(&name, &sessions)
                    .or_else(|| session_label(&name, &sessions));
                GroupView {
                    default_label,
                    aggregate: winner.map(|s| s.state).unwrap_or(Signal::Offline),
                    message: winner.and_then(|s| s.message.clone()),
                    // 这一组进入当前状态多久了 —— 牌上「已持续」那一段
                    since_ms: winner.map(|s| epoch_ms(s.since)).unwrap_or(0),
                    // 细环取的是**决定聚合那个会话**的进度（见字段注释）
                    stale_progress: winner.and_then(|s| stale_progress(s, now)),
                    // 推迟是用户对**这一行**下的令，和聚合无关（但绑在「下令那一刻
                    // 的状态」上，状态一变就作废 —— 见 `Snooze`）。过期项在
                    // `expire` 里回收，这里原样给出 —— 前端自己会比钟。
                    snooze_until_ms: self
                        .snooze_until(&name)
                        .map(epoch_ms)
                        .unwrap_or(0),
                    sessions,
                    name,
                }
            })
            .collect();

        // 最紧急的排在最前：灯球上牌的顺序就是优先级顺序，瞥一眼先看到该看的那块。
        // 平局按名字，保证顺序稳定。
        //
        // 排序放在服务端而不是前端，是为了让「哪几块牌可见」只有一个判断点 ——
        // 窗口高度取决于可见牌的高度，Rust 必须和前端算出同一批牌。
        groups.sort_by(|a, b| {
            b.aggregate
                .priority()
                .cmp(&a.aggregate.priority())
                .then_with(|| a.name.cmp(&b.name))
        });

        Snapshot {
            aggregate: self.aggregate(),
            paused: self.paused,
            since_ms: self.since.map(epoch_ms).unwrap_or(0),
            message: self.winner().and_then(|s| s.message.clone()),
            last_done_ms: self.last_done.map(epoch_ms).unwrap_or(0),
            groups,
        }
    }

    /// 所有组名，排序过 —— 牌的顺序因此稳定，不随 HashMap 的迭代顺序跳。
    fn group_names(&self) -> Vec<String> {
        let mut names: Vec<String> = self.sessions.values().map(|s| s.group.clone()).collect();
        names.sort();
        names.dedup();
        names
    }

    fn views_in(&self, group: &str, now: Instant) -> Vec<SessionView> {
        let mut views: Vec<SessionView> = self
            .sessions
            .values()
            .filter(|s| s.group == group)
            .map(|s| SessionView {
                id: s.id.clone(),
                state: s.state,
                agent: s.agent.clone(),
                cwd: s.cwd.clone(),
                name: s.name.clone(),
                message: s.message.clone(),
                // duration_since 而非 saturating_duration_since：后者对 SystemTime
                // 尚未稳定。自定义时钟回拨时 unwrap_or_default 退化成 0，可接受。
                age_ms: SystemTime::now()
                    .duration_since(s.since)
                    .unwrap_or_default()
                    .as_millis() as u64,
                stale_progress: stale_progress(s, now),
                machine: s.machine.clone(),
            })
            .collect();
        views.sort_by(|a, b| {
            b.state.priority().cmp(&a.state.priority()).then_with(|| a.id.cmp(&b.id))
        });
        views
    }

    /// 某组里的会话，`(完整 id, 人读标签)` 列表，按优先级排序。
    ///
    /// 右键菜单的「移除此会话」要用它：菜单项 id 只能带固定的动作前缀（会话 id
    /// 可以是任意字符串），完整 id 放在后缀里；标签只用于让人认出是哪一条。
    /// 标签取法和灯上的 `session_label()` 一致 —— 标题 / 项目末段 · 智能体，
    /// 缺哪个用哪个。这里是**另一份**实现（会话可能在组里，组名不等于 id），
    /// 所以标题那一级也要照抄，否则灯上是「修登录」、菜单里还是项目名。
    pub fn session_labels_in(&self, group: &str) -> Vec<(String, String)> {
        let now = Instant::now();
        self.views_in(group, now)
            .into_iter()
            .map(|view| {
                let title = view
                    .name
                    .as_deref()
                    .map(str::trim)
                    .filter(|t| !t.is_empty());
                let project = view.cwd.as_deref().map(crate::config::project_name);
                let head = title.map(str::to_string).or(project);
                let label = match (head, view.agent.as_deref()) {
                    (Some(head), Some(agent)) => format!("{head} · {agent}"),
                    (Some(head), None) => head,
                    (None, Some(agent)) => agent.to_string(),
                    (None, None) => view.id.clone(),
                };
                (view.id, label)
            })
            .collect()
    }

    fn is_manual(&self, session: &Session) -> bool {
        self.manual_sessions.contains(&session.id)
    }

    /// 优先级最高者；平局时取最近进入该状态的，再平局取 id 最小者，保证结果确定。
    ///
    /// **全局聚合不看手动标记**：所有会话（含手动那条）按普通优先级比，一颗灯
    /// 被手动设成绿，不该把别处「等授权」的红从托盘、物理灯、今日统计里抹掉
    /// —— 那些问的是「世界是什么样」。
    fn winner(&self) -> Option<&Session> {
        self.sessions.values().max_by(|a, b| by_priority(a, b))
    }

    /// 组里**真实会话**的最高优先级（手动那条不算）。
    fn real_winner_in(&self, group: &str) -> Option<&Session> {
        self.sessions
            .values()
            .filter(|s| s.group == group && !self.is_manual(s))
            .max_by(|a, b| by_priority(a, b))
    }

    /// 这一组用户手动设的那条会话。转了 `stale` 就不再算数（正常路径上
    /// `expire` 会直接把它删掉，这里只是兜住别的来路）。
    fn manual_winner_in(&self, group: &str) -> Option<&Session> {
        self.sessions
            .values()
            .filter(|s| s.group == group && self.is_manual(s) && s.state != Signal::Stale)
            .max_by(|a, b| by_priority(a, b))
    }

    /// 某一组里决定牌面颜色和消息的会话。
    ///
    /// **手动设的优先**：那是用户对这一盏灯下的指令，不是又一条等着被优先级
    /// 比下去的上报。早先它就是普通会话，于是组里只要有个更紧急的智能体会话
    /// （`working` / `permission` / `error` …），点「空闲」之后牌上一个像素都
    /// 不会变 —— 用户看到的就是「手动设置没生效」。
    ///
    /// 只在**这一组的牌面**上优先：全局聚合仍按普通优先级取最大值
    /// （`Store::winner`），告警判定也不看牌面（`GroupView::alert_state`）。
    /// 某一组此刻的牌面聚合。没有会话时是 `Offline`。
    ///
    /// 和 `snapshot_at` 里那一行是**同一个算法**（`winner_in` 的状态，缺失即
    /// `Offline`），只是不用为此生成一整份快照。右键菜单用它决定「推迟」这一项
    /// 该不该可点 —— 空闲的组本来就不催人，给它一个「别催我」等于按下去没反应。
    pub fn group_state(&self, group: &str) -> Signal {
        self.winner_in(group)
            .map(|session| session.state)
            .unwrap_or(Signal::Offline)
    }

    fn winner_in(&self, group: &str) -> Option<&Session> {
        self.manual_winner_in(group)
            .or_else(|| self.real_winner_in(group))
            // 手动那条若转了 stale、组里又没有别的会话：还是把它画出来，别让
            // 牌子突然说「没有智能体在上报」（那不等于「沉默了」）。
            .or_else(|| {
                self.sessions
                    .values()
                    .filter(|s| s.group == group)
                    .max_by(|a, b| by_priority(a, b))
            })
    }

    /// 某一组「打开项目目录」该用哪个目录。
    ///
    /// 取**真实会话**的 winner 而不是牌面的 winner：手动那条会话没有 `cwd`，
    /// 照原来的写法，用户手动设过一次状态之后「打开项目目录」就会无故置灰。
    pub fn winner_cwd_in(&self, group: &str) -> Option<String> {
        self.real_winner_in(group)
            .or_else(|| self.manual_winner_in(group))
            .and_then(|s| s.cwd.clone())
    }

    /// 用于前后比对：只要会话集合、聚合值或 tooltip 文本变了就返回不同的值。
    ///
    /// `now` 是必需的：静默进度依赖它（见 `Visible::progress`）。
    fn visible(&self, now: Instant) -> Visible {
        let mut sessions: Vec<(String, String, Signal, Option<String>)> = self
            .sessions
            .iter()
            .map(|(k, s)| (k.clone(), s.group.clone(), s.state, s.name.clone()))
            .collect();
        // 按会话名排序即可得到规范顺序（会话名唯一），无需 Signal 实现 Ord
        sessions.sort_by(|a, b| a.0.cmp(&b.0));

        let mut progress: Vec<(String, u8)> = self
            .sessions
            .iter()
            .map(|(id, s)| (id.clone(), progress_step(stale_progress(s, now))))
            .collect();
        progress.sort();

        Visible {
            aggregate: self.aggregate(),
            paused: self.paused,
            message: self.winner().and_then(|s| s.message.clone()),
            sessions,
            progress,
        }
    }

    /// 和 `last_pushed` 比对：这一帧和上次推给前端的那一帧不一样就算变化。
    ///
    /// **首次调用（还没有基线）时算有变化**：`last_pushed` 是 `None` 表示前端还没
    /// 收到过任何东西，这时哪怕内容一样也得推一次，否则前端永远停在初始状态。
    fn settle(&mut self, now: Instant) -> bool {
        // 会话没了（清除该组 / 到期 / 被上限淘汰）就把手动标记一起收掉：
        // 留着的话，将来同一个 id 的普通上报会被误认成「用户手动设的」。
        // 放在这里是唯一一个所有改动路径都会经过的点，不必在五处各删一次。
        let sessions = &self.sessions;
        self.manual_sessions.retain(|id| sessions.contains_key(id));

        let current = self.visible(now);
        let changed = match &self.last_pushed {
            Some(previous) => *previous != current,
            None => true,
        };
        self.last_pushed = Some(current);
        if changed {
            self.since = Some(SystemTime::now());
        }
        changed
    }
}

/// 会话分组的默认显示名：「目录末段 · 智能体」。
///
/// **为什么需要**：按会话分组时组名就是会话 id，多半是一串 UUID。真拿它当牌子
/// 上的字，一排牌全是 `9f3c1a2e-…`，等于没显示 —— 用户看不出哪个窗口是哪个。
///
/// **为什么目录在前**：牌宽是固定的（`size × 7`），名字那一行还要跟状态文字分，
/// 所以这个词**一定会被截断**，能看见的只有前几个字。而按会话分组的典型情形恰恰
/// 是「同一个智能体开了好几个窗口」—— 那时智能体名是重复的噪音，只有项目名能
/// 把它们区分开。项目放前面，截断切掉的就是那截重复的尾巴。
///
/// **怎么知道这个组是按会话分出来的**：`Settings::resolve_group` 在按会话分组时
/// 直接拿会话 id 当组名，所以只有那种情况下「组名 == 组内某个会话的 id」才成立。
/// 显式给了 `group`、或者按目录分组时，组名是用户或路径给的字符串，不会恰好等于
/// 一个会话 id。这里就靠这条判据区分，不需要额外的标志位。
///
/// `name` / `agent` / `cwd` 都拿不到时返回 `None`，前端退回原始组名 —— 那时能
/// 显示的只有那个 id，不好读，但总比编一个假的强。
fn session_label(name: &str, sessions: &[SessionView]) -> Option<String> {
    let session = sessions.iter().find(|s| s.id == name)?;
    let agent = session
        .agent
        .as_deref()
        .map(str::trim)
        .filter(|a| !a.is_empty());
    // 会话自己报上来的标题最贴切（用户在 agent 工具里改过名的就是这个）。
    // 用户手动改的组名在更上层 `group_meta` 里，仍然优先于这里。
    let title = session
        .name
        .as_deref()
        .map(str::trim)
        .filter(|t| !t.is_empty());
    let project = session
        .cwd
        .as_deref()
        .map(crate::config::project_name)
        .filter(|p| !p.is_empty());

    // 标题替代的是「项目名」那一段，智能体名照旧缀在后面 —— `default_label` 是
    // 收件箱 / 转发摘要 / Web 面板用的全名，那里多一个智能体名是有用信息。
    let head = title.map(str::to_string).or(project);
    match (head, agent) {
        (Some(head), Some(agent)) => Some(format!("{head} · {agent}")),
        (Some(head), None) => Some(head),
        (None, Some(agent)) => Some(agent.to_string()),
        (None, None) => None,
    }
}

/// 远程组的显示名：`mac-mini/ci` → `mac-mini · ci`。
///
/// 多机中枢（见 `docs/plan-multi-machine.md` §2.5）。组名里的 `/` 是命名空间分隔符，
/// 直接画在牌上会读成「一个叫 mac-mini/ci 的组」，而它其实是「mac-mini 这台机器上的
/// ci 组」—— 一个斜杠之差，含义完全不同。
///
/// **判据是数据而不是字符串**：组内**所有**会话都带同一个 `machine` 才算远程组。
/// 不用「组名里有没有 `/`」：用户完全可以自己起一个叫 `feat/login` 的组，那和机器
/// 没有关系，把它改写成 `feat · login` 就是凭空造了一层不存在的语义。
///
/// 混合的情况（组里既有本机会话又有远程会话）返回 `None` —— 那意味着有人的组名
/// 恰好撞上了 `{机器}/{组}` 这个形状，此时退回原始组名最诚实。
fn remote_label(name: &str, sessions: &[SessionView]) -> Option<String> {
    let machine = sessions.first()?.machine.as_deref()?;
    if !sessions.iter().all(|s| s.machine.as_deref() == Some(machine)) {
        return None;
    }
    // 组名去掉「机器/」前缀。前缀对不上（不该发生，但组名是外部输入）时退回机器名。
    let rest = name
        .strip_prefix(machine)
        .and_then(|tail| tail.strip_prefix('/'))
        .map(str::trim)
        .filter(|rest| !rest.is_empty());
    Some(match rest {
        Some(rest) => format!("{machine} · {rest}"),
        None => machine.to_string(),
    })
}

/// 静默进度分几档。
///
/// **为什么要分档**：`stale_progress` 是个连续的 0.0–1.0，而 `sweep` 每 250ms
/// 醒一次。直接把连续值放进 `Visible` 做前后比对的话，**每次都比出「有变化」**，
/// 于是灯球在整段宽限期里每秒收到 4 次推送，窗口跟着重排 —— 细环本身是给
/// 「省着看」的状态用的，为它把 CPU 烧起来得不偿失。
///
/// 细环是**环的长短**，5 分钟的宽限期里肉眼能看出的变化也就那么几档；而且
/// conic-gradient 的角度变化本身就是离散的。分 16 档（每档约 19 秒）比平滑
/// 动画粗，但换来的是这个常驻窗口在沉默时几乎不工作。
///
/// `None`（非 stale）归到第 0 档 —— 它和「即将消失」都是「没有环」，
/// 不需要区分。
const PROGRESS_STEPS: u8 = 16;

fn progress_step(progress: Option<f32>) -> u8 {
    match progress {
        Some(p) => (p * PROGRESS_STEPS as f32).ceil() as u8,
        None => 0,
    }
}

/// 一个会话的沉默进度：1.0 = 刚转 `stale`，0.0 = 即将被删除。
///
/// 组和会话两处都取它，`visible` 的档位比对也走它 —— 摘成自由函数是为了这三处
/// 用的是同一个定义，不会各自漂移。档位换算见 `progress_step`。
fn stale_progress(session: &Session, now: Instant) -> Option<f32> {
    (session.state == Signal::Stale).then(|| {
        let remaining = session.expires_at.saturating_duration_since(now);
        (remaining.as_secs_f32() / STALE_GRACE.as_secs_f32()).clamp(0.0, 1.0)
    })
}

/// 优先级最高者胜；平局取最近进入该状态的，再平局取 id 最小者 —— 结果确定。
fn by_priority(a: &Session, b: &Session) -> std::cmp::Ordering {
    a.state
        .priority()
        .cmp(&b.state.priority())
        .then_with(|| a.since.cmp(&b.since))
        .then_with(|| b.id.cmp(&a.id))
}

fn epoch_ms(time: SystemTime) -> u64 {
    time.duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 大部分用例只用一个组，摊平后就是「所有会话」。
    fn sessions(snapshot: &Snapshot) -> Vec<SessionView> {
        snapshot.all_sessions().cloned().collect()
    }

    fn rep(s: &mut Store, t: Instant, session: &str, state: Signal) -> bool {
        let mut req = Report::new(state);
        req.session = Some(session.to_string());
        let ttl = ttl_of(req.state, req.ttl_ms);
        s.apply(t, req, ttl)
    }

    /// 指定组的版本，多组场景（如 clear_group 的用例）用它。
    fn rep_in(s: &mut Store, t: Instant, session: &str, group: &str, state: Signal) -> bool {
        let mut req = Report::new(state);
        req.session = Some(session.to_string());
        req.group = Some(group.to_string());
        let ttl = ttl_of(req.state, req.ttl_ms);
        s.apply(t, req, ttl)
    }

    /// `source` 只影响「接入」页怎么分组，**不参与任何决策** —— 所以缺省值是
    /// `agent`，而空串 / 空白也算没声明（老上报方就是这么发的）。
    #[test]
    fn the_source_defaults_to_agent_and_blank_counts_as_unset() {
        let mut req = Report::new(Signal::Working);
        assert_eq!(req.source_id(), DEFAULT_SOURCE);

        req.source = Some("   ".into());
        assert_eq!(req.source_id(), DEFAULT_SOURCE, "空白不算声明");

        req.source = Some("  system ".into());
        assert_eq!(req.source_id(), "system", "两头空白要去掉");

        // 认不出来的一律原样返回：这一层不认识类别清单（界面把它归到「自定义」）
        req.source = Some("whatever".into());
        assert_eq!(req.source_id(), "whatever");
    }

    /// 测试里的 TTL：**内置默认那一档**（`Settings::default()` 没有任何逐状态覆盖）。
    /// 要测「用户设的覆盖」和「显式 `ttl_ms` 覆盖」就自己调 `state_ttl`。
    fn ttl_of(state: Signal, explicit_ms: Option<u64>) -> Duration {
        state_ttl(state, explicit_ms, &Settings::default())
    }

    /// 消息在**入口处**截断：它会进灯、通知和 200 条历史流，而 HTTP body 可以到
    /// 2 MB —— 一个把文件内容当 `message` 发的脚本就能把内存撑爆（issue #16）。
    #[test]
    fn an_overlong_message_is_clipped_when_it_enters() {
        let mut store = Store::default();
        let t = Instant::now();
        let mut req = Report::new(Signal::Working);
        req.session = Some("s".into());
        req.message = Some("汉".repeat(500));
        let ttl = ttl_of(req.state, None);
        store.apply(t, req, ttl);

        let snapshot = store.snapshot();
        let message = snapshot.groups[0].sessions[0].message.clone().unwrap();
        assert_eq!(
            message.chars().count(),
            MAX_MESSAGE_CHARS + 1,
            "200 个字符 + 一个省略号"
        );
        // 历史流里那一份也必须是截过的
        assert_eq!(store.messages()[0].message, message);
    }

    /// 会话表有上限：一个「每次运行换一个 session id」的上报方不该让内存无界增长。
    #[test]
    fn the_session_table_stops_growing_at_the_cap() {
        let mut store = Store::default();
        let t = Instant::now();
        for index in 0..(MAX_SESSIONS + 20) {
            rep(&mut store, t, &format!("s{index}"), Signal::Working);
        }
        assert_eq!(store.snapshot().all_sessions().count(), MAX_SESSIONS);
    }

    /// 造一个会话视图 —— 这几个用例只看 `session_label` 关心的 `id` / `agent` / `cwd`。
    fn session(id: &str, agent: Option<&str>, cwd: Option<&str>) -> SessionView {
        SessionView {
            id: id.to_string(),
            state: Signal::Working,
            agent: agent.map(str::to_string),
            cwd: cwd.map(str::to_string),
            name: None,
            message: None,
            age_ms: 0,
            stale_progress: None,
            machine: None,
        }
    }

    /// 按会话分组时，牌上显示「目录末段 · 智能体」，而不是那一串 UUID。
    ///
    /// 这是这个字段存在的全部理由：不这么写，一排牌全是 `9f3c1a2e-…`，
    /// 「哪个窗口是哪个」等于没显示。
    ///
    /// **顺序是有意的**：牌宽固定、名字一定被截断，所以只有前几个字看得见；
    /// 而按会话分组的典型情形是「同一个智能体开了好几个窗口」，那时智能体名是
    /// 重复的，能区分的只有项目名 —— 所以项目放前面。
    #[test]
    fn a_session_group_is_labelled_by_project_and_agent() {
        let s = [session(
            "9f3c1a2e",
            Some("claude-code"),
            Some("/Users/me/code/SignalHub"),
        )];
        assert_eq!(
            session_label("9f3c1a2e", &s).as_deref(),
            Some("SignalHub · claude-code")
        );
    }

    /// 会话报了标题就用它替代项目名：同一个目录开两个窗口时，只有标题分得开。
    /// 智能体名照旧缀在后面 —— `default_label` 是收件箱 / 转发摘要用的全名。
    #[test]
    fn a_session_group_prefers_the_reported_title() {
        let mut s = session("9f3c1a2e", Some("claude-code"), Some("/code/SignalHub"));
        s.name = Some("修登录".into());
        assert_eq!(
            session_label("9f3c1a2e", &[s.clone()]).as_deref(),
            Some("修登录 · claude-code")
        );

        // 空白标题当作没报，不能把项目名也顶掉
        s.name = Some("   ".into());
        assert_eq!(
            session_label("9f3c1a2e", &[s]).as_deref(),
            Some("SignalHub · claude-code")
        );
    }

    /// 标题是身份信息：这次事件没带（读 transcript 失败、或对端老版本不发）时
    /// 要沿用上一次记住的，不能把牌上的名字抹回去。
    #[test]
    fn a_missing_name_does_not_erase_the_remembered_one() {
        let (mut s, t) = (Store::default(), Instant::now());
        let mut first = Report::new(Signal::Working);
        first.session = Some("a".into());
        first.name = Some("修登录".into());
        let ttl = ttl_of(first.state, first.ttl_ms);
        s.apply(t, first, ttl);

        let mut second = Report::new(Signal::Thinking);
        second.session = Some("a".into());
        let ttl = ttl_of(second.state, second.ttl_ms);
        s.apply(t, second, ttl);

        assert_eq!(
            sessions(&s.snapshot())[0].name.as_deref(),
            Some("修登录"),
            "后续事件没带名字，不等于名字没了"
        );

        // 显式带新名字要能换掉旧的
        let mut third = Report::new(Signal::Thinking);
        third.session = Some("a".into());
        third.name = Some("改个名".into());
        let ttl = ttl_of(third.state, third.ttl_ms);
        s.apply(t, third, ttl);
        assert_eq!(sessions(&s.snapshot())[0].name.as_deref(), Some("改个名"));
    }

    /// **组名不是会话 id 的组一律不动** —— 它们是显式 `group` 给的、或按目录分出来的，
    /// 名字本来就是人给的字（或那条路径）。悄悄换掉等于推翻用户的命名。
    ///
    /// 这条同时也是那段判据的锚：`resolve_group` 只在按会话分组时拿会话 id 当组名，
    /// 所以「组名 ≠ 会话 id」就等价于「不是会话分组出来的」。
    #[test]
    fn groups_named_by_hand_or_by_path_keep_their_name() {
        let s = [session(
            "uuid-1",
            Some("claude-code"),
            Some("/Users/me/code/SignalHub"),
        )];
        assert_eq!(session_label("builds", &s), None, "显式给的组名");
        assert_eq!(
            session_label("/Users/me/code/SignalHub", &s),
            None,
            "按目录分的组名"
        );
    }

    /// 信息缺一半时给能给的：只有 agent 就显示 agent，只有目录就显示目录末段。
    #[test]
    fn a_partial_session_still_gets_a_readable_label() {
        assert_eq!(
            session_label("s1", &[session("s1", Some("claude-code"), None)]).as_deref(),
            Some("claude-code")
        );
        assert_eq!(
            session_label("s1", &[session("s1", None, Some("/code/api"))]).as_deref(),
            Some("api")
        );
    }

    /// 两样都拿不到时返回 `None`，让前端退回原始组名 —— 编一个假名字比显示 UUID 更糟。
    #[test]
    fn no_identity_at_all_falls_back_to_the_raw_name() {
        assert_eq!(session_label("s1", &[session("s1", None, None)]), None);
        // 空白串不算数，否则会拼出「 · api」这种开头缺一截的名字
        assert_eq!(session_label("s1", &[session("s1", Some("   "), None)]), None);
        // 组内没有会话（正常到不了，防御）
        assert_eq!(session_label("s1", &[]), None);
    }

    /// 没有任何会话时是 Offline 而不是 Idle：后者会被读成「智能体在待命」
    #[test]
    fn an_empty_store_is_offline_not_idle() {
        let s = Store::default();
        assert_eq!(s.aggregate(), Signal::Offline);
    }

    #[test]
    fn aggregate_takes_highest_priority_across_sessions() {
        let (mut s, t) = (Store::default(), Instant::now());
        rep(&mut s, t, "a", Signal::Working);
        rep(&mut s, t, "b", Signal::Permission);
        assert_eq!(s.aggregate(), Signal::Permission);
    }

    /// 核心规则：另一路会话报绿不能顶掉正在等授权的那一路红。
    #[test]
    fn ordinary_work_does_not_override_pending_permission() {
        let (mut s, t) = (Store::default(), Instant::now());
        rep(&mut s, t, "a", Signal::Permission);
        rep(&mut s, t, "b", Signal::Working);

        assert_eq!(s.aggregate(), Signal::Permission);
        assert!(sessions(&s.snapshot())
            .iter()
            .any(|v| v.id == "a" && v.state == Signal::Permission));
    }

    /// 用户批准后，那一路自己发新事件即可让红消失 —— 不存在卡死的红色。
    #[test]
    fn resolving_permission_in_same_session_falls_back() {
        let (mut s, t) = (Store::default(), Instant::now());
        rep(&mut s, t, "a", Signal::Permission);
        rep(&mut s, t, "a", Signal::Working);
        assert_eq!(s.aggregate(), Signal::Working);
    }

    /// done 的语义是「完成，回到常态」，所以它到期后直接消失，不转 stale
    #[test]
    fn done_expires_away_without_becoming_stale() {
        let (mut s, t) = (Store::default(), Instant::now());
        rep(&mut s, t, "a", Signal::Done);
        // 从内置默认推，别写死秒数 —— 默认值会随产品调优变（`done` 就从 30s
        // 放宽到过 180s），写死的话每次调默认都要来改一遍测试。
        let ttl = Signal::Done.default_ttl();

        assert!(!s.expire(t + ttl - Duration::from_secs(1)));
        assert_eq!(s.aggregate(), Signal::Done);

        assert!(s.expire(t + ttl + Duration::from_secs(1)));
        assert!(sessions(&s.snapshot()).is_empty(), "不该留下 stale 会话");
        assert_eq!(s.aggregate(), Signal::Offline);
    }

    /// 牌走掉之后，「刚才那个任务完成了吗」还得答得上来。
    ///
    /// `done` 到期是被**整个删掉**（不是转 `stale`），所以灯上只剩「没有智能体
    /// 在上报」。空状态靠 `last_done_ms` 补一句「刚完成 · N 分钟前」—— 它比会话
    /// 活得久，这正是它存在的理由。
    #[test]
    fn the_last_finish_outlives_the_session_that_reported_it() {
        let (mut s, t) = (Store::default(), Instant::now());
        assert_eq!(s.snapshot_at(t).last_done_ms, 0, "没完成过就该是 0");

        // `thinking` / `working` 不算「完成」，不该把这份记忆点亮
        rep(&mut s, t, "a", Signal::Working);
        assert_eq!(s.snapshot_at(t).last_done_ms, 0);

        rep(&mut s, t, "a", Signal::Done);
        let finished = s.snapshot_at(t).last_done_ms;
        assert!(finished > 0, "完成那一刻要记下来");

        // 牌到期 → 会话被删干净
        s.expire(t + Signal::Done.default_ttl() + Duration::from_secs(1));
        assert!(sessions(&s.snapshot_at(t)).is_empty());
        assert_eq!(
            s.snapshot_at(t).last_done_ms,
            finished,
            "会话没了，这份记忆不能跟着没"
        );
    }

    #[test]
    fn repeated_identical_report_is_not_a_change() {
        let (mut s, t) = (Store::default(), Instant::now());
        rep(&mut s, t, "a", Signal::Working);
        assert!(!rep(&mut s, t, "a", Signal::Working));
    }

    #[test]
    fn message_change_is_a_change() {
        let (mut s, t) = (Store::default(), Instant::now());
        let mut first = Report::new(Signal::Working);
        first.session = Some("a".into());
        first.message = Some("npm test".into());
        let ttl = ttl_of(first.state, first.ttl_ms);
        s.apply(t, first, ttl);

        let mut second = Report::new(Signal::Working);
        second.session = Some("a".into());
        second.message = Some("cargo build".into());
        let ttl = ttl_of(second.state, second.ttl_ms);
        assert!(s.apply(t, second, ttl), "tooltip 文本变了，UI 需要更新");
        assert_eq!(s.snapshot().message.as_deref(), Some("cargo build"));
    }

    #[test]
    fn agent_and_cwd_carry_over_but_message_does_not() {
        let (mut s, t) = (Store::default(), Instant::now());
        let mut first = Report::new(Signal::Working);
        first.session = Some("a".into());
        first.agent = Some("claude-code".into());
        first.cwd = Some("/proj".into());
        first.message = Some("npm test".into());
        let ttl = ttl_of(first.state, first.ttl_ms);
        s.apply(t, first, ttl);

        let mut second = Report::new(Signal::Thinking);
        second.session = Some("a".into());
        let ttl = ttl_of(second.state, second.ttl_ms);
        s.apply(t, second, ttl);

        let v = &sessions(&s.snapshot())[0];
        assert_eq!(v.agent.as_deref(), Some("claude-code"));
        assert_eq!(v.cwd.as_deref(), Some("/proj"));
        assert_eq!(v.message, None);
    }

    #[test]
    fn paused_shows_off_but_keeps_sessions() {
        let (mut s, t) = (Store::default(), Instant::now());
        rep(&mut s, t, "a", Signal::Working);

        assert!(s.set_paused(true, t));
        assert_eq!(s.aggregate(), Signal::Off);

        assert!(s.set_paused(false, t));
        assert_eq!(s.aggregate(), Signal::Working, "恢复后应立即回到真实状态");
    }

    /// 上报方显式给的 `ttl_ms` 覆盖该状态的默认值。
    ///
    /// 这条对**自定义上报方**尤其重要：他们的任务可能一跑就是几十分钟，中间的
    /// 进度由自己控制，所以「多久算沉默」也该由他们说了算，而不是被状态名的
    /// 默认值绑死。
    #[test]
    fn an_explicit_ttl_overrides_the_states_default() {
        let (mut s, t) = (Store::default(), Instant::now());
        let mut req = Report::new(Signal::Working);
        req.session = Some("long".into());
        req.ttl_ms = Some(3_600_000); // 一小时
        let ttl = ttl_of(req.state, req.ttl_ms);
        s.apply(t, req, ttl);

        // 半小时后仍然活着 —— 按 `Working` 的默认值（5 分钟）早该转 stale 了
        assert!(!s.expire(t + Duration::from_secs(1800)));
        assert_eq!(s.aggregate(), Signal::Working);
    }

    /// 设置里写的停留时长（`styles.<状态>.ttl_ms`）：压过内置默认，压不过显式。
    ///
    /// 从 JSON 建而不是手搭结构体：这顺带钉住了**配置里的字段名和形状**
    /// （`styles` 是个按状态名索引的对象、缺的字段有 `#[serde(default)]` 兜底）。
    #[test]
    fn a_user_ttl_beats_the_builtin_but_not_an_explicit_one() {
        let settings: Settings =
            serde_json::from_str(r#"{"styles":{"working":{"ttl_ms":60000}}}"#).unwrap();

        assert_eq!(
            state_ttl(Signal::Working, None, &settings),
            Duration::from_secs(60)
        );
        // 显式给的仍然最高：CLI 的 `--ttl`、包装器心跳、测试上报都靠这一条
        assert_eq!(
            state_ttl(Signal::Working, Some(7_000), &settings),
            Duration::from_secs(7)
        );
        // 没被覆盖的状态照旧走内置默认
        assert_eq!(
            state_ttl(Signal::Idle, None, &settings),
            Signal::Idle.default_ttl()
        );
    }

    /// 用户设的停留时长要**真的作用在过期上**，不只是算出来一个数。
    #[test]
    fn a_user_ttl_changes_when_the_session_expires() {
        let settings: Settings =
            serde_json::from_str(r#"{"styles":{"working":{"ttl_ms":20000}}}"#).unwrap();
        let (mut s, t) = (Store::default(), Instant::now());
        let mut req = Report::new(Signal::Working);
        req.session = Some("a".into());
        s.apply(t, req, state_ttl(Signal::Working, None, &settings));

        // 20 秒这一档比默认的 5 分钟短得多 —— 过期时刻要跟着它走
        assert!(!s.expire(t + Duration::from_secs(19)));
        assert!(s.expire(t + Duration::from_secs(20)));
    }

    /// idle 会话静默过久也会转 stale。早先它没有 TTL（半小时才回收），
    /// 于是一个忘关的会话能一直显示「空闲」—— 这正是「智能体走了灯还亮着」
    /// 的成因之一。
    #[test]
    fn a_silent_idle_session_eventually_goes_stale() {
        let (mut s, t) = (Store::default(), Instant::now());
        rep(&mut s, t, "a", Signal::Idle);
        assert_eq!(s.aggregate(), Signal::Idle);

        let idle_ttl = Signal::Idle.default_ttl();
        assert!(!s.expire(t + idle_ttl - Duration::from_secs(1)));
        assert_eq!(s.aggregate(), Signal::Idle, "还没到时间，不该变");

        assert!(s.expire(t + idle_ttl));
        assert_eq!(s.aggregate(), Signal::Stale);
        assert_eq!(sessions(&s.snapshot()).len(), 1, "stale 会话要保留，不是删掉");
    }

    /// 带进程号的上报。**探活只在 Unix 上生效**，所以这些用例也只在 Unix 上跑。
    #[cfg(unix)]
    fn rep_pid(s: &mut Store, t: Instant, session: &str, state: Signal, pid: u32) -> bool {
        let mut req = Report::new(state);
        req.session = Some(session.to_string());
        req.pid = Some(pid);
        let ttl = ttl_of(req.state, req.ttl_ms);
        s.apply(t, req, ttl)
    }

    /// 带进程号 + 显式 TTL 的上报。**长任务帧用它**（`PreToolUse` 一帧自带
    /// 30 分钟，见 `hookmap::in_tool_ttl_ms`）。
    ///
    /// `ttl_ms` 也要一起写上：`renew` 只认**显式**声明，光把算好的 TTL 传进来
    /// 不够 —— 那和「用户在设置里调大了静默容忍」长得一模一样。
    #[cfg(unix)]
    fn rep_pid_ttl(
        s: &mut Store,
        t: Instant,
        session: &str,
        state: Signal,
        pid: u32,
        ttl: Duration,
    ) -> bool {
        let mut req = Report::new(state);
        req.session = Some(session.to_string());
        req.pid = Some(pid);
        req.ttl_ms = Some(ttl.as_millis() as u64);
        s.apply(t, req, ttl)
    }

    /// 0 不是进程号（`kill(0, …)` 指的是当前进程组），入库时就该丢掉 ——
    /// 否则下一拍探活会把它当成「进程没了」，会话凭空消失。
    #[test]
    #[cfg(unix)]
    fn pid_zero_is_treated_as_no_pid() {
        assert_eq!(effective_pid(Some(0)), None);
        assert_eq!(effective_pid(Some(4242)), Some(4242));

        let (mut s, t) = (Store::default(), Instant::now());
        rep_pid(&mut s, t, "a", Signal::Working, 0);
        assert!(s.sessions.values().all(|session| session.pid.is_none()));
    }

    /// **长任务帧**（工具正在跑，自带 30 分钟 TTL）可以由探活续期：
    /// 一次 20 分钟的构建期间一个事件都没有，灯不该自己暗下去。
    #[test]
    #[cfg(unix)]
    fn a_long_task_frame_is_kept_alive_by_the_process() {
        let (mut s, t) = (Store::default(), Instant::now());
        let long = crate::hookmap::IN_TOOL_TTL_MS;
        rep_pid_ttl(
            &mut s,
            t,
            "a",
            Signal::Working,
            42,
            Duration::from_millis(long),
        );
        assert!(
            s.sessions.values().all(|session| session.renew),
            "30 分钟的 TTL 该被认成长任务"
        );

        let expired = t + Duration::from_millis(long);
        // 状态没变 → 不该白白推一帧
        assert!(!s.refresh_liveness(expired, &|pid| pid == 42));

        let view = &sessions(&s.snapshot())[0];
        assert_eq!(view.state, Signal::Working, "长任务不能被降成沉默");
        assert_eq!(s.aggregate(), Signal::Working);
        assert!(!s.expire(expired), "刚续过期，expire 不该再动它");

        // 再过一分钟还是活着、还是没有事件 → 继续续期，仍然 working
        let later = expired + Duration::from_secs(61);
        assert!(!s.refresh_liveness(later, &|pid| pid == 42));
        assert_eq!(s.aggregate(), Signal::Working);

        // 任务结束（进程退出 / 没发结束事件）→ 探活立刻收掉，不留假灯
        assert!(s.refresh_liveness(later, &|_| false));
        assert_eq!(s.aggregate(), Signal::Offline);
    }

    /// 长任务也不是无限续期：僵死的进程（窗口还在、事件循环挂住）最多多撑一个
    /// `RENEW_GRACE`，之后照样转沉默 —— 否则「长任务」会把老问题原样带回来。
    #[test]
    #[cfg(unix)]
    fn a_long_task_stops_renewing_after_the_grace() {
        let (mut s, t) = (Store::default(), Instant::now());
        let long = Duration::from_millis(crate::hookmap::IN_TOOL_TTL_MS);
        rep_pid_ttl(&mut s, t, "a", Signal::Working, 42, long);

        // 正常续期一次
        assert!(!s.refresh_liveness(t + long, &|_| true));

        // 超过 renew_until（自带 TTL + RENEW_GRACE）之后不再续
        let beyond = t + long + RENEW_GRACE + Duration::from_secs(1);
        assert!(!s.refresh_liveness(beyond, &|_| true));
        assert!(s.expire(beyond));
        assert_eq!(s.aggregate(), Signal::Stale, "僵死的长任务也要说出真相");
    }

    /// **普通工作态不再被「进程还活着」无限续命。**
    ///
    /// 这是这次修正的核心：API 超时 / 卡在重试里的会话，进程确实还在，但它已经
    /// 不再发事件了 —— 灯必须到点说「它没动静了」，而不是永远显示「执行中」。
    /// 牌不删（还有宽限期给人看见），只是不再是绿的。
    #[test]
    #[cfg(unix)]
    fn a_quiet_working_session_goes_stale_even_when_the_process_lives() {
        let (mut s, t) = (Store::default(), Instant::now());
        rep_pid(&mut s, t, "a", Signal::Working, 42);
        assert!(
            s.sessions.values().all(|session| !session.renew),
            "普通 working 帧不该带续期权"
        );

        let expired = t + Signal::Working.default_ttl();
        assert!(!s.refresh_liveness(expired, &|_| true), "它没续期，也就没有变化");
        assert!(s.expire(expired), "到期该转成沉默");
        assert_eq!(s.aggregate(), Signal::Stale, "进程活着也要诚实地说它没动静了");

        let views = sessions(&s.snapshot());
        assert_eq!(views.len(), 1, "沉默的牌要留着，不是凭空消失");
        assert_eq!(views[0].state, Signal::Stale);

        // 沉默之后又来事件 → 立刻回到真实状态
        rep_pid(&mut s, expired + Duration::from_secs(1), "a", Signal::Working, 42);
        assert_eq!(s.aggregate(), Signal::Working);
    }

    /// 用户把「干活时的静默容忍」调到 20 分钟，只是把**沉默**推迟，不该顺手打开
    /// 探活续期 —— 否则设置越长，灯越可能在卡住时永远亮着。
    #[test]
    #[cfg(unix)]
    fn a_generous_user_ttl_does_not_turn_on_renewal() {
        let (mut s, t) = (Store::default(), Instant::now());
        let mut req = Report::new(Signal::Working);
        req.session = Some("a".into());
        req.pid = Some(42);
        let ttl = Duration::from_secs(20 * 60);
        // 只有算好的 ttl，没有显式 `ttl_ms` —— 这就是「设置里调大了」的形状。
        s.apply(t, req, ttl);
        assert!(s.sessions.values().all(|session| !session.renew));

        let expired = t + ttl;
        assert!(!s.refresh_liveness(expired, &|_| true));
        assert!(s.expire(expired));
        assert_eq!(s.aggregate(), Signal::Stale);
    }

    /// 思考同理：长推理帧可以续期，普通 `thinking` 到期就是沉默。
    #[test]
    #[cfg(unix)]
    fn a_long_reasoning_frame_is_extended_but_a_quiet_one_is_not() {
        let (mut s, t) = (Store::default(), Instant::now());
        let long = Duration::from_millis(crate::hookmap::IN_TOOL_TTL_MS);
        rep_pid_ttl(&mut s, t, "a", Signal::Thinking, 42, long);

        let expired = t + long;
        assert!(!s.refresh_liveness(expired, &|pid| pid == 42));
        assert!(!s.expire(expired));
        assert_eq!(s.aggregate(), Signal::Thinking);

        // 同一会话的下一帧回到普通 TTL（工具结束 / 回答开始）→ 续期权收回
        let later = expired + Duration::from_secs(1);
        rep_pid(&mut s, later, "a", Signal::Thinking, 42);
        let gone = later + Signal::Thinking.default_ttl();
        assert!(!s.refresh_liveness(gone, &|_| true));
        assert!(s.expire(gone));
        assert_eq!(s.aggregate(), Signal::Stale);
    }

    /// 进程没了就立刻收掉，不用等 TTL —— 被 `kill -9` 的智能体不会再发
    /// `SessionEnd`，等下去只会让灯多错 5–10 分钟（再沉默半小时）。
    #[test]
    #[cfg(unix)]
    fn a_dead_process_is_dropped_before_its_ttl() {
        let (mut s, t) = (Store::default(), Instant::now());
        rep_pid(&mut s, t, "a", Signal::Working, 42);

        assert!(s.refresh_liveness(t + Duration::from_secs(1), &|_| false));
        assert_eq!(s.aggregate(), Signal::Offline);
    }

    /// 「有人在等」的三档不靠探活改判：进程活着**不能**说明授权已经批了。
    /// 它们照旧走 TTL → stale → 宽限期那条路。
    #[test]
    #[cfg(unix)]
    fn permission_keeps_the_silence_path_even_when_the_process_lives() {
        let (mut s, t) = (Store::default(), Instant::now());
        rep_pid(&mut s, t, "a", Signal::Permission, 42);

        let expired = t + Signal::Permission.default_ttl();
        assert!(!s.refresh_liveness(expired, &|_| true), "探活不该改它");
        assert!(s.expire(expired));
        assert_eq!(s.aggregate(), Signal::Stale);
    }

    /// done 的语义是「这一轮干完了」，和进程在不在无关：照旧按时消失。
    #[test]
    #[cfg(unix)]
    fn done_still_disappears_on_schedule_with_a_live_process() {
        let (mut s, t) = (Store::default(), Instant::now());
        rep_pid(&mut s, t, "a", Signal::Done, 42);

        let expired = t + Signal::Done.default_ttl();
        assert!(!s.refresh_liveness(expired, &|_| true));
        assert!(s.expire(expired));
        assert_eq!(s.aggregate(), Signal::Offline);
    }

    /// 活着但没上报的 idle 会话不会过期 —— 它就是「空闲」，一直空闲也还是空闲。
    #[test]
    #[cfg(unix)]
    fn an_idle_session_with_a_live_process_never_goes_stale() {
        let (mut s, t) = (Store::default(), Instant::now());
        rep_pid(&mut s, t, "a", Signal::Idle, 42);

        let expired = t + Signal::Idle.default_ttl();
        assert!(!s.refresh_liveness(expired, &|_| true), "状态没变，不推帧");
        assert!(!s.expire(expired), "已经续过期了");
        assert_eq!(s.aggregate(), Signal::Idle);
    }

    /// 不带 pid 的上报（HTTP 审批钩子、手写 curl）不能把已经记住的进程号抹掉。
    #[test]
    #[cfg(unix)]
    fn a_report_without_a_pid_keeps_the_one_we_already_know() {
        let (mut s, t) = (Store::default(), Instant::now());
        rep_pid(&mut s, t, "a", Signal::Working, 42);

        rep(&mut s, t, "a", Signal::Working);
        assert!(s.refresh_liveness(t + Duration::from_secs(1), &|_| false));
        assert_eq!(s.aggregate(), Signal::Offline, "旧的 pid 仍然管用");
    }

    /// `pid` 是可选字段：老客户端不带它必须照常解析。
    #[test]
    fn the_pid_field_is_optional_in_the_wire_format() {
        let with_pid: Report =
            serde_json::from_str(r#"{"state":"working","pid":123}"#).unwrap();
        assert_eq!(with_pid.pid, Some(123));

        let without: Report = serde_json::from_str(r#"{"state":"working"}"#).unwrap();
        assert_eq!(without.pid, None);
    }

    /// 会话静默超时后转 stale，而不是消失 —— 这是「智能体不说话了」和
    /// 「智能体空闲待命」能分开显示的关键
    #[test]
    fn a_silent_working_session_becomes_stale_not_gone() {
        let (mut s, t) = (Store::default(), Instant::now());
        rep(&mut s, t, "a", Signal::Working);

        assert!(s.expire(t + Signal::Working.default_ttl()));

        let view = &sessions(&s.snapshot())[0];
        assert_eq!(view.state, Signal::Stale);
        assert_eq!(view.id, "a", "会话还在，只是标记为沉默");
        assert_eq!(s.aggregate(), Signal::Stale);
    }

    #[test]
    fn a_stale_session_is_dropped_after_its_grace_period() {
        let (mut s, t) = (Store::default(), Instant::now());
        rep(&mut s, t, "a", Signal::Working);
        // 用 `STALE_GRACE` 相对算而不是写死秒数：写死的话，改宽限期就得回来改测试，
        // 而「改了宽限期却忘了改测试」正是这类常量最容易出的事
        let ttl = Signal::Working.default_ttl();

        assert!(s.expire(t + ttl));
        assert_eq!(s.aggregate(), Signal::Stale);

        // 宽限期里推一帧仍然是 `stale`：会话本身没动，变的只是细环的进度档位
        s.expire(t + ttl + Duration::from_secs(STALE_GRACE.as_secs() - 1));
        assert_eq!(s.aggregate(), Signal::Stale, "宽限期内仍应保留");

        assert!(s.expire(t + ttl + Duration::from_secs(STALE_GRACE.as_secs() + 1)));
        assert!(sessions(&s.snapshot()).is_empty());
        assert_eq!(s.aggregate(), Signal::Offline);
    }

    /// 细环进度**跨档**要算一次变化。没有这条，环会停在刚转 `stale` 那一刻画好的
    /// 长度上，直到会话被删掉 —— 那比不画更误导。
    ///
    /// 断言的是**档与档之间**那只推一次，而不是每 tick 都推：连续值直接进前后
    /// 比对的话，`sweep` 每 250ms 都会比出「有变化」，一个常驻窗口会一直重排。
    #[test]
    fn a_progress_step_counts_as_a_change() {
        let (mut s, t) = (Store::default(), Instant::now());
        rep(&mut s, t, "a", Signal::Working);
        let ttl = Signal::Working.default_ttl();

        assert!(s.expire(t + ttl), "转 stale 本身当然是一次变化");

        // 5 分钟宽限期分 16 档，每档约 18.75 秒。第一次 expire 已经把进度记在第 16
        // 档（当时还剩满额），所以走到「正好同一档」的时间点就该再推一次。
        let one_step = Duration::from_secs_f32(STALE_GRACE.as_secs_f32() / 16.0);
        assert!(
            s.expire(t + ttl + one_step),
            "进度跨了一档，前端要重画那条环"
        );

        // 同一档内重复调用不该再推 —— 这一条才是分档的意义所在
        assert!(
            !s.expire(t + ttl + one_step + Duration::from_millis(1)),
            "同一档里不该反复推"
        );
    }

    /// 组上的细环取的是**决定聚合那个会话**的进度。
    ///
    /// 组内两路都沉默时，圆点是因为聚合值更高的那一路才变灰的，环要缩短的
    /// 自然也是它 —— 取组内第一个的话，画出来的是另一路的进度。
    /// 组上的细环取的是**决定聚合那个会话**的进度。
    ///
    /// 组内两路都沉默时，圆点是因为聚合值更高的那一路才变 `stale` 的，环要缩短的
    /// 自然也是它 —— 取组内第一个的话，画出来的是另一路的进度。
    #[test]
    fn group_progress_follows_the_winning_session() {
        let (mut s, t) = (Store::default(), Instant::now());
        // `working` 比 `done` 优先；沉默后 `working` 那一路就是组内的胜者
        rep_in(&mut s, t, "slacker", "g", Signal::Done);
        rep_in(&mut s, t, "busy", "g", Signal::Working);
        let ttl = Signal::Working.default_ttl();

        // 同一时刻过期，所以宽限期同时开始
        s.expire(t + ttl);

        let snapshot = s.snapshot();
        let group = snapshot
            .groups
            .iter()
            .find(|g| g.name == "g")
            .expect("组 g 在");
        assert_eq!(group.aggregate, Signal::Stale);
        assert!(group.stale_progress.is_some(), "该组的圆点要画环");

        // 胜者必须是 `busy`（priority 更高），环也就必须取它的 —— 用「精确等于那个
        // 会话的值」来锁，而不是只断言个 None / Some
        let winner = group
            .sessions
            .iter()
            .find(|v| v.id == "busy")
            .expect("busy 在组里");
        assert_eq!(
            group.stale_progress, winner.stale_progress,
            "组的环要跟着决定聚合的那个会话"
        );

        // 反面：`done` 那一路沉默后会**直接消失**（done 的语义是「完成，回到常态」），
        // 所以活着的只有 busy，这一条同时也是「组里只剩胜者」的旁证
        assert!(group.sessions.iter().all(|v| v.id == "busy"), "{:?}", group.sessions);
    }

    /// 「打开项目目录」取的是**决定聚合那个会话**的 cwd —— 牌上那块颜色是谁的，
    /// 打开的目录就该是谁的（见 `winner_cwd_in`）。
    #[test]
    fn the_project_dir_comes_from_the_winning_session() {
        let (mut s, t) = (Store::default(), Instant::now());
        let mut slow = Report::new(Signal::Done);
        slow.session = Some("slow".into());
        slow.group = Some("g".into());
        slow.cwd = Some("/tmp/slow".into());
        let ttl = ttl_of(slow.state, slow.ttl_ms);
        s.apply(t, slow, ttl);
        // `working` 比 `done` 优先，所以 winner 是 busy
        let mut busy = Report::new(Signal::Working);
        busy.session = Some("busy".into());
        busy.group = Some("g".into());
        busy.cwd = Some("/tmp/busy".into());
        let ttl = ttl_of(busy.state, busy.ttl_ms);
        s.apply(t, busy, ttl);

        assert_eq!(s.winner_cwd_in("g").as_deref(), Some("/tmp/busy"), "取 winner 的目录");
        assert_eq!(s.winner_cwd_in("nope"), None, "没有这一组就没有目录");

        // 一组里只有没报 cwd 的会话时，也不能凭空编一个出来
        let mut bare = Report::new(Signal::Working);
        bare.session = Some("bare".into());
        bare.group = Some("empty".into());
        let ttl = ttl_of(bare.state, bare.ttl_ms);
        s.apply(t, bare, ttl);
        assert_eq!(s.winner_cwd_in("empty"), None);
    }

    /// 一路会话还活着（idle）时，不该被另一路已经沉默的会话盖成灰的
    #[test]
    fn a_live_idle_session_outranks_a_stale_one() {
        let (mut s, t) = (Store::default(), Instant::now());
        rep(&mut s, t, "silent", Signal::Working);
        // idle 晚 10 秒才开始：`idle` 的 TTL 是 600 秒、`working` 是 180 秒，
        // 同时开始的话会在同一刻一起过期，测不出「活着的那一路优先」。
        rep(&mut s, t + Duration::from_secs(10), "alive", Signal::Idle);

        s.expire(t + Signal::Working.default_ttl());

        let states: Vec<Signal> = sessions(&s.snapshot()).iter().map(|v| v.state).collect();
        assert!(states.contains(&Signal::Stale), "{states:?}");
        assert!(states.contains(&Signal::Idle), "{states:?}");
        assert_eq!(s.aggregate(), Signal::Idle, "活着的那一路优先");
    }

    #[test]
    fn stale_progress_counts_down_from_one_to_zero() {
        let (mut s, t) = (Store::default(), Instant::now());
        rep(&mut s, t, "a", Signal::Working);
        let ttl = Signal::Working.default_ttl();

        // 非 stale 会话没有这个值
        assert_eq!(sessions(&s.snapshot_at(t))[0].stale_progress, None);

        // 刚转 stale：还剩满额宽限
        s.expire(t + ttl);
        let fresh = sessions(&s.snapshot_at(t + ttl))[0].stale_progress.unwrap();
        assert!(fresh > 0.98, "刚转 stale 应接近 1.0，实际 {fresh}");

        // 宽限期过半（相对 `STALE_GRACE` 算，改宽限期不用回来改这里）
        let half_at = STALE_GRACE.as_secs() / 2;
        let half = sessions(&s.snapshot_at(t + ttl + Duration::from_secs(half_at)))[0]
            .stale_progress
            .unwrap();
        assert!((0.4..0.6).contains(&half), "过半时应接近 0.5，实际 {half}");

        // 到点：归零
        let gone = sessions(&s.snapshot_at(t + ttl + STALE_GRACE))[0]
            .stale_progress
            .unwrap();
        assert!(gone < 0.02, "宽限用尽应接近 0.0，实际 {gone}");
    }

    #[test]
    fn reporting_again_clears_stale() {
        let (mut s, t) = (Store::default(), Instant::now());
        rep(&mut s, t, "a", Signal::Working);
        s.expire(t + Signal::Working.default_ttl());
        assert_eq!(s.aggregate(), Signal::Stale);

        rep(&mut s, t, "a", Signal::Working);
        assert_eq!(s.aggregate(), Signal::Working, "恢复上报就该离开 stale");
    }

    /// stale / offline 是聚合派生出来的，外部程序不该声称自己处于其中
    #[test]
    fn derived_states_cannot_be_reported() {
        for raw in ["stale", "offline"] {
            let err = raw.parse::<Signal>().unwrap_err();
            assert!(err.contains("不能上报"), "{raw}: {err}");
        }
        assert!(serde_json::from_str::<Report>(r#"{"state":"stale"}"#).is_err());
        assert!(serde_json::from_str::<Report>(r#"{"state":"offline"}"#).is_err());
    }

    /// 每个状态都要有 TTL；「忙碌」那两个要**够长，但不能替不说话的会话编故事**。
    ///
    /// 这条测试被改过两次，两次都是因为灯在说谎：
    /// - 最早 busy 是 60s / 90s，一次稍长的思考就转沉默，用户以为智能体没了；
    /// - 后来一口气放宽到 600s，并让探活「活着就续期」，反方向坏了：API 超时 /
    ///   卡在重试里的会话进程确实活着，灯于是永远显示「执行中」。
    ///
    /// 现在钉的是**两端**：不短于 2 分钟（一轮工具之后的思考与回答至少这么长），
    /// 不长于 5 分钟（再长就是在假装它还醒着）。长工具不靠调大这个值 —— 它由
    /// `PreToolUse` 自带的 30 分钟帧（`hookmap::IN_TOOL_TTL_MS`）单独兜。
    #[test]
    fn every_state_has_a_ttl_and_the_busy_ones_are_honest() {
        for state in [
            Signal::Offline,
            Signal::Off,
            Signal::Stale,
            Signal::Idle,
            Signal::Done,
            Signal::Thinking,
            Signal::Working,
            Signal::Attention,
            Signal::Permission,
            Signal::Error,
        ] {
            assert!(state.default_ttl() > Duration::ZERO, "{state:?} 缺少 TTL");
        }
        for busy in [Signal::Thinking, Signal::Working] {
            assert!(
                busy.default_ttl() >= Duration::from_secs(2 * 60),
                "{busy:?} 的静默期太短：钩子是按事件触发的，一轮回答至少这么长"
            );
            assert!(
                busy.default_ttl() <= Duration::from_secs(5 * 60),
                "{busy:?} 的静默期太长：卡住的会话会长时间装成在干活"
            );
        }
        // 长任务帧必须明显长于默认值，否则「工具在跑」那条规则等于不存在。
        assert!(
            Duration::from_millis(crate::hookmap::IN_TOOL_TTL_MS) > Signal::Working.default_ttl(),
            "长任务帧的 TTL 必须盖过默认值"
        );
        assert!(
            LONG_TASK_TTL < Duration::from_millis(crate::hookmap::IN_TOOL_TTL_MS),
            "门槛要低于真正的长任务 TTL，否则它认不出来"
        );
    }

    /// 沉默之后**要留得住**：`stale` 是「它不说话了」，不该那么快升级成「它不存在」。
    #[test]
    fn a_quiet_session_stays_visible_for_a_long_while() {
        assert!(
            STALE_GRACE >= Duration::from_secs(30 * 60),
            "沉默后保留 {STALE_GRACE:?} 太短 —— 用户切回来时灯上已经空了"
        );
    }

    #[test]
    fn off_state_clears_the_session() {
        let (mut s, t) = (Store::default(), Instant::now());
        rep(&mut s, t, "a", Signal::Error);
        assert!(rep(&mut s, t, "a", Signal::Off), "清除应报告变化");
        assert!(sessions(&s.snapshot()).is_empty());
        assert_eq!(s.aggregate(), Signal::Offline);
    }

    #[test]
    fn clear_is_idempotent() {
        let (mut s, t) = (Store::default(), Instant::now());
        rep(&mut s, t, "a", Signal::Error);
        assert!(s.clear("a", t));
        assert!(!s.clear("a", t));
    }

    #[test]
    fn remove_session_reports_removed_and_visible_change_separately() {
        let (mut s, t) = (Store::default(), Instant::now());
        rep(&mut s, t, "a", Signal::Error);
        rep(&mut s, t, "b", Signal::Idle);

        // 移除的是没在决定聚合的那一路：聚合不变，但会话列表变了
        let (removed, changed) = s.remove_session("b", t);
        assert!(removed);
        assert!(changed, "会话表变了，前端需要更新");
        assert_eq!(s.aggregate(), Signal::Error, "聚合不该被影响");

        // 再删一次：既没移除，也没有任何可见变化
        assert_eq!(s.remove_session("b", t), (false, false));

        // 删掉最后一个会话，就没有任何会话在报了
        assert_eq!(s.remove_session("a", t), (true, true));
        assert_eq!(s.aggregate(), Signal::Offline);
    }

    /// 临时移除 = 从内存表删掉；同 id 下次上报必须原样回来（issue #27）。
    /// 这是「移除此会话」菜单项的语义：拿掉不等于永久忽略。
    #[test]
    fn a_removed_session_comes_back_on_the_next_report() {
        let (mut s, t) = (Store::default(), Instant::now());
        rep(&mut s, t, "hook-1", Signal::Working);
        assert_eq!(s.aggregate(), Signal::Working);

        // 移除后灯灭
        assert_eq!(s.remove_session("hook-1", t), (true, true));
        assert!(sessions(&s.snapshot()).is_empty());
        assert_eq!(s.aggregate(), Signal::Offline);

        // 任意状态的上报都让它回来，状态用新上报的（不是记着旧的）
        rep(&mut s, t, "hook-1", Signal::Done);
        let view = sessions(&s.snapshot());
        assert_eq!(view.len(), 1);
        assert_eq!(view[0].id, "hook-1");
        assert_eq!(view[0].state, Signal::Done);
    }

    /// 菜单用的组会话列表：带上人读标签，且按优先级排序（和灯上一致）。
    #[test]
    fn session_labels_in_group_are_sorted_and_labelled() {
        let (mut s, t) = (Store::default(), Instant::now());
        let labelled = |state: Signal, session: &str, agent: &str, cwd: &str| {
            let mut req = Report::new(state);
            req.session = Some(session.to_string());
            req.group = Some("g".to_string());
            req.agent = Some(agent.to_string());
            req.cwd = Some(cwd.to_string());
            req
        };
        for req in [
            labelled(Signal::Working, "s1", "claude", "/proj/alpha"),
            labelled(Signal::Idle, "s2", "codex", "/proj/beta"),
        ] {
            let ttl = ttl_of(req.state, req.ttl_ms);
            s.apply(t, req, ttl);
        }
        let labels = s.session_labels_in("g");
        assert_eq!(labels.len(), 2);
        assert_eq!(labels[0].0, "s1", "working 排在 idle 前");
        assert_eq!(labels[0].1, "alpha · claude");
        assert_eq!(labels[1].1, "beta · codex");
        assert!(s.session_labels_in("other").is_empty());
    }

    /// 清组只动那一个组：别的组的会话必须原样留着
    #[test]
    fn clear_group_removes_only_that_group() {
        let (mut s, t) = (Store::default(), Instant::now());
        rep_in(&mut s, t, "a1", "alpha", Signal::Working);
        rep_in(&mut s, t, "a2", "alpha", Signal::Idle);
        rep_in(&mut s, t, "b1", "beta", Signal::Error);

        let (removed, changed) = s.clear_group("alpha", t);
        assert_eq!(removed, 2);
        assert!(changed, "会话表变了，前端需要更新");

        let ids: Vec<String> = sessions(&s.snapshot()).iter().map(|v| v.id.clone()).collect();
        assert_eq!(ids, vec!["b1".to_string()], "只该留下 beta 组的会话");
    }

    /// 清一个空组/不存在的组既没移除任何会话，也没有任何可见变化 ——
    /// 前端不该为它收到一次推送
    #[test]
    fn clearing_an_empty_group_is_a_no_op() {
        let (mut s, t) = (Store::default(), Instant::now());
        rep_in(&mut s, t, "a", "alpha", Signal::Working);

        assert_eq!(s.clear_group("nope", t), (0, false));
        assert_eq!(s.clear_group("alpha", t), (1, true), "有会话的组要报移除了 1 个");
    }

    /// 决定聚合的那一组被清掉时聚合会变；不动聚合的那一组也会报变化
    /// （会话表变了），但聚合保持不动
    #[test]
    fn clearing_a_group_reports_change_even_when_aggregate_is_untouched() {
        let (mut s, t) = (Store::default(), Instant::now());
        rep_in(&mut s, t, "a", "alpha", Signal::Idle);
        rep_in(&mut s, t, "b", "beta", Signal::Error);

        // beta 的 Error 优先级最高、在决定聚合，清掉 alpha 不影响聚合
        let (removed, changed) = s.clear_group("alpha", t);
        assert_eq!(removed, 1);
        assert!(changed, "会话表变了，前端需要更新");
        assert_eq!(s.aggregate(), Signal::Error, "聚合不该被影响");

        // 再清掉决定聚合的 beta，聚合随之落下
        let (removed, changed) = s.clear_group("beta", t);
        assert_eq!(removed, 1);
        assert!(changed);
        assert_eq!(s.aggregate(), Signal::Offline, "一个会话都不剩了");
    }

    /// 把所有组都清空后回到 Offline —— 没有会话在报了，而不是 Idle
    #[test]
    fn clearing_every_group_returns_to_offline() {
        let (mut s, t) = (Store::default(), Instant::now());
        rep_in(&mut s, t, "a", "alpha", Signal::Working);
        rep_in(&mut s, t, "b", "beta", Signal::Permission);

        s.clear_group("alpha", t);
        s.clear_group("beta", t);

        assert!(sessions(&s.snapshot()).is_empty());
        assert_eq!(s.aggregate(), Signal::Offline);
    }

    // ---- 推迟（snooze）--------------------------------------------------------

    /// 推迟**只**写出一个截止时刻，聚合、牌面状态、消息一个字都不动。
    ///
    /// 这条钉的是整个功能的那条边界（见 `Store::snooze` 的注释）：如果哪天有人
    /// 为了「推迟时别再发通知」把它塞进聚合，这块牌就会变成一个假状态 ——
    /// 而红灯不再等于「真的在等你」之后，这盏灯就什么都不值了。
    #[test]
    fn snoozing_changes_the_deadline_and_nothing_else() {
        let (mut s, t) = (Store::default(), Instant::now());
        rep_in(&mut s, t, "a", "alpha", Signal::Permission);
        let before = s.snapshot_at(t);
        let until = SystemTime::now() + Duration::from_secs(15 * 60);

        s.snooze("alpha", Signal::Permission, until);
        let after = s.snapshot_at(t);

        assert_eq!(after.groups[0].snooze_until_ms, epoch_ms(until));
        // 牌上其余每一个字段都必须逐字相同
        assert_eq!(after.groups[0].aggregate, Signal::Permission);
        assert_eq!(after.groups[0].aggregate, before.groups[0].aggregate);
        assert_eq!(after.groups[0].message, before.groups[0].message);
        assert_eq!(after.groups[0].since_ms, before.groups[0].since_ms);
        assert_eq!(after.aggregate, Signal::Permission, "全局聚合也不动");
    }

    /// 只有被推迟的那一组带上截止时刻，别的组是 0 —— 挨着的牌不能一起变淡。
    #[test]
    fn only_the_snoozed_group_gets_a_deadline() {
        let (mut s, t) = (Store::default(), Instant::now());
        rep_in(&mut s, t, "a", "alpha", Signal::Working);
        rep_in(&mut s, t, "b", "beta", Signal::Working);

        s.snooze("alpha", Signal::Working, SystemTime::now() + Duration::from_secs(60));
        let snapshot = s.snapshot_at(t);
        let alpha = snapshot.groups.iter().find(|g| g.name == "alpha").unwrap();
        let beta = snapshot.groups.iter().find(|g| g.name == "beta").unwrap();

        assert!(alpha.snooze_until_ms > 0);
        assert_eq!(beta.snooze_until_ms, 0);
    }

    /// 取消推迟就是把这个组从表里拿掉（前端据此立刻变回满强度）。
    #[test]
    fn cancelling_a_snooze_clears_the_deadline() {
        let (mut s, t) = (Store::default(), Instant::now());
        rep_in(&mut s, t, "a", "alpha", Signal::Permission);
        s.snooze("alpha", Signal::Permission, SystemTime::now() + Duration::from_secs(60));
        assert!(s.snooze_until("alpha").is_some());

        s.clear_snooze("alpha");
        assert!(s.snooze_until("alpha").is_none());
        assert_eq!(s.snapshot_at(t).groups[0].snooze_until_ms, 0);
    }

    /// 到点的推迟项要回收，**且回收本身不算「可见变化」**。
    ///
    /// 第二半句是重点：牌重新变亮是前端按自己的钟算的（`snooze_until_ms` 是绝对
    /// 时刻），后端把「到点了」当成一次变化去推帧，推出去的是一份前端已经画完的
    /// 东西 —— 而每个到点的组各推一次，就成了一排无意义的唤醒。
    #[test]
    fn an_expired_snooze_is_pruned_without_reporting_a_change() {
        let (mut s, t) = (Store::default(), Instant::now());
        rep_in(&mut s, t, "a", "alpha", Signal::Permission);
        let ago = SystemTime::now() - Duration::from_secs(1);
        s.snooze("alpha", Signal::Permission, ago);

        s.prune_snooze(SystemTime::now());
        assert!(s.snooze_until("alpha").is_none(), "过期的要回收");

        // 还在未来的一律留着
        let alive = SystemTime::now() + Duration::from_secs(60);
        s.snooze("alpha", Signal::Permission, alive);
        s.prune_snooze(SystemTime::now());
        assert_eq!(s.snooze_until("alpha"), Some(alive));
    }

    /// **状态一变，推迟立刻作废。**
    ///
    /// 这条是「灯不撒谎」的底线：用户按下「推迟」时那一组在等批准，十五分钟里
    /// 它变成了「出错」—— 那是**另一件事**，必须立刻重新催。只按组名记住截止
    /// 时刻的话，新事实会被一个旧动作压着不闪，而那正是这盏灯最不该做的事。
    ///
    /// 两种失效都要清干净：读（`snooze_until`）不能返回旧时刻，`prune` 之后
    /// 连底表都不该留着这条记录。
    #[test]
    fn a_state_change_cancels_the_snooze() {
        let (mut s, t) = (Store::default(), Instant::now());
        rep_in(&mut s, t, "a", "alpha", Signal::Permission);
        s.snooze("alpha", Signal::Permission, SystemTime::now() + Duration::from_secs(60));
        assert!(s.snooze_until("alpha").is_some());

        // 同一组换了状态（还是同一个会话、同一个组名）
        rep_in(&mut s, t, "a", "alpha", Signal::Error);

        assert!(
            s.snooze_until("alpha").is_none(),
            "状态变了就当没推迟过 —— 否则「出错了」会被压着不闪"
        );
        assert_eq!(s.snapshot_at(t).groups[0].snooze_until_ms, 0);

        s.prune_snooze(SystemTime::now());
        assert!(s.snooze.is_empty(), "回收之后底表里也不该留着这条");
    }

    /// 菜单那一项要靠 `group_state` 判断该不该可点：没有会话的组是 `Offline`，
    /// 而不是 `Idle`（后者会被读成「智能体在待命，只是没动静」）。
    #[test]
    fn group_state_reports_offline_for_groups_that_do_not_exist() {
        let (mut s, t) = (Store::default(), Instant::now());
        rep_in(&mut s, t, "a", "alpha", Signal::Thinking);
        assert_eq!(s.group_state("alpha"), Signal::Thinking);
        assert_eq!(s.group_state("nope"), Signal::Offline);
    }

    // ---- 消息流 ---------------------------------------------------------------

    fn rep_with_message(
        s: &mut Store,
        t: Instant,
        session: &str,
        state: Signal,
        message: &str,
    ) -> bool {
        let mut req = Report::new(state);
        req.session = Some(session.to_string());
        req.message = Some(message.to_string());
        let ttl = ttl_of(req.state, req.ttl_ms);
        s.apply(t, req, ttl)
    }

    #[test]
    fn a_message_is_recorded_in_the_feed() {
        let (mut s, t) = (Store::default(), Instant::now());
        rep_with_message(&mut s, t, "a", Signal::Working, "npm test");

        let feed = s.messages();
        assert_eq!(feed.len(), 1);
        assert_eq!(feed[0].message, "npm test");
        assert_eq!(feed[0].session, "a");
        assert_eq!(feed[0].group, DEFAULT_GROUP);
        assert_eq!(feed[0].state, Signal::Working);
    }

    /// 一轮工具调用里同一条说明会被反复上报（每次 PreToolUse 都带同一个
    /// message），每次都记就成了噪音
    #[test]
    fn repeating_the_same_message_records_it_once() {
        let (mut s, t) = (Store::default(), Instant::now());
        for _ in 0..10 {
            rep_with_message(&mut s, t, "a", Signal::Working, "npm test");
        }
        assert_eq!(s.messages().len(), 1, "同一条消息不该刷屏");

        rep_with_message(&mut s, t, "a", Signal::Working, "cargo build");
        assert_eq!(s.messages().len(), 2, "换了内容才记第二笔");
    }

    /// 没有消息的上报（绝大多数心跳）不该在流里留空行
    #[test]
    fn a_report_without_a_message_adds_nothing() {
        let (mut s, t) = (Store::default(), Instant::now());
        rep(&mut s, t, "a", Signal::Working);
        assert!(s.messages().is_empty());

        rep_with_message(&mut s, t, "a", Signal::Working, "   ");
        assert!(s.messages().is_empty(), "只有空白也算没消息");
    }

    /// 流是封顶的，满了丢最旧的 —— 常驻应用不该无界增长
    #[test]
    fn the_feed_is_capped_and_drops_the_oldest() {
        let (mut s, t) = (Store::default(), Instant::now());
        for i in 0..(MESSAGE_HISTORY + 50) {
            rep_with_message(&mut s, t, "a", Signal::Working, &format!("msg {i}"));
        }

        let feed = s.messages();
        assert_eq!(feed.len(), MESSAGE_HISTORY);
        assert_eq!(
            feed.last().unwrap().message,
            format!("msg {}", MESSAGE_HISTORY + 49),
            "最新的在最后"
        );
        assert_ne!(feed[0].message, "msg 0", "最旧的应该已经被丢掉");
    }

    /// 从旧到新 —— 前端要倒序显示就自己 reverse，别在两边各倒一次
    #[test]
    fn the_feed_is_oldest_first() {
        let (mut s, t) = (Store::default(), Instant::now());
        rep_with_message(&mut s, t, "a", Signal::Working, "first");
        rep_with_message(&mut s, t + Duration::from_secs(1), "a", Signal::Working, "second");

        let feed = s.messages();
        assert_eq!(feed[0].message, "first");
        assert_eq!(feed[1].message, "second");
        assert!(feed[0].at_ms <= feed[1].at_ms);
    }

    #[test]
    fn signal_aliases_parse() {
        for (input, want) in [
            ("blocked", Signal::Error),
            ("failure", Signal::Error),
            ("STUCK", Signal::Error),
            ("permission_request", Signal::Permission),
            ("tool_done", Signal::Working),
            ("running", Signal::Working),
            ("completed", Signal::Done),
            ("notification", Signal::Attention),
            (" paused ", Signal::Off),
            ("permission-request", Signal::Permission),
        ] {
            assert_eq!(input.parse::<Signal>().unwrap(), want, "解析 {input:?} 失败");
        }
        assert!("nonsense".parse::<Signal>().is_err());
    }

    #[test]
    fn serde_deserialize_accepts_canonical_names_and_aliases() {
        let canonical: Report = serde_json::from_str(r#"{"state":"working"}"#).unwrap();
        assert_eq!(canonical.state, Signal::Working);
        assert_eq!(canonical.session_id(), "default");

        let alias: Report = serde_json::from_str(r#"{"state":"blocked"}"#).unwrap();
        assert_eq!(alias.state, Signal::Error);

        assert!(serde_json::from_str::<Report>(r#"{"state":"nonsense"}"#).is_err());
        assert!(serde_json::from_str::<Report>(r#"{}"#).is_err(), "state 必填");
    }

    #[test]
    fn serde_serialize_uses_canonical_lowercase() {
        assert_eq!(serde_json::to_string(&Signal::Permission).unwrap(), r#""permission""#);
        assert_eq!(serde_json::to_string(&Signal::Error).unwrap(), r#""error""#);
        // 派生状态也要能序列化出去（前端的灯球与设置面板都按这个值取色）
        assert_eq!(serde_json::to_string(&Signal::Stale).unwrap(), r#""stale""#);
        assert_eq!(serde_json::to_string(&Signal::Offline).unwrap(), r#""offline""#);
    }

    /// `name()` 必须和 serde 的序列化结果、以及 ALL_NAMES 完全一致 ——
    /// 钩子的 when 过滤和配置里的颜色键都按名字匹配，漂移了会静默失配。
    #[test]
    fn names_agree_across_name_serde_and_all_names() {
        let mut from_names: Vec<&str> = Vec::new();
        for state in [
            Signal::Offline,
            Signal::Off,
            Signal::Stale,
            Signal::Idle,
            Signal::Done,
            Signal::Thinking,
            Signal::Working,
            Signal::Attention,
            Signal::Permission,
            Signal::Error,
        ] {
            let serialized = serde_json::to_string(&state).unwrap();
            assert_eq!(serialized, format!("\"{}\"", state.name()), "{state:?} 不一致");
            assert!(Signal::is_known_name(state.name()), "{state:?} 不在 ALL_NAMES 里");
            // `from_name` 必须能把每个名字读回同一个变体 —— 统计落盘走的就是这条路
            assert_eq!(
                Signal::from_name(state.name()),
                Some(state),
                "{state:?} 的名字读不回来"
            );
            from_names.push(state.name());
        }
        assert_eq!(from_names.len(), Signal::ALL_NAMES.len(), "ALL_NAMES 数量对不上");
        for name in Signal::ALL_NAMES {
            assert!(from_names.contains(&name), "ALL_NAMES 里的 {name} 没有对应变体");
        }
        // 认不出来的名字要返回 None，而不是悄悄落回某个默认值
        assert_eq!(Signal::from_name("nonsense"), None);
    }

    #[test]
    fn priority_order_matches_spec() {
        let ascending = [
            Signal::Stale,
            Signal::Idle,
            Signal::Done,
            Signal::Thinking,
            Signal::Working,
            Signal::Attention,
            Signal::Permission,
            Signal::Error,
        ];
        for pair in ascending.windows(2) {
            assert!(
                pair[0].priority() < pair[1].priority(),
                "{:?} 的优先级应低于 {:?}",
                pair[0],
                pair[1]
            );
        }
        assert_eq!(Signal::Offline.priority(), 0, "没有任何会话时最低");
        assert_eq!(Signal::Off.priority(), 0, "暂停时最低");
    }

    // ---- 手动设的状态（0.5.1 之后：牌面覆盖）-------------------------------

    /// 用户手动设的状态：走 `apply_manual`，和 `manual.rs` 同一条路。
    fn rep_manual_in(s: &mut Store, t: Instant, session: &str, group: &str, state: Signal) -> bool {
        let mut req = Report::new(state);
        req.session = Some(session.to_string());
        req.group = Some(group.to_string());
        req.message = Some("手动设置".to_string());
        s.apply_manual(t, req, Duration::from_secs(12 * 60 * 60))
    }

    /// 用户反馈的那个 bug：组里有个正在等授权的智能体，手动点「空闲」之后
    /// 牌上一个像素都没变 —— 手动那条只是普通会话，被优先级压住了。
    #[test]
    fn a_manual_state_wins_its_own_sign_but_not_the_global_state() {
        let mut store = Store::default();
        let t = Instant::now();
        rep_in(&mut store, t, "agent-1", "ci", Signal::Permission);
        assert_eq!(store.snapshot().groups[0].aggregate, Signal::Permission);

        rep_manual_in(&mut store, t, "manual:ci", "ci", Signal::Idle);
        let snapshot = store.snapshot();
        let group = &snapshot.groups[0];
        assert_eq!(group.aggregate, Signal::Idle, "手动设的 idle 必须显示在牌上");
        assert_eq!(group.message.as_deref(), Some("手动设置"));
        assert_eq!(group.sessions.len(), 2, "真实会话不能被删掉，它只是不再决定牌面");
        assert_eq!(group.alert_state(), Signal::Permission, "通知仍该看真实会话");
        assert_eq!(
            snapshot.aggregate,
            Signal::Permission,
            "托盘 / 物理灯 / 今日统计仍是真实最高优先级"
        );
    }

    /// 手动设成「错误」也是一条真会话：全局该红还是得红。
    #[test]
    fn a_manual_error_still_counts_in_the_global_aggregate() {
        let mut store = Store::default();
        let t = Instant::now();
        rep_in(&mut store, t, "agent-1", "ci", Signal::Working);
        rep_manual_in(&mut store, t, "manual:ci", "ci", Signal::Error);
        assert_eq!(store.aggregate(), Signal::Error);
        assert_eq!(store.snapshot().groups[0].aggregate, Signal::Error);
    }

    /// 「清除该组的状态」要连手动标记一起收掉；之后同一个 id 被普通上报复用，
    /// 不该被误认成「用户手动设的」而继续压着更紧急的会话。
    #[test]
    fn clearing_the_group_also_drops_the_manual_marker() {
        let mut store = Store::default();
        let t = Instant::now();
        rep_manual_in(&mut store, t, "manual:ci", "ci", Signal::Idle);
        assert_eq!(store.clear_group("ci", t).0, 1);
        assert!(store.manual_sessions.is_empty(), "标记不能留成悬空 id");

        rep_in(&mut store, t, "manual:ci", "ci", Signal::Working);
        rep_in(&mut store, t, "agent-1", "ci", Signal::Error);
        assert_eq!(store.snapshot().groups[0].aggregate, Signal::Error);
    }

    /// 手动状态到期直接删、不转 `stale`：`STALE_GRACE` 有 30 分钟，一条 stale
    /// 的手动会话会压着底下真实会话整整半小时，灯既不说实话也不还控制权。
    #[test]
    fn an_expired_manual_state_hands_the_sign_back_without_going_stale() {
        let mut store = Store::default();
        let t = Instant::now();
        rep_in(&mut store, t, "agent-1", "ci", Signal::Working);

        let mut req = Report::new(Signal::Idle);
        req.session = Some("manual:ci".into());
        req.group = Some("ci".into());
        store.apply_manual(t, req, Duration::from_millis(1));
        assert_eq!(store.snapshot().groups[0].aggregate, Signal::Idle);

        store.expire(t + Duration::from_secs(1));
        let snapshot = store.snapshot();
        assert_eq!(snapshot.groups[0].aggregate, Signal::Working, "该把牌还给真实会话");
        assert!(
            sessions(&snapshot).iter().all(|s| s.id != "manual:ci"),
            "手动会话该被直接删掉，不是转 stale"
        );
        assert!(store.manual_sessions.is_empty(), "标记也一起清掉");
    }

    /// 手动那条会话没有 `cwd`：照老写法「打开项目目录」会在设过状态之后无故置灰。
    #[test]
    fn the_project_dir_still_comes_from_the_real_session() {
        let mut store = Store::default();
        let t = Instant::now();
        let mut req = Report::new(Signal::Permission);
        req.session = Some("agent-1".into());
        req.group = Some("ci".into());
        req.cwd = Some("/tmp/project".into());
        store.apply(t, req, ttl_of(Signal::Permission, None));

        rep_manual_in(&mut store, t, "manual:ci", "ci", Signal::Idle);
        assert_eq!(store.winner_cwd_in("ci").as_deref(), Some("/tmp/project"));
    }

    /// 紧凑快照（单测 / 外部构造）里没有会话视图时，`alert_state` 退回牌面聚合。
    #[test]
    fn alert_state_falls_back_to_the_sign_without_session_views() {
        let group = GroupView {
            name: "ci".into(),
            default_label: None,
            aggregate: Signal::Permission,
            message: None,
            since_ms: 0,
            stale_progress: None,
            snooze_until_ms: 0,
            sessions: vec![],
        };
        assert_eq!(group.alert_state(), Signal::Permission);
    }
}
