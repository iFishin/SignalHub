//! SignalHub CLI —— 上报接口的瘦客户端。
//!
//! 三条硬性约束，改这个文件前先读：
//!
//! 1. **`hook` 模式的 stdout 只在一种情况下非空：回注聊天室的消息。** 智能体的
//!    异步 hook 若在 stdout 输出畸形 JSON 会导致会话崩溃（Claude Code v2.1.202
//!    之前），且每次恢复会话都会重现。所以 hook 路径上的诊断一律走 stderr。
//!    唯一的例外是「房间里有 @ 我的新话」—— 那一段必须走 stdout 才能进模型，
//!    形状由 `chatwatch::encode` 按方言逐字生成（有单测钉着是合法 JSON）。
//!    **不要在这个例外之外加任何 `println!`。**
//! 2. **不能依赖智能体的 hook timeout。** 异步 hook 不受 timeout 约束，必须自己
//!    限制连接与整体超时，否则一个卡住的请求会一直悬着。
//! 3. **CLI 不做状态名的第二张别名表。** 权威定义仍是 `state::Signal::parse`
//!    —— 而那份源码本来就因为 `config.rs` 被打进了 CLI（同 `#[path]` 共用），
//!    所以这里只是问它一句「认不认识」：认识的（含别名）照旧原样转发给服务端，
//!    不认识的**在本地就拦下**，给一句带候选与近似建议的报错。直接 POST 的话
//!    服务端只能回一行 axum 的 `Failed to deserialize … at line 1 column N`，
//!    既漏内部措辞，也帮不了「本来想敲的是哪一个」。
//!
//! 另外 `hook` 模式隐含 `--never-fail`：上报客户端不该有能力弄坏它监控的对象。

use serde_json::{json, Value};
use std::io::Read;
use std::process::{Command, ExitCode};
use std::sync::mpsc;
use std::time::{Duration, Instant};

// 直接包含源码，而不是 `use signalhub_lib::config`：lib.rs 是 Tauri 应用，
// 链接它会把整个 Tauri 拖进这个本该只有几 MB 的 CLI 二进制。
// config.rs / hooks.rs 里有些函数只有 app 侧用得到，CLI 只用其中一部分。
//
// state.rs 是**被动**带上的：config.rs 校验钩子的状态名时要问它有哪些状态。
// 它本身是纯逻辑（只有 serde + std），不引入任何额外依赖。
#[allow(dead_code)]
#[path = "../config.rs"]
mod config;

#[allow(dead_code)]
#[path = "../hooks.rs"]
mod hooks;

// 审批应答的形状（Claude 方言 / 中立方言）。**和 app 侧共用一份** ——
// 两个产出方（HTTP 端点、`ask --format claude`）抄两份就会漂移，而漂移的表现是
// 「换一种安装方式后审批忽然不生效」。
#[allow(dead_code)]
#[path = "../approve_output.rs"]
mod approve_output;

// 用户自定义的智能体预设（`~/.signalhub/agents.json`）。CLI 也要读它：
// `signalhub hook <自定义 id>` 得知道用哪一家的映射表，`install hooks <自定义 id>`
// 也得能装 —— 否则「一键接入」只在图形界面里成立，终端里的人做不到同一件事。
#[allow(dead_code)]
#[path = "../agents.rs"]
mod agents;

#[allow(dead_code)]
#[path = "../state.rs"]
mod state;

// spool 是**写入方**在 CLI、**读取方**在 app 的共享文件（见 spool.rs 顶部）：
// hook 连不上 app 时把这一条攒进去，app 下次启动重放。
#[allow(dead_code)]
#[path = "../spool.rs"]
mod spool;

// 每个信号源「最近一次上报」的凭证。app 侧由上报路径写、接入页读；CLI 侧的
// `diagnose` 只读它 —— 同一份文件、同一份解析代码，不另写一遍。
#[allow(dead_code)]
#[path = "../receipts.rs"]
mod receipts;

// 一键诊断的正文。**CLI 和 app 共用这一份**：接不上的人里，有人只开了终端；
// 而两处各写一遍的话，用户贴出来的那段迟早和界面上显示的对不上。
#[allow(dead_code)]
#[path = "../diagnose.rs"]
mod diagnose;

// 只读扫描：反向查主目录里装了哪些智能体，给未知名目录一份预设草稿。
// 和 diagnose 一样只做展示，不写任何配置 —— 放在 CLI 侧共用，app 的接入页
// 将来要加「扫描本机」按钮时也调这一份，不另写一套判据。
#[allow(dead_code)]
#[path = "../discover.rs"]
mod discover;

// hook payload → 状态的映射表，和 app 侧的 HTTP 接入共用同一份（见 hookmap.rs 顶部）。
#[allow(dead_code)]
#[path = "../hookmap.rs"]
mod hookmap;

// 会话标题从 transcript 里读（hook payload 不带名字）。CLI 是短命进程，
// 一次调用只读一次，不需要缓存，但读法和服务端共用同一份实现。
#[allow(dead_code)]
#[path = "../session_titles.rs"]
mod session_titles;

// Windows 上「沿父进程链找智能体」的那一段。纯函数部分在所有平台都编译（好让
// 单测在开发机上跑），真正调 ToolHelp API 的那段是 `#[cfg(windows)]`。
// 只挂在这个二进制里：app 侧不需要找 pid，挂过去只会换来一片 dead_code。
#[allow(dead_code)]
#[path = "../win_pid.rs"]
mod win_pid;

use hookmap::{
    clip, cwd_of, event_name, in_tool_ttl_ms, map_event, session_id, tool_target, tool_verb,
    transcript_path, Action, Verb, TOOL_NAME_MAX,
};

// CLI 自己的文案（中英各一份）。**故意不挂进 `lib.rs` 的模块树**：只有这个二进制
// 用它，挂到 app 那侧换来的是一片 dead_code（而 CI 是 `-D warnings`）。
#[path = "../cli_text.rs"]
mod cli_text;

// 聊天室的渲染与注入块：只有纯文本逻辑，不碰网络也不读配置。
//
// 现在只有 CLI 用得到，所以**故意不挂进 `lib.rs`**（挂上去 app 侧会多一片
// dead_code，而 CI 是 `-D warnings`）。M2 做界面时把 `render_text` 那一层搬进
// lib 共用，别在界面上另写一遍「一行一条」—— 两处真值迟早会不一样。
#[path = "../chat.rs"]
mod chat;

// 聊天室的取件：游标、@ 识别、闸门、回注编码。**五家共用这一份**，分方言的只有
// 最外面那一步（`chatwatch::encode`）。为什么单独一层见该文件顶部第 1 条。
#[path = "../chatwatch.rs"]
mod chatwatch;

// 聊天室的 @ 识别：CLI 的取件（chatwatch）和 app 的未读计数（rooms）共用这一份，
// 两处各写一套边界规则会长出「智能体觉得被叫了、灯却没亮」那种对不上的错。
#[path = "../mention.rs"]
mod mention;

// 「是不是想敲 X？」的近似匹配。与 lib.rs 同源（`hooks::Preset::parse` 也用它），
// 阈值只有一份 —— CLI 这里用于子命令 / 状态名 / 选项名 / 智能体名四类建议。
#[path = "../suggest.rs"]
mod suggest;

use cli_text::{fill, text as cli_text_for, CliText};
use config::Lang;

/// 这次调用该说哪种语言，**只解析一次**。
///
/// 懒解析 + `OnceLock` 而不是每次现算：`hook` 那条路径上智能体每轮工具调用都会走
/// 一遍，而读 `config.json` 是有代价的 —— 这个值在一次调用里又不会变。
fn t() -> &'static CliText {
    static LANG: std::sync::OnceLock<Lang> = std::sync::OnceLock::new();
    cli_text_for(*LANG.get_or_init(|| config::resolve_lang(&config::load_settings())))
}

const CONNECT_TIMEOUT: Duration = Duration::from_millis(800);
const CALL_TIMEOUT: Duration = Duration::from_millis(1500);
/// `chat wait` 的缺省上限。**必须有默认值**：智能体在工具调用里阻塞，没上限
/// 的话一个没人说话的房间里它会一直挂着，而它没有「取消」这个概念。
const CHAT_WAIT_DEFAULT_MS: u64 = 600_000;
/// `chat wait` 的缺省轮询间隔。1 秒对本机服务够用（一次 `GET` 不到 1ms），
/// 而 `watch` 那 500ms 是为终端里肉眼看着舒服，这里不需要。
const CHAT_WAIT_INTERVAL_MS: u64 = 1_000;

const EXIT_OK: u8 = 0;
const EXIT_ERROR: u8 = 1;
const EXIT_NOT_RUNNING: u8 = 3;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let never_fail = never_fail(&args);
    // 机器可读输出模式要在解析之前判断：参数解析本身失败时（未知选项 / 坏取值）
    // 也得按同一种形状报出去。判据在 `machine_errors`。
    let machine = machine_errors(&args);

    let code = match run(&args) {
        Ok(()) => EXIT_OK,
        Err(failure) => {
            // 空 message = 这是 `run` 传出来的被包命令退出码，不是我们的错误 ——
            // 被包命令自己的输出已经说明了一切，不该再补一句「signalhub: 」
            if !failure.message.is_empty() {
                if machine {
                    // stdout 一行 JSON；stderr 不再重复一遍人话，免得两边拼出两套说法
                    println!("{}", failure.json_line());
                } else {
                    eprintln!("signalhub: {}", failure.message);
                }
            }
            failure.code()
        }
    };

    ExitCode::from(if never_fail { EXIT_OK } else { code })
}

/// 这次调用要不要把任何错误都吞成 0。
///
/// 两个来源：`hook` 模式**天然**这样（上报客户端不该有能力弄坏它监控的对象，所以
/// 从原始参数判断 —— 参数是坏的也成立），以及显式给的 `--never-fail`。
///
/// **`ask` 是唯一的例外，而且必须是例外。** 它的退出码**就是**它的回答：10 是拒绝。
/// 把 10 压成 0，等于把一个「不行」说成「行」—— 那比「弄坏调用方」严重得多。所以
/// 这里按整条命令行里有没有 `ask` 来判，而不是按第一个位置参数：选项可以写在子命令
/// 前面（`signalhub --port 1 ask …`），那种写法也得算。
fn never_fail(args: &[String]) -> bool {
    if args.iter().any(|arg| arg == "ask") {
        return false;
    }
    args.first().is_some_and(|arg| arg == "hook")
        || args.iter().any(|arg| arg == "--never-fail")
}

#[derive(Debug)]
struct Failure {
    message: String,
    /// 稳定的机器可读错误码（snake_case；表在 docs/api.md §3.2）。
    /// `other` 兜底给 `"error"`；参数、连接、服务端等主要路径各有明确的值。
    code: &'static str,
    /// 机器可读输出里的下一步（`hint` 字段）。人读的 message 里通常已有完整句子，
    /// hint 是更短的一条动作；没有下一步时为空。
    hint: Option<&'static str>,
    not_running: bool,
    /// 服务端**明确拒绝**了这次请求（401 / 403）。
    ///
    /// 和「连不上」在结果上是一样的（这条事件没进状态机），但原因不同：
    /// 盘上那对 `port` / `token` 是旧的（app 重启换了端口、或文件被别的东西
    /// 改过）。所以它值得**重读一次再试**，而重试仍被拒就该攒起来 ——
    /// 拒绝发生在处理之前，重放不会重复（issue #37）。
    ///
    /// 超时 / 5xx 刻意**不**算在这里：超时的请求可能已经被处理过，5xx 也可能是
    /// 「部分生效后炸了」，重放会把已经前进的状态倒回去。
    rejected: bool,
    /// 直接给定的退出码，**跳过 message / not_running 那套映射**。
    ///
    /// `run` 用它把被包命令的退出码原样传出去。这时 `message` 是空的：那不是
    /// 「signalhub 出错了」，而是「被包的命令失败了」—— 它自己的输出已经说明了一切，
    /// 我们再补一句只会让人以为是包装器的问题。
    passthrough: Option<u8>,
}

impl Failure {
    fn other(message: impl Into<String>) -> Self {
        Self::coded("error", message)
    }

    /// 带稳定错误码的失败。`code` 必须与 docs/api.md §3.2 的表里某一项一致 ——
    /// 那是给脚本和智能体分支判断用的契约，别随手造一个只出现一次的名字。
    fn coded(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            code,
            hint: None,
            not_running: false,
            rejected: false,
            passthrough: None,
        }
    }

    fn not_running(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            code: "not_running",
            hint: None,
            not_running: true,
            rejected: false,
            passthrough: None,
        }
    }

    /// 认证被拒：请求**确定没被处理**，重读一次端点值得。
    fn rejected(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            code: "unauthorized",
            hint: None,
            not_running: false,
            rejected: true,
            passthrough: None,
        }
    }

    /// 把退出码原样传出去（见字段注释）。
    fn passthrough(code: u8) -> Self {
        Self {
            message: String::new(),
            code: "error",
            hint: None,
            not_running: false,
            rejected: false,
            passthrough: Some(code),
        }
    }

    /// 补一条机器可读的下一步（JSON 的 `hint` 字段）。人读输出不看它。
    fn with_hint(mut self, hint: &'static str) -> Self {
        self.hint = Some(hint);
        self
    }

    /// 失败时 stdout 上的那一行 JSON：`{"ok":false,"code":"…","message":"…"}`，
    /// 有下一步时多一个 `"hint"`。**一行**（不 pretty-print）—— 调用方按行读，
    /// 和 `chat send --json` 的成功形状（`ok / room / seq`）对齐。
    fn json_line(&self) -> String {
        let mut body = json!({
            "ok": false,
            "code": self.code,
            "message": self.message,
        });
        if let Some(hint) = self.hint {
            body["hint"] = json!(hint);
        }
        body.to_string()
    }

    fn code(&self) -> u8 {
        if let Some(code) = self.passthrough {
            return code;
        }
        // 认证被拒和「没跑起来」的后果一样：这条事件没进去，hook 侧该等它补上
        if self.not_running || self.rejected {
            EXIT_NOT_RUNNING
        } else {
            EXIT_ERROR
        }
    }
}

// ---- 参数 ------------------------------------------------------------------

#[derive(Debug, Default)]
struct Flags {
    session: Option<String>,
    agent: Option<String>,
    /// 声明的信号源类型（`agent` / `system` / `custom`）。不传就按 `--agent` 推
    /// （见 `inferred_source`），hook / run 另有自己的缺省。
    source: Option<String>,
    cwd: Option<String>,
    /// 归属的组。不传就是 `default` —— 单组用户完全不用管这个字段。
    group: Option<String>,
    message: Option<String>,
    ttl_ms: Option<u64>,
    json: bool,
    /// `discover` 专用：扫哪个目录，默认主目录。
    discover_root: Option<String>,
    dry_run: bool,
    /// `install hooks`：用 **HTTP 方式**接入（不需要命令；Claude Code 与 CSC）。
    http: bool,
    /// `install hooks --approve`：装「从灯上审批」（C3）。**隐含 `--http`** ——
    /// 审批就是 HTTP hook 回一个决定，没有别的形态。
    approve: bool,
    port: Option<u16>,
    /// watch 专用
    interval_ms: Option<u64>,
    until: Option<String>,
    timeout_ms: Option<u64>,
    /// `--` 之后**原样收下**的命令（`run` 用）。
    ///
    /// 单独存一个字段而不是塞进 positional：那样 `signalhub run foo -- bar` 里
    /// 的 `foo` 会和被包的命令混在一起，分不出哪个是哪个。`--` 的语义就是
    /// 「这之后不是我的参数了」，那就该有个地方把它原封不动放着。
    command: Vec<String>,
    /// `add-agent` 专用：往 `agents.json` 里写一条自定义预设。
    add_id: Option<String>,
    add_name: Option<String>,
    add_family: Option<String>,
    add_config: Option<String>,
    add_marker: Option<String>,
    add_command: Option<String>,
    /// 同 id 已存在且内容不同时才允许覆盖（默认拒绝）
    replace: bool,
    /// `ask`：从 stdin 读智能体的 hook payload（命令式审批就是它的 hook 命令）。
    stdin: bool,
    /// `ask`：这次调用是什么工具。缺省 `ask`。
    ask_tool: Option<String>,
    /// `ask`：要问用户的那一行。没有 `--stdin` 时必填。
    ask_detail: Option<String>,
    /// `ask`：牌上的短词。缺省从 detail 里取第一个实词。
    ask_target: Option<String>,
    /// `ask`：危险分类的键，只用来强调，不影响能不能放行。
    ask_danger: Option<String>,
    /// `chat`：哪个房间。
    room: Option<String>,
    /// `chat`：我在房间里的名字（`--as`）。`send` 必填，`read/wait` 只用于
    /// 注入块里那句「你是 X」。
    chat_as: Option<String>,
    /// `chat read/wait`：只要比这个游标新的。
    after: Option<u64>,
    /// `chat read`：这一页最多几条。
    limit: Option<usize>,
    /// `chat`：留言服务地址 / 令牌。缺省读设置里的 Call Me —— 房间就挂在那个
    /// 服务上，不另起端口。给了是为了在服务器上或测试里指向别处。
    chat_url: Option<String>,
    chat_token: Option<String>,
    /// `ask` / `chat` 共用的方言开关：`ask` 认 `claude` / `json` / `text`，
    /// `chat` 认 `text` / `prompt` / `json` —— 取值各自由子命令校验。
    /// 合成一个字段是因为 `--format` 只有一种写法，两个字段会让「用户给的值
    /// 进了哪个」变得要靠猜。
    format: Option<String>,
}

fn take_value(args: &[String], index: &mut usize, name: &str) -> Result<String, Failure> {
    *index += 1;
    args.get(*index)
        .cloned()
        .ok_or_else(|| Failure::coded("missing_value", fill(t().missing_value, &[name])))
}

impl Flags {
    /// 把 `--x` 选项收进 Flags，其余位置参数原样返回。
    fn parse(args: &[String]) -> Result<(Self, Vec<String>), Failure> {
        let mut flags = Self::default();
        let mut positional = Vec::new();
        let mut index = 0;

        while index < args.len() {
            let arg = args[index].as_str();
            match arg {
                "--session" => flags.session = Some(take_value(args, &mut index, "--session")?),
                "--agent" => flags.agent = Some(take_value(args, &mut index, "--agent")?),
                "--source" => {
                    let raw = take_value(args, &mut index, "--source")?;
                    flags.source = Some(parse_source(&raw)?);
                }
                "--cwd" => flags.cwd = Some(take_value(args, &mut index, "--cwd")?),
                "--group" => flags.group = Some(take_value(args, &mut index, "--group")?),
                "--message" => flags.message = Some(take_value(args, &mut index, "--message")?),
                "--ttl" => {
                    let raw = take_value(args, &mut index, "--ttl")?;
                    flags.ttl_ms = Some(parse_ttl(&raw)?);
                }
                "--port" => {
                    let raw = take_value(args, &mut index, "--port")?;
                    flags.port = Some(raw.parse().map_err(|_| {
                        Failure::coded(
                            "invalid_argument",
                            fill(t().port_not_number, &[&format!("{raw:?}")]),
                        )
                    })?);
                }
                "--json" => flags.json = true,
                "--root" => flags.discover_root = Some(take_value(args, &mut index, "--root")?),
                "--dry-run" => flags.dry_run = true,
                "--http" => flags.http = true,
                "--approve" => {
                    flags.approve = true;
                    flags.http = true;
                }
                "--interval" => {
                    let raw = take_value(args, &mut index, "--interval")?;
                    flags.interval_ms = Some(parse_ttl(&raw)?);
                }
                "--timeout" => {
                    let raw = take_value(args, &mut index, "--timeout")?;
                    flags.timeout_ms = Some(parse_ttl(&raw)?);
                }
                "--until" => flags.until = Some(take_value(args, &mut index, "--until")?),
                // add-agent 的选项。名字刻意和 agents.json 的字段名一一对应 ——
                // 提示词里让智能体填的就是这几个，多一层别名只会多一处要记的映射。
                "--id" => flags.add_id = Some(take_value(args, &mut index, "--id")?),
                "--name" => flags.add_name = Some(take_value(args, &mut index, "--name")?),
                "--family" => flags.add_family = Some(take_value(args, &mut index, "--family")?),
                "--config" => flags.add_config = Some(take_value(args, &mut index, "--config")?),
                "--marker" => flags.add_marker = Some(take_value(args, &mut index, "--marker")?),
                "--command" => {
                    flags.add_command = Some(take_value(args, &mut index, "--command")?)
                }
                "--replace" => flags.replace = true,
                "--stdin" => flags.stdin = true,
                "--tool" => flags.ask_tool = Some(take_value(args, &mut index, "--tool")?),
                "--detail" => flags.ask_detail = Some(take_value(args, &mut index, "--detail")?),
                "--target" => flags.ask_target = Some(take_value(args, &mut index, "--target")?),
                "--danger" => flags.ask_danger = Some(take_value(args, &mut index, "--danger")?),
                "--format" => flags.format = Some(take_value(args, &mut index, "--format")?),
                "--room" => flags.room = Some(take_value(args, &mut index, "--room")?),
                "--as" => flags.chat_as = Some(take_value(args, &mut index, "--as")?),
                "--after" => {
                    let raw = take_value(args, &mut index, "--after")?;
                    flags.after = Some(raw.trim().parse().map_err(|_| {
                        Failure::coded(
                            "invalid_argument",
                            fill(t().bad_number, &[&format!("--after {raw:?}")]),
                        )
                    })?);
                }
                "--limit" => {
                    let raw = take_value(args, &mut index, "--limit")?;
                    flags.limit = Some(raw.trim().parse().map_err(|_| {
                        Failure::coded(
                            "invalid_argument",
                            fill(t().bad_number, &[&format!("--limit {raw:?}")]),
                        )
                    })?);
                }
                "--chat-url" => {
                    flags.chat_url = Some(take_value(args, &mut index, "--chat-url")?)
                }
                "--chat-token" => {
                    flags.chat_token = Some(take_value(args, &mut index, "--chat-token")?)
                }
                "--never-fail" => {} // main 已经从原始参数里处理过了
                // `--` 之后**原样收下、不再解析** —— `run` 用它把命令和我们的选项
                // 分开。**这条必须在下面那个兜底分支之前**：`--` 自己也以 `--` 开头，
                // 落到兜底里会被当成「未知选项 --」。
                "--" => {
                    flags.command = args[index + 1..].to_vec();
                    break;
                }
                other if other.starts_with("--") => {
                    return Err(unknown_option(other));
                }
                other => positional.push(other.to_string()),
            }
            index += 1;
        }

        Ok((flags, positional))
    }
}

/// 接受 `30s` / `5m` / `1h` / `250ms` / 裸数字（按秒）。
fn parse_ttl(raw: &str) -> Result<u64, Failure> {
    let raw = raw.trim();
    // "ms" 必须在 "s" 之前判断，否则 "30ms" 会被剥成 "30m" 然后解析失败
    let (digits, per_unit) = if let Some(rest) = raw.strip_suffix("ms") {
        (rest, 1u64)
    } else if let Some(rest) = raw.strip_suffix('s') {
        (rest, 1_000)
    } else if let Some(rest) = raw.strip_suffix('m') {
        (rest, 60_000)
    } else if let Some(rest) = raw.strip_suffix('h') {
        (rest, 3_600_000)
    } else {
        (raw, 1_000)
    };

    let value: u64 = digits
        .trim()
        .parse()
        .map_err(|_| {
            Failure::coded("invalid_argument", fill(t().bad_duration, &[&format!("{raw:?}")]))
        })?;
    value.checked_mul(per_unit).ok_or_else(|| {
        Failure::coded("invalid_argument", fill(t().duration_too_big, &[&format!("{raw:?}")]))
    })
}

