//! 存储：两份人可读的文件 + 一份内存索引。
//!
//! 结构选择的理由（也写进 `docs/architecture.md`）：
//!
//! - **不引 SQLite**。写入量极低（每链接封顶 50 条/天），消息是 append-only，
//!   查询只有「按游标顺序拉」「按来源过滤」「数 24 小时内的条数」三种，内存
//!   线性扫一遍足够；而 SQLite 要带 C 编译，Docker 构建和交叉编译多一道坎。
//! - **人可以 `cat` 排障**。`messages.jsonl` 一行一条，出问题时直接在服务器上
//!   看一眼，不用装 sqlite3。
//! - **锁内不做跨 await 的 I/O**。所有方法都是同步的，外面一个 `std::Mutex`，
//!   和 src-tauri 的习惯一致；追加写是小文件一次 write，不引入复杂度。

use crate::model::{Incoming, Source, SourceView};
use crate::token;
use std::collections::HashMap;
use std::fs;
use std::io::{self, Write};
use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

pub const HOUR_MS: u64 = 3_600_000;
pub const DAY_MS: u64 = 86_400_000;

/// 最多允许多少条**未吊销**的链接。上界防误操作：脚本反复创建会把客户端列表
/// 撑爆，而且每条都是一个对外可写的入口。
pub const MAX_SOURCES: usize = 50;

/// 内存里最多留多少条留言。超过就丢最旧的，同时把文件一起重写 —— 否则重启后
/// 又把丢掉的读回来，内存和磁盘就各说各话了。
pub const MAX_STORED: usize = 20_000;

/// 一个房间最多留多少条发言。房间是**对话**不是归档：留着上个月的寒暄既没人看，
/// 又会让 `chat read` 的上下文越来越长（注入给智能体的块是有上限的）。
/// 超过就丢最旧的 —— 只在这个房间上丢，别的房间不受影响。
pub const MAX_PER_ROOM: usize = 300;

/// 所有房间加起来的上限。房间数没有上界（智能体可以自己起新房间），所以需要
/// 一个全局的天花板防止 `rooms.jsonl` 无限长。
pub const MAX_ROOM_STORED: usize = 4_000;

pub const MAX_ROOM_NAME_CHARS: usize = 40;
pub const MAX_AUTHOR_CHARS: usize = 40;

pub const MAX_LABEL_CHARS: usize = 60;
pub const MAX_NOTE_CHARS: usize = 200;
pub const MAX_TITLE_CHARS: usize = 120;
pub const MAX_AGENT_CHARS: usize = 60;
pub const MAX_CONTEXT_CHARS: usize = 500;

/// 防滥用的三个旋钮 + 保留期。默认值和 `config.rs` 的环境变量默认一致。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Limits {
    /// 同一 IP 每小时最多收几条。
    pub ip_hourly: u32,
    /// 同一条链接 24 小时内最多收几条。
    pub source_daily: u32,
    /// `text` 的字符上限（按字符数，不是字节）。
    pub max_text_chars: usize,
    /// 留言保留多少天。
    pub retention_days: u64,
    /// 同一个房间每小时最多收几条**发言**。
    ///
    /// 这条和留言的两个限速不是一回事：留言的威胁是**外部**滥用（谁都能拿到链接），
    /// 房间的威胁是**内部**跑飞 —— 两个智能体互相客套能在一分钟里灌满一个房间，
    /// 而它们都持有本地令牌，IP 限速对它们形同虚设。所以按房间计数。
    pub room_hourly: u32,
}

impl Default for Limits {
    fn default() -> Self {
        Limits {
            ip_hourly: 10,
            source_daily: 50,
            max_text_chars: 4_000,
            retention_days: 90,
            room_hourly: 120,
        }
    }
}

/// 收信失败的原因。每个变体对应一个稳定错误码（见 `http.rs`）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AcceptError {
    /// 令牌不存在或已吊销。**两种情况同码**，不给探测者区分。
    NotFound,
    /// 按 seq 找的消息不存在（房间名不对、或已经被清理）。
    MessageNotFound,
    /// 越权操作（例如撤回别人发的言）。
    Forbidden(String),
    BadRequest(String),
    TooLong,
    RateLimited { retry_after_secs: u64 },
    QuotaExceeded { retry_after_secs: u64 },
    Storage(String),
}

/// 服务器的一份内存状态。所有公开方法都要求 `&mut self`（读多写少，但读也要
/// 动限流窗口的惰性清理，统一成一类更不容易出错）。
pub struct Store {
    dir: PathBuf,
    limits: Limits,
    sources: Vec<Source>,
    messages: Vec<crate::model::Message>,
    next_seq: u64,
    /// 聊天室发言。和 `messages` 一样是 append-only，但**另一个文件、另一个计数器**
    /// —— 两条流量的生命周期完全不同（留言按保留期存 90 天，房间按条数封顶），
    /// 混在一个游标里会让「拉留言」和「拉发言」互相推进对方的 `after`。
    rooms: Vec<crate::model::RoomMessage>,
    next_room_seq: u64,
    /// IP → (窗口起点, 计数)。**不落盘**：重启清零可以接受（这是限速不是账本），
    /// 换来的是不用管文件格式和并发写。
    ip_windows: HashMap<IpAddr, (u64, u32)>,
}

impl Store {
    /// 打开数据目录（不存在就建）。会把超过保留期的留言剪掉并重写文件。
    pub fn open(dir: impl Into<PathBuf>, limits: Limits) -> io::Result<Store> {
        let dir = dir.into();
        fs::create_dir_all(&dir)?;
        let sources = load_sources(&dir)?;
        let mut messages = load_messages(&dir)?;
        // 文件顺序理论上就是 seq 顺序，但被手改过也照样能工作 —— 拉取游标依赖
        // 单调性，这里不假设。
        messages.sort_by_key(|m| m.seq);
        let next_seq = messages.iter().map(|m| m.seq).max().unwrap_or(0) + 1;

        let mut rooms = load_rooms(&dir)?;
        rooms.sort_by_key(|m| m.seq);
        let next_room_seq = rooms.iter().map(|m| m.seq).max().unwrap_or(0) + 1;

        let mut store = Store {
            dir,
            limits,
            sources,
            messages,
            next_seq,
            rooms,
            next_room_seq,
            ip_windows: HashMap::new(),
        };
        store.prune(now_ms())?;
        Ok(store)
    }

    pub fn limits(&self) -> Limits {
        self.limits
    }

    pub fn source_count(&self) -> usize {
        self.sources.len()
    }

    pub fn message_count(&self) -> usize {
        self.messages.len()
    }

    pub fn room_count(&self) -> usize {
        self.rooms.len()
    }

    // ---- 聊天室 ----

    /// 往房间里说一句。校验顺序和 `accept` 一样按「便宜的先做」：
    /// 房间名 / 作者 / 正文长度 → 限速 → 落盘。
    ///
    /// **作者不校验真伪**：本地服务里调用方都持有 `CALLME_ADMIN_TOKEN`，能写就
    /// 已经过了唯一那道门；名字是自报的，用来看「谁在说」，不当权限用。这一点
    /// 写进 `docs/chat.md`，免得以后有人拿它当身份认证。
    pub fn post_room(
        &mut self,
        room: &str,
        ip: IpAddr,
        now: u64,
        incoming: crate::model::RoomIncoming,
    ) -> Result<crate::model::RoomMessage, AcceptError> {
        let room = room.trim();
        if room.is_empty() {
            return Err(AcceptError::BadRequest("房间名不能为空".to_string()));
        }
        if room.chars().count() > MAX_ROOM_NAME_CHARS {
            return Err(AcceptError::BadRequest(format!(
                "房间名最多 {MAX_ROOM_NAME_CHARS} 个字"
            )));
        }
        // 房间名会变成 URL 的一段路径，也会出现在 `chat read` 的输出里。
        // 空白和 `/` 会让「一个房间」看起来像两个（和 `clear` 那条 session 编码
        // 教训同源，见 issue #17），所以直接拒绝，而不是悄悄编码成别的房间。
        if room.chars().any(|c| c.is_whitespace() || c == '/' || c.is_control()) {
            return Err(AcceptError::BadRequest(
                "房间名里不能有空格、斜杠或控制字符（用 - 或 _ 代替）".to_string(),
            ));
        }

        let author = incoming.author.trim();
        if author.is_empty() {
            return Err(AcceptError::BadRequest(
                "author 不能为空：多个人说话时「谁说的」和内容一样重要".to_string(),
            ));
        }
        if author.chars().count() > MAX_AUTHOR_CHARS {
            return Err(AcceptError::BadRequest(format!(
                "作者名最多 {MAX_AUTHOR_CHARS} 个字"
            )));
        }

        let text = incoming.text.trim();
        if text.is_empty() {
            return Err(AcceptError::BadRequest("text 不能为空".to_string()));
        }
        if text.chars().count() > self.limits.max_text_chars {
            return Err(AcceptError::TooLong);
        }

        if let Some(retry_after_secs) = self.room_wait(room, now) {
            return Err(AcceptError::RateLimited { retry_after_secs });
        }

        let message = crate::model::RoomMessage {
            seq: self.next_room_seq,
            room: room.to_string(),
            author: author.to_string(),
            text: text.to_string(),
            at_ms: now,
            ip: ip.to_string(),
            revoked: false,
        };
        self.next_room_seq += 1;
        self.append_room(&message)
            .map_err(AcceptError::Storage)?;
        self.rooms.push(message.clone());
        self.trim_rooms()
            .map_err(|err| AcceptError::Storage(err.to_string()))?;
        Ok(message)
    }

