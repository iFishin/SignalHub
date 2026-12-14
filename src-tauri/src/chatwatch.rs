//! 聊天室的「取件」：游标、@ 识别、闸门、回注编码。
//!
//! 为什么单独一层：这三件事**和是哪家智能体无关**，只有最外面那一步（把一段文本
//! 编成对方认的 stdout）分方言。不分开的话就会变成「Claude Code 一套游标、Codex
//! 又一套」，而两套游标漂移的表现是「同一个 agent 在不同工具里重复收到同一条
//! 消息」—— 这种错没人会注意到，直到它把额度烧完。
//!
//! **只有 CLI 编它**（`#[path]` 挂进 `bin/signalhub.rs`），和 `chat.rs` 同一个理由：
//! app 侧用不到，挂进 `lib.rs` 只换来一片 dead_code，而 CI 是 `-D warnings`。
//!
//! 五条决定，每条都能对着一次事故：
//!
//! 1. **游标按（房间，名字）存，不按会话。** 名字是「谁」，会话是「哪一次跑」。
//!    按会话存的话，同一个 agent 开第二个窗口就会把第一个窗口读过的话再读一遍，
//!    于是它可能把同一件事做两次。
//! 2. **游标管的是「不再提醒」，不是「读过了」。** 历史永远能 `chat read` 回来，
//!    所以游标可以放心往前推；反过来，游标不推就会每轮重复提醒，那才是真的坏。
//! 3. **第一次没有游标时只看最近 [`BOOTSTRAP_WINDOW`] 条。** 一上来把 300 条历史
//!    全塞进上下文，下一次压缩就会挤掉一半，钱也白花了。
//! 4. **不是所有新话都值得打断。** 只有 @我 才值得拦；「房间里有三条新话」在收工
//!    那一刻再跑一整轮，成本是一个完整的回合，收益是三条与它无关的消息。
//! 5. **`stop_hook_active` 为真就一律放行。** 那个字段的意思是「它已经因为钩子
//!    续跑过一次了」，再拦就是死循环的入口。平台另有连续 8 次的硬上限，但我们
//!    自己这一道要站在前面 —— 那个上限烧的是钱（见 `docs/chat.md` §10）。

use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::chat::ChatMessage;
use crate::cli_text::{fill, CliText};

/// 游标文件名。落 `config::data_dir()` 下，和 `spool.jsonl` 同一个目录。
pub const CURSOR_FILE: &str = "chat-cursors.json";

/// 第一次取件时往回看多少条。
///
/// 20 是「一屏够看完、又不会把房间塞满」的位置：注入块里一条发言截到 240 字符，
/// 20 条大约 5k 字符，还留得下系统提示和工具定义。
pub const BOOTSTRAP_WINDOW: u64 = 20;

/// 一次最多递几条。多出来的留到下一次 —— 游标停在最后一条递出去的上面，
/// 所以不会有「说了没人看」的洞。
pub const TAKE_MAX: usize = 5;

/// 同一个会话里连续拦几次收工就不再拦。
///
/// 3 而不是 8：平台那 8 次是「防止无限空转」的兜底，不是给我们的额度。真需要
/// 长回合的场景不是「有人找我」这种事件能撑起来的，那属于编排器。
pub const MAX_BLOCKS: u32 = 3;

/// 三个值得看一眼的时刻。
///
/// **不是三个钩子**：各家叫法不同（`Stop` / `stop` / `AfterAgent`），这里收成一个
/// 概念，映射在 [`moment_of`]。加一家只需要在那边补三行。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Moment {
    /// 一轮说完、要收工。
    Finish,
    /// 用户刚提交了一句话（还没开始规划）。
    Prompt,
    /// 一个工具刚跑完。
    Tool,
}

/// 回注通道的方言。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Channel {
    /// 没有核实的通道：什么都不打，调用方记一行日志。
    None,
    /// Claude Code 那一套（`decision: block` + `reason`／`additionalContext`）。
    Claude,
    /// Gemini CLI：收工那一刻用 `decision: "deny"`，不是 `block`。
    Gemini,
}

