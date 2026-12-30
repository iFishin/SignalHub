//! 聊天室：服务端回来的形状、三种渲染、给智能体看的注入块。
//!
//! 这一层**只做文本**，不碰网络也不读配置 —— 端点解析在 `bin/signalhub.rs`。
//! 今天只有 CLI 包含它；M2 的界面要显示同一条线程时，把这一层搬进 `lib.rs`
//! 共用，而不是在界面上另写一遍格式化。
//! 拆出来是因为 `--format prompt` 是这次唯一容易被悄悄改坏的东西：它要同时
//! 满足「人看得懂」「模型照着做」和「不变长」三个要求，而它错了不会报错，
//! 只会让智能体开始胡说或者一声不吭。所以它是纯函数，有单测钉着。
//!
//! 三个渲染各自服务一类读者：
//!
//! - `text`：人。一行一条，带 seq 和作者 —— seq 就是下次的 `--after`。
//! - `json`：脚本。原样转发服务端的形状，不加工。
//! - `prompt`：智能体。开头交代身份与房间，中间是最近几条，结尾给出**可以直接
//!   复制的那条命令**。少一样它就不会照做：不给命令它会把话打在自己终端里，
//!   不给规矩它会开始互相客套。

use serde::{Deserialize, Serialize};

use crate::cli_text::{fill, CliText};
use crate::mention::canonical_author;

/// 服务端一条发言的客户端形状。字段名与服务端 `RoomMessage` 一致，多余字段忽略。
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
pub struct ChatMessage {
    pub seq: u64,
    pub author: String,
    pub text: String,
    #[serde(default)]
    pub at_ms: u64,
}

/// 一页发言。`next_after` 是这一页最后一条的 seq（服务端算好的游标）。
#[derive(Debug, Clone, Deserialize)]
pub struct RoomPage {
    #[serde(default)]
    pub messages: Vec<ChatMessage>,
    #[serde(default)]
    pub next_after: u64,
}

/// `GET /v1/chat/rooms` 的一间房。客户端只用两样：房间名和发言人 ——
/// 服务端还会给条数与最近时间，M2 的列表要用，这里**不解析**它（解析了就要
/// 在三个渲染里维护一个没人读的字段）。
#[derive(Debug, Clone, Deserialize)]
pub struct RoomEntry {
    pub room: String,
    #[serde(default)]
    pub authors: Vec<String>,
}

/// 房间列表的响应外壳。
#[derive(Debug, Clone, Deserialize)]
pub struct Rooms {
    #[serde(default)]
    pub rooms: Vec<RoomEntry>,
}

/// 服务器地址归一化。
///
/// **和 `callme::endpoint` 同一套规矩**：默认补 https、去掉误粘的 `/v1/callme`
/// 尾巴。两份必须一致，否则会出现「留言通了、房间连不上」—— 它们挂在同一个
/// 服务上，同一份 `CallMeConfig`。`callme.rs` 在 app 那边，CLI 链接不到，所以
/// 这里是那份规则的副本，改一处要顺手改另一处（`docs/chat.md` 里记了这条）。
///
/// 本机服务要写全 `http://127.0.0.1:43877`：补出来的 https 对明文端口不通，
/// 这是刻意的 —— 公网服务不该因为手滑少写 scheme 就退化成明文。
pub fn endpoint(raw: &str) -> String {
    let trimmed = raw.trim().trim_end_matches('/');
    let base = trimmed
        .strip_suffix("/v1/callme")
        .unwrap_or(trimmed)
        .trim_end_matches('/');
    if base.is_empty() {
        return String::new();
    }
    if base.starts_with("http://") || base.starts_with("https://") {
        base.to_string()
    } else {
        format!("https://{base}")
    }
}

impl ChatMessage {
    /// 压平空白再截断。
    ///
    /// 两个都要：换行会把「一行一条」的记录撑成好几屏（终端里读起来像乱码），
    /// 而不截断的话一个贴了整段日志的发言会把注入块吃掉一半。按**字符**截，
    /// 按字节切中文会劈出方块。
    pub fn one_line(&self, max_chars: usize) -> String {
        let flat = self
            .text
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        if flat.chars().count() <= max_chars {
            return flat;
        }
        let mut out: String = flat.chars().take(max_chars.saturating_sub(1)).collect();
        out.push('…');
        out
    }
}