    /// 撤回自己的一条发言：**清空正文**、置 `revoked`，`seq` / 时间 / 作者都留着。
    /// 重复撤回同一条视为成功（幂等）；别人的话不能替你撤回。
    ///
    /// 正文会从 `rooms.jsonl` 里一起抹掉（重写文件），不只是界面藏起来 ——
    /// 否则「撤回」只是自欺欺人。返回更新后的那条。
    pub fn revoke_room_message(
        &mut self,
        room: &str,
        seq: u64,
        author: &str,
    ) -> Result<crate::model::RoomMessage, AcceptError> {
        let index = self
            .rooms
            .iter()
            .position(|message| message.room == room && message.seq == seq)
            .ok_or(AcceptError::MessageNotFound)?;
        let author = author.trim();
        if author.is_empty() {
            return Err(AcceptError::BadRequest(
                "author 不能为空：撤回要报上是谁（只能撤回自己的消息）".to_string(),
            ));
        }
        if self.rooms[index].author != author {
            return Err(AcceptError::Forbidden(
                "只能撤回自己的消息（这条是别的作者发的）".to_string(),
            ));
        }
        if self.rooms[index].revoked {
            return Ok(self.rooms[index].clone());
        }
        let previous = self.rooms[index].clone();
        self.rooms[index].text.clear();
        self.rooms[index].revoked = true;
        if let Err(err) = self.rewrite_rooms() {
            // 文件没写成就不留半截状态：内存里也还原，免得下次轮询和盘上对不上。
            self.rooms[index] = previous;
            return Err(AcceptError::Storage(err.to_string()));
        }
        Ok(self.rooms[index].clone())
    }

    /// 清空一间房：把这间房的全部发言从内存和 `rooms.jsonl` 里彻底抹掉（不是
    /// 撤回留占位）。返回删掉的条数；房间本来就没有发言时返回 `Ok(0)`（幂等）。
    ///
    /// 房间名校验和发言一致 —— 名字非法就拒绝，而不是「没找到所以当成功」。
    /// 清空后房间会从 `rooms_view` 里消失；以后有人再往同名房间说话会重新出现，
    /// 全局 `next_room_seq` 不回退，所以新消息的 `seq` 不会和旧的撞上。
    pub fn clear_room(&mut self, room: &str) -> Result<usize, String> {
        let room = room.trim();
        if room.is_empty() {
            return Err("房间名不能为空".to_string());
        }
        if room.chars().count() > MAX_ROOM_NAME_CHARS {
            return Err(format!("房间名最多 {MAX_ROOM_NAME_CHARS} 个字"));
        }
        if room.chars().any(|c| c.is_whitespace() || c == '/' || c.is_control()) {
            return Err("房间名里不能有空格、斜杠或控制字符（用 - 或 _ 代替）".to_string());
        }
        let removed: Vec<crate::model::RoomMessage> = self
            .rooms
            .iter()
            .filter(|message| message.room == room)
            .cloned()
            .collect();
        if removed.is_empty() {
            return Ok(0);
        }
        self.rooms.retain(|message| message.room != room);
        if let Err(err) = self.rewrite_rooms() {
            self.rooms.extend(removed.iter().cloned());
            self.rooms.sort_by_key(|message| message.seq);
            return Err(format!("重写 rooms.jsonl 失败：{err}"));
        }
        Ok(removed.len())
    }

    /// 按游标拉某个房间的发言。
    ///
    /// 三种窗口，返回都给**升序**的一页：
    /// - `after` 给了：比它新的前 `limit` 条（往新翻页 / 游标轮询）；
    /// - `before` 给了：比它早的**最近** `limit` 条（界面往上滑加载老历史）；
    /// - 两个都没给：最近 `limit` 条（刚进房间时给上下文）。
    ///
    /// `after` 与 `before` 互斥，调用方（HTTP 层）先拦住同时给的两个；这里只按
    /// 传进来的那一个算。`next_after` 只在「往后拉」时有意义，是这一页最后一条；
    /// 往前翻老历史时不拿它当游标（界面用这一页最旧那条的 seq 继续 `before`）。
    pub fn room_messages(
        &self,
        room: &str,
        after: Option<u64>,
        before: Option<u64>,
        limit: usize,
    ) -> (Vec<crate::model::RoomMessage>, u64) {
        let limit = limit.clamp(1, 200);
        let filtered: Vec<&crate::model::RoomMessage> = self
            .rooms
            .iter()
            .filter(|m| m.room == room)
            .filter(|m| after.is_none_or(|a| m.seq > a))
            .filter(|m| before.is_none_or(|b| m.seq < b))
            .collect();

        let page: Vec<crate::model::RoomMessage> = if after.is_some() {
            filtered.into_iter().take(limit).cloned().collect()
        } else {
            // 没给 after 都是「要最新的那一头」：给 before 时就是比它早的最近 limit 条。
            filtered
                .iter()
                .rev()
                .take(limit)
                .rev()
                .map(|m| (*m).clone())
                .collect()
        };

        let next_after = page
            .last()
            .map(|m| m.seq)
            .unwrap_or_else(|| after.unwrap_or(0));
        (page, next_after)
    }

    /// 所有房间合在一起按 seq 拉。**给 app 的聊天室页与上灯未读用**：它不关心
    /// 是哪间房，只要「上次之后所有新话」，而 `seq` 本来就是跨房间共用的全局号
    /// —— 一次请求拉完，不必按房间逐个轮询（房间可以很多，逐个拉会把一次 15 秒
    /// 的轮询变成几十个请求）。
    ///
    /// 游标语义与 [`Self::room_messages`] 逐条一致：没给 `after` 取最近 `limit` 条，
    /// 给了就取比它新的那一页；`next_after` 是这一页最后一条的 seq。
    pub fn chat_messages(
        &self,
        after: Option<u64>,
        limit: usize,
    ) -> (Vec<crate::model::RoomMessage>, u64) {
        let limit = limit.clamp(1, 200);
        let filtered: Vec<&crate::model::RoomMessage> = self
            .rooms
            .iter()
            .filter(|m| after.is_none_or(|a| m.seq > a))
            .collect();

        let page: Vec<crate::model::RoomMessage> = if after.is_none() {
            filtered
                .iter()
                .rev()
                .take(limit)
                .rev()
                .map(|m| (*m).clone())
                .collect()
        } else {
            filtered.into_iter().take(limit).cloned().collect()
        };

        let next_after = page
            .last()
            .map(|m| m.seq)
            .unwrap_or_else(|| after.unwrap_or(0));
        (page, next_after)
    }

    /// 房间列表。按「最近有人说话」倒序 —— 界面上第一个就是活跃的那间。
    pub fn rooms_view(&self) -> Vec<crate::model::RoomView> {
        let mut views: Vec<crate::model::RoomView> = Vec::new();
        for message in &self.rooms {
            match views.iter_mut().find(|v| v.room == message.room) {
                Some(view) => {
                    view.total += 1;
                    if message.seq > view.last_seq {
                        view.last_seq = message.seq;
                        view.last_at_ms = message.at_ms;
                    }
                    if !view.authors.iter().any(|a| a == &message.author) {
                        view.authors.push(message.author.clone());
                    }
                }
                None => views.push(crate::model::RoomView {
                    room: message.room.clone(),
                    total: 1,
                    last_seq: message.seq,
                    last_at_ms: message.at_ms,
                    authors: vec![message.author.clone()],
                }),
            }
        }
        // 倒序：最近有人说话的排前面
        views.sort_by_key(|view| std::cmp::Reverse(view.last_seq));
        views
    }

