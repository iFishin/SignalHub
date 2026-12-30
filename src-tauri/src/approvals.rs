//! 从灯上审批工具调用（`docs/plan-round4.md` C3）。
//!
//! **这是全项目唯一会改变智能体行为的功能**，所以它的形状是刻意收窄的：
//!
//! - 只在 Claude Code 的 `PermissionRequest` 事件上工作 —— 那正是「它本来就要问你」
//!   的那一刻。我们做的是**把终端里的那个确认框搬到灯上**，不是替智能体做决定，
//!   也不是拦截每一个工具调用（`PreToolUse` 那种会拦下本来不需要批准的事）。
//! - 默认关（`Settings.approve_tools`）。关着的时候端点**照常回话但什么都不说**
//!   （`{}` = 没有决定），于是 Claude Code 走它自己的询问流程 —— 装了 hook 也不改变
//!   任何行为。
//! - 没人点（超时）时同样回 `{}`：**交回 Claude Code 自己问**。永远不替用户说「允许」。
//! - 看全了才给「允许」：详情被截断过的（长命令 / 大输入）只能拒绝，或者回终端自己看。
//!   这是「白名单动作模式」的落点 —— 一条在灯上看不全的命令不该被一键放行。
//! - **拒绝规则永远优先**是对方保证的（官方文档：hook 返回 `allow` 也压不过匹配的
//!   deny 规则），我们这边只需要保证自己**只在被问的时候才答**。
//!
//! 端点在 `server.rs`（`POST /v1/approve/{agent}`，**要 token**，和免鉴权的上报端点
//! 分开）；装进 Claude Code 配置里的那一条见 `hooks::install_approve`。

use crate::approve_output::Outcome;
use serde::Serialize;
use serde_json::Value;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// 我们等用户点一下的上限。
///
/// **必须比写进 Claude Code 配置里的 `timeout` 短**（那边是 60 秒），否则对方会先超时，
/// 而它超时的行为（`onFailure: continue`）虽然也是「回到终端里问」，但那一次就白等了。
/// 45 秒是「人在桌边会点一下」和「人不在就别挡路」之间的取舍。
pub const WAIT: Duration = Duration::from_secs(45);

/// 用户点了什么。
///
/// `Deny` 带理由（`docs/plan-approval.md` A2）：拒绝那句话会进模型上下文，
/// 一句「换个更安全的做法」比一句「问用户」能让它下一步走对地方。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Decision {
    Allow,
    Deny(DenyReason),
}

/// 拒绝时给模型的那句话。
///
/// 界面显示中文，发给模型的**一律英文**：它进的是模型的上下文，不是界面文案
/// （和 C3 里那句固定的 deny message 同一个理由）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DenyReason {
    Default,
    Unsafe,
    Safer,
    Explain,
    /// 用户自己写的一句话。空串退回 [`DenyReason::Default`] —— 不给模型发空消息。
    Custom(String),
}

/// 默认那句（也是没有理由时的兜底）。
const DENY_DEFAULT: &str =
    "Denied from SignalHub (the desk lamp). Do not retry this call; ask the user what to do instead.";

/// 自定义理由的上限。它会被塞进模型上下文，太长没意义。
pub const CUSTOM_MAX: usize = 200;

impl DenyReason {
    /// 界面传过来的键 → 理由。认不出来的键一律当默认：**拒绝不能因为参数写错而失效**。
    pub fn parse(key: Option<&str>, custom: Option<String>) -> Self {
        match key {
            Some("unsafe") => Self::Unsafe,
            Some("safer") => Self::Safer,
            Some("explain") => Self::Explain,
            Some("custom") => Self::Custom(
                custom
                    .unwrap_or_default()
                    .trim()
                    .chars()
                    .take(CUSTOM_MAX)
                    .collect(),
            ),
            _ => Self::Default,
        }
    }

