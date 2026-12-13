//! 「接入到底有没有在报」的凭证。
//!
//! **为什么需要这一层**：接入页以前只能告诉你「文件写进去了」——而**成功和失败看起来
//! 一模一样**。点完接入、用一次智能体、灯没亮，用户不知道是该怀疑智能体那一头，还是
//! 我们这一头。这里记下每个信号源**最后一次上报的时刻**（以及报的是什么状态），接入页
//! 把那句话摆出来，问题立刻变成可判断的：有「12 秒前」就是通的，没有就是没通。
//!
//! **记在上报路径上**（`server::ingest_core`），所以 HTTP 上报、CLI 钩子、spool 重放、
//! 手写 curl 全都算数。另一条路是解析 `hooks.log`，不采用：那是**另一个进程**写的文本，
//! 格式可能随版本漂移（CLI 和 app 不一定是同一个版本），拿它当真值来源迟早会读到一具
//! 尸体还说得很确定。
//!
//! **落盘**（`~/.signalhub/receipts.json`）的理由和 `stats.json` 一样：常驻不等于
//! 永不重启 —— 改设置、升级、崩了重来，用户对「它上次报是什么时候」的期待是跨重启的。

use crate::config;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// 两次落盘之间至少隔这么久。
///
/// 上报可以很密（每次工具调用一条），而这张表要回答的是「最近有没有在报」——秒级的
/// 新鲜度完全够用。不节流的话，一个跑得欢的智能体会让这个小文件每秒被写好几次。
const SAVE_EVERY: Duration = Duration::from_secs(5);

/// 最多记多少个信号源。正常用量的量级是「个位数 + 几个自己的脚本」；触到上限
/// 只可能是上报方每次换一个名字。
const MAX_RECEIPTS: usize = 64;

/// 落盘的样子。键是信号源名字（CLI 那个 `claude-code` / `opencode`）。
#[derive(Serialize, Deserialize, Default)]
struct Stored {
    agents: BTreeMap<String, StoredEntry>,
}

/// 落盘的那部分：**只存跨重启还有意义的字段**。
#[derive(Serialize, Deserialize, Default)]
struct StoredEntry {
    /// 最后一次上报的**墙上**时刻（Unix 毫秒）。墙上时钟存得下来，单调钟存不下来。
    last_epoch_ms: u64,
    /// 最后一次上报的状态名。「它报过」和「它报的是什么」是两个问题。
    state: String,
    /// 最后一次上报**声明**的信号源类型（`agent` / `system` / `custom`）。
    ///
    /// `serde(default)` 是给老文件的：这个字段是后来才加的，缺了就是空串 ——
    /// 空串在界面上落到「自定义」，正是「没声明」该有的待遇。
    #[serde(default)]
    source: String,
    /// 最后一次上报带的**智能体进程号**（`SIGNALHUB_PID`，或 CLI 在 Windows 上
    /// 沿父进程链找到的那个）。`0` = 没带：HTTP 上报、老版本 CLI、自定义脚本都这样。
    ///
    /// 用途只有一个：回答「它**现在跑着的那个进程**，是不是在这一次接入之前就起来了」。
    /// 是的话，那个进程手里还是启动时读的旧 hooks —— 不管我们写了什么，它都读不到。
    #[serde(default)]
    pid: u32,
    /// **第一次看到这个 pid** 的时刻（Unix 毫秒）。`0` = 不知道（老文件）。
    ///
    /// 这是「进程在写入之前就存在」的唯一证据：pid 变了（智能体重开过）就重置成
    /// 此刻，所以它只会**偏晚**、不会偏早 —— 宁可不说，也不冤枉一个刚重开过的进程。
    #[serde(default)]
    pid_since_ms: u64,
}

#[derive(Default, Clone)]
struct Entry {
    last_epoch_ms: u64,
    state: String,
    /// 最后一次声明的那一类。**后一次覆盖前一次**：同一个名字先后声明成不同类别时，
    /// 以最近那次为准（和 `state` 一样，这张表回答的是「它现在是什么」）。
    source: String,
    /// **本次运行以来**的次数。刻意不落盘：它回答的是「它现在还在报吗」，而这个
    /// 问题的时效就是这一次运行。跨重启的总量在 `stats.json` 那边（按时长算的）。
    count: u64,
    /// 见 `StoredEntry::pid`。
    pid: u32,
    /// 见 `StoredEntry::pid_since_ms`。
    pid_since_ms: u64,
}

