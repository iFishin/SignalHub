//! 完成回执：让「跑完就沉默」的会话在被忘掉之前留一个**可查的痕迹**。
//!
//! 要解决的场景很具体：用户离开座位时任务完成了，通知弹过、绿牌亮过，等他回来
//! 灯已经回到「没有智能体在上报」—— 界面里没有任何东西能回答「刚才那个跑完了
//! 吗」。完成通知是「当下叫你」，回执是「回头能查」，两件事不能互相替代：通知
//! 不该重复弹，痕迹也不该跟着通知一起消失。
//!
//! ## 为什么读事件流水，而不是再记一份
//!
//! `events.rs` 已经把每一帧状态跃迁落盘 30 天，其中 `state=done` 的 `change`
//! 事件就是「这一刻完成了」。它是所有上报路径（HTTP、CLI hook、spool 重放、
//! 远程会话、手动状态）的**唯一汇聚点**，所以这里读它一份就全覆盖了 —— 若在
//! `Store::apply` 旁边再挂一条写入路径，就得在每个调用点各写一遍，迟早漏一个。
//!
//! ## 为什么不属于 `Store`
//!
//! 会话到期即删除是状态机刻意的语义（见 `state::Store::expire` 与那条单测），
//! 把它改成「完成转沉默」会连带搅乱优先级、细环和颜色 —— 那份改动的风险远大于
//! 这里要解决的问题。回执是**旁路**：只派生、只展示，不进聚合、不参与过期、
//! 不改变任何一盏灯的颜色，也不发任何通知。
//!
//! 已读水位落 `~/.signalhub/finished_read.json`：它是界面状态（「我看过了」），
//! 和 `callme_read.json` 同型 —— 不塞进事件流水，也不进 `config.json`。

use crate::config;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

// TTL 常量在 `config.rs`（见那边的注释：CLI 用 `#[path]` 包含它，没有本模块）。
use crate::config::{MAX_FINISHED_TTL_HOURS, MIN_FINISHED_TTL_HOURS};

/// 一次最多搬多少条完成回执给前端。
///
/// 事件流水本身有 `get_events` 的 5000 上限；这里再收一道，因为回执要进收件箱
/// 的 DOM —— 一个跑得欢的脚本一小时就能造出几百个会话，全画出来没有意义。
pub const MAX_ROWS: usize = 200;

/// 一条完成回执。字段直接取自事件流水，不新增采集口径。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct FinishedRow {
    /// 会话 id。同一会话多次完成只留最新一条（下面 `collect` 按它去重）。
    pub session: String,
    /// 原始组名。前端用 `labelOf` 转成显示名，和收件箱其它行一致。
    pub group: String,
    pub agent: String,
    pub cwd: String,
    pub message: String,
    /// 进入 `done` 的墙钟时刻（epoch 毫秒）。
    pub done_ms: u64,
    /// 来自哪台远程机器；空串 = 本机。
    pub machine: String,
}

/// 给界面的整份回执状态。
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct FinishedState {
    /// 开关。关着的时候 `rows` / `groups` 都是空的，界面不需要自己再藏一遍。
    pub enabled: bool,
    /// 未完成阅读的回执，新的在前。
    pub rows: Vec<FinishedRow>,
    /// 有未读回执的**原始组名**，按字典序。灯牌用它决定哪几块牌挂小点。
    ///
    /// 组名由上报方给，顺序不能靠 `HashMap` 的迭代 —— 每次拉取顺序都变的话，
    /// 小点会在牌之间跳。前端另有 `group_meta` 的置顶顺序，这里只负责集合。
    pub groups: Vec<String>,
    /// 已读水位（epoch 毫秒）。`done_ms <= read_at_ms` 的都算看过。
    pub read_at_ms: u64,
}

impl Default for FinishedState {
    fn default() -> Self {
        Self {
            enabled: true,
            rows: Vec::new(),
            groups: Vec::new(),
            read_at_ms: 0,
        }
    }
}

/// 落盘的形状。只有一个水位，不用 map：回执是「一段时间里的全量」，逐条记已读
/// 既占地方又要在清理时同步删键。水位往上推一次，之前的所有回执一起算看过 ——
/// 这正是「点开收件箱」这个动作 natural 的语义。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ReadFile {
    pub read_at_ms: u64,
}

fn read_path() -> Option<PathBuf> {
    config::data_dir_path().ok().map(|dir| dir.join("finished_read.json"))
}

/// 读已读水位。读不到 / 坏掉都当 0 —— 只是多显示几枚小点，不是数据丢失。
pub fn load_read_at(path: Option<&Path>) -> u64 {
    path.and_then(|path| std::fs::read_to_string(path).ok())
        .and_then(|text| serde_json::from_str::<ReadFile>(&text).ok())
        .map(|file| file.read_at_ms)
        .unwrap_or(0)
}

