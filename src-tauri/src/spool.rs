//! 事件降级通道：app 没在跑的时候，上报先攒在盘上，等它起来再补。
//!
//! 为什么需要它：hook 上报是「一次 HTTP，失败就记一行日志」，而 app 没在运行时
//! （重启电脑、退出 app、刚装还没启动）**所有事件静默丢失** —— hook 在后台跑，
//! 用户根本不会发现灯少了什么。`docs/api.md` §5 此前一直写着这条「还没做」。
//!
//! 这个文件是**共享**的：写它的是 CLI（`bin/signalhub.rs`，hook 连不上时），
//! 读它的是 app（`server.rs`，启动时重放一遍）。所以它只依赖 `config` 这一个
//! CLI 也会 `#[path]` 带上的模块。
//!
//! 三条硬性约束：
//!
//! 1. **写入失败绝不能影响 hook。** 磁盘满、权限不对、文件被删 —— 一律吞掉。
//!    hook 是用来监控别人的，自己不能变成故障点。
//! 2. **有界。** hook 是每次工具调用都跑一遍的，没有上限的话，一次「app 忘了开」
//!    的周末就能堆出几百 MB，第二天一起来就要解析它。满了**从最老的丢**。
//!    丢的时候**同一会话只留最新一条**：重放要的是「每个会话最后落在哪个状态」，
//!    中间的 `working → done` 序列重演一遍没有任何意义，只会把位置吃掉 ——
//!    真出问题时表现是「一个安静的会话被高频会话的历史挤掉了」。
//! 3. **一行一条自足的 JSON**（JSONL）。写入者是多个并发的 hook 进程，追加一条
//!    独立的行不需要锁；坏行跳过即可。
//!
//! **它不保证零丢失**：上限就是上限，丢了会回传条数让调用方写进 `hooks.log`
//! （issue #38 —— 原来的提示只说「已存下」，让用户以为断线期间的事件全在）。

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::config;

/// 攒下的最大字节数。超过就从最老的开始丢。
pub const MAX_BYTES: usize = 256 * 1024;

/// 攒下的最大条数。同上。
///
/// 200 条的分量：正常使用下这个文件**平时是空的**（app 在跑，什么都不攒），
/// 它只在「app 没开」时积累。200 条足够覆盖一次退出期间的完整活动，又小到
/// 启动时重放一遍毫无感觉。
pub const MAX_LINES: usize = 200;

/// 小于这个字节数就不必整理。
///
/// 一条记录**最短**也有 40 多字节（`{"at_ms":0,"op":{"kind":"clear","session":""}}`），
/// 所以 4 KiB 里最多 90 来行、也远不到 256 KiB —— 两个上限都不可能越界。
/// 这是热路径上唯一的一次 `metadata()`（只读元数据，不读内容），换来的是
/// 「app 正常在跑、文件是空的」这个最常见的情况下一点都不读盘。
const TRIM_BELOW: u64 = 4 * 1024;

/// 攒下来的一条。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Spooled {
    /// 事件**真的发生**的时刻（Unix 毫秒）。重放要靠它算「还剩多久」。
    ///
    /// 不存 `Instant`（不可序列化、也不跨进程），也不存给人看的文本
    /// （重放还要解析回来）。
    pub at_ms: u64,

    pub op: SpoolOp,
}

/// 一条事件的**意图**。
///
/// 存意图而不是 HTTP 的 `method` + `path`：重放要按它决定走哪条 ingest 路径，
/// 而重新解析一遍我们自己拼出来的 URL（还得从 `/sessions/{id}` 里把 id 抠回来）
/// 只是把「我知道这是什么」绕一圈再说一遍。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum SpoolOp {
    /// 等价于 `POST /v1/state`；`body` 是那次请求体**原样**存下的一份。
    ///
    /// 存请求体而不是解析成 `Report`：CLI 按设计**不校验状态名**（权威定义在
    /// 服务端，见 `bin/signalhub.rs` 顶部约束 3），它连 `Report` 的形状都不该知道。
    Report { body: Value },

    /// 等价于 `DELETE /v1/sessions/{session}`。
    Clear { session: String },
}

