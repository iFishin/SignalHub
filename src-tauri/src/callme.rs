//! Call Me：定时拉取用户自部署的收信服务器，把留言交给设置面板的「留言」页。
//!
//! 和 `remote.rs` 同一套骨架（`std::thread` + `ureq` 阻塞拉取），但**数据不进
//! `Store`**，这是一条刻意的分叉：
//!
//! - 留言不是状态信号。它没有 TTL、不参与优先级聚合、不该让灯变色，也不该混进
//!   收件箱的「需要你」——那里是「哪个智能体卡住了」，这里是「有人在你的文章下面
//!   留了话」。两件事混在一起，两个界面都会失去意义。
//! - 留言是**长期可读**的：拉回来存在内存里，页面重开还能看；而 `Store` 里的会话
//!   过期就该消失。
//!
//! 已读状态存在本地（`~/.signalhub/callme_read.json`），不回写服务器：已读是
//! 界面状态，服务器可能迁走 / 重装，它不该跟着数据走；这也让服务器保持纯
//! append-only。

use crate::config::{CallMeConfig, MAX_CALLME_POLL_MS, MIN_CALLME_POLL_MS};
use crate::PoisonRecover;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tauri::Emitter;

/// 有新数据 / 状态变化时广播给前端的事件名。前端字面量必须与之一致。
pub const CALLME_EVENT: &str = "signalhub://callme";

/// 内存里最多留多少条留言。和服务器侧的 `MAX_STORED` 不是一个数量级：
/// 客户端只负责「最近能读到的」，更久远的回服务器翻。
pub const MAX_CACHED: usize = 500;

/// 每页多少条。服务器上限 200，一次取满。
const PAGE: usize = 200;

/// 一次拉取的超时。比轮询间隔短，慢服务器不该拖住下一拍。
const FETCH_TIMEOUT: Duration = Duration::from_secs(5);

/// 服务器的来源视图。字段与 `server/src/model.rs` 的 `SourceView` 一一对应。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SourceView {
    pub id: String,
    pub label: String,
    pub note: Option<String>,
    pub token: String,
    pub link: String,
    pub created_ms: u64,
    pub revoked: bool,
    /// 名字还是服务器给的占位，等第一条带标题的留言来命名。
    /// 旧服务器没有这个字段，`#[serde(default)]` 会落成 false。
    pub auto_label: bool,
    pub total: usize,
    /// 近 24 小时收到几条（与服务器配额同口径）。
    pub today: usize,
    pub last_received_ms: u64,
}

/// 一条留言。字段与服务器 `Message` 一致，但**不带 `ip`** —— 那是服务器排障用的，
/// 没必要送到前端。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MessageView {
    pub seq: u64,
    pub id: String,
    pub source_id: String,
    pub received_ms: u64,
    pub title: Option<String>,
    pub text: String,
    pub agent: Option<String>,
    pub context: Option<String>,
}

/// 给界面的整份状态（`get_callme` 的返回，也是事件的 payload）。
#[derive(Debug, Clone, Default, Serialize)]
pub struct CallMeState {
    /// 配置完整（地址 + token 都有）。
    pub enabled: bool,
    /// 最近一次拉取成功没有。
    pub ok: bool,
    /// 最近一次成功的时间（epoch 毫秒，0 = 从来没成功过）。
    pub last_ok_ms: u64,
    /// 最近一次成功拉取的耗时（毫秒）。
    pub latency_ms: u64,
    /// 最近一次失败的原因。成功时清空。
    pub error: Option<String>,
    pub sources: Vec<SourceView>,
    /// 按 `seq` 升序。
    pub messages: Vec<MessageView>,
    /// 每个来源读到第几条（`source_id → last_read_seq`）。
    pub read: BTreeMap<String, u64>,
    /// 上一拍拉的是哪台服务器（归一化后的地址）。只用来判断「地址换了」——
    /// 换了就得把缓存清掉：`seq` 只在**同一台服务器**内单调，换了服务器之后
    /// 两边各自的 1、2、3 会按 seq 撞在一起，缓存里会混进上一台机器的留言。
    #[serde(skip)]
    pub origin: String,
    /// 开发者面板注入假留言时挂起轮询。不落进 JSON —— 前端不需要知道这个开关，
    /// 它只看 `messages` / `sources`。
    ///
    /// 必须有这一位：`poll_once` 在未配置服务器的分支里会清空整个缓存，注入的
    /// 假留言活不过第一拍。用户一旦填上真地址，下一次轮询自动交还控制权并清掉
    /// 模拟数据 —— 它是用完即弃的测试脚手架，不该长期挡着真留言。
    #[serde(skip)]
    pub dev_hold: bool,
}

pub type SharedCallMe = Arc<Mutex<CallMeState>>;

/// 一拍的结果。
///
/// `changed` 与 `fresh` 是**两个问题**，必须分开：首拉、换服务器、从 dev 占位交还
/// 控制权都会让 `changed` 为真，但那些是历史或假数据 —— 拿 `changed` 去弹通知，
/// 表现是「刚打开应用就收到十条『新』留言」。
#[derive(Default)]
pub struct Poll {
    /// 状态有没有变（变了才广播）。和以前 `poll_once` 的返回值同一个含义。
    pub changed: bool,
    /// 这一拍**真正新到**的条数。首拉 / 换服务器记 0：那些不是「刚有人说话」。
    pub fresh: usize,
    /// 上面那些里最新的一条（通知正文要用它的正文）。
    pub latest: Option<MessageView>,
    /// 最新那条的来源名。来源可能已被彻底删除 —— 那就没有名字可写。
    pub latest_label: Option<String>,
}

