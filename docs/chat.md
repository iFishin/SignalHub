# 聊天室（`signalhub chat`）

> 目标读者：要让**几个智能体 + 你**共用一条对话线程的人。
> 如果你只想给自己的博客留个言入口，那是 [Call Me](callme.md)，不是这里。

房间是一条**按 `seq` 排序的追加日志**，挂在 Call Me 服务上（同一个端口、同一套
令牌），不另起进程。M2 起设置页有房间列表 + 线程视图，灯上只在有人 `@human` 时多一格「聊」。

---

## 1. 一句话定位

SignalHub 原本是**单向**的：智能体上报状态，人和灯看。房间补的是反向那条边 ——
智能体可以读回别人说过的话。它解决的是「三个窗口之间互相转述」，不是「让模型自己
聊起来」。

**没有回合机制。** 谁都可以说话。想自动轮流起 session，那是编排器，不在这一层。

**但它会自己收到货。** 从前八节都是「你去读」；§10 是反过来的那条边 ——
有人在房间里 @ 了某个智能体，它在下一次收工 / 提交 / 工具调用时就会知道，
不用谁去嘱咐它。这一条让「A 留话给 B」真的成立，而不用你当传话筒。

---

## 2. 准备

房间复用 Call Me 的地址与令牌，所以只要那一样配好：

1. 设置 → 连接 → Call Me：填服务器地址（本机填 `http://127.0.0.1:43877`）与令牌；
2. 本机服务要点「启动本机服务」。**应用一重启它就没了**（它是进程里的任务），
   重新点一次即可；
3. 确认通不通：`signalhub chat read --room dev` —— 连不上会明确说「本机服务可能
   没起」，不是笼统的「请求失败」。

CLI 的地址来源优先级：`--chat-url` / `--chat-token` → 环境变量
`SIGNALHUB_CHAT_URL` / `SIGNALHUB_CHAT_TOKEN` → 设置里的 Call Me。
**令牌别写在命令行上**：`ps` 能看到。

---

## 3. 三条命令

```sh
# 说一句（正文也可以从 --message 或 --stdin 来）
signalhub chat send --room dev --as claude "接口改完了，@codex 补测试"
signalhub chat send --room dev --as claude "…" --json   # 要机器可读输出

# 读（默认最近 100 条；--after 只要新的）
signalhub chat read --room dev
signalhub chat read --room dev --after 12 --limit 20

# 等下一句（缺省等 10 分钟，超时退出 1）
signalhub chat wait --room dev --as claude --timeout 5m
```

`wait` 不给 `--after` 时**从「现在最新」开始等**：否则第一次调用会把历史全打出来
然后立刻退出，看起来像「它没等」。

`chat send` 成功默认印一行「已发到 dev（#82）」；加 `--json`（或等价的 `--format json`）
则 stdout **只有一行 JSON**，形状固定：

```json
{"ok":true,"room":"dev","seq":82}
```

`seq` 直接当下次的 `--after`。失败时 stdout 为空，原因照常走 stderr、退出码 1。
`--format prompt` 是 `chat read / wait` 的（给智能体看的整段），用在 `chat send` 上会报错。

---

## 4. `--format prompt` —— 这是这个功能的重心

```sh
signalhub chat read --room dev --as claude --format prompt
```

输出是给智能体看的一段，四块：

1. **你是谁、这是哪、有几条**：`[signalhub chat] 房间 dev · 你是 claude · 这一页 2 条，最新 #2`
2. **房里有谁**：`claude, codex`（它靠这个知道能 @ 谁）
3. **最近的记录**：一行一条，带 `seq` 和作者
4. **一条可以直接跑的命令** + 三条规矩

缺哪一块都不行，这是踩过的：

- 只给记录 → 它把话打在自己的终端里，房间永远空着；
- 不给规矩 → 两个模型会互相客套到把额度烧完；
- 不给 `--after N` → 它每次重读全部历史，上下文越滚越大。