    /// 写进历史的那一格。
    pub fn key(&self) -> &'static str {
        match self {
            Self::Default => "default",
            Self::Unsafe => "unsafe",
            Self::Safer => "safer",
            Self::Explain => "explain",
            Self::Custom(_) => "custom",
        }
    }

    pub fn message(&self) -> String {
        match self {
            Self::Default => DENY_DEFAULT.to_string(),
            Self::Unsafe => "Denied from SignalHub: the user considers this call unsafe. Do not retry it or attempt an equivalent; ask the user for a different approach.".to_string(),
            Self::Safer => "Denied from SignalHub: the user wants a safer alternative. Propose a less destructive approach before retrying.".to_string(),
            Self::Explain => "Denied from SignalHub: explain what this call does and why it is needed before trying again.".to_string(),
            Self::Custom(text) if !text.trim().is_empty() => text.clone(),
            Self::Custom(_) => DENY_DEFAULT.to_string(),
        }
    }
}

impl Decision {
    /// 写进历史的那一格。
    fn kind(&self) -> &'static str {
        match self {
            Self::Allow => "allow",
            Self::Deny(_) => "deny",
        }
    }

    fn reason_key(&self) -> &'static str {
        match self {
            Self::Allow => "",
            Self::Deny(reason) => reason.key(),
        }
    }
}

/// 一条等着的审批（内部形态，`created` 是 `Instant` 所以不直接序列化）。
#[derive(Debug, Clone)]
pub struct Pending {
    pub id: String,
    pub session: String,
    /// 哪一家的请求（`claude-code` / `csc` …）。只进历史，界面不显示。
    pub agent: String,
    pub tool: String,
    /// 牌上那行字：`hookmap::tool_target` 的短词。
    pub target: String,
    /// 气泡里的详情：`hookmap::approval_detail`。
    pub detail: String,
    /// 详情被截断过 —— **不给「允许」**（见 `allowable`）。
    pub truncated: bool,
    /// 危险分类（`hookmap::danger` 的键）。只用来强调，**不影响能不能放行**。
    pub danger: Option<&'static str>,
    created: Instant,
}

impl Pending {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        id: String,
        session: String,
        agent: String,
        tool: String,
        target: String,
        detail: String,
        truncated: bool,
        danger: Option<&'static str>,
    ) -> Self {
        Self {
            id,
            session,
            agent,
            tool,
            target,
            detail,
            truncated,
            danger,
            created: Instant::now(),
        }
    }

    /// 能不能在灯上放行。**看不全就不给放行** —— 这是这个功能里唯一一条关于「允不允许
    /// 允许」的规则，所以它单独是一个函数、也单独有一条用例。
    pub fn allowable(&self) -> bool {
        !self.truncated
    }

    fn view(&self, now: Instant) -> PendingView {
        PendingView {
            id: self.id.clone(),
            session: self.session.clone(),
            tool: self.tool.clone(),
            target: self.target.clone(),
            detail: self.detail.clone(),
            truncated: self.truncated,
            danger: self.danger.map(str::to_string),
            allowable: self.allowable(),
            age_ms: now.saturating_duration_since(self.created).as_millis() as u64,
        }
    }
}

/// 发给灯的那一份（气泡里的全部内容）。
#[derive(Debug, Clone, Serialize)]
pub struct PendingView {
    pub id: String,
    pub session: String,
    pub tool: String,
    pub target: String,
    pub detail: String,
    pub truncated: bool,
    /// 危险分类的键（`delete` / `force-push` …）。`None` = 没认出来。
    /// **它只决定画不画红横幅、要不要按住**，不改变 `allowable` ——
    /// 「危险」和「看不全」是两件事：前者是提醒，后者才是禁止。
    pub danger: Option<String>,
    /// 详情看全了才为 `true`（前端据此决定要不要画「允许」那个按钮）。
    pub allowable: bool,
    pub age_ms: u64,
}

/// 决定的结果。**「看不全就不能放行」必须在这里挡住** —— 灯上的按钮、HTTP 接口、
/// 以后的任何入口都走这一个函数，规则只有一处才不会被绕过去。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Decided {
    /// 送出去了
    Done,
    /// 没有这一条（多半是刚超时，或者被同一个会话的新请求顶掉了）
    NotFound,
    /// 这条的详情是截断过的 —— **只允许拒绝**
    NotAllowable,
}