/// 「测试连接」的结果。不写进共享状态：它是一次性的探测。
#[derive(Debug, Clone, Default, Serialize)]
pub struct Probe {
    pub ok: bool,
    pub latency_ms: u64,
    pub error: Option<String>,
    pub version: Option<String>,
    pub sources: usize,
}

pub fn state() -> SharedCallMe {
    let initial = CallMeState {
        read: load_read(),
        ..CallMeState::default()
    };
    Arc::new(Mutex::new(initial))
}

/// 起轮询线程。没配置时也起（用户随时可能填），只是空转 —— 一圈只读一次设置。
pub fn spawn(
    app: tauri::AppHandle,
    settings: crate::SharedSettings,
    state: SharedCallMe,
    rooms: crate::rooms::SharedRooms,
) {
    std::thread::spawn(move || {
        // **首跳不睡**：用户刚填完地址切回页面，就该看到「已连接」或一条明确的
        // 错误，而不是等一个完整的 15 秒。
        loop {
            let poll = settings
                .lock_or_recover()
                .callme
                .poll_ms
                .clamp(MIN_CALLME_POLL_MS, MAX_CALLME_POLL_MS);
            poll_cycle(&app, &settings, &state, &rooms);
            std::thread::sleep(Duration::from_millis(poll));
        }
    });
}

/// 跑一拍：读设置 → 拉留言和房间 → 广播变化 → 重算灯上格子 → 有新留言就通知。
///
/// **轮询线程和 `callme_poll_now` 共用这一份**。面板里一键启用本机服务后要立刻
/// 拉一次，不然得等线程睡完 `poll_ms`（默认 15 秒）才更新 —— 按钮点下去像没反应。
/// 两处各写一遍的话，广播 / 重算布局 / 通知迟早有一边漏掉。
pub fn poll_cycle(
    app: &tauri::AppHandle,
    settings: &crate::SharedSettings,
    state: &SharedCallMe,
    rooms: &crate::rooms::SharedRooms,
) -> Poll {
    let config = settings.lock_or_recover().callme.clone();
    let outcome = poll_once(&config, state);
    // 房间和留言挂在同一个服务上、同一套地址令牌，所以同一拍里顺手拉：
    // 少一条线程、少读一次设置，两边看到的也总是同一份配置。
    let room_changed = crate::rooms::poll_once(&config, rooms).changed;
    if outcome.changed {
        let snapshot = state.lock().expect("callme state poisoned").clone();
        let _ = app.emit(CALLME_EVENT, snapshot);
    }
    if room_changed {
        let snapshot = rooms.lock().expect("rooms state poisoned").clone();
        let _ = app.emit(crate::rooms::ROOMS_EVENT, snapshot);
    }
    // 灯上那两格（信 / 聊）是按未读数算尺寸的（见 `lib.rs` 的
    // `lamp_mail_unread` / `lamp_chat_unread`）。两条流都不进 `Store`，
    // 所以没有任何既有推送会顺手重算布局 —— 漏了这一句的表现是「格子画
    // 出来了，但窗口还是旧高度，被裁掉」。上面已经放掉了锁再进这里。
    if outcome.changed || room_changed {
        crate::relayout_for_mail(app);
    }
    // 通知放在广播**之后**：横幅和灯要同时亮，而通知那一句要走系统 API，
    // 反过来做会让灯晚几十毫秒才变 —— 用户先看见横幅、再看见格子，很怪。
    if outcome.fresh > 0 {
        announce(app, settings, &outcome);
    }
    outcome
}