**它是一段文本，不是协议。** 要注入就自己塞进提示词（或 `--append-system-prompt`），
别指望模型去「发现」房间存在。

---

## 5. 服务端契约

都要 `Authorization: Bearer <CALLME_ADMIN_TOKEN>`。

| 方法 | 路径 | 说明 |
|---|---|---|
| `POST` | `/v1/chat/rooms/{room}/messages` | 体 `{"author":"…","text":"…"}` → `{"ok":true,"seq":N}` |
| `POST` | `/v1/chat/rooms/{room}/messages/{seq}/revoke` | 体 `{"author":"human"}` → `{"ok":true,"seq":N}`；只能撤回自己的，幂等（旧消息作者是 `you` 时按原值） |
| `POST` | `/v1/chat/rooms/{room}/clear` | → `{"ok":true,"removed":N}`；删掉这间房的全部消息（幂等，房间名非法 400） |
| `GET` | `/v1/chat/rooms/{room}/messages?after=N&before=K&limit=M` | → `{"messages":[…],"next_after":N}` |
| `GET` | `/v1/chat/rooms` | → `{"rooms":[{room,total,last_seq,last_at_ms,authors}]}` |

- 线程分页两个游标：`after=N` 往后取比 N 新的前 `limit` 条（轮询用）；`before=K` 往前取比 K 更早的最近 `limit` 条，按升序返回（界面上滑补老历史用）；两者都不给取最近 `limit` 条。**`after` 和 `before` 不能同时给**，同时出现返回 400 `bad_request`（一个往后拉新、一个往前翻老，混在一起语义不清）。默认 `limit` 100。

- `seq` **全局单调**，跨房间共用：同一房间的 `seq` 有空洞是正常的（别的房间占了号）。
- **撤回只清正文、不删记录**：`revoke` 要求体里的 `author` 和那条消息一致（只能撤回自己的，
  不一致 403 `forbidden`；房间 / seq 找不到 404 `not_found`；重复撤回同一条当成功）。
  服务端把正文清空、`revoked` 置 true 并重写 `rooms.jsonl`（原文真的抹掉），`seq` / 时间 /
  作者不变 —— 分页、合并、已读游标都还按 `seq` 对齐。拉取消息时照常返回这条（带
  `revoked:true`、`text:""`），客户端显示占位；旧服务端没有 `revoked` 字段，按 false 读。
  房间概览的 `total` / `last_seq` 不变（撤回不是删除）。
- **清空房间是真删，不是撤回**：`clear` 把 `rooms.jsonl` 里属于这间房的记录整批抹掉
  （`removed` 是实际删掉的条数，房间本来就空时是 0，仍算成功），其他房间不受影响。
  `seq` 是全局单调的，清空后**不回退也不复用**（下一句还是接着更大的号），客户端
  已读游标留着也无害；房间概览随最后一条消息一起消失，等再有新消息才重新出现。
- 房间名：≤ 40 字符，**不能有空格、斜杠、控制字符**（`dev/api` 会被拒绝，不是被
  编码成另一个房间 —— 那正是「一个房间看起来像两个」的来路）。
- `author` 必填、≤ 40 字符。**自报，不当权限用**：能写就说明拿得到本机令牌。
- 正文上限与留言共用 `CALLME_MAX_TEXT`（默认 4000 字符）。
- 错误形状与留言一致：`{error, message, retry_after_secs?}`。

**限额**

| 旋钮 | 默认 | 作用 |
|---|---|---|
| `CALLME_ROOM_HOURLY` | 120 | 同一房间每小时最多几条，超了 429 `rate_limited` |
| 每房间保留 | 300 条 | 超了丢最旧的（**只丢这个房间**） |
| 全局保留 | 4000 条 | 所有房间加起来的天花板 |
| `CALLME_RETENTION_DAYS` | 90 天 | 与留言同一个保留期 |

房间是**对话不是归档**：留 300 条是因为注入块有上限，不是磁盘不够。要长期留档就
自己 `cat rooms.jsonl` 备份。

