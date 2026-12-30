//! CLI 的全部文案（中文 / 英文各一份）。
//!
//! **只有 CLI 用**：由 `src/bin/signalhub.rs` 用 `#[path]` 包含，故意**不**挂进
//! `lib.rs` 的模块树 —— 那样 app 侧根本不会编译这个文件，也就不会因为「这些文案
//! 没人用」冒出一片 dead_code 警告（而 CI 现在是 `-D warnings`）。
//!
//! 和 app 侧的 `lang.rs` 是一对：那边画托盘菜单和系统通知，这边印 `--help`、报错
//! 和各子命令的输出。
//!
//! **文案里的 `{}` 是占位符**，由 [`fill`] 从左往右替换。用运行时模板而不是
//! `format!` 是为了让两种语言能并排放进同一张表（`format!` 要求格式串是字面量）。
//! 代价是占位符写错编译器看不住 —— 所以 `fill` 里有一句 `debug_assert` 逐个对数，
//! 而测试跑在 debug 下，CI 会撞上。

use crate::config::Lang;

/// CLI 自己那套文案。
///
/// 收在一个结构里而不是散成一堆函数，理由和 `lang::NativeText` 一样：换语言时
/// 要翻的东西**正好就是这些**，有一处能一次拿全就不会漏。漏掉一条的表现是
/// 「英文界面上冒出一句中文」—— 不报错、也没人会发现，是这类改动里最难自查的问题。
pub struct CliText {
    // ---- 参数与用法 ----
    pub missing_value: &'static str,
    pub port_not_number: &'static str,
    pub unknown_option: &'static str,
    pub bad_duration: &'static str,
    pub duration_too_big: &'static str,
    pub no_command: &'static str,
    pub hook_needs_agent: &'static str,
    /// 两个 `{}`：子命令名（出现两次）
    pub agent_needed: &'static str,
    pub monitor_needs_on_off: &'static str,
    /// 「什么都没给」时的占位。写 `None` 会把 Rust 的 Debug 输出漏给用户看
    pub nothing: &'static str,
    /// 两个 `{}`：子命令名、收到的值
    pub only_hooks: &'static str,
    pub too_many_args: &'static str,
    /// `{}` 收到的词（带引号）、`{}` 可上报状态列表
    pub unknown_command: &'static str,
    /// `{}` 建议（带引号）：拼在 unknown_command 后面
    pub did_you_mean: &'static str,
    /// `{}` 状态名（带引号）、`{}` 可上报状态列表：`stale` / `offline` 这类只能算不能报的
    pub derived_state: &'static str,
    /// `{}` 收到的智能体名（带引号）、`{}` 可用名单：hook 收到不认识的智能体名
    pub unknown_agent: &'static str,

    // ---- 找端点 ----
    pub app_not_running: &'static str,
    /// 连不上 / 端口文件不存在时给用户的下一步（带动作，不只是陈述）
    pub not_running_next: &'static str,
    /// `{}` 是 `app_not_running`
    pub no_port_file: &'static str,
    pub no_token_file: &'static str,
    pub read_port_failed: &'static str,
    pub read_token_failed: &'static str,

    // ---- 机器可读错误里的 hint（JSON 的 `hint` 字段；message 里通常已有完整句子）----
    pub hint_start_app: &'static str,
    pub hint_restart_auth: &'static str,
    pub hint_start_chat_service: &'static str,
    pub hint_chat_configure: &'static str,
    pub hint_retry_later: &'static str,
    pub hint_wait_longer: &'static str,

    // ---- HTTP ----
    pub request_timeout: &'static str,
    pub request_failed: &'static str,
    pub read_response_failed: &'static str,
    /// `{}` 状态码、`{}` 服务端给的说明
    pub server_error: &'static str,

    // ---- 上报 ----
    /// `{}` 状态名、`{}` 聚合、`{}` 会话数、`{}` 「无变化」或空
    pub report_ok: &'static str,
    pub no_change: &'static str,

    // ---- status ----
    pub status_aggregate: &'static str,
    pub status_paused: &'static str,
    pub status_hint: &'static str,
    pub status_sessions: &'static str,
    /// 会话行尾的智能体，`{}` 是名字
    pub session_agent: &'static str,
    /// 会话行尾的消息，`{}` 是内容（**含引号**，中英的引号不一样）
    pub session_message: &'static str,

    // ---- watch ----
    pub watch_until_hint: &'static str,
    pub watch_follow_hint: &'static str,
    /// `{}` 聚合、`{}` 会话数
    pub watch_line: &'static str,
    pub watch_timeout: &'static str,
    /// `{}` 收到的值、`{}` 可用状态
    pub until_unknown: &'static str,

    // ---- clear / monitor ----
    /// `{}` 会话、`{}` 「已清除 / 本就不存在」、`{}` 聚合
    pub clear_line: &'static str,
    pub clear_removed: &'static str,
    pub clear_absent: &'static str,
    /// `{}` 「已暂停 / 已恢复」、`{}` 聚合
    pub monitor_line: &'static str,
    pub monitor_paused: &'static str,
    pub monitor_resumed: &'static str,

    // ---- 安装 / 卸载 ----
    /// `{}` 智能体名、`{}` 「已安装 / 已移除 / 演练」
    pub install_title: &'static str,
    pub installed: &'static str,
    pub uninstalled: &'static str,
    pub dry_run_suffix: &'static str,
    pub install_command: &'static str,
    /// `--source` 给了个不认识的值
    pub unknown_source: &'static str,
    /// `install hooks --http` 但读不到端口时（应用还没起来）
    pub http_needs_port: &'static str,
    /// `install hooks --approve` 但读不到 token 时
    pub approve_needs_token: &'static str,
    /// `install hooks --approve` 装完之后：真正的闸门在应用里
    pub approve_needs_switch: &'static str,
    /// HTTP 式接入装好之后的取舍说明（同步、无补报）
    pub http_no_replay: &'static str,
    /// `install hooks <自定义预设> --http/--approve`：那两条它走不了
    pub custom_command_only: &'static str,
    /// `diagnose <自定义预设>`：诊断没有为它单独出一档
    pub diagnose_no_custom: &'static str,
    pub install_config: &'static str,
    pub install_backup: &'static str,
    /// `{}` 个数
    pub install_added: &'static str,
    pub install_updated: &'static str,
    pub install_skipped: &'static str,
    /// `{}` 个数
    pub install_removed_handlers: &'static str,
    pub install_no_change: &'static str,
    pub dry_run_footer: &'static str,
    /// `{}` 智能体名
    pub install_restart: &'static str,
    pub path_warning_1: &'static str,
    pub path_warning_2: &'static str,
    pub path_warning_3: &'static str,
    pub uninstall_nothing: &'static str,

    // ---- add-agent ----
    /// 三个 `{}`：归一化后的 id、结果词、文件路径
    pub add_agent_done: &'static str,
    pub add_agent_added: &'static str,
    pub add_agent_unchanged: &'static str,
    pub add_agent_replaced: &'static str,
    /// `{}` id：写完这一步之后该干什么
    pub add_agent_hint: &'static str,
    /// `{}` 缺的必填选项列表：一次说全，别让人补一个再报一个
    pub add_agent_needs: &'static str,

    // ---- run ----
    pub run_needs_command: &'static str,
    /// `{}` 失败原因
    pub run_report_failed: &'static str,
    /// `{}` 命令、`{}` 错误
    pub run_spawn_failed: &'static str,
    pub run_wait_failed: &'static str,
    pub run_wait_thread_died: &'static str,

    // ---- hook（stdin） ----
    pub read_stdin_failed: &'static str,
    pub stdin_not_json: &'static str,
    /// hook 里那个「失败: …」，写进 hooks.log
    pub hook_failed: &'static str,
    /// 同上的「失败: …」，但这一条**已经攒下来**等 app 启动后重放（`{}` 是原因）
    pub hook_spooled: &'static str,
    /// 两个 `{}`：失败原因、这次丢掉的条数
    pub hook_spooled_evicted: &'static str,

    // ---- ask（从灯上审批的阻塞提问）----
    /// 打印到 stdout 的那一个词。**给机器读**，所以中英两份必须一样。
    pub ask_allow: &'static str,
    /// 服务端没带 message 时的兜底（正常路径不会走到）。
    pub ask_denied_fallback: &'static str,
    pub ask_needs_detail: &'static str,
    pub ask_bad_format: &'static str,
    /// 两个 `{}`：收到的键、可用的键
    pub ask_bad_danger: &'static str,
    pub ask_not_permission: &'static str,
    pub ask_no_answer: &'static str,
    /// `install approve` 的标题。两个 `{}`：智能体名、已安装 / 演练后缀
    pub approve_install_title: &'static str,    pub approve_install_hint: &'static str,

    // ---- 牌上的「正在做什么」 ----
    //
    // 由工具事件 payload 里的 `tool_name` / `tool_input` 生成，见 `tool_summary`。
    // 动词单独一条、拼接模板单独一条，是为了让中英能并停放 —— 英文要
    // 「Running cargo」这种动名词形式，中文是「执行 cargo」，模板都是「{} {}」。
    pub tool_v_exec: &'static str,
    pub tool_v_edit: &'static str,
    pub tool_v_read: &'static str,
    pub tool_v_search: &'static str,
    pub tool_v_net: &'static str,
    /// 两个 `{}`：动词、目标（文件名 / 命令名 / 主机名）
    pub tool_doing: &'static str,

    // ---- discover（只读扫描）----
    pub home_dir_missing: &'static str,
    pub discover_root: &'static str,
    pub discover_builtin_title: &'static str,
    pub discover_builtin_full: &'static str,
    pub discover_builtin_marker_only: &'static str,
    pub discover_builtin_command_only: &'static str,
    pub discover_builtin_none: &'static str,
    pub discover_candidate_title: &'static str,
    pub discover_candidate_confidence: &'static str,
    pub discover_candidate_command: &'static str,
    pub discover_empty: &'static str,
    pub discover_hint: &'static str,