/// 推进已读水位。**只前进不后退**：两次「已读」之间时钟被往回调，也不该把已经
/// 看过的回执重新点亮点。
pub fn ack_at(path: Option<&Path>, now_ms: u64) -> Result<u64, String> {
    let path = path.ok_or_else(|| "找不到 ~/.signalhub 目录".to_string())?;
    let previous = load_read_at(Some(path));
    let read_at_ms = previous.max(now_ms);
    if read_at_ms == previous {
        return Ok(read_at_ms);
    }
    let body = serde_json::to_string(&ReadFile { read_at_ms })
        .map_err(|err| err.to_string())?;
    config::atomic_write(path, &body, None)
        .map_err(|err| format!("记不住已读回执：{err}"))?;
    Ok(read_at_ms)
}

pub fn ack() -> Result<u64, String> {
    let path = read_path();
    ack_at(path.as_deref(), now_ms())
}

/// 从事件里挑未完成阅读的完成回执。
///
/// 判据有三条，少一条都不行：
/// 1. `kind` 是 `change` 且 `state` 是 `done` —— `end` 事件里的 `state=done`
///    是「最后已知状态」，同一件事会被记两次；到期删除那一刻重报一次「完成」
///    只会让已完成的小点莫名其妙地又亮起来。
/// 2. `done_ms > read_at_ms` —— 用户点开过收件箱就不再提醒。
/// 3. `done_ms > now_ms - ttl_ms` —— 过期的不再提。用 `saturating_sub` 兜住
///    时钟回拨，回拨时宁可多显示一会儿。
///
/// 按 `session` 去重取最新（新在前，所以 `entry().or_insert()` 拿到的就是最新那条）。
pub fn collect(events: &[crate::events::Event], read_at_ms: u64, now_ms: u64, ttl_ms: u64) -> Vec<FinishedRow> {
    let floor = now_ms.saturating_sub(ttl_ms);
    let mut by_session: BTreeMap<String, FinishedRow> = BTreeMap::new();
    for event in events {
        if event.kind != "change" || event.state != "done" {
            continue;
        }
        if event.ts_ms <= read_at_ms || event.ts_ms <= floor {
            continue;
        }
        if event.ts_ms > now_ms {
            // 时钟回拨时事件可能带着未来时间戳。它不该在「多久之前完成」里算出负数。
            continue;
        }
        by_session.entry(event.session.clone()).or_insert_with(|| FinishedRow {
            session: event.session.clone(),
            group: event.group.clone(),
            agent: event.agent.clone(),
            cwd: event.cwd.clone(),
            message: event.message.clone(),
            done_ms: event.ts_ms,
            machine: event.machine.clone(),
        });
    }
    let mut rows: Vec<FinishedRow> = by_session.into_values().collect();
    rows.sort_by(|a, b| b.done_ms.cmp(&a.done_ms).then_with(|| a.session.cmp(&b.session)));
    rows.truncate(MAX_ROWS);
    rows
}

/// 一次拉取：事件流水 + 已读水位 → 界面状态。
///
/// `events` 读不到时**明确带出错误**，让界面说「读不到」，而不是静默说「没有回执」
/// —— 和 `events::since` 那条注释同一个理由。
pub fn state_in(
    events: Vec<crate::events::Event>,
    enabled: bool,
    read_at_ms: u64,
    now_ms: u64,
    ttl_ms: u64,
) -> FinishedState {
    if !enabled {
        return FinishedState {
            enabled: false,
            ..FinishedState::default()
        };
    }
    let rows = collect(&events, read_at_ms, now_ms, ttl_ms);
    let mut groups: Vec<String> = rows
        .iter()
        .map(|row| row.group.clone())
        .filter(|name| !name.is_empty())
        .collect();
    groups.sort();
    groups.dedup();
    FinishedState {
        enabled: true,
        rows,
        groups,
        read_at_ms,
    }
}