struct Entry {
    pending: Pending,
    /// 谁来接这个决定。**丢掉发送端 = 对方收到「没有决定」**，所以「顶掉旧的那条」
    /// 和「会话结束了」都只是把它 drop 掉，不需要一条专门的取消路径。
    tx: tokio::sync::oneshot::Sender<Decision>,
}

pub type SharedApprovals = Arc<Registry>;

/// 登记表。**一个会话同时最多一条**：同一个会话里又来了一个要批准的调用，说明前一个
/// 已经不作数了（对方在等前一个的时候不会发起下一个，所以这只可能是重试或者乱序）。
pub struct Registry {
    entries: Mutex<HashMap<String, Entry>>,
    /// 变了就喊一声（灯上那个气泡据此刷新）。
    ///
    /// **服务器那边不持有 `AppHandle`**（见 `server::spawn` 的注释：它要能脱离 app
    /// 单测），所以这件事由 `lib.rs` 在构造时挂进来 —— 和 `Notifier` 同一个套路。
    on_change: Mutex<Option<Arc<dyn Fn() + Send + Sync>>>,
    /// 审批历史写到哪里。`None` = 只在内存里 —— **单测用它，不碰真实的 `~/.signalhub`**。
    log: Option<std::path::PathBuf>,
}

impl Default for Registry {
    fn default() -> Self {
        Self::new(None)
    }
}

impl Registry {
    pub fn new(log: Option<std::path::PathBuf>) -> Self {
        Self {
            entries: Mutex::new(HashMap::new()),
            on_change: Mutex::new(None),
            log,
        }
    }

    /// 记一条历史。**写盘失败不影响审批本身** —— 日志是「事后能查」，不是
    /// 「点得动」的前提，所以这里的错误直接吞掉。
    fn record(&self, pending: &Pending, decision: &str, reason: &str, source: &str, waited: Duration) {
        let Some(dir) = &self.log else { return };
        let record = crate::approval_log::Record::new(
            now_ms(),
            pending.session.clone(),
            pending.agent.clone(),
            pending.tool.clone(),
            pending.target.clone(),
            pending.detail.clone(),
            pending.truncated,
            decision,
            reason.to_string(),
            source,
            waited.as_millis() as u64,
        );
        let _ = crate::approval_log::append_in(dir, &record);
    }
    /// 挂一个「变了」的回调（只有一处调用点，见 `lib.rs`）。
    pub fn on_change(&self, f: Arc<dyn Fn() + Send + Sync>) {
        *self.on_change.lock().expect("approvals poisoned") = Some(f);
    }

    /// 喊一声。**必须在放下 `entries` 锁之后调** —— 回调最终会走到前端的 IPC，
    /// 而前端会回头读 `list()`，在锁里喊就是一次自找的卡死。
    fn changed(&self) {
        let hook = self.on_change.lock().expect("approvals poisoned").clone();
        if let Some(f) = hook {
            f();
        }
    }

    /// 登记一条待批准，返回等决定的那一头。
    pub fn open(&self, pending: Pending) -> tokio::sync::oneshot::Receiver<Decision> {
        let (tx, rx) = tokio::sync::oneshot::channel();
        {
            let mut entries = self.entries.lock().expect("approvals poisoned");
            // 顶掉同会话旧的那条：drop 掉它的 tx，那边立刻按「没有决定」回话
            entries.insert(pending.session.clone(), Entry { pending, tx });
        }
        self.changed();
        rx
    }