impl Spooled {
    /// 记下刚刚发生的一件事。
    pub fn now(op: SpoolOp) -> Self {
        Self { at_ms: now_ms(), op }
    }
}

/// 当前 Unix 毫秒。
pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_millis() as u64)
        .unwrap_or(0)
}

/// spool 文件：`~/.signalhub/spool.jsonl`。
pub fn path() -> Option<PathBuf> {
    config::data_dir().ok().map(|dir| dir.join("spool.jsonl"))
}

/// 追加一条，返回**这条追加为了腾位置丢掉了多少条更早的记录**。
///
/// 返回值只用来写日志（约束 1：调用方没有别的反应方式）。但它必须存在 ——
/// 不留痕的丢弃正是 issue #38 的抱怨：日志里 250 条都写着「已存下」，
/// 而盘上只留了最后 200 条。
pub fn append(record: &Spooled) -> usize {
    let Some(path) = path() else { return 0 };
    let Ok(line) = serde_json::to_string(record) else { return 0 };
    // 单条就超上限：存它进去等于把别人全挤掉，不如直接放弃这一条
    if line.len() > MAX_BYTES {
        return 0;
    }
    if write_line(&path, &line).is_err() {
        return 0;
    }
    trim(&path).unwrap_or(0)
}

fn write_line(path: &Path, line: &str) -> std::io::Result<()> {
    // 「一行 + 换行」**一次写完**：并发的 hook 进程各自 append 时，只有单次写
    // 才是原子的（两次写会让两条记录交错成一堆坏行）。
    let mut buf = String::with_capacity(line.len() + 1);
    buf.push_str(line);
    buf.push('\n');
    let mut file = fs::OpenOptions::new().create(true).append(true).open(path)?;
    file.write_all(buf.as_bytes())
}

/// 超过任一上限就从**最老的**开始丢，同一会话只留最新一条。返回丢掉了几条。
///
/// 「最老的先丢」不是随手定的：留下来的必须是最新的那一段活动，因为重放时
/// 「三小时前在干嘛」本来就会被 TTL 判过期丢掉 —— 保它等于白占位置。
///
/// **同一会话只留最新一条**是 0.6.14 加的（issue #38）。原来的做法是纯 FIFO，
/// 于是「一个跑了 50 次工具的会话」能把 200 个位置吃掉四分之一，而它重放时
/// 只需要最后那一条状态；真被挤掉的却是旁边那个只报过一次、但用户正在等的会话。
/// 去重之后，200 个位置大致等于「200 个会话各自的最新状态」。
fn trim(path: &Path) -> std::io::Result<usize> {
    if fs::metadata(path)?.len() <= TRIM_BELOW {
        return Ok(0);
    }
    let raw = fs::read_to_string(path)?;
    let lines: Vec<&str> = raw.lines().collect();
    if lines.len() <= MAX_LINES && raw.len() <= MAX_BYTES {
        return Ok(0);
    }

    // 从尾部往前留，两个上限一起满足
    let mut keep: Vec<&str> = Vec::new();
    let mut bytes = 0usize;
    // 已经从尾部见过的会话。**不看行内容，只看 `session`** —— 中间状态（working
    // 到 done 之间的每一条）重放时都会被后面的覆盖，留着它们只是占位置。
    // 坏行解析不出 session（`None`），照常按位置留 —— 丢不丢由读的时候的
    // `read_all` 决定，这里不替它做决定。
    let mut seen: std::collections::HashSet<String> = std::collections::HashSet::new();
    for line in lines.iter().rev() {
        if let Some(session) = session_of(line)
            && !seen.insert(session)
        {
            continue;
        }
        let cost = line.len() + 1;
        if keep.len() == MAX_LINES || bytes + cost > MAX_BYTES {
            break;
        }
        bytes += cost;
        keep.push(line);
    }
    keep.reverse();

    let mut out = keep.join("\n");
    if !out.is_empty() {
        out.push('\n');
    }
    let dropped = lines.len().saturating_sub(keep.len());
    // 截断重写。此刻可能有另一个 hook 也在写这个文件 —— 那种交错最多丢一两条
    // 记录，而「丢掉最老的那些」本来就是这一步在做的事（红线是不许无界，
    // 不是不许丢；真一条都不能丢的话，这个文件就不该有上限）。
    fs::write(path, out)?;
    Ok(dropped)
}

