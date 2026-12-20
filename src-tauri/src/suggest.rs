//! 「是不是想敲 X？」的近似匹配。
//!
//! 只有一处实现，三处共用：CLI 的未知子命令 / 状态名建议、未知 `--选项` 建议、
//! 以及 `hooks::Preset::parse` / `hook` 报「不认识的智能体」时的建议。
//! 各写一份 Levenshtein 的话，阈值迟早会调歪 —— 表现是同一个 typo 在一条
//! 提示里被猜出来、换一条却猜不出来，而且没人会觉得那是 bug。
//!
//! 这个文件是纯函数（只有 std），所以既能挂进 `lib.rs`（app 侧 `Preset::parse`
//! 用），也能被 CLI 用 `#[path]` 直接包含（见 `bin/signalhub.rs`）。

/// 两个词的编辑距离（Levenshtein）。候选都是短命令 / 状态名 / 选项名，O(n·m) 足够。
pub fn edit_distance(a: &str, b: &str) -> usize {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.iter().enumerate() {
        let mut cur = vec![i + 1; b.len() + 1];
        for (j, cb) in b.iter().enumerate() {
            let cost = usize::from(ca != cb);
            cur[j + 1] = (prev[j + 1] + 1).min(cur[j] + 1).min(prev[j] + cost);
        }
        prev = cur;
    }
    prev[b.len()]
}

/// 在候选里找和 `word` 最接近的一个。
///
/// **宁可不猜，也别乱指**：距离超过 2、或达到两个词里较长那个的一半就不算候选
/// （阈值是「严格小于一半」—— `nope` 与 `name` 距离 2、最长 4，只在等号上，
/// 指过去只会让人更困惑）。完全相等返回 `None`：那是同一个词，不是「猜」。
pub fn nearest<'a>(word: &str, candidates: impl IntoIterator<Item = &'a str>) -> Option<&'a str> {
    let mut best: Option<(usize, &'a str)> = None;
    for cand in candidates {
        let d = edit_distance(word, cand);
        if d == 0 {
            continue;
        }
        let longest = word.chars().count().max(cand.chars().count());
        if d > 2 || d * 2 >= longest {
            continue;
        }
        if best.is_none_or(|(best_d, _)| d < best_d) {
            best = Some((d, cand));
        }
    }
    best.map(|(_, cand)| cand)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nearest_picks_a_close_match_and_refuses_far_ones() {
        let words = ["status", "watch", "chat", "login"];
        assert_eq!(nearest("statu", words), Some("status"));
        assert_eq!(nearest("char", words), Some("chat"));
        assert_eq!(nearest("frobnicate", words), None);
        assert_eq!(nearest("login", words), None, "同一个词不算「猜」");
    }

    #[test]
    fn half_the_length_is_not_close_enough() {
        // nope / name：距离 2、最长 4 —— 正好一半，不该猜（否则会说「是不是 name？」）
        assert_eq!(nearest("nope", ["name"]), None);
        // 差一个字母永远算近
        assert_eq!(nearest("jsonn", ["json"]), Some("json"));
    }

    #[test]
    fn ties_keep_the_first_candidate() {
        // 距离相同时按传入顺序取第一个，结果稳定
        assert_eq!(nearest("cat", ["bat", "hat"]), Some("bat"));
    }
}