    /// 用户点了（或者接口被调了）。**对不上时什么也不做**：那条可能刚好超时了，
    /// 或者被同一个会话的新请求顶掉了。
    ///
    /// `source` 只进历史：`lamp`（灯上点的）/ `api`（脚本）/ `web`（手机面板）。
    pub fn decide(&self, id: &str, decision: Decision, source: &str) -> Decided {
        let (outcome, logged) = {
            let mut entries = self.entries.lock().expect("approvals poisoned");
            let Some(session) = entries
                .iter()
                .find(|(_, entry)| entry.pending.id == id)
                .map(|(session, _)| session.clone())
            else {
                return Decided::NotFound;
            };
            // 「看不全就不给放行」：拒绝永远可以，放行要看全了才行
            if decision == Decision::Allow
                && !entries.get(&session).expect("刚查过").pending.allowable()
            {
                return Decided::NotAllowable;
            }
            let Some(entry) = entries.remove(&session) else {
                return Decided::NotFound;
            };
            let waited = entry.pending.created.elapsed();
            // `decision` 马上就要被送走，这两格得先取出来
            let kind = decision.kind();
            let reason = decision.reason_key();
            // 收不到就说明对面已经走了（超时），那也没什么可做的
            let _ = entry.tx.send(decision);
            (Decided::Done, Some((entry.pending, kind, reason, waited)))
        };
        // 写盘放在锁外：历史那一步有 I/O，不该占着登记表的锁
        if let Some((pending, kind, reason, waited)) = logged {
            self.record(&pending, kind, reason, source, waited);
        }
        self.changed();
        outcome
    }

    /// 会话结束了：那一条不再作数（对方收到「没有决定」，走它自己的流程）。
    pub fn forget_session(&self, session: &str) {
        let dropped = self
            .entries
            .lock()
            .expect("approvals poisoned")
            .remove(session);
        if let Some(entry) = dropped {
            let waited = entry.pending.created.elapsed();
            self.record(&entry.pending, "expired", "", "system", waited);
            self.changed();
        }
    }

    /// 全部忘掉（关掉审批开关时用）。
    pub fn clear(&self) {
        let dropped = {
            let mut entries = self.entries.lock().expect("approvals poisoned");
            let n = entries.len();
            entries.clear();
            n
        };
        if dropped > 0 {
            self.changed();
        }
    }

    /// 当前还挂着的审批，按「等了多久」排，最久的在最前。
    ///
    /// **读路径没有副作用**：这里**不再**顺手把过期的条目 `retain` 掉。它原来会在
    /// 读到超时条目时静默删除、却不喊 `changed()`（怕「刷新 → 发现过期 → 再喊 →
    /// 再刷新」）。可是调用它的不只有前端拉列表那一路 —— 窗口几何的
    /// `approval_area` 也在每次布局时读它：那边一看到 0 条，窗口立刻缩回没有气泡的
    /// 高度，而前端没收到任何通知、还照着旧列表画着那条气泡。结果就是用户报的
    /// 「审批弹窗长时间没处理就被严重折叠起来，点按钮也没反应」：气泡被窗口裁掉，
    /// 按钮落到窗口外，而 `expire` 再跑时条目已经被这次读删掉了，连 `changed()`
    /// 都省了 —— 气泡永远留在界面上，直到重启。
    ///
    /// 过期现在统一交给 [`Registry::expire_stale`]：它移除条目的同时也喊
    /// `changed()`，窗口和界面一起变。
    pub fn list(&self) -> Vec<PendingView> {
        let now = Instant::now();
        let entries = self.entries.lock().expect("approvals poisoned");
        let mut views: Vec<PendingView> =
            entries.values().map(|entry| entry.pending.view(now)).collect();
        // 等了最久的那条排最前 —— 气泡里第一条就是最该先看的那条
        views.sort_by_key(|view| std::cmp::Reverse(view.age_ms));
        views
    }

    /// 把已经过了截止时间（`WAIT`）的条目收掉。
    ///
    /// **必须喊 `changed()`** —— 气泡在不在屏幕上、窗口留不留那 132px 的高度，
    /// 前端和 `apply_window_size` 靠的就是这一声。
    ///
    /// 除了 `approve_request` 超时那条正常路径（它自己会调 [`Registry::expire`]），
    /// 还要有这条例行扫描：请求方中途断开（`curl -m`、Claude Code 被杀、用户在终端
    /// 里按 Esc 取消权限询问）时 handler 的 future 直接被丢掉，`wait` 之后的
    /// `expire` 根本不会执行。以前这些漏网条目靠 `list()` 顺手扫掉，那条路不通知
    /// 前端 —— 于是「气泡还在、窗口已经缩回去」成了一条必然路径，而不是偶发竞态。
    ///
    /// 返回是否真的收掉了条目（调用方 / 单测用）。
    pub fn expire_stale(&self) -> bool {
        let now = Instant::now();
        let expired: Vec<Pending> = {
            let mut entries = self.entries.lock().expect("approvals poisoned");
            let mut expired = Vec::new();
            entries.retain(|_, entry| {
                let stale = now.duration_since(entry.pending.created) > WAIT;
                if stale {
                    expired.push(entry.pending.clone());
                }
                !stale
            });
            expired
        };
        if expired.is_empty() {
            return false;
        }
        // 写盘放在锁外：历史那一步有 I/O，不该占着登记表的锁
        for pending in &expired {
            let waited = pending.created.elapsed();
            self.record(pending, "expired", "", "system", waited);
        }
        self.changed();
        true
    }