/// 闸门的结论。
#[derive(Debug, Clone, PartialEq)]
pub enum Verdict {
    /// 什么也不做。
    Nothing,
    /// 有新话，但没点名：只提一句「有几条新的，要看就跑这条」。
    Nudge { count: usize, after: u64 },
    /// 有人在 @我：把内容直接递进去。
    Deliver { messages: Vec<ChatMessage> },
}

/// 闸门的输入。攒成一个结构而不是六个参数 —— 调用处那样读不出哪个 `true` 是哪个。
pub struct Ask<'a> {
    pub moment: Moment,
    /// 这次从哪个 seq 之后取的（已经算过首次回落）。
    pub after: u64,
    /// 这个会话已经拦过几次收工。
    pub blocks: u32,
    /// 钩子 stdin 里的 `stop_hook_active`。
    pub stop_hook_active: bool,
    /// 我在这个房间里叫什么。
    pub me: &'a str,
}

/// 这一页新话里，该不该吭声、吭什么。
///
/// 纯函数：不读盘、不看时间、不认智能体。所有「要不要打扰它」的判断都在这里，
/// 于是可以拿一条条用例钉死 —— 这种判断错了不会报错，只会让智能体开始胡乱干活。
pub fn decide(ask: &Ask, messages: &[ChatMessage]) -> Verdict {
    // 已经因钩子续跑过一次：再拦就是死循环。这条必须在最前面。
    if ask.stop_hook_active {
        return Verdict::Nothing;
    }

    // 自己说的话不算给自己：否则它 @ 自己一次就永远停不下来。
    let fresh: Vec<&ChatMessage> = messages
        .iter()
        .filter(|m| m.author != ask.me)
        .collect();
    if fresh.is_empty() {
        return Verdict::Nothing;
    }

    let addressed: Vec<ChatMessage> = fresh
        .iter()
        .filter(|m| mentions(&m.text, ask.me))
        .map(|m| (*m).clone())
        .collect();

    if !addressed.is_empty() {
        if ask.moment == Moment::Finish && ask.blocks >= MAX_BLOCKS {
            // 拦到顶了：放它收工。剩下的话留在游标后面，下一轮还会递 ——
            // 这里刻意**不推游标**，推了就等于把它没看见的话吃掉。
            return Verdict::Nothing;
        }
        // 取最早的几条，保持说话的先后顺序。取最新的会把中间那段跳过去，
        // 而跳过去的那段正是「为什么」。
        let take: Vec<ChatMessage> = addressed.into_iter().take(TAKE_MAX).collect();
        return Verdict::Deliver { messages: take };
    }

    match ask.moment {
        // 收工那一刻只认 @：为了几条与它无关的话再跑一整轮，不值一个回合。
        Moment::Finish => Verdict::Nothing,
        _ => Verdict::Nudge {
            count: fresh.len(),
            after: ask.after,
        },
    }
}

/// 这段文字有没有 @ 我。
///
/// 规则只有两条，但两条都不能省：
///
/// - **`@` 前面不能是名字字符**：不然 `a@claude`（邮箱、URL 的 userinfo）会被当成
///   点名。中文紧贴着 `@claude` 要算命中，所以判据用「ASCII 字母数字/连字符/
///   下划线」而不是「字母」。
/// - **名字右边不能还是名字字符**：`@claude-code` 对 `me = "claude"` 不算命中。
///   前缀命中是这里最容易犯的错，而它的表现是「它以为在叫自己，其实不是」。
///
/// 全角 `＠` 当半角处理：中文输入法下那是默认的那个键，漏了它等于漏掉一半点名。
/// 大小写不敏感：这里判的是「该不该提醒它」，不是权限，宁可多提醒一次。
pub fn mentions(text: &str, me: &str) -> bool {
    let me = me.trim();
    if me.is_empty() {
        return false;
    }
    let flat: String = text
        .chars()
        .map(|c| if c == '＠' { '@' } else { c })
        .collect();
    let needle = me.as_bytes();

    for (at, _) in flat.match_indices('@') {
        if let Some(prev) = flat[..at].chars().next_back()
            && is_name_char(prev)
        {
            continue;
        }
        let rest = &flat[at + 1..];
        // 按字节切名字：me 一定短于剩余部分才可能是命中，而 `get` 会在切在
        // 半个中文字上时返回 None —— 那说明形状不对，直接跳过。
        let Some(candidate) = rest.get(..needle.len()) else {
            continue;
        };
        if !candidate.eq_ignore_ascii_case(me) {
            continue;
        }
        match rest[needle.len()..].chars().next() {
            Some(next) if is_name_char(next) => continue,
            _ => return true,
        }
    }
    false
}

