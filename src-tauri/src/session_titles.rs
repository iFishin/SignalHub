//! 从智能体的会话记录文件里读会话标题。
//!
//! **为什么存在**：hook payload 不带会话名（11 家里没有一家带），但用户确实会在
//! 智能体工具里给会话改名。Claude Code / Codex / Cursor / Gemini 的 payload 带
//! `transcript_path`，标题就写在那个 jsonl 里 —— Claude Code 是 `custom-title`
//! （用户改的）与 `ai-title`（AI 生成的）两种行，其它家格式相近。这是唯一不需要
//! 改智能体、也不需要用户手工同步的数据源。
//!
//! **只读、有界、缓存**：文件可能几十 MB（一个长会话的 transcript），绝不能每次
//! hook 都从头扫。做法是读**两小段**：先读尾部固定字节数（改名会往末尾追加），
//! 没找到再读开头固定字节数（第一条 `ai-title` 写在文件第 2 行左右）。逐行解析
//! 只认那两个 type。缓存按 (路径, 修改时间, 大小) 命中，文件一变就重读 —— 这样
//! 用户在工具里改完名，下一次 hook 就能拿到新名。
//!
//! **优先级**：`custom-title`（用户亲手改的）> `ai-title`（AI 生成的）。都没有就
//! 返回 None，让上层回落到 `cwd · agent` 拼名。

use serde_json::Value;
use std::collections::HashMap;
use std::fs;
use std::path::Path;
use std::sync::Mutex;
use std::time::SystemTime;

/// 从尾部最多读多少字节。8KB 足够覆盖改名追加在末尾的标题行，又不会把一个长会话
/// 的几十 MB transcript 整个读进内存。
const TAIL_BYTES: u64 = 8 * 1024;

/// 尾部没找到时再读开头这一段。**第一条 `ai-title` 就写在会话记录的开头**
/// （实测是第 2 行），只读尾部会漏掉「开局起好名、之后没再改过」的会话。
/// 64KB 足够跨过开头那几条长消息，又不会为了一个标题去读整个文件。
const HEAD_BYTES: u64 = 64 * 1024;

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TitleCache {
    entries: HashMap<String, (SystemTime, u64, Option<String>)>,
}

impl TitleCache {
    /// 取会话标题。路径不存在 / 读不到 / 没有标题行都返回 None（不猜）。
    pub fn title(&mut self, path: &Path) -> Option<String> {
        let meta = fs::metadata(path).ok()?;
        let modified = meta.modified().ok()?;
        let len = meta.len();
        let key = path.to_string_lossy().to_string();

        if let Some((cached_at, cached_len, value)) = self.entries.get(&key)
            && *cached_at == modified
            && *cached_len == len
        {
            return value.clone();
        }

        let value = read_title(path, len);
        self.entries.insert(key, (modified, len, value.clone()));
        value
    }

    /// 缓存条目数（测试用）。
    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.entries.len()
    }
}

/// 共享缓存。hook 路径高频（每次工具调用都走），用 Mutex 保护。
#[derive(Default)]
pub struct SharedTitleCache(pub Mutex<TitleCache>);

impl SharedTitleCache {
    pub fn title(&self, path: &Path) -> Option<String> {
        self.0
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .title(path)
    }
}

/// 一次性读标题，**不带缓存**。给 CLI 用 —— 它是短命进程，一次调用只读一次，
/// 缓存没有意义；服务端那条高频路径走 `TitleCache::title`。
// 本文件被 CLI 用 `#[path]` 引入（见 `bin/signalhub.rs`），lib 这一侧自然没有
// 调用点，不 silencing 的话 `-D warnings` 会把它当成死代码。
#[allow(dead_code)]
pub fn read_once(path: &Path) -> Option<String> {
    let len = fs::metadata(path).ok()?.len();
    read_title(path, len)
}

/// 从会话记录里读标题。逐行只认 `custom-title` / `ai-title` 两种，用户改的优先。
///
/// **要扫两个区域**：会话的第一条 `ai-title` 写在文件**开头**（实测就是第 2 行），
/// 而改名是往**末尾**追加新行。只读尾部会漏掉「开局起好名、之后再没改过」的会话
/// —— 我们拿真实 transcript 验过，8 MB 那个文件的标题就在第 1-2 行，纯尾部读不到。
/// 先扫尾部（最近的改名），再扫头部，两处都没有才放弃。
fn read_title(path: &Path, len: u64) -> Option<String> {
    let mut regions = vec![(len.saturating_sub(TAIL_BYTES), len)];
    if len > TAIL_BYTES {
        regions.push((0, HEAD_BYTES.min(len)));
    }

    let mut ai = None;
    for (from, until) in regions {
        let Some((custom, found)) = scan_region(path, from, until) else {
            return ai;
        };
        // 用户改的压过 AI 起的；同一优先级里尾部（更晚写的）先被扫到，即最新。
        if let Some(title) = custom {
            return Some(title);
        }
        if ai.is_none() {
            ai = found;
        }
    }
    ai
}