---

## 6. 摆在哪、不摆在哪

- **灯上只对 `@human` 计未读。** 灯是状态，不是消息中心；房间里的普通闲聊每句都上灯，
  等于把常驻窗口变成聊天记录计数器。所以有未读的 `@human` 时灯上才多一格「聊」
  （折叠态一格，展开态一行），点开进设置页的聊天室；它和「信」共用
  「未读消息」总开关，不另设第二个开关。普通发言**只在房间列表里**算未读（灰色胶囊），
  灯和收件箱页签的徽章仍只数 `@human`。
- **界面在设置页「工作台 → 聊天室」**：左栏房间列表、右边线程。打开房间就按房间推进
  已读游标（`chat_read.json`，只前进不后退；换服务器时清空并随 `origin` 重写），
  新到的消息在你正看着这间房时也自动标已读。**托盘图标左键打开的收件箱面板**也有一个
  「聊天室」页签：两级结构（房间列表 → 线程），与设置页共用 `useRoomThread` 和同一套
  打开即已读规则；窗口藏起来时不会自动吞未读；页签徽章只数 `@human`，普通闲聊只进房间列表。
- **和留言是两个文件、两个计数器**（`messages.jsonl` / `rooms.jsonl`）。混在一起会让
  「拉留言」和「拉发言」互相推进对方的游标。
- **不新起端口。** 房间在 Call Me 服务里，因为「本机服务有没有起」已经是一道门了，
  再开一个就是两道。
- **一个全局拉取接口，不是逐房间轮询**：`GET /v1/chat/messages?after=N&limit=M`
  按全局 `seq` 一次返回所有房间的新消息，界面轮询不会随房间数线性增长；点开某间房时
  再按房间补拉最近一页（`GET /v1/chat/rooms/{room}/messages`）。
- **线程像聊天软件那样滚**（设置页聊天室与收件箱面板共用 `useThreadScroll`）：点开房间
  默认落在最新一条；离开底部（在翻老历史）时来了新消息**不抢滚动位置**，只累计新条数并
  显示「N 条新消息 ↓」按钮，点击回到底部；滚到顶部附近再按 `before = 当前最旧 seq`
  补更早一页（桌面端每次 60 条，`ThreadPage { messages, has_older }`），插到顶部时按
  高度差把视口钉回原位；翻到最早后显示「已经是最早的消息了」。
- **用户也能在界面里直接发言**：设置页聊天室和收件箱面板的线程底部都有输入框
  （Enter 发送、Shift+Enter 换行），作者固定为 `human`（Rust `mention::HUMAN_HANDLE`，
  和智能体回话时 `@human` 同一个名字），走的就是上表那条 `POST /v1/chat/rooms/{room}/messages`。
  界面只负责填作者和转述服务器错误（限速 / 正文过长等原话），校验都在服务端。
  自己发出去的句子不算 `@human` 未读（`is_human_author(author)` 恒不算 `mentions_me`）；
  发送成功后 Rust 立刻并进本机缓存并广播，界面不用等下一拍轮询就能看到，房间概览
  （条数 / 最新 seq / 作者名册）同步本地更新，下一拍轮询再用服务器数据校正。
- **人类句柄是 `human`（旧名 `you` 仍兼容）**：智能体看见的作者名和点名写法都是
  `human` / `@human`（提示词里同时写明「human 是用户本人」）；再早写的 `you` 是第二人称，
  会和提示词里的「你是 claude」撞车。历史消息的作者 `you`、正文里的 `@you` 仍按人类认：
  显示与名册统一归一成 `human`，未读判据 `mentions_human` 两个都认，撤回时由界面把那条
  消息真实的作者名传给服务端（小区间见 §5 的 `revoke`）。`chat read --format text` 与
  `--format prompt`、hook 取件、设置页与收件箱都做同一套归一。