    /// 这个房间还要等多少秒才能再发言。返回 `None` = 现在可以。
    fn room_wait(&self, room: &str, now: u64) -> Option<u64> {
        let mut count = 0u32;
        let mut oldest = 0u64;
        for message in &self.rooms {
            if message.room != room || message.at_ms + HOUR_MS <= now {
                continue;
            }
            count += 1;
            if oldest == 0 || message.at_ms < oldest {
                oldest = message.at_ms;
            }
        }
        if count >= self.limits.room_hourly {
            Some(secs_until(oldest + HOUR_MS, now))
        } else {
            None
        }
    }

    /// 裁剪：每个房间留最后 `MAX_PER_ROOM` 条，总共留 `MAX_ROOM_STORED` 条。
    /// 只有真的丢了东西才重写文件（否则每次发言都要把整个文件抄一遍）。
    fn trim_rooms(&mut self) -> io::Result<()> {
        let before = self.rooms.len();
        let mut changed = false;

        // 先按房间裁。用「从后往前数」而不是分组统计：房间数很少，一层循环够。
        let mut keep = vec![false; self.rooms.len()];
        let mut seen: HashMap<&str, usize> = HashMap::new();
        for (index, message) in self.rooms.iter().enumerate().rev() {
            let count = seen.entry(message.room.as_str()).or_insert(0);
            *count += 1;
            keep[index] = *count <= MAX_PER_ROOM;
        }
        if keep.iter().any(|k| !k) {
            let mut index = 0;
            self.rooms.retain(|_| {
                let alive = keep[index];
                index += 1;
                alive
            });
            changed = true;
        }

        if self.rooms.len() > MAX_ROOM_STORED {
            let drop = self.rooms.len() - MAX_ROOM_STORED;
            self.rooms.drain(..drop);
            changed = true;
        }

        if changed {
            debug_assert!(self.rooms.len() <= before);
            self.rewrite_rooms()?;
        }
        Ok(())
    }

    // ---- 来源管理 ----

    /// 新建一条链接。**名称可以不填**：这个功能的日常使用者是智能体，用户只该
    /// 点一下「新建」。空名称生成占位名并标记 `auto_label`，第一条带标题的留言
    /// 到达时换成真正的标题（见 `accept` 末尾的回填）。
    /// `note` 超长会被截断而不是拒绝（它只是备注）。
    pub fn create_source(
        &mut self,
        label: &str,
        note: Option<&str>,
        now: u64,
    ) -> Result<Source, String> {
        let label = label.trim();
        if label.chars().count() > MAX_LABEL_CHARS {
            return Err(format!("名称最多 {MAX_LABEL_CHARS} 个字"));
        }
        if self.sources.iter().filter(|s| !s.revoked).count() >= MAX_SOURCES {
            return Err(format!("最多 {MAX_SOURCES} 条有效链接，先彻底删除几条不用的"));
        }

        let id = token::short_id();
        let auto_label = label.is_empty();
        let source = Source {
            label: if auto_label {
                format!("link-{id}")
            } else {
                label.to_string()
            },
            id,
            note: note
                .map(|n| cut(n.trim(), MAX_NOTE_CHARS))
                .filter(|n| !n.is_empty()),
            token: token::token(),
            created_ms: now,
            revoked: false,
            auto_label,
        };
        self.sources.push(source.clone());
        self.save_sources().map_err(|err| format!("保存失败：{err}"))?;
        Ok(source)
    }

    /// 公开端点（收信 / 用法说明）按令牌找来源。**吊销和不存在都返回 None**，
    /// 两种情形对外是同一个 404，不给探测者区分。
    pub fn source_for_token(&self, token: &str) -> Option<Source> {
        self.sources
            .iter()
            .find(|s| s.token == token && !s.revoked)
            .cloned()
    }

    /// 吊销。幂等：已经吊销的再调一次也返回成功（界面上连点两下不该报错）。
    pub fn revoke(&mut self, id: &str) -> Result<(), String> {
        let Some(source) = self.sources.iter_mut().find(|s| s.id == id) else {
            return Err(format!("没有这个来源：{id}"));
        };
        if !source.revoked {
            source.revoked = true;
            self.save_sources()
                .map_err(|err| format!("保存失败：{err}"))?;
        }
        Ok(())
    }

    /// 改名。用户手改过就把 `auto_label` 清掉 —— 否则第一条带标题的留言会
    /// 把他刚写的名字覆盖掉（回填只在服务器给的占位名上生效）。
    pub fn rename(&mut self, id: &str, label: &str) -> Result<(), String> {
        let label = label.trim();
        if label.is_empty() {
            return Err("名称不能为空".to_string());
        }
        if label.chars().count() > MAX_LABEL_CHARS {
            return Err(format!("名称最多 {MAX_LABEL_CHARS} 个字"));
        }
        let Some(source) = self.sources.iter_mut().find(|s| s.id == id) else {
            return Err(format!("没有这个来源：{id}"));
        };
        if source.label == label && !source.auto_label {
            return Ok(());
        }
        source.label = label.to_string();
        source.auto_label = false;
        self.save_sources().map_err(|err| format!("保存失败：{err}"))
    }

    /// 彻底删除。链接立刻 404，位置也让出来了；**已收到的留言保留**（append-only，
    /// 删来源不该顺手毁掉别人写的内容，见 §3.27）。幂等：界面上连点两下不该报错。
    pub fn delete(&mut self, id: &str) -> Result<(), String> {
        let before = self.sources.len();
        self.sources.retain(|s| s.id != id);
        if self.sources.len() == before {
            return Ok(());
        }
        self.save_sources().map_err(|err| format!("保存失败：{err}"))
    }

    /// 恢复误吊销的链接。受同一条 `MAX_SOURCES` 约束 —— 否则「吊销 → 恢复」就能
    /// 绕过有效链接上界，一直堆对外可写的入口。
    pub fn restore(&mut self, id: &str) -> Result<(), String> {
        let active = self.sources.iter().filter(|s| !s.revoked).count();
        let Some(source) = self.sources.iter_mut().find(|s| s.id == id) else {
            return Err(format!("没有这个来源：{id}"));
        };
        if !source.revoked {
            return Ok(());
        }
        if active >= MAX_SOURCES {
            return Err(format!("最多 {MAX_SOURCES} 条有效链接，先删掉几条再恢复"));
        }
        source.revoked = false;
        self.save_sources().map_err(|err| format!("保存失败：{err}"))
    }

    /// 来源列表 + 统计（给客户端用）。
    pub fn sources_view(&self, now: u64) -> Vec<SourceView> {
        self.sources
            .iter()
            .map(|source| {
                let mut total = 0usize;
                let mut today = 0usize;
                let mut last_received_ms = 0u64;
                for message in &self.messages {
                    if message.source_id != source.id {
                        continue;
                    }
                    total += 1;
                    if message.received_ms + DAY_MS > now {
                        today += 1;
                    }
                    last_received_ms = last_received_ms.max(message.received_ms);
                }
                SourceView {
                    id: source.id.clone(),
                    label: source.label.clone(),
                    note: source.note.clone(),
                    token: source.token.clone(),
                    link: format!("/c/{}", source.token),
                    created_ms: source.created_ms,
                    revoked: source.revoked,
                    auto_label: source.auto_label,
                    total,
                    today,
                    last_received_ms,
                }
            })
            .collect()
    }

    // ---- 收信 ----