/// 跑一拍。返回这一拍的两件事（见 [`Poll`]）：状态变没变、新到了几条。
fn poll_once(config: &CallMeConfig, state: &SharedCallMe) -> Poll {
    // 模拟留言占位期间不拉真服务器。用户填了真地址就立刻交还控制权：清掉假数据、
    // 让这一拍走正常逻辑，免得 dev 面板用完忘了清、把真留言永久挡在外面。
    {
        let mut current = state.lock().expect("callme state poisoned");
        if current.dev_hold {
            if !config.enabled() {
                return Poll::default();
            }
            current.dev_hold = false;
            current.messages.clear();
            current.sources.clear();
            // 交还控制权本身算一次变化（页面要重画），但**不是新留言** ——
            // 清掉的那几条是假数据，拿它们弹通知就是替开发者通知自己。
            return Poll { changed: true, ..Poll::default() };
        }
    }

    if !config.enabled() {
        let mut current = state.lock().expect("callme state poisoned");
        if !current.enabled && current.sources.is_empty() && current.messages.is_empty() {
            return Poll::default();
        }
        current.enabled = false;
        current.ok = false;
        current.error = None;
        current.sources.clear();
        current.messages.clear();
        return Poll { changed: true, ..Poll::default() };
    }

    // 地址换了就先把缓存清空 —— 见 `origin` 字段的注释。清完 `after` 自然是 0，
    // 等于「对着新服务器从头拉最近一页」，这正是换服务器时想要的。
    let base = endpoint(&config.url);
    let switched = {
        let mut current = state.lock().expect("callme state poisoned");
        reorient(&mut current, &base)
    };

    // 只有拿到缓存里最大的 seq 才需要读锁；网络 I/O 一律在锁外。
    let after = {
        let current = state.lock().expect("callme state poisoned");
        current.messages.last().map(|message| message.seq)
    };

    let started = Instant::now();
    let fetched = fetch_messages(&base, &config.token, after)
        .and_then(|messages| fetch_sources(&base, &config.token).map(|sources| (messages, sources)));
    let latency_ms = started.elapsed().as_millis() as u64;

    let mut current = state.lock().expect("callme state poisoned");
    match fetched {
        Ok((messages, sources)) => {
            // **首拉不通知**：`after` 为空意味着缓存里本来就什么都没有（刚启动、
            // 刚换服务器、刚重新启用），这一页里全是历史 —— 弹出来就是
            // 「刚打开应用，收到 200 条新留言」。历史留言的归属是灯上那格未读数。
            let first_load = after.is_none();
            let latest = messages.iter().max_by_key(|message| message.seq).cloned();
            let before_len = current.messages.len();
            let was_ok = current.ok;
            merge_messages(&mut current.messages, &messages);
            let sources_changed = current.sources != sources;
            current.sources = sources;
            current.enabled = true;
            current.ok = true;
            current.last_ok_ms = now_ms();
            current.latency_ms = latency_ms;
            current.error = None;
            let changed =
                current.messages.len() != before_len || sources_changed || !was_ok || switched;
            // 名字从**这一拍刚拿到**的 sources 里找：留言自己只带 `source_id`，
            // 而来源可能已经被彻底删掉 —— 那时就没有名字可写，正文只留摘要。
            let latest_label = latest.as_ref().and_then(|message| {
                current
                    .sources
                    .iter()
                    .find(|source| source.id == message.source_id)
                    .map(|source| source.label.clone())
            });
            Poll {
                changed,
                fresh: if first_load { 0 } else { messages.len() },
                latest,
                latest_label,
            }
        }
        Err(error) => {
            let changed =
                switched || current.ok || current.error.as_deref() != Some(error.as_str());
            current.enabled = true;
            current.ok = false;
            current.latency_ms = latency_ms;
            current.error = Some(error);
            Poll { changed, ..Poll::default() }
        }
    }
}

/// 新留言到了就弹一条系统通知。
///
/// 三道闸门（见 [`should_notify_notes`]）全部**现读设置**，不看这一圈开头读到的
/// 那份：用户在 15 秒的间隔里改开关是常态，拿旧值等于替他做决定。
fn announce(app: &tauri::AppHandle, settings: &crate::SharedSettings, outcome: &Poll) {
    let live = settings.lock_or_recover().clone();
    if !should_notify_notes(live.notify, live.notify_mail, crate::alerts::quiet_now(app), outcome.fresh)
    {
        return;
    }
    let lang = crate::current_lang(app);
    // 最新那条的正文压成一行。取不到（理论上不会有：`fresh > 0` 就一定有 latest）
    // 时留空 —— 只发标题也比不发强。
    let text = outcome
        .latest
        .as_ref()
        .map(|message| excerpt(&message.text))
        .unwrap_or_default();
    crate::alerts::send_note(
        app,
        &crate::lang::mail_title(lang, outcome.fresh),
        &crate::lang::mail_body(lang, outcome.latest_label.as_deref(), &text),
        live.sound,
    );
}

/// 这一拍该不该弹通知。
///
/// 四个条件**全部**成立才弹，每一个都对应一类「不弹才对」的情形：
///
/// - `notify` 关着 —— 用户说了不要系统通知。留言这条**共用那个总开关**，而不是
///   自成一套：让一个写着「需要时弹通知」的开关漏掉某条通路，比多一个开关更让人
///   恼火（「我明明关了，它还在弹」）。
/// - `notify_mail` 关着 —— 用户只要留言、不要打扰。灯上那格和留言页照旧工作，
///   这条开关管的只是「要不要叫醒你」。
/// - `quiet`（勿扰时段）—— 不弹，也**不补发**：早上睁眼面对一夜的横幅，正是勿扰
///   想避免的（和 `alerts::decide_alert` 同一条理由）。
/// - `fresh == 0` —— 这一拍没有新留言。
///
/// 抽成纯函数是为了能钉住这四条：`announce` 要 `AppHandle`，测试里造不出来。
fn should_notify_notes(notify: bool, notify_mail: bool, quiet: bool, fresh: usize) -> bool {
    notify && notify_mail && !quiet && fresh > 0
}

/// 通知正文里的摘要最多几个**字符**。
const EXCERPT_CHARS: usize = 60;

/// 把一条留言压成横幅上那一行。
///
/// 两件事，都是被通知的显示方式逼出来的：
///
/// - **压平空白**：横幅把换行当空格甚至直接丢掉，一条多行留言会在半句话中间断开
///   再接上下一段的开头，读起来像乱码。所有连续空白压成一个空格。
/// - **按字符截，不按字节**：中文一个字三个字节，按字节切会把最后一个字劈成半个
///   （横幅上是一个方块）。按 `chars()` 取前 [`EXCERPT_CHARS`] 个，超了补省略号。
fn excerpt(text: &str) -> String {
    let flat = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if flat.chars().count() <= EXCERPT_CHARS {
        return flat;
    }
    let mut cut: String = flat.chars().take(EXCERPT_CHARS).collect();
    cut.push('…');
    cut
}

