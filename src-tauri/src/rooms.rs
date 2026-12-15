//! 聊天室（M2）：房间列表、线程读取、以及「只对 @you 计未读」。
//!
//! 和 `callme.rs` 同一套骨架（设置里的 Call Me 地址与令牌、同一个服务、同一份
//! 轮询节奏），但**状态完全分开**：房间发言是另一个文件（`rooms.jsonl`）、另一
//! 个游标（`chat_read.json`）。混在一起会让「读了一条留言」顺手把房间里的新话
//! 也标成已读。
//!
//! 三件事定在这里：
//!
//! 1. **拉取是一次请求，不是每个房间一次。** 服务端的 `seq` 跨房间全局单调，
//!    所以 `GET /v1/chat/messages?after=N` 一次就把所有房间的新话拿回来 ——
//!    房间可以很多，逐个拉会把一次 15 秒的轮询变成几十个请求。
//! 2. **上灯只认 `@you`。** 灯是状态不是消息中心：房间里别人互相说话是常态，
//!    每句都让灯长一格等于把「需要你看一眼」变成噪音。判据用的是和 CLI 取件
//!    同一份 `mention::mentions`。
//! 3. **已读游标按房间存、只前进。** `chat_read.json` 记 `room → last_read_seq`；
//!    打开一个房间读到哪就标到哪，和留言的「展开即已读」同一个语义。

use crate::config::CallMeConfig;
use crate::mention::mentions;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Instant;

/// 房间状态变化时广播给前端的事件名。前端字面量必须与之一致。
pub const ROOMS_EVENT: &str = "signalhub://rooms";

/// 房间里称呼人类的那个名字（`@you`）。**它同时是灯上未读的判据和提示词里的
/// 规矩**，两处必须一致 —— 改了这里要同步 `cli_text` 里的 `chat_prompt_rules`。
pub const HUMAN_HANDLE: &str = "you";

/// 内存里最多留多少条发言（跨房间合在一起）。和留言的 500 同一个数量级：
/// 只负责「最近能看到的」，更久远的回服务器按房间翻。
pub const MAX_CACHED: usize = 600;

/// 一次拉取多少条。服务端每页上限 200。
const PAGE: usize = 200;

/// 服务端返回的一条发言。`mentions_me` 是客户端按 `mention::mentions` 现算的
/// （服务端不存也不发这个字段），序列化给前端时直接带上，免得前端再实现一遍
/// 边界规则。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RoomMessage {
    pub seq: u64,
    pub room: String,
    pub author: String,
    pub text: String,
    pub at_ms: u64,
    /// 这一条有没有 @ 人类（`@you`）。
    pub mentions_me: bool,
}

/// `GET /v1/chat/rooms` 的一间房。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RoomView {
    pub room: String,
    pub total: usize,
    pub last_seq: u64,
    pub last_at_ms: u64,
    pub authors: Vec<String>,
}

/// 给界面的整份状态（`get_rooms` 的返回，也是事件的 payload）。
#[derive(Debug, Clone, Default, Serialize)]
pub struct RoomsState {
    /// 配置完整（Call Me 地址 + token 都有）。
    pub enabled: bool,
    /// 最近一次拉取成功没有。
    pub ok: bool,
    pub last_ok_ms: u64,
    pub latency_ms: u64,
    pub error: Option<String>,
    /// 按 `last_seq` 倒序：最近有人说话的排前面。
    pub rooms: Vec<RoomView>,
    /// 跨房间最近的一页，按 `seq` 升序。
    pub messages: Vec<RoomMessage>,
    /// 每个房间读到第几条（`room → last_read_seq`）。
    pub read: BTreeMap<String, u64>,
    /// 上一拍拉的是哪台服务器。和 `callme.rs` 的 `origin` 同一个用途：换了
    /// 服务器就把缓存和已读游标清掉 —— 两边的 `seq` / 房间名会撞在一起。
    #[serde(skip)]
    pub origin: String,
}

pub type SharedRooms = Arc<Mutex<RoomsState>>;

/// 一拍的结果。房间没有系统通知，所以只需要「状态有没有变、要不要广播」。
#[derive(Default)]
pub struct Poll {
    pub changed: bool,
}

pub fn state() -> SharedRooms {
    let (origin, read) = load_read();
    Arc::new(Mutex::new(RoomsState {
        origin,
        read,
        ..RoomsState::default()
    }))
}