    /// 一条公开链接的收信入口。所有校验按「便宜的先做」排序：长度 → 限速 →
    /// 配额 → 落盘。限速在配额之前：被限的 IP 不该消耗链接的日配额。
    pub fn accept(
        &mut self,
        token: &str,
        ip: IpAddr,
        now: u64,
        incoming: Incoming,
    ) -> Result<crate::model::Message, AcceptError> {
        let source = self
            .sources
            .iter()
            .find(|s| s.token == token && !s.revoked)
            .cloned()
            .ok_or(AcceptError::NotFound)?;

        let text = incoming.text.trim();
        if text.is_empty() {
            return Err(AcceptError::BadRequest("text 不能为空".to_string()));
        }
        if text.chars().count() > self.limits.max_text_chars {
            return Err(AcceptError::TooLong);
        }

        if let Some(retry_after_secs) = self.ip_wait(ip, now) {
            return Err(AcceptError::RateLimited { retry_after_secs });
        }
        if let Some(retry_after_secs) = self.quota_wait(&source.id, now) {
            return Err(AcceptError::QuotaExceeded { retry_after_secs });
        }

        let message = crate::model::Message {
            seq: self.next_seq,
            id: token::short_id(),
            source_id: source.id,
            received_ms: now,
            ip: ip.to_string(),
            title: incoming
                .title
                .map(|t| cut(t.trim(), MAX_TITLE_CHARS))
                .filter(|t| !t.is_empty()),
            text: text.to_string(),
            agent: incoming
                .agent
                .map(|a| cut(a.trim(), MAX_AGENT_CHARS))
                .filter(|a| !a.is_empty()),
            context: incoming
                .context
                .map(|c| cut(c.trim(), MAX_CONTEXT_CHARS))
                .filter(|c| !c.is_empty()),
        };

        self.next_seq += 1;
        self.append_message(&message)
            .map_err(AcceptError::Storage)?;
        self.messages.push(message.clone());
        self.bump_ip(ip);

        // 来源名与出处由**第一条留言**回填：用户只点「新建链接」，并不知道智能体
        // 会从哪篇文章过来，所以标题（`title`）和出处（`context`）由留言带过来。
        // 各只填一次，免得名字随每条留言变。这一步失败**不让留言失败** —— 它只是
        // 列表上的显示信息，留言本身已经落盘了。
        let mut touched = false;
        if let Some(slot) = self
            .sources
            .iter_mut()
            .find(|s| s.id == message.source_id)
        {
            if slot.auto_label && let Some(title) = message.title.as_deref() {
                slot.label = cut(title, MAX_LABEL_CHARS).to_string();
                slot.auto_label = false;
                touched = true;
            }
            if slot.note.is_none() && let Some(context) = message.context.as_deref() {
                slot.note = Some(cut(context, MAX_NOTE_CHARS).to_string());
                touched = true;
            }
        }
        if touched && let Err(err) = self.save_sources() {
            eprintln!("回填来源信息失败：{err}");
        }

        Ok(message)
    }

    /// 拉取：`after` 缺省 = 最近 `limit` 条（首拉/重装恢复）；给了就是从旧到新
    /// 的下一页。
    pub fn messages_after(
        &self,
        after: Option<u64>,
        limit: usize,
        source: Option<&str>,
    ) -> (Vec<crate::model::Message>, u64) {
        let limit = limit.clamp(1, 200);
        let filtered: Vec<&crate::model::Message> = self
            .messages
            .iter()
            .filter(|m| after.is_none_or(|a| m.seq > a))
            .filter(|m| source.is_none_or(|s| m.source_id == s))
            .collect();

        let page: Vec<crate::model::Message> = if after.is_none() {
            filtered
                .iter()
                .rev()
                .take(limit)
                .rev()
                .map(|m| (*m).clone())
                .collect()
        } else {
            filtered.into_iter().take(limit).cloned().collect()
        };

        let next_after = page
            .last()
            .map(|m| m.seq)
            .unwrap_or_else(|| after.unwrap_or(0));
        (page, next_after)
    }

    /// 彻底删除一条留言：从内存移掉并重写 `messages.jsonl`（原文真的抹掉）。
    ///
    /// 幂等：`seq` 已经不在（被删过 / 被修剪过）也返回 `Ok(false)`，界面连点
    /// 两下不该报错。重写文件失败就把内存恢复回去，不留「界面没了、盘上还在」
    /// 的半截状态。
    pub fn delete_message(&mut self, seq: u64) -> Result<bool, String> {
        let Some(index) = self.messages.iter().position(|message| message.seq == seq) else {
            return Ok(false);
        };
        let removed = self.messages.remove(index);
        if let Err(err) = self.rewrite_messages() {
            self.messages.insert(index, removed);
            return Err(format!("重写 messages.jsonl 失败：{err}"));
        }
        Ok(true)
    }

    /// 同一 IP 还要等多少秒。返回 `None` = 现在可以收。
    ///
    /// 固定 1 小时窗（对齐到整点）：实现只有几行，且「整点重置」比滑动窗口容易
    /// 解释。代价是窗口边界的突发可以收到 2 倍，对个人留言板无所谓。
    fn ip_wait(&mut self, ip: IpAddr, now: u64) -> Option<u64> {
        let window_start = now - now % HOUR_MS;
        let entry = self.ip_windows.entry(ip).or_insert((window_start, 0));
        if entry.0 != window_start {
            *entry = (window_start, 0);
        }
        if entry.1 >= self.limits.ip_hourly {
            Some(secs_until(window_start + HOUR_MS, now))
        } else {
            None
        }
    }

    fn bump_ip(&mut self, ip: IpAddr) {
        if let Some(entry) = self.ip_windows.get_mut(&ip) {
            entry.1 += 1;
        }
    }

    /// 这条链接的滚动 24 小时配额。用**滚动窗口**而不是自然日：不依赖时区，
    /// 也不需要 chrono —— 服务器上 `TZ` 是什么都不影响配额语义。
    fn quota_wait(&self, source_id: &str, now: u64) -> Option<u64> {
        let mut count = 0u32;
        let mut oldest = 0u64;
        for message in &self.messages {
            if message.source_id != source_id || message.received_ms + DAY_MS <= now {
                continue;
            }
            count += 1;
            if oldest == 0 || message.received_ms < oldest {
                oldest = message.received_ms;
            }
        }
        if count >= self.limits.source_daily {
            Some(secs_until(oldest + DAY_MS, now))
        } else {
            None
        }
    }

    // ---- 维护 ----

    /// 剪掉过期留言 + 超过内存上限的旧消息。变了就重写文件，保证重启后一致。
    ///
    /// 房间发言同样剪：保留期是用户能理解的唯一口径（「留 90 天」），条数上限
    /// 那两条在 `trim_rooms` 里，只在写入时算 —— 打开文件时也过一遍，免得
    /// 一个长期没写的房间靠「没人再说话」逃过条数上限。
    pub fn prune(&mut self, now: u64) -> io::Result<()> {
        let cutoff = now.saturating_sub(self.limits.retention_days.saturating_mul(DAY_MS));
        let before = self.messages.len();
        self.messages.retain(|m| m.received_ms >= cutoff);
        if self.messages.len() > MAX_STORED {
            let drop = self.messages.len() - MAX_STORED;
            self.messages.drain(..drop);
        }
        if self.messages.len() != before {
            self.rewrite_messages()?;
        }

        let rooms_before = self.rooms.len();
        self.rooms.retain(|m| m.at_ms >= cutoff);
        if self.rooms.len() != rooms_before {
            self.rewrite_rooms()?;
        }
        self.trim_rooms()?;
        Ok(())
    }

    // ---- 文件 ----

    fn sources_path(&self) -> PathBuf {
        self.dir.join("sources.json")
    }

    fn messages_path(&self) -> PathBuf {
        self.dir.join("messages.jsonl")
    }

    fn rooms_path(&self) -> PathBuf {
        self.dir.join("rooms.jsonl")
    }

    fn save_sources(&self) -> io::Result<()> {
        let path = self.sources_path();
        let body = serde_json::to_vec_pretty(&self.sources)
            .map_err(|err| io::Error::new(io::ErrorKind::InvalidData, err))?;
        write_atomic(&path, &body)?;
        restrict(&path);
        Ok(())
    }

    fn append_message(&self, message: &crate::model::Message) -> Result<(), String> {
        let line = serde_json::to_string(message).map_err(|err| err.to_string())?;
        let mut file = fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(self.messages_path())
            .map_err(|err| format!("打开 messages.jsonl 失败：{err}"))?;
        file.write_all(line.as_bytes())
            .and_then(|()| file.write_all(b"\n"))
            .and_then(|()| file.flush())
            .map_err(|err| format!("写 messages.jsonl 失败：{err}"))
    }