/// 子命令名单，给「是不是想敲 X」当候选。多一个 / 少一个是文案问题，
/// 不影响分派 —— 分派只看上面 `match` 的臂。
const COMMAND_NAMES: &[&str] = &[
    "hook",
    "status",
    "watch",
    "run",
    "ask",
    "chat",
    "clear",
    "monitor",
    "on",
    "off",
    "install",
    "uninstall",
    "diagnose",
    "discover",
    "add-agent",
];

/// 全部长选项：(名字, 是否带取值)。
///
/// 和 `Flags::parse` 的 match 臂必须同步（加选项时两边都改）。它服务于三件
/// 「正式解析之前」就要知道的事：未知选项的近似建议候选、`--help` 该打印哪一条
/// 子命令帮助、以及失败时要不要输出 JSON 信封（`machine_errors`）。放在一张表里，
/// 免得三处各抄一份名单、然后某天只改了一处。
const LONG_OPTIONS: &[(&str, bool)] = &[
    ("--session", true),
    ("--agent", true),
    ("--source", true),
    ("--cwd", true),
    ("--group", true),
    ("--message", true),
    ("--ttl", true),
    ("--port", true),
    ("--json", false),
    ("--root", true),
    ("--dry-run", false),
    ("--http", false),
    ("--approve", false),
    ("--interval", true),
    ("--timeout", true),
    ("--until", true),
    ("--id", true),
    ("--name", true),
    ("--family", true),
    ("--config", true),
    ("--marker", true),
    ("--command", true),
    ("--replace", false),
    ("--stdin", false),
    ("--tool", true),
    ("--detail", true),
    ("--target", true),
    ("--danger", true),
    ("--format", true),
    ("--room", true),
    ("--as", true),
    ("--after", true),
    ("--limit", true),
    ("--chat-url", true),
    ("--chat-token", true),
    ("--never-fail", false),
    ("--help", false),
    ("--version", false),
];

/// 在正式解析之前从原始参数里扫出来的东西。
#[derive(Debug, Default)]
struct Scan<'a> {
    /// 第一个位置参数（子命令或状态名）
    command: Option<&'a str>,
    /// 第二个位置参数（chat 的 send/read/wait、install 的 hooks/approve……）
    subcommand: Option<&'a str>,
    json_flag: bool,
    format_json: bool,
}

/// 像 `Flags::parse` 那样走一遍参数，但**遇到坏参数不报错**，只回答「这条命令是
/// 什么、要不要 JSON」。`--` 之后不是我们的参数，停。
fn scan_args(args: &[String]) -> Scan<'_> {
    let mut positional: Vec<&str> = Vec::new();
    let mut json_flag = false;
    let mut format_json = false;
    let mut index = 0;
    while index < args.len() {
        let arg = args[index].as_str();
        if arg == "--" {
            break;
        }
        let Some(&(_, takes_value)) = LONG_OPTIONS.iter().find(|(name, _)| *name == arg) else {
            // 未知的 --xxx 或单横线词（-h / -V）：当不了命令名，跳过（parse 会去报错）
            if !arg.starts_with('-') {
                positional.push(arg);
            }
            index += 1;
            continue;
        };
        if arg == "--json" {
            json_flag = true;
        } else if arg == "--format"
            && args.get(index + 1).is_some_and(|value| value.trim() == "json")
        {
            format_json = true;
        }
        if takes_value {
            index += 1; // 跳过取值，哪怕它长得像命令
        }
        index += 1;
    }
    Scan {
        command: positional.first().copied(),
        subcommand: positional.get(1).copied(),
        json_flag,
        format_json,
    }
}

/// 这次调用失败时要不要输出机器可读的 `{"ok":false,...}`（stdout 一行）。
///
/// 只有在**成功时本来就会输出 JSON** 的路径上才成立，否则等于把错误信封塞给
/// 不认识它的调用方：
/// - `status` / `watch` / `discover`：带 `--json`
/// - `chat send`：带 `--json` 或 `--format json`
/// - `chat read` / `chat wait`：带 `--format json`（`--json` 对它们不生效）
///
/// `ask` / `hook` 有各自的 stdout 协议（hook 的 stdout 更不能多一个字节），
/// `run` 要透传被包命令的输出 —— 一律不套信封。
fn machine_errors(args: &[String]) -> bool {
    let scan = scan_args(args);
    match scan.command {
        Some("status" | "watch" | "discover") => scan.json_flag,
        Some("chat") => match scan.subcommand {
            Some("read" | "wait") => scan.format_json,
            _ => scan.json_flag || scan.format_json,
        },
        _ => false,
    }
}

/// 可上报的状态名，用来给报错列候选。**不在这里另起一份名单**：过一遍
/// `WATCHABLE_STATES`（和 `--help` 同一个顺序），只留共享的 `state::Signal::parse`
/// 认的那几个 —— `stale` / `offline` 这类派生状态被自动滤掉，服务端加状态时也跟上。
fn reportable_states() -> Vec<&'static str> {
    WATCHABLE_STATES
        .iter()
        .copied()
        .filter(|name| state::Signal::parse(name).is_ok())
        .collect()
}

/// 在子命令与状态名里找一个最接近的候选。阈值在 `suggest::nearest`（共用一份）：
/// 距离超过 2、或达到词长一半就不猜 —— 胡乱指一个比不指更让人困惑。
fn suggest_word(word: &str) -> Option<&'static str> {
    suggest::nearest(
        word,
        COMMAND_NAMES
            .iter()
            .copied()
            .chain(state::Signal::ALL_NAMES.iter().copied()),
    )
}

/// 未知 `--选项` 的报错：先给原话，有近似候选时补一句「是不是想敲 X」。
///
/// 比的是**去掉前导 `--` 的词干**：连前缀一起比的话，6 个字符里 2 个固定相同会
/// 把阈值撑松，`--nope` 就会被指去 `--name`。命中后再把 `--` 补回去展示。
fn unknown_option(word: &str) -> Failure {
    let base = fill(t().unknown_option, &[word]);
    let stem = word.trim_start_matches('-');
    let hit = suggest::nearest(
        stem,
        LONG_OPTIONS.iter().map(|(name, _)| name.trim_start_matches('-')),
    );
    let message = match hit {
        Some(hit) => {
            let quoted = format!("--{hit}");
            format!("{base}{}", fill(t().did_you_mean, &[&format!("{quoted:?}")]))
        }
        None => base,
    };
    Failure::coded("unknown_option", message)
}

/// 首位置参数既不在子命令表里、也不是可上报的状态名时，本地给出的报错。
///
/// 分两种情况：`stale` / `offline` 名字是对的、只是不能声称（派生状态）；
/// 其余的列可上报状态、并在有近似候选时补一句「是不是想敲 X」。
fn unknown_positional(word: &str) -> Failure {
    let key = word.trim().to_ascii_lowercase().replace('-', "_");
    let states = reportable_states().join(" ");
    let quoted = format!("{key:?}");
    if state::Signal::is_known_name(&key) {
        return Failure::coded("derived_state", fill(t().derived_state, &[&quoted, &states]));
    }
    let base = fill(t().unknown_command, &[&format!("{word:?}"), &states]);
    let message = match suggest_word(&key) {
        Some(hit) => format!("{base}{}", fill(t().did_you_mean, &[&format!("{hit:?}")])),
        None => base,
    };
    Failure::coded("unknown_command", message)
}

fn run(args: &[String]) -> Result<(), Failure> {
    // 用户把 --help 写进 hook 命令里是个真实的手滑，而 hook 的 stdout 一个字
    // 都不能有，所以这种情况下帮助信息改走 stderr。`ask` 同理：它也可能被装成
    // 一条 hook（`--format claude` 时 stdout 必须是那条 JSON）。
    let scan = scan_args(args);
    let stdout_is_machine = matches!(scan.command, Some("hook" | "ask"));

    if args.is_empty() || args.iter().any(|arg| arg == "-h" || arg == "--help") {
        // `signalhub chat --help` / `signalhub chat send --help` 只打印这一条
        // 子命令的简短帮助（选项写在子命令前也认）；没有对应主题时退回完整帮助。
        let body = scan
            .command
            .and_then(scoped_help)
            .unwrap_or_else(help);
        if stdout_is_machine {
            eprint!("{}", body);
        } else {
            print!("{}", body);
        }
        return Ok(());
    }
    if args.iter().any(|arg| arg == "-V" || arg == "--version") {
        println!("signalhub {}", env!("CARGO_PKG_VERSION"));
        return Ok(());
    }

    // 一次性解析全部参数，再从位置参数里取子命令。这样选项写在子命令前后都成立：
    // `signalhub --port 1 status` 与 `signalhub status --port 1` 等价。
    // 直接拿 args[0] 当子命令会漏掉前者。
    let (flags, positional) = Flags::parse(args)?;
    let (command, rest) = positional
        .split_first()
        .ok_or_else(|| Failure::coded("missing_command", t().no_command))?;

    match command.as_str() {
        "hook" => {
            let agent = rest.first().ok_or_else(|| {
                Failure::coded("missing_argument", t().hook_needs_agent)
            })?;
            hook(agent, &flags)
        }
        "status" => status(&flags),
        "watch" => watch(&flags),
        "run" => run_command(&flags),
        "ask" => ask(&flags),
        "chat" => match rest.first().map(String::as_str) {
            Some("send") => chat_send(&rest[1..], &flags),
            Some("read") => chat_read(&flags),
            Some("wait") => chat_wait(&flags),
            other => Err(Failure::coded(
                "invalid_argument",
                fill(t().chat_needs_sub, &[other.unwrap_or(t().nothing)]),
            )),
        },
        "clear" => clear(&flags),
        "monitor" => match rest.first().map(String::as_str) {
            Some("on") => monitor(true, &flags),
            Some("off") => monitor(false, &flags),
            // 没给值时别把 `None` 打给用户看 —— 那是 Rust 的 Debug 输出
            other => Err(Failure::coded(
                "invalid_argument",
                fill(t().monitor_needs_on_off, &[other.unwrap_or(t().nothing)]),
            )),
        },
        // signalhub on / off 是 monitor 的简写
        "on" => monitor(true, &flags),
        "off" => monitor(false, &flags),
        "install" => match rest.first().map(String::as_str) {
            Some("hooks") => install_hooks(required_agent(rest, "install hooks")?, &flags),
            Some("approve") => install_approve(required_agent(rest, "install approve")?, &flags),
            other => Err(Failure::coded(
                "invalid_argument",
                fill(t().only_hooks, &["install", other.unwrap_or(t().nothing)]),
            )),
        },
        "uninstall" => match rest.first().map(String::as_str) {
            Some("hooks") => uninstall_hooks(required_agent(rest, "uninstall hooks")?, &flags),
            other => Err(Failure::coded(
                "invalid_argument",
                fill(t().only_hooks, &["uninstall", other.unwrap_or(t().nothing)]),
            )),
        },
        // `rest` 是**子命令之后**的位置参数，所以 `diagnose opencode` 里智能体在
        // `rest[0]`（不像 `install hooks <agent>` 那样在第 1 位）
        "diagnose" => run_diagnose(rest.first().map(String::as_str)),
        "discover" => run_discover(&flags),
        "add-agent" => add_agent(&flags),
        state => {
            if !rest.is_empty() {
                return Err(Failure::coded(
                    "unexpected_argument",
                    fill(t().too_many_args, &[&rest.join(" ")]),
                ));
            }
            // 认不认识，判据共用 `state::Signal::parse`（别名表仍然只有它一份）；
            // 不认识的多半是打错的子命令或打错的状态名，本地报错比服务端的 400 好读。
            if state::Signal::parse(state).is_err() {
                return Err(unknown_positional(state));
            }
            report(state, &flags)
        }
    }
}

// ---- HTTP ------------------------------------------------------------------

/// 连本机的明文请求，所以关掉 ureq 的默认 TLS 特性就够了。
fn client() -> ureq::Agent {
    client_with(CALL_TIMEOUT)
}

/// 取件专用的客户端：**连接超时压到 250ms**。
///
/// 取件挂在 `Stop` / `UserPromptSubmit` / `PostToolUse` 上 —— 那是智能体每一次收工、
/// 每一次提交、每一次工具调用都要走的路。服务在本机时 250ms 富余两个数量级；
/// 而它没起的时候，`CALL_TIMEOUT` 那 1.5 秒 / `CONNECT_TIMEOUT` 那 800ms 会加在
/// **每个工具调用**前面，人会觉得整个工具都变慢了，且找不到原因。
fn client_quick() -> ureq::Agent {
    let config = ureq::Agent::config_builder()
        // 和 `client_with` 同一个理由：状态码自己判
        .http_status_as_error(false)
        .timeout_connect(Some(Duration::from_millis(250)))
        .timeout_per_call(Some(Duration::from_millis(600)))
        .build();
    ureq::Agent::new_with_config(config)
}

/// 自定义超时的版本 —— `ask` 要等用户点，最长 45 秒，`CALL_TIMEOUT` 那 1.5 秒
/// 是给上报用的。其他参数一模一样：状态码自己判（要拿服务端的 `{"error":…}`）。
fn client_with(timeout: Duration) -> ureq::Agent {
    let config = ureq::Agent::config_builder()
        // 自己判状态码：默认行为会把 4xx/5xx 变成错误，那样就拿不到
        // 服务端返回的 {"error": "..."} 文本了
        .http_status_as_error(false)
        .timeout_connect(Some(CONNECT_TIMEOUT))
        .timeout_per_call(Some(timeout))
        .build();
    ureq::Agent::new_with_config(config)
}

struct Endpoint {
    base: String,
    token: String,
}

impl Endpoint {
    fn discover(flags: &Flags) -> Result<Self, Failure> {
        let port = match flags.port {
            Some(port) => port,
            None => config::read_port().map_err(|err| match err.kind() {
                std::io::ErrorKind::NotFound => Failure::not_running(fill(
                    t().no_port_file,
                    &[t().app_not_running],
                ))
                .with_hint(t().hint_start_app),
                _ => Failure::coded("io_error", fill(t().read_port_failed, &[&err.to_string()])),
            })?,
        };

        let token = config::read_token().map_err(|err| match err.kind() {
            std::io::ErrorKind::NotFound => Failure::not_running(fill(
                t().no_token_file,
                &[t().app_not_running],
            ))
            .with_hint(t().hint_start_app),
            _ => Failure::coded("io_error", fill(t().read_token_failed, &[&err.to_string()])),
        })?;

        Ok(Self { base: format!("http://127.0.0.1:{port}/v1"), token })
    }

    fn url(&self, path: &str) -> String {
        format!("{}{path}", self.base)
    }

    fn auth(&self) -> String {
        format!("Bearer {}", self.token)
    }
}

fn classify(err: ureq::Error) -> Failure {
    match err {
        ureq::Error::Io(ref io) if io.kind() == std::io::ErrorKind::ConnectionRefused => {
            Failure::not_running(t().not_running_next).with_hint(t().hint_start_app)
        }
        ureq::Error::ConnectionFailed => {
            Failure::not_running(t().not_running_next).with_hint(t().hint_start_app)
        }
        ureq::Error::Timeout(_) => Failure::coded("timeout", t().request_timeout),
        other => Failure::coded("unreachable", fill(t().request_failed, &[&other.to_string()])),
    }
}

/// 读响应体并返回 (状态码, 文本)。
macro_rules! read_response {
    ($result:expr) => {{
        let mut response = $result.map_err(classify)?;
        let status = response.status().as_u16();
        let text = response
            .body_mut()
            .read_to_string()
            .map_err(|err| {
                Failure::coded("io_error", fill(t().read_response_failed, &[&err.to_string()]))
            })?;
        (status, text)
    }};
}

/// 服务端非 2xx 时优先把它返回的 `{"error": ...}` 文本抛出来，
/// 只报一个状态码对排查毫无帮助。
fn expect_success(status: u16, body: &str) -> Result<Value, Failure> {
    let parsed = serde_json::from_str::<Value>(body).unwrap_or(Value::Null);
    if (200..300).contains(&status) {
        return Ok(parsed);
    }
    let detail = parsed["error"]
        .as_str()
        .map(str::to_string)
        .unwrap_or_else(|| body.trim().to_string());
    let message = fill(t().server_error, &[&status.to_string(), &detail]);
    // 401 / 403 是**处理之前**就拒了：盘上的 port/token 那一对多半是旧的。
    // 其余非 2xx 不当作「确定没进去」—— 见 `Failure::rejected` 的注释。
    Err(match status {
        401 | 403 => Failure::rejected(message).with_hint(t().hint_restart_auth),
        _ => Failure::coded("server_error", message),
    })
}

// ---- 子命令 ----------------------------------------------------------------

/// 把命令行上**真的给了值**的选项补进上报体。`report` 和 `hook` 共用。
///
/// 键名必须与 `state.rs` 的 `Report` 字段逐字一致：服务端**没有**
/// `deny_unknown_fields`，拼错一个键不会报错、只会被静默丢掉。多分组此前正是
/// 栽在这上面 —— `Report.group` 一直在、服务端也一直认，CLI 侧却从来没填过
/// 这个字段，于是所有 hook 和 CLI 用户报的状态全落进 `default`，
/// README 当招牌的多分组只剩手写 curl 能用。
fn apply_flag_extras(body: &mut Value, flags: &Flags) {
    if let Some(value) = &flags.session {
        body["session"] = json!(value);
    }
    if let Some(value) = &flags.agent {
        body["agent"] = json!(value);
    }
    if let Some(value) = &flags.source {
        body["source"] = json!(value);
    }
    if let Some(value) = &flags.cwd {
        body["cwd"] = json!(value);
    }
    if let Some(value) = &flags.group {
        body["group"] = json!(value);
    }
    if let Some(value) = &flags.message {
        body["message"] = json!(value);
    }
    if let Some(value) = flags.ttl_ms {
        body["ttl_ms"] = json!(value);
    }
}

/// 把上报方进程号补进请求体（有就补）。
///
/// **为什么走环境变量、不走命令行选项**：装进别人配置里的命令可能由**旧版本**
/// 的 CLI 执行（用户把 CLI 拷贝到 PATH 而没有跟着应用一起升级）。旧 CLI 不认识
/// 新选项，会把整条 hook 当成错误 —— 上报直接断掉；而环境变量它根本不看，最坏
/// 也只是退回「沉默」那条老路。插件式接入同理（见 `hooks.rs` 的模板）。
fn apply_env_pid(body: &mut Value) {
    if let Some(pid) = env_pid() {
        body["pid"] = json!(pid);
    }
}

fn env_pid() -> Option<u32> {
    parse_pid(&std::env::var("SIGNALHUB_PID").ok()?)
}

/// `hook` 路径用的进程号：**先信显式给进来的，再让 Windows 自己找**。
///
/// 插件式接入（`process.pid`）、Unix 命令式（`$PPID`）、`signalhub run` 都已经
/// 把 pid 放进 `SIGNALHUB_PID`，那是最准的，不许被后面的推断覆盖。
/// 只有它没给时，Windows 命令式才由 CLI 沿父进程链找（见 `win_pid.rs`）；
/// 找不到就返回 `None`，回落「工具开始时给 30 分钟」那条兜底 —— 最坏和以前一样。
///
/// `report` 子命令刻意**不走这里**：那是人手写的一条上报，凭空猜一个 pid 会把
/// 别人的会话按「进程没了」删掉。它仍然只用 `apply_env_pid`。
fn hook_pid() -> Option<u32> {
    if let Some(pid) = env_pid() {
        return Some(pid);
    }
    #[cfg(windows)]
    {
        win_pid::current_agent_pid()
    }
    #[cfg(not(windows))]
    {
        None
    }
}

/// 只认正整数。没被 shell 展开的 `$PPID`、0、空串都算「没给」。
fn parse_pid(raw: &str) -> Option<u32> {
    raw.trim().parse().ok().filter(|pid: &u32| *pid > 0)
}

/// `--source` 只认三个值。
///
/// **在这里就报错**，而不是留给服务端：服务端不做校验（认不出来的类别会被界面归到
/// 「自定义」），打错一个字不会有任何提示 —— 那正是「我明明声明了 system，怎么跑到
/// 自定义里去了」的来源。
fn parse_source(raw: &str) -> Result<String, Failure> {
    let value = raw.trim().to_ascii_lowercase();
    match value.as_str() {
        "agent" | "system" | "custom" => Ok(value),
        other => Err(Failure::coded(
            "invalid_argument",
            fill(t().unknown_source, &[&format!("{other:?}")]),
        )),
    }
}

/// 没声明 `--source` 时按名字推。**这是推断，所以它只是缺省值**：`--source` 永远优先。
///
/// 推的是「这个名字是不是我们那 11 家」：是就按智能体算，否则按自定义算。手写
/// `signalhub report` 的两种常见情形（给某家没有一键接入的智能体补一条上报 / 自己的
/// 脚本报进度）正好被这条规则分开，而分错的后果只是「接入」页里那一行落在别的组，
/// 补一句 `--source` 就能改。
fn inferred_source(agent: Option<&str>) -> &'static str {
    match agent.map(|name| hooks::Agent::parse(name).is_ok()) {
        Some(true) => "agent",
        _ => "custom",
    }
}

fn report(state: &str, flags: &Flags) -> Result<(), Failure> {
    let endpoint = Endpoint::discover(flags)?;

    let mut body = json!({ "state": state });
    apply_flag_extras(&mut body, flags);
    if body.get("source").is_none() {
        body["source"] = json!(inferred_source(flags.agent.as_deref()));
    }
    apply_env_pid(&mut body);

    let (status, text) = read_response!(client()
        .post(&endpoint.url("/state"))
        .header("Authorization", &endpoint.auth())
        .header("Content-Type", "application/json")
        .send(body.to_string()));
    let parsed = expect_success(status, &text)?;

    println!(
        "{}",
        fill(
            t().report_ok,
            &[
                state,
                parsed["aggregate"].as_str().unwrap_or("?"),
                &parsed["sessions"].as_u64().unwrap_or(0).to_string(),
                if parsed["changed"].as_bool().unwrap_or(false) { "" } else { t().no_change },
            ]
        )
    );
    Ok(())
}

// ---- 从灯上审批（ask） -----------------------------------------------------

/// 服务端等一个决定的截止时间是 45 秒（`approvals::WAIT`）。这里必须比它长：
/// 短了就是我们这边先超时、灯上那条还挂着，而用户点它什么也不会发生。
const ASK_TIMEOUT: Duration = Duration::from_secs(50);

/// text 格式下「用户拒绝」的退出码。**和 1 分开**：拒绝是一个有效的答案，
/// 不是工具链出错了 —— 智能体读退出码时这两件事必须分得开。
const EXIT_DENIED: u8 = 10;
/// text 格式下「没有拿到决定」：没人点、超时、开关关着。
const EXIT_NO_ANSWER: u8 = 11;

/// `danger` 的合法键，给报错文案用。真正的判定在 `hookmap::danger_key`。
const DANGER_KEYS: &str = "delete / force-push / rewrite / sql / pipe-shell / disk / privilege / permissions";

/// `ask` 的回答用哪种方言。
#[derive(Clone, Copy, PartialEq, Eq)]
enum AskFormat {
    /// Claude Code 的 hook 应答（唯一有文档可循的形状）。
    Claude,
    /// 中立的 `{"decision":…}`，让别家自己翻。
    Json,
    /// 给人（和「动手前问一声」的智能体）看的一行 + 退出码。
    Text,
}