/// 记下这一拍打的是哪台服务器；地址变了就把缓存清空并返回 `true`。
///
/// 这看起来像个细节，其实是**换服务器时唯一不撒谎的做法**：`seq` 由各台服务器
/// 自己发号，本机服务今天才起（seq 从 1 开始），VPS 上已经有了 300 条 —— 不清
/// 就会把两边的留言按 seq 交叉拼在一起，而且 `after=<旧的最大 seq>` 会让新服务器
/// 直接跳过它自己的前几条。
fn reorient(current: &mut CallMeState, base: &str) -> bool {
    if current.origin == base {
        return false;
    }
    let had_data = !current.messages.is_empty() || !current.sources.is_empty() || current.ok;
    current.origin = base.to_string();
    current.messages.clear();
    current.sources.clear();
    current.ok = false;
    current.last_ok_ms = 0;
    current.error = None;
    had_data
}

/// 把服务端的一页合并进缓存：按 `seq` 去重（首拉 / 重装后重新拉最近 200 条，
/// 会和已有的重叠），只留最新 `MAX_CACHED` 条。
pub fn merge_messages(cached: &mut Vec<MessageView>, incoming: &[MessageView]) {
    let mut by_seq: BTreeMap<u64, MessageView> = cached
        .iter()
        .cloned()
        .map(|message| (message.seq, message))
        .collect();
    for message in incoming {
        by_seq.insert(message.seq, message.clone());
    }
    let mut merged: Vec<MessageView> = by_seq.into_values().collect();
    if merged.len() > MAX_CACHED {
        let drop = merged.len() - MAX_CACHED;
        merged.drain(..drop);
    }
    *cached = merged;
}

/// 开发者面板传进来的一条模拟留言。文案由前端按语言生成，Rust 不掺 i18n。
#[derive(Debug, Deserialize)]
pub struct DevMessage {
    pub title: Option<String>,
    pub text: String,
    pub agent: Option<String>,
    pub context: Option<String>,
}

/// 模拟留言的来源 id 前缀。清空时整批撤掉，不碰真服务器的数据。
pub const DEV_SOURCE_PREFIX: &str = "dev:";

/// 用一组假留言占位。返回新快照，广播 `CALLME_EVENT` 是调用方的事 ——
/// 和 `poll_once` 的分工保持一致：这里只改状态，不碰事件。
pub fn inject_dev(shared: &SharedCallMe, incoming: Vec<DevMessage>) -> CallMeState {
    let mut current = shared.lock().expect("callme state poisoned");
    let now = now_ms();
    current.dev_hold = true;
    current.messages.clear();
    current.sources.clear();
    current.enabled = true;
    current.ok = true;
    current.error = None;
    current.last_ok_ms = now;
    current.latency_ms = 0;
    current.origin.clear();

    for (index, item) in incoming.into_iter().enumerate() {
        let seq = (index + 1) as u64;
        let id = format!("{}{}", DEV_SOURCE_PREFIX, seq);
        current.sources.push(SourceView {
            id: id.clone(),
            label: item.agent.clone().unwrap_or_else(|| format!("Dev {}", seq)),
            note: None,
            token: String::new(),
            link: String::new(),
            created_ms: now,
            revoked: false,
            auto_label: false,
            total: 1,
            today: 1,
            last_received_ms: now,
        });
        current.messages.push(MessageView {
            seq,
            id: format!("dev-message-{}", seq),
            source_id: id,
            // 三条留言拉开时间，界面上的「多久以前」才有东西可显示
            received_ms: now.saturating_sub((index as u64) * 90_000),
            title: item.title,
            text: item.text,
            agent: item.agent,
            context: item.context,
        });
    }
    current.clone()
}

/// 撤掉模拟留言。不该留下半套状态：`enabled` 也跟着回 false，
/// 否则「留言」页会显示「已连接」却一条真留言都没有。
pub fn clear_dev(shared: &SharedCallMe) -> CallMeState {
    let mut current = shared.lock().expect("callme state poisoned");
    current.dev_hold = false;
    current.messages.clear();
    current.sources.clear();
    current.enabled = false;
    current.ok = false;
    current.error = None;
    current.last_ok_ms = 0;
    current.latency_ms = 0;
    current.origin.clear();
    current.clone()
}

/// 服务器地址归一化。与 `remote::endpoint` 同一套规矩，**但默认 https**：
/// 这是公网服务，不像多机中枢那样默认在局域网里。
pub fn endpoint(raw: &str) -> String {
    let trimmed = raw.trim().trim_end_matches('/');
    // 先去掉误粘的接口路径，再判 scheme
    let base = trimmed
        .strip_suffix("/v1/callme")
        .unwrap_or(trimmed)
        .trim_end_matches('/');
    if base.starts_with("http://") || base.starts_with("https://") {
        base.to_string()
    } else {
        format!("https://{base}")
    }
}

// ---- HTTP ----

fn agent() -> ureq::Agent {
    let config = ureq::Agent::config_builder()
        .timeout_connect(Some(Duration::from_secs(3)))
        .timeout_per_call(Some(FETCH_TIMEOUT))
        .build();
    ureq::Agent::new_with_config(config)
}

pub(crate) fn http_get(url: &str, token: &str) -> Result<String, String> {
    let mut request = agent()
        .get(url)
        .header(
            "User-Agent",
            &format!("signalhub-callme/{}", env!("CARGO_PKG_VERSION")),
        );
    if !token.is_empty() {
        request = request.header("Authorization", &format!("Bearer {token}"));
    }
    let mut response = request.call().map_err(|err| friendly(&err))?;
    response
        .body_mut()
        .with_config()
        .limit(2 * 1024 * 1024)
        .lossy_utf8(true)
        .read_to_string()
        .map_err(|err| short_error(&err.to_string()))
}