/// 名字里允许出现的字符。**改动这里等于改 @ 的语义**，两处判据（左边界、右边界）
/// 共用它，就是为了不再出现「左边拦住、右边没拦」那种半截规则。
fn is_name_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '-' || c == '_'
}

/// 游标与「这个会话拦过几次」的落盘形状。
///
/// 两样放一个文件，因为它们的生命周期是同一个：都是「取件这件事的本地状态」。
/// 分成两个文件只会多一个可能写坏的地方。
#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
pub struct Cursors {
    /// 房间 → 名字 → 最后一条读过的 seq。
    #[serde(default)]
    rooms: BTreeMap<String, BTreeMap<String, u64>>,
    /// 会话 id → 已拦次数。**换一轮人类输入就清掉**（见 `bin` 里的 `Prompt` 分支）。
    #[serde(default)]
    blocks: BTreeMap<String, u32>,
}

impl Cursors {
    /// 读过的最后一条。`None` = 这个房间还没取过件。
    pub fn after(&self, room: &str, agent: &str) -> Option<u64> {
        self.rooms.get(room).and_then(|slot| slot.get(agent)).copied()
    }

    /// 往前推游标。
    ///
    /// **只往后挪。** 两个钩子同时跑、或者重放一条旧事件时，后来的 `seq` 可能比
    /// 盘上还小；允许倒退就等于把已经递过的话再递一遍。
    pub fn advance(&mut self, room: &str, agent: &str, seq: u64) {
        let slot = self.rooms.entry(room.to_string()).or_default();
        let current = slot.get(agent).copied().unwrap_or(0);
        if seq > current {
            slot.insert(agent.to_string(), seq);
        }
    }

    /// 这个会话已经拦过几次收工。
    pub fn blocks(&self, session: &str) -> u32 {
        self.blocks.get(session).copied().unwrap_or(0)
    }

    /// 记一次拦截，返回累计次数。
    pub fn bump_blocks(&mut self, session: &str) -> u32 {
        let slot = self.blocks.entry(session.to_string()).or_insert(0);
        *slot = slot.saturating_add(1);
        *slot
    }

    /// 新一轮人类输入：把额度还回去。
    ///
    /// 这是「用户说了一句话」这个语义，而不是「过了多少秒」—— 时间判据会让一个
    /// 挂了十分钟的会话莫名其妙又能被拦，而用户那句「停」才刚刚说完。
    pub fn clear_blocks(&mut self, session: &str) {
        self.blocks.remove(session);
    }
}

/// 读游标。**坏文件当空**：游标丢了最多让它多重收一次提醒，为这个让整条钩子
/// 失败是本末倒置（钩子失败会让智能体看到一条它无法处理的错误）。
pub fn load(path: &Path) -> Cursors {
    fs::read_to_string(path)
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default()
}

/// 写游标：临时文件 + rename，权限 0600。
///
/// 原子写不是洁癖：钩子是**并发**的（同一个 agent 开两个窗口就是两个进程），
/// 直接截断重写的话，另一个进程可能正好读到半个文件 —— 而 `load` 会把半个文件
/// 当空的，于是所有游标一起丢。
pub fn save(path: &Path, cursors: &Cursors) -> io::Result<()> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    let text = serde_json::to_string(cursors)
        .map_err(|err| io::Error::other(format!("游标序列化失败：{err}")))?;
    let tmp = path.with_extension("json.tmp");
    fs::write(&tmp, text)?;
    set_private(&tmp)?;
    fs::rename(&tmp, path)
}