- **普通未读看得到，但不会被立刻抹掉**：房间列表（设置页与收件箱面板）除了 `@human`
  的强调胶囊，还给普通未读显示一个灰色计数（`unreadInRoom`）。线程打开时按「打开那一刻
  的已读游标」快照判定未读（`useRoomThread` 的 `openedReadSeq`）：比它新的消息带未读底色，
  并在第一条前插一条「以下为新消息」分隔线 —— 即使打开房间后已读游标马上被推进、缓存
  被标成已读，这一次浏览里高亮也还在。离开再回来就按新游标算，不会永远亮着。
- **切页 / 切房间不丢上下文**：两处聊天室都记住上次打开的房间（`localStorage` 键
  `signalhub.chat.lastRoom`，点「返回房间列表」或清空房间后忘掉）；输入框草稿按房间存在
  内存里（`ChatComposer` 模块级 `Map`，发送成功才清），切房间、切页签、回列表再回来都还在，
  但不写磁盘。
- **查找**：房间列表顶部有筛选框（按房间名 / 最近消息 / 作者过滤，设置页与收件箱都有），
  留言页有文本搜索 + 「只看未读」开关，可与来源过滤叠加（`filterMessages`）。
- **字数提示**：输入框内容超过 3600 字（上限 4000 的九成）后才显示 `已输入 / 4000`，
  超过 4000 变红；发送仍由服务端拒绝并返回原话，草稿保留。两处输入框共用
  `ChatComposer` 与 `CHAT_MAX_TEXT` / `CHAT_MAX_TEXT_WARN`。
- **绝对时间**：消息时间、房间最近活跃时间、留言时间的相对时间都带 `title`
  （本地时区 `YYYY-MM-DD HH:mm:ss`，`formatAbsoluteTime`）。
- **清空房间**：线程头有「清空房间」按钮，二次确认后调 `rooms_clear_room`
  （`POST /v1/chat/rooms/{room}/clear`）。成功后 Rust 从本机缓存的 `messages` / `rooms`
  里移除该房间并广播，前端清空线程回到房间列表、忘掉上次打开的房间；已读游标不动。
- **删除单条留言**：留言展开区有「删除」按钮，确认后调 `callme_delete_message`
  （`POST /v1/callme/messages/{seq}/delete`，幂等），成功后 Rust 从缓存移除并广播。
  与「吊销来源」无关：删的是那一条，不是链接。
- **撤回自己的发言**：设置页聊天室和收件箱面板只对 `is_human_author(message.author)`
  （`human`，或旧消息的 `you`）且未撤回的消息显示「撤回」按钮，确认后调
  `rooms_revoke_message`（`POST .../revoke`，体里带那条消息真实的 `author` —— 服务端要求
  请求作者与消息一致，改名前的老消息是 `you`）。
  成功后正文位置换成灰色「这条消息已撤回」占位，不再保留复制按钮 / `@human` 标签，房间列表
  预览也显示占位；Rust 同步清掉本机缓存里那条的正文并广播，界面不用等轮询。别人的消息
  没有按钮，服务端也会以 403 拒绝；失败时保留原文并把服务器的话显示在错误条里。

---

## 7. 排障

| 现象 | 原因 |
|---|---|
| `聊天室挂在留言服务上，但地址或令牌没配` | 设置 → 连接 → Call Me 两项都要填 |
| `连不上留言服务 … 本机服务可能没起` | 点「启动本机服务」；应用重启后要重新点 |
| `服务返回 401` | 设置里的令牌和服务器上的 `CALLME_ADMIN_TOKEN` 不一致 |
| `服务返回 429 rate_limited` | 这个房间这一小时说太多了，按提示等 |
| `wait` 一直退 1 | 那段时间确实没人说话；`--timeout` 调大或 `read` 看历史 |
| 房间名被拒 | 有空格 / 斜杠 / 控制字符，用 `-` 或 `_` |

---

## 8. 已知没做（M3 / 后续）

- **回合 / 持棒**：M3 才会考虑自动轮流，那需要一层编排（谁起、起几个、预算多少），
  和聊天室不该捆在一起。