fn http_post(url: &str, token: &str, body: Option<&str>) -> Result<String, String> {
    let request = agent()
        .post(url)
        .header(
            "User-Agent",
            &format!("signalhub-callme/{}", env!("CARGO_PKG_VERSION")),
        )
        .header("Authorization", &format!("Bearer {token}"))
        .header("Content-Type", "application/json");
    let response = match body {
        Some(body) => request.send(body),
        None => request.send(""),
    };
    let mut response = response.map_err(|err| friendly(&err))?;
    response
        .body_mut()
        .with_config()
        .limit(1024 * 1024)
        .lossy_utf8(true)
        .read_to_string()
        .map_err(|err| short_error(&err.to_string()))
}

/// 发一条可能会被业务拒绝的写请求（聊天室发言等）：**非 2xx 也把状态码和正文
/// 带回来**。`http_post` 把 4xx/5xx 变成只有状态码的 Err，正文拿不到；发言要
/// 把服务器写好的 `{error, message, retry_after_secs}`（比如每小时限速还要等
/// 几秒、正文太长）原样翻给用户，不能只剩一句 `HTTP 429`。
pub(crate) fn http_post_checked(
    url: &str,
    token: &str,
    body: &str,
) -> Result<(u16, String), String> {
    let config = ureq::Agent::config_builder()
        .timeout_connect(Some(Duration::from_secs(3)))
        .timeout_per_call(Some(FETCH_TIMEOUT))
        .http_status_as_error(false)
        .build();
    let agent = ureq::Agent::new_with_config(config);
    let mut response = agent
        .post(url)
        .header(
            "User-Agent",
            &format!("signalhub-callme/{}", env!("CARGO_PKG_VERSION")),
        )
        .header("Authorization", &format!("Bearer {token}"))
        .header("Content-Type", "application/json")
        .send(body)
        .map_err(|err| friendly(&err))?;
    let status = response.status().as_u16();
    let text = response
        .body_mut()
        .with_config()
        .limit(1024 * 1024)
        .lossy_utf8(true)
        .read_to_string()
        .map_err(|err| short_error(&err.to_string()))?;
    Ok((status, text))
}

fn fetch_messages(base: &str, token: &str, after: Option<u64>) -> Result<Vec<MessageView>, String> {
    let url = match after {
        Some(after) => format!("{base}/v1/callme/messages?after={after}&limit={PAGE}"),
        // 首拉（或重装后）没有游标：取最近一页，让页面一打开就有东西读。
        None => format!("{base}/v1/callme/messages?limit={PAGE}"),
    };
    let body = http_get(&url, token)?;
    let page: MessagesPage = serde_json::from_str(&body).map_err(|err| {
        format!(
            "服务器的应答不是 Call Me 的格式：{}（确认地址填的是服务器，而不是别的服务）",
            short_error(&err.to_string())
        )
    })?;
    Ok(page.messages)
}

fn fetch_sources(base: &str, token: &str) -> Result<Vec<SourceView>, String> {
    let body = http_get(&format!("{base}/v1/callme/sources"), token)?;
    let parsed: SourcesPage = serde_json::from_str(&body)
        .map_err(|err| format!("来源列表解析失败：{}", short_error(&err.to_string())))?;
    Ok(parsed.sources)
}

/// 「测试连接」：先探健康检查（不需要 token），再拉来源（验证 token）。
pub fn probe(url: &str, token: &str) -> Probe {
    let started = Instant::now();
    let base = endpoint(url);
    let health = match http_get(&format!("{base}/v1/callme/health"), "") {
        Ok(body) => body,
        Err(error) => {
            return Probe {
                ok: false,
                latency_ms: started.elapsed().as_millis() as u64,
                error: Some(error),
                ..Probe::default()
            };
        }
    };
    let version = serde_json::from_str::<Health>(&health)
        .ok()
        .and_then(|health| health.version);
    match fetch_sources(&base, token) {
        Ok(sources) => Probe {
            ok: true,
            latency_ms: started.elapsed().as_millis() as u64,
            error: None,
            version,
            sources: sources.len(),
        },
        Err(error) => Probe {
            ok: false,
            latency_ms: started.elapsed().as_millis() as u64,
            error: Some(error),
            version,
            sources: 0,
        },
    }
}

pub fn add_source(
    url: &str,
    token: &str,
    label: &str,
    note: Option<&str>,
) -> Result<SourceView, String> {
    let base = endpoint(url);
    let body = serde_json::to_string(&serde_json::json!({
        "label": label,
        "note": note,
    }))
    .map_err(|err| err.to_string())?;
    let response = http_post(&format!("{base}/v1/callme/sources"), token, Some(&body))?;
    serde_json::from_str::<SourceView>(&response)
        .map_err(|err| format!("服务器没有返回新链接：{}", short_error(&err.to_string())))
}

/// 来源管理动作共用一个 POST 子路径（服务器为什么不用 DELETE/PATCH，见
/// `server/src/http.rs` 的路由注释）。桌面端也就只需要一套 `http_post`。
fn source_action(
    url: &str,
    token: &str,
    id: &str,
    action: &str,
    body: Option<&str>,
) -> Result<(), String> {
    let base = endpoint(url);
    http_post(
        &format!("{base}/v1/callme/sources/{id}/{action}"),
        token,
        body,
    )
    .map(|_| ())
}