    // ---- 聊天室 ----
    pub chat_needs_room: &'static str,
    /// `{}` 收到的子命令
    pub chat_needs_sub: &'static str,
    pub chat_needs_author: &'static str,
    /// `{}` 选项名（含收到的值）
    pub bad_number: &'static str,
    /// `{}` 秒
    pub chat_retry_after: &'static str,
    /// `{}` 秒数，用来拼「等了 30 秒」
    pub seconds: &'static str,
    /// `{}` 收到的值
    pub chat_bad_format: &'static str,
    /// chat send 给了 --format prompt（那是 read / wait 的）
    pub chat_send_bad_format: &'static str,
    pub chat_needs_text: &'static str,
    /// `{}` 房间、`{}` seq
    pub chat_sent: &'static str,
    pub chat_empty: &'static str,
    /// `{}` seq、`{}` 作者、`{}` 正文
    pub chat_line: &'static str,
    /// `{}` 等了多久、`{}` 房间、`{}` 游标
    pub chat_wait_timeout: &'static str,
    pub chat_no_server: &'static str,
    /// `{}` 地址、`{}` 原因
    pub chat_unreachable: &'static str,
    /// `{}` 房间、`{}` 我是谁、`{}` 几条、`{}` 最新 seq
    pub chat_prompt_head: &'static str,
    /// `{}` 名单
    pub chat_prompt_roster: &'static str,
    pub chat_prompt_log: &'static str,
    pub chat_prompt_rules: &'static str,
    /// `{}` 房间、`{}` 我的名字
    pub chat_prompt_reply: &'static str,
    /// `{}` 下次的游标
    pub chat_prompt_after: &'static str,
    /// 取件时递进去那一段的开头：`{}` 房间、`{}` 几条、`{}` 我的名字
    pub chat_take_head: &'static str,
    /// `{}` 房间、`{}` 我的名字
    pub chat_take_reply: &'static str,
    pub chat_take_finish: &'static str,
    /// 只是提一句那条：`{}` 房间、`{}` 几条、`{}` 房间、`{}` 游标
    pub chat_take_nudge: &'static str,

    // ---- 帮助 ----
    /// 两个 `{}`：版本号、智能体名单
    pub help: &'static str,
    /// 某个子命令的简短帮助（`signalhub <命令> --help`）—— 给智能体省上下文：
    /// 只想知道 `chat send` 怎么用，不必读完整份 130 行
    pub help_chat: &'static str,
    pub help_ask: &'static str,
    pub help_run: &'static str,
    pub help_install: &'static str,
    pub help_hook: &'static str,
    pub help_query: &'static str,
    pub help_add_agent: &'static str,
    pub help_discover: &'static str,
    /// 子命令帮助末尾那一行：回头去哪看全部
    pub help_footer: &'static str,
}

