//! 审批应答的**形状** —— 应用侧和 CLI 共用这一份。
//!
//! 为什么要单独一个文件：Claude Code 的 `hookSpecificOutput` 是一个「写错一个字段就
//! 永远不生效」的形状，而它现在有**两个产出方** ——
//!
//! - 应用直接回 HTTP（`install approve --http`，HTTP 式安装）；
//! - CLI 打印到 stdout（`signalhub ask --format claude`，命令式安装）。
//!
//! 抄两份就是两份真值，而它们漂移的表现是「换一种安装方式之后审批忽然不生效」——
//! 看起来像两端都坏了，实际只是这里少了一个字段名。
//!
//! **这个文件刻意不认识 `approvals::Decision`**：那个类型带着拒绝理由的枚举、上限、
//! 文案，属于应用侧的语义；这里只回答「写出去长什么样」。CLI 拿到的已经是一句话
//! （`DenyReason::message` 的结果），不需要也不该把整个枚举搬进二进制。

use serde_json::{json, Value};

/// 用户点了什么 —— 摊平到「形状」真正需要的那点信息。
pub enum Outcome<'a> {
    Allow,
    /// 给模型看的那句话（英文，见 `approvals::DenyReason::message`）。
    Deny(&'a str),
    /// 没有决定：超时 / 开关关着 / 被顶掉。
    NoAnswer,
}

/// Claude Code 的方言（唯一有文档可循的一种，见 `docs/api.md` §4.17）。
pub fn claude(outcome: Outcome<'_>) -> Value {
    match outcome {
        Outcome::Allow => json!({
            "hookSpecificOutput": {
                "hookEventName": "PermissionRequest",
                "decision": { "behavior": "allow" },
            }
        }),
        Outcome::Deny(message) => json!({
            "hookSpecificOutput": {
                "hookEventName": "PermissionRequest",
                "decision": {
                    "behavior": "deny",
                    // 这条是**给模型看的**（官方文档：deny 的 message 会交给模型），
                    // 所以是英文 —— 它进的是模型的上下文，不是界面文案。
                    "message": message,
                },
            }
        }),
        Outcome::NoAnswer => json!({}),
    }
}

/// 中立方言：不带任何一家的字段名，由调用方自己翻。
///
/// `{}` 仍然是「没有决定」的唯一表达 —— 开关关着、超时、被顶掉，三种一个样。
pub fn neutral(outcome: Outcome<'_>) -> Value {
    match outcome {
        Outcome::Allow => json!({ "decision": "allow" }),
        Outcome::Deny(message) => json!({ "decision": "deny", "message": message }),
        Outcome::NoAnswer => json!({}),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 三个分支的字段名各钉一次。写错一个的表现是「审批永远不生效」，
    /// 而那看起来像「灯上的按钮坏了」。
    #[test]
    fn the_claude_shape_matches_the_documented_fields() {
        let allow = claude(Outcome::Allow);
        assert_eq!(allow["hookSpecificOutput"]["hookEventName"], "PermissionRequest");
        assert_eq!(allow["hookSpecificOutput"]["decision"]["behavior"], "allow");

        let deny = claude(Outcome::Deny("no"));
        assert_eq!(deny["hookSpecificOutput"]["decision"]["behavior"], "deny");
        assert_eq!(deny["hookSpecificOutput"]["decision"]["message"], "no");
        // 拒绝**不能**顺手带上 updatedInput（那是放行才有的东西）
        assert!(deny["hookSpecificOutput"]["decision"]["updatedInput"].is_null());

        assert_eq!(claude(Outcome::NoAnswer), json!({}));
    }

    /// 中立方言刻意**不出现** `hookSpecificOutput`：它一出现，应用就又变回
    /// 「假装自己懂 Claude」了。
    #[test]
    fn the_neutral_shape_stays_flat() {
        assert_eq!(neutral(Outcome::Allow), json!({ "decision": "allow" }));
        assert_eq!(
            neutral(Outcome::Deny("no")),
            json!({ "decision": "deny", "message": "no" })
        );
        assert_eq!(neutral(Outcome::NoAnswer), json!({}));
        assert!(neutral(Outcome::Allow).get("hookSpecificOutput").is_none());
    }
}