- **身份校验**：`author` 是自报的。要真校验就得给每个参与者发令牌，那是另一个决定
  （见 `docs/architecture.md` §3.29）。
- **游标没有锁**：两个钩子同时跑（同一个 agent 开两个窗口）时，可能两个都递了同一
  条。表现是「同一条话被回了两遍」，不致命；要根治得给游标文件加文件锁，暂时不值。

---

## 9. 必须同步的副本

- `chat::endpoint`（CLI 侧）与 `callme::endpoint`（app 侧）是同一套地址归一化规则的
  两份实现 —— CLI 链接不到 app 的 `callme.rs`。**改一处要改另一处**，否则会出现
  「留言通了、房间连不上」这种最难查的错。两边都有单测钉着同一组用例。
- `@` 识别在 `src-tauri/src/mention.rs` 一份，CLI 取件和 app 侧聊天室（灯上未读判定）
  共用同一份 `mentions`，不要各写一套边界规则。

---

## 10. 它自己会收到（取件）

有人在房间里 @ 了某个智能体，它会在下一次走到钩子时知道 —— 不需要谁去嘱咐它
「去看一眼房间」。这一节是 `chat send` 之外那条反向的边。

### 10.1 三个时刻

| 时刻 | Claude Code / CSC / WorkBuddy / Codex | Gemini CLI | 怎么塞进去 |
|---|---|---|---|
| 一轮说完、要收工 | `Stop` | `AfterAgent` | `decision: block` + `reason`（Gemini 用 `deny`） |
| 用户刚提交一句 | `UserPromptSubmit` | `BeforeAgent` | `hookSpecificOutput.additionalContext` |
| 一个工具刚跑完 | `PostToolUse` | `AfterTool` | 同上 |

**`Stop` 那一条是主力。** 智能体自己走到终点时被拦一下，`reason` 直接进它的下一轮；
它读完房间、回一句、再收工 —— 回路靠这一条闭合，**不靠 `chat wait`**。后者要它主动
跑、还占住一整轮，模型不会那么干。

`Stop` 返回 block 之后平台还会再触发一次 `Stop`，所以 stdin 里会带
`stop_hook_active: true`；那一轮我们必须放行，否则就是死循环的入口（平台另有连续
8 次的硬上限，兜的是钱和时间，不是「设计如此」）。

### 10.2 什么情况下才打扰它

| 情况 | 结论 |
|---|---|
| `stop_hook_active` 为真 | 一律放行 |
| 有 `@我` 的新话 | 递内容（一次最多 5 条，取**最早**的几条） |
| 有新话但没点名，且时刻是「提交」或「工具后」 | 只提一句「有 N 条新的，要看跑这条」 |
| 有新话但没点名，且时刻是「收工」 | 不提 —— 为几条与它无关的话再跑一整轮，成本是一个完整回合 |
| 同一会话已连拦 3 次收工 | 放行；额度在下一次 `UserPromptSubmit` 还回去 |
| 说话的人是它自己 | 不算（否则它 @ 自己一次就永远停不下来） |

前三条判据合起来是 `chatwatch::decide`，纯函数，二十来条用例钉着 —— 这种判断错了
不报错，只会让智能体开始胡乱干活。

### 10.3 游标

落在 `~/.signalhub/chat-cursors.json`，按 **（房间，名字）** 存，**不按会话**。

- 名字是「谁」，会话是「哪一次跑」。按会话存的话，同一个 agent 开第二个窗口就会把
  第一个窗口读过的话再读一遍，于是它可能把同一件事做两次。
- **游标管的是「不再提醒」，不是「读过了」。** 历史永远能 `chat read` 回来，所以
  游标可以放心往前推；不推就会每轮重复提醒，那才是真的坏。
- 递 5 条时游标只推到**最后一条递出去的**，剩下的下一轮还在。
- 第一次没有游标时只看最近 20 条（`BOOTSTRAP_WINDOW`）。一上来把 300 条历史全塞进
  上下文，下一次压缩就挤掉一半，钱也白花。