/// 扫 `[from, until)` 这一段，返回（第一个 `custom-title`, 最后一个 `ai-title`）。
///
/// 用 `take` 而不是 `read_to_end` 读到文件尾：头部那段只该读 `HEAD_BYTES`，
/// 一个 8 MB 的 transcript 不能因此整个进内存。
fn scan_region(path: &Path, from: u64, until: u64) -> Option<(Option<String>, Option<String>)> {
    use std::io::{Read, Seek, SeekFrom};

    let mut file = fs::File::open(path).ok()?;
    file.seek(SeekFrom::Start(from)).ok()?;
    let mut buf = Vec::new();
    file.take(until.saturating_sub(from)).read_to_end(&mut buf).ok()?;
    let text = String::from_utf8_lossy(&buf);

    // 从中间截起时第一行可能是不完整的半行，丢掉它。整行解析失败也会被 `continue`
    // 跳过，所以这里只是少一次无谓的解析。
    let mut lines = text.lines();
    if from > 0 {
        lines.next();
    }

    let (mut custom, mut ai) = (None, None);
    for line in lines {
        let Ok(value) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        match value["type"].as_str() {
            Some("custom-title") => {
                if let Some(title) = value["customTitle"].as_str().filter(|s| !s.is_empty()) {
                    custom = Some(title.to_string());
                }
            }
            Some("ai-title") => {
                if let Some(title) = value["aiTitle"].as_str().filter(|s| !s.is_empty()) {
                    ai = Some(title.to_string());
                }
            }
            _ => {}
        }
    }
    Some((custom, ai))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(path: &Path, lines: &[&str]) {
        let mut text = String::new();
        for line in lines {
            text.push_str(line);
            text.push('\n');
        }
        fs::write(path, text).unwrap();
    }

    fn tmp(name: &str) -> std::path::PathBuf {
        std::env::temp_dir().join(format!("sh-title-{}-{name}", std::process::id()))
    }

    #[test]
    fn custom_title_wins_over_ai_title() {
        let path = tmp("custom.jsonl");
        write(&path, &[
            r#"{"type":"ai-title","aiTitle":"AI 起的名字"}"#,
            r#"{"type":"custom-title","customTitle":"用户改的名字"}"#,
        ]);
        assert_eq!(read_title(&path, fs::metadata(&path).unwrap().len()).as_deref(), Some("用户改的名字"));
        let _ = fs::remove_file(&path);
    }

    #[test]
    fn ai_title_is_used_when_no_custom_one() {
        let path = tmp("ai.jsonl");
        write(&path, &[r#"{"type":"ai-title","aiTitle":"AI 起的名字"}"#]);
        assert_eq!(read_title(&path, fs::metadata(&path).unwrap().len()).as_deref(), Some("AI 起的名字"));
        let _ = fs::remove_file(&path);
    }

    #[test]
    fn notification_title_is_not_a_session_title() {
        let path = tmp("notify.jsonl");
        write(&path, &[r#"{"type":"notification","title":"权限请求"}"#]);
        assert_eq!(read_title(&path, fs::metadata(&path).unwrap().len()), None);
        let _ = fs::remove_file(&path);
    }

    #[test]
    fn cache_refreshes_when_file_changes() {
        let path = tmp("cache.jsonl");
        write(&path, &[r#"{"type":"ai-title","aiTitle":"旧名"}"#]);
        let mut cache = TitleCache::default();
        assert_eq!(cache.title(&path).as_deref(), Some("旧名"));
        assert_eq!(cache.title(&path).as_deref(), Some("旧名"), "没变化要命中缓存");
        assert_eq!(cache.len(), 1);
        // 改文件。mtime 精度在 exFAT 上可能是秒级，等一秒确保变化被看到。
        std::thread::sleep(std::time::Duration::from_secs(1));
        write(&path, &[r#"{"type":"custom-title","customTitle":"新名"}"#]);
        assert_eq!(cache.title(&path).as_deref(), Some("新名"));
        let _ = fs::remove_file(&path);
    }

    #[test]
    fn missing_file_returns_none() {
        let mut cache = TitleCache::default();
        assert_eq!(cache.title(&tmp("missing.jsonl")), None);
    }

    /// 标题在文件**开头**、后面跟着几 MB 普通行 —— 真实 transcript 就是这个形状
    /// （第一条 ai-title 在第 2 行）。只扫尾部的话这里会返回 None。
    #[test]
    fn a_title_near_the_head_is_still_found() {
        let path = tmp("head.jsonl");
        let filler = format!(r#"{{"type":"assistant","text":"{}"}}"#, "x".repeat(512));
        let mut lines: Vec<String> = vec![
            r#"{"type":"custom-title","customTitle":"开头就改好的名"}"#.to_string(),
            r#"{"type":"ai-title","aiTitle":"AI 的名字"}"#.to_string(),
        ];
        // 足够多，把标题挤出尾部窗口
        lines.extend(std::iter::repeat_n(filler, TAIL_BYTES as usize / 512 * 2));
        let refs: Vec<&str> = lines.iter().map(String::as_str).collect();
        write(&path, &refs);

        let len = fs::metadata(&path).unwrap().len();
        assert!(len > TAIL_BYTES, "这个用例的前提是文件比尾部窗口大");
        assert_eq!(read_title(&path, len).as_deref(), Some("开头就改好的名"));
        let _ = fs::remove_file(&path);
    }

    /// 开头有旧名、末尾又改了一次：末尾那次是更新的事实，必须压过开头。
    #[test]
    fn a_late_rename_beats_the_head() {
        let path = tmp("rename-late.jsonl");
        let filler = format!(r#"{{"type":"assistant","text":"{}"}}"#, "y".repeat(512));
        let mut lines: Vec<String> = vec![
            r#"{"type":"ai-title","aiTitle":"最初的名字"}"#.to_string(),
        ];
        lines.extend(std::iter::repeat_n(filler, TAIL_BYTES as usize / 512 * 2));
        lines.push(r#"{"type":"custom-title","customTitle":"后来改的名字"}"#.to_string());
        let refs: Vec<&str> = lines.iter().map(String::as_str).collect();
        write(&path, &refs);

        let len = fs::metadata(&path).unwrap().len();
        assert_eq!(read_title(&path, len).as_deref(), Some("后来改的名字"));
        let _ = fs::remove_file(&path);
    }
}