pub fn state(enabled: bool, ttl_hours: u32) -> Result<FinishedState, String> {
    if !enabled {
        return Ok(FinishedState {
            enabled: false,
            ..FinishedState::default()
        });
    }
    let now_ms = now_ms();
    let ttl_ms = ttl_hours.clamp(MIN_FINISHED_TTL_HOURS, MAX_FINISHED_TTL_HOURS) as u64
        * 3_600_000;
    let events = crate::events::since(now_ms.saturating_sub(ttl_ms), MAX_ROWS * 4)
        .map_err(|err| format!("读不到完成回执：{err}"))?;
    let read_at_ms = load_read_at(read_path().as_deref());
    Ok(state_in(events, enabled, read_at_ms, now_ms, ttl_ms))
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_millis() as u64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn event(kind: &str, state: &str, session: &str, group: &str, ts_ms: u64) -> crate::events::Event {
        crate::events::Event {
            ts_ms,
            kind: kind.to_string(),
            session: session.to_string(),
            group: group.to_string(),
            agent: "claude-code".to_string(),
            machine: String::new(),
            state: state.to_string(),
            cwd: "/work/demo".to_string(),
            message: "done".to_string(),
        }
    }

    const NOW: u64 = 1_700_000_000_000;
    const HOUR: u64 = 3_600_000;

    /// `end` 事件里的 `state=done` 是「最后已知状态」，不能当成第二次完成。
    #[test]
    fn only_change_events_count_as_completions() {
        let events = vec![
            event("change", "done", "s1", "g1", NOW - 1000),
            event("end", "done", "s1", "g1", NOW - 500),
        ];
        let rows = collect(&events, 0, NOW, 24 * HOUR);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].done_ms, NOW - 1000, "该记完成那一刻，不是到期那一刻");
    }

    /// 同一会话多次完成只留最新一条 —— 否则用户离开一小时回来会看到同一个
    /// 项目堆叠好几行，而「我漏掉了几个任务」根本答不出来。
    #[test]
    fn one_row_per_session_latest_wins() {
        let events = vec![
            event("change", "done", "s1", "g1", NOW - 1000),
            event("change", "done", "s1", "g1", NOW - 2000),
            event("change", "done", "s2", "g2", NOW - 3000),
        ];
        let rows = collect(&events, 0, NOW, 24 * HOUR);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].session, "s1");
        assert_eq!(rows[0].done_ms, NOW - 1000, "新的在前");
        assert_eq!(rows[1].session, "s2");
    }

    /// 已读水位按「时刻之前全看过」推，不做逐条列表。
    #[test]
    fn read_watermark_hides_older_completions() {
        let events = vec![
            event("change", "done", "s1", "g1", NOW - 1000),
            event("change", "done", "s2", "g2", NOW - 3000),
        ];
        let rows = collect(&events, NOW - 2000, NOW, 24 * HOUR);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].session, "s1");
    }

    /// 过期的回执不再提。`floor` 用 `saturating_sub`，时钟回拨时不会算出未来时刻。
    #[test]
    fn expired_completions_are_dropped() {
        let events = vec![
            event("change", "done", "old", "g1", NOW - 25 * HOUR),
            event("change", "done", "fresh", "g2", NOW - 1000),
        ];
        let rows = collect(&events, 0, NOW, 24 * HOUR);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].session, "fresh");
    }

    /// 关掉开关时连 `groups` 都要空 —— 灯牌只认这个集合挂小点，
    /// 留着集合会让「关了」变成「小点还在，只是列表空了」。
    #[test]
    fn disabled_state_has_no_groups() {
        let events = vec![event("change", "done", "s1", "g1", NOW - 1000)];
        let state = state_in(events, false, 0, NOW, 24 * HOUR);
        assert!(!state.enabled);
        assert!(state.rows.is_empty());
        assert!(state.groups.is_empty());
    }

    /// 组名去重排序：前端按它挂小点，顺序抖会让点在牌之间跳。
    #[test]
    fn groups_are_sorted_and_deduped() {
        let events = vec![
            event("change", "done", "s1", "zeta", NOW - 1000),
            event("change", "done", "s2", "alpha", NOW - 2000),
            event("change", "done", "s3", "zeta", NOW - 3000),
        ];
        let state = state_in(events, true, 0, NOW, 24 * HOUR);
        assert_eq!(state.groups, vec!["alpha", "zeta"]);
    }

    /// 已读水位只前进不后退（时钟回拨时）。
    #[test]
    fn ack_never_moves_the_watermark_backward() {
        struct Temp(PathBuf);
        impl Temp {
            fn new() -> Self {
                let path = std::env::temp_dir().join(format!(
                    "signalhub-finished-test-{}-{:?}",
                    std::process::id(),
                    std::thread::current().id()
                ));
                let _ = std::fs::remove_dir_all(&path);
                std::fs::create_dir_all(&path).unwrap();
                Self(path)
            }
            fn file(&self) -> PathBuf {
                self.0.join("finished_read.json")
            }
        }
        impl Drop for Temp {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }

        let temp = Temp::new();
        let path = temp.file();
        assert_eq!(ack_at(Some(&path), NOW).unwrap(), NOW);
        assert_eq!(ack_at(Some(&path), NOW - 5000).unwrap(), NOW);
        assert_eq!(load_read_at(Some(&path)), NOW);
        assert_eq!(ack_at(Some(&path), NOW + 5000).unwrap(), NOW + 5000);
    }

    /// 坏文件当作没读过（多显示几枚小点），不该让整个回执功能挂掉。
    #[test]
    fn corrupt_read_file_is_treated_as_unread() {
        struct Temp(PathBuf);
        impl Temp {
            fn new() -> Self {
                let path = std::env::temp_dir().join(format!(
                    "signalhub-finished-corrupt-{}-{:?}",
                    std::process::id(),
                    std::thread::current().id()
                ));
                let _ = std::fs::remove_dir_all(&path);
                std::fs::create_dir_all(&path).unwrap();
                Self(path)
            }
            fn file(&self) -> PathBuf {
                self.0.join("finished_read.json")
            }
        }
        impl Drop for Temp {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }

        let temp = Temp::new();
        std::fs::write(temp.file(), "{ 这不是 json").unwrap();
        assert_eq!(load_read_at(Some(&temp.file())), 0);
    }
}