/// 跑一拍。和 `callme::poll_once` 一样：配置不全就清空；换服务器就重来。
pub fn poll_once(config: &CallMeConfig, state: &SharedRooms) -> Poll {
    if !config.enabled() {
        let mut current = state.lock().expect("rooms state poisoned");
        if !current.enabled && current.rooms.is_empty() && current.messages.is_empty() {
            return Poll::default();
        }
        current.enabled = false;
        current.ok = false;
        current.error = None;
        current.rooms.clear();
        current.messages.clear();
        return Poll { changed: true };
    }

    let base = crate::callme::endpoint(&config.url);
    let switched = {
        let mut current = state.lock().expect("rooms state poisoned");
        reorient(&mut current, &base)
    };
    if switched {
        // 换服务器（或第一次认出地址）就把游标文件也归位，免得下次重启读回旧房间的游标
        let path = read_path();
        let _ = save_read_at_path(
            &path,
            &ReadFile {
                origin: base.clone(),
                per_room: {
                    let current = state.lock().expect("rooms state poisoned");
                    current.read.clone()
                },
            },
        );
    }

    let after = {
        let current = state.lock().expect("rooms state poisoned");
        current.messages.last().map(|message| message.seq)
    };

    let started = Instant::now();
    let fetched = fetch_all(&base, &config.token, after);
    let latency_ms = started.elapsed().as_millis() as u64;

    let mut current = state.lock().expect("rooms state poisoned");
    match fetched {
        Ok((messages, rooms)) => {
            let was_ok = current.ok;
            let before_len = current.messages.len();
            let before_first = current.messages.first().map(|m| m.seq);
            let had_new = messages.iter().any(|incoming| {
                !current.messages.iter().any(|old| {
                    old.seq == incoming.seq
                        && old.text == incoming.text
                        && old.author == incoming.author
                })
            });
            merge_messages(&mut current.messages, &messages);
            let rooms_changed = current.rooms != rooms;
            current.rooms = rooms;
            let messages_changed = had_new
                || current.messages.len() != before_len
                || current.messages.first().map(|m| m.seq) != before_first;
            current.enabled = true;
            current.ok = true;
            current.last_ok_ms = now_ms();
            current.latency_ms = latency_ms;
            current.error = None;
            let changed = messages_changed || rooms_changed || !was_ok || switched;
            Poll { changed }
        }
        Err(error) => {
            let changed =
                switched || current.ok || current.error.as_deref() != Some(error.as_str());
            current.enabled = true;
            current.ok = false;
            current.latency_ms = latency_ms;
            current.error = Some(error);
            Poll { changed }
        }
    }
}

/// 把服务端的一页并进缓存：按 `seq` 去重，只留最新 `MAX_CACHED` 条，并重算
/// `mentions_me`（新到的和从盘上来的都要有同一个标记）。
pub fn merge_messages(cached: &mut Vec<RoomMessage>, incoming: &[RoomMessage]) {
    let mut by_seq: BTreeMap<u64, RoomMessage> = cached
        .iter()
        .cloned()
        .map(|message| (message.seq, message))
        .collect();
    for message in incoming {
        by_seq.insert(message.seq, message.clone());
    }
    let mut merged: Vec<RoomMessage> = by_seq.into_values().collect();
    if merged.len() > MAX_CACHED {
        let drop = merged.len() - MAX_CACHED;
        merged.drain(..drop);
    }
    for message in &mut merged {
        message.mentions_me = mentions(&message.text, HUMAN_HANDLE);
    }
    *cached = merged;
}

/// 记下这一拍打的是哪台服务器；地址变了就清缓存和已读游标。
fn reorient(current: &mut RoomsState, base: &str) -> bool {
    if current.origin == base {
        return false;
    }
    let had_origin = !current.origin.is_empty();
    let had_data = !current.messages.is_empty() || !current.rooms.is_empty() || current.ok;
    current.origin = base.to_string();
    current.messages.clear();
    current.rooms.clear();
    current.ok = false;
    current.last_ok_ms = 0;
    current.error = None;
    if had_origin {
        // 换了服务器：房间名（dev 之类）会撞上，旧游标会把新服务器的前几条当成
        // 「读过了」。清掉；落盘由 `poll_once` 负责（单元测试直接调这里时不该写盘）。
        current.read.clear();
    }
    had_data || had_origin
}

/// 灯上那格「聊」要显示的未读数：**只数 @you 且还没读的**。
pub fn unread_mentions(state: &SharedRooms) -> usize {
    let current = state.lock().expect("rooms state poisoned");
    current
        .messages
        .iter()
        .filter(|message| {
            message.mentions_me
                && message.seq > current.read.get(&message.room).copied().unwrap_or(0)
        })
        .count()
}

