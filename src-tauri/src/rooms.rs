//! 聊天室（M2）：房间列表、线程读取、以及「只对 @human 计未读」。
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
//! 2. **上灯只认 `@human`。** 灯是状态不是消息中心：房间里别人互相说话是常态，
//!    每句都让灯长一格等于把「需要你看一眼」变成噪音。判据用的是和 CLI 取件
//!    同一份 `mention::mentions`。
//! 3. **已读游标按房间存、只前进。** `chat_read.json` 记 `room → last_read_seq`；
//!    打开一个房间读到哪就标到哪，和留言的「展开即已读」同一个语义。

use crate::config::CallMeConfig;
use crate::mention::{HUMAN_HANDLE, canonical_author, is_human_author, mentions_human};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Instant;

/// 房间状态变化时广播给前端的事件名。前端字面量必须与之一致。
pub const ROOMS_EVENT: &str = "signalhub://rooms";

// 房间里称呼人类的那个名字（`@human`）定义在 `mention::HUMAN_HANDLE`：它同时是
// 灯上未读的判据和提示词里的规矩，两处必须一致。旧版叫 `you`，历史消息的作者与
// `@you` 仍兼容（`mention::is_human_author` / `mentions_human`），界面与提示词
// 展示时统一归一成 `human`。

/// 内存里最多留多少条发言（跨房间合在一起）。和留言的 500 同一个数量级：
/// 只负责「最近能看到的」，更久远的回服务器按房间翻。
pub const MAX_CACHED: usize = 600;

/// 一次拉取多少条（跨房间轮询）。服务端每页上限 200。
const PAGE: usize = 200;

/// 界面线程一页拉多少条。和轮询的 `PAGE` 分开：全局拉取一次拿所有房间的近期新话，
/// 线程只拿一间房（服务端每房间最多留 300 条）。点开先给最近 60 条，往上滑再补更早
/// 的一页 —— 和聊天软件同一个节奏，打开时也不必一次渲染两三百张卡。
const THREAD_PAGE: usize = 60;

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
    /// 这一条有没有 @ 人类（`@human`，旧的 `@you` 也算）。
    pub mentions_me: bool,
    /// 已撤回：正文已清空，界面显示「这条消息已撤回」占位。旧数据 / 旧服务端
    /// 没有这个字段时按 false 读。
    pub revoked: bool,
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
        Ok((messages, mut rooms)) => {
            for view in &mut rooms {
                view.authors = normalise_authors(std::mem::take(&mut view.authors));
            }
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
        mark_mentions(message);
    }
    *cached = merged;
}