impl AskFormat {
    fn parse(raw: Option<&str>) -> Result<Self, Failure> {
        match raw {
            None | Some("text") => Ok(Self::Text),
            Some("claude") => Ok(Self::Claude),
            Some("json") => Ok(Self::Json),
            // 拼错了**当场报错**：静默退回 text 会让装成 hook 的那条命令打印人话，
            // 而对方的 stdout 解析器只会把会话弄坏。
            Some(other) => Err(Failure::coded(
                "invalid_argument",
                fill(t().ask_bad_format, &[other]),
            )),
        }
    }

    /// stdout 是给机器读的（JSON）。这种模式下**任何时候都不许弄坏对方的智能体**：
    /// 失败也回 `{}`、退出 0，原因写 stderr。
    fn machine(self) -> bool {
        !matches!(self, Self::Text)
    }
}

/// `signalhub ask` —— 阻塞地问用户一句，灯上点允许 / 拒绝。
///
/// 两种用法，区别是「绕不绕得过去」：
///
/// - `--stdin --format claude`：装进智能体的 hook 里，stdout 就是它的决定。
///   **强闸门**，它绕不过去。
/// - `--detail "…"`：直接说「我要做这件事，你点一下」，退出码就是答案。
///   任何能跑 shell 的都能用，但它靠对方自觉 —— **不是闸门**，文档与提示词都写明了。
fn ask(flags: &Flags) -> Result<(), Failure> {
    let format = AskFormat::parse(flags.format.as_deref())?;
    let agent = flags.agent.clone().unwrap_or_else(|| "ask".to_string());

    let body = match ask_body(flags, &agent) {
        Ok(Some(body)) => body,
        // 合法，但不是「它本来就要问你」的那一刻。机器格式按对方的「没有决定」回
        // `{}`；text 格式要说清为什么没问（否则人只会看到一句「没人答」）。
        Ok(None) => {
            return match format {
                AskFormat::Text => Err(Failure::other(t().ask_not_permission)),
                AskFormat::Claude | AskFormat::Json => {
                    finish(format, approve_output::Outcome::NoAnswer)
                }
            }
        }
        Err(failure) => return ask_failure(format, failure),
    };

    let endpoint = match Endpoint::discover(flags) {
        Ok(endpoint) => endpoint,
        Err(failure) => return ask_failure(format, failure),
    };
    let timeout = flags
        .timeout_ms
        .map(Duration::from_millis)
        .unwrap_or(ASK_TIMEOUT);

    let response = client_with(timeout)
        .post(&endpoint.url(&format!(
            "/approve/{}",
            encode_path_segment(&agent)
        )))
        .header("Authorization", &endpoint.auth())
        .header("Content-Type", "application/json")
        .send(body.to_string());

    let (status, text) = match response {
        Ok(mut response) => {
            let status = response.status().as_u16();
            match response.body_mut().read_to_string() {
                Ok(text) => (status, text),
                Err(err) => {
                    return ask_failure(
                        format,
                        Failure::coded(
                            "io_error",
                            fill(t().read_response_failed, &[&err.to_string()]),
                        ),
                    )
                }
            }
        }
        Err(err) => return ask_failure(format, classify(err)),
    };
    let parsed = match expect_success(status, &text) {
        Ok(parsed) => parsed,
        Err(failure) => return ask_failure(format, failure),
    };

    let outcome = match parsed["decision"].as_str() {
        Some("allow") => approve_output::Outcome::Allow,
        Some("deny") => approve_output::Outcome::Deny(
            parsed["message"]
                .as_str()
                .unwrap_or(t().ask_denied_fallback),
        ),
        _ => approve_output::Outcome::NoAnswer,
    };
    finish(format, outcome)
}

/// 从**对方那条 hook payload** 凑出我们的审批请求体（`ask --stdin` 走这条）。
///
/// `None` = 这一条不该问，不是 `PermissionRequest`。
///
/// **为什么单独成函数**：`ask --stdin` 要读进程的 stdin，单元测试没法喂它；
/// 而这一段逻辑（事件名闸门 / 工具名 / 摘要 / 危险分类 / 标题）恰恰是最该测的。
fn ask_body_from(payload: &Value, agent: &str) -> Option<Value> {
    // 只认「它本来就要问你」的那一刻。`PreToolUse` 之类一律不拦 ——
    // 那是替用户做决定，不是把确认框搬个地方。
    if let Some(event) = event_name(payload)
        && event != "PermissionRequest"
    {
        return None;
    }
    let tool = ["tool_name", "toolName", "tool"]
        .iter()
        .find_map(|key| payload[*key].as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    let input_value = ["tool_input", "toolInput", "arguments"]
        .iter()
        .find_map(|key| payload.get(*key))
        .cloned()
        .unwrap_or(Value::Null);
    let cwd = cwd_of(payload);
    let (detail, truncated) = hookmap::approval_detail(&tool, &input_value, cwd.as_deref());
    let mut body = json!({
        "session": session_id(payload).unwrap_or_else(|| format!("ask-{agent}")),
        "tool": if tool.is_empty() { "ask".to_string() } else { tool.clone() },
        "detail": detail,
        "truncated": truncated,
    });
    if let Some(target) = tool_target(&input_value) {
        body["target"] = json!(target);
    }
    if let Some(danger) = hookmap::danger(&tool, &input_value) {
        body["danger"] = json!(danger);
    }
    if let Some(cwd) = cwd {
        body["cwd"] = json!(cwd);
    }
    // 会话标题和 `hook_body` 走同一条路：审批**常常是这个会话的第一个事件**
    // （Claude Code 一启动就问「能不能跑这条」很正常），服务端那时没有任何历史
    // 上报可以沿用名字。按会话分组时牌名就是标题，缺了它，同一个项目开三个窗口
    // 就是三块一模一样的「SignalHub · claude-code」。
    // 读不到 transcript 的（别家 / 文件还没落盘）就不写这个键，服务端会沿用。
    if let Some(title) = transcript_path(payload)
        .and_then(|path| session_titles::read_once(&std::path::PathBuf::from(path)))
    {
        body["name"] = json!(title);
    }
    Some(body)
}

/// 组中立请求体。`Ok(None)` = 这一条不该问（不是 `PermissionRequest`）。
///
/// **`--stdin` 只读 Claude 生态的 payload**：它存在的理由就是「命令式审批」那条路，
/// 而今天只有 Claude Code 的文档写清了 hook 能回决定。别家要接，要么用 `--detail`
/// 自己说话（弱闸门），要么自己写一层 wrapper 去翻中立协议（提示词里说清了）。
fn ask_body(flags: &Flags, agent: &str) -> Result<Option<Value>, Failure> {
    if flags.stdin {
        let mut input = String::new();
        std::io::stdin()
            .read_to_string(&mut input)
            .map_err(|err| {
                Failure::coded("io_error", fill(t().read_stdin_failed, &[&err.to_string()]))
            })?;
        let payload: Value = serde_json::from_str(&input)
            .map_err(|err| {
                Failure::coded("invalid_input", fill(t().stdin_not_json, &[&err.to_string()]))
            })?;
        return Ok(ask_body_from(&payload, agent));
    }

    let Some(detail) = flags
        .ask_detail
        .as_deref()
        .map(str::trim)
        .filter(|text| !text.is_empty())
    else {
        return Err(Failure::coded("missing_argument", t().ask_needs_detail));
    };
    let mut body = json!({
        "session": flags.session.clone().unwrap_or_else(|| format!("ask-{}", std::process::id())),
        "tool": flags.ask_tool.clone().unwrap_or_else(|| "ask".to_string()),
        "detail": detail,
    });
    if let Some(target) = &flags.ask_target {
        body["target"] = json!(target);
    }
    if let Some(danger) = &flags.ask_danger {
        // 拼错的键当场报错：服务端会静默丢掉认不出的键，而「红横幅少了一条」
        // 是没人会去查的事故。
        if hookmap::danger_key(danger).is_none() {
            return Err(Failure::coded(
                "invalid_argument",
                fill(t().ask_bad_danger, &[danger, DANGER_KEYS]),
            ));
        }
        body["danger"] = json!(danger);
    }
    // 工作目录决定归到哪个组。**默认取当前目录** —— 智能体在自己的项目里跑这条
    // 命令，灯上那块牌就该落在那个项目上，而不是 `default`。
    let cwd = flags
        .cwd
        .clone()
        .or_else(|| std::env::current_dir().ok().map(|path| path.display().to_string()));
    if let Some(cwd) = cwd {
        body["cwd"] = json!(cwd);
    }
    Ok(Some(body))
}

/// 把结果写出去。**这是唯一决定 stdout 长什么样的地方**：
/// - `claude` / `json`：stdout 上只有那条 JSON（hook 的 stdout 不能有别的）；
/// - `text`：允许时 stdout 打一个 `allow`，拒绝时打那句理由 —— 两者都给智能体读；
///   没有决定则走 stderr + 退出码 11（没有答案不算「成功」）。
fn finish(format: AskFormat, outcome: approve_output::Outcome<'_>) -> Result<(), Failure> {
    match format {
        AskFormat::Claude => {
            println!("{}", approve_output::claude(outcome));
            Ok(())
        }
        AskFormat::Json => {
            println!("{}", approve_output::neutral(outcome));
            Ok(())
        }
        AskFormat::Text => match outcome {
            approve_output::Outcome::Allow => {
                println!("{}", t().ask_allow);
                Ok(())
            }
            approve_output::Outcome::Deny(message) => {
                println!("{message}");
                Err(Failure::passthrough(EXIT_DENIED))
            }
            approve_output::Outcome::NoAnswer => {
                eprintln!("{}", t().ask_no_answer);
                Err(Failure::passthrough(EXIT_NO_ANSWER))
            }
        },
    }
}

/// 失败路径。**机器格式下永远不弄坏它监控的对象**：回一个「没有决定」并退出 0，
/// 原因写 stderr（对方的界面不会看到我们的故障，用户查日志时又找得到）。
fn ask_failure(format: AskFormat, failure: Failure) -> Result<(), Failure> {
    if !format.machine() {
        return Err(failure);
    }
    eprintln!("signalhub: {}", failure.message);
    // 两种机器格式的「没有决定」都是 `{}`
    println!("{}", json!({}));
    Ok(())
}

/// 发一次上报，**什么都不打印**。
///
/// 心跳和「收尾」用它：一轮 `run` 会发很多次，每次都打一行会把被包命令自己的输出
/// 淹掉 —— 而那个输出才是用户要看的东西。
///
/// `ttl_ms` 由调用方**强制指定**，覆盖命令行上的 `--ttl`：包装器的心跳必须知道
/// 自己留给下一次续期多少时间，让用户随手写的 `--ttl 1h` 打乱它只会制造「命令还
/// 在跑、灯已经沉默」这种怪现象。
fn post_state_quiet(
    endpoint: &Endpoint,
    state: &str,
    flags: &Flags,
    ttl_ms: u64,
) -> Result<(), Failure> {
    // 包装器不是我们装的 hook，而是用户自己的东西 —— 归到「自定义」那一组
    let mut body = json!({ "state": state, "source": "custom" });
    apply_flag_extras(&mut body, flags);
    body["ttl_ms"] = json!(ttl_ms);
    // 包装器自己就是被包命令的「会话进程」：它活着说明命令还在跑。包装器被
    // Ctrl-C / kill -9 掉时收尾跑不到，这个进程号能让灯立刻收掉，而不是等 TTL。
    body["pid"] = json!(std::process::id());

    let (status, text) = read_response!(client()
        .post(&endpoint.url("/state"))
        .header("Authorization", &endpoint.auth())
        .header("Content-Type", "application/json")
        .send(body.to_string()));
    expect_success(status, &text).map(|_| ())
}

/// 心跳间隔，以及它对应的 TTL。
///
/// TTL 给到心跳的 3 倍：连丢两次才转沉默 —— 本机回环丢包极罕见，这点余量是为了
/// 「机器正好忙了一下」不至于让灯闪成沉默。反过来，**这个值决定了「包装器被杀掉
/// 之后灯还会显示在跑多久」**，所以不能给太长。
const RUN_HEARTBEAT: Duration = Duration::from_secs(20);
const RUN_TTL_MS: u64 = 60_000;

/// 把一条命令包起来上报 —— **通用适配器**。
///
/// 任何跑在终端里的工具都能这么接，**不需要知道它自己的 hook 格式**：开始前报
/// `working`，跑的过程中按心跳续期，退出后按退出码报 `done` / `error`。
/// VS Code 的任务（`tasks.json`）里也用它，见 api.md §4.13。
///
/// 四条要守住的，少一条都会把「集成」变成「添乱」：
///
/// 1. **退出码原样传出去。** 包一层不能改被包命令的语义 —— 否则 CI 里
///    `signalhub run -- make test` 会永远是绿的，那是最坏的一种集成。
/// 2. **stdout / stderr 原样透传**（继承父进程），所以管道、重定向、颜色都照旧。
/// 3. **上报失败绝不影响被包的命令。** 灯没开、端口读不到 —— 命令照跑。用户是来
///    干活还是来点灯的，这个顺序不能颠倒。
/// 4. **起不来要如实报错**：命令名写错是调用方的错，那时报 `error` 并返回非零。
fn run_command(flags: &Flags) -> Result<(), Failure> {
    let Some((program, args)) = flags.command.split_first() else {
        return Err(Failure::coded("missing_argument", t().run_needs_command));
    };

    // 端点只解析一次。**读不到就直接不报**（见第 3 条），而不是让整个命令失败。
    //
    // 上报失败**只提醒一次**：说一次「灯没通」就够，每次心跳都说会把被包命令的输出
    // 淹掉；而一声不吭又会让「灯为什么不亮」无从查起 —— 尤其是端口文件还在、进程
    // 却已经关了的时候，那时 `discover` 是成功的，失败要到真正发请求才暴露。
    let endpoint = Endpoint::discover(flags).ok();
    let mut warned = false;
    let mut report = |state: &str| {
        let Some(endpoint) = &endpoint else {
            return;
        };
        if let Err(err) = post_state_quiet(endpoint, state, flags, RUN_TTL_MS)
            && !warned
        {
            warned = true;
            eprintln!("signalhub: {}", fill(t().run_report_failed, &[&err.message]));
        }
    };

    // 先报一次，让灯在命令启动**之前**就亮起来 —— 否则启动慢的工具会有几秒钟
    // 是「什么都没发生」的样子
    report("working");

    let mut child = match Command::new(program).args(args).spawn() {
        Ok(child) => child,
        Err(err) => {
            report("error");
            return Err(Failure::coded(
                "run_failed",
                fill(
                    t().run_spawn_failed,
                    &[&format!("{program:?}"), &err.to_string()],
                ),
            ));
        }
    };

    // **用一个线程等它。** 主线程要腾出来按心跳续期，而 `recv_timeout` 让「子进程
    // 结束」**立刻**被看到 —— 不用轮询，也就不会出现「命令早就跑完了，灯还亮着
    // 最多一个心跳」。
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(child.wait());
    });

    let status = loop {
        match rx.recv_timeout(RUN_HEARTBEAT) {
            Ok(Ok(status)) => break status,
            Ok(Err(err)) => {
                return Err(Failure::coded(
                    "run_failed",
                    fill(
                        t().run_wait_failed,
                        &[&format!("{program:?}"), &err.to_string()],
                    ),
                ));
            }
            Err(mpsc::RecvTimeoutError::Timeout) => report("working"),
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                return Err(Failure::coded("run_failed", t().run_wait_thread_died));
            }
        }
    };

    // 非零退出报 `error`：对被包的命令来说那就是出错了，和它自己会怎么表达无关。
    // 「包装器被 Ctrl-C 掉、收尾没跑到」那种情况由 `stale` 兜住。
    report(if status.success() { "done" } else { "error" });

    if status.success() {
        return Ok(());
    }
    // 被信号杀掉时 `code()` 是 `None`（Unix 上）—— 那时没有可传递的码，按我们的
    // 通用错误码走，但**仍然不打任何东西**（见 `Failure::passthrough`）
    Err(Failure::passthrough(
        status.code().map_or(EXIT_ERROR, |code| (code & 0xff) as u8),
    ))
}

/// 路径段百分号编码。
///
/// 会话名是上报方随便起的（`feature/x`、`我的会话`、带空格的都有），直接拼进
/// `/sessions/{session}` 会变成另一个路径或者一个非法 URI —— 表现是 `clear`
/// 和 `SessionEnd` 静默地没清掉那条会话（issue #17）。
fn encode_path_segment(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(byte as char);
            }
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

fn clear(flags: &Flags) -> Result<(), Failure> {    let endpoint = Endpoint::discover(flags)?;
    let session = flags.session.as_deref().unwrap_or("default");

    let (status, text) = read_response!(client()
        .delete(&endpoint.url(&format!("/sessions/{}", encode_path_segment(session))))
        .header("Authorization", &endpoint.auth())
        .call());
    let parsed = expect_success(status, &text)?;

    println!(
        "{}",
        fill(
            t().clear_line,
            &[
                session,
                if parsed["removed"].as_bool().unwrap_or(false) { t().clear_removed } else { t().clear_absent },
                parsed["aggregate"].as_str().unwrap_or("?"),
            ]
        )
    );
    Ok(())
}

fn monitor(on: bool, flags: &Flags) -> Result<(), Failure> {
    let endpoint = Endpoint::discover(flags)?;

    let (status, text) = read_response!(client()
        .post(&endpoint.url("/monitor"))
        .header("Authorization", &endpoint.auth())
        .header("Content-Type", "application/json")
        .send(json!({ "paused": !on }).to_string()));
    let parsed = expect_success(status, &text)?;

    let paused = parsed["paused"].as_bool().unwrap_or(false);
    println!(
        "{}",
        fill(
            t().monitor_line,
            &[
                if paused { t().monitor_paused } else { t().monitor_resumed },
                if paused { "off" } else { "ok" },
            ]
        )
    );
    Ok(())
}

/// `watch` 能等的状态。这是 CLI 里**唯一**硬编码状态名的地方。
///
/// 别处都刻意不校验状态名（权威定义在服务端）。这里破例是因为 `--until` 写错
/// 一个字母就会永远等下去，而没有任何端点可以问「有哪些状态」—— 用一个明确的
/// 报错换掉一个静默的无限等待，值得。注意这里只列名字、不含别名，
/// 因为要和 `GET /v1/state` 返回的 `aggregate` 做字面比较。
const WATCHABLE_STATES: [&str; 10] = [
    "idle", "thinking", "working", "done", "attention", "permission", "error", "off",
    "stale", "offline",
];

/// 跟随状态：状态变化时打印一行。
///
/// 两种用法：终端里开一个窗口盯着（Ctrl-C 退出），以及在 CI 里等某个状态
/// （`signalhub watch --until done --timeout 10m`）。
fn watch(flags: &Flags) -> Result<(), Failure> {
    let until = match &flags.until {
        Some(until) if WATCHABLE_STATES.contains(&until.as_str()) => Some(until.clone()),
        Some(until) => {
            return Err(Failure::coded(
                "invalid_argument",
                fill(
                    t().until_unknown,
                    &[&format!("{until:?}"), &WATCHABLE_STATES.join(" ")],
                ),
            ));
        }
        None => None,
    };

    let endpoint = Endpoint::discover(flags)?;
    let interval = Duration::from_millis(flags.interval_ms.unwrap_or(500));
    let deadline = flags
        .timeout_ms
        .map(|ms| Instant::now() + Duration::from_millis(ms));

    // 提示走 stderr，这样 `signalhub watch > 日志` 得到的是干净的状态时间线
    match &until {
        Some(until) => eprintln!("{}", fill(t().watch_until_hint, &[until])),
        None => eprintln!("{}", t().watch_follow_hint),
    }

    let mut last: Option<String> = None;
    loop {
        let (status, text) = read_response!(client()
            .get(&endpoint.url("/state"))
            .header("Authorization", &endpoint.auth())
            .call());
        let parsed = expect_success(status, &text)?;

        let aggregate = parsed["aggregate"].as_str().unwrap_or("?").to_string();
        let sessions = parsed["sessions"].as_array().map_or(0, Vec::len);

        if until.as_deref() == Some(aggregate.as_str()) {
            // 目标状态这一行也要打出来，否则 CI 日志里看不到到达了
            println!("{}", fill(t().watch_line, &[&aggregate, &sessions.to_string()]));
            return Ok(());
        }

        // 只在变化时输出：每 500ms 刷一行会把日志淹掉
        if last.as_deref() != Some(aggregate.as_str()) {
            if flags.json {
                println!("{}", serde_json::to_string(&parsed).unwrap_or_default());
            } else {
                println!("{}", fill(t().watch_line, &[&aggregate, &sessions.to_string()]));
            }
            last = Some(aggregate.clone());
        }

        if deadline.is_some_and(|deadline| Instant::now() >= deadline) {
            return Err(Failure::coded(
                "timeout",
                fill(
                    t().watch_timeout,
                    &[&aggregate, until.as_deref().unwrap_or("?")],
                ),
            ));
        }

        std::thread::sleep(interval);
    }
}

fn status(flags: &Flags) -> Result<(), Failure> {
    let endpoint = Endpoint::discover(flags)?;

    let (status, text) = read_response!(client()
        .get(&endpoint.url("/state"))
        .header("Authorization", &endpoint.auth())
        .call());
    let parsed = expect_success(status, &text)?;

    if flags.json {
        println!("{}", serde_json::to_string_pretty(&parsed).unwrap_or(text));
        return Ok(());
    }

    println!(
        "{}",
        fill(t().status_aggregate, &[parsed["aggregate"].as_str().unwrap_or("?")])
    );
    if parsed["paused"].as_bool().unwrap_or(false) {
        println!("{}", t().status_paused);
    }
    if let Some(message) = parsed["message"].as_str() {
        println!("{}", fill(t().status_hint, &[message]));
    }

    let empty = Vec::new();
    let sessions = parsed["sessions"].as_array().unwrap_or(&empty);
    println!("{}", fill(t().status_sessions, &[&sessions.len().to_string()]));
    for session in sessions {
        println!(
            "  - {:<16} {:<11} {}{}{}",
            session["id"].as_str().unwrap_or("?"),
            session["state"].as_str().unwrap_or("?"),
            format_ms(session["age_ms"].as_u64().unwrap_or(0)),
            session["agent"]
                .as_str()
                .map(|agent| fill(t().session_agent, &[agent]))
                .unwrap_or_default(),
            session["message"]
                .as_str()
                .map(|message| fill(t().session_message, &[message]))
                .unwrap_or_default(),
        );
    }
    Ok(())
}

fn format_ms(ms: u64) -> String {
    if ms < 1_000 {
        format!("{ms}ms")
    } else if ms < 60_000 {
        format!("{:.0}s", ms as f64 / 1_000.0)
    } else {
        format!("{:.0}m", ms as f64 / 60_000.0)
    }
}

// ---- hook 安装 / 卸载 ------------------------------------------------------

fn required_agent<'a>(rest: &'a [String], what: &str) -> Result<&'a str, Failure> {
    rest.get(1).map(String::as_str).ok_or_else(|| {
        Failure::coded("missing_argument", fill(t().agent_needed, &[what, what]))
    })
}