pub fn revoke_source(url: &str, token: &str, id: &str) -> Result<(), String> {
    source_action(url, token, id, "revoke", None)
}

/// 改名。用户手改过的名字不再被第一条留言的标题覆盖（服务器 `rename` 会清
/// `auto_label`），所以这里只发 `label`，备注仍留给智能体回填。
pub fn rename_source(url: &str, token: &str, id: &str, label: &str) -> Result<(), String> {
    let body = serde_json::to_string(&serde_json::json!({ "label": label }))
        .map_err(|err| err.to_string())?;
    source_action(url, token, id, "rename", Some(&body))
}

/// 彻底删除：链接立刻失效，位置也让出来；已收留言由服务器保留。
pub fn delete_source(url: &str, token: &str, id: &str) -> Result<(), String> {
    source_action(url, token, id, "delete", None)
}

/// 撤销误吊销。有效链接已达上限时服务器会拒绝。
pub fn restore_source(url: &str, token: &str, id: &str) -> Result<(), String> {
    source_action(url, token, id, "restore", None)
}

/// 彻底删除一条已收到的留言：服务端重写 `messages.jsonl`，原文真的抹掉。
/// 幂等（服务器那边找不到也回 200）；失败时把服务器的 `message` 翻出来。
pub fn delete_message(url: &str, token: &str, seq: u64) -> Result<(), String> {
    let base = endpoint(url);
    let (status, raw) = http_post_checked(
        &format!("{base}/v1/callme/messages/{seq}/delete"),
        token,
        "{}",
    )?;
    if !(200..300).contains(&status) {
        if status == 401 {
            return Err(
                "服务器拒绝了 token —— 核对服务器上的 CALLME_ADMIN_TOKEN，客户端里填一样的"
                    .to_string(),
            );
        }
        let detail = serde_json::from_str::<serde_json::Value>(&raw)
            .ok()
            .and_then(|value| {
                value
                    .get("message")
                    .and_then(|message| message.as_str())
                    .map(str::to_string)
            })
            .map(|message| message.trim().to_string())
            .filter(|message| !message.is_empty());
        return Err(detail.unwrap_or_else(|| format!("服务器返回 HTTP {status}")));
    }
    Ok(())
}

// ---- 已读 ----

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct ReadFile {
    #[serde(default)]
    per_source: BTreeMap<String, u64>,
}

fn read_path() -> Option<PathBuf> {
    crate::config::data_dir()
        .ok()
        .map(|dir| dir.join("callme_read.json"))
}

fn load_read_at(path: &Path) -> BTreeMap<String, u64> {
    let Ok(raw) = std::fs::read_to_string(path) else {
        return BTreeMap::new();
    };
    serde_json::from_str::<ReadFile>(&raw)
        .map(|file| file.per_source)
        .unwrap_or_default()
}

fn save_read_at(path: &Path, map: &BTreeMap<String, u64>) -> Result<(), String> {
    let body = serde_json::to_string_pretty(&ReadFile {
        per_source: map.clone(),
    })
    .map_err(|err| err.to_string())?;
    crate::config::atomic_write(path, &body, Some(0o600))
        .map_err(|err| format!("记不住已读状态：{err}"))
}

pub fn load_read() -> BTreeMap<String, u64> {
    read_path()
        .map(|path| load_read_at(&path))
        .unwrap_or_default()
}

/// 未读条数。判据与前端 `lib/callme.ts::unreadCount` **逐字一致**
/// （`seq > 该来源的已读游标`），因为这两个数会同时出现在界面上：灯上那一格写
/// 3，收件箱页签上也得写 3。两处各写一份迟早差一条。
///
/// 这里只读、不加锁以外的事：调用方通常在广播之后算它（见 `lib.rs` 的
/// `lamp_mail_unread`），不能持着这把锁再去拿设置或状态机的锁。
pub fn unread(state: &SharedCallMe) -> usize {
    let current = state.lock().expect("callme state poisoned");
    current
        .messages
        .iter()
        .filter(|message| {
            message.seq > current.read.get(&message.source_id).copied().unwrap_or(0)
        })
        .count()
}

/// 把某个来源读到第 `seq` 条。**只前进不后退**：连点两下「全部已读」也不该
/// 把更早的读数改小。
pub fn mark_read(state: &SharedCallMe, source_id: &str, seq: u64) -> Result<(), String> {
    let path = read_path().ok_or("找不到 ~/.signalhub 目录")?;
    mark_read_at(state, &path, source_id, seq)
}

fn mark_read_at(
    state: &SharedCallMe,
    path: &Path,
    source_id: &str,
    seq: u64,
) -> Result<(), String> {
    let mut current = state.lock().expect("callme state poisoned");
    let previous = current.read.get(source_id).copied().unwrap_or(0);
    if seq <= previous {
        return Ok(());
    }
    current.read.insert(source_id.to_string(), seq);
    let map = current.read.clone();
    drop(current);
    save_read_at(path, &map)
}

// ---- 小工具 ----

#[derive(Debug, Deserialize)]
struct MessagesPage {
    #[serde(default)]
    messages: Vec<MessageView>,
}

#[derive(Debug, Deserialize)]
struct SourcesPage {
    #[serde(default)]
    sources: Vec<SourceView>,
}

#[derive(Debug, Deserialize)]
struct Health {
    #[serde(default)]
    version: Option<String>,
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis() as u64)
        .unwrap_or(0)
}