    /// 那一条已经过期了，把它收掉（**只收 id 对得上的那一条**）。
    ///
    /// 由 handler 在超时之后调。**必须按 id 收，不能按会话**：同一个会话可能在旧的
    /// 那条还没收干净时又来了新的一条（新的会顶掉旧的），按会话收就会把**新的**
    /// 那条一起收掉 —— 表现是「用户刚看到气泡，它自己没了」。
    pub fn expire(&self, id: &str) {
        let dropped = {
            let mut entries = self.entries.lock().expect("approvals poisoned");
            let Some(session) = entries
                .iter()
                .find(|(_, entry)| entry.pending.id == id)
                .map(|(session, _)| session.clone())
            else {
                return;
            };
            entries.remove(&session)
        };
        if let Some(entry) = dropped {
            let waited = entry.pending.created.elapsed();
            self.record(&entry.pending, "expired", "", "system", waited);
            self.changed();
        }
    }
}

/// 现在（Unix 毫秒）。历史用它做时间戳 —— `Instant` 不能跨进程比较，也不能落盘。
fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_millis() as u64)
        .unwrap_or(0)
}

/// 回给 Claude Code 的那段 JSON。
///
/// `None` = 没有决定 —— **这必须是超时和关掉开关时的答案**：官方文档里「2xx + 空对象」
/// 等价于「hook 什么都没说」，于是对方走它自己的询问流程（也就是计划里说的「超时自动
/// 交回 Claude Code 自己问」）。
///
/// `PermissionRequest` 只有 `allow` / `deny` 两种行为，**没有 `ask`** —— 「回到自己问」
/// 只能靠不给决定来表达。
pub fn response(decision: Option<&Decision>) -> Value {
    match decision {
        Some(Decision::Allow) => crate::approve_output::claude(Outcome::Allow),
        Some(Decision::Deny(reason)) => {
            let message = reason.message();
            crate::approve_output::claude(crate::approve_output::Outcome::Deny(&message))
        }
        None => crate::approve_output::claude(crate::approve_output::Outcome::NoAnswer),
    }
}

/// 中立协议的应答（`signalhub ask` / 脚本 / 别家自己的翻译层）。
///
/// 和 [`response`] 的差别只有一层：那个说的是 Claude Code 的方言，这个什么方言都不说 ——
/// `{"decision":"allow"}` / `{"decision":"deny","message":…}` / `{}`（没有决定）。
/// 各家怎么把它翻成自己的形状，由调用方（CLI 的 `--format` 或它自己的 wrapper）负责；
/// **应用这一层不该认识任何一家的字段名**，否则「通用」就只是把 `claude-code` 换个名字。
///
/// `{}` 仍然是「没有决定」的唯一表达 —— 开关关着、超时、被顶掉，三种情况一个样。
pub fn neutral_response(decision: Option<&Decision>) -> Value {
    match decision {
        Some(Decision::Allow) => crate::approve_output::neutral(Outcome::Allow),
        Some(Decision::Deny(reason)) => {
            let message = reason.message();
            crate::approve_output::neutral(crate::approve_output::Outcome::Deny(&message))
        }
        None => crate::approve_output::neutral(crate::approve_output::Outcome::NoAnswer),
    }
}