/// 房间概览的作者名册：旧别名 `you` 归一成 `human` 并去重（保持第一次出现的
/// 顺序）。服务端名册是按原始作者去重的，改名前后的同一个人会在里面占两格。
fn normalise_authors(authors: Vec<String>) -> Vec<String> {
    let mut out: Vec<String> = Vec::with_capacity(authors.len());
    for author in authors {
        let canonical = canonical_author(&author).to_string();
        if !out.iter().any(|seen| seen == &canonical) {
            out.push(canonical);
        }
    }
    out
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

/// 灯上那格「聊」要显示的未读数：**只数 @human 且还没读的**。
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

/// 界面线程的一页：消息（升序）+ 还有没有更早的历史。
///
/// `has_older` 用服务端返回的**原始条数**是否满一页判断：满了说明这一头可能还没
/// 取到头，客户端上滑时再带上最旧那条的 `seq` 作为 `before` 继续翻；不满一页就是
/// 「已经到最早了」。`mentions_me` 是客户端后算的，不影响条数。
#[derive(Debug, Clone, Default, Serialize)]
#[serde(default)]
pub struct ThreadPage {
    pub messages: Vec<RoomMessage>,
    pub has_older: bool,
}

/// 房间线程：从服务端拉这个房间的一页。给界面点开房间（`before = None`，取最近
/// `THREAD_PAGE` 条）和往上滑加载老历史（`before = Some(最旧 seq)`，取比它更早的
/// 最近一页）用。缓存里只有跨房间的最近 600 条，不一定覆盖这个房间的全部。
pub fn room_messages(
    config: &CallMeConfig,
    room: &str,
    before: Option<u64>,
) -> Result<ThreadPage, String> {
    if !config.enabled() {
        return Err("还没有配置 Call Me 服务器：设置 → 连接 → Call Me".to_string());
    }
    let base = crate::callme::endpoint(&config.url);
    let url = room_messages_url(&base, room, before);
    let body = crate::callme::http_get(&url, &config.token)?;
    let page: MessagesPage = serde_json::from_str(&body).map_err(|err| {
        format!(
            "服务器的应答不是聊天室的格式：{}（确认地址填的是 Call Me 服务器）",
            short_error(&err.to_string())
        )
    })?;
    let has_older = page.messages.len() >= THREAD_PAGE;
    let mut messages = page.messages;
    for message in &mut messages {
        mark_mentions(message);
    }
    Ok(ThreadPage {
        messages,
        has_older,
    })
}

/// `mentions_me` 的唯一算法：人类自己（作者是 `human`，或旧别名 `you`）说的话
/// 不算「@你」—— 界面以用户身份发言时正文里就算写了 `@human` / `@you` 也不该
/// 给自己点灯或记未读。
fn mark_mentions(message: &mut RoomMessage) {
    message.mentions_me = !message.revoked
        && !is_human_author(&message.author)
        && mentions_human(&message.text);
}

/// 以用户身份（`human`）往房间说一句。
///
/// 作者固定用 `HUMAN_HANDLE`：智能体回话时 `@human` 点名的就是这个身份，如果客户端
/// 另起一个名字（比如电脑用户名）就对不上了。校验、限速都在服务端（和 CLI 同一条
/// `POST /v1/chat/rooms/{room}/messages`），这里只把服务器的话翻回来。
///
/// 发成功立刻并进本机缓存并更新房间概览（下一拍轮询会用服务器数据校正），界面
/// 不用等 15 秒才看到自己刚说的话。返回带 `seq` 的那条。
pub fn send_message(
    config: &CallMeConfig,
    state: &SharedRooms,
    room: &str,
    text: &str,
) -> Result<RoomMessage, String> {
    if !config.enabled() {
        return Err("还没有配置 Call Me 服务器：设置 → 连接 → Call Me".to_string());
    }
    let room = room.trim();
    let text = text.trim();
    if room.is_empty() {
        return Err("没有选中房间".to_string());
    }
    if text.is_empty() {
        return Err("说点什么再发送".to_string());
    }
    let base = crate::callme::endpoint(&config.url);
    let url = room_post_url(&base, room);
    let payload = serde_json::json!({ "author": HUMAN_HANDLE, "text": text }).to_string();
    let (status, raw) = crate::callme::http_post_checked(&url, &config.token, &payload)?;
    if !(200..300).contains(&status) {
        return Err(post_error_message(status, &raw));
    }
    let seq = parse_sent_seq(&raw)?;
    let message = RoomMessage {
        seq,
        room: room.to_string(),
        author: HUMAN_HANDLE.to_string(),
        text: text.to_string(),
        at_ms: now_ms(),
        mentions_me: false,
        revoked: false,
    };
    {
        let mut current = state.lock().expect("rooms state poisoned");
        remember_sent(&mut current, &message);
    }
    Ok(message)
}

/// 撤回自己（`human`，或旧消息的作者名 `you`）的一条发言。正文由服务端清空并
/// 重写文件，这里同步把本机缓存里那条抹掉正文、标上 `revoked` —— 不等下一拍
/// 轮询，界面立刻显示占位。
///
/// `author` 是界面传来的那条消息的真实作者：服务端要求撤回请求里的 `author`
/// 与消息一致，改名前的老消息作者是 `you`，不能一律用 `human` 去撤。只接受
/// 人类别名，传别的名字按 `human` 处理（不会借这个口子撤别人的话）。
///
/// `seq` 不变：已读游标、分页 / 合并都按它对齐。找不到缓存也没关系（例如翻到的
/// 老历史不在最近 600 条里），界面拿传入的 `seq` 自己把那一条换成占位。
pub fn revoke_message(
    config: &CallMeConfig,
    state: &SharedRooms,
    room: &str,
    seq: u64,
    author: Option<&str>,
) -> Result<(), String> {
    if !config.enabled() {
        return Err("还没有配置 Call Me 服务器：设置 → 连接 → Call Me".to_string());
    }
    let room = room.trim();
    if room.is_empty() {
        return Err("没有选中房间".to_string());
    }
    let author = author
        .map(str::trim)
        .filter(|author| is_human_author(author))
        .unwrap_or(HUMAN_HANDLE);
    let base = crate::callme::endpoint(&config.url);
    let url = room_revoke_url(&base, room, seq);
    let payload = serde_json::json!({ "author": author }).to_string();
    let (status, raw) = crate::callme::http_post_checked(&url, &config.token, &payload)?;
    if !(200..300).contains(&status) {
        return Err(post_error_message(status, &raw));
    }
    let mut current = state.lock().expect("rooms state poisoned");
    remember_revoked(&mut current, room, seq);
    Ok(())
}

fn room_revoke_url(base: &str, room: &str, seq: u64) -> String {
    format!(
        "{}/v1/chat/rooms/{}/messages/{seq}/revoke",
        base,
        encode_path_segment(room)
    )
}

/// 清空整个房间：服务端彻底抹掉这间房的发言并重写 `rooms.jsonl`，本机缓存
/// 同步移除这间房的消息与概览（不然下一拍轮询前界面还挂着旧消息，而且
/// `after` 游标停在旧位置会把其他房间最近的记录重新拉一遍，虽不致命但没必要）。
///
/// 返回删掉的条数（以服务器返回为准，解析不到就用本机缓存里这间房的条数）。
/// 已读游标不动：`seq` 全局单调，以后同名房间的新消息 seq 一定比它大，仍按未读算。
pub fn clear_room(
    config: &CallMeConfig,
    state: &SharedRooms,
    room: &str,
) -> Result<usize, String> {
    if !config.enabled() {
        return Err("还没有配置 Call Me 服务器：设置 → 连接 → Call Me".to_string());
    }
    let room = room.trim();
    if room.is_empty() {
        return Err("没有选中房间".to_string());
    }
    let base = crate::callme::endpoint(&config.url);
    let url = format!(
        "{}/v1/chat/rooms/{}/clear",
        base,
        encode_path_segment(room)
    );
    let (status, raw) = crate::callme::http_post_checked(&url, &config.token, "{}")?;
    if !(200..300).contains(&status) {
        return Err(post_error_message(status, &raw));
    }
    let reported = serde_json::from_str::<serde_json::Value>(&raw)
        .ok()
        .and_then(|value| value.get("removed").and_then(|removed| removed.as_u64()))
        .map(|removed| removed as usize);
    let mut current = state.lock().expect("rooms state poisoned");
    let local = current
        .messages
        .iter()
        .filter(|message| message.room == room)
        .count();
    current.messages.retain(|message| message.room != room);
    current.rooms.retain(|view| view.room != room);
    Ok(reported.unwrap_or(local))
}

/// 把缓存里对应的那条换成撤回态（正文清空、不再算 @你）。房间概览的总数 /
/// 最新 seq 不变 —— 撤回不是删除记录。
fn remember_revoked(current: &mut RoomsState, room: &str, seq: u64) {
    for message in &mut current.messages {
        if message.room == room && message.seq == seq {
            message.text.clear();
            message.revoked = true;
            message.mentions_me = false;
        }
    }
}

fn room_post_url(base: &str, room: &str) -> String {
    format!(
        "{}/v1/chat/rooms/{}/messages",
        base,
        encode_path_segment(room)
    )
}

/// 服务器拒绝时优先说它给的 `message`（限速、房间名、正文太长），没有 JSON
/// 正文再退回状态码 / 通用人话。
fn post_error_message(status: u16, raw: &str) -> String {
    if status == 401 {
        return "服务器拒绝了 token —— 核对服务器上的 CALLME_ADMIN_TOKEN，客户端里填一样的"
            .to_string();
    }
    let message = server_message(raw);
    if status == 403 {
        return message.unwrap_or_else(|| "服务器拒绝了这次操作".to_string());
    }
    match message {
        Some(message) => message,
        None if status == 404 => {
            "服务器上没有这个接口（版本不对？地址后面多写了路径？）".to_string()
        }
        None => format!("服务器返回 HTTP {status}"),
    }
}

fn server_message(raw: &str) -> Option<String> {
    serde_json::from_str::<serde_json::Value>(raw)
        .ok()
        .and_then(|value| {
            value
                .get("message")
                .and_then(|message| message.as_str())
                .map(str::to_string)
        })
        .map(|message| message.trim().to_string())
        .filter(|message| !message.is_empty())
}

fn parse_sent_seq(raw: &str) -> Result<u64, String> {
    serde_json::from_str::<serde_json::Value>(raw)
        .ok()
        .and_then(|value| value.get("seq").and_then(|seq| seq.as_u64()))
        .ok_or_else(|| format!("服务器的应答没有 seq：{}", short_error(raw)))
}

/// 刚发出去的那条：并进缓存（去重、按统一规则算 `mentions_me`）、房间概览改到
/// 最新（条数 +1、最新 seq / 时间、作者名册补上 `human`），再按最近活跃排序
/// （和服务端 `rooms_view` 同一套倒序）。
fn remember_sent(current: &mut RoomsState, message: &RoomMessage) {
    merge_messages(&mut current.messages, std::slice::from_ref(message));
    let author = canonical_author(&message.author).to_string();
    match current.rooms.iter_mut().find(|room| room.room == message.room) {
        Some(room) => {
            room.total += 1;
            if message.seq > room.last_seq {
                room.last_seq = message.seq;
                room.last_at_ms = message.at_ms;
            }
            room.authors = normalise_authors(std::mem::take(&mut room.authors));
            if !room.authors.iter().any(|seen| seen == &author) {
                room.authors.push(author);
            }
        }
        None => current.rooms.push(RoomView {
            room: message.room.clone(),
            total: 1,
            last_seq: message.seq,
            last_at_ms: message.at_ms,
            authors: vec![author],
        }),
    }
    current.rooms.sort_by_key(|room| std::cmp::Reverse(room.last_seq));
    current.enabled = true;
    current.ok = true;
    current.last_ok_ms = message.at_ms;
    current.error = None;
}

/// 线程取页的 URL。查询参数名错了不会报错，只会表现成「一直拿到最新那页、上滑
/// 没反应」或「打开房间就只剩一半」—— 单独抽出来让单测钉住查询串。
fn room_messages_url(base: &str, room: &str, before: Option<u64>) -> String {
    match before {
        Some(seq) => format!(
            "{}/v1/chat/rooms/{}/messages?limit={}&before={}",
            base,
            encode_path_segment(room),
            THREAD_PAGE,
            seq
        ),
        None => format!(
            "{}/v1/chat/rooms/{}/messages?limit={}",
            base,
            encode_path_segment(room),
            THREAD_PAGE
        ),
    }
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
            revoked: false,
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
            mark_mentions(m);
        }
        assert_eq!(unread_mentions(&shared), 2, "只数旧写法 @you 的两条");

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

    #[test]
    fn thread_url_carries_limit_and_optional_before() {
        assert_eq!(
            room_messages_url("http://127.0.0.1:43877", "design", None),
            format!("http://127.0.0.1:43877/v1/chat/rooms/design/messages?limit={THREAD_PAGE}")
        );
        let older = room_messages_url("https://callme.example.com", "dev", Some(42));
        assert_eq!(
            older,
            format!("https://callme.example.com/v1/chat/rooms/dev/messages?limit={THREAD_PAGE}&before=42")
        );
        // 房间名虽然服务端不许斜杠，但编码规则要和其他路径参数同一条
        assert!(room_messages_url("http://x", "a/b", Some(1)).contains("a%2Fb"));
    }

    #[test]
    fn sent_message_lands_in_cache_and_room_summary() {
        let mut state = RoomsState {
            enabled: true,
            ok: true,
            rooms: vec![
                RoomView {
                    room: "dev".into(),
                    total: 3,
                    last_seq: 5,
                    last_at_ms: 100,
                    authors: vec!["claude".into()],
                },
                RoomView {
                    room: "design".into(),
                    total: 1,
                    last_seq: 4,
                    last_at_ms: 90,
                    authors: vec!["gemini".into()],
                },
            ],
            messages: vec![message(5, "dev", "claude", "旧话")],
            ..Default::default()
        };
        let sent = RoomMessage {
            seq: 9,
            room: "dev".into(),
            author: HUMAN_HANDLE.into(),
            text: "我说一句".into(),
            at_ms: 200,
            mentions_me: true,
            revoked: false,
        };
        remember_sent(&mut state, &sent);
        assert_eq!(state.messages.last().unwrap().seq, 9);
        assert!(
            !state.messages.last().unwrap().mentions_me,
            "自己说的话不算 @你，不该点灯"
        );
        let dev = &state.rooms[0];
        assert_eq!(dev.room, "dev", "刚发言的房间排到最前");
        assert_eq!(dev.total, 4);
        assert_eq!(dev.last_seq, 9);
        assert_eq!(dev.last_at_ms, 200);
        assert!(dev.authors.iter().any(|a| a == HUMAN_HANDLE));
        assert_eq!(state.rooms[1].room, "design");

        // 新房间也能本地建出来（下一拍轮询会用服务器数据校正）
        let fresh = RoomMessage {
            seq: 10,
            room: "ops".into(),
            author: HUMAN_HANDLE.into(),
            text: "开个新房间".into(),
            at_ms: 210,
            mentions_me: false,
            revoked: false,
        };
        remember_sent(&mut state, &fresh);
        assert_eq!(state.rooms[0].room, "ops");
        assert_eq!(state.rooms[0].total, 1);
    }

    #[test]
    fn post_url_encodes_room_and_reads_server_errors() {
        // 前端 `SELF_AUTHOR` 必须与这里一致，否则智能体回话 @human 就点不到人
        assert_eq!(HUMAN_HANDLE, "human");
        assert_eq!(
            room_post_url("http://127.0.0.1:43877", "dev"),
            "http://127.0.0.1:43877/v1/chat/rooms/dev/messages"
        );
        assert!(room_post_url("http://x", "a/b").contains("a%2Fb"));
        assert_eq!(parse_sent_seq(r#"{"ok":true,"seq":42}"#).unwrap(), 42);
        assert!(parse_sent_seq("not json").is_err());
        assert_eq!(
            post_error_message(
                429,
                r#"{"error":"rate_limited","message":"这个房间每小时最多 120 条","retry_after_secs":30}"#
            ),
            "这个房间每小时最多 120 条"
        );
        assert!(post_error_message(401, "no").contains("token"));
        assert_eq!(post_error_message(500, "oops"), "服务器返回 HTTP 500");
    }

    #[test]
    fn revoke_url_and_cache_update_keep_seq_and_clear_text() {
        assert_eq!(
            room_revoke_url("http://127.0.0.1:43877", "dev", 42),
            "http://127.0.0.1:43877/v1/chat/rooms/dev/messages/42/revoke"
        );
        assert!(room_revoke_url("http://x", "a/b", 1).contains("a%2Fb"));
        // 403 要转述服务器的原话（撤回别人的话），不是误报成 token 不对
        assert_eq!(
            post_error_message(
                403,
                r#"{"error":"forbidden","message":"只能撤回自己的消息（这条是别的作者发的）"}"#
            ),
            "只能撤回自己的消息（这条是别的作者发的）"
        );
        assert_eq!(post_error_message(403, "no"), "服务器拒绝了这次操作");

        let mut state = RoomsState {
            enabled: true,
            ok: true,
            messages: vec![
                message(7, "dev", HUMAN_HANDLE, "@you 说错话了"),
                message(8, "dev", "claude", "回一句"),
            ],
            ..Default::default()
        };
        state.messages[0].mentions_me = true; // 故意留着旧标记，撤回要把它清掉
        remember_revoked(&mut state, "dev", 7);
        assert_eq!(state.messages[0].text, "");
        assert!(state.messages[0].revoked);
        assert!(!state.messages[0].mentions_me);
        assert_eq!(state.messages[0].seq, 7);
        assert_eq!(state.messages[1].text, "回一句", "别的消息不动");

        // 以后再合并 / 重算 @you：撤回的正文为空，不能重新算成点名
        let mut again = state.messages[0].clone();
        again.text = "@you".into();
        mark_mentions(&mut again);
        assert!(!again.mentions_me, "撤回态的正文就算有 @you 也不算");
    }

    #[test]
    fn thread_page_marks_has_older_only_when_the_page_is_full() {
        // `has_older` 的判据是原始条数满一页；这里用构造的 ThreadPage 钉住默认值
        // 与序列化字段名（前端读 `has_older` / `messages`）。
        let empty = ThreadPage::default();
        assert!(!empty.has_older);
        assert!(empty.messages.is_empty());
        let full = ThreadPage {
            messages: vec![message(1, "dev", "a", "hi"); THREAD_PAGE],
            has_older: true,
        };
        let json = serde_json::to_value(&full).unwrap();
        assert_eq!(json["has_older"], true);
        assert_eq!(json["messages"].as_array().unwrap().len(), THREAD_PAGE);
    }

    #[test]
    fn human_handle_is_a_noun_while_legacy_you_still_works() {
        // 新写法：作者是 human、点名 @human
        let mut asked = message(1, "dev", "claude", "@human 帮看下");
        mark_mentions(&mut asked);
        assert!(asked.mentions_me);

        // 人类自己发的消息不算 @人类（不管是新作者名还是旧别名）
        for author in ["human", "you"] {
            let mut mine = message(2, "dev", author, "@human @you 自言自语");
            mark_mentions(&mut mine);
            assert!(!mine.mentions_me, "{author} 自己说的不点灯");
        }

        // 旧消息：旧作者名 + 正文 @you，历史未读不断档
        let mut legacy = message(3, "dev", "claude", "@you 看一下");
        mark_mentions(&mut legacy);
        assert!(legacy.mentions_me);

        // 归一化：两个旧别名/新名字在同一间房里只算一个人
        assert_eq!(
            normalise_authors(vec!["you".into(), "claude".into(), "human".into()]),
            vec!["human".to_string(), "claude".to_string()]
        );
        assert_eq!(
            canonical_author("you"),
            "human",
            "展示与比较都按 canonical 走"
        );
    }
}