/// 给前端的视图。相对时间由前端算（它有一个会走的钟，Rust 这边没有）。
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ReceiptView {
    pub agent: String,
    /// `0` = 从来没收到过这个信号源的上报。
    pub last_epoch_ms: u64,
    /// 最后一次上报的状态名，没有就是空串。
    pub state: String,
    /// 最后一次上报声明的信号源类型（`agent` / `system` / `custom`）。
    ///
    /// **空串 = 没声明**（老文件，或者上报方压根没带这个字段）。界面据此把信号源
    /// 分成「AI 智能体 / 系统 / 自定义」三组，见 `SettingsPanel` 的 `groupReceipts`。
    pub source: String,
    /// 本次运行以来的上报条数。
    pub count: u64,
    /// 见 `StoredEntry::pid`。`0` = 不知道。
    pub pid: u32,
    /// 见 `StoredEntry::pid_since_ms`。`0` = 不知道。
    pub pid_since_ms: u64,
}

/// 每个信号源的「最近一次上报」。挂在应用状态里，上报路径和界面共用同一份。
pub struct Receipts {
    /// `None` = 不落盘（单测走这条：**绝不能写开发者真实的 `~/.signalhub`**）。
    path: Option<PathBuf>,
    inner: Mutex<Inner>,
}

struct Inner {
    agents: BTreeMap<String, Entry>,
    /// 上次落盘的时刻，用来节流
    saved: Instant,
}

impl Receipts {
    /// 从盘上读回来。读不出来（第一次跑、文件被改坏、没权限）就是空的 —— 这只是
    /// 一份排查用的旁路信息，**不值得为它报错**。
    pub fn load() -> Self {
        Self::with_path(config::receipts_file().ok())
    }

    /// 不落盘的一个（单测用）：**绝不能写开发者真实的 `~/.signalhub`**。
    #[cfg(test)]
    pub(crate) fn in_memory() -> Self {
        Self::with_path(None)
    }

    fn with_path(path: Option<PathBuf>) -> Self {
        let agents = path
            .as_deref()
            .and_then(|path| std::fs::read_to_string(path).ok())
            .and_then(|text| serde_json::from_str::<Stored>(&text).ok())
            .map(|stored| {
                stored
                    .agents
                    .into_iter()
                    .map(|(agent, entry)| {
                        (
                            agent,
                            Entry {
                                last_epoch_ms: entry.last_epoch_ms,
                                state: entry.state,
                                source: entry.source,
                                // 次数不跨重启：它是「这次运行里还在报吗」
                                count: 0,
                                pid: entry.pid,
                                pid_since_ms: entry.pid_since_ms,
                            },
                        )
                    })
                    .collect()
            })
            .unwrap_or_default();

        // `saved` 从此刻起算：刚读完盘没必要马上再写一遍
        Self {
            path,
            inner: Mutex::new(Inner {
                agents,
                saved: Instant::now(),
            }),
        }
    }