/// 等一个决定，最多 `WAIT`。`None` = 没人点（超时 / 开关被关掉 / 被顶掉）。
pub async fn wait(rx: tokio::sync::oneshot::Receiver<Decision>) -> Option<Decision> {
    match tokio::time::timeout(WAIT, rx).await {
        Ok(Ok(decision)) => Some(decision),
        // 发送端没了（顶掉 / 清空）或者超时 —— 两种都是「没有决定」
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// 写进 Claude Code 配置里的超时**必须比我们内部那个截止时间长**：反过来的话
    /// 对方会先超时，我们那个「等用户点」的窗口永远走不满 —— 表现是「灯上的按钮
    /// 点不动」。两个常量在两个文件里，所以这条关系只能靠一条用例钉住。
    #[test]
    fn the_configured_timeout_is_longer_than_our_own_deadline() {
        assert!(
            u64::from(crate::hooks::APPROVE_TIMEOUT_SECS) > WAIT.as_secs(),
            "配置里的超时要留出余量（现在 {} 秒 vs 内部 {} 秒）",
            crate::hooks::APPROVE_TIMEOUT_SECS,
            WAIT.as_secs()
        );
    }

    fn pending(id: &str, session: &str) -> Pending {
        Pending::new(
            id.to_string(),
            session.to_string(),
            "claude-code".to_string(),
            "Bash".to_string(),
            "rm".to_string(),
            "rm -rf build".to_string(),
            false,
            None,
        )
    }

    /// 回了话之后，那条就不该再挂在灯上（否则用户会对着一条已经处理过的气泡点）。
    #[test]
    fn deciding_delivers_the_decision_and_clears_the_entry() {
        let registry = Registry::default();
        let mut rx = registry.open(pending("a1", "s1"));
        assert_eq!(registry.list().len(), 1);

        assert_eq!(registry.decide("a1", Decision::Allow, "lamp"), Decided::Done);
        assert_eq!(rx.try_recv(), Ok(Decision::Allow));
        assert!(registry.list().is_empty());

        // 同一个 id 再点一次：已经没有那一条了
        assert_eq!(registry.decide("a1", Decision::Allow, "lamp"), Decided::NotFound);
    }

    /// 同一个会话里新来的那条把旧的顶掉 —— 旧的收到「没有决定」，不残留。
    #[test]
    fn a_new_request_for_the_same_session_releases_the_old_one() {
        let registry = Registry::default();
        let mut old = registry.open(pending("a1", "s1"));
        let _new = registry.open(pending("a2", "s1"));

        assert!(old.try_recv().is_err(), "旧的那条该被放掉");
        let views = registry.list();
        assert_eq!(views.len(), 1);
        assert_eq!(views[0].id, "a2");
    }

    /// 会话结束 = 那条不再作数（对方回「没有决定」，自己问去）。
    #[test]
    fn forgetting_a_session_drops_its_pending() {
        let registry = Registry::default();
        let mut rx = registry.open(pending("a1", "s1"));
        registry.forget_session("s1");
        assert!(rx.try_recv().is_err());
        assert!(registry.list().is_empty());
        // 别的会话不受影响
        let mut other = registry.open(pending("a2", "s2"));
        registry.forget_session("s1");
        assert!(registry.list().len() == 1);
        assert_eq!(
            registry.decide("a2", Decision::Deny(DenyReason::Default), "lamp"),
            Decided::Done
        );
        assert_eq!(other.try_recv(), Ok(Decision::Deny(DenyReason::Default)));
    }

    /// **看不全就不给放行。** 这是这个功能唯一一条关于「允不允许允许」的规则。
    #[test]
    fn a_truncated_detail_cannot_be_allowed() {
        let mut long = pending("a1", "s1");
        long.truncated = true;
        long.detail = "rm -rf …".to_string();
        assert!(!long.allowable());
        assert!(!long.view(Instant::now()).allowable);

        let short = pending("a2", "s2");
        assert!(short.allowable());
    }

    /// 过了截止时间的条目由 `expire_stale` 收掉，**而且收的时候要喊 `changed()`**：
    /// 不喊的话窗口已经缩回没有气泡的高度、前端还挂着那条点不掉的气泡。
    /// `list()` 本身是读，不能悄悄删东西。
    #[test]
    fn expire_stale_drops_entries_past_their_deadline_and_notifies() {
        let registry = Registry::default();
        let changes = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let counter = changes.clone();
        registry.on_change(Arc::new(move || {
            counter.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        }));

        // 手工造一条「已经等了 WAIT + 1 秒」的
        let mut stale = pending("old", "s1");
        stale.created = Instant::now() - WAIT - Duration::from_secs(1);
        registry.open(stale);
        assert_eq!(changes.load(std::sync::atomic::Ordering::SeqCst), 1, "开一条要喊一声");

        // 读列表不改变任何东西 —— 更不能在窗口几何那一路读到它时偷偷删掉
        assert_eq!(registry.list().len(), 1, "list 是读路径，不能自己把条目吞掉");
        assert_eq!(
            changes.load(std::sync::atomic::Ordering::SeqCst),
            1,
            "读列表不该喊"
        );

        assert!(registry.expire_stale(), "过了截止时间的那条该被收掉");
        assert!(registry.list().is_empty());
        assert_eq!(
            changes.load(std::sync::atomic::Ordering::SeqCst),
            2,
            "收掉条目必须喊一声，否则界面和窗口尺寸会对不上"
        );
        assert!(!registry.expire_stale(), "再扫一次没有东西可收");
        assert_eq!(changes.load(std::sync::atomic::Ordering::SeqCst), 2);
    }

    /// 还没到期的条目不能被 `expire_stale` 误伤。
    #[test]
    fn expire_stale_keeps_fresh_entries() {
        let registry = Registry::default();
        let _rx = registry.open(pending("fresh", "s1"));
        assert!(!registry.expire_stale());
        assert_eq!(registry.list().len(), 1);
    }

    /// `expire` 按 id 收：**新来的那条不能被旧的超时带走**。
    #[test]
    fn expire_only_drops_the_entry_with_that_id() {
        let registry = Registry::default();
        let mut rx = registry.open(pending("old", "s1"));
        // 同一个会话又来了一条（顶掉旧的），此时旧的那条按超时走
        let _fresh = registry.open(pending("new", "s1"));

        registry.expire("old");
        assert_eq!(
            registry.list().len(),
            1,
            "收的是 id 对不上的那一条 —— 新的必须还在"
        );
        assert_eq!(registry.list()[0].id, "new");
        // 旧的那一头收到的是「没有决定」（它的 tx 被顶掉时 drop 了）
        assert!(rx.try_recv().is_err());
    }

    /// 规则在**登记表这一层**就挡住，不只是界面上不画那个按钮 ——
    /// 否则「脚本绕过界面」就是一条真的能一键放行长命令的路。
    #[test]
    fn the_registry_refuses_to_allow_a_truncated_detail() {
        let registry = Registry::default();
        let mut long = pending("a1", "s1");
        long.truncated = true;
        let mut rx = registry.open(long);

        assert_eq!(
            registry.decide("a1", Decision::Allow, "lamp"),
            Decided::NotAllowable
        );
        assert!(rx.try_recv().is_err(), "没送出去，对方还在等");
        // 拒绝照样可以，而且那一条跟着消失
        assert_eq!(
            registry.decide("a1", Decision::Deny(DenyReason::Default), "lamp"),
            Decided::Done
        );
        assert_eq!(rx.try_recv(), Ok(Decision::Deny(DenyReason::Default)));
    }

    /// 回给 Claude Code 的字段名和取值 —— 写错一个的表现是「审批永远不生效」，
    /// 而那看起来就像「灯上的按钮坏了」。
    #[test]
    fn the_response_matches_the_documented_shape() {
        let allow = response(Some(&Decision::Allow));
        assert_eq!(allow["hookSpecificOutput"]["hookEventName"], "PermissionRequest");
        assert_eq!(allow["hookSpecificOutput"]["decision"]["behavior"], "allow");

        let deny = response(Some(&Decision::Deny(DenyReason::Default)));
        assert_eq!(deny["hookSpecificOutput"]["hookEventName"], "PermissionRequest");
        assert_eq!(deny["hookSpecificOutput"]["decision"]["behavior"], "deny");
        assert!(
            deny["hookSpecificOutput"]["decision"]["message"].is_string(),
            "拒绝要带一句话给模型"
        );
        // 拒绝**不能**顺手带上 updatedInput / updatedPermissions（那是放行才有的东西）
        assert!(deny["hookSpecificOutput"]["decision"]["updatedInput"].is_null());

        // 没有决定 = 空对象：对方照自己的流程问
        assert_eq!(response(None), json!({}));
    }

    /// 列表按「等了多久」排，最久的在最前面。
    #[test]
    fn the_list_puts_the_oldest_first() {
        let registry = Registry::default();
        let _a = registry.open(pending("a1", "s1"));
        std::thread::sleep(Duration::from_millis(2));
        let _b = registry.open(pending("a2", "s2"));
        let views = registry.list();
        assert_eq!(views[0].id, "a1");
        assert_eq!(views[1].id, "a2");
    }

    /// 三个预设各自对应一句不同的话 —— 拒绝理由的全部价值就在这里：
    /// 模型读到「换个更安全的做法」和读到「问用户」会走出完全不同的下一步。
    #[test]
    fn each_deny_reason_says_something_different() {
        let default = DenyReason::Default.message();
        for reason in [DenyReason::Unsafe, DenyReason::Safer, DenyReason::Explain] {
            assert_ne!(reason.message(), default, "{} 该有自己的话", reason.key());
        }
        assert!(DenyReason::Safer.message().contains("safer"));
        assert!(DenyReason::Explain.message().contains("explain"));
    }

    /// 界面传键，认不出来的一律当默认 —— **拒绝不能因为参数写错而失效**。
    #[test]
    fn unknown_reason_keys_fall_back_to_the_default() {
        assert_eq!(DenyReason::parse(Some("unsafe"), None), DenyReason::Unsafe);
        assert_eq!(DenyReason::parse(Some("safer"), None), DenyReason::Safer);
        assert_eq!(DenyReason::parse(Some("explain"), None), DenyReason::Explain);
        assert_eq!(DenyReason::parse(Some("胡说"), None), DenyReason::Default);
        assert_eq!(DenyReason::parse(None, None), DenyReason::Default);
    }

    /// 自定义理由：截到上限；空串退回默认（不给模型发一条空消息）。
    #[test]
    fn a_custom_reason_is_clipped_and_never_empty() {
        let long = "x".repeat(CUSTOM_MAX + 50);
        let reason = DenyReason::parse(Some("custom"), Some(long));
        assert_eq!(reason.message().chars().count(), CUSTOM_MAX);

        let blank = DenyReason::parse(Some("custom"), Some("   ".to_string()));
        assert_eq!(blank.message(), DenyReason::Default.message());
    }

    /// 危险分类只影响界面强调，**不影响能不能放行** —— 两者是两件事。
    #[test]
    fn danger_does_not_change_allowability() {
        let mut dangerous = pending("a1", "s1");
        dangerous.danger = Some("delete");
        assert!(dangerous.allowable());
        assert_eq!(
            dangerous.view(Instant::now()).danger.as_deref(),
            Some("delete")
        );

        dangerous.truncated = true;
        assert!(!dangerous.allowable(), "看不全仍然不能放行");
    }

    /// 历史写盘只在 `log` 有值时才发生：`Registry::default()`（单测、以及
    /// 没打开审批的场景）不该在用户家里乱写文件。
    #[test]
    fn history_is_only_written_when_a_directory_is_configured() {
        let dir = std::env::temp_dir().join(format!("shub-approvals-registry-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);

        let registry = Registry::new(Some(dir.clone()));
        let _rx = registry.open(pending("a1", "s1"));
        assert_eq!(registry.decide("a1", Decision::Allow, "lamp"), Decided::Done);

        let records = crate::approval_log::recent_in(&dir, 10);
        assert_eq!(records.len(), 1);
        assert_eq!(records[0].decision, "allow");
        assert_eq!(records[0].source, "lamp");
        assert_eq!(records[0].agent, "claude-code");

        let _ = std::fs::remove_dir_all(&dir);
    }
}