#[cfg(unix)]
fn set_private(path: &Path) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(path, fs::Permissions::from_mode(0o600))
}

#[cfg(not(unix))]
fn set_private(_path: &Path) -> io::Result<()> {
    Ok(())
}

/// 事件名 + 方言 → 时刻。认不出来就是 `None`（绝大多数事件都不该取件）。
///
/// `Stop` 那一条对 Codex 同样是「要收工了」：它的文档写明 `decision: block` 在 Stop
/// 上的意思是「先别停」，`reason` 会变成下一轮的提示词，和 Claude Code 一字不差。
pub fn moment_of(cli_name: &str, event: &str) -> Option<Moment> {
    match (cli_name, event) {
        ("claude-code" | "csc" | "workbuddy" | "codex" | "goose", "Stop") => Some(Moment::Finish),
        ("claude-code" | "csc" | "workbuddy" | "codex" | "goose", "UserPromptSubmit") => {
            Some(Moment::Prompt)
        }
        ("claude-code" | "csc" | "workbuddy" | "codex" | "goose", "PostToolUse") => {
            Some(Moment::Tool)
        }
        // Cursor 的事件名是 camelCase，和别家都不通用。
        ("cursor", "stop") => Some(Moment::Finish),
        ("cursor", "beforeSubmitPrompt") => Some(Moment::Prompt),
        ("cursor", "postToolUse") => Some(Moment::Tool),
        // Gemini：「代理结束」叫 AfterAgent，「用户提交」叫 BeforeAgent。
        ("gemini", "AfterAgent") => Some(Moment::Finish),
        ("gemini", "BeforeAgent") => Some(Moment::Prompt),
        ("gemini", "AfterTool") => Some(Moment::Tool),
        _ => None,
    }
}

/// 方言 → 回注通道。
///
/// **只写核实过的。** 猜一个形状的代价不是「不生效」，而是对方的钩子解析失败后
/// 报一条用户看得见、却毫无线索的错误。所以 cursor / goose / 插件式那三家与
/// dsh 桥接一律 `None`，由调用方在 `hooks.log` 里留一行 —— 「接不上」要能被看见，
/// 假装接上了不能。
pub fn channel_of(cli_name: &str) -> Channel {
    match cli_name {
        // Claude Code、它的分支 CSC、和官方声明「hooks 与 Claude Code 逐条同构」的
        // WorkBuddy：事件名、stdin 字段、stdout 输出三样都一致。
        "claude-code" | "csc" | "workbuddy" => Channel::Claude,
        // Codex：Stop 的 `decision: block` + `reason`、UserPromptSubmit 的
        // `hookSpecificOutput.additionalContext`，与 Claude Code 同名同义。
        "codex" => Channel::Claude,
        "gemini" => Channel::Gemini,
        _ => Channel::None,
    }
}