/// 一键诊断：打印一段排查用的文本（不发送、不修改任何东西）。
///
/// **给谁用**：接不上的人里有一部分只开终端。它和设置面板里那个「复制诊断信息」
/// 按钮走的是**同一份代码**（`diagnose::text`），所以贴出来的东西和界面上的一致 ——
/// 两处各写一遍的话，用户贴出来的那段迟早会和界面对不上。
///
/// 位置参数可选：`signalhub diagnose opencode` 只看那一个。
fn run_diagnose(agent: Option<&str>) -> Result<(), Failure> {
    let filter = match agent {
        Some(name) => {
            // **自定义预设没有单独一档**，而且是刻意的：诊断里每一行都按内置那家
            // 的路径去查，拿它来查自定义的会把 `.claude/settings.json` 摆出来 ——
            // 那比报错更容易误导。所以明确拒绝，并指到真正有那些信息的地方。
            let preset = preset_or_fail(name)?;
            if preset.is_custom() {
                return Err(Failure::coded(
                    "invalid_argument",
                    fill(t().diagnose_no_custom, &[preset.name()]),
                ));
            }
            Some(preset.family())
        }
        None => None,
    };
    print!("{}", diagnose::text(&receipts::Receipts::load(), filter));
    Ok(())
}

/// 只读扫描本机装了哪些智能体。`--json` 给脚本用，否则给一段可复制的文本。
///
/// 这里从不写配置：`discover` 的回答是「你可以执行什么」，不是「我已经替你做了什么」。
fn run_discover(flags: &Flags) -> Result<(), Failure> {
    use std::path::PathBuf;

    let root = match flags.discover_root.as_deref() {
        Some(raw) => PathBuf::from(raw),
        None => config::home_dir().ok_or_else(|| Failure::coded("io_error", t().home_dir_missing.to_string()))?,
    };
    let report = discover::scan(&root);

    if flags.json {
        println!("{}", serde_json::to_string_pretty(&report).unwrap_or_else(|_| "{}".into()));
        return Ok(());
    }

    println!("{}", fill(t().discover_root, &[&report.root]));
    println!("\n{}", t().discover_builtin_title);
    for item in report.builtins.iter().filter(|b| b.interesting()) {
        let line = match item.status.as_str() {
            "both" => fill(t().discover_builtin_full, &[&item.name]),
            "marker_only" => fill(t().discover_builtin_marker_only, &[&item.name]),
            "command_only" => fill(t().discover_builtin_command_only, &[&item.name]),
            _ => fill(t().discover_builtin_none, &[&item.name]),
        };
        println!("{line}");
    }

    println!("\n{}", t().discover_candidate_title);
    if report.candidates.is_empty() {
        println!("{}", t().discover_empty);
    }
    for item in &report.candidates {
        let markers = item.markers.join(", ");
        println!(
            "{}",
            fill(
                t().discover_candidate_confidence,
                &[&item.dir, &markers, &item.family_guess, &item.confidence.to_string()],
            )
        );
        println!("{}", fill(t().discover_candidate_command, &[&item.command]));
    }
    println!("\n{}", t().discover_hint);
    Ok(())
}

/// 校验并追加一条自定义预设。**外部智能体接入时该走的就是这一条**：它在终端里
/// 够不到 webview 的 IPC，但能执行 CLI；写入仍然全权交给 `agents::add`（同一份
/// 字段校验 + 原子写），所以它不需要、也不该自己拼 JSON 去改 `agents.json`。
///
/// 让提示词去「编辑配置文件」的问题就在这儿：追加一行、别覆盖坏文件、别写重、
/// 别把 config 指回我们的数据目录 —— 这些每条都该由程序保证，而不是靠一段
/// 自然语言叮嘱一个会自由发挥的模型。
fn add_agent(flags: &Flags) -> Result<(), Failure> {
    // 缺项**一次报全**：只说 `--id 缺少取值` 的话，用户补一个再撞下一个，
    // 四个必填项要来回四趟。按选项顺序列出来，照抄就能补齐。
    let missing: Vec<&str> = [
        ("--id", flags.add_id.is_none()),
        ("--name", flags.add_name.is_none()),
        ("--family", flags.add_family.is_none()),
        ("--config", flags.add_config.is_none()),
    ]
    .into_iter()
    .filter_map(|(option, absent)| absent.then_some(option))
    .collect();
    if !missing.is_empty() {
        return Err(Failure::coded(
            "missing_argument",
            fill(t().add_agent_needs, &[&missing.join(" / ")]),
        ));
    }
    let (Some(id), Some(name), Some(family), Some(config)) = (
        flags.add_id.clone(),
        flags.add_name.clone(),
        flags.add_family.clone(),
        flags.add_config.clone(),
    ) else {
        // 上面刚查过 missing 为空，这里走不到；写出来只是不 unwrap
        return Err(Failure::coded("missing_value", fill(t().missing_value, &["--id"])));
    };
    let request = agents::AddRequest {
        id,
        name,
        family,
        config,
        marker: flags.add_marker.clone(),
        command: flags.add_command.clone(),
    };
    let result = agents::add(request, flags.replace)
        .map_err(|msg| Failure::coded("add_agent_failed", msg))?;
    let outcome = match result.outcome {
        agents::WriteOutcome::Added => t().add_agent_added,
        agents::WriteOutcome::Unchanged => t().add_agent_unchanged,
        agents::WriteOutcome::Replaced => t().add_agent_replaced,
    };
    println!(
        "{}",
        fill(t().add_agent_done, &[result.id.as_str(), outcome, result.path.as_str()])
    );
    println!("{}", fill(t().add_agent_hint, &[result.id.as_str()]));
    Ok(())
}

/// `Preset::parse` 只在一件事上失败：名字既不是内置、也不在 `agents.json` 里。
/// 进 `Failure` 时统一打 `unknown_agent` 码（报错文案本身已带近似建议）。
fn preset_or_fail(raw: &str) -> Result<hooks::Preset, Failure> {
    hooks::Preset::parse(raw).map_err(|msg| Failure::coded("unknown_agent", msg))
}

/// 装 HTTP 式 hook 前读端口：读不到就是 app 没起来 —— 退出码仍是 1（既有行为），
/// 但错误码是 `not_running`，并带「启动 app」的 hint。
fn read_port_for_install() -> Result<u16, Failure> {
    config::read_port().map_err(|err| {
        Failure::coded("not_running", fill(t().http_needs_port, &[&err.to_string()]))
            .with_hint(t().hint_start_app)
    })
}

fn read_token_for_install() -> Result<String, Failure> {
    config::read_token().map_err(|err| {
        Failure::coded("not_running", fill(t().approve_needs_token, &[&err.to_string()]))
            .with_hint(t().hint_start_app)
    })
}

fn install_hooks(raw: &str, flags: &Flags) -> Result<(), Failure> {
    // 内置的和 `~/.signalhub/agents.json` 里自己加的都认 —— 界面上能一键接入的，
    // 终端里也得能，否则「一键」只在图形界面里成立。
    let preset = preset_or_fail(raw)?;
    let agent = preset.family();

    // 自定义预设只走命令式：`--http` / `--approve` 都建立在「这一家的文档写清了
    // 它能回什么」之上，而用户自己加的那一条没人验证过。宁可在这里拒绝，也不要
    // 写一条「装上了却永远不亮」的 hook。
    if preset.is_custom() && (flags.approve || flags.http) {
        return Err(Failure::coded("invalid_argument", t().custom_command_only));
    }

    let report = if flags.approve {
        // 端口和 token 都取**此刻**的真实值：写进用户配置文件的东西不能来自一份
        // 可能过期的快照（token 是每台机器一份的秘密，从文件里读，不从参数收）
        let port = read_port_for_install()?;
        let token = read_token_for_install()?;
        hooks::install_approve(agent, port, &token, flags.dry_run)
            .map_err(|msg| Failure::coded("install_failed", msg))?
    } else if flags.http {
        // 端口取**此刻**服务真正在用的那个：写进用户配置文件的东西不能来自一份
        // 可能过期的快照，而读不到端口就说明应用还没起来 —— 那时 URL 一定是错的
        let port = read_port_for_install()?;
        // `install_keeping_approval`：如果「从灯上审批」开着，`PermissionRequest`
        // 那条要一起保留 —— 否则「改用 HTTP」会把已经装好的审批悄悄摘掉。
        hooks::install_keeping_approval(agent, Some(port), flags.dry_run)
            .map_err(|msg| Failure::coded("install_failed", msg))?
    } else {
        hooks::install_preset(&preset, flags.dry_run)
            .map_err(|msg| Failure::coded("install_failed", msg))?
    };

    println!(
        "{}",
        fill(
            t().install_title,
            &[
                preset.name(),
                if report.dry_run { t().dry_run_suffix } else { t().installed },
            ]
        )
    );
    if let Some(command) = &report.command {
        println!("{}", fill(t().install_command, &[command]));
    }
    if flags.approve {
        // **这一条必须说**：装了 hook 不等于审批生效 —— 真正的闸门是应用里那个
        // 「从灯上审批」开关（默认关）。不说的话，用户看到的是「装好了」，
        // 而实际上每次要批准时还是回终端里问 —— 那种「装上了却永远不亮」正是
        // 这个项目最不能接受的一种失败。
        println!("{}", t().approve_needs_switch);
    }
    if flags.http || flags.approve {
        // 同样必须说：装了不等于「和命令式一样稳」。它同步阻塞、没有补报，
        // 而用户是从「一行命令装好」那条路过来的，默认会以为两者只差个传输方式
        // （issue #39 的附带发现：文档没写，只能靠撞上才知道）。
        println!("{}", t().http_no_replay);
    }
    println!("{}", fill(t().install_config, &[&report.path.display().to_string()]));
    print_install_tail(&report, preset.name());
    Ok(())
}

/// 安装结果的后半段：备份 / 新增 / 更新 / 跳过 / 重启 / PATH 提醒。
///
/// 两种安装（收状态 / 审批）的这几行一模一样，抽出来免得一处改了另一处忘。
/// **不打印标题和命令**：那两行两者的措辞不同（审批要额外说开关和 token 的取舍）。
fn print_install_tail(report: &hooks::Report, name: &str) {
    if let Some(backup) = &report.backup {
        println!("{}", fill(t().install_backup, &[&backup.display().to_string()]));
    }
    if !report.added.is_empty() {
        println!("{}", fill(t().install_added, &[&report.added.len().to_string()]));
        println!("        {}", report.added.join(" "));
    }
    if !report.updated.is_empty() {
        println!("{}", fill(t().install_updated, &[&report.updated.len().to_string()]));
        println!("        {}", report.updated.join(" "));
    }
    if !report.already.is_empty() {
        println!("{}", fill(t().install_skipped, &[&report.already.len().to_string()]));
    }

    if report.added.is_empty() && report.updated.is_empty() {
        println!("{}", t().install_no_change);
    } else if report.dry_run {
        println!("{}", t().dry_run_footer);
    } else {
        println!("{}", fill(t().install_restart, &[name]));
    }

    // 没在 PATH 里就只能写绝对路径，此时二进制一挪动 hook 就失效——这种失效
    // 是静默的（智能体会话里什么都看不到），所以必须主动提醒。
    if !report.dry_run && !hooks::signalhub_on_path() {
        println!();
        println!("{}", t().path_warning_1);
        println!("{}", t().path_warning_2);
        println!("{}", t().path_warning_3);
    }
}

/// `install approve <agent>`：装「从灯上审批」。
///
/// **默认命令式**：hook 里是 `signalhub ask … --stdin --format claude`，token 留在
/// `~/.signalhub/token` 里，不写进别人的配置。加 `--http` 是老的 HTTP 式
/// （配置里会有那对 Bearer 头）。
fn install_approve(raw: &str, flags: &Flags) -> Result<(), Failure> {
    let preset = preset_or_fail(raw)?;
    let agent = preset.family();
    // 自定义预设没法用：审批要建立在这家的文档写清了「hook 能回什么」之上，
    // 而用户自己加的那一条没人验证过（和 `--http` / `--approve` 同一条理由）。
    if preset.is_custom() {
        return Err(Failure::coded("invalid_argument", t().custom_command_only));
    }

    let report = if flags.http {
        let port = read_port_for_install()?;
        let token = read_token_for_install()?;
        hooks::install_approve(agent, port, &token, flags.dry_run)
    } else {
        // **不动用户选的上报方式**：原来是 HTTP 式上报，就把 port 传进去；
        // 否则审批开关一打开，所有上报 hook 会悄悄从 HTTP 变回命令式。
        let http_port = match hooks::installed_http(agent) {
            Some(true) => Some(read_port_for_install()?),
            _ => None,
        };
        hooks::install_approve_command(agent, http_port, flags.dry_run)
    }
    .map_err(|msg| Failure::coded("install_failed", msg))?;

    println!(
        "{}",
        fill(
            t().approve_install_title,
            &[
                preset.name(),
                if report.dry_run { t().dry_run_suffix } else { t().installed },
            ]
        )
    );
    if let Some(command) = &report.command {
        println!("{}", fill(t().install_command, &[command]));
    }
    // **必须说**：装了 hook 不等于审批生效，真正的闸门是那个开关（默认关）。
    println!("{}", t().approve_needs_switch);
    if flags.http {
        // HTTP 式还有两个额外的取舍（同步、没补报、配置里存 token）。
        println!("{}", t().http_no_replay);
    } else {
        println!("{}", t().approve_install_hint);
    }
    println!("{}", fill(t().install_config, &[&report.path.display().to_string()]));
    print_install_tail(&report, preset.name());
    Ok(())
}

fn uninstall_hooks(raw: &str, flags: &Flags) -> Result<(), Failure> {
    let preset = preset_or_fail(raw)?;
    let report = hooks::uninstall_preset(&preset, flags.dry_run)
        .map_err(|msg| Failure::coded("install_failed", msg))?;

    println!(
        "{}",
        fill(
            t().install_title,
            &[
                preset.name(),
                if report.dry_run { t().dry_run_suffix } else { t().uninstalled },
            ]
        )
    );
    println!("{}", fill(t().install_config, &[&report.path.display().to_string()]));
    if let Some(backup) = &report.backup {
        println!("{}", fill(t().install_backup, &[&backup.display().to_string()]));
    }

    if report.removed_handlers == 0 {
        println!("{}", t().uninstall_nothing);
    } else {
        println!("{}", fill(t().install_removed_handlers, &[&report.removed_handlers.to_string()]));
        if !report.removed.is_empty() {
            println!("        {}", report.removed.join(" "));
        }
        if report.dry_run {
            println!("{}", t().dry_run_footer);
        }
    }
    Ok(())
}

// ---- hook ------------------------------------------------------------------

/// 把一次 hook 上报拼成请求体。
///
/// **单独摘出来是为了能单测**：这段以前直接写在 `hook()` 里，而它最容易出错的一
/// 项（`message`）恰好没有任何测试够得着 —— 于是它空了不知道多久也没人发现。
///
/// `message` 走的是「工具事件顺手生成一句正在做什么」，见 [`tool_summary`]。
/// 注意服务端是**每次上报整体替换** message 的（`state.rs` 里那句「message 是
/// 事件细节，每次替换」），所以 PreToolUse 和 PostToolUse 都得带 —— 只带一个的话
/// 牌上那行会在两步之间闪一下空。
/// `names` 是**上报用的名字 + 格式家族**（`("my-agent", "claude-code")`）。两者在
/// 自定义预设上不是同一个东西：`my-agent` 报出去叫 `my-agent`，但「这一帧算不算
/// 工具开始」要按它克隆的那一家判（见 `in_tool_ttl_ms`）。它们永远一起出现，
/// 就一起传 —— 顺手把参数个数留在 clippy 的上限之内。
fn hook_body(
    text: &CliText,
    state: &str,
    session: &str,
    names: (&str, &str),
    payload: &Value,
    flags: &Flags,
    pid: Option<u32>,
) -> Value {
    let (agent, family) = names;
    // 走 hook 报的**一定是智能体**：这个子命令就是给我们装进各家配置里的那条命令用的
    let mut body = json!({ "state": state, "session": session, "agent": agent, "source": "agent" });
    if let Some(cwd) = cwd_of(payload) {
        body["cwd"] = json!(cwd);
    }
    // 会话标题不在 payload 里，从 transcript 读；读不到就不写这个键，
    // 服务端会沿用上一次的名字（不闪回 cwd · agent）。
    if let Some(title) = transcript_path(payload)
        .and_then(|path| session_titles::read_once(&std::path::PathBuf::from(path)))
    {
        body["name"] = json!(title);
    }
    if let Some(summary) = tool_summary(text, payload) {
        body["message"] = json!(summary);
    }
    // payload 里的 cwd / session 是准的；但用户在命令行上显式写的选项优先 ——
    // 装出来的 hook 命令本来一个选项都不带，所以这条只在手改过命令时才会生效。
    apply_flag_extras(&mut body, flags);
    // 进程号由调用方读好传进来（而不是在这里读环境变量）：这个函数要能单测，
    // 而进程级的环境变量在并行测试里改不得。
    if let Some(pid) = pid {
        body["pid"] = json!(pid);
    }
    // **长任务帧的 TTL 和进程号是两件事，必须同时带上。**
    //
    // 进程号只回答「它还在不在」，回答不了「它是不是还在干活」—— 一次 API 超时、
    // 卡在重试里的会话，进程活得好好的，但已经不会再有事件了。早先这里把两者
    // 当成互斥的（有 pid 就不带 TTL），于是有 pid 的会话永远走「探活续期」，
    // TTL 形同虚设，灯可以无限期显示「执行中」（见 `state::LONG_TASK_TTL`）。
    //
    // `PreToolUse` 一到就代表「有个工具开始跑了，它跑完之前不会有别的事件」，
    // 这个判据对命令式和 HTTP 式两种接入都成立。服务端拿这个长度把这一帧标成
    // 「可续期的长任务」，普通事件仍然按默认 TTL 到期转「沉默」。
    //
    // `--ttl` 显式写在命令行上时优先：用户在试自己的上报节奏，不该被这里盖掉。
    if body.get("ttl_ms").is_none()
        && let Some(ms) = in_tool_ttl_ms(family, payload)
    {
        body["ttl_ms"] = json!(ms);
    }
    body
}


/// 从工具事件生成一句「正在做什么」，填进上报的 `message`。
///
/// **它补的是一个洞**：`hook` 模式此前从不发 `message`，而牌上「消息」那一行默认
/// 是开的（窗口高度也为此留了第二档）—— 也就是说走 hook 接入的人（绝大多数）
/// 永远看不到那一行，`tool_name` / `tool_input` 却一直躺在 payload 里没人用。
///
/// **只取一个词，绝不整条打出去。** `tool_input.command` 可能带密钥
/// （`API_KEY=xxx curl ...`），也可能是一长串参数，而这句话会进灯的状态、系统通知
/// 正文和消息流 —— 那不是它该去的地方。所以：命令只取第一个不是 `KEY=value` 的
/// 词、路径只取末段、URL 只取主机名，一律截断。
///
/// **认不出来就回落到工具原名，不猜动词。** 各家的工具名不一样、还会随版本变，
/// 与其按关键字猜一个（`TodoWrite` 里也有 "write"），不如把原名显示出来 ——
/// 那至少是真的。这条兜底也让上面那张表可以随时补，补漏了只是少一点可读性。
fn tool_summary(text: &CliText, payload: &Value) -> Option<String> {
    let name = payload["tool_name"].as_str()?.trim();
    if name.is_empty() {
        return None;
    }
    match (tool_verb(name), tool_target(&payload["tool_input"])) {
        (Some(verb), Some(target)) => Some(fill(text.tool_doing, &[verb_text(text, verb), &target])),
        (Some(verb), None) => Some(verb_text(text, verb).to_string()),
        (None, _) => Some(clip(name, TOOL_NAME_MAX)),
    }
}

/// 动词分类 → 这个词。分类在共享模块（`hookmap`），词在这里 —— 因为这句话要进
/// 灯、系统通知和消息流，那三处都要说用户的语言。
fn verb_text(text: &CliText, verb: Verb) -> &'static str {
    match verb {
        Verb::Exec => text.tool_v_exec,
        Verb::Edit => text.tool_v_edit,
        Verb::Read => text.tool_v_read,
        Verb::Search => text.tool_v_search,
        Verb::Net => text.tool_v_net,
    }
}

/// hook 路径上**只允许一处 `println!`**：见下面 `hook()` 的说明和文件头约束 1。
/// `hook <智能体>` 的名字既不是内置、也不在 `agents.json` 里时报的错。
///
/// 调用方负责再记一行 hooks.log —— 那才是 hook 路径上真正的故障记录。
/// `hook` 隐含 `--never-fail`，所以退出码仍是 0；stderr 那一句给调试的人看。
fn unknown_agent(agent: &str) -> Failure {
    let names = agents::known_ids();
    let normalized = agents::normalize_id(agent);
    let base = fill(
        t().unknown_agent,
        &[&format!("{normalized:?}"), &names.join(" / ")],
    );
    let message = match suggest::nearest(&normalized, names.iter().map(String::as_str)) {
        Some(hit) => format!("{base}{}", fill(t().did_you_mean, &[&format!("{hit:?}")])),
        None => base,
    };
    Failure::coded("unknown_agent", message)
}

fn hook(agent: &str, flags: &Flags) -> Result<(), Failure> {
    // **自定义预设在这里合流。** 映射表按**家族**走（`my-agent` 是 Claude Code
    // 的同构克隆，就用 `claude-code` 那张表），而上报里的 `agent` 字段仍然是
    // 用户给的名字 —— 灯上要显示的是他那个智能体，不是「claude-code」。
    //
    // 两个都不认识的（多半是手写 hook 命令时把名字敲错了）**必须在这里报出来**：
    // 以前会一路走到 `map_event` 的 `_ => None`，hooks.log 只留一行 ignored ——
    // 灯永远不亮，却没有任何地方说得清为什么。
    let Some(family) = agents::family_of(agent) else {
        let failure = unknown_agent(agent);
        log_hook(agent, "?", "-", &failure.message);
        return Err(failure);
    };
    let map_key = hooks::cli_name(family);

    // 整个流程先算、最后**只打一次** stdout。
    //
    // 为什么不像以前那样在最前面先给 Gemini 打一个 `{}`：现在 stdout 可能还要装
    // 一段回注 JSON，先打空对象就会变成两个 JSON 拼在一起 —— Gemini 会解析失败，
    // 而它解析失败的处理是「整段当成 systemMessage」，用户看到的就是一坨乱码。
    // 收成一个出口之后，两条路各得其所：有话说就说话，没话说打 `{}`。
    let outcome = hook_inner(agent, map_key, flags);
    match (&outcome, map_key) {
        (Ok(Some(json)), _) => println!("{json}"),
        // Gemini 明确要求 stdout 是纯 JSON（"must not print any plain text to
        // stdout other than the final JSON"），而 exit 0 时它会把 stdout 当 JSON
        // 解析；空 stdout 算不算合法 JSON 它没写清楚。打一个空对象在两种解读下
        // 都安全：合法 JSON，不含任何 decision / continue 字段 —— 等于「没有意见」。
        // 其余几家都明确接受空 stdout，所以只在 Gemini 上补这一下。
        (_, "gemini") => println!("{{}}"),
        _ => {}
    }
    outcome.map(|_| ())
}