/// 一条记录属于哪个会话。解析不出来就是 `None`（坏行、或将来新增的 op 种类）。
///
/// 只读 `op` 那一段，不反序列化成 [`Spooled`]：调用方在热路径上（每次工具调用
/// 都可能走到），而整条反序列化要带上 `body` 里几十 KB 的工具输入 ——
/// `serde_json::from_str::<Value>` 一样要建那棵树，所以这里省下的是类型校验，
/// 但至少不必把 `SpoolOp` 的形状再对一遍。
fn session_of(line: &str) -> Option<String> {
    let value: serde_json::Value = serde_json::from_str(line).ok()?;
    let op = value.get("op")?;
    match op.get("kind")?.as_str()? {
        "clear" => op.get("session")?.as_str().map(str::to_string),
        // `Report` 的 body 就是那次 POST 的请求体原样，会话在顶层
        "report" => op.get("body")?.get("session")?.as_str().map(str::to_string),
        _ => None,
    }
}

/// 读回全部记录，顺便报告坏行的条数。
///
/// **坏行跳过**：文件可能被手改过、被磁盘满截断、或两个进程交错写花（见上）。
/// 一条坏行不该让后面所有记录都读不出来。
pub fn read_all(path: &Path) -> (Vec<Spooled>, usize) {
    let Ok(raw) = fs::read_to_string(path) else {
        return (Vec::new(), 0);
    };
    let mut records = Vec::new();
    let mut bad = 0;
    for line in raw.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        match serde_json::from_str::<Spooled>(line) {
            Ok(record) => records.push(record),
            Err(_) => bad += 1,
        }
    }
    (records, bad)
}

/// 重放完把文件删掉。
///
/// 删失败不算错（下次启动会再重放一遍）。**代价要说清**：状态上报不是严格幂等的
/// —— 同一会话的旧状态重放一遍，可能把已经前进的状态倒回去。所以这里只在
/// `remove_file` 真的失败时才会发生，而那种情况（权限、只读磁盘）本来就少见。
pub fn remove(path: &Path) {
    let _ = fs::remove_file(path);
}

// ---- 单测用的入口 ----------------------------------------------------------
//
// 放在模块级（而不是 `mod tests` 里）是为了让 `server.rs` 的重放用例也能用：
// 那边要往一个**临时文件**里写记录，绝不能碰用户真实的 `~/.signalhub/spool.jsonl`。

/// 每个用例一个独立目录的临时文件名。
#[cfg(test)]
pub(crate) fn temp_path(name: &str) -> PathBuf {
    use std::sync::atomic::{AtomicU32, Ordering};
    static COUNTER: AtomicU32 = AtomicU32::new(0);

    let dir = std::env::temp_dir().join(format!(
        "signalhub-spool-{}-{}",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::SeqCst)
    ));
    fs::create_dir_all(&dir).unwrap();
    dir.join(name)
}