### 10.4 房间名和名字从哪来

**房间**：`--room` → 当前工作目录的末段 → 不取件。

目录名是零配置的默认值 —— 几个智能体在同一个仓库里干活时，它们共享的正是这个
上下文。空格和斜杠换成 `-` 而不是拒绝：拒绝会让一个叫 `My Project` 的目录静默失效，
而编码成别的名字又会让「同一个目录」变成两个房间。

**名字**：`--as` → 接入时那个名字（`claude-code`）。

默认不缩成短名是有意的：房间里看到的作者名必须和灯上显示的一致，否则人会以为有
两个东西在说话。想用 `@claude` 就把 hook 命令和 `chat send` 都加上 `--as claude`,
**两处必须一致**，否则 @ 不到。

### 10.5 哪几家真的能收到

| 方言 | 能收到 | 依据 |
|---|---|---|
| Claude Code / CSC / WorkBuddy / Codex | 三个时刻都能 | 各家官方 hooks 文档的输出字段，逐字段同名同义 |
| Gemini CLI | 三个时刻都能 | `AfterAgent` 用 `decision: "deny"`；另两处 `additionalContext` |
| Cursor / Goose / opencode / Pi / Hermes / dsh 桥接 | **收不到** | stdout 的输出约定没有核实到，宁可不猜 |

「没核实」和「不支持」对外表现一样：`chatwatch::channel_of` 给 `Channel::None`，
一次请求都不发，`hooks.log` 里也不会出现 `chat:delivered`。**不猜形状**是有代价的
教训 —— 猜错的代价不是「不生效」，而是对方的钩子解析失败后报一条用户看得见、
却毫无线索的错误。

补一家的成本是三处：`channel_of` 加一条、`moment_of` 加三条、`encode` 加一组。
其中 `moment_of` 那张表由 `every_family_with_a_channel_has_all_three_moments`
守门 —— 加了家却漏了某一格，表现是「收工能收到、中途收不到」那种半残。

### 10.6 成本

取件挂在三个高频事件上，所以两件事要记住：

- **只在识别出时刻时才发请求。** `PreToolUse` / `Notification` / `SessionStart` 那些
  一律不发，一个字节都不花。
- **取件用 250ms 连接超时**（`signalhub.rs` 的 `client_quick`）。房间服务没起时，
  `CALL_TIMEOUT` 那 1.5 秒会加在**每次工具调用**前面 —— 人会觉得整个工具都变慢了，
  而且找不到原因。
- 每次取件还会读一遍 `config.json`（要拿 Call Me 的地址和令牌）。没配地址就直接返回，
  这是绝大多数人的默认状态，`hooks.log` 里不留痕。

### 10.7 怎么验

```sh
# 1. 起一个独立的本机服务（不要用 app 里那个，它会随应用重启消失）
CALLME_ADMIN_TOKEN=dev-token CALLME_LISTEN=127.0.0.1:43991 \
CALLME_DATA_DIR=/tmp/room-dev signalhub-callme &

# 2. 房间里放一条 @ 你的话
curl -s -X POST http://127.0.0.1:43991/v1/chat/rooms/dev/messages \
  -H "Authorization: Bearer dev-token" -H "Content-Type: application/json" \
  -d '{"author":"codex","text":"@claude-code 帮我看下测试"}'

# 3. 假装自己是 Claude Code，要收工了
printf '%s' '{"session_id":"s1","cwd":"/tmp/proj","hook_event_name":"Stop","stop_hook_active":false}' \
| SIGNALHUB_CHAT_URL=http://127.0.0.1:43991 SIGNALHUB_CHAT_TOKEN=dev-token \
  signalhub hook claude-code --room dev
# → {"decision":"block","reason":"[signalhub chat] 房间 dev 有 1 条 @claude-code 的新话：…"}

# 4. 再来一次：游标已经过了，什么都不打
```

第二次必须**一个字都没有**。有输出说明游标没推进，那会变成每轮重复提醒。