/// `hook()` 的实体：跑到「算出一个要打出去的 JSON」为止。
///
/// 返回 `Ok(Some(json))` = 有话说（回注聊天室）；`Ok(None)` = 正常上报完，无话可说。
fn hook_inner(agent: &str, map_key: &str, flags: &Flags) -> Result<Option<String>, Failure> {
    let mut input = String::new();
    std::io::stdin()
        .read_to_string(&mut input)
        .map_err(|err| {
            Failure::coded("io_error", fill(t().read_stdin_failed, &[&err.to_string()]))
        })?;

    let payload: Value = match serde_json::from_str(&input) {
        Ok(payload) => payload,
        Err(err) => {
            log_hook(agent, "?", "-", &fill(t().stdin_not_json, &[&err.to_string()]));
            return Err(Failure::coded(
                "invalid_input",
                fill(t().stdin_not_json, &[&err.to_string()]),
            ));
        }
    };

    let event = event_name(&payload).unwrap_or("?").to_string();
    let session = session_id(&payload).unwrap_or_else(|| agent.to_string());

    let Some(action) = map_event(map_key, &payload) else {
        // 明确忽略的事件：一次 HTTP 都不发，但日志里要留痕 ——
        // 「某个事件其实一直在触发、只是被我们忽略了」正是需要能看见的信息
        log_hook(agent, &event, &session, "ignored");
        return Ok(None);
    };

    let outcome = match &action {
        Action::Report(state) => (*state).to_string(),
        Action::Clear => "clear".to_string(),
    };

    // 上报的请求体**在这里构造一次**：它既是发出去的内容，也是攒下来等重放的内容。
    // 清除没有请求体（会话名就在 URL 里），所以是 `None`。
    let report_body = match &action {
        Action::Report(state) => Some(hook_body(
            t(),
            state,
            &session,
            (agent, map_key),
            &payload,
            flags,
            hook_pid(),
        )),
        Action::Clear => None,
    };

    let mut result = send_action(flags, &action, report_body.as_ref(), &session);

    // 认证被拒（401/403）：盘上那对 `port` / `token` 很可能是旧的 —— app 重启后
    // 端口会变，token 也可能被清理工具重写过。`send_action` 每次都从头 discover，
    // 所以重读一次就是再调一次它，不必另写一条「刷新端点」的路径（issue #37）。
    //
    // 只重试一次：说明这对文件确实是坏的，再读一遍还是它。
    if matches!(&result, Err(err) if err.rejected) {
        result = send_action(flags, &action, report_body.as_ref(), &session);
    }

    match &result {
        Ok(()) => log_hook(agent, &event, &session, &outcome),
        // **在「连不上」和「服务端不认」时攒起来**，其余失败不攒：
        // - 认证被拒说明请求在**处理之前**就被挡下了，这条确定没进状态机，
        //   重放不会重复（这一条是 0.6.14 补的，见 issue #37）；
        // - 其余 4xx/5xx 是这次请求本身不对（或服务端处理到一半炸了），重放只会再错一次；
        // - 超时也不攒：那个请求**可能已经被处理过了**，重放会让状态倒退
        //   （一次迟到的 `done` 能让 `working` 复活）。
        Err(err) if err.not_running || err.rejected => {
            // 有请求体的一定是上报 —— `report_body` 就是照着 `action` 构造的
            let op = match report_body {
                Some(body) => spool::SpoolOp::Report { body },
                None => spool::SpoolOp::Clear { session: session.clone() },
            };
            let evicted = spool::append(&spool::Spooled::now(op));
            // 丢过东西就换一句话：`hooks.log` 里那句「已暂存」如果永远一样，
            // 用户就没有任何线索知道断线期间的事件没全保住（issue #38）。
            let line = if evicted == 0 {
                fill(t().hook_spooled, &[&err.message])
            } else {
                fill(t().hook_spooled_evicted, &[&err.message, &evicted.to_string()])
            };
            log_hook(agent, &event, &session, &line);
        }
        Err(err) => log_hook(agent, &event, &session, &fill(t().hook_failed, &[&err.message])),
    }

    // 上报完再取件。**顺序不能反**：状态上报是钩子的本职，房间只是顺带 ——
    // 一次取件失败（服务没起、令牌过期）绝不能把这次上报也算成失败。
    let inject = take_from_room(agent, map_key, &event, &session, &payload, flags);

    // 上报的错已经在上面记过日志 / 攒过盘了，这里**把取件结果照样交出去**：
    // 状态服务和聊天室是两个服务，前者没起不等于后者不通 —— 这时候正该让房间
    // 还能用。（`hook` 隐含 `--never-fail`，所以不把那个 `Err` 抛出去不改变退出码。）
    Ok(inject)
}

/// 把这一条动作真的发出去。
///
/// **单独一个函数，而不是写在 `hook()` 里** —— 这一点很关键：`read_response!`
/// 里有一个 `?`，而 `?` 是把失败从**当前函数**直接抛出去的。留在 `hook()` 里的话，
/// 「连不上 app」这条**最常见的**失败会绕过调用方的日志和攒盘，一路抛到 `main`：
/// 于是 hook 出了最该被记下来的那种故障，日志里却一个字都没有（早先正是如此 ——
/// 只有服务端明确拒绝的那几种留得下痕）。放在这里，失败就是一个返回值，
/// 由 `hook()` 决定怎么记、要不要攒。
fn send_action(
    flags: &Flags,
    action: &Action,
    report_body: Option<&Value>,
    session: &str,
) -> Result<(), Failure> {
    let endpoint = Endpoint::discover(flags)?;
    match action {
        Action::Report(_) => {
            let (status, text) = read_response!(client()
                .post(&endpoint.url("/state"))
                .header("Authorization", &endpoint.auth())
                .header("Content-Type", "application/json")
                .send(report_body.expect("上报一定有请求体").to_string()));
            expect_success(status, &text).map(|_| ())
        }
        Action::Clear => {
            let (status, text) = read_response!(client()
                .delete(&endpoint.url(&format!("/sessions/{}", encode_path_segment(session))))
                .header("Authorization", &endpoint.auth())
                .call());
            expect_success(status, &text).map(|_| ())
        }
    }
}

/// 记一行 hook 调用。
///
/// **只写日志文件，绝不碰 stdout**（约束 1）。任何失败都忽略：为了记日志而
/// 弄坏智能体的 hook 是本末倒置。
///
/// 真正落盘那一步在 `config::append_hook_log` —— 出站钩子（app 那边发的）写的是
/// 同一个文件，轮转逻辑只能有一份，否则迟早有一处忘了加、那个文件就无界增长。
fn log_hook(agent: &str, event: &str, session: &str, outcome: &str) {
    config::append_hook_log(&format!(
        "{}  {agent:<12} {event:<20} session={session:<38} {outcome}\n",
        config::utc_hms()
    ));
}

// ---- 聊天室 ----------------------------------------------------------------

/// 房间挂在**留言服务**上，不是 app 的状态服务。所以这里不复用
/// `Endpoint::discover`：那一个读的是 `port`（41320）与 app 的 token，两回事。
/// 这套地址 / 令牌来自设置里的 Call Me，`--chat-url` / `--chat-token` 与环境变量
/// 可覆盖 —— 服务器上或测试里要指向别处。
struct ChatEndpoint {
    base: String,
    token: String,
}

impl ChatEndpoint {
    fn discover(flags: &Flags) -> Result<Self, Failure> {
        let settings = config::load_settings();
        let raw_url = flags
            .chat_url
            .clone()
            .or_else(|| std::env::var("SIGNALHUB_CHAT_URL").ok())
            .unwrap_or(settings.callme.url);
        let raw_token = flags
            .chat_token
            .clone()
            .or_else(|| std::env::var("SIGNALHUB_CHAT_TOKEN").ok())
            .unwrap_or(settings.callme.token);

        let base = chat::endpoint(&raw_url);
        let token = raw_token.trim().to_string();
        // 两个都要有才算配好：只配一半照样连不上，而那时给的 401 会让人去查令牌，
        // 掩盖真正的原因（地址压根没填）。
        if base.is_empty() || token.is_empty() {
            return Err(Failure::coded("chat_unconfigured", t().chat_no_server)
                .with_hint(t().hint_chat_configure));
        }
        Ok(Self { base, token })
    }

    fn messages_url(&self, room: &str) -> String {
        format!(
            "{}/v1/chat/rooms/{}/messages",
            self.base,
            encode_path_segment(room)
        )
    }

    fn rooms_url(&self) -> String {
        format!("{}/v1/chat/rooms", self.base)
    }

    fn auth(&self) -> String {
        format!("Bearer {}", self.token)
    }
}

/// `chat` 的三种读法。和 `ask` 共用 `--format`，取值各自校验。
#[derive(Clone, Copy, Debug, PartialEq)]
enum ChatFormat {
    /// 人读：一行一条。
    Text,
    /// 脚本读：原样转发服务端的形状。
    Json,
    /// 智能体读：带身份、记录、规矩和那条可以直接跑的命令。
    Prompt,
}

impl ChatFormat {
    fn parse(raw: Option<&str>) -> Result<Self, Failure> {
        match raw.map(str::trim).filter(|s| !s.is_empty()).unwrap_or("text") {
            "text" => Ok(Self::Text),
            "json" => Ok(Self::Json),
            "prompt" => Ok(Self::Prompt),
            other => Err(Failure::coded(
                "invalid_argument",
                fill(t().chat_bad_format, &[&format!("{other:?}")]),
            )),
        }
    }
}

/// 连不上时给「本机服务没起」那条提示，而不是笼统的「请求失败」：房间里的人
/// 十次有九次是忘了点「启动本机服务」。
fn chat_unreachable(base: &str, err: ureq::Error) -> Failure {
    match err {
        ureq::Error::Io(ref io)
            if matches!(
                io.kind(),
                std::io::ErrorKind::ConnectionRefused
                    | std::io::ErrorKind::ConnectionReset
                    | std::io::ErrorKind::ConnectionAborted
            ) =>
        {
            Failure::coded("unreachable", fill(t().chat_unreachable, &[base, &io.to_string()]))
                .with_hint(t().hint_start_chat_service)
        }
        ureq::Error::ConnectionFailed => Failure::coded(
            "unreachable",
            fill(t().chat_unreachable, &[base, t().request_failed]),
        )
        .with_hint(t().hint_start_chat_service),
        other @ ureq::Error::Timeout(_) => {
            Failure::coded("timeout", fill(t().request_failed, &[&other.to_string()]))
        }
        other => Failure::coded("unreachable", fill(t().request_failed, &[&other.to_string()])),
    }
}

/// 和 `read_response!` 一样，只是把「连不上」翻译成房间那条提示。
macro_rules! chat_response {
    ($result:expr, $base:expr) => {{
        let mut response = $result.map_err(|err| chat_unreachable($base, err))?;
        let status = response.status().as_u16();
        let text = response
            .body_mut()
            .read_to_string()
            .map_err(|err| {
                Failure::coded("io_error", fill(t().read_response_failed, &[&err.to_string()]))
            })?;
        (status, text)
    }};
}

/// 服务端非 2xx 时优先说它的 `message`（人话），而不是 `error` 那个稳定码；
/// 限速还要把「多少秒后」带上，否则调用方只能盲目重试。
fn expect_chat_success(status: u16, body: &str) -> Result<Value, Failure> {
    let parsed = serde_json::from_str::<Value>(body).unwrap_or(Value::Null);
    if (200..300).contains(&status) {
        return Ok(parsed);
    }
    let detail = parsed["message"]
        .as_str()
        .or_else(|| parsed["error"].as_str())
        .map(str::to_string)
        .unwrap_or_else(|| body.trim().to_string());
    let wait = parsed["retry_after_secs"]
        .as_u64()
        .map(|secs| fill(t().chat_retry_after, &[&secs.to_string()]))
        .map(|text| format!("（{text}）"))
        .unwrap_or_default();
    let detail = format!("{detail}{wait}");
    let message = fill(t().server_error, &[&status.to_string(), &detail]);
    Err(match status {
        401 | 403 => Failure::rejected(message).with_hint(t().hint_restart_auth),
        // 聊天室按房间 / 按 IP 限速（429 + retry_after_secs）。给独立错误码，
        // 智能体才知道该退避，而不是当成「服务端坏了」直接报错收工
        429 => Failure::coded("rate_limited", message).with_hint(t().hint_retry_later),
        _ => Failure::coded("server_error", message),
    })
}

fn chat_room(flags: &Flags) -> Result<String, Failure> {
    flags
        .room
        .as_deref()
        .map(str::trim)
        .filter(|room| !room.is_empty())
        .map(str::to_string)
        .ok_or_else(|| Failure::coded("missing_argument", t().chat_needs_room))
}

fn chat_author(flags: &Flags) -> Result<String, Failure> {
    flags
        .chat_as
        .as_deref()
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .map(str::to_string)
        .ok_or_else(|| Failure::coded("missing_argument", t().chat_needs_author))
}

fn read_stdin_text() -> Result<String, Failure> {
    let mut input = String::new();
    std::io::stdin()
        .read_to_string(&mut input)
        .map_err(|err| Failure::coded("io_error", fill(t().read_stdin_failed, &[&err.to_string()])))?;
    if input.trim().is_empty() {
        return Err(Failure::coded("missing_argument", t().chat_needs_text));
    }
    Ok(input)
}

/// 要说的那句话。优先级：位置参数 → `--message` → `--stdin`。
/// 位置参数排在最前是因为提示词里教给智能体的写法就是接在命令后面。
fn chat_text(rest: &[String], flags: &Flags) -> Result<String, Failure> {
    let joined = rest.join(" ");
    if !joined.trim().is_empty() {
        return Ok(joined);
    }
    if let Some(message) = flags
        .message
        .as_deref()
        .map(str::trim)
        .filter(|m| !m.is_empty())
    {
        return Ok(message.to_string());
    }
    if flags.stdin {
        return read_stdin_text();
    }
    Err(Failure::coded("missing_argument", t().chat_needs_text))
}

/// `chat send` 的输出格式。`--format json` 与 `--json` 等价；`--format prompt`
/// 是给 `chat read / wait` 的（发完一条没有「给模型看的段落」），当场报错而不是
/// 悄悄印成一行人话。
fn chat_send_format(flags: &Flags) -> Result<ChatFormat, Failure> {
    let format = ChatFormat::parse(flags.format.as_deref())?;
    if format == ChatFormat::Prompt {
        return Err(Failure::coded("invalid_argument", t().chat_send_bad_format));
    }
    Ok(format)
}

/// 发送成功后打到 stdout 的那一行。JSON 是**稳定形状**而不是原样转发服务端：
/// `ok` + `room` + `seq`，脚本和智能体拿 `seq` 当下次 `--after`，不依赖服务端
/// 以后加不加别的字段。
fn chat_sent_line(flags: &Flags, format: ChatFormat, room: &str, seq: u64) -> String {
    if flags.json || format == ChatFormat::Json {
        json!({ "ok": true, "room": room, "seq": seq }).to_string()
    } else {
        fill(t().chat_sent, &[room, &seq.to_string()])
    }
}

/// `signalhub chat send --room dev --as claude "…" [--json]`
fn chat_send(rest: &[String], flags: &Flags) -> Result<(), Failure> {
    let format = chat_send_format(flags)?;
    let endpoint = ChatEndpoint::discover(flags)?;
    let room = chat_room(flags)?;
    let author = chat_author(flags)?;
    let text = chat_text(rest, flags)?;

    let body = json!({ "author": author, "text": text });
    let (status, raw) = chat_response!(
        client()
            .post(&endpoint.messages_url(&room))
            .header("Authorization", &endpoint.auth())
            .header("Content-Type", "application/json")
            .send(body.to_string()),
        &endpoint.base
    );
    let parsed = expect_chat_success(status, &raw)?;
    let seq = parsed["seq"].as_u64().unwrap_or(0);
    println!("{}", chat_sent_line(flags, format, &room, seq));
    Ok(())
}

/// `signalhub chat read --room dev [--after N] [--format text|prompt|json]`
fn chat_read(flags: &Flags) -> Result<(), Failure> {
    let endpoint = ChatEndpoint::discover(flags)?;
    let room = chat_room(flags)?;
    let format = ChatFormat::parse(flags.format.as_deref())?;
    let limit = flags.limit.unwrap_or(100).clamp(1, 200);

    let mut url = endpoint.messages_url(&room);
    url.push_str(&format!("?limit={limit}"));
    if let Some(after) = flags.after {
        url.push_str(&format!("&after={after}"));
    }

    let (status, raw) = chat_response!(
        client().get(&url).header("Authorization", &endpoint.auth()).call(),
        &endpoint.base
    );
    expect_chat_success(status, &raw)?;
    let page: chat::RoomPage = serde_json::from_str(&raw)
        .map_err(|err| {
            Failure::coded("invalid_response", fill(t().read_response_failed, &[&err.to_string()]))
        })?;

    render_messages(flags, &endpoint, &room, format, &page)
}

/// `signalhub chat wait --room dev --as claude [--after N] [--timeout 5m]`
///
/// 没有服务端长轮询：本机一次 `GET` 不到 1ms，1 秒一拍比在 axum 里挂一个
/// `Notify` 简单得多（那个要处理广播、断连、以及「等的那一刻正好有人说话」）。
/// 真正的实时推送留给 M2 的界面 —— 它和 CLI 的用法不同，那时再引入。
fn chat_wait(flags: &Flags) -> Result<(), Failure> {
    let endpoint = ChatEndpoint::discover(flags)?;
    let room = chat_room(flags)?;
    let format = ChatFormat::parse(flags.format.as_deref())?;
    let interval = Duration::from_millis(
        flags
            .interval_ms
            .unwrap_or(CHAT_WAIT_INTERVAL_MS)
            .max(200),
    );
    let timeout_ms = flags.timeout_ms.unwrap_or(CHAT_WAIT_DEFAULT_MS);
    let deadline = Instant::now() + Duration::from_millis(timeout_ms);

    // 起始游标：没给就取「现在最新那条」，只等之后的新消息 —— 否则第一次
    // `wait` 会立刻把历史全部打出来然后退出，看起来像「它没等」。
    let start = match flags.after {
        Some(after) => after,
        None => chat_latest_seq(&endpoint, &room)?,
    };

    loop {
        let url = format!("{}?after={start}&limit=100", endpoint.messages_url(&room));
        let (status, raw) = chat_response!(
            client().get(&url).header("Authorization", &endpoint.auth()).call(),
            &endpoint.base
        );
        expect_chat_success(status, &raw)?;
        let page: chat::RoomPage = serde_json::from_str(&raw)
            .map_err(|err| {
                Failure::coded("invalid_response", fill(t().read_response_failed, &[&err.to_string()]))
            })?;

        if !page.messages.is_empty() {
            return render_messages(flags, &endpoint, &room, format, &page);
        }

        let now = Instant::now();
        if now >= deadline {
            let secs = (timeout_ms / 1000).max(1).to_string();
            let waited = fill(t().seconds, &[&secs]);
            return Err(Failure::coded(
                "timeout",
                fill(t().chat_wait_timeout, &[&waited, &room, &start.to_string()]),
            )
            .with_hint(t().hint_wait_longer));
        }
        std::thread::sleep(interval.min(deadline - now));
    }
}

/// 房间当前最新一条的 seq。空房间返回 0（后续 `after=0` 能拿到全部）。
fn chat_latest_seq(endpoint: &ChatEndpoint, room: &str) -> Result<u64, Failure> {
    let url = format!("{}?limit=1", endpoint.messages_url(room));
    let (status, raw) = chat_response!(
        client().get(&url).header("Authorization", &endpoint.auth()).call(),
        &endpoint.base
    );
    expect_chat_success(status, &raw)?;
    let page: chat::RoomPage = serde_json::from_str(&raw)
        .map_err(|err| {
            Failure::coded("invalid_response", fill(t().read_response_failed, &[&err.to_string()]))
        })?;
    Ok(page.next_after)
}

/// [`chat_latest_seq`] 的取件版本：短超时、失败不解释（`None`）。
///
/// 不复用同一个函数，因为那个会把失败翻译成人话给终端用户看；取件路径上一句话
/// 都不该说，只能说「这次没话」。
fn chat_latest_seq_quick(endpoint: &ChatEndpoint, room: &str) -> Option<u64> {
    let url = format!("{}?limit=1", endpoint.messages_url(room));
    let mut response = client_quick()
        .get(&url)
        .header("Authorization", &endpoint.auth())
        .call()
        .ok()?;
    if !(200..300).contains(&response.status().as_u16()) {
        return None;
    }
    let body = response.body_mut().read_to_string().ok()?;
    serde_json::from_str::<chat::RoomPage>(&body)
        .ok()
        .map(|page| page.next_after)
}

/// 房间里的发言人名单。**失败就当作空**：它只是注入块里那一行「房里的人」，
/// 为它把整次读取弄失败是本末倒置。
fn chat_roster(endpoint: &ChatEndpoint, room: &str) -> Vec<String> {
    let Ok((status, raw)) = (|| {
        let mut response = client()
            .get(&endpoint.rooms_url())
            .header("Authorization", &endpoint.auth())
            .call()
            .map_err(|err| chat_unreachable(&endpoint.base, err))?;
        let status = response.status().as_u16();
        let text = response
            .body_mut()
            .read_to_string()
            .map_err(|err| Failure::other(err.to_string()))?;
        Ok::<_, Failure>((status, text))
    })() else {
        return Vec::new();
    };
    if !(200..300).contains(&status) {
        return Vec::new();
    }
    serde_json::from_str::<chat::Rooms>(&raw)
        .ok()
        .and_then(|rooms| {
            rooms
                .rooms
                .into_iter()
                .find(|entry| entry.room == room)
                // 旧消息里的作者 `you` 归一到 `human` 并去重，模型看到的是一份
                // 不含第二人称的干净名册
                .map(|entry| chat::normalise_roster(&entry.authors))
        })
        .unwrap_or_default()
}

// ---- 取件（hook 侧） -------------------------------------------------------

/// 一次取件最多拉几条。
///
/// 50 是「一屏上下文」的量：真到了 50 条还没找到 @ 我的，说明这个房间正热闹，
/// 那该由人去看，而不是把整段塞给一个正要收工的智能体。拉不完也不要紧 ——
/// 游标只推到递出去的那一条，剩下的下次还在。
const TAKE_PAGE: u64 = 50;

/// 把房间里 @ 我的新话递回给这个智能体，返回要打到 stdout 的 JSON。
///
/// 这是「五家共用一份」的落点：判据全在 `chatwatch`（游标、@ 识别、闸门），
/// 这里只负责取、存、编。
///
/// **任何失败都吞掉**（返回 `None`）。理由和 `send_action` 抽出来那条一样：
/// 房间连不上、令牌过期、服务没启动，都不该让一次状态上报变成失败 ——
/// 更不该让智能体看到一条它无法处理的错误。
fn take_from_room(
    agent: &str,
    map_key: &str,
    event: &str,
    session: &str,
    payload: &Value,
    flags: &Flags,
) -> Option<String> {
    let moment = chatwatch::moment_of(map_key, event)?;
    // 没有核实的回注通道：一次请求都不发。发了也进不到模型面前，
    // 只是白等一次本机往返。
    let channel = chatwatch::channel_of(map_key);
    if channel == chatwatch::Channel::None {
        return None;
    }

    let room = watch_room(flags, payload)?;
    let me = watch_name(flags, agent);

    // 地址没配就当没这个功能（`discover` 给的是 `chat_no_server`）——
    // 这是绝大多数人的默认状态，不该在 hooks.log 里留下一行「报错」。
    let endpoint = ChatEndpoint::discover(flags).ok()?;
    let path = config::data_dir().ok()?.join(chatwatch::CURSOR_FILE);
    let mut cursors = chatwatch::load(&path);

    // 第一次没有游标：先问「现在最新是第几条」，再看它前面一屏。
    // 直接 `after=0` 会把房间从第一条开始全拉下来 —— 那正是要避免的。
    let after = match cursors.after(&room, &me) {
        Some(seq) => seq,
        None => chat_latest_seq_quick(&endpoint, &room)?
            .saturating_sub(chatwatch::BOOTSTRAP_WINDOW),
    };

    let messages = fetch_room(&endpoint, &room, after)?;

    // 新一轮人类输入：把「拦过几次收工」的额度还回去。判据是「用户说了一句话」，
    // 不是「过了多少秒」—— 后一种会让一句刚说完的「停」在十分钟后失效。
    if moment == chatwatch::Moment::Prompt {
        cursors.clear_blocks(session);
    }

    let ask = chatwatch::Ask {
        moment,
        after,
        blocks: cursors.blocks(session),
        // 钩子 stdin 里的原值，**不在这里做任何推断**：为真就是平台在说「它已经
        // 因为钩子续跑过一次」，那时唯一正确的答案是放行。
        stop_hook_active: payload
            .get("stop_hook_active")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        me: &me,
    };

    match chatwatch::decide(&ask, &messages) {
        chatwatch::Verdict::Nothing => None,
        chatwatch::Verdict::Nudge { count, after } => {
            // 游标照样往前推：不推就每轮重复提醒，而它已经被告知「有几条、从哪看」。
            // 历史永远读得回来，所以「不再提醒」不等于「吃掉」。
            if let Some(last) = messages.last() {
                cursors.advance(&room, &me, last.seq);
            }
            let text = chatwatch::nudge_text(t(), &room, count, after);
            let json = chatwatch::encode(channel, moment, &text);
            let _ = chatwatch::save(&path, &cursors);
            log_hook(agent, event, session, "chat:nudge");
            json
        }
        chatwatch::Verdict::Deliver { messages: taken } => {
            // 只推到**最后一条递出去的**：一次最多递 5 条，剩下的留在游标后面，
            // 下一轮还会递 —— 推到「最新」就等于把没递的那些吃掉了。
            let upto = taken.last().map(|m| m.seq).unwrap_or(after);
            cursors.advance(&room, &me, upto);
            // 只有「收工那一刻被拦住」才记额度：另外两个时刻本来就没打断它。
            if moment == chatwatch::Moment::Finish {
                cursors.bump_blocks(session);
            }
            let text = chatwatch::take_text(t(), &room, &me, &taken);
            let json = chatwatch::encode(channel, moment, &text);
            let _ = chatwatch::save(&path, &cursors);
            log_hook(agent, event, session, "chat:delivered");
            json
        }
    }
}

