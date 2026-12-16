//! 线上形状：落盘、请求、响应都用这里的结构。
//!
//! 所有「后来才加」的字段一律 `#[serde(default)]`：服务器升级不该因为数据目录里
//! 有一份旧格式的文件就起不来。

use serde::{Deserialize, Serialize};

/// 一个放置点 —— 用户在哪篇文章 / 哪个页面贴了链接。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Source {
    pub id: String,
    /// 给人看的名字，例如「博客：SignalHub 介绍」。**可以不填** —— 见 `auto_label`。
    pub label: String,
    /// 备注：放在哪个文件 / 哪个位置。只出现在客户端来源列表里。
    /// 用户没填时，由第一条带 `context` 的留言回填。
    #[serde(default)]
    pub note: Option<String>,
    /// URL 里的令牌。**是凭证**：`sources.json` 权限 0600。
    pub token: String,
    pub created_ms: u64,
    /// 吊销后公开端点立即 404；已收的留言保留可拉。
    #[serde(default)]
    pub revoked: bool,
    /// 名字是不是服务器生成的占位（`link-xxxx`）。是的话，第一条带标题的留言
    /// 会把它换成真正的标题 —— 用户只点「新建链接」，并不知道智能体从哪篇
    /// 文章过来。回填一次就置回 false，免得名字随每条留言变。
    #[serde(default)]
    pub auto_label: bool,
}

/// 一条留言。append-only —— 收进来就不再改。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Message {
    /// 全局单调递增，同时是客户端拉取的游标。
    pub seq: u64,
    pub id: String,
    pub source_id: String,
    pub received_ms: u64,
    /// 来源 IP。排障 / 追溯滥用用，不展示在客户端列表里。
    #[serde(default)]
    pub ip: String,
    #[serde(default)]
    pub title: Option<String>,
    pub text: String,
    /// 自报的智能体名字（claude / chatgpt / …）。不可信，只当提示。
    #[serde(default)]
    pub agent: Option<String>,
    /// 自报的「从哪读到的链接」。它是 `open` 按钮的目标，所以客户端要校验 scheme。
    #[serde(default)]
    pub context: Option<String>,
}

/// 公开收信端点的请求体。字段全部可选、进入后统一校验 —— 这样缺失字段的错误
/// 由我们自己给 JSON 提示，而不是 axum 的纯文本 422。
#[derive(Debug, Default, Deserialize)]
pub struct Incoming {
    #[serde(default)]
    pub text: String,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub agent: Option<String>,
    #[serde(default)]
    pub context: Option<String>,
}

/// 新建来源的请求体。
#[derive(Debug, Deserialize)]
pub struct NewSource {
    #[serde(default)]
    pub label: String,
    #[serde(default)]
    pub note: Option<String>,
}

/// 给已有来源改名的请求体。备注（出处）由智能体回填，不给用户开第二个输入框。
#[derive(Debug, Deserialize)]
pub struct RenameSource {
    #[serde(default)]
    pub label: String,
}

/// 来源 + 统计。给客户端「来源管理」列表用。
#[derive(Debug, Clone, Serialize)]
pub struct SourceView {
    pub id: String,
    pub label: String,
    pub note: Option<String>,
    pub token: String,
    /// 相对路径（`/c/<token>`）。**完整 URL 由客户端拼自己配的域名** ——
    /// 服务器不知道自己被哪个域名访问（反代后面、可能还有多个域名）。
    pub link: String,
    pub created_ms: u64,
    pub revoked: bool,
    /// 名字仍是占位（还没被留言回填）。客户端据此显示「等第一条留言命名」。
    pub auto_label: bool,
    pub total: usize,
    /// 近 24 小时收到几条。和防滥用配额同口径（滚动窗口，不按自然日）。
    pub today: usize,
    pub last_received_ms: u64,
}

/// 聊天室里的一条发言。写入后正文不变，**唯一例外是作者撤回**：正文清空、
/// `revoked` 置 true，`seq` 保留 —— 分页游标和已读都靠它，不能删记录让后面
/// 的 seq 塌下来。
///
/// 和 [`Message`] 的区别只有三处，刻意**不合并**成一张表：
///
/// - 没有 `source_id` / `title` / `context`：房间里的对话不需要「从哪篇文章来」；
/// - 多一个 `room`：房间是 URL 里的路径段，也是过滤条件；
/// - `author` 是**必填**：多人对话里「谁说的」和内容一样重要。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RoomMessage {
    /// 全局单调递增（跨房间共用一个计数器）。客户端按它做游标，
    /// 同一房间的 seq 会有空洞 —— 那不是丢消息，是别的房间占了号。
    pub seq: u64,
    pub room: String,
    pub author: String,
    pub text: String,
    pub at_ms: u64,
    /// 来源 IP。排障用，不展示。
    #[serde(default)]
    pub ip: String,
    /// 已撤回：正文已清空，客户端显示占位。旧文件没有这个字段时按 false 读。
    #[serde(default)]
    pub revoked: bool,
}

/// 发言请求体。字段全部可选、进入后统一校验 —— 和 [`Incoming`] 同一个理由：
/// 缺失字段的错误由我们自己给 JSON，而不是 axum 的纯文本 422。
#[derive(Debug, Default, Deserialize)]
pub struct RoomIncoming {
    #[serde(default)]
    pub author: String,
    #[serde(default)]
    pub text: String,
}

/// 撤回请求体：报上「我是谁」。作者本来就不做真伪校验（见 `Store::post_room`），
/// 这里只是让服务端能挡住「拿着同一个令牌顺手撤回别人说的话」这种误操作。
#[derive(Debug, Default, Deserialize)]
pub struct RoomRevoke {
    #[serde(default)]
    pub author: String,
}

/// 拉取房间发言的响应。
#[derive(Debug, Serialize)]
pub struct RoomPage {
    pub messages: Vec<RoomMessage>,
    pub next_after: u64,
}

/// 房间概览。M1 只有 CLI 用（`chat read` 拿它凑发言人名单），M2 的界面会用它
/// 画房间列表 —— 所以现在就定成「列表够用」的字段，不再加第二个形状。
#[derive(Debug, Serialize)]
pub struct RoomView {
    pub room: String,
    pub total: usize,
    pub last_seq: u64,
    pub last_at_ms: u64,
    /// 发过言的人（去重、按首次出现排序）。
    pub authors: Vec<String>,
}

/// 拉取留言的响应。
#[derive(Debug, Serialize)]
pub struct MessagesPage {
    pub messages: Vec<Message>,
    pub next_after: u64,
}

/// 统一的错误体。`error` 是给程序看的稳定码，`message` 是给人看的。
#[derive(Debug, Serialize)]
pub struct ErrorBody {
    pub error: String,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub retry_after_secs: Option<u64>,
}