/// 把错误翻译成「人话」，和 `remote::friendly` 同一套语气。
fn friendly(err: &ureq::Error) -> String {
    match err {
        ureq::Error::StatusCode(401 | 403) => {
            "服务器拒绝了 token —— 核对服务器上的 CALLME_ADMIN_TOKEN，客户端里填一样的".to_string()
        }
        ureq::Error::StatusCode(404) => {
            "服务器上没有这个接口（版本不对？地址后面多写了路径？）".to_string()
        }
        ureq::Error::StatusCode(code) => format!("服务器返回 HTTP {code}"),
        ureq::Error::HostNotFound => "找不到服务器（域名写错，或者没解析）".to_string(),
        ureq::Error::Timeout(_) => "连接超时".to_string(),
        ureq::Error::Io(err) if err.kind() == std::io::ErrorKind::ConnectionRefused => {
            "服务器没有在这个端口监听（服务没起？端口写错？）".to_string()
        }
        ureq::Error::ConnectionFailed => {
            "连不上（域名 / 证书 / 防火墙哪一环？）".to_string()
        }
        ureq::Error::BadUri(uri) => format!("地址不合法：{uri}"),
        other => short_error(&other.to_string()),
    }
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

    #[test]
    fn endpoint_normalizes() {
        assert_eq!(endpoint("https://callme.example.com"), "https://callme.example.com");
        assert_eq!(endpoint("https://callme.example.com/"), "https://callme.example.com");
        assert_eq!(
            endpoint("  https://callme.example.com/v1/callme  "),
            "https://callme.example.com"
        );
        assert_eq!(endpoint("callme.example.com"), "https://callme.example.com");
        assert_eq!(endpoint("http://10.0.0.2:8080"), "http://10.0.0.2:8080");
        // 明确写 http 的不升级 —— 本地调试常常就是 http
        assert_eq!(endpoint("http://127.0.0.1:8080/"), "http://127.0.0.1:8080");
    }

    #[test]
    fn merge_dedupes_and_sorts() {
        let mut cached = vec![message(1, "a"), message(2, "b")];
        merge_messages(&mut cached, &[message(2, "b2"), message(3, "c")]);
        assert_eq!(cached.len(), 3);
        assert_eq!(cached[0].text, "a");
        assert_eq!(cached[1].text, "b2", "同 seq 以新到的为准");
        assert_eq!(cached[2].seq, 3);
    }

    #[test]
    fn switching_servers_drops_the_cache() {
        let mut state = CallMeState {
            enabled: true,
            ok: true,
            last_ok_ms: 42,
            messages: vec![message(1, "a"), message(2, "b")],
            sources: vec![SourceView {
                id: "a".into(),
                ..SourceView::default()
            }],
            origin: "http://127.0.0.1:43877".into(),
            ..CallMeState::default()
        };

        // 同一个地址：一拍不动（否则每次轮询都会把列表清空再拉回来）
        assert!(!reorient(&mut state, "http://127.0.0.1:43877"));
        assert_eq!(state.messages.len(), 2);
        assert_eq!(state.last_ok_ms, 42);

        // 换了服务器：缓存必须清掉 —— seq 只在同一台机器内单调
        assert!(reorient(&mut state, "https://callme.example.com"));
        assert!(state.messages.is_empty());
        assert!(state.sources.is_empty());
        assert!(!state.ok);
        assert_eq!(state.last_ok_ms, 0);
        assert_eq!(state.origin, "https://callme.example.com");

        // 空状态换地址没什么可清，不该触发一次多余的广播
        assert!(!reorient(&mut state, "https://other.example.com"));
    }

    #[test]
    fn merge_keeps_newest() {
        let mut cached: Vec<MessageView> = (1..=MAX_CACHED as u64).map(|i| message(i, "old")).collect();
        merge_messages(&mut cached, &[message(MAX_CACHED as u64 + 1, "new")]);
        assert_eq!(cached.len(), MAX_CACHED);
        assert_eq!(cached.last().unwrap().seq, MAX_CACHED as u64 + 1);
        assert_eq!(cached[0].seq, 2, "最旧的一条被丢掉");
    }

    #[test]
    fn read_state_roundtrip() {
        let dir = std::env::temp_dir().join(format!(
            "signalhub-callme-read-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("callme_read.json");

        let mut map = BTreeMap::new();
        map.insert("source-a".to_string(), 12u64);
        save_read_at(&path, &map).unwrap();
        assert_eq!(load_read_at(&path), map);

        // 文件不存在 / 内容坏掉都退回空表，不 panic
        assert!(load_read_at(&dir.join("nope.json")).is_empty());
        std::fs::write(dir.join("bad.json"), "not json").unwrap();
        assert!(load_read_at(&dir.join("bad.json")).is_empty());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn mark_read_only_moves_forward() {
        let dir = std::env::temp_dir().join(format!(
            "signalhub-callme-mark-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("callme_read.json");

        let state = state();
        mark_read_at(&state, &path, "s", 10).unwrap();
        assert_eq!(state.lock().unwrap().read.get("s").copied(), Some(10));

        mark_read_at(&state, &path, "s", 4).unwrap();
        assert_eq!(
            state.lock().unwrap().read.get("s").copied(),
            Some(10),
            "读数不该后退"
        );

        mark_read_at(&state, &path, "s", 12).unwrap();
        assert_eq!(state.lock().unwrap().read.get("s").copied(), Some(12));
        assert_eq!(load_read_at(&path).get("s").copied(), Some(12), "落盘了");

        let _ = std::fs::remove_dir_all(&dir);
    }

    fn dev_message(text: &str, agent: Option<&str>) -> DevMessage {
        DevMessage {
            title: Some(text.to_string()),
            text: text.to_string(),
            agent: agent.map(str::to_string),
            context: None,
        }
    }

    /// 未读数：`seq > 该来源的游标`。判据必须和前端 `unreadCount` 一致 ——
    /// 灯上写「3 条」而页签上写「2」，用户只会觉得这个数字是假的。
    #[test]
    fn unread_counts_messages_past_the_cursor() {
        let shared = state();
        {
            let mut current = shared.lock().unwrap();
            current.messages = vec![
                MessageView { seq: 1, source_id: "a".into(), ..Default::default() },
                MessageView { seq: 2, source_id: "a".into(), ..Default::default() },
                MessageView { seq: 5, source_id: "b".into(), ..Default::default() },
            ];
            current.read.insert("a".into(), 1);
        }
        assert_eq!(unread(&shared), 2, "a 的第 2 条 + b 的第 5 条");

        // 读完一条就少一条；**游标是按来源各自的**，读完 a 不影响 b。
        shared.lock().unwrap().read.insert("a".into(), 2);
        assert_eq!(unread(&shared), 1);

        // 还没读过的来源整段都算未读
        shared.lock().unwrap().read.clear();
        assert_eq!(unread(&shared), 3);
    }

    #[test]
    fn dev_inject_then_clear_restores_empty_state() {
        let shared = state();
        let injected = inject_dev(
            &shared,
            vec![
                dev_message("one", Some("assistant")),
                dev_message("two", None),
            ],
        );
        assert!(injected.dev_hold, "注入期间要挂起轮询，否则假留言活不过一拍");
        assert!(injected.enabled && injected.ok);
        assert_eq!(injected.messages.len(), 2);
        assert_eq!(injected.sources.len(), 2);
        assert!(injected
            .messages
            .iter()
            .all(|m| m.source_id.starts_with(DEV_SOURCE_PREFIX)));
        assert!(
            injected.messages[0].received_ms > injected.messages[1].received_ms,
            "两条留言要拉开时间，界面才有「多久以前」可显示"
        );

        let cleared = clear_dev(&shared);
        assert!(!cleared.dev_hold);
        assert!(cleared.messages.is_empty() && cleared.sources.is_empty());
        assert!(!cleared.enabled, "不能留下「已连接但没数据」的半套状态");
    }

    #[test]
    fn poll_without_config_keeps_dev_messages() {
        let shared = state();
        inject_dev(&shared, vec![dev_message("fake", None)]);
        // 没配服务器时 poll_once 本来会清空整个缓存；dev 占位必须挡住它
        assert!(!poll_once(&CallMeConfig::default(), &shared).changed);
        assert_eq!(shared.lock().unwrap().messages.len(), 1);
    }

    #[test]
    fn poll_with_config_hands_back_from_dev_hold() {
        let shared = state();
        inject_dev(&shared, vec![dev_message("fake", None)]);
        let config = CallMeConfig {
            url: "http://127.0.0.1:1".to_string(),
            token: "token".to_string(),
            poll_ms: 15_000,
        };
        // dev_hold 分支在发请求之前就返回，所以这里不会真的去连那个端口
        assert!(poll_once(&config, &shared).changed);
        let current = shared.lock().unwrap();
        assert!(!current.dev_hold);
        assert!(current.messages.is_empty(), "填上真地址后模拟留言要让位");
    }

    /// 通知正文的摘要：压平空白 + **按字符**截断。
    ///
    /// 按字节切是这里最容易犯的错 —— 中文一个字三个字节，切在中间横幅上是个方块，
    /// 而 Rust 里只要用 `&text[..n]` 就会先 panic（边界不在字符上）。所以最后那条
    /// 断言盯的是「60 个完整的字 + 一个省略号」。
    #[test]
    fn an_excerpt_is_flattened_and_cut_on_char_boundaries() {
        assert_eq!(excerpt("  第一行\n\n第二行\t  "), "第一行 第二行");

        let short = "字".repeat(EXCERPT_CHARS);
        assert_eq!(excerpt(&short), short, "刚好够长不该被截");

        let long = "字".repeat(EXCERPT_CHARS + 1);
        let cut = excerpt(&long);
        assert_eq!(cut.chars().count(), EXCERPT_CHARS + 1, "60 个字 + 省略号");
        assert!(cut.ends_with('…'));
        assert_eq!(cut.matches('字').count(), EXCERPT_CHARS, "截出来的都是完整的字");
    }

    /// 四个条件缺一不可 —— 每一条都对应一类「不弹才对」的情形，见函数的注释。
    #[test]
    fn a_note_notification_needs_all_four_conditions() {
        assert!(should_notify_notes(true, true, false, 1), "该弹的情形");
        assert!(
            !should_notify_notes(false, true, false, 3),
            "系统通知总开关关着，留言这条也一起停"
        );
        assert!(!should_notify_notes(true, false, false, 3), "留言自己的开关关着");
        assert!(!should_notify_notes(true, true, true, 3), "勿扰时段不弹、也不补发");
        assert!(!should_notify_notes(true, true, false, 0), "没有新留言");
    }

    fn message(seq: u64, text: &str) -> MessageView {
        MessageView {
            seq,
            id: format!("id{seq}"),
            source_id: "s".to_string(),
            received_ms: seq,
            title: None,
            text: text.to_string(),
            agent: None,
            context: None,
        }
    }
}