pub const ZH: CliText = CliText {
    missing_value: "{} 缺少取值",
    port_not_number: "--port 需要数字，收到 {}",
    unknown_option: "未知选项 {}，用 --help 看用法",
    bad_duration: "无法解析时长 {}，试试 30s / 5m / 1h",
    duration_too_big: "时长 {} 过大",
    no_command: "缺少状态或子命令，用 --help 看用法",
    hook_needs_agent: "hook 需要智能体名，例如 signalhub hook claude-code",
    agent_needed: "{} 需要智能体名，例如 signalhub {} claude-code",
    monitor_needs_on_off: "monitor 需要 on 或 off，收到 {}",
    nothing: "（没给）",
    only_hooks: "{} 只支持 hooks，收到 {}",
    too_many_args: "多余的参数: {}",
    unknown_command: "不认识的命令或状态 {}；可上报的状态: {}；其余子命令用 --help 看",
    did_you_mean: "；是不是想敲 {}？",
    derived_state: "{} 是聚合算出来的状态，不能上报；可上报的状态: {}",
    unknown_agent: "不认识的智能体 {}；可用的有 {}（内置的加上 ~/.signalhub/agents.json 里的自定义）",

    app_not_running: "SignalHub 没有在运行",
    not_running_next: "SignalHub 没有在运行。先启动它（菜单栏托盘里的 SignalHub 图标）；若它其实在跑，确认 --port 与它监听的端口一致，或用 signalhub diagnose 排查",
    no_port_file: "{}（找不到 ~/.signalhub/port；如果确认它在跑，多半是这个文件被删了 —— 重启 app 会补写，运行中的 app 每分钟也会自查一次）",
    no_token_file: "{}（找不到 ~/.signalhub/token；同上，重启 app 或等它自查补写）",
    read_port_failed: "读取端口失败: {}",
    read_token_failed: "读取 token 失败: {}",

    hint_start_app: "启动 SignalHub（菜单栏托盘图标）；若已在跑，确认 --port 或运行 signalhub diagnose",
    hint_restart_auth: "重启 SignalHub 让它重写 port / token，再试一次",
    hint_start_chat_service: "在 设置 → 连接 → Call Me 里启动本机服务，再重试",
    hint_chat_configure: "在 设置 → 连接 → Call Me 里填好地址和令牌，并启动本机服务",
    hint_retry_later: "稍后再试；服务端限流时按 message 里的秒数等待",
    hint_wait_longer: "加大 --timeout，或用 chat read 直接看现有消息",

    request_timeout: "请求超时 —— app 可能在运行但卡住了",
    request_failed: "请求失败: {}",
    read_response_failed: "读取响应失败: {}",
    server_error: "服务返回 {}: {}",

    report_ok: "{} → 聚合 {}（{} 个会话{}）",
    no_change: "，无变化",

    status_aggregate: "聚合: {}",
    status_paused: "监控: 已暂停",
    status_hint: "提示: {}",
    status_sessions: "会话: {}",
    session_agent: "  {}",
    session_message: "  「{}」",

    watch_until_hint: "等待聚合变为 {}…（Ctrl-C 取消）",
    watch_follow_hint: "跟随状态变化（Ctrl-C 退出）",
    watch_line: "{}  {} 个会话",
    watch_timeout: "等待超时：仍是 {}，未变成 {}",
    until_unknown: "--until {} 不是已知状态；可用: {}",

    clear_line: "会话 {} {}（聚合 {}）",
    clear_removed: "已清除",
    clear_absent: "本就不存在",
    monitor_line: "监控{}（聚合 {}）",
    monitor_paused: "已暂停",
    monitor_resumed: "已恢复",

    install_title: "{} 的 hook{}",
    installed: " 已安装",
    uninstalled: " 已移除",
    dry_run_suffix: "（演练，未写入任何文件）",
    install_command: "  命令  {}",
    unknown_source: "不认识的信号源类型 {}；只认 agent / system / custom",
    http_needs_port: "读不到上报服务的端口（{}）—— 应用还没跑起来，写进去的地址一定是错的。",

    approve_needs_token: "读不到 token（{}）—— 应用还没跑起来。审批那条 hook 要带 token，没有它写进去的配置会被拒。",
    approve_needs_switch: "  还要在 SignalHub 的「接入」页打开「从灯上审批」那个开关 —— 它是默认关的，而且是真正的闸门：关着的时候端点什么都不说，每次还是回终端里问你。",
    http_no_replay: "  注意：HTTP 式是**同步**的（对方 schema 里没有 async），每条事件最多等 5 秒；app 没在跑时事件**直接丢掉**，不像命令式那样攒着等补报。能用命令式就用命令式。",
    custom_command_only: "自定义预设（~/.signalhub/agents.json 里的那一条）只支持命令式接入：--http / --approve 要建立在「这一家的文档写清了它能回什么」之上，而你自己加的那一条没人验证过。去掉这个选项再来一次。",
    diagnose_no_custom: "{} 是自定义预设，diagnose 还没有为它单独出一档 —— 它按内置那家的路径去查，拿它来查自定义的会显示错误的配置路径。配置路径、命令、最近一次上报这三样在「接入」页那一行上就是全的。",

    install_config: "  配置  {}",
    install_backup: "  备份  {}",
    install_added: "  新增  {} 个事件",
    install_updated: "  更新  {} 个事件（写入的命令变了）",
    install_skipped: "  跳过  {} 个（已存在且命令相同）",
    install_removed_handlers: "  移除  {} 个 handler",
    install_no_change: "无需改动。",
    dry_run_footer: "以上为演练结果；去掉 --dry-run 才会真正写入。",
    install_restart: "重启 {} 后生效。",
    path_warning_1: "提示：signalhub 不在 PATH 中，已写入绝对路径。",
    path_warning_2: "      若移动或删除了该二进制，hook 会静默失效。",
    path_warning_3: "      把它放进 PATH（例如软链到 /usr/local/bin）后重新执行本命令即可改为裸名字。",
    uninstall_nothing: "没有找到本工具装过的 hook，无需改动。",

    add_agent_done: "预设 {} {}，文件在 {}",
    add_agent_added: "已新增",
    add_agent_unchanged: "已存在且内容相同，无需改动",
    add_agent_replaced: "已替换",
    add_agent_hint: "接下来执行 signalhub install hooks {}；切回 SignalHub 设置窗会自动刷新出这一行。",
    add_agent_needs: "add-agent 缺少必填项: {}。例如: signalhub add-agent --id my-agent --name \"My Agent\" --family claude-code --config .my-agent/settings.json",

    run_needs_command: "run 需要一条命令，写在 -- 之后，例如 signalhub run --agent aider -- aider",
    run_report_failed: "上报失败（{}）；命令照跑",
    run_spawn_failed: "起不了 {}：{}",
    run_wait_failed: "等 {} 结束失败：{}",
    run_wait_thread_died: "等待子进程的线程意外结束了",

    read_stdin_failed: "读取 stdin 失败: {}",
    stdin_not_json: "stdin 不是合法 JSON: {}",
    hook_failed: "失败: {}",
    hook_spooled: "失败: {}（已暂存，但**不是全都记得住**：上限 200 条，app 起来后只补报未过期的部分）",
    hook_spooled_evicted: "失败: {}（已暂存，但这次为腾位置丢掉了 {} 条更早的记录）",

    ask_allow: "allow",
    ask_denied_fallback: "Denied from SignalHub (the desk lamp). Do not retry this call; ask the user what to do instead.",
    ask_needs_detail: "ask 需要 --detail（要问用户的那件事），或者用 --stdin 从智能体的 hook payload 里取",
    ask_bad_format: "--format 只支持 claude / json / text，收到 {}",
    ask_bad_danger: "--danger 不认识 {}；可用: {}",
    ask_not_permission: "这不是 PermissionRequest（本来就不需要问用户），没有发出请求",
    ask_no_answer: "没有拿到决定：没人点、超时、「从灯上审批」开关关着，或者 SignalHub 没在运行。看 hooks.log 或接入页那一行。",
    approve_install_title: "{} 的审批 hook（命令式）{}",
    approve_install_hint: "  命令式审批不把 token 写进配置：CLI 每次自己去 ~/.signalhub/token 读。装完还要在接入页打开「从灯上审批」。",

    tool_v_exec: "执行",
    tool_v_edit: "改",
    tool_v_read: "读",
    tool_v_search: "找",
    tool_v_net: "访问",
    tool_doing: "{} {}",

    home_dir_missing: "找不到用户主目录，用 --root 指定要扫描的目录",
    discover_root: "扫描目录: {}",
    discover_builtin_title: "== 内置预设 ==",
    discover_builtin_full: "{} — 完整安装（目录和命令都在）",
    discover_builtin_marker_only: "{} — 半安装：目录在、命令不在 PATH",
    discover_builtin_command_only: "{} — 半安装：命令在 PATH、目录不在",
    discover_builtin_none: "{} — 未检测到",
    discover_candidate_title: "== 未内置的候选目录（猜测，需人工确认）==",
    discover_candidate_confidence: "{} — 标志 {}，家族猜测 {}（置信度 {}%）",
    discover_candidate_command: "   命令草稿: {}",
    discover_empty: "没找到候选目录。",
    discover_hint: "只扫描、不写入。命令草稿只是建议，确认后再自己执行。",

    chat_needs_room: "要说哪个房间？用 --room <名字>（房间名不含空格，用 - 或 _）",
    chat_needs_sub: "chat 只支持 send / read / wait，收到 {}",
    chat_needs_author: "没给 --as：你在房间里的名字，别人靠它点名你",
    bad_number: "{} 需要一个数字",
    chat_retry_after: "{} 秒后再试",
    seconds: "{} 秒",
    chat_bad_format: "chat 的 --format 只认 text / prompt / json，收到 {}",
    chat_send_bad_format: "chat send 只支持 --json 或 --format json / text；prompt 是给 chat read / wait 的",
    chat_needs_text: "没给要说的内容：直接接在命令后面，或者用 --stdin 从管道读",
    chat_sent: "已发到 {}（#{}）",
    chat_empty: "（这个房间还没有人说话）",
    chat_line: "#{} {}: {}",
    chat_wait_timeout: "等了 {}，{} 里没有比 #{} 更新的消息。想等更久加大 --timeout（如 --timeout 30m）；想直接看现有新话用 chat read",
    chat_no_server: "聊天室挂在留言服务上，但地址或令牌没配：设置 → 连接 → Call Me 里填上，本机服务要先启动。",
    chat_unreachable: "连不上留言服务 {}（{}）。本机服务可能没起：设置 → 连接 → Call Me → 启动本机服务。",
    chat_prompt_head: "[signalhub chat] 房间 {} · 你是 {} · 这一页 {} 条，最新 #{}",
    chat_prompt_roster: "房里的人：{}（@名字 就是点名；human 是用户本人）",
    chat_prompt_log: "最近的记录（#号是游标，也是别人说话的顺序）：",
    chat_prompt_rules: "\
规矩：
1. 只在被 @ 点名、或你确实有新信息时才发言。别人说完不等于你必须接一句。
2. 一次说清结论和要谁接手，不超过三行。不要复述别人刚说过的话。
3. 长内容写进文件，房间里只说路径和结论。",
    chat_prompt_reply: "\
要说话就用这条命令（把正文换成你要说的）：
  signalhub chat send --room {} --as {} \"…\"",
    chat_prompt_after: "下次读带上 --after {}，就只拿比你手上新的。",
    chat_take_head: "[signalhub chat] 房间 {} 有 {} 条 @{} 的新话：",
    chat_take_reply: "要回话：signalhub chat send --room {} --as {} \"…\"",
    chat_take_finish: "处理完再收工；跟你无关就别动。",
    chat_take_nudge: "[signalhub chat] 房间 {} 有 {} 条新话，没点你的名。要看：signalhub chat read --room {} --after {}",

    help: "\
signalhub {} —— 桌面悬浮状态灯的上报客户端

用法:
  signalhub <状态> [选项]            上报状态
  signalhub hook <智能体>            从 stdin 读智能体 hook 的 JSON 并上报
  signalhub status [--json]          查询当前聚合状态
  signalhub watch [选项]             跟随状态变化（终端里盯着，或 CI 里等状态）
  signalhub run [选项] -- <命令>     把一条命令包起来上报（通用适配，见下）
  signalhub ask [选项]               阻塞地问用户一句：灯上点允许 / 拒绝（见下）
  signalhub chat send|read|wait      多智能体共用的聊天室（见下）
  signalhub clear --session <id>     清除某个会话
  signalhub monitor on|off           全局暂停 / 恢复监控
  signalhub on | off                 monitor 的简写
  signalhub install hooks <智能体>   把 hook 写进智能体的配置文件
                                     加 --http 改用 HTTP 方式（不需要命令，
                                     Claude Code / CSC 支持；应用要在跑）
                                     加 --approve 装「从灯上审批」（HTTP 式，
                                     隐含 --http，要应用在跑）
  signalhub install approve <智能体> 装「从灯上审批」的命令式版本：hook 调
                                     signalhub ask，token 不写进配置
                                     （默认命令式，加 --http 用老的 HTTP 式）
  signalhub uninstall hooks <智能体> 移除本工具写进去的 hook
  signalhub diagnose [智能体]        打印一段排查文本（接不上时先跑它）
  signalhub discover [--json] [--root <目录>]  只读扫描本机装了哪些智能体，给出未知名目录的预设草稿
  signalhub add-agent [选项]         校验并追加一条自定义智能体预设（不覆盖已有条目）

状态:
  idle thinking working done attention permission error off
  off 作用在会话上等价于清除该会话；全局暂停请用 monitor off。
  状态名接受别名，如 blocked→error、completed→done、permission_request→permission。

选项:
  --session <id>    会话标识，默认 default
  --agent <name>    上报方名字，用于 UI 归因
  --source <type>   信号源类型：agent / system / custom（缺省按 --agent 推，
                    hook 报的是 agent，run 报的是 custom）。只影响「接入」页分组
  --cwd <path>      项目路径
  --group <name>    归属的组，默认 default。多分组时灯上每组一块牌
  --message <text>  悬停提示文本
  --ttl <时长>      覆盖默认过期时间，如 30s / 5m / 1h / 90（裸数字按秒）
  --json            status / watch 输出原始 JSON；chat send 输出 JSON（ok / room / seq）
  --dry-run         install / uninstall 只打印将要做的改动，不写文件
  --interval <时长>  watch 的轮询间隔，默认 500ms
  --until <状态>     watch 等到聚合变成该状态就退出 0（如 --until done）
  --timeout <时长>   watch 的等待上限，超时退出 1
  --port <n>        覆盖端口自动发现
  --id <id>         add-agent：预设 id（--agent / 上报时的名字）
  --name <name>     add-agent：界面上显示的名字
  --family <name>   add-agent：和哪一家同构（清单见「接入」页）
  --config <path>   add-agent：你自己的 hook 配置文件路径
  --marker <path>   add-agent：可选，判断装没装你的目录痕迹
  --command <name>  add-agent：可选，PATH 上的命令名
  --replace         add-agent：同 id 已存在且内容不同时覆盖（默认拒绝）
  --never-fail      任何错误都以退出码 0 结束（hook 模式隐含此行为；ask 除外）
  --room <name>      chat：房间名（不含空格，用 - 或 _）
  --as <name>        chat：你在房间里的名字（send 必填；read/wait 用于注入块）
  --after <seq>      chat：只要比这个游标新的（read 缺省给最近一页）
  --limit <n>        chat：这一页最多几条，默认 100、上限 200
  --chat-url <url>   chat：留言服务地址，缺省读设置里的 Call Me
  --chat-token <t>   chat：那个服务的令牌，缺省读设置（写在命令行上会被 ps 看到）
  -h, --help        显示本帮助；写在子命令后只看那一条（如 signalhub chat --help）
  -V, --version     显示版本

ask 的选项:
  --stdin           从 stdin 读智能体的 hook payload（命令式审批用这个）
  --tool <name>     这次调用是什么工具（默认 ask）
  --detail <text>   要问用户的那一行（没有 --stdin 时必填；太长会被截断，
                    截断过的只能拒绝 —— 看不全的东西不给一键放行）
  --target <word>   牌上的短词，默认从 detail 里取第一个实词
  --danger <key>    标一个危险分类：delete / force-push / rewrite / sql /
                    pipe-shell / disk / privilege / permissions
  --format <fmt>    claude（Claude Code 的 hook 应答）/ json（中立的
                    {\"decision\":…}）/ text（默认，打印一行，看退出码）

退出码:
  0  成功（ask 在 text 格式下表示「允许」）
  1  参数错误或服务端返回错误
  3  SignalHub 没有在运行
  10 ask：用户拒绝了（stdout 上是拒绝理由那句话）
  11 ask：没有拿到决定（没人点 / 超时 / 开关关着）

  run 是唯一例外：它把被包命令的退出码原样传出去。包一层不能改被包命令的语义，
  否则 CI 里 `signalhub run -- make test` 会永远是绿的。

  带 --json（或 chat 的 --format json）的调用失败时，stdout 只输出一行 JSON：
  {\"ok\":false,\"code\":\"…\",\"message\":\"…\",\"hint\":\"…\"}（hint 可有可无），
  退出码不变；稳定错误码表见 docs/api.md §3.2。

通用适配（signalhub run）:
  任何跑在终端里的工具都能这么接，不需要知道它自己的 hook 格式：

    signalhub run --agent aider -- aider --model sonnet

  开始前报 working，跑的过程中每 20 秒续期一次，退出后报 done（退出码 0）
  或 error（非零）。stdout / stderr 原样透传；灯没开的时候命令照跑。

  被包命令自己的选项写在 -- 之后 —— 那之后的一切都原样交给它，不会被当成
  我们的选项解析。

从灯上审批（signalhub ask）:
  两种接法，区别是「绕不绕得过去」：

  强闸门 —— 智能体的 hook 能读 stdout 当决定，装上就绕不过去：
    signalhub install approve claude-code
    （默认命令式，hook 里是 signalhub ask claude-code --stdin --format claude；
      加 --http 是老的 HTTP 式，别人的配置里会存 token）

  弱闸门 —— 任何能跑 shell 的都能用，但靠它自觉，**不是闸门**：
    signalhub ask --tool Bash --detail \"rm -rf build\"
    退出码 0 = 允许，10 = 拒绝，11 = 没人答。把这句话写进它自己的规矩里，
    它才会在动手之前来问。脚本 / CI / MCP 工具用同一条。
    **别给 ask 加 --never-fail**：它会把 10 压成 0，等于把「拒绝」说成「允许」，
    所以这条命令自己会忽略它。

  开关是「从灯上审批」（接入页），默认关；关着的时候上面两种都拿不到决定。

聊天室（signalhub chat）:
  几个智能体（加你）共用一条按 seq 排序的线程。房间挂在**留言服务**上，不是
  另起一个端口；所以先在「设置 → 连接 → Call Me」里填好地址与令牌，本机服务
  也要起着（否则 chat 会告诉你它连不上）。

    signalhub chat send --room dev --as claude \"接口改完了，@codex 补测试\"
    signalhub chat send --room dev --as claude \"…\" --json   # 一行 JSON：ok / room / seq
    signalhub chat read --room dev --format prompt    # 拼给智能体看的一段
    signalhub chat wait --room dev --as claude         # 阻塞等下一句，超时退出 1

  chat send 默认印一行「已发到 dev（#82）」；加 --json（或 --format json）则
  stdout 只打一行 JSON：ok / room / seq，脚本拿 seq 当下次 --after。

  --format prompt 会带三样东西：你是谁 / 最近的记录 / 一条可以直接跑的命令。
  少一样智能体就不会照做（只给记录，它会把话打在自己终端里）。

  没有「回合」机制：谁都能说，靠 prompt 里那三条规矩（只在被点名或有新信息时
  说、三行以内、长内容进文件）和每间房每小时 120 条的上限兜着。作者名是自报的，
  不当权限用 —— 能写就说明拿得到本机令牌。

智能体: {}
  install hooks 会改动它们的配置文件，写之前自动备份，且只动 hooks 这一个键。
  （Goose 例外：它是插件，装的是自己的目录，不碰你的共享配置。）
",

    help_chat: "\
signalhub chat —— 多智能体共用的聊天室（send / read / wait）

用法:
  signalhub chat send --room <房间> --as <名字> \"<正文>\" [--json]
  signalhub chat read --room <房间> [--as <名字>] [--after <seq>] [--limit <n>] [--format text|prompt|json]
  signalhub chat wait --room <房间> [--as <名字>] [--after <seq>] [--timeout <时长>] [--format text|prompt|json]

选项:
  --room <name>      房间名（不含空格，用 - 或 _）
  --as <name>        send 必填；read / wait 用于 prompt 里那句「你是谁」
  --after <seq>      只看比这个游标新的（read 缺省给最近一页；wait 缺省从当前最新开始等）
  --limit <n>        read 每页最多几条，默认 100、上限 200
  --timeout <时长>   wait 的等待上限，默认 10m；超时退出 1
  --interval <时长>  wait 的轮询间隔，默认 1s
  --format <fmt>     text（默认，一行一条）/ prompt（给智能体的一段）/ json（原样数据）
  --json             send 输出一行 JSON：{\"ok\":true,\"room\":\"…\",\"seq\":N}（等价 --format json）
  --chat-url <url>   覆盖留言服务地址（缺省读设置，或 SIGNALHUB_CHAT_URL）
  --chat-token <t>   覆盖令牌（缺省读设置，或 SIGNALHUB_CHAT_TOKEN；写在命令行上会被 ps 看到）

示例:
  signalhub chat send --room dev --as claude \"接口改完了，@codex 补测试\"
  signalhub chat send --room dev --as claude \"…\" --json
  signalhub chat read --room dev --format prompt
  signalhub chat wait --room dev --as claude --timeout 5m

说明:
  房间挂在留言服务上（设置 → 连接 → Call Me），不是 app 的状态端口；先在那边填好
  地址和令牌，并启动本机服务。没有回合机制：谁都能说，靠 prompt 里的规矩兜着。
  带 --json / --format json 的调用失败时 stdout 输出一行
  {\"ok\":false,\"code\":\"…\",\"message\":\"…\",\"hint\":\"…\"}（错误码见 docs/api.md §3.2）。
",

    help_ask: "\
signalhub ask —— 从灯上审批：阻塞地问用户一句，按退出码处理

用法:
  signalhub ask [选项]
  signalhub ask <智能体> --stdin --format claude    # 装进 hook 里的命令式审批

选项:
  --stdin           从 stdin 读智能体的 hook payload（命令式审批用这个）
  --tool <name>     这次调用是什么工具（默认 ask）
  --detail <text>   要问用户的那一行（没有 --stdin 时必填；太长会被截断，截断的只能拒绝）
  --target <word>   牌上的短词，默认从 detail 里取第一个实词
  --danger <key>    危险分类：delete / force-push / rewrite / sql / pipe-shell / disk / privilege / permissions
  --format <fmt>    claude（Claude Code 的 hook 应答）/ json（中立的 {\"decision\":…}）/ text（默认，看退出码）

退出码:
  0 允许    10 用户拒绝（stdout 是拒绝理由）    11 没拿到决定（没人点 / 超时 / 开关关着）

说明:
  开关是设置 → 接入页的「从灯上审批」，默认关。别给 ask 加 --never-fail：它会把
  10 压成 0，等于把拒绝说成允许，所以这条命令自己会忽略它。
  装上审批 hook：signalhub install approve <智能体>（见 signalhub install --help）。
",

    help_run: "\
signalhub run —— 把任何终端命令包起来上报（通用适配）

用法:
  signalhub run [选项] -- <命令> [参数…]

选项:
  --agent <name>    上报方名字（用于 UI 归因）
  --session <id>    会话标识，默认 default
  --group <name>    归属的组，默认 default
  --cwd <path>      项目路径
  --message <text>  悬停提示文本

行为:
  开始前报 working，运行中每 20 秒续期，退出后报 done（退出码 0）或 error（非零）。
  stdout / stderr 原样透传；SignalHub 没在跑时命令照跑。
  退出码就是被包命令自己的退出码（唯一不按 signalhub 退出码表来的子命令）。
  -- 之后的一切原样交给被包命令，不会被当成 signalhub 的选项。

示例:
  signalhub run --agent aider -- aider --model sonnet
  signalhub run --group ci -- make test
",

    help_install: "\
signalhub install / uninstall —— 把 hook 写进智能体的配置文件

用法:
  signalhub install hooks <智能体> [--http] [--approve] [--dry-run]
  signalhub install approve <智能体> [--http] [--dry-run]
  signalhub uninstall hooks <智能体> [--dry-run]

说明:
  写之前自动备份，只动 hooks 这一个键（Goose 例外：装的是它自己的目录）。
  默认命令式：hook 调 signalhub hook <智能体>。
  --http 改用 HTTP 上报（不需要命令，应用要在跑；Claude Code / CSC 支持）。
  --approve 装「从灯上审批」的 HTTP 版（隐含 --http）；装完还要在设置 → 接入页
  打开「从灯上审批」开关 —— 它是默认关的，而且是真正的闸门。
  --dry-run 只打印将要做的改动，不写文件。

install approve: 装命令式审批（hook 调 signalhub ask <智能体> --stdin --format claude，
token 不写进配置）；加 --http 用老的 HTTP 式。

智能体: 内置名见 signalhub --help 的 Agents 一节；自定义 id 来自 ~/.signalhub/agents.json。
写错名字会当场报错并给出近似建议。
",

    help_hook: "\
signalhub hook —— 上报模式的 hook 入口（由智能体的配置调用，一般不用手敲）

用法:
  signalhub hook <智能体> < payload.json

说明:
  从 stdin 读智能体 hook 的 JSON 并上报；事件表按智能体家族走（自定义预设按它的
  family 走同一张表）。hook 模式隐含 --never-fail：任何错误退出码都是 0，诊断写进
  stderr 和 hooks.log，绝不弄坏调用它的智能体。stdout 只在「聊天室有 @ 你的新话」时
  输出回注 JSON，其余一律为空（Gemini 例外：无话可说时打 {}）。
  智能体名写错会被明确报出来（含可用名单与近似建议），不会静默忽略。
",

    help_query: "\
signalhub status|watch|clear|monitor|on|off —— 查询与全局控制

用法:
  signalhub status [--json]                       查询当前聚合状态
  signalhub watch [--until <状态>] [--timeout <时长>] [--interval <时长>] [--json]
                                                  跟随状态变化：--until 等到就退出 0，超时退出 1
  signalhub clear --session <id>                  清除某个会话
  signalhub monitor on|off                        全局暂停 / 恢复监控
  signalhub on | off                              monitor 的简写

选项:
  --session <id>    clear 要清哪个会话
  --until <状态>    watch 等到聚合变成该状态就退出 0（可等 stale / offline 这类派生状态）
  --timeout <时长>  watch 的等待上限，超时退出 1
  --interval <时长> watch 的轮询间隔，默认 500ms
  --json            status 输出原始 JSON；watch 每次变化输出一行 JSON（可回放）
  --port <n>        覆盖端口自动发现

说明:
  watch 只在状态变化时输出；提示走 stderr，所以 `signalhub watch > 日志` 是干净的时间线。
  带 --json 时失败会在 stdout 输出一行 {\"ok\":false,\"code\":\"…\",\"message\":\"…\"}。
",

    help_add_agent: "\
signalhub add-agent —— 校验并追加一条自定义智能体预设（写进 ~/.signalhub/agents.json）

用法:
  signalhub add-agent --id <id> --name <名字> --family <家族> --config <路径> [选项]

必填:
  --id <id>        预设 id（--agent / 上报时的名字；小写 + 连字符，不能和内置重名）
  --name <name>    界面上显示的名字
  --family <name>  和哪一家同构（内置里能往共享 JSON 插 hook 的那几家，清单见设置 → 接入页）
  --config <path>  你自己的 hook 配置文件路径（相对主目录或绝对路径）

可选:
  --marker <path>  判断装没装的目录痕迹
  --command <name> PATH 上的命令名
  --replace        同 id 已存在且内容不同时覆盖（默认拒绝）

示例:
  signalhub add-agent --id my-agent --name MyAgent --family claude-code --config .myagent/settings.json
  signalhub install hooks my-agent
",

    help_discover: "\
signalhub diagnose / discover —— 排查与只读扫描

用法:
  signalhub diagnose [智能体]                  打印一段排查文本（接不上时先跑它）
  signalhub discover [--json] [--root <目录>]  只读扫描本机装了哪些智能体，给未知名目录预设草稿

选项:
  --json        discover 输出 JSON
  --root <目录> discover 扫哪个目录，默认主目录

说明:
  diagnose 的文本和设置页「复制诊断信息」是同一份；位置参数只看内置名，自定义预设
  按内置去查会显示错误的配置路径，所以明确拒绝。
  discover 只扫描、不写入；命令草稿只是建议，确认后自己执行。
",

    help_footer: "完整帮助（全部命令与选项）：signalhub --help",

};

pub const EN: CliText = CliText {
    missing_value: "{} needs a value",
    port_not_number: "--port needs a number, got {}",
    unknown_option: "Unknown option {}; see --help",
    bad_duration: "Cannot parse duration {}; try 30s / 5m / 1h",
    duration_too_big: "Duration {} is too large",
    no_command: "Missing a state or subcommand; see --help",
    hook_needs_agent: "hook needs an agent name, e.g. signalhub hook claude-code",
    agent_needed: "{} needs an agent name, e.g. signalhub {} claude-code",
    monitor_needs_on_off: "monitor needs on or off, got {}",
    nothing: "(none)",
    only_hooks: "{} only supports hooks, got {}",
    too_many_args: "Unexpected extra arguments: {}",
    unknown_command: "Unknown command or state {}; reportable states: {}; see --help for other subcommands",
    did_you_mean: "; did you mean {}?",
    derived_state: "{} is an aggregate-derived state and cannot be reported; reportable states: {}",
    unknown_agent: "Unknown agent {}; available: {} (built-ins plus custom presets in ~/.signalhub/agents.json)",

    app_not_running: "SignalHub is not running",
    not_running_next: "SignalHub is not running. Start it first (SignalHub icon in the menu bar tray); if it is already running, check that --port matches the port it listens on, or run signalhub diagnose",
    no_port_file: "{} (no ~/.signalhub/port; if it is running, that file was probably deleted — restarting the app rewrites it, and a running app re-checks every minute)",
    no_token_file: "{} (no ~/.signalhub/token; same as above — restart the app, or wait for its own check)",
    read_port_failed: "Could not read the port: {}",
    read_token_failed: "Could not read the token: {}",

    hint_start_app: "Start SignalHub (menu bar tray icon); if it is already running, check --port or run signalhub diagnose",
    hint_restart_auth: "Restart SignalHub so it rewrites port / token, then retry",
    hint_start_chat_service: "Start the local service under Settings -> Connectors -> Call Me, then retry",
    hint_chat_configure: "Fill in the URL and token under Settings -> Connectors -> Call Me, and start the local service",
    hint_retry_later: "Retry later; when rate-limited, wait the seconds named in message",
    hint_wait_longer: "Raise --timeout, or use chat read to see existing messages now",

    request_timeout: "Request timed out — the app may be running but stuck",
    request_failed: "Request failed: {}",
    read_response_failed: "Could not read the response: {}",
    server_error: "Server returned {}: {}",

    report_ok: "{} → aggregate {} ({} session{})",
    no_change: ", no change",

    status_aggregate: "Aggregate: {}",
    status_paused: "Monitoring: paused",
    status_hint: "Hint: {}",
    status_sessions: "Sessions: {}",
    session_agent: "  {}",
    session_message: "  \"{}\"",

    watch_until_hint: "Waiting for the aggregate to become {}… (Ctrl-C to cancel)",
    watch_follow_hint: "Following state changes (Ctrl-C to quit)",
    watch_line: "{}  {} sessions",
    watch_timeout: "Timed out: still {}, never became {}",
    until_unknown: "--until {} is not a known state; available: {}",

    clear_line: "Session {} {} (aggregate {})",
    clear_removed: "cleared",
    clear_absent: "did not exist",
    monitor_line: "Monitoring {} (aggregate {})",
    monitor_paused: "paused",
    monitor_resumed: "resumed",

    install_title: "{} hooks{}",
    installed: " installed",
    uninstalled: " removed",
    dry_run_suffix: " (dry run, nothing written)",
    install_command: "  command  {}",
    unknown_source: "Unknown source type {}; only agent / system / custom are accepted",
    http_needs_port: "Cannot read the report service port ({}) — the app is not running, so the URL we would write is certainly wrong.",

    approve_needs_token: "Cannot read the token ({}) — the app is not running. The approval hook carries a token, and without one the entry we write would be rejected.",
    approve_needs_switch: "  Also turn on \"Approve from the lamp\" on the Connect page in SignalHub — it is off by default and it is the real gate: while it is off the endpoint says nothing, and every question still goes to the terminal.",
    http_no_replay: "  Note: the HTTP mode is synchronous (the other side's schema has no async), so each event can block for up to 5 seconds; when the app is not running the event is dropped outright, unlike command-style hooks which spool and replay. Prefer command-style when you can.",
    custom_command_only: "A custom preset (an entry in ~/.signalhub/agents.json) only supports command-style hooks: --http and --approve rely on that agent's documented response format, and nobody has verified the one you added. Drop the flag and run it again.",
    diagnose_no_custom: "{} is a custom preset, and diagnose has no section for it yet — it looks everything up under the built-in agent's paths, so running it for a custom preset would show the wrong config path. The config path, the command and the last report are all on that row in the Connect page.",

    install_config: "  config   {}",
    install_backup: "  backup   {}",
    install_added: "  added    {} events",
    install_updated: "  updated  {} events (the command changed)",
    install_skipped: "  skipped  {} (already present with the same command)",
    install_removed_handlers: "  removed  {} handlers",
    install_no_change: "Nothing to change.",
    dry_run_footer: "That was a dry run; drop --dry-run to actually write.",
    install_restart: "Restart {} to take effect.",
    path_warning_1: "Note: signalhub is not on PATH, so an absolute path was written.",
    path_warning_2: "      If that binary is moved or deleted, the hook fails silently.",
    path_warning_3: "      Put it on PATH (symlink to /usr/local/bin, say) and re-run to use the bare name.",
    uninstall_nothing: "No hooks installed by this tool were found; nothing to change.",

    add_agent_done: "Preset {} {} in {}",
    add_agent_added: "added",
    add_agent_unchanged: "already present, unchanged",
    add_agent_replaced: "replaced",
    add_agent_hint: "Next, run signalhub install hooks {}; switching back to SignalHub's settings refreshes the row.",
    add_agent_needs: "add-agent is missing required options: {}. Example: signalhub add-agent --id my-agent --name \"My Agent\" --family claude-code --config .my-agent/settings.json",

    run_needs_command: "run needs a command, after --, e.g. signalhub run --agent aider -- aider",
    run_report_failed: "Report failed ({}); running the command anyway",
    run_spawn_failed: "Could not start {}: {}",
    run_wait_failed: "Could not wait for {}: {}",
    run_wait_thread_died: "The thread waiting on the child process died unexpectedly",

    read_stdin_failed: "Could not read stdin: {}",
    stdin_not_json: "stdin is not valid JSON: {}",
    hook_failed: "failed: {}",
    hook_spooled: "failed: {} (saved, but **not all of it will survive**: the cap is 200 records, and only the unexpired ones get replayed when the app starts)",
    hook_spooled_evicted: "failed: {} (saved, but this one dropped {} older records to make room)",

    ask_allow: "allow",
    ask_denied_fallback: "Denied from SignalHub (the desk lamp). Do not retry this call; ask the user what to do instead.",
    ask_needs_detail: "ask needs --detail (what you want to ask the user), or --stdin to read it from an agent's hook payload",
    ask_bad_format: "--format accepts claude / json / text, got {}",
    ask_bad_danger: "--danger does not know {}; available: {}",
    ask_not_permission: "This is not a PermissionRequest (nothing needs asking), so no request was sent",
    ask_no_answer: "No decision: nobody clicked, it timed out, \"Approve from the lamp\" is off, or SignalHub is not running. Check hooks.log or the row on the Connect page.",
    approve_install_title: "{} approval hook (command style){}",
    approve_install_hint: "  Command-style approval keeps the token out of the config: the CLI reads ~/.signalhub/token itself each time. Turn on \"Approve from the lamp\" on the Connect page afterwards.",

    tool_v_exec: "Running",
    tool_v_edit: "Editing",
    tool_v_read: "Reading",
    tool_v_search: "Searching",
    tool_v_net: "Fetching",
    tool_doing: "{} {}",

    home_dir_missing: "Cannot find the home directory; pass --root to choose one",
    discover_root: "Scanning: {}",
    discover_builtin_title: "== Built-in presets ==",
    discover_builtin_full: "{} — fully installed (directory and command both present)",
    discover_builtin_marker_only: "{} — partial: directory present, command not on PATH",
    discover_builtin_command_only: "{} — partial: command on PATH, directory absent",
    discover_builtin_none: "{} — not detected",
    discover_candidate_title: "== Unknown candidate directories (guesses, verify manually) ==",
    discover_candidate_confidence: "{} — markers {}, family guess {} (confidence {}%)",
    discover_candidate_command: "   Draft command: {}",
    discover_empty: "No candidate directories found.",
    discover_hint: "Scan only; nothing is written. Draft commands are suggestions — verify before running.",

    chat_needs_room: "Which room? Pass --room <name> (no spaces; use - or _)",
    chat_needs_sub: "chat only supports send / read / wait, got {}",
    chat_needs_author: "Missing --as: your name in the room, which is how others @-mention you",
    bad_number: "{} needs a number",
    chat_retry_after: "retry in {}s",
    seconds: "{}s",
    chat_bad_format: "chat --format accepts text / prompt / json, got {}",
    chat_send_bad_format: "chat send accepts --json or --format json / text; prompt is for chat read / wait",
    chat_needs_text: "Nothing to say: put the text after the command, or pipe it with --stdin",
    chat_sent: "Sent to {} (#{})",
    chat_empty: "(nobody has said anything in this room yet)",
    chat_line: "#{} {}: {}",
    chat_wait_timeout: "Waited {}, but {} has nothing newer than #{}. Raise --timeout (e.g. --timeout 30m) to wait longer, or use chat read to see existing messages",
    chat_no_server: "The chat rooms live on the Call Me server, but its URL or token is not set: fill both in Settings → Connectors → Call Me, and start the local service first.",
    chat_unreachable: "Cannot reach the Call Me server at {} ({}). The local service may be stopped: Settings → Connectors → Call Me → Start local service.",
    chat_prompt_head: "[signalhub chat] room {} · you are {} · {} messages on this page, latest #{}",
    chat_prompt_roster: "In the room: {} (@name mentions someone; human is the user)",
    chat_prompt_log: "Recent messages (# is the cursor, and the order people spoke in):",
    chat_prompt_rules: "\
Rules:
1. Speak only when you are @-mentioned or you genuinely have something new. Someone finishing a sentence does not oblige you to answer.
2. Give the conclusion and who takes over next, in three lines at most. Do not restate what was just said.
3. Put long content in a file; mention its path and the conclusion here.",
    chat_prompt_reply: "\
To speak, use this command (replace the text with what you want to say):
  signalhub chat send --room {} --as {} \"…\"",
    chat_prompt_after: "Next time pass --after {} to get only what is newer than you already have.",
    chat_take_head: "[signalhub chat] room {} has {} new message(s) addressed to @{}:",
    chat_take_reply: "To reply: signalhub chat send --room {} --as {} \"…\"",
    chat_take_finish: "Deal with that, then wrap up; ignore it if it is not yours.",
    chat_take_nudge: "[signalhub chat] room {} has {} new message(s), none addressed to you. To read: signalhub chat read --room {} --after {}",

    help: "\
signalhub {} — reporting client for the desktop status lamp

Usage:
  signalhub <state> [options]        Report a state
  signalhub hook <agent>             Read an agent hook's JSON from stdin and report it
  signalhub status [--json]          Query the current aggregate
  signalhub watch [options]          Follow state changes (watch in a terminal, or wait in CI)
  signalhub run [options] -- <cmd>   Wrap a command and report for it (see below)
  signalhub ask [options]            Block and ask the user: allow / deny on the lamp
  signalhub chat send|read|wait      A room several agents share (see below)
  signalhub clear --session <id>     Clear a session
  signalhub monitor on|off           Pause / resume monitoring globally
  signalhub on | off                 Shorthand for monitor
  signalhub install hooks <agent>    Write hooks into an agent's config file
                                     add --http to use the HTTP mode instead
                                     (no command needed; Claude Code and CSC;
                                     the app must be running)
                                     add --approve for approval-from-the-lamp
                                     in HTTP mode (implies --http)
  signalhub install approve <agent>  Install approval-from-the-lamp in command
                                     mode: the hook calls signalhub ask, and the
                                     token stays out of the config
                                     (command mode by default; --http for the old way)
  signalhub uninstall hooks <agent>  Remove the hooks this tool wrote
  signalhub diagnose [agent]         Print a troubleshooting block (run this first)
  signalhub discover [--json] [--root <dir>]  Read-only scan of installed agents, with preset drafts for unknown dirs
  signalhub add-agent [options]      Validate and append a custom agent preset

States:
  idle thinking working done attention permission error off
  Reporting off for a session is the same as clearing it; use monitor off to pause
  everything. Aliases are accepted, e.g. blocked→error, completed→done.

Options:
  --session <id>    Session identifier, default default
  --agent <name>    Reporter name, used for attribution in the UI
  --source <type>   Source type: agent / system / custom (defaults to an inference
                    from --agent; hook reports agent, run reports custom). Only
                    affects how the Connect page groups sources
  --cwd <path>      Project path
  --group <name>    Group to file this under; default default. One sign per group
  --message <text>  Tooltip text
  --ttl <dur>       Override the default expiry, e.g. 30s / 5m / 1h / 90 (bare = seconds)
  --json            status / watch print raw JSON; chat send prints JSON (ok / room / seq)
  --dry-run         install / uninstall only print what they would change
  --interval <dur>  watch polling interval, default 500ms
  --until <state>   watch exits 0 once the aggregate becomes that state
  --timeout <dur>   watch gives up after this long, exiting 1
  --port <n>        Override port auto-discovery
  --id <id>         add-agent: preset id (the --agent / reported name)
  --name <name>     add-agent: display name in the UI
  --family <name>   add-agent: which built-in family you mirror (see Connect page)
  --config <path>   add-agent: path to your own hook config file
  --marker <path>   add-agent: optional directory whose presence means installed
  --command <name>  add-agent: optional executable name on PATH
  --replace         add-agent: overwrite an existing id when contents differ
  --never-fail      Exit 0 on any error (implied by hook mode; never for ask)
  --room <name>     chat: room name (no spaces; use - or _)
  --as <name>       chat: your name in the room (required for send)
  --after <seq>     chat: only what is newer than this cursor
  --limit <n>       chat: page size, default 100, max 200
  --chat-url <url>  chat: Call Me server URL; defaults to Settings
  --chat-token <t>  chat: that server's token; defaults to Settings (a flag is
                    visible in ps, so prefer the default)
  -h, --help        Show this help; after a subcommand, show only that one (e.g. signalhub chat --help)
  -V, --version     Show the version

ask options:
  --stdin           Read an agent's hook payload from stdin (command-mode approval)
  --tool <name>     What tool this call is (default ask)
  --detail <text>   The line to show the user (required without --stdin; too long
                    gets truncated, and a truncated detail can only be denied —
                    nothing you cannot read in full gets a one-click allow)
  --target <word>   The short word on the sign; defaults to the first real word
  --danger <key>    Tag a danger kind: delete / force-push / rewrite / sql /
                    pipe-shell / disk / privilege / permissions
  --format <fmt>    claude (Claude Code's hook reply) / json (neutral
                    {\"decision\":…}) / text (default: one line, read the exit code)

Exit codes:
  0  success (for ask in text format: allowed)
  1  bad arguments, or the server returned an error
  3  SignalHub is not running
  10 ask: the user denied it (stdout carries the deny message)
  11 ask: no decision (nobody clicked / timed out / the switch is off)

  run is the one exception: it passes the wrapped command's exit code straight
  through. Wrapping must not change what the command means, or
  `signalhub run -- make test` in CI would always be green.

  When a call with --json (or chat's --format json) fails, stdout is a single JSON
  line: {\"ok\":false,\"code\":\"…\",\"message\":\"…\",\"hint\":\"…\"} (hint may be absent);
  the exit code is unchanged. Stable error codes are in docs/api.md §3.2.

Wrapping any command (signalhub run):
  Any tool that runs in a terminal can be hooked up this way — no need to know its
  own hook format:

    signalhub run --agent aider -- aider --model sonnet

  Reports working before it starts, renews every 20 seconds while it runs, and
  reports done (exit 0) or error (non-zero) when it exits. stdout / stderr pass
  straight through; if the lamp is not running the command runs anyway.

  The wrapped command's own options go after -- : everything past that is handed
  over untouched rather than parsed as ours.

Approval from the lamp (signalhub ask):
  Two ways in, and the difference is whether it can be bypassed.

  Hard gate - the agent's hook can read stdout as the decision, so it cannot skip:
    signalhub install approve claude-code
    (command mode by default; the hook is signalhub ask claude-code --stdin
     --format claude. Add --http for the old HTTP mode, which stores a token in
     someone else's config.)

  Soft gate - anything that can run a shell, but it is self-discipline, NOT a gate:
    signalhub ask --tool Bash --detail \"rm -rf build\"
    Exit code 0 = allow, 10 = deny, 11 = no answer. Put that rule into the agent's
    own instructions and it will ask before acting. Scripts / CI / MCP tools use
    the same command.
    **Do not add --never-fail to ask**: it would squash 10 into 0, which reports a
    deny as an allow - so the command ignores that flag entirely.

  The switch is \"Approve from the lamp\" on the Connect page, off by default; while
  it is off neither route gets a decision.

Rooms (signalhub chat):
  A single seq-ordered thread that several agents (and you) share. Rooms live on
  the **Call Me server** rather than a port of their own: fill in the URL and
  token under Settings -> Connectors -> Call Me, and keep the local service
  running (chat tells you when it cannot connect).

    signalhub chat send --room dev --as claude \"API done, @codex add tests\"
    signalhub chat send --room dev --as claude \"…\" --json   # one JSON line: ok / room / seq
    signalhub chat read --room dev --format prompt    # a block for the agent
    signalhub chat wait --room dev --as claude        # block for the next line

  chat send prints one line (sent to dev (#82)) by default; with --json (or
  --format json) stdout is a single JSON line: ok / room / seq. Scripts can use
  seq as the next --after.

  --format prompt carries three things: who you are, the recent log, and a
  command that can be run as-is. Without the command the agent just prints into
  its own terminal; without the log it speaks without context.

  There is no turn-taking: anyone may speak. Three rules in the prompt (speak
  only when mentioned or you have something new, three lines at most, long
  content goes into a file) plus a cap of 120 messages per room per hour keep
  two agents from complimenting each other forever. Author names are
  self-declared, not a permission: being able to write means you hold the local
  token.

Agents: {}
  install hooks edits their config files; it backs each one up first and only
  touches the hooks key. (Goose is the exception: it is a plugin, so we install
  into its own directory and leave your shared config alone.)
",

    help_chat: "\
signalhub chat — a room several agents share (send / read / wait)

Usage:
  signalhub chat send --room <room> --as <name> \"<text>\" [--json]
  signalhub chat read --room <room> [--as <name>] [--after <seq>] [--limit <n>] [--format text|prompt|json]
  signalhub chat wait --room <room> [--as <name>] [--after <seq>] [--timeout <dur>] [--format text|prompt|json]

Options:
  --room <name>      room name (no spaces; use - or _)
  --as <name>        required for send; for read / wait it fills \"who you are\" in prompt
  --after <seq>      only what is newer than this cursor (read defaults to the latest page;
                     wait defaults to waiting from the current newest)
  --limit <n>        max messages per page for read, default 100, max 200
  --timeout <dur>    wait's deadline, default 10m; exits 1 when it runs out
  --interval <dur>   wait polling interval, default 1s
  --format <fmt>     text (default, one line each) / prompt (a block for the agent) / json (raw data)
  --json             send prints one JSON line: {\"ok\":true,\"room\":\"…\",\"seq\":N} (same as --format json)
  --chat-url <url>   override the Call Me server URL (default from Settings, or SIGNALHUB_CHAT_URL)
  --chat-token <t>   override the token (default from Settings, or SIGNALHUB_CHAT_TOKEN; a flag is visible in ps)

Examples:
  signalhub chat send --room dev --as claude \"API done, @codex add tests\"
  signalhub chat send --room dev --as claude \"…\" --json
  signalhub chat read --room dev --format prompt
  signalhub chat wait --room dev --as claude --timeout 5m

Notes:
  Rooms live on the Call Me server (Settings -> Connectors -> Call Me), not on the app's
  state port: fill in the URL and token there and start the local service first.
  There is no turn-taking: anyone may speak; the prompt rules and the hourly cap keep
  agents civil. When a call with --json / --format json fails, stdout is one line:
  {\"ok\":false,\"code\":\"…\",\"message\":\"…\",\"hint\":\"…\"} (codes in docs/api.md §3.2).
",

    help_ask: "\
signalhub ask — approval from the lamp: block and ask the user, decide by exit code

Usage:
  signalhub ask [options]
  signalhub ask <agent> --stdin --format claude    # command-mode approval inside a hook

Options:
  --stdin           Read an agent's hook payload from stdin (command-mode approval)
  --tool <name>     What tool this call is (default ask)
  --detail <text>   The line to show the user (required without --stdin; too long is
                    truncated, and a truncated detail can only be denied)
  --target <word>   The short word on the sign; defaults to the first real word of detail
  --danger <key>    Danger kind: delete / force-push / rewrite / sql / pipe-shell / disk / privilege / permissions
  --format <fmt>    claude (Claude Code's hook reply) / json (neutral {\"decision\":…}) / text (default: read the exit code)

Exit codes:
  0 allow    10 user denied (stdout carries the deny message)    11 no decision (nobody clicked / timed out / switch off)

Notes:
  The switch is \"Approve from the lamp\" on the Connect page, off by default.
  Do not add --never-fail to ask: it would squash 10 into 0, reporting a deny as an
  allow, so the command ignores it entirely.
  Install the approval hook: signalhub install approve <agent> (see signalhub install --help).
",

    help_run: "\
signalhub run — wrap any terminal command and report for it (universal adapter)

Usage:
  signalhub run [options] -- <command> [args…]

Options:
  --agent <name>    Reporter name (used for attribution in the UI)
  --session <id>    Session identifier, default default
  --group <name>    Group to file this under; default default
  --cwd <path>      Project path
  --message <text>  Tooltip text

Behavior:
  Reports working before it starts, renews every 20 seconds, reports done (exit 0) or
  error (non-zero) when it exits. stdout / stderr pass straight through; if SignalHub
  is not running the command still runs.
  The exit code is the wrapped command's own (the one subcommand outside signalhub's
  exit code table). Everything after -- goes to the wrapped command untouched.

Examples:
  signalhub run --agent aider -- aider --model sonnet
  signalhub run --group ci -- make test
",

    help_install: "\
signalhub install / uninstall — write hooks into an agent's config file

Usage:
  signalhub install hooks <agent> [--http] [--approve] [--dry-run]
  signalhub install approve <agent> [--http] [--dry-run]
  signalhub uninstall hooks <agent> [--dry-run]

Notes:
  Each file is backed up first and only the hooks key is touched (Goose is the
  exception: we install into its own directory).
  Default is command mode: the hook calls signalhub hook <agent>.
  --http uses the HTTP mode instead (no command needed; the app must be running;
  Claude Code and CSC support it).
  --approve installs \"Approve from the lamp\" in HTTP mode (implies --http); after
  installing, turn on the \"Approve from the lamp\" switch on the Connect page — it is
  off by default and is the real gate.
  --dry-run only prints what would change, writing nothing.

install approve: command-mode approval (the hook calls signalhub ask <agent> --stdin
--format claude; the token stays out of the config); add --http for the old HTTP mode.

Agent: a built-in name (see Agents in signalhub --help) or a custom id from
~/.signalhub/agents.json. A mistyped name fails right away with a suggestion.
",

    help_hook: "\
signalhub hook — the hook entry point for reporting (called by agent configs; rarely typed)

Usage:
  signalhub hook <agent> < payload.json

Notes:
  Reads an agent hook's JSON from stdin and reports it; the event table follows the
  agent's family (a custom preset uses its family's table).
  Hook mode implies --never-fail: every error exits 0 and diagnostics go to stderr and
  hooks.log, so the hook can never break the agent that calls it. stdout stays empty
  except for the chat re-injection JSON when a room has @you/@human messages (Gemini gets {}
  when there is nothing to say).
  An unknown agent name is reported explicitly (with available names and a suggestion)
  rather than silently ignored.
",

    help_query: "\
signalhub status|watch|clear|monitor|on|off — queries and global controls

Usage:
  signalhub status [--json]                       Query the current aggregate state
  signalhub watch [--until <state>] [--timeout <dur>] [--interval <dur>] [--json]
                                                  Follow changes: --until exits 0 when reached; timeout exits 1
  signalhub clear --session <id>                  Clear a session
  signalhub monitor on|off                        Pause / resume monitoring globally
  signalhub on | off                              Shorthand for monitor

Options:
  --session <id>    which session clear drops
  --until <state>   watch exits 0 once the aggregate becomes that state (derived states
                    such as stale / offline can be waited for too)
  --timeout <dur>   watch's deadline; exits 1 when it runs out
  --interval <dur>  watch polling interval, default 500ms
  --json            status prints raw JSON; watch prints one JSON line per change (replayable)
  --port <n>        Override port auto-discovery

Notes:
  watch prints only on change; hints go to stderr, so `signalhub watch > log` is a clean
  timeline. With --json, a failure prints one line {\"ok\":false,\"code\":\"…\",\"message\":\"…\"} on stdout.
",

    help_add_agent: "\
signalhub add-agent — validate and append a custom agent preset (~/.signalhub/agents.json)

Usage:
  signalhub add-agent --id <id> --name <name> --family <family> --config <path> [options]

Required:
  --id <id>         preset id (the --agent / reported name; lowercase + hyphens, no built-in clash)
  --name <name>     display name in the UI
  --family <name>   which built-in family it mirrors (those that write hooks into a shared
                    JSON config; see the Connect page for the list)
  --config <path>   path to your own hook config file (relative to home, or absolute)

Optional:
  --marker <path>   directory whose presence means installed
  --command <name>  executable name on PATH
  --replace         overwrite an existing id when contents differ (refused by default)

Examples:
  signalhub add-agent --id my-agent --name MyAgent --family claude-code --config .myagent/settings.json
  signalhub install hooks my-agent
",

    help_discover: "\
signalhub diagnose / discover — troubleshooting and read-only scanning

Usage:
  signalhub diagnose [agent]                  Print a troubleshooting block (run this first)
  signalhub discover [--json] [--root <dir>]  Read-only scan of installed agents, with preset drafts

Options:
  --json        discover prints JSON
  --root <dir>  directory for discover to scan, default home

Notes:
  diagnose prints the same text as \"Copy diagnostics\" in Settings; its positional
  argument takes built-in names only (a custom preset would be looked up along the
  built-in paths and show wrong config paths, so it is refused).
  discover scans only and writes nothing; command drafts are suggestions to run yourself.
",

    help_footer: "Full help (all commands and options): signalhub --help",

};

/// 取某一语言的文案。
pub fn text(lang: Lang) -> &'static CliText {
    match lang {
        Lang::Zh => &ZH,
        Lang::En => &EN,
    }
}

/// 把模板里的 `{}` 从左往右换成 `args`。
///
/// **占位符和参数的个数必须相等**，否则 debug 下会在这里炸 —— 那是刻意的：接收
/// 一侧写错（文案里多一个 `{}`）会漏出一个字面的 `{}`，而少一个则会静默丢掉一个
/// 参数，两种都很难在界面上注意到。CI 跑的是 debug 测试，所以能挡住。
pub fn fill(template: &str, args: &[&str]) -> String {
    debug_assert_eq!(
        template.matches("{}").count(),
        args.len(),
        "文案 {template:?} 的占位符和参数对不上"
    );

    let mut out = String::with_capacity(template.len() + 32);
    let mut rest = template;
    for arg in args {
        match rest.split_once("{}") {
            Some((head, tail)) => {
                out.push_str(head);
                out.push_str(arg);
                rest = tail;
            }
            // 参数比占位符多：上面那句 debug_assert 已经报过了，这里只是别再炸一次
            None => break,
        }
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fill_replaces_in_order_and_leaves_the_rest_alone() {
        assert_eq!(fill("a {} b {}", &["1", "2"]), "a 1 b 2");
        assert_eq!(fill("no placeholders", &[]), "no placeholders");
        // 参数里有 `{}` 也不该被再替换一次（是替换结果，不是模板）
        assert_eq!(fill("{}", &["{}"]), "{}");
    }

    /// **两份文案的字段必须一一对应。** 这是一条防漏译的测试：`CliText` 的字段全是
    /// `&'static str`，加一条新的却只往一边填，编译器**不会**说话（另一边还是
    /// 合法的），表现就是英文界面上冒出一句中文。
    ///
    /// 这里比的是「同一字段在两边都非空」，加上一条「英文那份里不许有 CJK」——
    /// 后者才是真正抓得住漏译的那条（把中文抄进英文那一列是最常见的错法）。
    #[test]
    fn both_languages_are_filled_in_and_english_has_no_chinese() {
        let zh_fields = field_values(&ZH);
        let en_fields = field_values(&EN);
        assert_eq!(zh_fields.len(), en_fields.len());

        for ((name, zh), (_, en)) in zh_fields.iter().zip(en_fields.iter()) {
            assert!(!zh.trim().is_empty(), "{name} 中文那份是空的");
            assert!(!en.trim().is_empty(), "{name} 英文那份是空的");
            assert!(
                !en.chars().any(is_cjk),
                "{name} 的英文那份里还有中文：{}",
                &en[..en.len().min(60)]
            );
            // 占位符个数也要一致，否则 `fill` 会在其中一种语言下炸
            assert_eq!(
                zh.matches("{}").count(),
                en.matches("{}").count(),
                "{name} 两边占位符个数不一样"
            );
        }
    }

    /// **占位符只能写成 `{}`。**
    ///
    /// [`fill`] 只认这一个形状。写成 `{err}` 有两个后果，都很贵：release 构建里
    /// 原样吐出 `{err}` 字面量；debug 构建里 `fill` 的 `debug_assert_eq!` 直接
    /// panic —— 「模板里有几个 `{}`」和「调用点传了几个参数」对不上。
    ///
    /// 2026-12 的 `install hooks --http` 正是栽在这里（`http_needs_port` /
    /// `approve_needs_token` 写着 `{err}`），而且只在「app 没跑就先装 --http」
    /// 这条路上出现，平时碰不到、被用户撞上了才发现。
    ///
    /// 所以这里不盯着那两个字段，而是把「出现了别的形状的占位符」本身当成错误：
    /// 换个字段、换个写法，同样的错还会再来一次。
    #[test]
    fn placeholders_are_only_bare_braces() {
        // 判据：`{` 与最近的 `}` 之间全是标识符字符 —— 那就是「看起来像占位符」
        // 的那种。正文里的 JSON 示例（`{"url":"…"}`）中间有 `"` 和 `:`，不会误伤。
        fn offending(text: &str) -> Option<String> {
            let mut rest = text;
            while let Some(open) = rest.find('{') {
                rest = &rest[open + 1..];
                let Some(close) = rest.find('}') else { break };
                let inner = &rest[..close];
                if !inner.is_empty()
                    && inner
                        .chars()
                        .all(|c| c.is_ascii_alphanumeric() || c == '_')
                {
                    return Some(format!("{{{inner}}}"));
                }
                rest = &rest[close..];
            }
            None
        }

        for (name, zh) in field_values(&ZH) {
            assert_eq!(
                offending(zh),
                None,
                "{name} 的中文那份里有非 `{{}}` 占位符：{}",
                zh
            );
        }
        for (name, en) in field_values(&EN) {
            assert_eq!(
                offending(en),
                None,
                "{name} 的英文那份里有非 `{{}}` 占位符：{}",
                en
            );
        }
    }

    fn field_values(t: &CliText) -> Vec<(&'static str, &'static str)> {
        // 手写一遍字段清单：宏能省掉它，但那样就得引入一个宏只为这个测试，
        // 而且字段一多宏本身也会变得不好读。漏掉一个字段的代价是**少检查一条**，
        // 不是检查错 —— 可以接受。
        vec![
            ("missing_value", t.missing_value),
            ("port_not_number", t.port_not_number),
            ("unknown_option", t.unknown_option),
            ("bad_duration", t.bad_duration),
            ("duration_too_big", t.duration_too_big),
            ("no_command", t.no_command),
            ("hook_needs_agent", t.hook_needs_agent),
            ("agent_needed", t.agent_needed),
            ("monitor_needs_on_off", t.monitor_needs_on_off),
            ("nothing", t.nothing),
            ("only_hooks", t.only_hooks),
            ("too_many_args", t.too_many_args),
            ("unknown_command", t.unknown_command),
            ("did_you_mean", t.did_you_mean),
            ("derived_state", t.derived_state),
            ("unknown_agent", t.unknown_agent),
            ("app_not_running", t.app_not_running),
            ("not_running_next", t.not_running_next),
            ("no_port_file", t.no_port_file),
            ("no_token_file", t.no_token_file),
            ("read_port_failed", t.read_port_failed),
            ("read_token_failed", t.read_token_failed),
            ("hint_start_app", t.hint_start_app),
            ("hint_restart_auth", t.hint_restart_auth),
            ("hint_start_chat_service", t.hint_start_chat_service),
            ("hint_chat_configure", t.hint_chat_configure),
            ("hint_retry_later", t.hint_retry_later),
            ("hint_wait_longer", t.hint_wait_longer),
            ("request_timeout", t.request_timeout),
            ("request_failed", t.request_failed),
            ("read_response_failed", t.read_response_failed),
            ("server_error", t.server_error),
            ("report_ok", t.report_ok),
            ("no_change", t.no_change),
            ("status_aggregate", t.status_aggregate),
            ("status_paused", t.status_paused),
            ("status_hint", t.status_hint),
            ("status_sessions", t.status_sessions),
            ("session_agent", t.session_agent),
            ("session_message", t.session_message),
            ("watch_until_hint", t.watch_until_hint),
            ("watch_follow_hint", t.watch_follow_hint),
            ("watch_line", t.watch_line),
            ("watch_timeout", t.watch_timeout),
            ("until_unknown", t.until_unknown),
            ("clear_line", t.clear_line),
            ("clear_removed", t.clear_removed),
            ("clear_absent", t.clear_absent),
            ("monitor_line", t.monitor_line),
            ("monitor_paused", t.monitor_paused),
            ("monitor_resumed", t.monitor_resumed),
            ("install_title", t.install_title),
            ("installed", t.installed),
            ("uninstalled", t.uninstalled),
            ("dry_run_suffix", t.dry_run_suffix),
            ("install_command", t.install_command),
            ("unknown_source", t.unknown_source),
            ("http_needs_port", t.http_needs_port),
            ("approve_needs_token", t.approve_needs_token),
            ("approve_needs_switch", t.approve_needs_switch),
            ("http_no_replay", t.http_no_replay),
            ("tool_v_exec", t.tool_v_exec),
            ("tool_v_edit", t.tool_v_edit),
            ("tool_v_read", t.tool_v_read),
            ("tool_v_search", t.tool_v_search),
            ("tool_v_net", t.tool_v_net),
            ("tool_doing", t.tool_doing),
            ("custom_command_only", t.custom_command_only),
            ("diagnose_no_custom", t.diagnose_no_custom),
            ("install_config", t.install_config),
            ("install_backup", t.install_backup),
            ("install_added", t.install_added),
            ("install_updated", t.install_updated),
            ("install_skipped", t.install_skipped),
            ("install_removed_handlers", t.install_removed_handlers),
            ("install_no_change", t.install_no_change),
            ("dry_run_footer", t.dry_run_footer),
            ("install_restart", t.install_restart),
            ("path_warning_1", t.path_warning_1),
            ("path_warning_2", t.path_warning_2),
            ("path_warning_3", t.path_warning_3),
            ("uninstall_nothing", t.uninstall_nothing),
            ("add_agent_done", t.add_agent_done),
            ("add_agent_added", t.add_agent_added),
            ("add_agent_unchanged", t.add_agent_unchanged),
            ("add_agent_replaced", t.add_agent_replaced),
            ("add_agent_hint", t.add_agent_hint),
            ("add_agent_needs", t.add_agent_needs),
            ("run_needs_command", t.run_needs_command),
            ("run_report_failed", t.run_report_failed),
            ("run_spawn_failed", t.run_spawn_failed),
            ("run_wait_failed", t.run_wait_failed),
            ("run_wait_thread_died", t.run_wait_thread_died),
            ("home_dir_missing", t.home_dir_missing),
            ("discover_root", t.discover_root),
            ("discover_builtin_title", t.discover_builtin_title),
            ("discover_builtin_full", t.discover_builtin_full),
            ("discover_builtin_marker_only", t.discover_builtin_marker_only),
            ("discover_builtin_command_only", t.discover_builtin_command_only),
            ("discover_builtin_none", t.discover_builtin_none),
            ("discover_candidate_title", t.discover_candidate_title),
            ("discover_candidate_confidence", t.discover_candidate_confidence),
            ("discover_candidate_command", t.discover_candidate_command),
            ("discover_empty", t.discover_empty),
            ("discover_hint", t.discover_hint),
            ("read_stdin_failed", t.read_stdin_failed),
            ("stdin_not_json", t.stdin_not_json),
            ("hook_failed", t.hook_failed),
            ("hook_spooled", t.hook_spooled),
            ("hook_spooled_evicted", t.hook_spooled_evicted),
            ("ask_allow", t.ask_allow),
            ("ask_denied_fallback", t.ask_denied_fallback),
            ("ask_needs_detail", t.ask_needs_detail),
            ("ask_bad_format", t.ask_bad_format),
            ("ask_bad_danger", t.ask_bad_danger),
            ("ask_not_permission", t.ask_not_permission),
            ("ask_no_answer", t.ask_no_answer),
            ("approve_install_title", t.approve_install_title),
            ("approve_install_hint", t.approve_install_hint),
            ("chat_needs_room", t.chat_needs_room),
            ("chat_needs_sub", t.chat_needs_sub),
            ("chat_needs_author", t.chat_needs_author),
            ("bad_number", t.bad_number),
            ("chat_retry_after", t.chat_retry_after),
            ("seconds", t.seconds),
            ("chat_bad_format", t.chat_bad_format),
            ("chat_send_bad_format", t.chat_send_bad_format),
            ("chat_needs_text", t.chat_needs_text),
            ("chat_sent", t.chat_sent),
            ("chat_empty", t.chat_empty),
            ("chat_line", t.chat_line),
            ("chat_wait_timeout", t.chat_wait_timeout),
            ("chat_no_server", t.chat_no_server),
            ("chat_unreachable", t.chat_unreachable),
            ("chat_prompt_head", t.chat_prompt_head),
            ("chat_prompt_roster", t.chat_prompt_roster),
            ("chat_prompt_log", t.chat_prompt_log),
            ("chat_prompt_rules", t.chat_prompt_rules),
            ("chat_prompt_reply", t.chat_prompt_reply),
            ("chat_prompt_after", t.chat_prompt_after),
            ("chat_take_head", t.chat_take_head),
            ("chat_take_reply", t.chat_take_reply),
            ("chat_take_finish", t.chat_take_finish),
            ("chat_take_nudge", t.chat_take_nudge),
            ("help", t.help),
            ("help_chat", t.help_chat),
            ("help_ask", t.help_ask),
            ("help_run", t.help_run),
            ("help_install", t.help_install),
            ("help_hook", t.help_hook),
            ("help_query", t.help_query),
            ("help_add_agent", t.help_add_agent),
            ("help_discover", t.help_discover),
            ("help_footer", t.help_footer),
        ]
    }

    fn is_cjk(c: char) -> bool {
        matches!(c as u32, 0x3000..=0x303f | 0x4e00..=0x9fff | 0xff00..=0xffef)
    }
}