/// 人的读法：`#12 claude: 接口改完了`。
///
/// 作者的旧别名 `you` 显示成 `human` —— 句柄已经改成名词，历史记录也按新名字
/// 呈现，免得人（和模型）把 `you:` 读成「你自己」。
pub fn render_text(t: &CliText, messages: &[ChatMessage]) -> String {
    if messages.is_empty() {
        return format!("{}\n", t.chat_empty);
    }
    let mut out = String::new();
    for message in messages {
        out.push_str(&fill(
            t.chat_line,
            &[
                &message.seq.to_string(),
                canonical_author(&message.author),
                &message.one_line(400),
            ],
        ));
        out.push('\n');
    }
    out
}

/// 房里的人名册：旧别名归一成 `human` 并去重（服务端按原始作者去重，改名前后
/// 的同一个人类会在里面占两格）。
pub fn normalise_roster(authors: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::with_capacity(authors.len());
    for author in authors {
        let canonical = canonical_author(author).to_string();
        if !out.iter().any(|seen| seen == &canonical) {
            out.push(canonical);
        }
    }
    out
}

/// 智能体的读法。见模块头：少一样它就不会照做。
///
/// `roster` 为空时**不写那一行** —— 「房里的人：」后面空着比没有更让人困惑。
pub fn prompt_block(t: &CliText, room: &str, me: &str, messages: &[ChatMessage], roster: &[String]) -> String {
    let latest = messages.last().map(|m| m.seq).unwrap_or(0);
    let mut out = String::new();

    out.push_str(&fill(
        t.chat_prompt_head,
        &[room, me, &messages.len().to_string(), &latest.to_string()],
    ));
    out.push('\n');

    if !roster.is_empty() {
        out.push_str(&fill(t.chat_prompt_roster, &[&roster.join(", ")]));
        out.push('\n');
    }

    if !messages.is_empty() {
        out.push_str(t.chat_prompt_log);
        out.push('\n');
        for message in messages {
            out.push_str(&fill(
                t.chat_line,
                &[
                    &message.seq.to_string(),
                    canonical_author(&message.author),
                    &message.one_line(240),
                ],
            ));
            out.push('\n');
        }
    }

    out.push_str(t.chat_prompt_rules);
    out.push('\n');
    out.push_str(&fill(t.chat_prompt_reply, &[room, me]));
    out.push('\n');
    out.push_str(&fill(t.chat_prompt_after, &[&latest.to_string()]));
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

    fn roster(names: &[&str]) -> Vec<String> {
        names.iter().map(|n| n.to_string()).collect()
    }

    #[test]
    fn one_line_collapses_whitespace_and_truncates_by_chars() {
        let flat = message(1, "a", "第一行\n第二行\t缩进");
        assert_eq!(flat.one_line(100), "第一行 第二行 缩进");

        let long = message(1, "a", &"字".repeat(50));
        let cut = long.one_line(10);
        assert_eq!(cut.chars().count(), 10, "截断后长度要等于上限（含省略号）");
        assert!(cut.ends_with('…'));

        // 按字符截：如果按字节切，这里会劈出非法 UTF-8 或方块
        let mixed = message(1, "a", &"中文abc".repeat(20));
        assert!(mixed.one_line(7).chars().count() == 7);
    }

    #[test]
    fn text_rendering_is_one_line_per_message() {
        let messages = vec![message(3, "claude", "接口改完了"), message(4, "codex", "补测试")];
        let text = render_text(&cli_text::ZH, &messages);
        assert!(text.contains("#3"), "{text}");
        assert!(text.contains("claude: 接口改完了"), "{text}");
        assert_eq!(text.lines().count(), 2, "多行正文也要压成一行");
    }

    #[test]
    fn an_empty_room_says_so_instead_of_printing_nothing() {
        let text = render_text(&cli_text::ZH, &[]);
        assert!(!text.trim().is_empty(), "一个字都不打会让人以为命令坏了");
    }

    /// **注入块必须自带那条命令。** 这是这条格式存在的全部理由：智能体不会
    /// 自己猜到该调什么，只给它记录它就把话打在自己终端里。
    #[test]
    fn the_prompt_block_contains_a_runnable_command() {
        let messages = vec![message(7, "claude", "接口改完了，@codex 补测试")];
        let block = prompt_block(
            &cli_text::ZH,
            "dev",
            "codex",
            &messages,
            &roster(&["claude", "codex"]),
        );
        assert!(block.contains("signalhub chat send --room dev --as codex"), "{block}");
        assert!(block.contains("#7 claude:"), "要带最近的记录：{block}");
        assert!(block.contains("claude, codex"), "要能看出房里还有谁：{block}");
        assert!(block.contains("--after 7"), "要给出下次的游标：{block}");
    }

    /// 规矩那一段是防止「两个智能体互相客套」的唯一手段，不能被顺手删掉。
    #[test]
    fn the_prompt_block_states_the_speaking_rules() {
        let block = prompt_block(&cli_text::ZH, "dev", "codex", &[], &[]);
        assert!(block.contains("只在被 @"), "{block}");
        assert!(block.contains("三行"), "{block}");
        // 空房间时那一行名单不写（写个空的「房里的人：」比不写更糟）
        assert!(!block.contains("房里的人"), "{block}");
    }

    /// 英文那份也要能拼出完整块，且不夹中文 —— 漏译在英文配置下会直接送到
    /// 模型面前，比界面上多一句中文严重得多。
    #[test]
    fn the_english_block_has_no_chinese() {
        let messages = vec![message(1, "claude", "done")];
        let block = prompt_block(&cli_text::EN, "dev", "codex", &messages, &roster(&["claude"]));
        assert!(
            !block.chars().any(|c| matches!(c as u32, 0x3000..=0x303f | 0x4e00..=0x9fff)),
            "{block}"
        );
    }

    /// 人类在新句柄 `human` 下看得到、分得清；历史记录里的旧作者 `you` 在渲染时
    /// 归一成 `human`，不再和「你是 codex」里的第二人称撞车。
    #[test]
    fn the_human_is_rendered_as_human_even_for_legacy_messages() {
        let messages = vec![
            message(1, "claude", "接口改完了"),
            message(2, "you", "把测试补一下"),
            message(3, "human", "再看一眼"),
        ];
        let text = render_text(&cli_text::ZH, &messages);
        assert!(text.contains("#2 human: 把测试补一下"), "{text}");
        assert!(!text.contains(" you:"), "旧作者名不该原样露出来：{text}");

        let roster = normalise_roster(&[
            "claude".to_string(),
            "you".to_string(),
            "human".to_string(),
            "codex".to_string(),
        ]);
        assert_eq!(roster, vec!["claude", "human", "codex"], "旧别名去重");

        let block = prompt_block(&cli_text::ZH, "dev", "codex", &messages, &roster);
        assert!(block.contains("#2 human:"), "{block}");
        assert!(block.contains("claude, human, codex"), "{block}");
        assert!(block.contains("human 是用户"), "名册要让模型知道 human 是谁：{block}");
    }

    /// 空地址必须回到空串：调用方用它判「有没有配过」。
    #[test]
    fn endpoint_normalises_like_the_mailbox_one() {
        assert_eq!(endpoint(""), "");
        assert_eq!(endpoint("   "), "");
        assert_eq!(endpoint("https://c.example.com/"), "https://c.example.com");
        assert_eq!(endpoint("https://c.example.com/v1/callme"), "https://c.example.com");
        assert_eq!(endpoint("http://127.0.0.1:43877/"), "http://127.0.0.1:43877");
        // 不写 scheme 按 https：公网服务不该因为手滑就退化成明文
        assert_eq!(endpoint("c.example.com"), "https://c.example.com");
    }
}