    /// 记一次上报。**这是上报路径上的函数，所以它绝不能失败、也绝不能慢。**
    ///
    /// `source` 是上报方声明的那一类（见 `state::Report::source_id`），只用于界面分组。
    /// `pid` 是这个信号源**自己的进程号**（`Report::pid`）；带不上就传 `None`，
    /// **绝不能拿它去清掉之前记下的那个** —— 同一次运行里 HTTP 上报和 hook 上报会
    /// 交替出现，清掉之后就再也判不出「那个进程是接入之前起的」了。
    pub fn record(&self, agent: &str, source: &str, state: &str, pid: Option<u32>) {
        let agent = agent.trim();
        // 空名字丢掉（上报里 `agent` 是可选字段，没写就是没有信号源可记）。
        // 除此之外**不认识的名字也照收**：这一层不认识智能体清单，也不该认识 ——
        // 用户自己的脚本同样值得有一份凭证。
        if agent.is_empty() {
            return;
        }

        let mut inner = self.inner.lock().expect("receipts poisoned");
        let entry = inner.agents.entry(agent.to_string()).or_default();
        let now = epoch_ms();
        entry.last_epoch_ms = now;
        entry.state = state.to_string();
        entry.source = source.to_string();
        entry.count = entry.count.saturating_add(1);
        // 0 在 `Report::pid` 里就是「没有」，和 `None` 同等对待（入库时已经过滤过
        // 一次，见 `state::Report` 的注释，这里是第二道闸）。
        if let Some(pid) = pid.filter(|pid| *pid != 0) {
            if entry.pid != pid || entry.pid_since_ms == 0 {
                // 换了进程 = 智能体重开过，或者老文件里根本没记过：两种情况都从
                // 此刻重新起算。**只往后挪、不往前挪** —— 这个数偏晚只是让我们
                // 少说一句，偏早就会冤枉一个刚重开过的进程。
                entry.pid_since_ms = now;
            }
            entry.pid = pid;
        }

        // 名字是上报方给的：一个每次运行换名字的脚本能把它撑成无界的一张表，
        // 而这张表每 5 秒会被整份重写一遍（issue #16）。满了丢最久没报的那个。
        while inner.agents.len() > MAX_RECEIPTS {
            let Some(oldest) = inner
                .agents
                .iter()
                .min_by_key(|(_, entry)| entry.last_epoch_ms)
                .map(|(name, _)| name.clone())
            else {
                break;
            };
            inner.agents.remove(&oldest);
        }

        if inner.saved.elapsed() < SAVE_EVERY {
            return;
        }
        inner.saved = Instant::now();
        save(&inner, self.path.as_deref());
    }

    /// 全部凭证。键有序（`BTreeMap`），所以界面上的顺序是稳定的。
    pub fn view(&self) -> Vec<ReceiptView> {
        let inner = self.inner.lock().expect("receipts poisoned");
        inner
            .agents
            .iter()
            .map(|(agent, entry)| ReceiptView {
                agent: agent.clone(),
                last_epoch_ms: entry.last_epoch_ms,
                state: entry.state.clone(),
                source: entry.source.clone(),
                count: entry.count,
                pid: entry.pid,
                pid_since_ms: entry.pid_since_ms,
            })
            .collect()
    }
}

/// 尽力落盘。**失败就算了**：这是排查用的旁路信息，绝不能因为它出错而影响上报。
fn save(inner: &Inner, path: Option<&std::path::Path>) {
    let Some(path) = path else {
        return;
    };
    let stored = Stored {
        agents: inner
            .agents
            .iter()
            .map(|(agent, entry)| {
                (
                    agent.clone(),
                    StoredEntry {
                        last_epoch_ms: entry.last_epoch_ms,
                        state: entry.state.clone(),
                        source: entry.source.clone(),
                        pid: entry.pid,
                        pid_since_ms: entry.pid_since_ms,
                    },
                )
            })
            .collect(),
    };
    let Ok(text) = serde_json::to_string(&stored) else {
        return;
    };
    let _ = config::atomic_write(path, &text, None);
}