/// 房间线程：从服务端拉这个房间最近一页。给界面点开某个房间时用（缓存里只有
/// 跨房间的最近 600 条，不一定覆盖这个房间的全部）。
pub fn room_messages(config: &CallMeConfig, room: &str) -> Result<Vec<RoomMessage>, String> {
    if !config.enabled() {
        return Err("还没有配置 Call Me 服务器：设置 → 连接 → Call Me".to_string());
    }
    let base = crate::callme::endpoint(&config.url);
    let url = format!(
        "{}/v1/chat/rooms/{}/messages?limit={}",
        base,
        encode_path_segment(room),
        PAGE
    );
    let body = crate::callme::http_get(&url, &config.token)?;
    let page: MessagesPage = serde_json::from_str(&body).map_err(|err| {
        format!(
            "服务器的应答不是聊天室的格式：{}（确认地址填的是 Call Me 服务器）",
            short_error(&err.to_string())
        )
    })?;
    let mut messages = page.messages;
    for message in &mut messages {
        message.mentions_me = mentions(&message.text, HUMAN_HANDLE);
    }
    Ok(messages)
}

// ---- 已读 ----

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct ReadFile {
    /// 写这份游标时指向的服务器。换了服务器就认不出旧游标了。
    #[serde(default)]
    origin: String,
    #[serde(default)]
    per_room: BTreeMap<String, u64>,
}

fn read_path() -> Option<PathBuf> {
    crate::config::data_dir()
        .ok()
        .map(|dir| dir.join("chat_read.json"))
}

fn load_read_at(path: &Path) -> ReadFile {
    let Ok(raw) = std::fs::read_to_string(path) else {
        return ReadFile::default();
    };
    serde_json::from_str::<ReadFile>(&raw).unwrap_or_default()
}

fn load_read() -> (String, BTreeMap<String, u64>) {
    read_path()
        .map(|path| load_read_at(&path))
        .map(|file| (file.origin, file.per_room))
        .unwrap_or_default()
}

fn save_read_at_path(path: &Option<PathBuf>, file: &ReadFile) -> Result<(), String> {
    let Some(path) = path else {
        return Err("找不到 ~/.signalhub 目录".to_string());
    };
    let body = serde_json::to_string_pretty(file).map_err(|err| err.to_string())?;
    crate::config::atomic_write(path, &body, Some(0o600))
        .map_err(|err| format!("记不住已读状态：{err}"))
}

/// 把某个房间读到第 `seq` 条。**只前进不后退**（同留言的 `mark_read`）。
pub fn mark_read(state: &SharedRooms, room: &str, seq: u64) -> Result<(), String> {
    let path = read_path().ok_or("找不到 ~/.signalhub 目录")?;
    mark_read_at(state, &path, room, seq)
}

fn mark_read_at(state: &SharedRooms, path: &Path, room: &str, seq: u64) -> Result<(), String> {
    let mut current = state.lock().expect("rooms state poisoned");
    let previous = current.read.get(room).copied().unwrap_or(0);
    if seq <= previous {
        return Ok(());
    }
    current.read.insert(room.to_string(), seq);
    let file = ReadFile {
        origin: current.origin.clone(),
        per_room: current.read.clone(),
    };
    drop(current);
    save_read_at_path(&Some(path.to_path_buf()), &file)
}

// ---- HTTP ----

#[derive(Debug, Deserialize)]
struct MessagesPage {
    #[serde(default)]
    messages: Vec<RoomMessage>,
}

#[derive(Debug, Deserialize)]
struct RoomsPage {
    #[serde(default)]
    rooms: Vec<RoomView>,
}

fn fetch_all(
    base: &str,
    token: &str,
    after: Option<u64>,
) -> Result<(Vec<RoomMessage>, Vec<RoomView>), String> {
    let messages_url = match after {
        Some(after) => format!("{base}/v1/chat/messages?after={after}&limit={PAGE}"),
        None => format!("{base}/v1/chat/messages?limit={PAGE}"),
    };
    let body = crate::callme::http_get(&messages_url, token)?;
    let page: MessagesPage = serde_json::from_str(&body).map_err(|err| {
        format!(
            "服务器的应答不是聊天室的格式：{}（确认地址填的是 Call Me 服务器）",
            short_error(&err.to_string())
        )
    })?;
    let body = crate::callme::http_get(&format!("{base}/v1/chat/rooms"), token)?;
    let rooms: RoomsPage = serde_json::from_str(&body)
        .map_err(|err| format!("房间列表解析失败：{}", short_error(&err.to_string())))?;
    Ok((page.messages, rooms.rooms))
}

fn encode_path_segment(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(byte as char);
            }
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_millis() as u64)
        .unwrap_or(0)
}