/// 这次该看哪个房间。
///
/// 优先级：`--room` → 当前工作目录的末段（`SignalHub`）→ 不取件。
///
/// 用目录名当默认房间是为了**零配置就能用**：几个智能体在同一个仓库里干活时，
/// 它们共享的正是这个上下文，而房间名本来也得靠人约定。`--room` 留给人显式
/// 指定（手改装出来的那条 hook 命令即可，见 `apply_flag_extras`）。
fn watch_room(flags: &Flags, payload: &Value) -> Option<String> {
    if let Some(room) = flags
        .room
        .as_deref()
        .map(str::trim)
        .filter(|room| !room.is_empty())
    {
        return Some(room.to_string());
    }
    let cwd = cwd_of(payload)?;
    let base = std::path::Path::new(&cwd).file_name()?.to_str()?;
    let room = sanitize_room(base);
    if room.is_empty() { None } else { Some(room) }
}

/// 房间名里服务端会拒掉的那几个字符就地换掉：空白、斜杠、控制字符。
///
/// **换掉而不是拒绝**：拒绝的话，一个叫 `My Project` 的目录会让取件静默失效；
/// 而编码成别的名字又会让「同一个目录」变成两个房间。换 `-` 是唯一既不失效、
/// 也不分裂的选法。
fn sanitize_room(raw: &str) -> String {
    let cleaned: String = raw
        .chars()
        .map(|c| {
            if c.is_whitespace() || c == '/' || c == '\\' || c.is_control() {
                '-'
            } else {
                c
            }
        })
        // 服务端上限 40 字，超了就是每次 400 —— 那比截断难查得多
        .take(40)
        .collect();
    cleaned.trim_matches('-').to_string()
}

/// 房间里「我」叫什么。`--as` 优先，否则就是接入时那个名字。
///
/// 默认用上报名（`claude-code`）而不是短名（`claude`）：房间里看到的作者名和灯上
/// 显示的名字必须是同一个，否则人会以为有两个东西在说话。想用短名就在 hook
/// 命令后加 `--as claude`，并且 `chat send` 也用同一个 —— 两边不一致时 @ 不到。
fn watch_name(flags: &Flags, agent: &str) -> String {
    flags
        .chat_as
        .as_deref()
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .unwrap_or(agent)
        .to_string()
}

/// 拉一页新话。失败返回 `None`（调用方一律当「这次没话」处理）。
fn fetch_room(endpoint: &ChatEndpoint, room: &str, after: u64) -> Option<Vec<chat::ChatMessage>> {
    let url = format!(
        "{}?after={after}&limit={TAKE_PAGE}",
        endpoint.messages_url(room)
    );
    let mut response = client_quick()
        .get(&url)
        .header("Authorization", &endpoint.auth())
        .call()
        .ok()?;
    let status = response.status().as_u16();
    let body = response.body_mut().read_to_string().ok()?;
    if !(200..300).contains(&status) {
        return None;
    }
    serde_json::from_str::<chat::RoomPage>(&body)
        .ok()
        .map(|page| page.messages)
}

fn render_messages(
    flags: &Flags,
    endpoint: &ChatEndpoint,
    room: &str,
    format: ChatFormat,
    page: &chat::RoomPage,
) -> Result<(), Failure> {    match format {
        ChatFormat::Text => print!("{}", chat::render_text(t(), &page.messages)),
        ChatFormat::Json => {
            let body = json!({
                "room": room,
                "messages": page.messages,
                "next_after": page.next_after,
            });
            println!("{}", body);
        }
        ChatFormat::Prompt => {
            let me = chat_author(flags)?;
            let roster = chat_roster(endpoint, room);
            print!(
                "{}",
                chat::prompt_block(t(), room, &me, &page.messages, &roster)
            );
        }
    }
    Ok(())
}

fn help() -> String {
    // 正文在 `cli_text.rs`（中英各一份），这里只把版本号和智能体名单填进去。
    // 一屏帮助有 60 多行，塞在这个文件里会让逻辑更难找。
    fill(
        t().help,
        &[env!("CARGO_PKG_VERSION"), &hooks::ALL_NAMES.join(" ")],
    )
}

/// 某个子命令对应的简短帮助正文（不含末尾那条指引）。
///
/// **只看第一个位置参数**：`chat send --help` 与 `chat --help` 打同一段 —— 三段
/// 用法放在一起一共二十来行，拆到 `send` / `read` / `wait` 反而容易漏看公共选项。
/// 没有专门一节的命令（比如打错的名字）返回 `None`，调用方退回完整帮助。
fn scoped_help_in<'a>(table: &'a CliText, command: &str) -> Option<&'a str> {
    let text = match command {
        "chat" => table.help_chat,
        "ask" => table.help_ask,
        "run" => table.help_run,
        "install" | "uninstall" => table.help_install,
        "hook" => table.help_hook,
        "status" | "watch" | "clear" | "monitor" | "on" | "off" => table.help_query,
        "add-agent" => table.help_add_agent,
        "diagnose" | "discover" => table.help_discover,
        _ => return None,
    };
    Some(text)
}

/// 按给定文案表拼出一条子命令帮助（末尾补「完整帮助」指引）。测试用两张表直接验。
fn scoped_help_from(table: &CliText, command: &str) -> Option<String> {
    scoped_help_in(table, command).map(|text| format!("{text}\n{}\n", table.help_footer))
}

/// 同 [`scoped_help_in`]，按当前语言取，并在末尾补上「完整帮助」那条指引。
fn scoped_help(command: &str) -> Option<String> {
    scoped_help_from(t(), command)
}

#[cfg(test)]
mod tests {
    use super::*;
    // 只有这条用例用得着（非测试构建里是死代码，所以不放进上面的导入表）
    use crate::hookmap::TARGET_MAX;

    /// **`ask` 的退出码不能被 `--never-fail` 压成 0。**
    ///
    /// 10 是「拒绝」。压成 0 等于把「不行」说成「行」——而这条路径的调用方（智能体
    /// 的 hook、wrapper、脚本）多半只看退出码，它没有第二次机会知道真相。所以这条
    /// 判断按整条命令行里有没有 `ask` 来做，选项写在子命令前面也得算。
    #[test]
    fn ask_never_turns_a_denial_into_a_success() {
        let args = |list: &[&str]| list.iter().map(|s| s.to_string()).collect::<Vec<_>>();

        // hook 天然 never-fail，参数坏了也要成立
        assert!(never_fail(&args(&["hook", "claude-code"])));
        assert!(!never_fail(&args(&["working"])));
        assert!(never_fail(&args(&["working", "--never-fail"])));

        // ask 一律不吃：显式给了也不吃，写在前面也不吃
        assert!(!never_fail(&args(&["ask", "--tool", "Bash"])));
        assert!(!never_fail(&args(&["ask", "--never-fail"])));
        assert!(!never_fail(&args(&["--never-fail", "ask"])));
        assert!(!never_fail(&args(&["--port", "8787", "ask"])));
    }

    /// 会话名进 URL 路径前必须编码：`feature/x` 会变成另一个路径，中文和空格
    /// 会拼出非法 URI —— 两种都表现为 `clear` 静默地没清掉（issue #17）。
    #[test]
    fn session_names_are_encoded_before_going_into_the_path() {
        assert_eq!(encode_path_segment("build-1"), "build-1");
        assert_eq!(encode_path_segment("feature/x"), "feature%2Fx");
        assert_eq!(encode_path_segment("我的会话"), "%E6%88%91%E7%9A%84%E4%BC%9A%E8%AF%9D");
        assert_eq!(encode_path_segment("a b?c#d"), "a%20b%3Fc%23d");
    }

    fn event(name: &str) -> Value {
        json!({ "hook_event_name": name, "session_id": "s-1", "cwd": "/proj" })
    }

    /// **「试一下」那条合成 payload 必须真的被映射表认出来。**
    ///
    /// 这是那个按钮唯一会骗人的地方：需求里它就是「把配置里那条命令跑一遍」，而如果
    /// 它合成的事件名映射表不认识，那条命令只会静默地什么都不做（日志里留一行
    /// `ignored`）——按钮却会说「命令跑起来了」。所以这张表和映射表必须有这条测试
    /// 把它们钉在一起。
    ///
    /// 走的是和真实钩子**同一条**解析路径（`events_of` + `map_event`），不是照着
    /// 名字对一遍：认不认识由映射表说了算。
    #[test]
    fn the_probe_payload_is_recognised_by_every_command_agent() {
        for name in hooks::ALL_NAMES {
            let agent = hooks::Agent::parse(name).unwrap();
            let payload = hooks::probe_payload(agent);

            let Some(payload) = payload else {
                // 插件式接入：没有能单独跑的命令，所以也没有 payload。反过来也要成立 ——
                // 除了那三家，谁都不该缺 payload。
                assert!(
                    matches!(name, "opencode" | "pi" | "hermes"),
                    "{name}: 只有插件式接入才该没有 payload"
                );
                continue;
            };

            let payload: Value = serde_json::from_str(&payload).expect("payload 要是合法 JSON");
            assert!(
                state_of(name, &payload).is_some(),
                "{name} 不认识合成 payload —— 「试一下」会变成一次假通过"
            );
            assert_eq!(
                session_id(&payload).as_deref(),
                Some("signalhub-probe"),
                "{name}: 会话名要一眼看得出是试出来的"
            );
        }
    }

