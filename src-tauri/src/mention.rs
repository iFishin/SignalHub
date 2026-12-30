//! 「这段文字有没有 @ 我」—— 聊天室里唯一的点名判据。
//!
//! 为什么单独一层：两处要用它，而且判错的代价完全不同 ——
//! - CLI 的取件（`chatwatch`）拿它决定要不要在收工时拦一下某个智能体；
//! - app 的聊天室未读（`rooms`）拿它决定灯上那格「聊」要不要亮。
//!
//! 两处各写一套边界规则，迟早会出现「智能体觉得被叫了、灯却没亮」那种对不上。
//!
//! 规则只有两条，但两条都不能省：
//!
//! - **`@` 前面不能是名字字符**：不然 `a@claude`（邮箱、URL 的 userinfo）会被当成
//!   点名。中文紧贴着 `@claude` 要算命中，所以判据用「ASCII 字母数字/连字符/
//!   下划线」而不是「字母」。
//! - **名字右边不能还是名字字符**：`@claude-code` 对 `me = "claude"` 不算命中。
//!   前缀命中是这里最容易犯的错，而它的表现是「它以为在叫自己，其实不是」。
//!
//! 全角 `＠` 当半角处理：中文输入法下那是默认的那个键，漏了它等于漏掉一半点名。
//! 大小写不敏感：这里判的是「该不该提醒它」，不是权限，宁可多提醒一次。

/// 房间里称呼人类的句柄（作者名，也是 `@human` 点名的对象）。
///
/// **必须是名词，不能是第二人称。** 早先叫 `you`：界面里读成「你」，但把
/// `#12 you: …` 塞进提示词，和「你是 claude」撞成三个方向的 you（作者、点名、
/// 第二人称），模型会把用户的话当成自己说的。`human` 在 `claude / codex` 旁边
/// 一眼分得清，也是 `@human` 的点名对象。
///
/// 它同时是灯上未读的判据和提示词里的规矩，改这里要同步 `cli_text` 的
/// `chat_prompt_roster` 与前端 `chat.ts::SELF_AUTHOR`。
pub const HUMAN_HANDLE: &str = "human";

/// 旧版的人类句柄（2026-12-21 之前）。历史消息的作者、正文里的 `@you` 仍按人类认。
pub const LEGACY_HUMAN_HANDLE: &str = "you";

/// 作者名是不是人类（新句柄或旧别名）。
///
/// app（`rooms.rs`）用它判「自己说的话不点灯」；CLI 侧不需要（取件只看 `@我`），
/// 但这份模块是 app 与 CLI 共用的，单独给 bin 构建放行 dead_code。
#[allow(dead_code)]
pub fn is_human_author(author: &str) -> bool {
    author == HUMAN_HANDLE || author == LEGACY_HUMAN_HANDLE
}

/// 展示 / 比较用的规范作者名：旧别名归一成 `human`，其余原样。
pub fn canonical_author(author: &str) -> &str {
    if author == LEGACY_HUMAN_HANDLE {
        HUMAN_HANDLE
    } else {
        author
    }
}

/// 正文有没有 @ 人类。旧消息里的 `@you` 仍算点名 —— 否则历史未读、取件、
/// hook 通知会在改名那一刻全断。CLI 侧只判 `@我`，所以给 bin 构建放行 dead_code。
#[allow(dead_code)]
pub fn mentions_human(text: &str) -> bool {
    mentions(text, HUMAN_HANDLE) || mentions(text, LEGACY_HUMAN_HANDLE)
}

/// 这段文字有没有 @ 我。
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mention_needs_clean_boundaries_on_both_sides() {
        assert!(mentions("@claude 补测试", "claude"));
        assert!(mentions("接口改完了，@claude", "claude"));
        assert!(mentions("（@claude）看这里", "claude"));
        assert!(mentions("@claude，你接", "claude"));
        assert!(!mentions("a@claude", "claude"), "邮箱里的 @ 不是点名");
        assert!(!mentions("@claude-code 补测试", "claude"), "前缀命中不算");
        assert!(mentions("@claude-code 补测试", "claude-code"));
    }

    #[test]
    fn mention_accepts_the_fullwidth_at_sign_and_ignores_case() {
        assert!(mentions("＠claude 看一下", "claude"));
        assert!(mentions("@Claude 在吗", "claude"));
        assert!(!mentions("@claude 在吗", ""));
    }

    #[test]
    fn the_human_is_addressed_by_a_noun_and_legacy_you_still_counts() {
        // 新句柄是 human；旧消息里的 @you 仍算点名，历史不断档
        assert_eq!(HUMAN_HANDLE, "human");
        assert!(mentions_human("@human 看一下"));
        assert!(mentions_human("@you 看一下"), "旧写法仍算点名");
        assert!(mentions_human("接口改完了，@human"));
        assert!(!mentions_human("@humanity 不是点名"));
        assert!(!mentions_human("@claude 看一下"));

        assert!(is_human_author("human"));
        assert!(is_human_author("you"), "旧作者名仍归人类");
        assert!(!is_human_author("claude"));
        assert_eq!(canonical_author("you"), "human");
        assert_eq!(canonical_author("human"), "human");
        assert_eq!(canonical_author("claude"), "claude");
    }
}