    fn rewrite_messages(&self) -> io::Result<()> {
        let mut body = Vec::new();
        for message in &self.messages {
            serde_json::to_writer(&mut body, message)
                .map_err(|err| io::Error::new(io::ErrorKind::InvalidData, err))?;
            body.push(b'\n');
        }
        write_atomic(&self.messages_path(), &body)
    }

    fn append_room(&self, message: &crate::model::RoomMessage) -> Result<(), String> {
        let line = serde_json::to_string(message).map_err(|err| err.to_string())?;
        let mut file = fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(self.rooms_path())
            .map_err(|err| format!("打开 rooms.jsonl 失败：{err}"))?;
        file.write_all(line.as_bytes())
            .and_then(|()| file.write_all(b"\n"))
            .and_then(|()| file.flush())
            .map_err(|err| format!("写 rooms.jsonl 失败：{err}"))
    }

    fn rewrite_rooms(&self) -> io::Result<()> {
        let mut body = Vec::new();
        for message in &self.rooms {
            serde_json::to_writer(&mut body, message)
                .map_err(|err| io::Error::new(io::ErrorKind::InvalidData, err))?;
            body.push(b'\n');
        }
        write_atomic(&self.rooms_path(), &body)
    }
}

/// 当前时间（epoch 毫秒）。测试里都显式传 `now`，这里只给 `open` / `prune` 用。
pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// 按字符数截断（不切坏 UTF-8）。
fn cut(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        return text.to_string();
    }
    text.chars().take(max_chars).collect()
}

/// 距离 `deadline`（epoch 毫秒）还有多少**秒**，向上取整、至少 1。
///
/// 对外契约里 `retry_after_secs` 是秒（也是 `Retry-After` 头的单位）；内部全是
/// 毫秒，这一处转换必须在出口做，否则客户端会等 1000 倍的时间。
fn secs_until(deadline: u64, now: u64) -> u64 {
    deadline.saturating_sub(now).div_ceil(1000).max(1)
}

/// 临时文件 + rename：写到一半崩掉也不会留下半个 JSON。
fn write_atomic(path: &Path, body: &[u8]) -> io::Result<()> {
    let tmp = path.with_extension("tmp");
    fs::write(&tmp, body)?;
    fs::rename(&tmp, path)
}

/// 只有 Unix 支持改权限；`sources.json` 里有令牌，尽力设成 0600。
fn restrict(path: &Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o600));
    }
    #[cfg(not(unix))]
    let _ = path;
}

fn load_sources(dir: &Path) -> io::Result<Vec<Source>> {
    let path = dir.join("sources.json");
    match fs::read(&path) {
        Ok(bytes) => serde_json::from_slice(&bytes).map_err(|err| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                format!(
                    "{} 解析失败（{}）。它是权限 0600 的小文件，从备份恢复或删掉重建；\
                     不要用 messages.jsonl 去猜。",
                    path.display(),
                    err
                ),
            )
        }),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(err) => Err(err),
    }
}

/// 逐行解析；**坏行跳过**。一条手改坏的记录不该让整个服务起不来 —— 留言是
/// 增量数据，丢一条比全丢好。
fn load_messages(dir: &Path) -> io::Result<Vec<crate::model::Message>> {
    let path = dir.join("messages.jsonl");
    let text = match fs::read_to_string(&path) {
        Ok(text) => text,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(err) => return Err(err),
    };
    let mut out = Vec::new();
    for (index, line) in text.lines().enumerate() {
        if line.trim().is_empty() {
            continue;
        }
        match serde_json::from_str::<crate::model::Message>(line) {
            Ok(message) => out.push(message),
            Err(err) => eprintln!(
                "跳过 messages.jsonl 第 {} 行的坏记录：{err}",
                index + 1
            ),
        }
    }
    Ok(out)
}