/// 写进指定路径的版本（`append` 写的是真实路径）。测试和单测助手用。
#[cfg(test)]
pub(crate) fn append_at(path: &Path, record: &Spooled) {
    let line = serde_json::to_string(record).unwrap();
    write_line(path, &line).unwrap();
    let _ = trim(path).unwrap();
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn report(state: &str) -> Spooled {
        Spooled {
            at_ms: 1_000,
            op: SpoolOp::Report { body: json!({ "state": state }) },
        }
    }

    #[test]
    fn appends_one_json_object_per_line() {
        let path = temp_path("spool.jsonl");
        append_at(&path, &report("working"));
        append_at(&path, &Spooled::now(SpoolOp::Clear { session: "a".into() }));

        let raw = fs::read_to_string(&path).unwrap();
        assert_eq!(raw.lines().count(), 2, "一条一行");
        let (records, bad) = read_all(&path);
        assert_eq!(bad, 0);
        assert_eq!(records.len(), 2);
        match &records[0].op {
            SpoolOp::Report { body } => assert_eq!(body["state"], "working"),
            other => panic!("第一条应该是上报，实际是 {other:?}"),
        }
        match &records[1].op {
            SpoolOp::Clear { session } => assert_eq!(session, "a"),
            other => panic!("第二条应该是清除，实际是 {other:?}"),
        }
    }

    /// 超过**条数**上限时丢最老的。
    #[test]
    fn drops_the_oldest_when_too_many_lines() {
        let path = temp_path("spool.jsonl");
        for index in 0..(MAX_LINES + 10) {
            append_at(&path, &Spooled { at_ms: index as u64, op: SpoolOp::Clear { session: format!("s{index}") } });
        }

        let (records, bad) = read_all(&path);
        assert_eq!(bad, 0);
        assert_eq!(records.len(), MAX_LINES, "留下的正好是上限条");
        // 第一条是第 10 条 —— 前 10 条（最老的）被丢掉了
        match &records[0].op {
            SpoolOp::Clear { session } => assert_eq!(session, "s10"),
            other => panic!("实际是 {other:?}"),
        }
        match &records[MAX_LINES - 1].op {
            SpoolOp::Clear { session } => assert_eq!(session, &format!("s{}", MAX_LINES + 9)),
            other => panic!("实际是 {other:?}"),
        }
    }

    /// 超过**字节数**上限时也丢最老的（大消息按字节算，不能只看条数）。
    #[test]
    fn drops_the_oldest_when_too_many_bytes() {
        let path = temp_path("spool.jsonl");
        // 每条 ~8 KiB，40 条就是 320 KiB —— 越过 256 KiB
        let filler = "x".repeat(8 * 1024);
        for index in 0..40 {
            append_at(
                &path,
                &Spooled {
                    at_ms: index as u64,
                    op: SpoolOp::Report { body: json!({ "state": "working", "message": filler }) },
                },
            );
        }

        let raw_len = fs::metadata(&path).unwrap().len() as usize;
        assert!(raw_len <= MAX_BYTES, "字节数要压回上限内，实际 {raw_len}");
        let (records, bad) = read_all(&path);
        assert_eq!(bad, 0);
        assert!(records.len() < 40, "总得丢掉几条，实际留下 {}", records.len());
        assert_eq!(records.last().map(|r| r.at_ms), Some(39), "最新的那条一定在");
        assert_eq!(
            records.first().map(|r| r.at_ms),
            Some(40 - records.len() as u64),
            "丢的必须是最老的那几条，留下的连着"
        );
    }

    /// 坏行跳过，不拖累好行 —— 文件会被手改、会被截断、会被交错写花。
    #[test]
    fn skips_bad_lines_without_losing_the_good_ones() {
        let path = temp_path("spool.jsonl");
        fs::write(
            &path,
            "{\"at_ms\":1,\"op\":{\"kind\":\"clear\",\"session\":\"a\"}}\n\
             这不是 JSON\n\
             {\"at_ms\":2,\"op\":{\"kind\":\"nonsense\"}}\n\
             \n\
             {\"at_ms\":3,\"op\":{\"kind\":\"clear\",\"session\":\"b\"}}\n",
        )
        .unwrap();

        let (records, bad) = read_all(&path);
        assert_eq!(records.len(), 2, "两条好的都要读出来");
        assert_eq!(bad, 2, "坏行（非 JSON / 不认识的 kind）各记一条");
    }

    /// 整理一步不该动到还没到上限的文件（别把正常的追加也搞成重写）。
    #[test]
    fn trim_is_a_noop_below_the_caps() {
        let path = temp_path("spool.jsonl");
        for index in 0..5 {
            append_at(&path, &Spooled { at_ms: index, op: SpoolOp::Clear { session: format!("s{index}") } });
        }
        let before = fs::read_to_string(&path).unwrap();
        assert_eq!(trim(&path).unwrap(), 0, "没到上限就一条都不该丢");
        assert_eq!(fs::read_to_string(&path).unwrap(), before);
    }

    /// **同一会话只留最新一条**（issue #38）。
    ///
    /// 原来的纯 FIFO 里，一个跑了上百次工具的会话能把位置吃光，而它重放时只
    /// 需要最后那一条状态；被挤掉的却是旁边那个只报过一次、用户正在等的会话。
    /// 这条测试盯的就是「沉默的那个还在不在」。
    ///
    /// 直接测 `trim`：去重是**整理时**的动作（没满的 spool 谁也不挤谁，
    /// 没必要为了去重每分钟重写一遍文件），所以构造一份越界的文件、整理一次，
    /// 看的才是它该做的事。
    #[test]
    fn trim_keeps_one_record_per_session_so_a_quiet_one_survives() {
        let path = temp_path("spool.jsonl");
        let report = |at_ms: u64, session: &str, state: &str| Spooled {
            at_ms,
            op: SpoolOp::Report {
                body: json!({ "state": state, "session": session, "message": "step" }),
            },
        };

        // 250 行：最老的那条是 quiet（用户正在等它批准），其余全是 chatty 的历史
        let mut raw = String::new();
        raw.push_str(&serde_json::to_string(&report(0, "quiet", "permission")).unwrap());
        raw.push('\n');
        for index in 1..250 {
            raw.push_str(&serde_json::to_string(&report(index, "chatty", "working")).unwrap());
            raw.push('\n');
        }
        fs::write(&path, &raw).unwrap();

        let dropped = trim(&path).unwrap();
        assert!(dropped > 200, "越界 50 条，加上去重丢的，实际丢了 {dropped}");

        let (records, bad) = read_all(&path);
        assert_eq!(bad, 0);
        assert!(
            records.iter().any(|r| matches!(&r.op,
                SpoolOp::Report { body } if body["session"] == "quiet")),
            "最老的那个安静会话必须还在，否则灯上直接少一个人"
        );
        let chatty = records
            .iter()
            .filter(|r| matches!(&r.op, SpoolOp::Report { body } if body["session"] == "chatty"))
            .count();
        assert_eq!(chatty, 1, "同一会话的中间状态不该占位置，实际 {chatty} 条");
        assert_eq!(records.len(), 2, "两个会话各一条");
    }

    /// **丢了多少条要能说出来**（issue #38：日志里 250 条都写着「已存下」）。
    #[test]
    fn append_reports_how_many_records_it_evicted() {
        let path = temp_path("spool.jsonl");
        // 用一个会话刷满，每一次都是不同会话，保证不会被去重合并掉
        for index in 0..MAX_LINES {
            append_at(
                &path,
                &Spooled { at_ms: index as u64, op: SpoolOp::Clear { session: format!("s{index}") } },
            );
        }
        // 直接调 write+trim，模拟真实 `append` 的返回值路径
        let extra = Spooled { at_ms: 9999, op: SpoolOp::Clear { session: "overflow".into() } };
        let line = serde_json::to_string(&extra).unwrap();
        write_line(&path, &line).unwrap();
        assert_eq!(trim(&path).unwrap(), 1, "越界一条就丢一条，且要报出来");
    }
}