/// 把一段话编成对方认的 stdout。`None` = 这家没有核实的通道。
///
/// 两个方言各有一条容易写错的地方：
///
/// - **Gemini 收工那一刻是 `deny` 不是 `block`**。它的文档把 `block` 写成 `deny`
///   的别名，但 `AfterAgent` 那一栏只提 `deny`；而 `deny` 的语义正好是我们要的
///   「这次回答不算数，`reason` 当作新一轮的提示词」。
/// - **`hookEventName` 必须和真实事件名一致**。写错不会被拒绝，只会被静默忽略 ——
///   那是最难查的一种「没生效」。
pub fn encode(channel: Channel, moment: Moment, text: &str) -> Option<String> {
    let json = match (channel, moment) {
        (Channel::None, _) => return None,
        (Channel::Claude, Moment::Finish) => {
            format!(
                r#"{{"decision":"block","reason":{}}}"#,
                json_string(text)
            )
        }
        (Channel::Claude, Moment::Prompt) => format!(
            r#"{{"hookSpecificOutput":{{"hookEventName":"UserPromptSubmit","additionalContext":{}}}}}"#,
            json_string(text)
        ),
        (Channel::Claude, Moment::Tool) => format!(
            r#"{{"hookSpecificOutput":{{"hookEventName":"PostToolUse","additionalContext":{}}}}}"#,
            json_string(text)
        ),
        (Channel::Gemini, Moment::Finish) => {
            format!(r#"{{"decision":"deny","reason":{}}}"#, json_string(text))
        }
        (Channel::Gemini, Moment::Prompt) => format!(
            r#"{{"hookSpecificOutput":{{"hookEventName":"BeforeAgent","additionalContext":{}}}}}"#,
            json_string(text)
        ),
        (Channel::Gemini, Moment::Tool) => format!(
            r#"{{"hookSpecificOutput":{{"hookEventName":"AfterTool","additionalContext":{}}}}}"#,
            json_string(text)
        ),
    };
    Some(json)
}

/// JSON 字符串转义。
///
/// 手写而不用 `serde_json` 拼整个对象：外面那层结构必须**逐字节**是对方要的形状
/// （多一个字段、少一个逗号都会让它整条丢掉），而里面这一段是任意用户文本，随时
/// 可能带引号、换行、控制字符。两边分开写，比让序列化器决定键的顺序更稳。
fn json_string(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// 递给智能体的那一段。
///
/// 三块缺一不可：**为什么来打扰你**（有 N 条 @你 的话）、**内容**、**怎么办**
/// （要回话的那条命令）。只给内容的话它会当作系统噪声看一眼就过去；只给命令的话
/// 它不知道现在为什么要跑。
pub fn take_text(t: &CliText, room: &str, me: &str, messages: &[ChatMessage]) -> String {
    let mut out = String::new();
    out.push_str(&fill(
        t.chat_take_head,
        &[room, &messages.len().to_string(), me],
    ));
    out.push('\n');
    for message in messages {
        out.push_str(&fill(
            t.chat_line,
            &[&message.seq.to_string(), &message.author, &message.one_line(240)],
        ));
        out.push('\n');
    }
    out.push_str(&fill(t.chat_take_reply, &[room, me]));
    out.push('\n');
    out.push_str(t.chat_take_finish);
    out.push('\n');
    out
}

/// 提一句就走的那一段。
///
/// **不给内容，只给游标。** 与它无关的话写进上下文是纯噪声，但「有新的」这件事
/// 得让它知道，否则房间就成了一口只进不出的井。
pub fn nudge_text(t: &CliText, room: &str, count: usize, after: u64) -> String {
    // 房间名在模板里出现两次（「在哪个房间」和「去读哪个房间」）：`fill` 是按
    // 顺序替换的，所以这里也要给两次。少给一次会在 debug 构建里直接 panic
    // （`fill` 的 `debug_assert` 就是为这个存在的）。
    let mut out = fill(
        t.chat_take_nudge,
        &[room, &count.to_string(), room, &after.to_string()],
    );
    out.push('\n');
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cli_text;

    fn message(seq: u64, author: &str, text: &str) -> ChatMessage {
        ChatMessage {
            seq,
            author: author.to_string(),
            text: text.to_string(),
            at_ms: 0,
        }
    }

    fn ask(moment: Moment) -> Ask<'static> {
        Ask {
            moment,
            after: 10,
            blocks: 0,
            stop_hook_active: false,
            me: "claude",
        }
    }

    // ---- @ 识别 ----------------------------------------------------------

    #[test]
    fn mention_needs_clean_boundaries_on_both_sides() {
        // 命中
        assert!(mentions("@claude 补测试", "claude"));
        assert!(mentions("接口改完了，@claude", "claude"));
        assert!(mentions("（@claude）看这里", "claude"));
        assert!(mentions("@claude，你接", "claude"));
        assert!(mentions("@claude: 第一行\n第二行", "claude"));
        // 左边是邮箱：`a@claude` 不是点名
        assert!(!mentions("a@claude", "claude"));
        assert!(!mentions("user@claude.example.com", "claude"));
        // 右边还是名字字符：前缀命中不算
        assert!(!mentions("@claude-code 补测试", "claude"));
        assert!(!mentions("@claudex 补测试", "claude"));
        // 名字里带连字符时要能整个吃下
        assert!(mentions("@claude-code 补测试", "claude-code"));
        assert!(!mentions("@claude 补测试", "claude-code"));
    }

    #[test]
    fn mention_accepts_the_fullwidth_at_sign() {
        // 中文输入法下 `＠` 是默认那个键。漏了它等于漏掉一半点名。
        assert!(mentions("＠claude 看一下", "claude"));
    }

    #[test]
    fn mention_ignores_case_and_empty_names() {
        assert!(mentions("@Claude 在吗", "claude"));
        assert!(mentions("@CLAUDE 在吗", "CLAUDE"));
        assert!(!mentions("@claude 在吗", ""));
        assert!(!mentions("@claude 在吗", "   "));
        // 名字比正文长：不能因为切片越界就放行
        assert!(!mentions("@a", "a-very-long-name"));
    }

    // ---- 游标 ------------------------------------------------------------

    #[test]
    fn cursor_only_moves_forward() {
        let mut cursors = Cursors::default();
        assert_eq!(cursors.after("dev", "claude"), None);
        cursors.advance("dev", "claude", 12);
        cursors.advance("dev", "claude", 9);
        assert_eq!(cursors.after("dev", "claude"), Some(12), "倒退会让同一条话被递两遍");
        // 房间之间、名字之间互不影响
        assert_eq!(cursors.after("dev", "codex"), None);
        assert_eq!(cursors.after("other", "claude"), None);
    }

    #[test]
    fn block_budget_resets_with_a_new_human_turn() {
        let mut cursors = Cursors::default();
        assert_eq!(cursors.blocks("s1"), 0);
        assert_eq!(cursors.bump_blocks("s1"), 1);
        assert_eq!(cursors.bump_blocks("s1"), 2);
        // 别的会话走自己的额度
        assert_eq!(cursors.blocks("s2"), 0);
        cursors.clear_blocks("s1");
        assert_eq!(cursors.blocks("s1"), 0);
    }

    #[test]
    fn cursors_survive_a_round_trip_and_a_corrupt_file() {
        let base = std::env::temp_dir().join(format!("sh-chatwatch-{}", std::process::id()));
        let path = base.join(CURSOR_FILE);
        let _ = fs::remove_dir_all(&base);

        let mut cursors = Cursors::default();
        cursors.advance("dev", "claude", 42);
        cursors.bump_blocks("s1");
        save(&path, &cursors).expect("首次写要自己建目录");
        assert_eq!(load(&path), cursors);

        // 写坏：当空的，不 panic、不报错 —— 钩子这条路不能因为游标而失败
        fs::write(&path, "{ 半个").unwrap();
        assert_eq!(load(&path), Cursors::default());
        // 不存在也一样
        assert_eq!(load(&base.join("nope.json")), Cursors::default());

        let _ = fs::remove_dir_all(&base);
    }

    // ---- 闸门 ------------------------------------------------------------

    #[test]
    fn stop_hook_active_always_gives_way() {
        let page = vec![message(11, "codex", "@claude 帮我看下")];
        let mut params = ask(Moment::Finish);
        params.stop_hook_active = true;
        assert_eq!(decide(&params, &page), Verdict::Nothing);
    }

    #[test]
    fn finishing_is_not_worth_a_whole_turn_for_other_peoples_chatter() {
        let page = vec![message(11, "codex", "我把日志清了"), message(12, "gemini", "收到")];
        assert_eq!(decide(&ask(Moment::Finish), &page), Verdict::Nothing);
    }

    #[test]
    fn a_prompt_gets_a_one_line_nudge_instead_of_a_turn() {
        let page = vec![message(11, "codex", "日志清了")];
        match decide(&ask(Moment::Prompt), &page) {
            Verdict::Nudge { count, after } => {
                assert_eq!(count, 1);
                assert_eq!(after, 10, "要能给出「从哪开始看」");
            }
            other => panic!("应该只是提一句：{other:?}"),
        }
    }

    #[test]
    fn being_addressed_delivers_the_content() {
        let page = vec![message(11, "codex", "@claude 补一下测试")];
        match decide(&ask(Moment::Finish), &page) {
            Verdict::Deliver { messages } => {
                assert_eq!(messages.len(), 1);
                assert_eq!(messages[0].seq, 11);
            }
            other => panic!("点名了就该递内容：{other:?}"),
        }
    }

    #[test]
    fn own_messages_are_never_addressed_to_me() {
        // 自己 @ 自己：不拦。否则它说完一句就永远收不了工。
        let page = vec![message(11, "claude", "@claude 记住这件事")];
        assert_eq!(decide(&ask(Moment::Finish), &page), Verdict::Nothing);
    }

    #[test]
    fn the_block_budget_eventually_lets_it_finish() {
        let page = vec![message(11, "codex", "@claude 在吗")];
        let mut params = ask(Moment::Finish);
        params.blocks = MAX_BLOCKS;
        assert_eq!(decide(&params, &page), Verdict::Nothing);

        params.blocks = MAX_BLOCKS - 1;
        assert!(matches!(decide(&params, &page), Verdict::Deliver { .. }));
    }

    #[test]
    fn delivery_is_capped_and_leaves_the_rest_behind_the_cursor() {
        let page: Vec<ChatMessage> = (1..=9)
            .map(|seq| message(seq, "codex", "@claude 第几条"))
            .collect();
        match decide(&ask(Moment::Tool), &page) {
            Verdict::Deliver { messages } => {
                assert_eq!(messages.len(), TAKE_MAX);
                // 取最早的几条：跳过去的中间那段正是「为什么」
                assert_eq!(messages.first().unwrap().seq, 1);
                assert_eq!(messages.last().unwrap().seq, TAKE_MAX as u64);
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn an_empty_page_says_nothing_at_all() {
        assert_eq!(decide(&ask(Moment::Prompt), &[]), Verdict::Nothing);
    }

    // ---- 编码 ------------------------------------------------------------

    #[test]
    fn each_dialect_gets_the_shape_its_harness_reads() {
        let claude_stop = encode(Channel::Claude, Moment::Finish, "去房间").unwrap();
        assert!(claude_stop.contains(r#""decision":"block""#), "{claude_stop}");
        assert!(claude_stop.contains(r#""reason":"去房间""#), "{claude_stop}");

        // Gemini 收工那一刻是 deny：block 只是它文档里的别名，AfterAgent 那栏只提 deny
        let gemini_stop = encode(Channel::Gemini, Moment::Finish, "去房间").unwrap();
        assert!(gemini_stop.contains(r#""decision":"deny""#), "{gemini_stop}");
        assert!(!gemini_stop.contains("block"), "{gemini_stop}");

        // 注入上下文的两处，hookEventName 必须与真实事件名一字不差
        let claude_prompt = encode(Channel::Claude, Moment::Prompt, "x").unwrap();
        assert!(
            claude_prompt.contains(r#""hookEventName":"UserPromptSubmit""#),
            "{claude_prompt}"
        );
        let gemini_prompt = encode(Channel::Gemini, Moment::Prompt, "x").unwrap();
        assert!(
            gemini_prompt.contains(r#""hookEventName":"BeforeAgent""#),
            "{gemini_prompt}"
        );
        let gemini_tool = encode(Channel::Gemini, Moment::Tool, "x").unwrap();
        assert!(
            gemini_tool.contains(r#""hookEventName":"AfterTool""#),
            "{gemini_tool}"
        );
        let claude_tool = encode(Channel::Claude, Moment::Tool, "x").unwrap();
        assert!(
            claude_tool.contains(r#""hookEventName":"PostToolUse""#),
            "{claude_tool}"
        );
    }

    #[test]
    fn text_inside_the_json_is_escaped_not_interpolated() {
        let json =
            encode(Channel::Claude, Moment::Finish, "他说\"别动\"\n然后\\走了").unwrap();
        // 必须仍是合法 JSON：换行和引号都被转义，没有被拼进结构里
        let parsed: serde_json::Value = serde_json::from_str(&json).expect("必须是合法 JSON");
        assert_eq!(
            parsed["reason"].as_str().unwrap(),
            "他说\"别动\"\n然后\\走了"
        );
    }

    #[test]
    fn dialects_without_a_verified_channel_emit_nothing() {
        assert_eq!(channel_of("cursor"), Channel::None);
        assert_eq!(channel_of("goose"), Channel::None);
        assert_eq!(channel_of("opencode"), Channel::None);
        assert_eq!(channel_of("deepseek-harness"), Channel::None);
        assert_eq!(
            encode(Channel::None, Moment::Finish, "x"),
            None,
            "没核实的通道宁可什么都不打，也不能猜一个形状"
        );
        assert_eq!(channel_of("claude-code"), Channel::Claude);
        assert_eq!(channel_of("codex"), Channel::Claude);
        assert_eq!(channel_of("gemini"), Channel::Gemini);
    }

    #[test]
    fn every_family_with_a_channel_has_all_three_moments() {
        // 加了新家却忘了补某一格，表现是「收工能收到、中途收不到」那种半残，
        // 而它不会报错。这条用例就是替那张表守门。
        for (name, finish, prompt, tool) in [
            ("claude-code", "Stop", "UserPromptSubmit", "PostToolUse"),
            ("csc", "Stop", "UserPromptSubmit", "PostToolUse"),
            ("workbuddy", "Stop", "UserPromptSubmit", "PostToolUse"),
            ("codex", "Stop", "UserPromptSubmit", "PostToolUse"),
            ("gemini", "AfterAgent", "BeforeAgent", "AfterTool"),
        ] {
            assert_ne!(channel_of(name), Channel::None, "{name} 应该有条通道");
            assert_eq!(moment_of(name, finish), Some(Moment::Finish), "{name}/{finish}");
            assert_eq!(moment_of(name, prompt), Some(Moment::Prompt), "{name}/{prompt}");
            assert_eq!(moment_of(name, tool), Some(Moment::Tool), "{name}/{tool}");
        }
        // 其余事件一律不取件：一次多余的本机 HTTP 也是白花
        assert_eq!(moment_of("claude-code", "PreToolUse"), None);
        assert_eq!(moment_of("claude-code", "Notification"), None);
    }

    // ---- 文本 ------------------------------------------------------------

    #[test]
    fn the_delivered_block_says_why_and_how_to_answer() {
        let page = vec![message(11, "codex", "@claude 接口改完了，测试没跑")];
        let text = take_text(&cli_text::ZH, "dev", "claude", &page);
        assert!(text.contains("dev"), "{text}");
        assert!(text.contains("@claude") || text.contains("claude"), "{text}");
        assert!(text.contains("#11 codex:"), "要带内容和作者：{text}");
        // 要回话的那条命令必须能直接跑
        assert!(
            text.contains("signalhub chat send --room dev --as claude"),
            "{text}"
        );
    }

    #[test]
    fn the_nudge_carries_a_runnable_read_command() {
        let text = nudge_text(&cli_text::ZH, "dev", 3, 11);
        assert!(text.contains("3"), "{text}");
        assert!(text.contains("signalhub chat read --room dev --after 11"), "{text}");
    }

    /// 英文配置下这两段会直接进模型上下文，夹中文比界面上多一句严重得多。
    ///
    /// 正文用 ASCII：这条用例查的是**我们的模板**有没有漏译，不是房间里别人
    /// 说了什么 —— 混进一句中文正文会让它永远红。
    #[test]
    fn the_english_blocks_have_no_chinese() {
        let page = vec![message(11, "codex", "@claude run the tests")];
        for text in [
            take_text(&cli_text::EN, "dev", "claude", &page),
            nudge_text(&cli_text::EN, "dev", 2, 11),
        ] {
            assert!(
                !text
                    .chars()
                    .any(|c| matches!(c as u32, 0x3000..=0x303f | 0x4e00..=0x9fff)),
                "{text}"
            );
        }
    }
}