fn short_error(text: &str) -> String {
    let trimmed = text.trim();
    if trimmed.chars().count() <= 120 {
        trimmed.to_string()
    } else {
        trimmed.chars().take(120).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn message(seq: u64, room: &str, author: &str, text: &str) -> RoomMessage {
        RoomMessage {
            seq,
            room: room.to_string(),
            author: author.to_string(),
            text: text.to_string(),
            at_ms: seq,
            mentions_me: false,
        }
    }

    #[test]
    fn only_mentions_of_you_are_counted_and_read_moves_forward() {
        let shared: SharedRooms = Arc::new(Mutex::new(RoomsState {
            enabled: true,
            ok: true,
            messages: vec![
                message(1, "dev", "codex", "接口改完了"),
                message(2, "dev", "codex", "@you 看一下"),
                message(3, "design", "claude", "这个不用你看"),
                message(4, "design", "claude", "@you 确认下文案"),
            ],
            ..Default::default()
        }));
        // 没算过 mentions_me：先按共享判据算一遍（merge 会做这件事）
        for m in &mut shared.lock().unwrap().messages {
            m.mentions_me = mentions(&m.text, HUMAN_HANDLE);
        }
        assert_eq!(unread_mentions(&shared), 2, "只数 @you 的两条");

        let dir = std::env::temp_dir().join(format!("sh-rooms-mark-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("chat_read.json");
        mark_read_at(&shared, &path, "dev", 2).unwrap();
        assert_eq!(unread_mentions(&shared), 1, "读过的房间不再计");

        // 只前进：倒退的标记不生效
        mark_read_at(&shared, &path, "dev", 1).unwrap();
        assert_eq!(unread_mentions(&shared), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn merge_dedupes_sorts_and_marks_mentions() {
        let mut cached = vec![
            message(1, "dev", "codex", "一"),
            message(2, "dev", "claude", "@you 帮看"),
        ];
        merge_messages(&mut cached, &[message(3, "dev", "gemini", "正常")]);
        assert_eq!(cached.len(), 3);
        assert!(cached[1].mentions_me);
        assert!(!cached[0].mentions_me);
        assert!(!cached[2].mentions_me);

        // 同 seq 以新到为准
        merge_messages(&mut cached, &[message(2, "dev", "claude", "@you 改过的")]);
        assert_eq!(cached.len(), 3);
        assert_eq!(cached[1].text, "@you 改过的");
    }

    #[test]
    fn merge_keeps_the_newest_page() {
        let mut cached: Vec<RoomMessage> =
            (1..=MAX_CACHED as u64).map(|seq| message(seq, "dev", "a", "旧")).collect();
        merge_messages(&mut cached, &[message(MAX_CACHED as u64 + 1, "dev", "a", "新")]);
        assert_eq!(cached.len(), MAX_CACHED);
        assert_eq!(cached[0].seq, 2);
        assert_eq!(cached.last().unwrap().seq, MAX_CACHED as u64 + 1);
    }

    #[test]
    fn read_file_roundtrip_and_corrupt_fallback() {
        let dir = std::env::temp_dir().join(format!("sh-rooms-read-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("chat_read.json");
        let mut per_room = BTreeMap::new();
        per_room.insert("dev".to_string(), 7u64);
        let file = ReadFile {
            origin: "http://127.0.0.1:43877".to_string(),
            per_room,
        };
        save_read_at_path(&Some(path.clone()), &file).unwrap();
        let loaded = load_read_at(&path);
        assert_eq!(loaded.origin, file.origin);
        assert_eq!(loaded.per_room.get("dev").copied(), Some(7));

        std::fs::write(dir.join("bad.json"), "not json").unwrap();
        assert!(load_read_at(&dir.join("bad.json")).per_room.is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn switching_servers_drops_message_cache_and_read_cursors() {
        let mut state = RoomsState {
            enabled: true,
            ok: true,
            origin: "http://127.0.0.1:43877".to_string(),
            messages: vec![message(1, "dev", "codex", "@you hi")],
            rooms: vec![RoomView { room: "dev".into(), ..Default::default() }],
            read: BTreeMap::from([("dev".to_string(), 1)]),
            ..Default::default()
        };
        assert!(!reorient(&mut state, "http://127.0.0.1:43877"));
        assert_eq!(state.messages.len(), 1);

        assert!(reorient(&mut state, "https://other.example.com"));
        assert!(state.messages.is_empty());
        assert!(state.rooms.is_empty());
        assert!(state.read.is_empty(), "房间名会撞，旧游标必须清掉");
        assert_eq!(state.origin, "https://other.example.com");
    }

    #[test]
    fn disabled_config_clears_state() {
        let shared: SharedRooms = Arc::new(Mutex::new(RoomsState {
            enabled: true,
            ok: true,
            messages: vec![message(1, "dev", "codex", "hi")],
            ..Default::default()
        }));
        assert!(poll_once(&CallMeConfig::default(), &shared).changed);
        let current = shared.lock().unwrap();
        assert!(!current.enabled);
        assert!(current.messages.is_empty());
        // 已经是空的时候不再广播
        drop(current);
        assert!(!poll_once(&CallMeConfig::default(), &shared).changed);
    }
}