fn epoch_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_millis() as u64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 信号源名字由上报方给：一个每次运行换一个名字的脚本不该让这张表无界增长，
    /// 也不该让它每 5 秒重写一份越来越大的文件（issue #16）。
    #[test]
    fn the_agent_table_is_capped() {
        let receipts = Receipts::in_memory();
        for index in 0..(MAX_RECEIPTS + 10) {
            receipts.record(&format!("agent-{index}"), "custom", "working", None);
        }
        assert_eq!(receipts.view().len(), MAX_RECEIPTS);
    }

    /// 临时目录。单测**绝不能**写真实的 `~/.signalhub`（那里是开发者自己的数据）。
    struct TempDir(PathBuf);

    impl TempDir {
        fn new() -> Self {
            let mut path = std::env::temp_dir();
            path.push(format!(
                "signalhub-receipts-test-{}-{:?}",
                std::process::id(),
                std::thread::current().id()
            ));
            let _ = std::fs::remove_dir_all(&path);
            std::fs::create_dir_all(&path).unwrap();
            Self(path)
        }

        fn file(&self, name: &str) -> PathBuf {
            self.0.join(name)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn in_memory() -> Receipts {
        Receipts::with_path(None)
    }

    #[test]
    fn nothing_is_recorded_before_any_report() {
        assert!(in_memory().view().is_empty(), "没报过就该是空的，而不是一堆 0");
    }

    #[test]
    fn a_report_sets_the_time_state_and_count() {
        let receipts = in_memory();
        receipts.record("opencode", "agent", "working", None);
        receipts.record("opencode", "agent", "done", None);

        let view = receipts.view();
        assert_eq!(view.len(), 1);
        assert_eq!(view[0].agent, "opencode");
        assert_eq!(view[0].state, "done", "记的该是最后一次报的状态");
        assert_eq!(view[0].count, 2, "两次上报算两次");
        assert_eq!(view[0].source, "agent", "声明的那一类也要记下来");
        assert!(view[0].last_epoch_ms > 0, "时刻要填上");
    }

    /// 同一个名字先后声明成不同类别时**以最近那次为准**：这张表回答的是「它现在是
    /// 什么」，不是「它曾经是什么」。
    #[test]
    fn the_source_is_the_last_one_declared() {
        let receipts = in_memory();
        receipts.record("watch-build", "custom", "working", None);
        receipts.record("watch-build", "system", "working", None);

        assert_eq!(receipts.view()[0].source, "system");
    }

    /// **老文件没有 `source` 这个字段**（它是后加的），读回来该是空串 —— 空串在
    /// 界面上落到「自定义」，正是「没声明」该有的待遇，而不是让整个文件读不出来。
    #[test]
    fn an_old_file_without_a_source_still_loads() {
        let dir = TempDir::new();
        let path = dir.file("receipts.json");
        std::fs::write(
            &path,
            r#"{"agents":{"my-script":{"last_epoch_ms":1700000000000,"state":"working"}}}"#,
        )
        .unwrap();

        let view = Receipts::with_path(Some(path)).view();
        assert_eq!(view.len(), 1);
        assert_eq!(view[0].agent, "my-script");
        assert_eq!(view[0].source, "");
    }

    /// 没有名字的上报不记 —— `agent` 是可选字段，不写就是「没有信号源」。
    /// 空白字符也算没有：写进去会得到一个看不见名字的行。
    #[test]
    fn nameless_reports_are_ignored() {
        let receipts = in_memory();
        receipts.record("", "custom", "working", None);
        receipts.record("   ", "custom", "working", None);
        assert!(receipts.view().is_empty());
    }

    /// 跨重启**只**保留「最近一次是什么时候、报的什么」；次数从 0 重新数。
    #[test]
    fn the_last_report_survives_a_restart_but_the_count_does_not() {
        let dir = TempDir::new();
        let path = dir.file("receipts.json");

        {
            let receipts = Receipts::with_path(Some(path.clone()));
            receipts.record("claude-code", "agent", "permission", None);
            // 落盘是节流的，第一次记就会写（`saved` 从构造时起算，已过 5 秒是不可能的，
            // 所以这里显式催一次）
            save(
                &receipts.inner.lock().unwrap(),
                Some(path.as_path()),
            );
        }

        let reloaded = Receipts::with_path(Some(path));
        let view = reloaded.view();
        assert_eq!(view.len(), 1, "重启后该还记得有个信号源报过");
        assert_eq!(view[0].agent, "claude-code");
        assert_eq!(view[0].state, "permission");
        assert_eq!(view[0].source, "agent", "类别也要跨重启");
        assert!(view[0].last_epoch_ms > 0);
        assert_eq!(view[0].count, 0, "次数只算本次运行");
    }

    /// 文件被改坏 / 只有半截时**当作没记过**，而不是让应用起不来。
    #[test]
    fn a_corrupt_file_is_treated_as_empty() {
        let dir = TempDir::new();
        let path = dir.file("receipts.json");
        std::fs::write(&path, "{ 这不是 json").unwrap();

        assert!(Receipts::with_path(Some(path)).view().is_empty());
    }

    /// 落盘是节流的：紧挨着的第二次上报不写盘（否则一个跑得欢的智能体会让这个小
    /// 文件每秒被写好几次）。这里断言的是「节流真的在起作用」，不是具体时间。
    #[test]
    fn saving_is_throttled() {
        let dir = TempDir::new();
        let path = dir.file("receipts.json");
        let receipts = Receipts::with_path(Some(path.clone()));

        // 构造时 `saved` 就是此刻，所以第一条也会被节流掉 —— 这正是要的行为：
        // 刚启动时不需要立刻写盘。
        receipts.record("one", "custom", "working", None);
        assert!(
            !path.exists(),
            "刚记下的第一条不该立刻落盘（节流从构造时刻起算）"
        );
    }

    /// 进程号连同「第一次看到它」的时刻都要跨重启留下来。
    ///
    /// 这是接入页那句「它现在跑着的那个进程是在写入之前起的」的唯一依据：应用重启
    /// 之后仍要能判，否则用户一改设置、重启一下 app，那句话就永远不出现了。
    #[test]
    fn the_pid_and_its_first_sighting_survive_a_restart() {
        let dir = TempDir::new();
        let path = dir.file("receipts.json");

        let first = {
            let receipts = Receipts::with_path(Some(path.clone()));
            receipts.record("claude-code", "agent", "working", Some(4242));
            save(&receipts.inner.lock().unwrap(), Some(path.as_path()));
            receipts.view()[0].pid_since_ms
        };
        assert!(first > 0, "第一次看到这个 pid 的时刻要填上");

        let reloaded = Receipts::with_path(Some(path));
        let view = reloaded.view();
        assert_eq!(view[0].pid, 4242, "进程号要跨重启");
        assert_eq!(view[0].pid_since_ms, first, "起算时刻也要跨重启");
    }

    /// **换了 pid 就是智能体重开过**：起算时刻要重置成此刻，而不是留着上一个进程的。
    ///
    /// 这条是那个判据不冤枉人的关键 —— 用户按提示重开之后，新进程的起算时刻必须晚于
    /// 写入时刻，那句「读不到新配置」才会自己消失。
    #[test]
    fn a_new_pid_restarts_the_clock() {
        let receipts = in_memory();
        receipts.record("claude-code", "agent", "working", Some(1));
        let before = receipts.view()[0].pid_since_ms;
        std::thread::sleep(Duration::from_millis(3));
        receipts.record("claude-code", "agent", "working", Some(2));

        let view = receipts.view();
        assert_eq!(view[0].pid, 2);
        assert!(
            view[0].pid_since_ms > before,
            "新进程要重新起算，否则重开之后还在劝人重开"
        );
    }

    /// 带不上 pid 的上报**不能清掉**已经记下的那个：同一次运行里 HTTP 上报和 hook
    /// 上报会交替出现，一清就再也判不出「那个进程是接入之前起的」了。
    #[test]
    fn a_pidless_report_keeps_the_known_pid() {
        let receipts = in_memory();
        receipts.record("claude-code", "agent", "working", Some(777));
        let since = receipts.view()[0].pid_since_ms;
        receipts.record("claude-code", "custom", "done", None);

        let view = receipts.view();
        assert_eq!(view[0].pid, 777, "不带 pid 的那条不该把它抹掉");
        assert_eq!(view[0].pid_since_ms, since, "起算时刻也不该被改写");
    }

    /// `0` 在 `Report::pid` 里等于「没有」：别把它当成一个真的 pid 记下来，否则
    /// 界面上会出现「pid 0」这种一句话都不成立的提示。
    #[test]
    fn pid_zero_is_treated_as_unknown() {
        let receipts = in_memory();
        receipts.record("claude-code", "agent", "working", Some(0));

        let view = receipts.view();
        assert_eq!(view[0].pid, 0);
        assert_eq!(view[0].pid_since_ms, 0);
    }
}