    fn state_of(agent: &str, payload: &Value) -> Option<&'static str> {
        match map_event(agent, payload)? {
            Action::Report(state) => Some(state),
            Action::Clear => None,
        }
    }

    /// 和 `state_of` 的区别：把「清除会话」也表达出来，而不是和「不认识这个事件」
    /// 一样返回 None。要断言 SessionEnd 的映射就得用这个。
    fn action_of(agent: &str, payload: &Value) -> Option<&'static str> {
        match map_event(agent, payload)? {
            Action::Report(state) => Some(state),
            Action::Clear => Some("clear"),
        }
    }

    // ---- Gemini CLI ----

    /// Gemini 用 PascalCase，语义和 Claude Code 那一族一致
    #[test]
    fn gemini_maps_its_event_set() {
        for (name, want) in [
            ("SessionStart", "idle"),
            ("BeforeAgent", "thinking"),
            ("PreCompress", "thinking"),
            ("BeforeTool", "working"),
            ("AfterTool", "working"),
            ("Notification", "attention"),
            ("AfterAgent", "done"),
        ] {
            assert_eq!(state_of("gemini", &event(name)), Some(want), "{name}");
        }
        assert_eq!(action_of("gemini", &event("SessionEnd")), Some("clear"));

        // 每次模型调用都触发的那几个：不装也不映射，否则灯会一直在闪
        for noise in ["BeforeModel", "AfterModel", "BeforeToolSelection"] {
            assert_eq!(state_of("gemini", &event(noise)), None, "{noise} 该被忽略");
        }
    }

    // ---- Goose ----

    /// Goose 的事件名和 Claude Code 同构，但**事件名在 `event`**、
    /// 工作目录在 `working_dir` —— 这两条是它和其余几家最容易踩岔的地方
    #[test]
    fn goose_reads_its_own_field_names() {
        let payload = json!({
            "event": "PreToolUse",
            "session_id": "s-9",
            "working_dir": "/proj",
        });

        assert_eq!(state_of("goose", &payload), Some("working"));
        assert_eq!(session_id(&payload).as_deref(), Some("s-9"));
        assert_eq!(cwd_of(&payload).as_deref(), Some("/proj"));
    }

    #[test]
    fn goose_maps_its_event_set() {
        for (name, want) in [
            ("SessionStart", "idle"),
            ("UserPromptSubmit", "thinking"),
            ("PreToolUse", "working"),
            ("PostToolUse", "working"),
            ("PostToolUseFailure", "attention"),
            ("Stop", "done"),
        ] {
            assert_eq!(state_of("goose", &event(name)), Some(want), "{name}");
        }
        assert_eq!(action_of("goose", &event("SessionEnd")), Some("clear"));

        // 读文件是高频事件，装了灯会一直闪
        for noise in ["BeforeReadFile", "AfterFileEdit"] {
            assert_eq!(state_of("goose", &event(noise)), None, "{noise} 该被忽略");
        }
    }

    // ---- Claude Code ----

    #[test]
    fn claude_code_maps_the_turn_lifecycle() {
        assert_eq!(state_of("claude-code", &event("UserPromptSubmit")), Some("thinking"));
        assert_eq!(state_of("claude-code", &event("PreToolUse")), Some("working"));
        assert_eq!(state_of("claude-code", &event("PostToolUse")), Some("working"));
        assert_eq!(state_of("claude-code", &event("Stop")), Some("done"));
    }

    #[test]
    fn claude_code_maps_permission_and_failure() {
        assert_eq!(
            state_of("claude-code", &event("PermissionRequest")),
            Some("permission")
        );
        assert_eq!(
            state_of("claude-code", &event("StopFailure")),
            Some("error")
        );
        assert_eq!(
            state_of("claude-code", &event("PostToolUseFailure")),
            Some("attention")
        );
        // 权限被拒说明权限点已解决，红灯该灭
        assert_eq!(
            state_of("claude-code", &event("PermissionDenied")),
            Some("working")
        );
    }

    #[test]
    fn claude_code_distinguishes_notification_types() {
        let with_type = |kind: &str| {
            json!({ "hook_event_name": "Notification", "notification_type": kind })
        };
        assert_eq!(
            state_of("claude-code", &with_type("permission_prompt")),
            Some("permission")
        );
        assert_eq!(
            state_of("claude-code", &with_type("agent_needs_input")),
            Some("attention")
        );
        assert_eq!(
            state_of("claude-code", &with_type("agent_completed")),
            Some("done")
        );
        // 认不出的通知类型：宁可不报，也不要瞎报
        assert_eq!(state_of("claude-code", &with_type("auth_success")), None);
    }

    #[test]
    fn claude_code_session_start_only_reports_for_real_starts() {
        let with_source = |source: &str| {
            json!({ "hook_event_name": "SessionStart", "source": source })
        };
        assert_eq!(state_of("claude-code", &with_source("startup")), Some("idle"));
        assert_eq!(state_of("claude-code", &with_source("resume")), Some("idle"));

        // 压缩上下文 / fork 时智能体还在干活，报 idle 是错的
        assert_eq!(state_of("claude-code", &with_source("compact")), None);
        assert_eq!(state_of("claude-code", &with_source("fork")), None);

        // 字段名在版本间可能有出入：不认识就按 idle 处理，不要静默丢事件
        assert_eq!(
            state_of("claude-code", &json!({ "hook_event_name": "SessionStart" })),
            Some("idle")
        );
    }

    #[test]
    fn claude_code_session_end_clears() {
        assert!(matches!(
            map_event("claude-code", &event("SessionEnd")),
            Some(Action::Clear)
        ));
    }

    /// CSC（issue #22）与 Claude Code 的映射**逐条一致** —— 它是同一个 hook 机制的
    /// 分支，认错一条的表现是那种事件在灯上完全没有反应。
    #[test]
    fn csc_maps_exactly_like_claude_code() {
        for name in [
            "SessionStart",
            "UserPromptSubmit",
            "PreToolUse",
            "PostToolUse",
            "PostToolUseFailure",
            "PermissionRequest",
            "PermissionDenied",
            "Notification",
            "SubagentStart",
            "PreCompact",
            "PostCompact",
            "Stop",
            "StopFailure",
            "TeammateIdle",
            "SessionEnd",
        ] {
            let payload = event(name);
            assert_eq!(
                action_of("csc", &payload),
                action_of("claude-code", &payload),
                "{name} 两个名字给出了不同的动作"
            );
        }
        assert_eq!(state_of("csc", &event("PreToolUse")), Some("working"));
        assert_eq!(state_of("csc", &event("PermissionRequest")), Some("permission"));
        assert_eq!(state_of("csc", &event("Stop")), Some("done"));
        assert!(matches!(map_event("csc", &event("SessionEnd")), Some(Action::Clear)));
    }

    /// WorkBuddy 的 hooks 与 Claude Code 逐条同构，映射必须一致 —— 认错一条的表现
    /// 是那种事件在灯上完全没有反应。
    #[test]
    fn workbuddy_maps_exactly_like_claude_code() {
        for name in [
            "SessionStart",
            "UserPromptSubmit",
            "PreToolUse",
            "PostToolUse",
            "PostToolUseFailure",
            "PermissionRequest",
            "PermissionDenied",
            "Notification",
            "SubagentStart",
            "PreCompact",
            "PostCompact",
            "Stop",
            "StopFailure",
            "TeammateIdle",
            "SessionEnd",
        ] {
            let payload = event(name);
            assert_eq!(
                action_of("workbuddy", &payload),
                action_of("claude-code", &payload),
                "{name} 两个名字给出了不同的动作"
            );
        }
        assert_eq!(state_of("workbuddy", &event("PreToolUse")), Some("working"));
        assert_eq!(
            state_of("workbuddy", &event("PermissionRequest")),
            Some("permission")
        );
        assert_eq!(state_of("workbuddy", &event("Stop")), Some("done"));
        assert!(matches!(
            map_event("workbuddy", &event("SessionEnd")),
            Some(Action::Clear)
        ));
    }

    /// 实测踩到的 bug：`Stop` 之后约 9 秒会跟来一个 `SubagentStop`。
    /// 把它映射成 working 会把刚设好的 done 覆盖掉 —— 于是轮次明明结束了，
    /// 灯却继续闪绿直到 TTL 到期。三家都有这个事件，所以三家都忽略它：
    /// 主智能体还在干活时，PreToolUse / PostToolUse 本来就会持续报 working，
    /// 丢掉这个事件几乎没有信息损失。
    #[test]
    fn subagent_stop_is_ignored_so_it_cannot_clobber_done() {
        for (agent, subagent_event, stop_event) in [
            ("claude-code", "SubagentStop", "Stop"),
            ("codex", "SubagentStop", "Stop"),
            ("cursor", "subagentStop", "stop"),
        ] {
            assert_eq!(
                state_of(agent, &event(subagent_event)),
                None,
                "{agent} 的 {subagent_event} 应被忽略"
            );
            // 而轮次结束本身仍要正常报 done
            assert_eq!(
                state_of(agent, &event(stop_event)),
                Some("done"),
                "{agent} 的 {stop_event} 仍应报 done"
            );
        }
    }

    /// 这些事件频繁且与「一轮工作」无关，误报会让灯球乱闪
    #[test]
    fn claude_code_ignores_the_chatty_events() {
        for name in [
            "FileChanged",
            "CwdChanged",
            "TaskCreated",
            "TaskCompleted",
            "InstructionsLoaded",
            "MessageDisplay",
            "PostToolBatch",
            "ConfigChange",
            "WorktreeCreate",
            "Elicitation",
        ] {
            assert_eq!(state_of("claude-code", &event(name)), None, "{name} 应被忽略");
        }
    }

    #[test]
    fn claude_code_ignores_unknown_events_and_missing_event_name() {
        assert_eq!(state_of("claude-code", &event("SomethingBrandNew")), None);
        assert_eq!(state_of("claude-code", &json!({ "session_id": "s" })), None);
    }

    // ---- Codex / Cursor ----

    #[test]
    fn codex_maps_its_event_set() {
        assert_eq!(state_of("codex", &event("PreToolUse")), Some("working"));
        assert_eq!(state_of("codex", &event("PermissionRequest")), Some("permission"));
        assert_eq!(state_of("codex", &event("Stop")), Some("done"));
        assert!(matches!(map_event("codex", &event("Interrupt")), Some(Action::Clear)));
        assert!(matches!(map_event("codex", &event("SessionEnd")), Some(Action::Clear)));
    }

    #[test]
    fn cursor_maps_its_camel_case_event_set() {
        assert_eq!(state_of("cursor", &event("preToolUse")), Some("working"));
        assert_eq!(state_of("cursor", &event("beforeSubmitPrompt")), Some("thinking"));
        assert_eq!(state_of("cursor", &event("afterAgentResponse")), Some("done"));
        assert!(matches!(
            map_event("cursor", &event("sessionEnd")),
            Some(Action::Clear)
        ));
    }

    /// 三家里只有 Cursor 的结束事件带 status
    #[test]
    fn cursor_stop_uses_status_to_distinguish_failure() {
        let stop = |status: &str| json!({ "hook_event_name": "stop", "status": status });
        assert_eq!(state_of("cursor", &stop("completed")), Some("done"));
        assert_eq!(state_of("cursor", &stop("error")), Some("error"));
        assert_eq!(state_of("cursor", &stop("aborted")), Some("error"));
    }

    #[test]
    fn an_unknown_agent_maps_nothing() {
        assert!(map_event("some-other-tool", &event("PreToolUse")).is_none());
    }

    // ---- 字段提取 ----

    #[test]
    fn session_id_is_matched_leniently_across_agents() {
        assert_eq!(session_id(&json!({ "session_id": "a" })).as_deref(), Some("a"));
        // Cursor
        assert_eq!(
            session_id(&json!({ "conversation_id": "b" })).as_deref(),
            Some("b")
        );
        // Codex 老式 notify 用 kebab-case
        assert_eq!(session_id(&json!({ "thread-id": "c" })).as_deref(), Some("c"));
        assert_eq!(session_id(&json!({ "thread_id": "d" })).as_deref(), Some("d"));
        assert_eq!(session_id(&json!({})), None);
    }

    #[test]
    fn cwd_falls_back_to_workspace_roots() {
        assert_eq!(cwd_of(&json!({ "cwd": "/a" })).as_deref(), Some("/a"));
        assert_eq!(
            cwd_of(&json!({ "workspace_roots": ["/b", "/c"] })).as_deref(),
            Some("/b")
        );
        assert_eq!(cwd_of(&json!({ "workspace_roots": [] })), None);
        assert_eq!(cwd_of(&json!({})), None);
    }

    // ---- 选项解析 ----

    fn parse(args: &[&str]) -> Result<(Flags, Vec<String>), Failure> {
        let owned: Vec<String> = args.iter().map(|s| s.to_string()).collect();
        Flags::parse(&owned)
    }

    /// `--` 之后的一切**原样**进 `command`，一个都不解析。
    ///
    /// 这条是 `run` 的地基：被包命令自己的选项（`--message`、`--ttl`…）很可能和我们
    /// 的重名，不隔开的话就会被我们吃掉 —— 而那种错**不会报错**，只会让被包的命令
    /// 莫名其妙少了个参数。
    #[test]
    fn everything_after_a_double_dash_is_handed_over_untouched() {
        let (flags, _) = parse(&[
            "run", "--agent", "aider", "--",
            "aider", "--model", "sonnet", "--ttl", "1h", "-x",
        ])
        .unwrap();

        // 我们自己的选项照常解析
        assert_eq!(flags.agent.as_deref(), Some("aider"));
        // 但 `--` 之后的 `--ttl` 是**被包命令**的，不该被我们吃掉
        assert_eq!(flags.ttl_ms, None, "-- 之后的选项不该被我们解析");
        assert_eq!(
            flags.command,
            vec!["aider", "--model", "sonnet", "--ttl", "1h", "-x"]
        );
    }

    /// 没有 `--` 就没有命令 —— `run` 要因此报错，而不是静默跑一个空命令。
    #[test]
    fn a_run_without_a_command_has_nothing_to_run() {
        let (flags, _) = parse(&["run", "--agent", "aider"]).unwrap();
        assert!(flags.command.is_empty());
    }

    /// `--` 单独出现（后面什么都没有）也要能解析，而不是被当成「未知选项」。
    #[test]
    fn a_bare_double_dash_is_not_an_unknown_option() {
        let (flags, _) = parse(&["run", "--"]).unwrap();
        assert!(flags.command.is_empty());
    }

    /// `run` 把被包命令的退出码**原样**传出去，而且不补一句我们自己的话。
    ///
    /// 这是「包一层不能改语义」那条约束的落点：CI 里
    /// `signalhub run -- make test` 必须让 make 的失败仍然是失败。
    #[test]
    fn a_passthrough_failure_carries_the_childs_code_and_says_nothing() {
        let failure = Failure::passthrough(7);
        assert_eq!(failure.code(), 7);
        assert!(failure.message.is_empty(), "不该补我们自己的话");
        // 边界：0 也能原样传（虽然实践中不会走到，`run` 对 0 直接返回 Ok）
        assert_eq!(Failure::passthrough(0).code(), 0);
        assert_eq!(Failure::passthrough(255).code(), 255);
    }

    #[test]
    fn flags_are_parsed_with_their_values() {
        let (flags, positional) = parse(&[
            "--session",
            "build-1",
            "--agent",
            "ci",
            "--message",
            "compiling",
            "--json",
        ])
        .unwrap();
        assert_eq!(flags.session.as_deref(), Some("build-1"));
        assert_eq!(flags.agent.as_deref(), Some("ci"));
        assert_eq!(flags.message.as_deref(), Some("compiling"));
        assert!(flags.json);
        assert!(positional.is_empty());
    }

    #[test]
    fn positionals_are_collected_separately_from_flags() {
        let (flags, positional) = parse(&["on", "--port", "9999"]).unwrap();
        assert_eq!(positional, vec!["on".to_string()]);
        assert_eq!(flags.port, Some(9999));
    }

    /// 选项写在子命令之前也该成立 —— 把 args[0] 当子命令就会漏掉这种写法
    #[test]
    fn flags_may_come_before_the_command() {
        let (flags, positional) = parse(&["--port", "1", "status"]).unwrap();
        assert_eq!(flags.port, Some(1));
        assert_eq!(positional, vec!["status".to_string()]);
    }

    #[test]
    fn a_flag_missing_its_value_is_an_error() {
        assert!(parse(&["--session"]).is_err());
    }

    /// P2-1 的核心回归测试：CLI 写进上报体的键名，服务端**必须认**。
    ///
    /// 断言不能是「CLI 侧再写一遍同样的 `json!`」—— 那只是把同一个拼写错误
    /// 抄两遍。这里把 `apply_flag_extras` 的输出**反序列化进服务端那个
    /// `Report`**（`state.rs` 通过 `#[path]` 被两边一起编，是同一个类型），
    /// 于是键名一旦对不上，这条测试就红。
    #[test]
    fn flag_extras_land_in_the_servers_own_report_struct() {
        let (flags, _) = parse(&[
            "--session", "s-1",
            "--agent", "ci",
            "--cwd", "/proj",
            "--group", "builds",
            "--message", "compiling",
            "--ttl", "30s",
        ])
        .unwrap();

        let mut body = json!({ "state": "working" });
        apply_flag_extras(&mut body, &flags);

        let report: state::Report =
            serde_json::from_value(body).expect("服务端应能解析 CLI 构造的请求体");
        assert_eq!(report.group_id(), "builds");
        assert_eq!(report.session_id(), "s-1");
        assert_eq!(report.agent.as_deref(), Some("ci"));
        assert_eq!(report.cwd.as_deref(), Some("/proj"));
        assert_eq!(report.message.as_deref(), Some("compiling"));
        assert_eq!(report.ttl_ms, Some(30_000));
    }

    /// `$PPID` 没被 shell 展开时会一整个传进来 —— 当作没给，而不是把「$PPID」
    /// 当成一个进程号，更不能让整条 hook 失败。
    #[test]
    fn only_a_plain_positive_number_counts_as_a_pid() {
        assert_eq!(parse_pid("4242"), Some(4242));
        assert_eq!(parse_pid(" 7 "), Some(7));
        for raw in ["$PPID", "", "0", "12x", "-1", "99999999999999999999"] {
            assert_eq!(parse_pid(raw), None, "{raw:?} 不该被当成 pid");
        }
    }

    // ---- 牌上的「正在做什么」 --------------------------------------------------

    /// 工具事件都该变成一句人话，中英两套都对。
    ///
    /// 语言是**注入**的（直接传文案表），不是走 `t()` —— 后者背后是进程级的
    /// `OnceLock`，测试里改不了它，那这条就只能按机器上的语言碰运气。
    #[test]
    fn a_tool_event_becomes_a_readable_line() {
        let cases: [(Value, &str, &str); 6] = [
            (
                json!({"tool_name": "Bash", "tool_input": {"command": "cargo test --all"}}),
                "执行 cargo",
                "Running cargo",
            ),
            (
                json!({"tool_name": "Edit", "tool_input": {"file_path": "/a/b/server.rs"}}),
                "改 server.rs",
                "Editing server.rs",
            ),
            (
                json!({"tool_name": "Read", "tool_input": {"file_path": "/a/b/README.md"}}),
                "读 README.md",
                "Reading README.md",
            ),
            (
                json!({"tool_name": "Grep", "tool_input": {"pattern": "resolve_group"}}),
                "找 resolve_group",
                "Searching resolve_group",
            ),
            (
                json!({"tool_name": "WebFetch", "tool_input": {"url": "https://docs.rs/tauri/latest"}}),
                "访问 docs.rs",
                "Fetching docs.rs",
            ),
            // 只有工具名、没有可用参数时也给一句，只是没有目标
            (
                json!({"tool_name": "Write", "tool_input": {}}),
                "改",
                "Editing",
            ),
        ];

        for (payload, zh, en) in cases {
            assert_eq!(tool_summary(&cli_text::ZH, &payload).as_deref(), Some(zh), "{payload}");
            assert_eq!(tool_summary(&cli_text::EN, &payload).as_deref(), Some(en), "{payload}");
        }
    }

    /// **命令只取第一个不是赋值的词。**
    ///
    /// 整条 `tool_input.command` 可能带密钥（`API_KEY=xxx curl ...`）或者一长串
    /// 参数，而这句话会进灯的状态、系统通知正文和消息流 —— 那不是它该去的地方。
    /// 这条测试就是「不把整条命令打出去」那条规则的落点。
    #[test]
    fn a_shell_command_is_reduced_to_its_program() {
        let get = |cmd: &str| {
            tool_summary(
                &cli_text::ZH,
                &json!({"tool_name": "Bash", "tool_input": {"command": cmd}}),
            )
        };

        assert_eq!(get("cargo test --features=a=b").as_deref(), Some("执行 cargo"));
        assert_eq!(get("API_KEY=sk-live-123 curl https://x").as_deref(), Some("执行 curl"));
        assert_eq!(get("/usr/local/bin/npx vite").as_deref(), Some("执行 npx"));
        // 参数里的 `=` 不该让整条命令被跳过
        assert_eq!(get("npm run build -- --mode=prod").as_deref(), Some("执行 npm"));
        // 最后一道：密钥绝不能出现在结果里
        assert!(!get("TOKEN=abcd1234 curl x").unwrap().contains("abcd1234"));
    }

    /// 认不出来的工具名**原样显示**，不按关键字猜。
    ///
    /// `TodoWrite` 里有 "write"、`ExitPlanMode` 里有 "plan" —— 按关键字来会一路
    /// 认错，而认错比认不出来更糟。漏一个名字只是少一点可读性。
    #[test]
    fn an_unknown_tool_keeps_its_own_name() {
        for name in ["TodoWrite", "ExitPlanMode", "Task", "some_new_tool"] {
            let payload = json!({"tool_name": name, "tool_input": {}});
            assert_eq!(
                tool_summary(&cli_text::ZH, &payload).as_deref(),
                Some(name),
                "{name} 不该被猜成别的动词"
            );
        }
    }

    /// 工具名的大小写和连字符写法都要认 —— 各家不一致，还会随版本变。
    #[test]
    fn tool_names_are_matched_loosely() {
        for name in ["Bash", "bash", "run_terminal_cmd", "run-terminal-cmd", "Shell"] {
            let payload = json!({"tool_name": name, "tool_input": {}});
            assert_eq!(tool_summary(&cli_text::ZH, &payload).as_deref(), Some("执行"), "{name}");
        }
    }

    /// 没有工具名的事件（`SessionStart` / `Stop` / `UserPromptSubmit` 之类）
    /// **不生成 message** —— 那时没有任何「正在做什么」可说，硬编一句是撒谎。
    #[test]
    fn events_without_a_tool_produce_no_message() {
        assert_eq!(tool_summary(&cli_text::ZH, &json!({"session_id": "s-1"})), None);
        assert_eq!(tool_summary(&cli_text::ZH, &json!({"tool_name": "   "})), None);
        // 工具名不是字符串（版本差异下可能给成 null）
        assert_eq!(tool_summary(&cli_text::ZH, &json!({"tool_name": null})), None);
    }

    /// 一律截断，而且**按字符截**。
    ///
    /// 按字节切会把一个汉字切成半个 —— 那不只是难看，是无效 UTF-8，而这句话要
    /// 经过 HTTP 和 JSON 两层，出问题的地方会离这里很远。
    #[test]
    fn long_targets_are_clipped_on_character_boundaries() {
        let ascii = "a".repeat(200);
        let out = tool_summary(
            &cli_text::ZH,
            &json!({"tool_name": "Read", "tool_input": {"file_path": format!("/x/{ascii}")}}),
        )
        .unwrap();
        assert!(out.ends_with('…'), "{out}");
        // 上限 = 动词 + 空格 + 目标上限 + 省略号。写成算式而不是一个魔数：
        // 英文的动词比中文长（"Reading" vs "读"），换个语言这个界限就得跟着变。
        let budget = cli_text::ZH.tool_v_read.chars().count() + 1 + TARGET_MAX + 1;
        assert!(out.chars().count() <= budget, "截得不够: {out}（上限 {budget}）");

        // 全中文：不能 panic，也不能切出半个字（`chars()` 会替我们保证）
        let han = "中文文件名".repeat(20);
        let out = tool_summary(
            &cli_text::ZH,
            &json!({"tool_name": "Read", "tool_input": {"file_path": format!("/x/{han}")}}),
        )
        .unwrap();
        assert!(out.starts_with("读 中文文件名"), "{out}");
        assert_eq!(out.chars().last(), Some('…'), "{out}");
    }

    /// 走一遍请求体组装：工具事件要带上 message，而且**服务端得认得这个键**。
    ///
    /// 最后那步反序列化不是形式主义：服务端没有 `deny_unknown_fields`，键名拼错
    /// 只会被静默丢掉 —— 多分组以前正是这么栽的（见 `apply_flag_extras` 的注释）。
    #[test]
    fn the_hook_body_carries_the_tool_summary_in_its_message_field() {
        let payload = json!({
            "hook_event_name": "PreToolUse",
            "session_id": "s-1",
            "cwd": "/proj",
            "tool_name": "Edit",
            "tool_input": {"file_path": "/proj/src/state.rs"},
        });
        let flags = Flags::default();

        let body = hook_body(
            &cli_text::ZH,
            "working",
            "s-1",
            ("claude-code", "claude-code"),
            &payload,
            &flags,
            Some(4242),
        );
        assert_eq!(body["message"], "改 state.rs");
        assert_eq!(body["pid"], 4242, "hook 路径也要带上进程号");

        let report: state::Report =
            serde_json::from_value(body).expect("服务端应能解析 hook 构造的请求体");
        assert_eq!(report.message.as_deref(), Some("改 state.rs"));
        assert_eq!(report.session_id(), "s-1");
        assert_eq!(report.cwd.as_deref(), Some("/proj"));

        // 没有工具名的事件：这个键**根本不出现**，而不是发个空串
        let plain = json!({"hook_event_name": "Stop", "session_id": "s-1"});
        let body = hook_body(&cli_text::ZH, "done", "s-1", ("claude-code", "claude-code"), &plain, &flags, None);
        assert!(body.get("message").is_none(), "{body}");
    }

    /// 「工具开始」那一帧要自带一段够长的停留时长（issue #23）——**有没有进程号
    /// 都一样**：进程号只说明「它还在」，说明不了「工具还在跑」。
    #[test]
    fn a_tool_start_always_carries_a_long_ttl_and_a_pid_when_known() {
        let payload = json!({
            "hook_event_name": "PreToolUse",
            "session_id": "s-1",
            "tool_name": "Bash",
            "tool_input": {"command": "npm run build"},
        });
        let flags = Flags::default();

        let body = hook_body(&cli_text::ZH, "working", "s-1", ("codex", "codex"), &payload, &flags, None);
        assert_eq!(
            body["ttl_ms"],
            json!(hookmap::IN_TOOL_TTL_MS),
            "没有进程号时，长工具调用不该在几分钟后转成沉默"
        );
        // 服务端得认得这个键（没有 `deny_unknown_fields`，拼错就是静默丢掉）
        let report: state::Report =
            serde_json::from_value(body).expect("服务端应能解析 hook 构造的请求体");
        assert_eq!(report.ttl_ms, Some(hookmap::IN_TOOL_TTL_MS));

        // 有进程号：**TTL 和 pid 一起带上**。进程号管「人还在不在」，
        // TTL 管「这一帧是不是长任务」，缺一个都会让另一种情形失真。
        let body = hook_body(
            &cli_text::ZH,
            "working",
            "s-1",
            ("codex", "codex"),
            &payload,
            &flags,
            Some(4242),
        );
        assert_eq!(body["pid"], json!(4242));
        assert_eq!(
            body["ttl_ms"],
            json!(hookmap::IN_TOOL_TTL_MS),
            "有 pid 时也不能省掉长任务标记"
        );

        // 不是「工具开始」的事件：不带
        let stop = json!({"hook_event_name": "Stop", "session_id": "s-1"});
        let body = hook_body(&cli_text::ZH, "done", "s-1", ("codex", "codex"), &stop, &flags, Some(4242));
        assert!(body.get("ttl_ms").is_none(), "{body}");
    }

    /// 命令行上手写的 `--ttl` 优先于长任务那一档：用户可能在试自己的节奏。
    #[test]
    fn an_explicit_ttl_beats_the_in_tool_window() {
        let payload = json!({
            "hook_event_name": "PreToolUse",
            "session_id": "s-1",
            "tool_name": "Bash",
        });
        let (flags, _) = parse(&["--ttl", "45s"]).unwrap();
        let body = hook_body(&cli_text::ZH, "working", "s-1", ("codex", "codex"), &payload, &flags, Some(4242));
        assert_eq!(body["ttl_ms"], json!(45_000), "{body}");
    }

    /// 会话标题从 `transcript_path` 指向的 jsonl 里读，用户改过的压过 AI 起的；
    /// 没带 transcript 的家（Goose / 插件式三家）**不写这个键** —— 服务端会沿用
    /// 上一次的名字，写个空串反而会把它抹掉。
    #[test]
    fn a_transcript_title_rides_along_in_the_body() {
        let path = std::env::temp_dir().join(format!(
            "sh-cli-title-{}.jsonl",
            std::process::id()
        ));
        std::fs::write(
            &path,
            "{\"type\":\"ai-title\",\"aiTitle\":\"AI 起的名字\"}\n\
             {\"type\":\"custom-title\",\"customTitle\":\"用户改的名字\"}\n",
        )
        .unwrap();

        let payload = json!({
            "hook_event_name": "Stop",
            "session_id": "s-1",
            "transcript_path": path.to_string_lossy(),
        });
        let flags = Flags::default();
        let body = hook_body(
            &cli_text::ZH,
            "done",
            "s-1",
            ("claude-code", "claude-code"),
            &payload,
            &flags,
            None,
        );
        let report: state::Report =
            serde_json::from_value(body).expect("服务端应能解析 hook 构造的请求体");
        assert_eq!(report.name.as_deref(), Some("用户改的名字"));
        let _ = std::fs::remove_file(&path);

        let plain = json!({"hook_event_name": "Stop", "session_id": "s-1"});
        let body = hook_body(
            &cli_text::ZH,
            "done",
            "s-1",
            ("goose", "goose"),
            &plain,
            &flags,
            None,
        );
        assert!(body.get("name").is_none(), "{body}");
    }

    /// 审批请求也带会话标题：`ask --stdin` 和 `hook` 读的是同一份 transcript。
    ///
    /// 审批常常是会话的**第一个事件**，服务端没有历史上报可沿用 —— 缺了标题，按会话
    /// 分组时同一个项目的好几块牌会长得一模一样。
    #[test]
    fn an_approval_from_a_transcript_carries_the_title() {
        let path = std::env::temp_dir().join(format!(
            "sh-cli-ask-title-{}.jsonl",
            std::process::id()
        ));
        std::fs::write(&path, "{\"type\":\"custom-title\",\"customTitle\":\"修登录\"}\n").unwrap();

        let payload = json!({
            "hook_event_name": "PermissionRequest",
            "session_id": "s-1",
            "tool_name": "Bash",
            "tool_input": { "command": "rm -rf build" },
            "transcript_path": path.to_string_lossy(),
        });
        let body = ask_body_from(&payload, "claude-code").expect("PermissionRequest 该问");
        assert_eq!(body["name"], json!("修登录"), "{body}");
        assert_eq!(body["session"], json!("s-1"), "{body}");
        let _ = std::fs::remove_file(&path);

        // 没有 transcript 的家（Goose / 插件式三家）**不写这个键**：服务端沿用上一次
        // 的名字，写个空串反而会把它抹掉。
        let plain = json!({
            "hook_event_name": "PermissionRequest",
            "session_id": "s-1",
            "tool_name": "Bash",
            "tool_input": { "command": "rm -rf build" },
        });
        let body = ask_body_from(&plain, "goose").expect("一样该问");
        assert!(body.get("name").is_none(), "{body}");
    }

    /// 不传 `--group` 时这个键**根本不出现**，而不是发一个空串。
    /// `docs/api.md` 里「不传就是 default」说的是「键缺席」；空串虽然也会被
    /// `group_id()` 归到 default，但在线上多一个没意义的字段，也让抓包时
    /// 分不清「没给」和「给空了」。
    #[test]
    fn an_absent_group_is_left_out_of_the_body_entirely() {
        let (flags, _) = parse(&["working"]).unwrap();
        let mut body = json!({ "state": "working" });
        apply_flag_extras(&mut body, &flags);

        assert!(body.get("group").is_none(), "{body}");
        assert_eq!(body.as_object().unwrap().len(), 1, "只该有 state：{body}");
    }

    /// 报错文案**跟着界面语言走**，所以断言里不能写死某一种语言的措辞。
    ///
    /// 这个坑真的踩到过：CI 的 macOS runner 设了 `LANG=en_US.UTF-8`，而开发机上
    /// 常常根本没有 `LANG`（于是走默认的中文）—— 写死中文的断言就「本地绿、CI 红」。
    ///
    /// 两种语言下的说法都算通过，`message` 必须**正好是其中一个**（不是「包含」，
    /// 那样漏掉了措辞变化也看不出来）。
    fn assert_says_one_of(message: &str, zh: &str, en: &str) {
        assert!(
            message == zh || message == en,
            "既不是中文那份也不是英文那份：{message}"
        );
    }

    #[test]
    fn an_unknown_flag_is_an_error() {
        let err = parse(&["--nope"]).unwrap_err();
        assert_says_one_of(
            &err.message,
            &fill(cli_text::ZH.unknown_option, &["--nope"]),
            &fill(cli_text::EN.unknown_option, &["--nope"]),
        );
    }

    #[test]
    fn a_bad_port_is_an_error() {
        assert!(parse(&["--port", "abc"]).is_err());
    }

    #[test]
    fn watch_flags_are_parsed() {
        let (flags, _) = parse(&["--until", "done", "--timeout", "5m", "--interval", "250ms"])
            .unwrap();
        assert_eq!(flags.until.as_deref(), Some("done"));
        assert_eq!(flags.timeout_ms, Some(300_000));
        assert_eq!(flags.interval_ms, Some(250));
    }

    /// 聊天室那几个选项**必须**在子命令之后也能解析：提示词里教给智能体的写法是
    /// `chat send --room dev --as claude "…"`，选项和子命令混在一起，没有一个
    /// 「全局选项」的位置。
    #[test]
    fn chat_flags_are_parsed() {
        let (flags, positional) = parse(&[
            "chat",
            "read",
            "--room",
            "dev",
            "--as",
            "claude",
            "--after",
            "12",
            "--limit",
            "5",
            "--format",
            "prompt",
        ])
        .unwrap();
        assert_eq!(positional, vec!["chat".to_string(), "read".to_string()]);
        assert_eq!(flags.room.as_deref(), Some("dev"));
        assert_eq!(flags.chat_as.as_deref(), Some("claude"));
        assert_eq!(flags.after, Some(12));
        assert_eq!(flags.limit, Some(5));
        assert_eq!(flags.format.as_deref(), Some("prompt"));
    }

    /// `chat send --json` 只打一行 JSON，形状是稳定的 `ok / room / seq`；
    /// `--format json` 等价，`--format prompt` 要当场拒绝而不是静默当成人读输出。
    #[test]
    fn chat_send_json_output_is_one_line_with_room_and_seq() {
        let (flags, _) = parse(&[
            "chat", "send", "--room", "dev", "--as", "claude", "--json", "hi",
        ])
        .unwrap();
        assert!(flags.json, "--json 要收进 flags");
        let format = chat_send_format(&flags).unwrap();
        assert_eq!(format, ChatFormat::Text);
        let line = chat_sent_line(&flags, format, "dev", 82);
        assert!(!line.contains('\n'), "JSON 输出必须是一行: {line}");
        let parsed: Value = serde_json::from_str(&line).unwrap_or_else(|err| {
            panic!("stdout 必须是合法 JSON（{err}）：{line}");
        });
        assert_eq!(parsed["ok"], Value::Bool(true));
        assert_eq!(parsed["room"], Value::String("dev".into()));
        assert_eq!(parsed["seq"], Value::from(82u64));

        // --format json 不配 --json 也走同一条 JSON 输出
        let (flags, _) = parse(&[
            "chat", "send", "--room", "dev", "--as", "claude", "--format", "json", "hi",
        ])
        .unwrap();
        let format = chat_send_format(&flags).unwrap();
        assert_eq!(format, ChatFormat::Json);
        assert_eq!(
            chat_sent_line(&flags, format, "dev", 82),
            chat_sent_line(&parse(&["--json"]).unwrap().0, ChatFormat::Text, "dev", 82)
        );

        // prompt 是 read / wait 的段落，send 上不能悄悄照收
        let (flags, _) = parse(&[
            "chat", "send", "--room", "dev", "--as", "claude", "--format", "prompt", "hi",
        ])
        .unwrap();
        let err = chat_send_format(&flags).unwrap_err();
        assert_says_one_of(
            &err.message,
            cli_text::ZH.chat_send_bad_format,
            cli_text::EN.chat_send_bad_format,
        );
        assert!(err.message.contains("prompt") || err.message.contains("json"));

        // 不带 --json：还是那行「已发到 ...（#82）」，两种语言都认
        let (flags, _) = parse(&["chat", "send", "--room", "dev", "--as", "claude", "hi"]).unwrap();
        let line = chat_sent_line(&flags, ChatFormat::Text, "dev", 82);
        assert!(line.contains("dev") && line.contains("#82"), "{line}");
    }

    /// 取值写错要报错，而不是悄悄退回 `text` —— 后者会让「我要 prompt，它却印了
    /// 一段人读的列表」这种事故变成静默的。
    #[test]
    fn chat_format_rejects_unknown_values() {
        assert!(matches!(ChatFormat::parse(None), Ok(ChatFormat::Text)));
        assert!(matches!(ChatFormat::parse(Some("prompt")), Ok(ChatFormat::Prompt)));
        assert!(matches!(ChatFormat::parse(Some("json")), Ok(ChatFormat::Json)));
        let err = ChatFormat::parse(Some("promt")).unwrap_err();
        assert!(err.message.contains("promt"), "{}", err.message);
        assert!(err.message.contains("prompt"), "要列出可选值：{}", err.message);
    }

    /// 房间名和作者名都**不读配置**，所以这两条不需要有 app 在跑。
    #[test]
    fn chat_refuses_missing_room_and_author() {
        let (flags, _) = parse(&["chat", "send", "hi"]).unwrap();
        assert!(chat_room(&flags).is_err(), "没给 --room 要报错");
        assert!(chat_author(&flags).is_err(), "没给 --as 要报错");

        let (flags, _) = parse(&["chat", "send", "--room", "  ", "--as", "claude"]).unwrap();
        assert!(chat_room(&flags).is_err(), "只有空白的房间名等于没给");
    }

    /// 位置参数优先：提示词教的写法是接在命令后面。`--message` 与 `--stdin` 是给
    /// 脚本和管道的后路，不能因为有了它们就把位置参数忽略掉。
    #[test]
    fn chat_text_prefers_the_positional_sentence() {
        let rest = vec!["接口改完了，".to_string(), "@codex 补测试".to_string()];
        let (flags, _) = parse(&["chat", "send"]).unwrap();
        assert_eq!(chat_text(&rest, &flags).unwrap(), "接口改完了， @codex 补测试");

        let (flags, _) = parse(&["chat", "send", "--message", "来自 --message"]).unwrap();
        assert_eq!(chat_text(&[], &flags).unwrap(), "来自 --message");

        let (flags, _) = parse(&["chat", "send"]).unwrap();
        assert!(chat_text(&[], &flags).is_err(), "什么都没有时要报错");
    }

    /// 写错一个字母就会永远等下去，所以这里必须报错而不是静默等待。
    /// 校验发生在连接服务之前，所以不需要有 app 在跑。
    #[test]
    fn watch_rejects_an_unknown_until_state() {
        let (flags, _) = parse(&["--until", "workng"]).unwrap();
        let err = watch(&flags).unwrap_err();
        let states = WATCHABLE_STATES.join(" ");
        assert_says_one_of(
            &err.message,
            &fill(cli_text::ZH.until_unknown, &["\"workng\"", &states]),
            &fill(cli_text::EN.until_unknown, &["\"workng\"", &states]),
        );
        // 可用状态那一段是**语言无关**的，两种语言下都该在
        assert!(
            err.message.contains("working"),
            "错误里该列出可用状态: {}",
            err.message
        );
    }

    #[test]
    fn watch_accepts_every_aggregate_state_including_derived_ones() {
        // 派生状态（stale / offline）也能等 —— 它们只不能「上报」
        for state in WATCHABLE_STATES {
            assert!(
                WATCHABLE_STATES.contains(&state),
                "{state} 应在可等列表里"
            );
        }
        assert!(WATCHABLE_STATES.contains(&"stale"));
        assert!(WATCHABLE_STATES.contains(&"offline"));
    }

    #[test]
    fn ttl_accepts_suffixes_and_bare_seconds() {
        assert_eq!(parse_ttl("250ms").unwrap(), 250);
        assert_eq!(parse_ttl("30s").unwrap(), 30_000);
        assert_eq!(parse_ttl("5m").unwrap(), 300_000);
        assert_eq!(parse_ttl("1h").unwrap(), 3_600_000);
        // 裸数字按秒，和 --ttl 30 的直觉一致
        assert_eq!(parse_ttl("90").unwrap(), 90_000);
        assert_eq!(parse_ttl(" 30s ").unwrap(), 30_000);
    }

    #[test]
    fn ttl_rejects_nonsense() {
        assert!(parse_ttl("abc").is_err());
        assert!(parse_ttl("").is_err());
        assert!(parse_ttl("99999999999999999999h").is_err(), "应报溢出而不是 panic");
    }

    // ---- 错误处理 ----

    #[test]
    fn server_errors_surface_the_documented_error_text() {
        let err = expect_success(400, r#"{"error":"state 非法"}"#).unwrap_err();
        assert!(err.message.contains("400"), "{}", err.message);
        assert!(err.message.contains("state 非法"), "{}", err.message);
        assert!(!err.not_running);
    }

    #[test]
    fn a_2xx_response_is_success() {
        assert!(expect_success(200, r#"{"ok":true}"#).is_ok());
    }

    #[test]
    fn a_non_json_error_body_still_reports_something() {
        let err = expect_success(500, "<html>oops</html>").unwrap_err();
        assert!(err.message.contains("oops"), "{}", err.message);
    }

    #[test]
    fn exit_codes_distinguish_not_running_from_other_failures() {
        assert_eq!(Failure::not_running("x").code(), EXIT_NOT_RUNNING);
        assert_eq!(Failure::other("x").code(), EXIT_ERROR);
        assert_eq!(Failure::not_running("x").code(), 3);
        // 认证被拒的后果和「没跑起来」一样：这条事件没进去，该等补报
        assert_eq!(Failure::rejected("x").code(), EXIT_NOT_RUNNING);
    }

    /// **401 / 403 才算「服务端明确拒绝」**，其余非 2xx 不是。
    ///
    /// 这条判据决定了两件相反的事：拒绝发生时事件确定没进状态机（可以攒着重放），
    /// 而 5xx / 超时可能已经生效（重放会让状态倒退）。写成 `!accept / 2xx 全算拒绝`
    /// 就会把后者也攒进去，表现为「app 卡了一下之后，灯上的状态莫名其妙回到几分钟前」。
    #[test]
    fn only_auth_rejections_are_marked_rejected() {
        for status in [401u16, 403] {
            let err = expect_success(status, r#"{"error":"nope"}"#).unwrap_err();
            assert!(err.rejected, "{status} 应当算「确定没进去」");
            assert!(!err.not_running, "{status} 不是「没运行」");
        }
        for status in [400u16, 404, 409, 422, 500, 502, 503] {
            let err = expect_success(status, r#"{"error":"nope"}"#).unwrap_err();
            assert!(!err.rejected, "{status} 不该被当成认证拒绝");
        }
        assert!(expect_success(200, "{}").is_ok());
    }

    #[test]
    fn help_documents_every_command_and_option_in_both_languages() {
        // **刻意不走 `help()`**：它按当前配置解析语言，而那取决于开发机上的
        // `~/.signalhub` —— 同一个测试在中文机器和英文机器上会走不同的分支。
        // 这两张表是给用户看的，两边都得站得住。
        for (name, table, exit_heading) in [
            ("中文", &cli_text::ZH, "退出码"),
            ("英文", &cli_text::EN, "Exit codes"),
        ] {
            // 版本号和智能体名单是填进去的，替两个假的看看占位符在不在
            let text = fill(table.help, &["9.9.9", "claude-code codex"]);
            for expected in [
                "hook", "status", "watch", "run", "clear", "monitor", "install", "uninstall",
                "claude-code", "9.9.9", "--never-fail", "--ttl", "--dry-run", "--until",
                "--timeout", "--interval", "--group", "--session", "--agent", "--port",
                "--source", "ask", "--stdin", "--detail", "--format", "--danger",
                exit_heading,
            ] {
                assert!(text.contains(expected), "{name} 帮助文本缺少 {expected}");
            }
            // 通用适配那一节也得在 —— 它是「其他工具怎么接」的唯一出处
            assert!(text.contains("run --agent"), "{name} 帮助里没有 run 的用法示例");
        }
    }

    /// `--source` 只认三个值，别的**当场报错**。
    ///
    /// 不校验的话，服务端会照收（它不做校验）、界面会把它归到「自定义」—— 于是
    /// 「我明明声明了 system」变成一个没有任何提示的哑谜。
    #[test]
    fn only_three_source_types_are_accepted() {
        assert_eq!(parse_source("system").unwrap(), "system");
        assert_eq!(parse_source("  AGENT ").unwrap(), "agent", "两头空白和大小写都该收");
        let err = parse_source("sytem").unwrap_err();
        assert!(err.message.contains("sytem"), "{}", err.message);
        assert!(err.message.contains("custom"), "错误里要写清认哪几个: {}", err.message);
    }

    /// 没声明 `--source` 时按名字推：我们那 11 家（含简称）算智能体，其余算自定义。
    #[test]
    fn the_source_is_inferred_from_the_agent_name() {
        assert_eq!(inferred_source(Some("claude-code")), "agent");
        assert_eq!(inferred_source(Some("claude")), "agent", "简称也该认出来");
        assert_eq!(inferred_source(Some("opencode")), "agent");
        assert_eq!(inferred_source(Some("aider")), "custom", "没一键接入的智能体归自定义");
        assert_eq!(inferred_source(None), "custom", "没给名字就是用户自己的东西");
    }

    #[test]
    fn format_ms_is_readable() {
        assert_eq!(format_ms(400), "400ms");
        assert_eq!(format_ms(12_000), "12s");
        assert_eq!(format_ms(300_000), "5m");
    }

    /// 未知的兜底位置参数要在**本地**报错（不 POST 给服务端换回一行 axum 的
    /// `Failed to deserialize … at line 1 column N`），带候选状态和近似建议。
    #[test]
    fn an_unknown_word_is_rejected_locally_with_candidates_and_a_suggestion() {
        // 差一个字母的 → 建议；离谁都远的 → 宁可不猜
        assert_eq!(suggest_word("statu"), Some("status"));
        assert_eq!(suggest_word("char"), Some("chat"));
        assert_eq!(suggest_word("frobnicate"), None);
        assert_eq!(suggest_word("login"), None, "不该硬凑一个不相干的候选");

        let err = unknown_positional("statu");
        let states = reportable_states().join(" ");
        assert_says_one_of(
            &err.message,
            &format!(
                "{}{}",
                fill(cli_text::ZH.unknown_command, &["\"statu\"", &states]),
                fill(cli_text::ZH.did_you_mean, &["\"status\""])
            ),
            &format!(
                "{}{}",
                fill(cli_text::EN.unknown_command, &["\"statu\"", &states]),
                fill(cli_text::EN.did_you_mean, &["\"status\""])
            ),
        );
        assert!(err.message.contains("status"), "{}", err.message);
        assert!(err.message.contains("idle"), "可上报状态该列出来: {}", err.message);
        assert!(!err.message.contains("Failed to deserialize"), "{}", err.message);
        assert_eq!(err.code(), EXIT_ERROR);
    }

    #[test]
    fn an_unknown_word_without_a_near_candidate_has_no_guess() {
        let err = unknown_positional("frobnicate");
        let states = reportable_states().join(" ");
        assert_says_one_of(
            &err.message,
            &fill(cli_text::ZH.unknown_command, &["\"frobnicate\"", &states]),
            &fill(cli_text::EN.unknown_command, &["\"frobnicate\"", &states]),
        );
        assert!(err.message.contains("frobnicate"));
        assert!(err.message.contains("permission"), "{}", err.message);
    }

    /// `stale` / `offline` 名字是合法的，只是只能由服务端算、不能被上报 ——
    /// 它们该拿到「派生状态」那句，而不是「不认识」。
    #[test]
    fn derived_states_are_known_but_cannot_be_reported() {
        let states = reportable_states().join(" ");
        for (word, canonical) in [("stale", "stale"), ("STALE", "stale"), ("offline", "offline")] {
            let err = unknown_positional(word);
            assert_says_one_of(
                &err.message,
                &fill(cli_text::ZH.derived_state, &[&format!("\"{canonical}\""), &states]),
                &fill(cli_text::EN.derived_state, &[&format!("\"{canonical}\""), &states]),
            );
        }
    }

    /// 可上报状态列表从共享的 `state.rs` 现推：加一个可上报状态 / 改别名时这里
    /// 自动跟上，不再需要在 CLI 抄第二份名单。
    #[test]
    fn reportable_states_come_from_the_shared_state_table() {
        let states = reportable_states();
        for expected in [
            "idle", "thinking", "working", "done", "attention", "permission", "error", "off",
        ] {
            assert!(states.contains(&expected), "{expected} 该在可上报列表里: {states:?}");
        }
        for derived in ["stale", "offline"] {
            assert!(!states.contains(&derived), "{derived} 是派生状态，不该列为可上报");
        }
    }

    #[test]
    fn not_running_tells_the_user_what_to_do_next() {
        let err = classify(ureq::Error::ConnectionFailed);
        assert_eq!(err.code(), EXIT_NOT_RUNNING);
        assert_says_one_of(
            &err.message,
            cli_text::ZH.not_running_next,
            cli_text::EN.not_running_next,
        );
        assert!(err.message.contains("--port"), "{}", err.message);
        assert!(err.message.contains("diagnose"), "{}", err.message);
    }

    #[test]
    fn add_agent_lists_every_missing_required_option_at_once() {
        let (flags, _) = parse(&["add-agent"]).unwrap();
        let err = add_agent(&flags).unwrap_err();
        for option in ["--id", "--name", "--family", "--config"] {
            assert!(err.message.contains(option), "缺了 {option}: {}", err.message);
        }
        // 只缺一个时就只报那一个
        let (flags, _) = parse(&[
            "add-agent", "--id", "x", "--name", "X", "--family", "claude-code",
        ])
        .unwrap();
        let err = add_agent(&flags).unwrap_err();
        // 只看「缺少必填项:」那一段 —— 示例行里四个选项都在，不能拿整句判有无
        let head = err.message.split("例如").next().and_then(|part| part.split("Example").next()).unwrap_or("");
        assert!(head.contains("--config"), "{}", err.message);
        for option in ["--id", "--name", "--family"] {
            assert!(!head.contains(option), "已给的 {option} 不该出现在缺项里: {}", err.message);
        }
    }

    #[test]
    fn wait_timeout_hints_at_the_flag_to_change() {
        for text in [cli_text::ZH.chat_wait_timeout, cli_text::EN.chat_wait_timeout] {
            assert!(
                text.contains("--timeout") && text.contains("chat read"),
                "超时提示该给出下一步: {text}"
            );
        }
    }

    /// 未知 `--选项` 和未知命令一样给近似建议；差得太远的不猜（`--nope` 不该被
    /// 指去 `--name` —— 连 `--` 前缀一起比会把阈值撑松，所以比的是词干）。
    #[test]
    fn an_unknown_option_suggests_the_nearest_one() {
        let err = parse(&["status", "--grop", "dev"]).unwrap_err();
        assert_says_one_of(
            &err.message,
            &format!(
                "{}{}",
                fill(cli_text::ZH.unknown_option, &["--grop"]),
                fill(cli_text::ZH.did_you_mean, &["\"--group\""])
            ),
            &format!(
                "{}{}",
                fill(cli_text::EN.unknown_option, &["--grop"]),
                fill(cli_text::EN.did_you_mean, &["\"--group\""])
            ),
        );
        assert_eq!(err.code, "unknown_option");
        // 离所有选项都远 → 不猜
        let err = parse(&["status", "--frobnicate"]).unwrap_err();
        assert!(!err.message.contains("did you mean") && !err.message.contains("是不是想敲"));
    }

    /// 失败信封只在**成功时本来就输出 JSON** 的路径上成立；ask / hook / run 与
    /// 不吃 `--json` 的读法一律不套。
    #[test]
    fn machine_errors_only_apply_where_json_output_exists() {
        let args = |list: &[&str]| list.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        for list in [
            &["chat", "send", "--room", "dev", "--as", "claude", "hi", "--json"][..],
            &["chat", "send", "--format", "json", "--room", "dev", "--as", "claude", "hi"][..],
            &["chat", "read", "--room", "dev", "--format", "json"][..],
            &["chat", "wait", "--room", "dev", "--format", "json"][..],
            &["status", "--json"][..],
            &["watch", "--until", "done", "--json"][..],
            &["discover", "--json"][..],
            &["--json", "status"][..], // 选项写在子命令前面
        ] {
            assert!(machine_errors(&args(list)), "{list:?} 应当走 JSON 错误信封");
        }
        for list in [
            &["chat", "send", "--room", "dev", "--as", "claude", "hi"][..],
            &["chat", "read", "--room", "dev", "--format", "prompt"][..],
            &["chat", "read", "--room", "dev", "--json"][..], // --json 对 read 不生效
            &["ask", "--detail", "x", "--format", "json"][..],
            &["hook", "claude-code", "--json"][..],
            &["run", "--json", "--", "echo", "hi"][..],
            &["status"][..],
            &["chat", "send", "--room", "json", "--as", "claude", "hi"][..], // json 是取值不是格式
        ] {
            assert!(!machine_errors(&args(list)), "{list:?} 不该走 JSON 错误信封");
        }
    }

    /// `--json` 失败那一行的形状：`ok / code / message` 必有，`hint` 可选且不写 null。
    #[test]
    fn failure_json_line_has_ok_false_code_message_and_optional_hint() {
        let failure = Failure::coded("not_running", "SignalHub 没有在运行").with_hint("start it");
        let line = failure.json_line();
        assert!(!line.contains('\n'), "必须是一行: {line}");
        let parsed: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(parsed["ok"], Value::Bool(false));
        assert_eq!(parsed["code"], Value::String("not_running".into()));
        assert_eq!(parsed["message"], Value::String("SignalHub 没有在运行".into()));
        assert_eq!(parsed["hint"], Value::String("start it".into()));

        let bare = Failure::coded("invalid_argument", "bad").json_line();
        let parsed: Value = serde_json::from_str(&bare).unwrap();
        assert!(parsed.get("hint").is_none(), "没有下一步时不该有 hint 键: {bare}");
        assert_eq!(parsed["code"], Value::String("invalid_argument".into()));
    }

    /// 主要失败路径都带稳定错误码；`not_running` / `unauthorized` 带下一步 hint。
    #[test]
    fn failures_carry_stable_codes_and_key_paths_carry_hints() {
        assert_eq!(unknown_positional("statu").code, "unknown_command");
        assert_eq!(unknown_positional("stale").code, "derived_state");
        assert_eq!(parse(&["--grop"]).unwrap_err().code, "unknown_option");
        assert_eq!(parse(&["--session"]).unwrap_err().code, "missing_value");
        assert_eq!(parse(&["--port", "abc"]).unwrap_err().code, "invalid_argument");
        let only_json: Vec<String> = vec!["--json".into()];
        assert_eq!(run(&only_json).unwrap_err().code, "missing_command");
        assert_eq!(Failure::other("x").code, "error");
        assert_eq!(Failure::not_running("x").code, "not_running");
        assert_eq!(Failure::rejected("x").code, "unauthorized");

        // 服务端 401 → unauthorized + 重启提示；429 → rate_limited + 退避提示
        let err = expect_success(401, r#"{"error":"nope"}"#).unwrap_err();
        assert_eq!(err.code, "unauthorized");
        assert!(err.hint.is_some());
        let err = expect_chat_success(
            429,
            r#"{"error":"rate_limited","message":"slow down","retry_after_secs":10}"#,
        )
        .unwrap_err();
        assert_eq!(err.code, "rate_limited");
        assert!(err.hint.is_some());
        assert!(err.message.contains("10"), "{}", err.message);

        // 连不上留言服务 → unreachable + 启动本机服务的提示
        let err = chat_unreachable("http://127.0.0.1:1", ureq::Error::ConnectionFailed);
        assert_eq!(err.code, "unreachable");
        assert!(err.hint.is_some());
    }

    /// `hook <名字>` 写错智能体名时明确报错并给近似建议（不再静默 ignored）。
    #[test]
    fn an_unknown_hook_agent_is_reported_with_a_suggestion() {
        let err = unknown_agent("claud-code");
        assert_eq!(err.code, "unknown_agent");
        assert!(err.message.contains("claude-code"), "{}", err.message);
        let zh = fill(cli_text::ZH.did_you_mean, &["\"claude-code\""]);
        let en = fill(cli_text::EN.did_you_mean, &["\"claude-code\""]);
        assert!(
            err.message.contains(&zh) || err.message.contains(&en),
            "该给出近似建议: {}",
            err.message
        );

        let err = unknown_agent("frobnicate");
        assert_eq!(err.code, "unknown_agent");
        assert!(
            !err.message.contains("是不是想敲") && !err.message.contains("did you mean"),
            "离谁都远时不猜: {}",
            err.message
        );
        assert!(err.message.contains("claude-code"), "要列出可用名单: {}", err.message);
    }

    /// 每条子命令都有自己的简短帮助（中英两份），且比完整帮助短；打错的主题退回完整帮助。
    #[test]
    fn scoped_help_covers_each_command_in_both_languages() {
        for (name, table) in [("中文", &cli_text::ZH), ("英文", &cli_text::EN)] {
            let full = fill(table.help, &["9.9.9", "claude-code codex"]);
            assert!(full.contains("signalhub chat --help"), "{name} 完整帮助该提一句子命令帮助");
            for (command, needle) in [
                ("chat", "chat send"),
                ("ask", "--stdin"),
                ("run", "--agent"),
                ("install", "install approve"),
                ("uninstall", "uninstall hooks"),
                ("hook", "--never-fail"),
                ("status", "--json"),
                ("watch", "--until"),
                ("clear", "--session"),
                ("monitor", "monitor"),
                ("on", "monitor"),
                ("off", "monitor"),
                ("add-agent", "--family"),
                ("diagnose", "diagnose"),
                ("discover", "--root"),
            ] {
                let text = scoped_help_from(table, command)
                    .unwrap_or_else(|| panic!("{name} 缺 {command} 的子命令帮助"));
                assert!(text.contains(needle), "{name} 的 {command} 帮助里缺 {needle}");
                assert!(text.contains(table.help_footer), "{name} 的 {command} 帮助缺末尾指引");
                assert!(text.len() < full.len(), "{name} 的 {command} 帮助不比完整帮助短");
            }
            assert!(scoped_help_from(table, "no-such-command").is_none());
        }
    }
}