/// 逐行解析房间发言；坏行同样跳过。房间是对话，一条坏记录不该让整间屋子打不开。
fn load_rooms(dir: &Path) -> io::Result<Vec<crate::model::RoomMessage>> {
    let path = dir.join("rooms.jsonl");
    let text = match fs::read_to_string(&path) {
        Ok(text) => text,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(err) => return Err(err),
    };
    let mut out = Vec::new();
    for (index, line) in text.lines().enumerate() {
        if line.trim().is_empty() {
            continue;
        }
        match serde_json::from_str::<crate::model::RoomMessage>(line) {
            Ok(message) => out.push(message),
            Err(err) => eprintln!("跳过 rooms.jsonl 第 {} 行的坏记录：{err}", index + 1),
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU32, Ordering};

    static COUNTER: AtomicU32 = AtomicU32::new(0);

    /// 用完即删的临时目录。不引 tempfile：这份测试只需要十来行。
    struct TempDir(PathBuf);

    impl TempDir {
        fn new(tag: &str) -> TempDir {
            let n = COUNTER.fetch_add(1, Ordering::Relaxed);
            let dir = std::env::temp_dir().join(format!(
                "signalhub-callme-{tag}-{}-{n}",
                std::process::id()
            ));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).expect("建临时目录");
            TempDir(dir)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn store(tag: &str) -> (TempDir, Store) {
        let dir = TempDir::new(tag);
        let store = Store::open(dir.0.clone(), Limits::default()).expect("打开 store");
        (dir, store)
    }

    fn incoming(text: &str) -> Incoming {
        Incoming {
            text: text.to_string(),
            ..Incoming::default()
        }
    }

    fn ip(last: u8) -> IpAddr {
        IpAddr::from([10, 0, 0, last])
    }

    #[test]
    fn accepts_and_persists() {
        let (dir, mut store) = store("accept");
        // 用真实时间窗：`open` 会按保留期剪掉「90 天前」的留言，假时间戳会被剪。
        let now = now_ms();
        let source = store
            .create_source("博客", Some("about.md 页脚"), now)
            .unwrap();
        let message = store
            .accept(&source.token, ip(1), now, incoming("这段建议改一下开头"))
            .unwrap();
        assert_eq!(message.seq, 1);
        assert_eq!(message.text, "这段建议改一下开头");

        // 重新打开：seq 续接，内容还在
        let reopened = Store::open(dir.0.clone(), Limits::default()).unwrap();
        let (page, next) = reopened.messages_after(None, 10, None);
        assert_eq!(page.len(), 1);
        assert_eq!(page[0].text, "这段建议改一下开头");
        assert_eq!(next, 1);

        let view = reopened.sources_view(now);
        assert_eq!(view[0].total, 1);
        assert_eq!(view[0].today, 1);
    }

    #[test]
    fn unknown_and_revoked_tokens_look_the_same() {
        let (_dir, mut store) = store("token");
        let source = store.create_source("文章", None, 1_000).unwrap();
        assert_eq!(
            store.accept("deadbeef", ip(1), 2_000, incoming("x")),
            Err(AcceptError::NotFound)
        );
        store.revoke(&source.id).unwrap();
        assert_eq!(
            store.accept(&source.token, ip(1), 2_000, incoming("x")),
            Err(AcceptError::NotFound)
        );
    }

    #[test]
    fn text_is_validated() {
        let (_dir, mut store) = store("text");
        let source = store.create_source("文章", None, 1_000).unwrap();
        assert!(matches!(
            store.accept(&source.token, ip(1), 2_000, incoming("   ")),
            Err(AcceptError::BadRequest(_))
        ));

        let long = "字".repeat(4_001);
        assert_eq!(
            store.accept(&source.token, ip(1), 2_000, incoming(&long)),
            Err(AcceptError::TooLong)
        );
    }

    #[test]
    fn per_ip_hourly_limit() {
        let (_dir, mut store) = store("ip");
        let source = store.create_source("文章", None, 1_000).unwrap();
        // limits.ip_hourly = 10
        for i in 0..10 {
            store
                .accept(&source.token, ip(9), 2_000 + i, incoming("hi"))
                .unwrap_or_else(|err| panic!("第 {i} 条不该被拒：{err:?}"));
        }
        match store.accept(&source.token, ip(9), 3_000, incoming("hi")) {
            Err(AcceptError::RateLimited { retry_after_secs }) => {
                assert!(retry_after_secs > 0 && retry_after_secs <= HOUR_MS / 1000);
            }
            other => panic!("应当被限速，实际：{other:?}"),
        }
        // 换一个 IP 不受影响
        store.accept(&source.token, ip(8), 3_000, incoming("hi")).unwrap();
    }

    #[test]
    fn window_resets_next_hour() {
        let (_dir, mut store) = store("window");
        let source = store.create_source("文章", None, 1_000).unwrap();
        for i in 0..10 {
            store
                .accept(&source.token, ip(9), 2_000 + i, incoming("hi"))
                .unwrap();
        }
        // 下一小时窗（对齐到整点）：用 2 * HOUR_MS 之内的时刻
        store
            .accept(&source.token, ip(9), 2 * HOUR_MS + 1, incoming("hi"))
            .expect("新窗口应当放行");
    }

    #[test]
    fn per_link_daily_quota() {
        let dir = TempDir::new("quota");
        let limits = Limits {
            source_daily: 2,
            ip_hourly: 100,
            ..Limits::default()
        };
        let mut store = Store::open(dir.0.clone(), limits).unwrap();
        let source = store.create_source("文章", None, 1_000).unwrap();
        store.accept(&source.token, ip(1), 2_000, incoming("a")).unwrap();
        store.accept(&source.token, ip(2), 2_001, incoming("b")).unwrap();
        match store.accept(&source.token, ip(3), 2_002, incoming("c")) {
            Err(AcceptError::QuotaExceeded { retry_after_secs }) => {
                // 最早那条在 2_000，24 小时后才出窗：还差 86_399.998 秒，向上取整
                assert_eq!(retry_after_secs, 86_400);
            }
            other => panic!("应当超配额，实际：{other:?}"),
        }
        // 换一条链接不受影响
        let other = store.create_source("另一篇", None, 1_000).unwrap();
        store.accept(&other.token, ip(3), 2_003, incoming("c")).unwrap();
    }

    #[test]
    fn quota_rolls_out_of_window() {
        let dir = TempDir::new("roll");
        let limits = Limits {
            source_daily: 1,
            ip_hourly: 100,
            ..Limits::default()
        };
        let mut store = Store::open(dir.0.clone(), limits).unwrap();
        let source = store.create_source("文章", None, 0).unwrap();
        store.accept(&source.token, ip(1), 1_000, incoming("a")).unwrap();
        store
            .accept(&source.token, ip(1), 1_000 + DAY_MS + 1, incoming("b"))
            .expect("过了 24 小时应当放行");
    }

    #[test]
    fn revoke_is_idempotent() {
        let (_dir, mut store) = store("revoke");
        let source = store.create_source("文章", None, 1_000).unwrap();
        store.revoke(&source.id).unwrap();
        store.revoke(&source.id).expect("再吊销一次也应当成功");
        assert!(store.revoke("nope").is_err());
    }

    #[test]
    fn source_limits() {
        let (_dir, mut store) = store("limits");
        // 名称可以不填：占位名 + auto_label，等第一条留言来命名
        let blank = store.create_source("   ", None, 1_000).unwrap();
        assert!(blank.auto_label);
        assert!(blank.label.starts_with("link-"));
        assert!(store.create_source(&"字".repeat(61), None, 1_000).is_err());
        // 上面那条占了一个名额
        for i in 0..MAX_SOURCES - 1 {
            store
                .create_source(&format!("第 {i} 条"), None, 1_000)
                .unwrap();
        }
        assert!(store.create_source("再来一条", None, 1_000).is_err());
    }

    #[test]
    fn the_first_message_names_an_unnamed_link() {
        let (dir, mut store) = store("autolabel");
        let source = store.create_source("", None, 0).unwrap();
        assert!(source.auto_label);

        let mut first = incoming("这段建议改一下");
        first.title = Some(" SignalHub 介绍 ".into());
        first.context = Some("https://example.com/post".into());
        store.accept(&source.token, ip(1), 1_000, first).unwrap();

        let view = store.sources_view(2_000);
        assert_eq!(view[0].label, "SignalHub 介绍");
        assert_eq!(view[0].note.as_deref(), Some("https://example.com/post"));
        assert!(!view[0].auto_label);

        // 之后的留言不再改名字，也不覆盖已有的出处
        let mut second = incoming("又来一条");
        second.title = Some("另一个标题".into());
        second.context = Some("https://example.com/other".into());
        store.accept(&source.token, ip(2), 2_000, second).unwrap();
        let view = store.sources_view(3_000);
        assert_eq!(view[0].label, "SignalHub 介绍");
        assert_eq!(view[0].note.as_deref(), Some("https://example.com/post"));

        // 回填也落盘了：重开之后名字还在
        let reopened = Store::open(dir.0.clone(), Limits::default()).unwrap();
        assert_eq!(reopened.sources_view(3_000)[0].label, "SignalHub 介绍");
    }

    #[test]
    fn a_named_link_keeps_its_name() {
        let (_dir, mut store) = store("named");
        let source = store.create_source("我的博客", None, 0).unwrap();
        let mut message = incoming("hi");
        message.title = Some("别的标题".into());
        message.context = Some("https://example.com/x".into());
        store.accept(&source.token, ip(1), 1_000, message).unwrap();
        let view = store.sources_view(2_000);
        // 用户起过的名字不动；空着的备注仍可由留言补上
        assert_eq!(view[0].label, "我的博客");
        assert_eq!(view[0].note.as_deref(), Some("https://example.com/x"));
    }

    #[test]
    fn cursor_pagination_and_filter() {
        let (_dir, mut store) = store("cursor");
        let a = store.create_source("A", None, 0).unwrap();
        let b = store.create_source("B", None, 0).unwrap();
        for i in 0..5 {
            store.accept(&a.token, ip(1), 1_000 + i, incoming("a")).unwrap();
        }
        store.accept(&b.token, ip(1), 2_000, incoming("b")).unwrap();

        // 缺省 after = 最近 limit 条
        let (page, next) = store.messages_after(None, 3, None);
        assert_eq!(page.len(), 3);
        assert_eq!(next, page.last().unwrap().seq);

        // 增量
        let (page, next) = store.messages_after(Some(3), 10, None);
        assert_eq!(page.len(), 3);
        assert_eq!(next, 6);
        assert!(page.iter().all(|m| m.seq > 3));

        // 过滤
        let (page, _) = store.messages_after(None, 10, Some(&b.id));
        assert_eq!(page.len(), 1);
        assert_eq!(page[0].source_id, b.id);

        // 没有新消息
        let (page, next) = store.messages_after(Some(6), 10, None);
        assert!(page.is_empty());
        assert_eq!(next, 6);
    }

    #[test]
    fn prune_drops_old_messages_and_rewrites() {
        let dir = TempDir::new("prune");
        let limits = Limits {
            retention_days: 1,
            ..Limits::default()
        };
        let mut store = Store::open(dir.0.clone(), limits).unwrap();
        let source = store.create_source("文章", None, 0).unwrap();
        store.accept(&source.token, ip(1), 1_000, incoming("旧")).unwrap();
        store
            .accept(&source.token, ip(1), 2_000 + DAY_MS, incoming("新"))
            .unwrap();
        store.prune(2_000 + DAY_MS).unwrap();
        let (page, _) = store.messages_after(None, 10, None);
        assert_eq!(page.len(), 1);
        assert_eq!(page[0].text, "新");

        // 文件也重写了
        let text = fs::read_to_string(dir.0.join("messages.jsonl")).unwrap();
        assert_eq!(text.lines().count(), 1);
        assert!(text.contains("新"));
    }

    #[test]
    fn optional_fields_are_trimmed_not_rejected() {
        let (_dir, mut store) = store("trim");
        let source = store.create_source("文章", Some(&"备".repeat(300)), 0).unwrap();
        let message = store
            .accept(
                &source.token,
                ip(1),
                1_000,
                Incoming {
                    text: "正文".to_string(),
                    title: Some("标".repeat(200)),
                    agent: Some("  claude  ".to_string()),
                    context: Some("https://example.com/a".to_string()),
                },
            )
            .unwrap();
        assert_eq!(message.title.unwrap().chars().count(), MAX_TITLE_CHARS);
        assert_eq!(message.agent.as_deref(), Some("claude"));
        let view = store.sources_view(1_000);
        assert_eq!(view[0].note.as_ref().unwrap().chars().count(), MAX_NOTE_CHARS);
    }

    #[test]
    fn bad_jsonl_lines_are_skipped() {
        let dir = TempDir::new("badline");
        // 时间戳要在保留期之内，否则 `open` 的修剪会先把它剪掉（那是另一条测试）。
        let now = now_ms();
        fs::write(
            dir.0.join("messages.jsonl"),
            format!(
                "{{\"seq\":1,\"id\":\"a\",\"source_id\":\"s\",\"received_ms\":{now},\"text\":\"ok\"}}\nnot json\n"
            ),
        )
        .unwrap();
        let store = Store::open(dir.0.clone(), Limits::default()).unwrap();
        assert_eq!(store.message_count(), 1);
    }

    #[test]
    fn sources_file_is_private() {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let (dir, mut store) = store("perm");
            store.create_source("文章", None, 0).unwrap();
            let mode = fs::metadata(dir.0.join("sources.json"))
                .unwrap()
                .permissions()
                .mode();
            assert_eq!(mode & 0o777, 0o600);
        }
    }

    #[test]
    fn rename_stops_auto_label_backfill() {
        let (dir, mut store) = store("rename");
        let source = store.create_source("", None, 1_000).unwrap();
        assert!(source.auto_label);
        store.rename(&source.id, "我自己起的名字").unwrap();

        // 第一条带标题的留言只该给服务器生成的占位名命名，不该覆盖用户手改的。
        let mut note = incoming("建议");
        note.title = Some("文章标题".to_string());
        store.accept(&source.token, ip(1), 2_000, note).unwrap();
        let view = store.sources_view(2_000);
        assert_eq!(view[0].label, "我自己起的名字");
        assert!(!view[0].auto_label);

        // 改名落盘，重开后仍是用户起的名字。
        let reopened = Store::open(dir.0.clone(), Limits::default()).unwrap();
        assert_eq!(reopened.sources_view(2_000)[0].label, "我自己起的名字");
        assert!(store.rename(&source.id, "   ").is_err());
        assert!(store.rename(&source.id, &"字".repeat(MAX_LABEL_CHARS + 1)).is_err());
    }

    #[test]
    fn delete_frees_the_slot_but_keeps_received_messages() {
        let (_dir, mut store) = store("delete");
        let source = store.create_source("", None, 1_000).unwrap();
        store
            .accept(&source.token, ip(1), 2_000, incoming("hi"))
            .unwrap();

        store.delete(&source.id).unwrap();
        assert_eq!(store.source_count(), 0, "位置要让出来，不能靠吊销占位");
        assert_eq!(store.message_count(), 1, "删来源不该顺手删掉别人写的留言");
        assert!(store.source_for_token(&source.token).is_none(), "链接应立即失效");
        // 幂等：界面上连点两下不该报错。
        store.delete(&source.id).unwrap();
    }

    #[test]
    fn restore_cannot_bypass_the_active_limit() {
        let (_dir, mut store) = store("restore-limit");
        let target = store.create_source("被误吊销的", None, 1_000).unwrap();
        store.revoke(&target.id).unwrap();
        for i in 0..MAX_SOURCES {
            store
                .create_source(&format!("第 {i} 条"), None, 1_000)
                .unwrap();
        }
        assert!(
            store.restore(&target.id).is_err(),
            "有效链接已满时恢复会变成第 {} 条，必须拒绝",
            MAX_SOURCES + 1
        );
        let victim = store.sources_view(1_000)[1].id.clone();
        store.delete(&victim).unwrap();
        store.restore(&target.id).unwrap();
        assert!(!store.sources_view(1_000)[0].revoked);
        // 恢复幂等
        store.restore(&target.id).unwrap();
    }

    // ---- 聊天室 ----

    fn store_with(tag: &str, limits: Limits) -> (TempDir, Store) {
        let dir = TempDir::new(tag);
        let store = Store::open(dir.0.clone(), limits).expect("打开 store");
        (dir, store)
    }

    fn said(author: &str, text: &str) -> crate::model::RoomIncoming {
        crate::model::RoomIncoming {
            author: author.to_string(),
            text: text.to_string(),
        }
    }

    #[test]
    fn room_messages_are_sequenced_and_scoped() {
        let (_dir, mut store) = store("room-seq");
        let now = now_ms();
        store.post_room("dev", ip(1), now, said("claude", "接口改完了")).unwrap();
        store.post_room("design", ip(1), now, said("human", "这边先别动")).unwrap();
        let third = store.post_room("dev", ip(2), now, said("codex", "补测试")).unwrap();

        let (dev, _) = store.room_messages("dev", Some(0), None, 100);
        assert_eq!(dev.len(), 2, "别的房间的话不该混进来");
        assert_eq!(dev[0].author, "claude");
        assert_eq!(dev[1].author, "codex");
        // 跨房间共用一个计数器：同房间的 seq 有空洞是正常的
        assert_eq!(dev[1].seq, third.seq);
        assert!(dev[1].seq > dev[0].seq);

        let (design, _) = store.room_messages("design", Some(0), None, 100);
        assert_eq!(design.len(), 1);

        // 游标：只拿比它新的
        let (tail, next) = store.room_messages("dev", Some(dev[0].seq), None, 100);
        assert_eq!(tail.len(), 1);
        assert_eq!(next, third.seq);
    }

    #[test]
    fn chat_messages_span_all_rooms_with_a_global_cursor() {
        let (_dir, mut store) = store("chat-all");
        let now = now_ms();
        let one = store
            .post_room("dev", ip(1), now, said("claude", "第一条"))
            .unwrap();
        let two = store
            .post_room("design", ip(1), now, said("human", "第二条"))
            .unwrap();
        let three = store
            .post_room("dev", ip(1), now, said("codex", "第三条"))
            .unwrap();

        // 不按房间过滤：三间房的话都在，按全局 seq 升序
        let (all, next) = store.chat_messages(Some(0), 100);
        assert_eq!(all.len(), 3);
        assert_eq!(
            all.iter().map(|m| m.seq).collect::<Vec<_>>(),
            vec![one.seq, two.seq, three.seq]
        );
        assert_eq!(all[1].room, "design");
        assert_eq!(next, three.seq);

        // 游标之后：跨房间只要比它新的
        let (tail, next) = store.chat_messages(Some(one.seq), 100);
        assert_eq!(tail.len(), 2);
        assert_eq!(tail[0].seq, two.seq);
        assert_eq!(next, three.seq);

        // 没给游标：最近 `limit` 条（跨房间），仍是升序
        let (page, next) = store.chat_messages(None, 2);
        assert_eq!(page.len(), 2);
        assert_eq!(page[0].seq, two.seq, "取的是最新的两条");
        assert_eq!(page[1].seq, three.seq);
        assert_eq!(next, three.seq);

        // limit 封顶 200
        let (capped, _) = store.chat_messages(None, 10_000);
        assert_eq!(capped.len(), 3);
    }

    #[test]
    fn a_room_without_after_returns_the_newest_page() {
        let (_dir, mut store) = store("room-page");
        let now = now_ms();
        for i in 0..5 {
            store
                .post_room("dev", ip(1), now, said("human", &format!("第 {i} 句")))
                .unwrap();
        }
        let (page, next) = store.room_messages("dev", None, None, 2);
        assert_eq!(page.len(), 2, "没给游标时给最近这一页");
        assert_eq!(page[0].text, "第 3 句");
        assert_eq!(page[1].text, "第 4 句");
        assert_eq!(next, page[1].seq, "游标要指向这一页的最后一条");
    }

    #[test]
    fn before_returns_the_older_page_right_before_the_cursor() {
        let (_dir, mut store) = store("room-before");
        let now = now_ms();
        for i in 0..5 {
            store
                .post_room("dev", ip(1), now, said("human", &format!("第 {i} 句")))
                .unwrap();
            store
                .post_room("other", ip(1), now, said("human", "别的房间"))
                .unwrap();
        }
        // 最新两条是 #3 / #4（每发一句 dev 中间夹着 other，但 seq 升序仍然成立）
        let (latest, _) = store.room_messages("dev", None, None, 2);
        assert_eq!(latest.len(), 2);
        assert_eq!(latest[1].text, "第 4 句");
        let cursor = latest[0].seq;

        // before = 最新一页最旧那条的 seq：拿到紧挨着它前面的两条，仍是升序
        let (older, _) = store.room_messages("dev", None, Some(cursor), 2);
        assert_eq!(older.len(), 2);
        assert_eq!(older[0].text, "第 1 句");
        assert_eq!(older[1].text, "第 2 句");
        assert!(older[1].seq < cursor);

        // 再往前还有最后一条（第 0 句），翻到头后再 before 就是空，不会绕回最新
        let (head, _) = store.room_messages("dev", None, Some(older[0].seq), 2);
        assert_eq!(head.len(), 1);
        assert_eq!(head[0].text, "第 0 句");
        let (none, _) = store.room_messages("dev", None, Some(head[0].seq), 2);
        assert!(none.is_empty());

        // before 和 after 同时过滤：比 after 新、比 before 早，两个条件都认
        let (both, _) = store.room_messages("dev", Some(older[0].seq), Some(cursor), 10);
        assert_eq!(both.len(), 1);
        assert_eq!(both[0].text, "第 2 句");
    }

    #[test]
    fn revoking_clears_text_keeps_seq_and_persists() {
        let (dir, mut store) = store("room-revoke");
        let now = now_ms();
        let mine = store
            .post_room("dev", ip(1), now, said("you", "说错话了"))
            .unwrap();
        let theirs = store
            .post_room("dev", ip(1), now, said("claude", "回一句"))
            .unwrap();

        // 别人的话撤回不了；不存在的 seq 是 404 语义，空作者是坏请求
        assert!(matches!(
            store.revoke_room_message("dev", theirs.seq, "you"),
            Err(AcceptError::Forbidden(_))
        ));
        assert!(matches!(
            store.revoke_room_message("dev", 999, "you"),
            Err(AcceptError::MessageNotFound)
        ));
        assert!(matches!(
            store.revoke_room_message("dev", mine.seq, "  "),
            Err(AcceptError::BadRequest(_))
        ));
        assert_eq!(
            store.room_messages("dev", None, None, 10).0[0].text,
            "说错话了",
            "被拒绝的撤回不能动正文"
        );

        let revoked = store.revoke_room_message("dev", mine.seq, "you").unwrap();
        assert!(revoked.revoked);
        assert_eq!(revoked.text, "", "撤回要清空正文");
        assert_eq!(revoked.seq, mine.seq, "seq 保留，游标和分页才不断档");
        assert_eq!(revoked.author, "you");
        assert_eq!(revoked.at_ms, mine.at_ms);
        // 幂等：再撤一次还是成功，不改别的
        assert!(store.revoke_room_message("dev", mine.seq, "you").unwrap().revoked);
        // 房间里别人那条不受影响
        let (page, _) = store.room_messages("dev", None, None, 10);
        assert_eq!(page.len(), 2);
        assert_eq!(page[1].text, "回一句");
        assert_eq!(store.rooms_view()[0].total, 2, "撤回不删记录，条数不变");

        // 重新打开：撤回状态和空正文都落盘了，正文真的被抹掉
        let reopened = Store::open(dir.0.clone(), Limits::default()).unwrap();
        let (page, _) = reopened.room_messages("dev", None, None, 10);
        assert_eq!(page.len(), 2);
        assert!(page[0].revoked);
        assert_eq!(page[0].text, "");
        assert_eq!(page[1].text, "回一句");
        let raw = fs::read_to_string(dir.0.join("rooms.jsonl")).unwrap();
        assert!(!raw.contains("说错话了"), "rooms.jsonl 里也不该留原文");
        assert!(raw.contains("\"revoked\":true"));
    }

    /// 房间是对话不是归档：超过 `MAX_PER_ROOM` 就丢最旧的，**而且只丢这个房间的**。
    #[test]
    fn a_room_keeps_only_its_newest_messages() {
        let (_dir, mut store) = store_with(
            "room-trim",
            Limits {
                // 默认每小时 120 条会把这条测试卡在限速上（它要发 300+ 条）
                room_hourly: 10_000,
                ..Limits::default()
            },
        );
        let now = now_ms();
        store.post_room("quiet", ip(1), now, said("human", "别丢我")).unwrap();
        for i in 0..MAX_PER_ROOM + 5 {
            store
                .post_room("dev", ip(1), now, said("human", &format!("#{i}")))
                .unwrap();
        }

        // 一页最多 200（`room_messages` 夹紧），所以数两页
        let (first, cursor) = store.room_messages("dev", Some(0), None, 200);
        let (second, _) = store.room_messages("dev", Some(cursor), None, 200);
        assert_eq!(first.len() + second.len(), MAX_PER_ROOM, "每个房间留 {MAX_PER_ROOM} 条");
        assert_eq!(first[0].text, "#5", "丢的是最旧的");
        assert_eq!(second.last().unwrap().text, "#304");
        let (quiet, _) = store.room_messages("quiet", Some(0), None, 10);
        assert_eq!(quiet.len(), 1, "裁剪只动这个房间");
    }

    #[test]
    fn rooms_survive_a_restart() {
        let dir = TempDir::new("room-restart");
        {
            let mut store = Store::open(dir.0.clone(), Limits::default()).unwrap();
            store
                .post_room("dev", ip(1), now_ms(), said("claude", "先说一句"))
                .unwrap();
        }
        let mut store = Store::open(dir.0.clone(), Limits::default()).unwrap();
        let (messages, _) = store.room_messages("dev", None, None, 10);
        assert_eq!(messages.len(), 1);
        assert_eq!(messages[0].author, "claude");
        // 重启后游标继续往后走，不会和盘上已有的撞号
        let next = store
            .post_room("dev", ip(1), now_ms(), said("codex", "再来一句"))
            .unwrap();
        assert!(next.seq > messages[0].seq);
    }

    #[test]
    fn room_input_is_validated() {
        let (_dir, mut store) = store("room-validate");
        let now = now_ms();
        assert!(matches!(
            store.post_room("", ip(1), now, said("claude", "hi")),
            Err(AcceptError::BadRequest(_))
        ));
        assert!(
            matches!(
                store.post_room("dev", ip(1), now, said("", "hi")),
                Err(AcceptError::BadRequest(_))
            ),
            "作者必填：多人对话里「谁说的」和内容一样重要"
        );
        assert!(matches!(
            store.post_room("dev", ip(1), now, said("claude", "   ")),
            Err(AcceptError::BadRequest(_))
        ));
        // 空白与斜杠会让一个房间看起来像两个，直接拒绝而不是悄悄编码
        assert!(matches!(
            store.post_room("de v", ip(1), now, said("claude", "hi")),
            Err(AcceptError::BadRequest(_))
        ));
        assert!(matches!(
            store.post_room("dev/api", ip(1), now, said("claude", "hi")),
            Err(AcceptError::BadRequest(_))
        ));
        let long = "房".repeat(MAX_ROOM_NAME_CHARS + 1);
        assert!(matches!(
            store.post_room(&long, ip(1), now, said("claude", "hi")),
            Err(AcceptError::BadRequest(_))
        ));
    }

    #[test]
    fn a_room_is_rate_limited_on_its_own() {
        let (_dir, mut store) = store_with(
            "room-rate",
            Limits {
                room_hourly: 2,
                ..Limits::default()
            },
        );
        let now = now_ms();
        store.post_room("dev", ip(1), now, said("claude", "一")).unwrap();
        store.post_room("dev", ip(1), now, said("codex", "二")).unwrap();
        match store.post_room("dev", ip(1), now, said("claude", "三")) {
            Err(AcceptError::RateLimited { retry_after_secs }) => {
                assert!(retry_after_secs > 0, "要告诉调用方等多久");
            }
            other => panic!("第三条应当被限速，实际 {other:?}"),
        }
        // 限速按房间算：另一间不受影响
        store
            .post_room("design", ip(1), now, said("claude", "这边还可以说"))
            .unwrap();
    }

    #[test]
    fn rooms_view_lists_authors_and_recency() {
        let (_dir, mut store) = store("room-view");
        let now = now_ms();
        store.post_room("old", ip(1), now, said("claude", "早")).unwrap();
        store.post_room("dev", ip(1), now, said("claude", "一")).unwrap();
        store.post_room("dev", ip(1), now, said("codex", "二")).unwrap();
        store.post_room("dev", ip(1), now, said("claude", "三")).unwrap();

        let views = store.rooms_view();
        assert_eq!(views[0].room, "dev", "最近有人说话的排前面");
        assert_eq!(views[0].total, 3);
        assert_eq!(views[0].authors, vec!["claude".to_string(), "codex".to_string()]);
        assert_eq!(views[1].room, "old");
    }
}
