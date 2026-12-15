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
}
