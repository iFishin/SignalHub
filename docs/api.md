# SignalHub 上报接口规范

本文档定义外部程序（智能体、脚本、CI 任务）向 SignalHub 推送状态的两种接口：**HTTP API** 和 **CLI**。CLI 是 HTTP 的瘦客户端，两者语义完全一致。

- 状态模型与聚合算法见 [architecture.md](./architecture.md#3-状态模型与聚合)
- 当前实现进度：**HTTP、CLI、hook 自动接线、§5 的降级通道均已实现并验证。**
- 本文件里的响应示例、状态码和 hook 配置样例是照着实现写的，两边应保持一致；改动接口时请同步这里。

---

## 1. 状态取值

`state` 字段的合法值（小写）：

| 值 | 视觉 | 含义 |
|---|---|---|
| `idle` | 绿、常亮 | 空闲，无任务 |
| `thinking` | 绿、快闪 | 正在推理 |
| `working` | 绿、慢闪 | 正在执行工具/任务 |
| `done` | 绿、常亮 + 亮脉冲 | 任务完成（默认 180 秒后该会话消失，可调） |
| `attention` | 黄、闪 | 需要关注 |
| `permission` | 红、闪 | 需要授权/确认 |
| `error` | 红、快闪 | 出错/阻塞 |
| `off` | 灰、熄灭 | 暂停该会话的监控 |

> **`stale` 和 `offline` 是聚合派生出来的，不能上报。** `GET /v1/state` 的
> `aggregate` 字段可能出现它们（`stale` = 有会话但不说话了，`offline` = 一个会话都
> 没有），但把它们当 `state` 上报会得到 400。它们是「观测到的结果」，不是外部程序
> 该声称的状态。
>
> **`off` 例外：它可以用。** 上报 `off` / `pause` / `paused` / `disabled` 等价于
> **清掉这个会话**（见 §3.4）—— 那是「我这边停了」的表达，和暂停全局监控是两回事。

**每个状态都有静默超时**，超时后会话转入 `stale`（「沉默」，仍然显示）而不是消失。所以「上报完就不管」是安全的：`thinking` 300 秒、`working` 180 秒、`idle` 600 秒、`permission` 600 秒、`attention`/`error` 300 秒、`done` 180 秒（到期直接消失）。转入 `stale` 后再保留 30 分钟才真正删除。这些默认值都能在「行为 → 静默超时」或「外观 → 逐个状态覆盖」里改（见 §2 的 `ttl_ms`）。

**静默超时是硬上限，`pid` 不能把它延长。** 带进程号的会话，探活只在两种情况下起作用：进程**没了**就立刻删除整个会话；这一帧**显式**声明了长任务（`ttl_ms ≥ 15 分钟`，见下一条）时到期续期。其余情况到点就转 `stale` —— 进程活着不等于在干活，一次 API 超时 / 卡在重试里的会话进程还好好的，灯必须说「它没动静了」而不是无限显示「执行中」。

**思考 / 执行不需要你自己估窗口**：钩子是按**事件**触发的，而模型思考、或跑一段没有工具调用的长回复时一个事件都不触发。180 / 300 秒盖得住一轮工具之后的思考与回答；真要跑得更久（一条要跑一小时的任务），显式传 `ttl_ms`（比如 `3600000`），把「多久算沉默」这件事交给自己决定。

**一次工具调用开始时会自动延长到 30 分钟。** 这一条不需要你做任何事，它补的是「3 分钟的 `working` 撑不过一次长构建」那个洞：`PreToolUse` 一到就代表「有个工具开始跑了，它跑完之前不会有别的事件」，所以这一帧会带上 `ttl_ms = 1800000`，并**允许探活续期**（命令式 hook 有没有 pid 都一样，两个键同时发）。工具**结束**的那一帧（`PostToolUse` 等）不延长，照旧用默认值 —— 那时若再无事件，就是真的卡住了，3 分钟后转灰。

**上面这些默认值不是写死的**：每个都能在设置 →「外观」→「逐个状态覆盖」的「停留时长」一列里改（`config.json` 里是 `styles.<状态>.ttl_ms`）。三级优先是 **显式 `ttl_ms` > 用户设的 > 上表的内置默认** —— 显式排在最前，是因为它来自**那一次调用**，比「我一般想让工作态活多久」更具体；反过来就会出现「设置里改过之后 `--ttl` 再也不生效」这种很难查的坑。改动只对**之后**的上报生效，不追溯已经亮着的牌。

**别名（`state` 与 `--state` 位置参数都接受）**，便于对接不同来源的事件名：

| 别名 | 归一化为 |
|---|---|
| `blocked`, `fail`, `failure`, `stuck` | `error` |
| `notification`, `needs_attention` | `attention` |
| `permission_request`, `needs_permission` | `permission` |
| `tool_done`, `tool_use`, `active` | `working` |
| `reasoning`, `processing` | `thinking` |
| `completed`, `complete`, `success` | `done` |
| `pause`, `paused`, `disabled` | `off` |

非法值一律返回 `400`（HTTP）或退出码 `1`（CLI），**不做静默忽略**——写错状态名却看到灯没反应是最难排查的一类问题。

优先级与默认 TTL 见 architecture.md §3.1。简言之：`error` > `permission` > `attention` > `working` > `thinking` > `done` > `idle`。

---

## 2. HTTP API

默认监听 `127.0.0.1`。端口优先取 **41320**，被占用则退到系统分配端口，**两种情况下实际端口都写入 `~/.signalhub/port`**。

### 2.1 鉴权

除 `/v1/health`、`/v1/hooks/{agent}` 和只读面板的页面本身（`GET /`）外，全部需要：

```
Authorization: Bearer <token>
```

`token` 是 app 首次启动生成的 32 字节随机串，写入 `~/.signalhub/token`（权限 `0600`）。

服务端对**跨源**请求一律拒绝：带 `Origin` 头、且那条头的**主机 + 端口**跟 `Host` 对不上的，直接 `401`。这挡住了「你浏览的某个网页偷偷 POST 到你本地端口」这类本地 CSRF 攻击 —— 跨站页面没有办法把自己的 `Origin` 写成我们的 `Host`。

**同源放行**（2026-11 起）：`Origin` 与 `Host` 一致时照常走 token 鉴权。放开的理由是手机审批（`docs/plan-approval.md` A4）—— 浏览器**同源 POST 也带 `Origin`**，一律拒绝的话面板上的按钮点不动。放开同源不等于放开鉴权：token 那一关照旧。`Origin: null`（沙箱 iframe、`file://`）一律当跨源。

> 注意 `Origin` 那一关挡不住 DNS rebinding（那时 `Origin` 和 `Host` 都来自攻击者的域名，两边一致）—— 挡住它的是 token，不是这一关。

### 2.2 端点

| 方法 | 路径 | 说明 | 鉴权 |
|---|---|---|---|
| GET | `/v1/health` | 存活探测 | 免 |
| GET | `/` | 只读 Web 面板的页面（见 §2.10；**默认关**，关着时 404） | 免（页面里没有数据） |
| POST | `/v1/hooks/{agent}` | HTTP 式 hook 的落点（见 §4.16） | 免（**只在绑回环时可用**） |
| GET | `/v1/state` | 当前聚合状态 + 会话列表 | 需要 |
| POST | `/v1/state` | 上报状态（`session` 在 body 里） | 需要 |
| POST | `/v1/sessions/{session}/state` | 上报状态（`session` 在路径里） | 需要 |
| DELETE | `/v1/sessions/{session}` | 清除某个会话 | 需要 |
| GET | `/v1/sessions` | 会话列表 | 需要 |
| POST | `/v1/monitor` | 全局暂停 / 恢复 | 需要 |
| POST | `/v1/approve/{agent}` | 从灯上审批的落点（认请求体形状，不认名字，见 §4.17） | 需要 |
| GET | `/v1/approvals` | 当前挂着的待审批列表（含 `danger` 分类） | 需要 |
| POST | `/v1/approvals/{id}` | 点「允许 / 拒绝」，拒绝可带理由（`{"decision":"deny","reason":"safer"}`） | 需要 |

> **`403` 的两种来源**：局域网访问打开时，`/v1/hooks/{agent}` 与两个审批端点都会返回它（前者是「给全网开的门」，后者是「审批只能在能确认是本机的时候做」）；另外 `/v1/hooks/{agent}` 对**带 `Origin` 头**的请求也回 403 —— 那条规则挡的是浏览器里的网页（免鉴权的那条路只能这么挡）。要 token 的那些端点回的是 `401`，跨源时也是 `401`。`/v1/hooks/{agent}` 对「不是 JSON / 没有 `hook_event_name`」的 body 回 `400`（§4.16）。

> axum 0.8 的路径参数写作 `/{session}`；0.7 写作 `/:session`。

### 2.3 `POST /v1/state`

请求体：

```json
{
  "state":   "working",
  "session": "abc123",
  "group":   "work",
  "agent":   "claude-code",
  "source":  "agent",
  "cwd":     "/Users/me/proj",
  "name":    "修登录",
  "message": "Bash: npm test",
  "ttl_ms":  300000,
  "pid":     48231
}
```

| 字段 | 类型 | 必填 | 默认 | 说明 |
|---|---|---|---|---|
| `state` | string | ✅ | — | 见 §1。`off` 等价于清除该会话 |
| `session` | string | | `"default"` | 会话标识。多智能体并行时用来区分 |
| `group` | string | | `"default"` | **归属的组**。灯球上每组一块牌（见 §2.9）。不传就归 `default`，单组用户完全不用管 |
| `agent` | string | | `"unknown"` | 上报方名字，用于 UI 归因（接入页的「最近上报」也按它记） |
| `source` | string | | `"agent"` | **信号源类型**：`agent` / `system` / `custom`。只影响「接入」页怎么分组（AI 智能体 / 系统 / 自定义），**不参与任何状态决策**。见 §2.3.1 |
| `cwd` | string | | `null` | 项目路径，UI 显示成项目名 |
| `name` | string | | `null` | **会话标题**，牌上优先用它（替代项目名）。内置接入不用你给 —— 从智能体的 `transcript_path` 里读用户改的会话名，见 §4.14。不传 = 沿用上一次记住的，不是「把名字清空」 |
| `message` | string | | `null` | 牌上显示的一行说明。**走 `signalhub hook` 时不用你给** —— 工具事件会自动生成一句，见 §4.14 |
| `ttl_ms` | number | | 按状态默认 | 覆盖默认过期时间；长任务显式传大值。**优先级最高** —— 用户可以在设置里改每个状态的停留时长，但显式传的值仍然压过它 |
| `pid` | number | | `null` | 上报方进程号。**一般不用传**，内置接入自动带上（见下）。服务端只用它判断「进程还在不在」：进程没了 → 立刻删掉这个会话；进程还在 → **不改变静默超时**（这一点常被误解，见下面那段）。Unix 用 `kill(pid, 0)`、Windows 用 `OpenProcess` + `WaitForSingleObject`，两个平台都生效 |

**`pid` 不是给「改状态」用的，也不是「进程活着就一直显示在干活」。** 带它的只有内置接入：Claude Code 的 hook 命令是 `SIGNALHUB_PID="$PPID" signalhub hook …`（`$PPID` 是被实测确认过的 claude 进程），opencode / Pi / Hermes 的插件把 `SIGNALHUB_PID` 设成自己的进程号，`signalhub run` 直接用自己的 pid。**走环境变量而不是新选项**：用户 PATH 上如果是旧版 CLI，它不认识新选项会把整条上报判成失败，而环境变量它根本不看。HTTP 上报、手写命令和其余几家 hook 都不带 —— 它们的「多久没事件」只能靠 TTL 判断（超时转 `stale`）。**别随手传一个 shell 的 pid**：那个 shell 退出之后，会话会被当成「进程没了」立刻清掉。

带 `pid` 的会话里，**只有显式声明了长任务的那一帧**（`ttl_ms ≥ 15 分钟`，内置 hook 的 `PreToolUse` 会自己带）才允许探活续期；其余情况 TTL 到期照旧转 `stale`。早先的规则是「pid 活着就续期」，结果是 API 超时 / 卡在重试里的会话永远显示「执行中」—— 那和用户看到的事实对不上，所以改掉了（见 `architecture.md` §3.35.37）。

响应 `200`：

```json
{ "ok": true, "aggregate": "working", "sessions": 2, "groups": 2, "changed": true }
```

返回聚合结果而非简单 `{"ok":true}`，好处是**一次 `curl` 调用就能看到全局状态**，调试体验显著更好。

#### 2.3.1 `source`：信号源不只有智能体

`source` 是**上报方自己声明**的一类，服务端**不做校验**（认不出来的值原样存下，界面把它归到「自定义」）—— 这样加一个新类别不需要两边同时升级。

| 值 | 谁该用它 | 在接入页落在哪 |
|---|---|---|
| `agent`（缺省） | 智能体的 hook（`signalhub hook <智能体>`） | 上面那张智能体表 |
| `system` | 内置采集器（会议中、备份中……），以及你自己盯系统状态的守护脚本 | 「系统信号源」 |
| `custom` | 你的脚本、`signalhub run` 包的命令、别的机器、手写的一条 curl | 「自定义」 |

`signalhub` 的缺省是这么定的（`--source` 永远优先）：

- `hook` 报的是 `agent`（这条命令就是给我们装进各家配置里的那条用的）；
- `run` 报的是 `custom`（包装器是用户自己的东西）；
- 手写的 `signalhub working` 按 `--agent` 推：是我们那 11 家的名字就算 `agent`，否则算 `custom`。

**它只管一件事**：接入页把「收到过上报、但不在智能体清单里」的那些分成两组显示，好让「系统采集器」和「我自己的脚本」不至于混在一起。灯的聚合、分组、TTL、通知全都与它无关 —— 所以填错、不填，灯的行为一模一样。

```bash
# 一个盯系统状态的脚本，声明自己是系统信号源
signalhub working --source system --agent backup-watch --group backup
```

### 2.4 `GET /v1/state`

```json
{
  "aggregate": "permission",
  "paused": false,
  "since_ms": 1697030400000,
  "message": "需要批准: rm -rf build",
  "last_done_ms": 1697030100000,
  "groups": [
    {
      "name": "work",
      "aggregate": "permission",
      "message": "需要批准: rm -rf build",
      "since_ms": 1697030400000,
      "stale_progress": null,
      "sessions": [
        {
          "id": "abc123",
          "state": "permission",
          "agent": "claude-code",
          "cwd": "/Users/me/proj",
          "name": "修登录",
          "message": "需要批准: rm -rf build",
          "age_ms": 4200,
          "stale_progress": null
        }
      ]
    }
  ]
}
```

顶层的 `aggregate` 是**所有组里最高的那个**——钩子、托盘都用它，与分组无关。系统通知另算：它看的是**排除掉静音组之后**的同一个东西（见 architecture.md §3.17），所以静音一组不会让托盘变色、也不会让钩子不触发。`message` 来自决定它的那个会话。

`last_done_ms` 是**最近一次「完成」的时刻**（epoch 毫秒），从没完成过是 `0`。它比任何一条会话都活得久：`done` 到期时是把会话整个删掉（不是转 `stale`），所以一个会话都没有之后，只有它还知道「刚干完活」。灯用它把空状态那句「没有智能体在上报」换成「刚完成 · N 分钟前」（十分钟之内，`JUST_FINISHED_MS`），有会话时**不看它**。进程重启后归零 —— 重启之后「刚才」已经无从谈起。

**`groups` 由服务端按优先级排好（最紧急在最前，平局按组名）。客户端不要再排** —— 灯球的窗口高度取决于「哪几块牌可见」，两边必须算出同一批。

每组自己的 `aggregate` 是组内取最高优先级；**唯一的例外**是用户从灯上右键给这一组手动设过状态：那条会话会在本组牌面上优先（否则组里只要有个 `working` / `permission` 的会话，手动设的状态就一点都看不出来），直到「清除该组的状态」或 12 小时 TTL 到期。全局 `aggregate` 不受这个覆盖影响，仍按普通优先级在所有会话里取最大值；告警判定也不看牌面、按会话取最大值，所以手动设状态不会把「等授权」的提醒吞掉。`since_ms` 是该组进入当前状态的时间，牌上的「已持续」由它算。

`stale_progress` 有值时（0.0–1.0，1.0 = 刚转 `stale`，0.0 = 即将被删除）灯球用它画细环：`ring` 形状下环的弧长就是它，所以一个沉默的组会眼看着自己的环一点点缩没。**它由服务端算好**，客户端不必复刻 TTL 常量——`age_ms` 是「距上次状态变化」，并不等于「沉默多久」。

它出现在两处：**组上的** `stale_progress`（取决定聚合那个会话的，灯上的圆点就是因为它才变 `stale`）和每个 `SessionView` 上的同名字段。灯球只用前者——它画的是每组的圆点，不是每路的。

**进度会自己往前走**：`sweep` 每 250ms 醒一次，进度跨过一档就再推一帧（分 16 档；宽限期是 30 分钟，所以**约每 112 秒一档**）。不分档而是每次 tick 都推的话，整段宽限期里灯球会一直重排；而常驻窗口每帧重排是这个项目一直在避免的事。

### 2.5 `POST /v1/monitor`

```json
{ "paused": true }
```

响应 `{ "ok": true, "paused": true }`。暂停期间 `GET /v1/state` 的 `aggregate` 恒为 `off`，但会话表原样保留，恢复后立即回到真实状态。

### 2.6 `DELETE /v1/sessions/{session}`

清除会话（智能体正常结束时应调用）。响应：

```json
{ "ok": true, "removed": true, "aggregate": "idle" }
```

会话不存在时 `removed: false` 且仍返回 `200`——清除是幂等操作，重复调用不该是错误。只有**非法状态值**才返回 `400`。

注意 `aggregate` 是清除**之后**重算的结果：如果还有别的会话在报状态，它可能仍是红或黄，而不是 `idle`。

`POST /v1/sessions/{session}/state` 的路径参数会**覆盖**请求体里的 `session` 字段，避免两处不一致时行为难以预测。

### 2.7 分组

上报时带一个 `group` 就是**一块牌**：

```bash
curl -s -X POST ... -d '{"state":"working","session":"a","group":"work"}'
curl -s -X POST ... -d '{"state":"error","session":"b","group":"ci"}'
```

于是灯球上出现两块牌（`ci` 在上，因为它更紧急），全局 `aggregate` 取两者里最高的 `error`。

命令行等价于 `signalhub working --session a --group work`。`--group` 只影响这一条上报；CLI 不认识组名，也不做任何校验 —— 和状态名一样，组名是上报方自己定的字符串。

- 不传 `group` 归 `default`，行为与不分组的版本完全一样。
- 组名由上报方自己定。**同一组的会话会一起聚合**，所以别把不同项目的会话塞进同一个组。
- 同一个会话换个组上报会把它挪过去（和状态一样是后写覆盖）。
- 组是**临时**的：组里最后一个会话消失（TTL 过期或 `DELETE`），这块牌就消失。没有「建组」这一步。

#### 兜底分组（`group_by`）

设置里的「分组方式」有三种取值。**没带 `group` 的上报**由服务端按它兜一个组名：

| 取值 | 一个组是什么 | 组名从哪来 |
|---|---|---|
| `none`（默认） | 所有上报归 `default` | —— |
| `cwd` | 一个工作目录 | `cwd` 的**完整路径**，去掉末尾分隔符 |
| `session` | **一个会话** | `session` 本身 |

几个要点：

- **上报自带的 `group` 优先**，`group_by` 只是兜底、不是覆盖。所以手写 `group` 的用法和这个开关互不干扰 —— 三种取值都一样。
- `cwd` 缺失或就是根目录时退回 `default`。`session` 没有这个问题（它总有值）。组名是完整路径而不是最后一段目录名：`~/a/api` 和 `~/b/api` 撞名会把两个项目混进同一块牌。
- **`session` 适合「同一个智能体并行开了几个窗口 / worktree」**：只按目录分组会把它们挤在同一块牌上，只能看到最紧急的那一个 —— 而它们的进度往往是两码事。代价是组名是上报方给的会话 id，多半是 UUID 那样不好读的串；牌上会自动截断，想去「会话 → 各组的显示」改名也行。
- 这个开关是**服务端**在读，不是 CLI、也不是装出来的钩子命令。装出来的命令是一个固定字符串，写死了就只能是常量；而按目录 / 按会话分组要的是每次调用各自的值。做在服务端还顺带覆盖了 `curl`、CI 和手写脚本 —— 它们不用改一行。
- 只影响**之后**的上报。现存的会话保持原来的组，直到它下次上报（活跃的钩子几秒内就跟上，静默的会话要等 TTL）。

### 2.8 错误码

| 码 | 场景 |
|---|---|
| `400` | `state` 非法；body 不是合法 JSON |
| `401` | 缺 token / token 错误 / 跨源请求（`Origin` 与 `Host` 对不上） |
| `404` | 路径不存在 |

错误体统一为 `{"error": "<原因>"}`。

### 2.9 curl 示例

> 本节的示例都是 POSIX shell（`$(cat …)`）。**Windows 上把 `~/.signalhub` 换成
> `%USERPROFILE%\.signalhub`**，取文件内容用 `Get-Content`；README 的「上报状态」
> 一节有一份完整的 PowerShell 写法。

```bash
PORT=$(cat ~/.signalhub/port)
TOKEN=$(cat ~/.signalhub/token)

curl -s -X POST "http://127.0.0.1:$PORT/v1/state" \
  -H "Authorization: Bearer $TOKEN" \
  -H 'Content-Type: application/json' \
  -d '{"state":"permission","session":"demo","message":"需要授权"}'
```

```bash
curl -s "http://127.0.0.1:$(cat ~/.signalhub/port)/v1/health"
```

### 2.10 `GET /`：只读 Web 面板

手机 / 平板上打开一个链接就能看灯，不用装任何东西：

```
http://127.0.0.1:<port>/?t=<token>
```

设置 → 接入 → 只读 Web 面板 里有一个开关和一条**带 token 的完整链接**（可以复制）。
**默认关**，关着时这个路径是 404。

它是**只读**的：页面上只有灯、每组在做什么、已持续多久，没有任何能改变状态的按钮 ——
要改状态仍然得走 `POST /v1/state`（要 token，且跨源会被拒）。

**唯一的例外是审批**（`web_approve`，默认关，见 §4.17）：打开之后，等你批准的调用会
出现在页面上，带「允许 / 拒绝」两个按钮。它 POST 的是 `/v1/approvals/{id}`（同源、
带 token），并且会带上 `x-signalhub-source: web` 让审计记得住是谁点的。关着时页面
**连 `/v1/approvals` 都不拉** —— 那些详情是命令原文和文件路径。

**为什么页面本身不要 token**：页面里**没有任何数据**。它是一张静态模板，数据由页面里的
JS 去拉 `/v1/state`（那条路要 token，token 由打开的人写在 URL 上）。所以拿到这个空壳的人
得不到任何信息 —— 拿不到 token 时他看到的就是一句「token 不对」。

**它和上报服务共用监听地址**：绑回环时只有本机能看；打开「允许局域网访问」之后，
同一 WiFi 下的设备也能看 —— 那时设置页会明说「任何设备只要拿到那条链接就能看到你的灯」。
所以别把链接发出去，也别在公共 WiFi 上开着。

面板用的是**设置里那套配色**（逐个状态改过的颜色会跟着走），状态名和系统通知是同一张表
（`lang::signal_label`），组名跟着「各组的显示名」。唯一一处不一样：**「已持续」按看的人
那台设备的时钟算**（页脚写了这一句）—— 服务端只给「进入这个状态的时刻」，不额外发一个
「服务端此刻」，那是为了一行字去改快照契约。

---

## 3. CLI

```
signalhub <state> [flags]                    上报状态
signalhub hook <agent>                       从 stdin 读智能体 hook JSON 并上报
signalhub status [--json]                    查询当前聚合状态
signalhub watch [选项]                       跟随状态变化，或等某个状态出现
signalhub clear --session <id>               清除会话
signalhub monitor on|off                     全局暂停 / 恢复
signalhub on | off                           monitor 的简写
signalhub run [选项] -- <命令>               把一条命令包起来上报（见 §4.13）
signalhub install hooks <agent>              写入智能体 hook 配置
signalhub install approve <agent> [--http]   写入审批那条（默认命令式，§4.17）
signalhub uninstall hooks <agent>            移除本工具写进去的 hook
signalhub ask [选项]                         问一句「这个可以吗」，按退出码处理（§4.17）
signalhub chat send|read|wait [选项]         多智能体共用的聊天室（详见 `signalhub chat --help`）
signalhub diagnose [智能体]                  打印一段排查文本（接不上时先跑它）
signalhub discover [--json] [--root <目录>]  只读扫描本机装了哪些智能体（§4.19）
signalhub add-agent [选项]                   校验并追加一条自定义预设（§4.18）
```

**CLI 的文案跟着界面语言走**（`--help`、报错、各子命令的输出都有中英两份）。它拿不到浏览器的 `navigator.language`，所以按可靠性排了三个来源：`config.json` 里**显式**的 `locale` → app 写下的 `~/.signalhub/lang`（界面**实际**显示的语言）→ 环境变量 `LC_ALL` / `LC_MESSAGES` / `LANG`。所以应用跑过一次之后，CLI 说的语言和设置面板上显示的一定一致。

选项可以写在子命令之前或之后，两种写法等价（`signalhub --port 1 status` 与 `signalhub status --port 1`）。

示例：

```bash
signalhub working --session build-1 --agent ci --message "compiling"
signalhub permission --session abc123 --message "需要批准: rm -rf"
signalhub done --session build-1
signalhub error --session ci --ttl 60s
signalhub working --session b --group ci          # 报进 ci 组，灯上单独一块牌
signalhub status
```

### 3.1 flags

| flag | 说明 |
|---|---|
| `--session <id>` | 会话标识，默认 `default` |
| `--agent <name>` | 上报方名字 |
| `--source <type>` | 信号源类型：`agent` / `system` / `custom`。见 §2.3.1 |
| `--cwd <path>` | 项目路径 |
| `--group <name>` | 归属的组，默认 `default`。见 §2.7 |
| `--message <text>` | 悬停提示文本 |
| `--ttl <dur>` | 覆盖默认 TTL，如 `30s` `5m` `1h` |
| `--json` | `status` / `watch` 输出原始 JSON；`chat send` 输出一行 `{"ok":true,"room":"…","seq":N}`。失败时输出一行 `{"ok":false,"code":"…","message":"…","hint":"…"}`（见 §3.2） |
| `--never-fail` | 任何错误都以 0 退出（供 hook 使用） |
| `--port <n>` | 覆盖端口自动发现 |
| `--dry-run` | `install` / `uninstall` 只打印将要做的改动，不写文件 |
| `--interval <dur>` | `watch` 的轮询间隔，默认 500ms |
| `--until <状态>` | `watch` 等到聚合变成该状态就退出 0 |
| `--timeout <dur>` | `watch` 的等待上限，超时退出 1 |
| `--stdin` | `ask`：从 stdin 读 Claude 生态的 hook 字段（`hook_event_name` / `session_id` / `tool_name` / `tool_input`） |
| `--tool <name>` `--detail <text>` `--target <label>` `--danger <key>` | `ask`：显式传这几项。`--stdin` 用不上或字段对不上时才需要，**别指望它猜** |
| `--format <claude\|json\|text>` | `ask` 的应答格式，默认 `text`（给人看）。见 §4.17 |

### 3.2 退出码

| 码 | 含义 |
|---|---|
| `0` | 成功 |
| `1` | 参数错误或服务端返回错误 |
| `3` | **app 未运行**（`~/.signalhub/port` 不存在或连接被拒） |
| `10` | 只有 `ask`：**拒绝**，stdout 就是那句理由 |
| `11` | 只有 `ask`：**没人答**（超时 / 开关关着 / 被顶掉） |

退出码 3 独立于 1，让脚本能区分「我参数写错了」和「app 没开」这两种完全不同的情况。`--never-fail` 时恒返回 0；**`hook` 模式隐含该行为**——上报客户端不该有能力弄坏它监控的对象。

`ask` 的 10 / 11 是它**唯一的意义所在**：调用方靠这两个码决定继续还是停下。所以它不吃 `--never-fail`（那会把「拒绝」变成「成功」），而机器格式（`--format claude|json`）在任何失败路径下都打印 `{}` 并退出 0 —— 这条更硬的约束是「别弄坏调用方的解析」，原因写 stderr。详见 §4.17。

CLI **不另抄一张别名表**，但会先问 `state::Signal::parse` 认不认识（`state.rs` 本来就作为共享源码打进 CLI）：认识的（含别名）照旧原样转发给服务端，所以别名仍只有一份；不认识的**在本地就拦下**，列可上报状态、并在有近似候选时补一句「是不是想敲 `status`？」。直接 POST 的话，服务端只能回一行 `Failed to deserialize … at line 1 column N`，既漏内部措辞、也帮不了打错命令的人；`stale` / `offline` 这类派生状态则单独说明「只能由服务端算，不能上报」。

**连不上 app（退出码 3）时不只是陈述，而是给下一步**：提示从菜单栏托盘启动 SignalHub、确认 `--port` 与它监听的端口一致，或跑 `signalhub diagnose`。`add-agent` 缺必填项时一次列全（`--id / --name / --family / --config`）并带一条完整示例；`chat wait` 超时会提示加大 `--timeout` 或用 `chat read`。

**子命令级帮助**：每个子命令都有自己的一条简短帮助，`signalhub chat --help`、`signalhub chat send --help`（第二个位置参数不影响）只打印该条，末尾指回 `signalhub --help`；完整帮助一百三十多行，`chat` 那条三十行出头。`hook` / `ask` 的 `--help` 仍走 stderr（它们的 stdout 归各自的协议）。没有专门一节的未知主题退回完整帮助。帮助正文在 `cli_text.rs` 里字段 `help_chat` / `help_ask` / `help_run` / `help_install` / `help_hook` / `help_query` / `help_add_agent` / `help_discover`，中英各一份。

**拼错的选项也给建议**：未知 `--选项` 会列原话，并在有近似候选时补「是不是想敲 `--group`？」（比去掉前导 `--` 的词干，阈值同子命令建议：编辑距离 ≤2 且严格小于较长词的一半；`--nope` 不会被指去 `--name`）。

**hook 的智能体名写错不再静默**：`signalhub hook claud-code` 以前一路走到 `map_event` 的 `_ => None`，只在 `hooks.log` 留一行 `ignored`；现在明确记一行完整原因（含可用名单与「是不是想敲 `"claude-code"`？」）到 `hooks.log`，并写 stderr。退出码仍是 0（hook 隐含 `--never-fail`）。`install hooks` / `install approve` / `diagnose` 的「不认识的智能体」也带同样的近似建议。近似匹配只有一份：`src-tauri/src/suggest.rs`（CLI 的 `#[path]` 与 lib 共用）。

**机器可读的错误（`--json`）**：带 `--json`（或 chat 的 `--format json`）的调用，失败时 stdout 只输出一行：

```json
{"ok":false,"code":"not_running","message":"…","hint":"…"}
```

- `ok` 恒为 `false`；`code` 是下表的稳定值；`message` 是人话（与 stderr 那句相同）；`hint` 只在有明确下一步时出现（不给 `null`）。
- 退出码语义不变（`1` / `3`；`--never-fail` 时仍 `0`）。失败时 stderr 不再重复打一遍人话。
- 只对「成功时本来就输出 JSON」的路径生效：`status --json`、`watch --json`、`discover --json`、`chat send --json / --format json`、`chat read|wait --format json`。`ask` / `hook` 有自己的 stdout 协议（hook 的 stdout 不能多一个字节），`run` 透传被包命令的输出 —— 这三条一律不套信封，失败仍只写 stderr。参数解析失败（未知选项、缺取值）时按原始参数里的 `--json` / `--format json` 判断，所以也走同一形状。
- `hint` 是短动作，随界面语言切换：`not_running` → 启动 SignalHub / 查 `--port` / `diagnose`；`unauthorized` → 重启 SignalHub 让它重写 port / token；`chat_unconfigured` → 去设置 → 连接 → Call Me 填地址令牌；`unreachable`（聊天室）→ 启动本机服务；`rate_limited` → 按 `message` 里的秒数稍后再试；`timeout`（`chat wait`）→ 加大 `--timeout` 或用 `chat read`。

| `code` | 含义 | 典型触发 |
|---|---|---|
| `missing_command` | 一个子命令 / 状态都没给（空参数打印帮助，不算错误） | `signalhub --json` |
| `missing_argument` | 缺必填的选项或位置参数 | `chat send` 没给 `--room` / `--as` / 正文；`hook` 没给智能体名；`add-agent` 缺必填项 |
| `missing_value` | 选项后面缺取值 | `signalhub --session` |
| `unknown_command` | 首位置参数不是已知子命令、也不是可上报状态 | `signalhub statu` |
| `unknown_option` | 未知 `--xxx` | `signalhub status --grop` |
| `derived_state` | 状态名合法，但它是聚合派生状态，不能上报 | `signalhub stale` |
| `invalid_argument` | 取值格式或可选项不对 | `--port abc`、`--format promt`、`--until workng`、`chat frob` |
| `unexpected_argument` | 多余的位置参数 | `signalhub done extra` |
| `unknown_agent` | 不认识的智能体名 | `hook claud-code`、`install hooks claud-code` |
| `not_running` | SignalHub 没在运行 / `port`、`token` 文件不在 / 装 HTTP hook 时读不到它们（后者退出码仍是 1） | `status --json`（app 没开） |
| `unreachable` | 连不上对端：聊天室留言服务没起、或其它非超时的传输错误 | `chat send` 连不上 Call Me |
| `unauthorized` | 服务端 401 / 403（`port` / `token` 过期，退出码 3） | 响应 `{"error":"unauthorized"}` |
| `rate_limited` | 服务端 429（聊天室限速） | 每间房每小时 120 条、按 IP 的频控 |
| `server_error` | 服务端其它非 2xx | 400 / 404 / 500 |
| `timeout` | 请求超时 / `watch` 超时 / `chat wait` 超时 | `watch --until done --timeout 5m`、`chat wait --timeout 30s` |
| `invalid_response` | 响应不是预期的 JSON | 留言服务回了 HTML 或坏数据 |
| `invalid_input` | stdin 不是 JSON | `ask --stdin` / `hook` 的输入乱码 |
| `io_error` | 读本地文件 / 请求体 / stdin 失败 | 读 `port`、`token` 文件失败（非「不存在」） |
| `chat_unconfigured` | 聊天室地址或令牌没配 | 设置里 Call Me 空着 |
| `run_failed` | `run` 包的命令启动 / 等待失败 | 命令不存在、`wait` 出错 |
| `install_failed` | 读 / 写智能体 hook 配置失败 | 配置 JSON 坏了、没有写权限 |
| `add_agent_failed` | `add-agent` 校验或写 `agents.json` 失败 | `family` 不支持、字段非法 |
| `error` | 兜底（未细分的错误，`message` 仍可读） | 其余罕见路径 |

**不要拿 `message` 做分支判断**：它人话化且随语言变；要判断原因只看 `code` 与退出码。服务端聊天室的错误码（如 `rate_limited`）已经在 CLI 侧映射到上表；`message` 里保留服务端给的说明与 `retry_after_secs`。

### 3.3 `signalhub watch`

两种用法：终端里开一个窗口盯着，以及在 CI 里等某个状态。

```bash
signalhub watch                                   # 状态变化时打印一行
signalhub watch --until done --timeout 10m        # 等到 done，超时退出 1
signalhub watch --json > states.jsonl             # 每次变化一行 JSON，可回放
```

只在状态**变化**时输出（每 500ms 刷一行会把日志淹掉），提示信息走 stderr，所以 `signalhub watch > 日志` 拿到的是干净的状态时间线。

`--until` 只接受规范状态名（`GET /v1/state` 返回的那一套，含派生的 `stale` / `offline`），不接受别名——它要和 `aggregate` 做字面比较。写错会立刻报错并列出可用值，**不会静默地永远等下去**。这是 CLI 里唯一硬编码状态名的地方，理由就是这个：一个静默的无限等待比一个明确的报错糟糕得多。

### 3.4 `off` 的两个含义（容易混淆，特此明确）

`off` 既是会话状态也是全局开关，两者不是一回事：

| 写法 | 作用范围 | 效果 |
|---|---|---|
| `DELETE /v1/sessions/{id}` 或 `signalhub clear --session <id>` | 单个会话 | 清除该会话，聚合可能仍由别的会话决定 |
| `POST /v1/state` 带 `"state": "off"` | 单个会话 | 同上——会话上的 `off` 就是清除 |
| `POST /v1/monitor` `{"paused": true}` 或 `signalhub monitor off` | **全局** | 聚合恒为 `off`，但会话表原样保留，恢复后立即回到真实状态 |

`signalhub off` / `signalhub on` 是 `monitor off` / `monitor on` 的简写，作用于全局。想清除某个会话请用 `clear`。

**代码里 `off` 永远不会成为某个会话的 state**：`Store::apply` 遇到 `off` 直接转成 `clear`，全局暂停存在独立的 `paused` 位。这样聚合函数不需要在会话层面处理 `off` 这个特例。

---

## 4. 智能体接入

### 4.1 为什么 CLI 要有 `hook` 子命令

如果用 shell 脚本做事件映射，需要 `jq`（macOS 默认不装）、要处理各种转义、要给每个事件各写一份。改为 CLI 内置解析后：

- 零外部依赖，不需要 `jq` / `python`
- 安装 hook = 把**同一行命令**注册到所有事件
- 映射表用 Rust 写，可单测
- hook 模式下 stdout 保持绝对为空（原因见 §4.4 第 3 条），诊断信息只走 stderr 和日志文件

### 4.2 Claude Code 事件映射

事件名以官方文档 https://code.claude.com/docs/en/hooks 为准。该页面记录了 **33 个**事件，下表覆盖我们实际映射的 14 个，以及明确**忽略**的其余部分。

**上报**

| hook 事件 | matcher | SignalHub 状态 | 说明 |
|---|---|---|---|
| `SessionStart` | `startup\|resume` | `idle` | 见下文的 matcher 注意事项 |
| `UserPromptSubmit` | — | `thinking` | 提交 prompt 后、Claude 处理前 |
| `PreToolUse` | `*` | `working` | |
| `PostToolUse` | `*` | `working` | 工具成功 |
| `PostToolUseFailure` | `*` | `attention` | 工具失败，但 Claude 通常会自行恢复，不算 `error` |
| `PermissionRequest` | — | `permission` | **主路径**：权限点即时触发 |
| `Notification` | `permission_prompt` | `permission` | 回落路径，触发明显晚于 `PermissionRequest`（官方文档未给出具体延迟，不写死秒数） |
| `Notification` | `agent_needs_input` | `attention` | |
| `Notification` | `agent_completed` | `done` | |
| `Notification` | `idle_prompt` | `attention` | Claude 停下等你开口 |
| `SubagentStart` | — | `thinking` | |
| `PermissionDenied` | — | `working` | 权限点已解决，红灯应该灭 |
| `Stop` | — | `done` | 一轮回复结束 |
| `StopFailure` | — | `error` | 轮次因 API 错误中断 |
| `PreCompact` / `PostCompact` | — | `thinking` / `working` | 压缩上下文时仍有动作 |
| `TeammateIdle` | — | `attention` | agent-team 队友待输入 |
| `SessionEnd` | — | 清除会话 | |

**明确忽略**（收到这些事件就原样退出，不上报）

`Setup`、`UserPromptExpansion`、`PostToolBatch`、`MessageDisplay`、`TaskCreated`、`TaskCompleted`、`InstructionsLoaded`、`ConfigChange`、`CwdChanged`、`DirectoryAdded`、`FileChanged`、`WorktreeCreate`、`WorktreeRemove`、`PreModelSwitch`、`PostModelSwitch`、`Elicitation`、`ElicitationResult`、**`SubagentStop`**。

**为什么要把「忽略」也写清楚**：`TaskCreated`/`TaskCompleted` 指的是 Claude 内部的待办清单，跟「一轮工作」不是一回事；`FileChanged`/`CwdChanged` 在会话里非常频繁。把它们当活动信号会让灯球乱闪。少报一点比报错好。

**`SubagentStop` 为什么必须忽略**（实测踩到的 bug）：它在 `Stop` 之后约 9 秒还会触发一次。若把它映射成 `working`，就会把刚设好的 `done` 覆盖掉——轮次明明结束了，灯却继续闪绿直到 TTL 到期。而主智能体还在干活时，`PreToolUse`/`PostToolUse` 本来就会持续报 `working`，所以丢掉这个事件几乎没有信息损失。Codex 与 Cursor 的同名事件同理。

**两个 matcher 注意事项**

- `SessionStart` 的 matcher 有 `startup` / `resume` / `clear` / `compact` / `fork`。只有 `startup` 和 `resume` 才该报 `idle`——`compact` 表示上下文压缩，此时智能体**仍在工作中**，报 idle 是错的。
- `SessionEnd` 的 matcher 有 `clear` / `resume` / `logout` / `prompt_input_exit` / `other`，全部都应清除会话。

**字段**

所有事件都在 stdin 上收到共同的 `session_id`、`transcript_path`、`cwd`、`hook_event_name`，多数还带 `permission_mode`。会话 ID 取 `session_id`，`cwd` 一并上报用于多会话归因。

`Notification` 另有 `message`、`title`、`notification_type`。完整的 `notification_type` 取值：`permission_prompt`、`idle_prompt`、`auth_success`、`elicitation_dialog`、`elicitation_url_dialog`、`elicitation_complete`、`elicitation_response`、`agent_needs_input`、`agent_completed`、`quota_auto_resume_fired`、`quota_auto_resume_stale`、`quota_auto_resume_disabled`。

`Stop` 另有 `stop_hook_active`（bool）、`last_assistant_message`、`background_tasks`、`session_crons`。`stop_hook_active` 为 `true` 表示 Claude 已经因 stop hook 在继续——我们不上报决策，所以不影响。

### 4.3 写入的 hook 配置

`signalhub install hooks claude-code` 会**合并**（不是覆盖）以下内容进 `~/.claude/settings.json`，并先备份原文件。注意 hook 条目在各级 settings 之间是**合并**语义，不会互相替换。

```json
{
  "hooks": {
    "SessionStart":      [{ "matcher": "startup|resume", "hooks": [{ "type": "command", "command": "signalhub hook claude-code", "async": true }] }],
    "UserPromptSubmit":  [{ "hooks": [{ "type": "command", "command": "signalhub hook claude-code", "async": true }] }],
    "PreToolUse":        [{ "matcher": "*", "hooks": [{ "type": "command", "command": "signalhub hook claude-code", "async": true }] }],
    "PostToolUse":       [{ "matcher": "*", "hooks": [{ "type": "command", "command": "signalhub hook claude-code", "async": true }] }],
    "PostToolUseFailure":[{ "matcher": "*", "hooks": [{ "type": "command", "command": "signalhub hook claude-code", "async": true }] }],
    "PermissionRequest": [{ "hooks": [{ "type": "command", "command": "signalhub hook claude-code", "async": true }] }],
    "PermissionDenied":  [{ "hooks": [{ "type": "command", "command": "signalhub hook claude-code", "async": true }] }],
    "Notification":      [{ "hooks": [{ "type": "command", "command": "signalhub hook claude-code", "async": true }] }],
    "SubagentStart":     [{ "hooks": [{ "type": "command", "command": "signalhub hook claude-code", "async": true }] }],
    "SubagentStop":      [{ "hooks": [{ "type": "command", "command": "signalhub hook claude-code", "async": true }] }],
    "Stop":              [{ "hooks": [{ "type": "command", "command": "signalhub hook claude-code", "async": true }] }],
    "StopFailure":       [{ "hooks": [{ "type": "command", "command": "signalhub hook claude-code", "async": true }] }],
    "PreCompact":        [{ "hooks": [{ "type": "command", "command": "signalhub hook claude-code", "async": true }] }],
    "PostCompact":       [{ "hooks": [{ "type": "command", "command": "signalhub hook claude-code", "async": true }] }],
    "TeammateIdle":      [{ "hooks": [{ "type": "command", "command": "signalhub hook claude-code", "async": true }] }],
    "SessionEnd":        [{ "hooks": [{ "type": "command", "command": "signalhub hook claude-code", "async": true }] }]
  }
}
```

### 4.4 `async: true` 的语义（已核实，有三条要小心）

官方文档确认 `async` 是 `type: "command"` 独有的字段。它的实际行为：

1. **异步 hook 不受 `timeout` 约束。** 文档原文：一旦异步 hook 在后台跑起来，Claude Code 就不对它执行 `timeout`。所以我们**不能**靠 `timeout` 兜底，必须在 CLI 内部自己限制 HTTP 连接超时（计划用 1 秒），否则一个卡住的 `signalhub` 进程会一直悬着。
2. **异步 hook 不能做决策。** `decision`、`permissionDecision`、`continue` 等字段一律无效。这对我们是好事——上报型 hook 本来就不该影响智能体。
3. **异步 hook 不能在 stdout 输出畸形 JSON。** 文档明确警告：v2.1.202 之前，异步 hook 输出畸形 JSON **会导致会话崩溃**，且每次恢复会话都会重现。

> 结论：`signalhub hook <agent>` 在 hook 模式下 **stdout 必须保持完全为空**，所有诊断信息写 stderr 或日志文件。这要作为 CLI 的硬性约束来测。

另外还有 `asyncRewake`：它**会**被施加 `timeout`，而且退出码 2 能在会话空闲时立刻唤醒 Claude。信号灯不需要这个能力，不用。

不用 `timeout` 字段：既然异步 hook 不执行超时，写上只会误导读者以为有保护。

### 4.5 安装、卸载与安全边界

`signalhub install hooks <agent>` 会改动智能体的配置文件：

| 智能体 | 文件 | 形态 |
|---|---|---|
| Claude Code | `~/.claude/settings.json` | 嵌套 `{ matcher?, hooks: [ { type, command, async } ] }` |
| CSC (CoStrict CLI) | `~/.costrict/settings.json` | 同上（Claude Code 的分支，hook 机制同构；`csc` / `costrict` 两个名字都认） |
| WorkBuddy | `~/.workbuddy-ai/settings.json` | 同上（腾讯 AI 工作台，官方 hooks 的事件名、matcher、stdin 字段与 Claude Code 逐条同构；`workbuddy` / `work-buddy` 都认） |
| Codex | `~/.codex/hooks.json` | 同上 |
| Cursor | `~/.cursor/hooks.json` | 扁平 `{ command, timeout }`，且顶层必须有 `version: 1` |

Codex 也可以用 `config.toml` 写 hook，但这里刻意选独立的 `hooks.json`：改 TOML 要保留格式和注释，而 JSON 可以整份解析后重写，安全得多。

**WorkBuddy 为什么能直接复用 Claude Code 那一套。** 官方 hooks 文档里的事件名（`SessionStart` / `UserPromptSubmit` / `PreToolUse` / `PostToolUse` / `PostToolUseFailure` / `PermissionRequest` / `PermissionDenied` / `Notification` / `Stop` / `StopFailure` / `PreCompact` / `PostCompact` / `TeammateIdle` / `SessionEnd`）、`matcher` 取值、以及 stdin 上的 JSON 字段（`session_id` / `cwd` / `tool_name` / `prompt` / `hook_event_name`）**与 Claude Code 完全一致**，所以 `events()` 与 `map_event` 都共用同一份实现，只换配置路径和上报名。配置落在桌面版的数据目录 `~/.workbuddy-ai/settings.json`（该文件里已有 `enabledPlugins` / `pluginConfigs`，确认是它的设置文件）；官方文档也写明「插件 hooks 会与用户和项目 hooks 合并」，即 `settings.json` 的 `hooks` 键是合法来源。**若某个 WorkBuddy 版本只从插件加载 hooks、忽略 `settings.json` 的 `hooks` 键，这里就要改成插件式接入**（写一份 `hooks/hooks.json` 到插件目录），映射表不用动。

**这份复用只到「状态映射」为止，不含「从灯上审批」（见 §4.17）。** 装进配置文件的
`PermissionRequest` 是普通命令式 hook（`signalhub hook workbuddy`），只报一个
`permission` 状态，不会等用户点、也不会回决定；桌面版实测也从未触发过这个事件。
真要接，得先确认三件事：桌面版何时（或是否）发 `PermissionRequest`、它的 hook 能不
能读 stdout 当决定、以及那个决定的字段名。官方文档目前只写明 `PreToolUse` 的
`permissionDecision`（命令式 hook 的 stdout）用于允许 / 拒绝，跟我们这条路径不是
一回事。在这三件事有答案之前不硬装，避免多一个「拨了没反应」的开关 —— 这一段里的
**审批接入提示词**就是让智能体自己去查这三件事，查不到就明说查不到。

**六条安全边界**（都有对应单测）：

1. **只动 `hooks` 一个键。** 同一个文件里的 `env`、`theme`、别的工具的 hook 一律原样保留。
2. **解析失败就中止，绝不覆盖。** 配置不是合法 JSON 时报错退出（码 1），文件一字不改。把一个手写的 `settings.json` 弄坏的代价远大于功能暂时不可用。
3. **幂等。** 已装过且命令相同的事件会跳过，重复执行不会产生重复条目——否则每次工具调用会跑 N 次上报。
4. **命令变了就原地更新。** 已装过但写入的命令不同（换了二进制位置、或从绝对路径改成 PATH 里的裸名字）时，改写那个字段而不是再添一份。
5. **先备份，而且只备份一次。** 文件原本存在、且 `<文件名>.signalhub-backup` 还不存在时，写入那份原文；**已经存在就不覆盖** —— 这个名字承诺的是「装之前长什么样」，覆盖一次就永久失去原文（issue #40）。`uninstall` 同样不写它，所以卸载后那份备份还在，可以手动还原。备份**不会自动删除**（它是安全网，不是临时文件）；要清理就自己删。原本不存在配置文件时没有可备份的东西，不生成备份文件。
6. **只摘自己的 handler。** 卸载时按「第一个词是 signalhub 二进制且参数含 `hook`」识别自己的条目，所以**二进制路径变了（重装、挪目录）也照样认得出来**。如果某个 matcher-group 里同时还有别人的 handler，只摘掉自己的、整组保留。

第 3 条和第 4 条的区别不是多余的：**只做幂等跳过的话，「把 signalhub 放进 PATH 后重新执行本命令」这条提示就是假的**——条目会被判为「已存在」，绝对路径永远换不成裸名字。这是实现时真实踩到的第二个坑。

第 6 条有个不显然的推论：**事件的整个键被删掉时 `removed` 才有内容，而只摘掉组内一个 handler 时 `removed` 为空。** 判断「有没有改动」必须看摘掉的数量，不能看 `removed` 是否为空——否则会出现「摘了但没落盘」的静默失效。这是第一个坑。

`--dry-run` 只演算不写盘，适合先看一眼会改什么。

**hook 命令写什么。** 优先写裸名字 `signalhub`（可移植，重装或挪动二进制都不失效）；PATH 里没有时退回**当前可执行文件的绝对路径**，保证装完立刻可用。路径含空格时会自动加引号。用绝对路径时 CLI 会额外提醒一句——因为这种失效是静默的（智能体会话里什么都看不到）。

> 实测：`signalhub` 放在 `~/.local/bin` 下即可被 Claude Code 的 hook 执行环境解析到（hook 由 shell 执行，继承用户的 PATH）。所以推荐软链到 `~/.local/bin` 而不是需要 sudo 的 `/usr/local/bin`。装好后重跑 `install hooks` 会自动把已有的绝对路径改成裸名字。

**逃生口。** 要临时彻底关掉所有 hook，不必动配置文件：`claude --settings '{"disableAllHooks": true}'`，或在 settings 里设 `"disableAllHooks": true`。二进制找不到时 `signalhub uninstall hooks <agent>` 也可能失效，此时手动删掉 `hooks` 键即可（有备份文件兜底）。

### 4.6 Codex CLI

配置位置：`~/.codex/hooks.json`、`~/.codex/config.toml`、`<repo>/.codex/hooks.json`、`<repo>/.codex/config.toml`。JSON 与 TOML 两种写法等价：

```json
{"hooks":{"PreToolUse":[{"matcher":"^.*$","hooks":[
  {"type":"command","command":"signalhub hook codex","async":true}]}]}}
```

```toml
[[hooks.PreToolUse]]
matcher = "^.*$"
[[hooks.PreToolUse.hooks]]
type = "command"
command = "signalhub hook codex"
async = true
```

**12 个事件**（PascalCase，与 Claude Code 高度同构）：

| 事件 | 映射 |
|---|---|
| `SessionStart` | `idle` |
| `UserPromptSubmit` | `thinking` |
| `PreToolUse` / `PostToolUse` | `working` |
| `PermissionRequest` | `permission` |
| `SubagentStart` | `thinking` |
| `SubagentStop` | **忽略**（见 §4.2 的说明） |
| `PreCompact` / `PostCompact` | `thinking` / `working` |
| `Stop` | `done` |
| `Interrupt` | 清除会话 |
| `SessionEnd` | 清除会话 |

stdin 字段：`session_id`、`turn_id`、`agent_id`、`agent_type`、`transcript_path`、`cwd`、`hook_event_name`、`model`、`permission_mode`；工具事件另有 `tool_name`、`tool_input`、`tool_use_id`。

差异要注意：Codex 有 `session_id`（不是 `thread-id`——那是老式 `notify` 的字段名）。异步 hook 每会话最多 8 个并发。`SessionEnd` 总是同步执行，默认超时仅 1 秒（上限 3 秒），所以这条路径上的 HTTP 调用必须极快，超时要更短。

### 4.7 Cursor

配置位置：`~/.cursor/hooks.json`（用户级）、`<project>/.cursor/hooks.json`（项目级），另有企业级路径。优先级：企业 → 团队 → 项目 → 用户。**`version` 字段是必填的**：

```json
{"version":1,"hooks":{
  "preToolUse":[{"command":"signalhub hook cursor","timeout":5}],
  "beforeSubmitPrompt":[{"command":"signalhub hook cursor","timeout":5}]
}}
```

这里**保留了 `timeout`，与 Claude Code 那节刻意不同**：Cursor 只有 `sessionStart`、`sessionEnd`、`preCompact` 是 fire-and-forget，`preToolUse`、`beforeSubmitPrompt` 这类是**会被等待**的，所以超时保护有意义。Claude Code 那边因为 `async: true` 让 `timeout` 失效，写上去只会误导。

**事件名是 camelCase**（与另外两家都不同）：

| 事件 | 映射 |
|---|---|
| `sessionStart` | `idle` |
| `beforeSubmitPrompt` | `thinking` |
| `preToolUse` / `postToolUse` | `working` |
| `postToolUseFailure` | `attention` |
| `subagentStart` | `thinking` |
| `subagentStop` | **忽略**（见 §4.2 的说明） |
| `beforeShellExecution` / `afterShellExecution` | `working` |
| `afterAgentThought` | `thinking` |
| `afterAgentResponse` | `done` |
| `stop` (`status: "error"` / `"aborted"`) | `error` |
| `stop` (`status: "completed"`) | `done` |
| `preCompact` | `thinking` |
| `sessionEnd` | 清除会话 |

stdin 字段：`conversation_id`、`generation_id`、`model`、`hook_event_name`、`workspace_roots`、`transcript_path`；`sessionStart`/`sessionEnd` 另有 `session_id`；`preToolUse` 另有 `tool_name`、`tool_input`、`cwd`。会话 ID 优先取 `conversation_id`。

Cursor 的 **`stop` 事件带 `status`（`completed` / `aborted` / `error`）**，这是三家里唯一能直接区分「正常结束」和「异常中断」的，所以 Cursor 的 `error` 判定比 Claude Code 更准（后者只能靠 `StopFailure`）。

只有当 Cursor 的 hook 返回 `permission: allow|deny|ask` 时才涉及授权，而上报型 hook 不返回这个字段，因此**就没有对应的「需要授权」事件可映射**——这是 Cursor 侧的能力缺口，不要在文档里假装有。

### 4.8 hook 调用日志

hook 模式会把每次调用追加到 `~/.signalhub/hooks.log`：

```
15:23:02Z  claude-code  PreToolUse           session=log-test  working
15:23:02Z  claude-code  FileChanged          session=log-test  ignored
15:23:02Z  claude-code  SessionEnd           session=log-test  clear
```

时间戳是 **UTC**（后缀 `Z`），刻意不引入时区依赖。四列分别是时间、智能体、事件名、会话、结果；结果是上报的状态、`clear`、`ignored`（事件被明确忽略）、或 `失败: …`。

失败里有一类**不等于丢**：连不上 app（多半是它没在跑）时那条会**攒下来**，日志里写成「失败: …（已存下，app 启动后自动补上）」—— 见 §5。其余失败（请求本身不对、超时）不会攒，也确实就是丢了。

**为什么需要它**：出问题时（「灯为什么显示成这样」）要知道**哪些事件真的触发了**。比如「一轮结束时 `Stop` 有没有触发」就只能靠它回答——从状态本身看不出来，因为状态会停在最后一个事件上。被忽略的事件也记，因为「某个事件其实一直在触发、只是被我们忽略了」同样是需要能看见的信息。

日志超过 512KB 会轮转一次（`hooks.log.1`），只保留一代。写日志失败一律忽略——为了记日志而弄坏智能体的 hook 是本末倒置。

**设置面板 →「系统」页会把这个文件的尾巴直接摆出来**（`get_hook_log`，取最后 40 行）。它回答的是「接了但灯不亮」里最难自己查到的那一半：**事件到底有没有从智能体那边打过来**。一行都没有 = 压根没打过来（多半是配置里那条命令跑不起来，见下一段）；有行但都写着失败 = 打过来了、只是没送到应用。

**「接入」页会检查配置里那条命令现在还跑不跑得起来**（`hooks::installed_command` + `command_resolves`）：读回**配置里实际写着**的命令（不是我们现在会写的那条），只看它的程序那一段是否还能解析到。`已接入 && 命令无效` 会显示成一行红色告警，并把命令原文摆出来。

这一段值得单独存在，是因为它是**静默失效**的典型：命令是某次装进去的绝对路径，之后 app 被挪走或 sidecar 被删，配置里看不出任何异常 —— 智能体执行一个不存在的程序**不会报错**（它只是照常继续），灯也不会亮。两边都很安静，用户唯一的线索就是「什么都没发生」。按一次「接入」就会改写成当前路径。

### 4.9 出站钩子（SignalHub 往外发）

这是唯一一个方向相反的接口：配置若干条**钩子**，聚合变化时按条件触发。用于手机推送（ntfy / Bark / PushDeer）、团队频道（Slack）、跑脚本、或接进自建服务。

在设置面板的「转发」页配置，也可以直接写 `~/.signalhub/config.json`：

```json
{
  "hooks": [
    { "when": ["permission", "error"], "type": "http", "url": "https://ntfy.sh/my-topic", "preset": "ntfy" },
    { "when": ["error"],              "type": "http", "url": "https://ntfy.sh/private", "preset": "ntfy",
      "headers": { "X-Token": "tk_…" } },
    { "when": ["error"],              "type": "command",
      "command": "osascript -e 'display notification \"{{summary}}\" with title \"SignalHub\"'" },
    { "when": [],                     "type": "http", "url": "http://localhost:9000/ingest" }
  ]
}
```

| 字段 | 说明 |
|---|---|
| `when` | 哪些状态**变成**时触发。空数组 = 任何变化都触发。值是状态名，**含 `stale` / `offline` 这类派生状态**（你可能只想知道「会话沉默了」） |
| `groups` | 可选。只看这些组（组名，和上报里的 `group` 同一个值）。空 = 看**全局聚合**，非空 = 这些组**各自**的跃迁都算数，见下面的「触发语义」 |
| `type` | `"http"` 或 `"command"` |
| `url` | `type: "http"` 时的目标，必须 `http://` 或 `https://` 开头 |
| `headers` | 可选。额外请求头，要鉴权的地址靠它（`Authorization: Bearer …`、ntfy 的 `X-Token`）。最多 16 条 |
| `preset` | 可选，默认 `"raw"`。发什么形状，见下表 |
| `body` | 可选，`preset: "custom"` 时的请求体模板，占位符见下 |
| `content_type` | 可选，`preset: "custom"` 时的 content-type，默认 `application/json` |
| `command` | `type: "command"` 时执行的命令，通过 `sh -c`（Windows 上是 `cmd /C`）执行。里面可以写占位符，见「命令也能拿到内容」 |
| `respect_quiet` | 可选，默认 `false`。这条钩子算「打扰我」：勿扰时段内、以及它命中的组**全被静音**时不发送。默认关 —— 转发到手机或另一台设备常常就是要穿透勿扰 |

**`preset` 决定 body 的形状。** 默认的 `raw` 是 SignalHub 自己的 JSON 快照（见下）；其余每一个都只发**一行文字** —— 那些服务要的就是「一个地址 + 一段话」，服务端自己排版：

| `preset` | content-type | body |
|---|---|---|
| `raw`（默认） | `application/json` | SignalHub 自己的快照 JSON（见下） |
| `text` | `text/plain` | 那一行文字 |
| `ntfy` | `text/plain` | 同上，另加 `Title: SignalHub` 头 |
| `bark` | `text/plain` | 那一行文字 |
| `slack` | `application/json` | `{"text": "…"}` |
| `discord` | `application/json` | `{"content": "…"}` |
| `lark`（飞书） | `application/json` | `{"msg_type":"text","content":{"text":"…"}}` |
| `wecom`（企业微信） | `application/json` | `{"msgtype":"text","text":{"content":"…"}}` |
| `dingtalk`（钉钉） | `application/json` | 同企业微信 |
| `telegram` | `application/x-www-form-urlencoded` | `chat_id=…&text=…` |
| `pushdeer` | `application/x-www-form-urlencoded` | `text=…&type=text` |
| `custom` | 你填的 `content_type`（默认 `application/json`） | 你写的模板，见下 |

**`custom`：自己写请求体。** 接自建接口时总要一个自己的形状（某个内部通知服务、某个只认 `{"text": …}` 的网关），预设覆盖不到：

```json
{
  "when": ["permission", "error"],
  "type": "http",
  "url": "https://my.internal/hook",
  "preset": "custom",
  "content_type": "application/json",
  "body": "{\"state\":\"{state}\",\"project\":\"{group}\",\"text\":\"{message}\",\"elapsed\":\"{duration}\",\"since\":{since_ms}}"
}
```

能用的占位符**只有这九个**：

| 占位符 | 值 |
|---|---|
| `{state}` | 触发的那一路状态名（`permission` / `error`…） |
| `{aggregate}` | 全局聚合状态名 |
| `{group}` | 组显示名（「会话 → 各组的显示」里改过名字的用改过的；不限定时为空串） |
| `{groups}` | 这次触发波及的**全部**组（逗号分隔）。多个组同时变化时 `{group}` 只有最紧急的那个，这里才是全貌 |
| `{message}` | 那一行说明（智能体自己写的短句） |
| `{duration}` | 已持续多久，短写法 `2m` / `3h`（`since_ms` 为 0 时为空串） |
| `{since_ms}` | 这个状态的起点（epoch 毫秒），与 `GET /v1/state` 同义 |
| `{at_ms}` | 触发时刻（epoch 毫秒） |
| `{summary}` | 预设那行文字（`[SignalHub] 需要授权 · 构建 — 等你批准 (2m)`） |

两条约定：

- **content-type 是 `application/json` 时，替换进去的值会自动做 JSON 字符串转义**（引号、换行、反斜杠），所以 `{message}` 里出现 `"` 不会把 body 写坏。转义**不带外层引号** —— 字符串位置要自己写双引号（`"text":"{message}"`），数字位置直接放（`"since":{since_ms}`）。
- **认不出的占位符原样留着**（模板里本来就可能出现裸花括号），保存时会被拦下来并告诉你能用的是哪几个。

**`command` 也能拿到内容，语法是双花括号。** 命令最终交给 `sh -c` / `cmd /C`，单花括号下有 `${HOME}`、`{a,b}`、`awk '{print $1}'` 这些完全正常的写法 —— 按单花括号替换会把一条正确的命令改坏，而表现只是「跑出来不对」，很难归因。所以命令里写 `{{state}}`：

```json
{ "when": ["permission"], "type": "command",
  "command": "osascript -e 'display notification \"{{summary}}\" with title \"SignalHub\"'" }
```

可用的名字和 `custom` 那九个**是同一份**（`{{groups}}` 也在），只是两边花括号。单花括号一律原样保留；认不出的双花括号在保存时会被拦下来并列出可用的。

同样的值还会注入环境变量，**只给这一条命令**：

| 变量 | 值 |
|---|---|
| `SIGNALHUB_STATE` | 触发的那一路状态名 |
| `SIGNALHUB_AGGREGATE` | 全局聚合状态名 |
| `SIGNALHUB_GROUP` / `SIGNALHUB_GROUPS` | 组显示名 / 全部组（逗号分隔） |
| `SIGNALHUB_MESSAGE` | 那一行说明 |
| `SIGNALHUB_DURATION` | 已持续多久（`2m`） |
| `SIGNALHUB_SUMMARY` | 预设那行文字 |

环境变量不用管引号和换行 —— `message` 常常是一整条命令，塞进模板要先想清楚引号怎么套，塞进变量不用。脚本里直接 `$SIGNALHUB_STATE`（Windows 是 `%SIGNALHUB_STATE%`）。

`custom` 的 200 响应**不做信封判断**：body 是你自己写的，无从知道「哪种服务出错时回 200 却说失败」，只能看状态码。

`telegram` 有一个特别之处：`chat_id` 按官方文档是**查询参数**，所以你填的地址是 `…/bot<token>/sendMessage?chat_id=<id>` —— 发送时整条查询串会被**搬进 body**，URL 上不留（SendMessage 只认表单体）。裸的 `…/sendMessage` 也能填，Telegram 会回 400，而那条状态码会显示在面板上那条钩子下面。

`pushdeer` 填官方文档给的那个地址就行：`https://api2.pushdeer.com/message/push?pushkey=<key>`（自架版把域名换成你的）。**`pushkey` 留在 URL 上不动**——那是它文档里的位置，查询串和表单体它都会读。两点值得说明：

- **只填服务器地址也能用**（自架版 README 里给的就是 `host:8800`）：主机后面没有路径时会自动补上官方的 `/message/push`（POST 到根路径会回 405）。写全了的地址一个字都不动，包括反代在别的路径下的自建服务。
- **`type=text` 是故意的**：PushDeer 默认按 **markdown** 渲染正文，而摘要里的 `·`、`—` 和会话消息里的 `*`、`_` 会被吃成排版标记。

**`200` 不等于成功。** 有几个服务在应用层出错时照样回 200，把原因写在响应体里：PushDeer `{"code":…}`（一个失效的 key 实测回的是 `200 {"code":80501,"error":"错误的Key"}`）、飞书 `{"code":…}`、企业微信/钉钉 `{"errcode":…}`、Slack `{"ok":false}`。这些预设会多看一眼那个信封，**在 200 里说失败了就按失败记**，并把服务自己给的那句话（「错误的Key」而不是「失败」两个字）显示在面板上。认不出形状的响应（例如你自己的纯文本接收端回了个 `ok`）不当成失败——那只是多看一眼，不该把一次真发出去的推送判成失败。

那一行文字的形态是 `[SignalHub] 需要授权 · 构建 — 等你批准 (2m)`：状态、**组显示名**（你在「会话 → 各组的显示」里改的名字优先）、说明、已经持续多久。不限定组的钩子写的是全局聚合，所以没有组名那一段。

**多个组同时变化时合并成一条，但会写清一共几组**：`[SignalHub] 出错 / 阻塞 · deploy 等 3 组`（英文是 `deploy and 2 more`）。合并是为了不刷屏，但只写一个名字等于谎报范围 —— 三个组一起失败时，「另外两个也挂了」正是最该知道的那一半。`{groups}` 里是全部组名。

**触发语义**：只在**发生跃迁**时触发（同一个状态内的变化不算，例如某个会话的说明文本改了）。这一点和系统通知一致——一轮工具调用会触发几十次状态推送，按「每次变化」触发就成了骚扰。

`groups` 决定看谁的跃迁，两种语义都是有意保留的：

- **空**：看**全局聚合**。一组在等授权、另一组在跑，整体是 `permission` —— 这时不该因为「某个组变成 `error` 了」就发。现有的钩子都是按这个配的，所以默认不变。
- **非空**：这些组**各自**的跃迁都算数，不必等它成为全局最高的那个。想「ci 失败发到 A、deploy 失败发到 B」就用它。

**请求体**（只对 `preset: "raw"`）：

```json
{
  "snapshot": {
    "aggregate": "permission",
    "paused": false,
    "since_ms": 1791683689000,
    "message": "需要批准: rm -rf build",
    "groups": [ /* 与 GET /v1/state 的结构完全一致 */ ]
  },
  "at_ms": 1791683690537
}
```

`at_ms` 是触发时刻（epoch 毫秒）——接收方多半要记时间，而 `since_ms` 是状态起点。

**行为约定**：

- **异步**执行，每条钩子独立。一条失败不影响其它钩子，也不影响状态机。
- HTTP 有 3 秒连接 / 10 秒总超时；命令有 10 秒超时，超时会被终止（挂死的钩子不该把 tokio 的阻塞线程池占满）。
- 命令的 stdout / stderr 全部丢弃——钩子是拿来触发副作用的，它的输出没地方去。
- 失败只写 stderr（`[signalhub] 钩子执行失败: …`），不重试。本地状态灯不该因为远端不可达而变复杂。
- **目标留空的钩子不触发也不报错**：那是编辑器里的中间态（刚点「添加」还没填），面板上会标「未填目标」。
- **面板上有「发送测试」**：忽略 `when` 和组过滤，把已配置的每条各发一遍，结果（HTTP 状态码 / 失败原因）就地显示在每条钩子下面，并写进 `~/.signalhub/outbound.json`（重启后还在）。配完先点它一下 —— 「等下一次真实跃迁」和「其实没发出去」从外面看是一样的。
- **每条钩子还有自己的「测这条」**：只发那一条。配了五条钩子时，上面那颗总按钮会让团队群收到五条测试消息 —— 测试按钮本来是给人信心的，变成骚扰就没人敢点了。
- **`respect_quiet` 跳过不记为失败**：日志记的是「我配的东西发出去了没有」，静音不是一次尝试。这时也不会打 stderr —— 那会让勿扰看起来像故障。

> **关于 `type: "command"` 的安全性**：它会执行本地命令。信任模型和 git hooks / npm scripts 一样——配置文件在你自己的主目录里，能改它就能执行任何东西。所以**没有**额外的开关：多一个开关只会给人一种「关掉就安全」的错觉，而配置文件本来就在你手里。不要把别人的 `config.json` 直接拿来用。

**ntfy 示例**：`url` 填 `https://ntfy.sh/<你的主题>` 即可，ntfy 会忽略 JSON body 里不认识的字段并显示一条通知。

### 4.10 不用 CLI 的最小接入

任何程序只要能发 HTTP 就能上报，无需安装 CLI：

```bash
curl -sf -m 1 -X POST "http://127.0.0.1:$(cat ~/.signalhub/port)/v1/state" \
  -H "Authorization: Bearer $(cat ~/.signalhub/token)" \
  -H 'Content-Type: application/json' \
  -d '{"state":"working","session":"'"$MY_SESSION_ID"'"}' || true
```

`-m 1` 保证不阻塞，`-sf` + `|| true` 保证失败不影响调用方。

### 4.11 Gemini CLI

配置位置：`~/.gemini/settings.json`（用户级）、`<repo>/.gemini/settings.json`（项目级）。形状与 Claude Code 同构，但**没有 `async`**（那是 Claude Code 的扩展字段，它的文档里没有），改带 `timeout`：

```json
{"hooks":{"SessionStart":[{"hooks":[
  {"type":"command","command":"signalhub hook gemini","timeout":5000}]}]}}
```

**装 8 个事件**（PascalCase）：

| 事件 | 映射 |
|---|---|
| `SessionStart` | `idle` |
| `BeforeAgent` | `thinking` |
| `PreCompress` | `thinking` |
| `BeforeTool` / `AfterTool` | `working` |
| `Notification` | `attention` |
| `AfterAgent` | `done` |
| `SessionEnd` | 清除会话 |

stdin 字段：`session_id`、`transcript_path`、`cwd`、`hook_event_name`、`timestamp`；`SessionStart` 另有 `source`（**这是对方的字段**：`startup` / `resume`，和我们上报体里的 `source` 不是一回事，见 §2.3.1），工具事件另有 `tool_name`、`tool_input`。

**刻意不装** `BeforeModel`、`AfterModel`、`BeforeToolSelection`：这三个每次模型调用都触发，装上去灯会一直在闪而信息量为零。

两条要注意的：

1. **它没有「需要授权」事件。** 权限点靠 hook 的返回值决定，而上报型 hook 不返回值。所以 `Notification` 是唯一的「有事要你看一眼」信号 —— 但**官方参考里没写它确切的触发条件**，这里按「通知 = 有事」映射成 `attention`（最轻的那一档）。映射偏了的表现是多几盏黄灯，不会漏掉真正的异常。
2. **stdout 必须是纯 JSON。** Gemini 要求 hook「除了最后那段 JSON 之外不得往 stdout 打任何东西」，而 exit 0 时它会把 stdout 当 JSON 解析。所以 `signalhub hook gemini` 会往 stdout 打一个 `{}` —— 这是**全项目唯一一处违反「hook 模式 stdout 必须为空」**的地方，理由写在 `bin/signalhub.rs` 里：空 stdout 算不算合法 JSON 它没写清楚，而 `{}` 在两种解读下都安全（合法的 JSON，且不含任何 decision 字段）。其余几家都明确接受空 stdout，所以不加。

`timeout` 是**毫秒**（默认 60000），这里设 5000。Gemini 的 hook 是**同步**的（没有 async 开关），所以超时保护是必需的。

### 4.12 Goose

**Goose 走的是插件，不是共享配置。** 装的是我们自己的一个目录：

```
~/.agents/plugins/signalhub/
├─ plugin.json          插件清单（Goose 靠它发现插件）
└─ hooks/hooks.json     hook 定义
```

```json
{"hooks":{"PreToolUse":[{"hooks":[
  {"type":"command","command":"signalhub hook goose","timeout":5}]}]}}
```

**这条路比改共享配置更安全**：两个文件都是我们自己建的，不存在「解析不了用户手写的内容」这回事；卸载时整个目录删掉即可（名字就叫 signalhub，不会误伤）。

**装 7 个事件**：

| 事件 | 映射 |
|---|---|
| `SessionStart` | `idle` |
| `UserPromptSubmit` | `thinking` |
| `PreToolUse` / `PostToolUse` | `working` |
| `PostToolUseFailure` | `attention` |
| `Stop` | `done` |
| `SessionEnd` | 清除会话 |

**payload 的字段名自成一格**，这是接它最容易踩岔的地方：

- 事件名在 **`event`**，不是 `hook_event_name`（其余几家都是后者）；
- 工作目录在 **`working_dir`**，不是 `cwd`；
- 会话 id 仍是 `session_id`。

**刻意不装** `BeforeReadFile`、`AfterFileEdit`、`Before|AfterShellExecution`：读文件是高频事件。Goose 也明确说了它**不发** `SubagentStart` / `SubagentStop`，那两个不用考虑。

`timeout` 是**秒**（默认 30），这里设 5 —— 和 Gemini 的毫秒差三个数量级，`hooks.rs` 里专门有个带注释的函数说明这件事。

同样**没有 `PermissionRequest`**：Goose 的授权靠 `PreToolUse` 返回 `decision: "block"` 实现，上报型 hook 不返回值。

### 4.13 `signalhub run`：通用适配，不需要知道对方的 hook 格式

上面每一家都要「配置路径 + 事件名 + handler 形状」三样确切信息，而这三样各家都不同、也一直在变。**`run` 是绕开这件事的那条路**：

```bash
signalhub run --agent aider -- aider --model sonnet
```

它把一条命令包起来上报，不关心对方是什么：

| 时机 | 上报 |
|---|---|
| 命令启动前 | `working` |
| 跑的过程中 | 每 20 秒续期一次（TTL 60 秒） |
| 退出后 | 退出码 0 → `done`，非零 → `error` |

**任何跑在终端里的工具都能这么接。** `--agent` 的名字随便填（服务端不校验，它只是上报体里的一个标识），上报体会带 `source: "custom"`（见 §2.3.1）—— 包装器是用户自己的东西，不是我们装进配置里的 hook。

#### 四条设计约束

1. **退出码原样传出去。** 包一层不能改被包命令的语义 —— 否则 CI 里 `signalhub run -- make test` 会永远绿，那是最坏的一种「集成」。这也是唯一一个不遵守本文档开头那张退出码表的子命令。
2. **stdout / stderr 原样透传**（继承父进程），所以管道、重定向、颜色都照旧。
3. **上报失败不影响被包的命令。** 灯没开、端口读不到 —— 命令照跑，只在 stderr 上**提醒一次**（不是每次心跳都提醒，那会把被包命令的输出淹掉）。用户是来干活的，这个顺序不能颠倒。
4. **被包命令自己的选项写在 `--` 之后。** 那之后的一切原样交给它 —— 否则 `--message`、`--ttl` 这种重名选项会被我们吃掉，而且**不报错**，只表现为对方莫名其妙少了个参数。

#### VS Code 系

**跑在集成终端里的**（包括 VS Code 自己的任务）用同一条命令。`tasks.json` 里：

```json
{
  "label": "跑智能体",
  "type": "shell",
  "command": "signalhub run --agent myagent -- ${input:agentCommand}"
}
```

（`input` 那里填实际命令；`${input:...}` 是 VS Code 自己的变量语法，不是我们的。）

**只存在于侧边栏面板里的扩展**（Cline / Roo Code / Continue 这类）**接不了** —— 它没有外部进程可包、也没有可写的 hook 配置。这不是偷懒：通用的办法要么包一个进程、要么写一份配置，而这两样它都不给。要用就得等那个扩展自己提供集成点。

#### 已知边界

- **Ctrl-C 掉包装器**时收尾那段跑不到，所以不会报 `done` —— 会话会在 TTL（60 秒）之后转 `stale`，再过宽限期消失。这是刻意的兜底，不是 bug。
- 心跳是 HTTP 请求，所以**命令跑多久就发多久的请求**（每 20 秒一次，本机回环）。跑一整天的任务会发几千次，但每次都是几字节的本地回环。

### 4.14 牌上的「正在做什么」

`hook` 这条路上，`message` **不用你提供**：工具事件（payload 里带 `tool_name`）会被
自动压成一句话，填进上报的 `message`。

```
PreToolUse  tool_name=Edit  tool_input={file_path: "/proj/src/state.rs"}
            → message = "改 state.rs"

PreToolUse  tool_name=Bash  tool_input={command: "cargo test --all"}
            → message = "执行 cargo"
```

牌上的「消息」那一行默认是开的（窗口高度也为此留着第二档），所以这条让 hook 用户
**开箱就能看到「卡在哪一步」**，不需要每个 agent 都去配一句 `--message`。

**只取一个词，绝不整条打出去。** 这是有意的：`command` 可能带密钥
（`API_KEY=xxx curl ...`），而这句话会进灯的状态、系统通知正文和消息流。所以规则是：

| 来源 | 取什么 | 例 |
|---|---|---|
| 路径类字段（`file_path` / `path` / …） | 末段 | `/a/b/server.rs` → `server.rs` |
| 搜索类字段（`pattern` / `query`） | 原样，截断 | `resolve_group` |
| `command` / `cmd` | **第一个不是 `KEY=value` 的词**，再去掉目录 | `API_KEY=sk-1 npx vite` → `npx` |
| `url` | 只留主机名 | `https://docs.rs/tauri/latest` → `docs.rs` |

一律截断到 32 个字符（按**字符**截，中文不会被切成半个字）。

**认不出来的工具名原样显示**，不按关键字猜动词 —— `TodoWrite` 里有 "write"、
`ExitPlanMode` 里有 "plan"，按关键字来会一路认错，而认错比认不出来更糟。
所以看到 `message` 是 `TodoWrite` 这种，是预期行为，不是 bug。

**没有 `tool_name` 的事件（`SessionStart` / `Stop` / `UserPromptSubmit` …）
根本不发 `message` 这个键。** 服务端是**每次上报整体替换** `message` 的，所以
`PreToolUse` 和 `PostToolUse` 都会带上同一句（这两步的 payload 都有 `tool_name`）；
只带一个的话，牌上那行会在两步之间闪一下空。

要自己给一句话，仍然用 `--message`；命令行上显式给的**优先于**自动生成的这句。

#### 会话标题（`name`）

**hook payload 里没有会话名** —— 11 家接入里没有一家带。但 Claude Code / Codex /
Cursor / Gemini 的 payload 带 `transcript_path`，标题就写在那个 jsonl 里：

```
{"type":"custom-title","customTitle":"修登录"}    ← 用户在智能体里改的名字
{"type":"ai-title","aiTitle":"排查登录失败"}      ← 智能体自动起的
```

取 `custom-title` 优先，没有才用 `ai-title`，都没有就不发 `name` 这个键（服务端
沿用上一次记住的，**不是把名字清空**）。

读取是**有界**的：先读尾部 8 KB（改名是往末尾追加），没找到再读开头 64 KB
（第一条 `ai-title` 写在文件第 2 行左右；只读尾部会漏掉「开局起好名、之后没再改」
的会话 —— 实测一个 8 MB 的 transcript 就是这样）。按 `(路径, mtime, size)` 缓存，
文件一变就重读，所以改完名下一次 hook 就生效，不必重启任何东西。

只有那四家有 `transcript_path`；Goose 与插件式三家（§4.15）没有，名字自动降级为
`cwd · agent` 拼名。外部上报方想自己给标题，直接在请求体里传 `name` 即可。

### 4.15 插件式接入（opencode / Pi / Hermes）

有几家智能体**不支持往共享配置里插 hook 条目**，但支持「启动时自动加载某个目录下的
文件」。对这几家，接入方式是**写一份我们自己的插件源码**进去 —— 不需要解析用户的任何
文件，卸载就是删掉那个文件。

这比前几节的 JSON 路线安全得多，所以是**优先选择**：没有「解析失败就中止，绝不覆盖」
那一步（那个文件本来就是我们的），也没有「用户手写的内容被重写」的风险。

| 智能体 | 装在哪 | 对方怎么加载它 |
|---|---|---|
| **opencode** | `~/.config/opencode/plugins/signalhub.js` | 启动时自动加载该目录下所有 js / ts（源码按 **V2** 的插件形状写） |
| **Pi** | `~/.pi/agent/extensions/signalhub.ts` | 启动时自动发现该目录下的扩展 |
| **Hermes** | `~/.hermes/plugins/signalhub/`（清单 + 代码两份文件） | 启动时扫描 `~/.hermes/plugins/` 下的插件目录 |

前两家的路径是**一个文件**（同名文件可能是别人写的，所以只删那一个）；Hermes 的是一个
**我们独有的目录**，卸载时整删。是文件还是目录不用查表 —— 看那个路径自己是什么就行。

源码头部有一行 `signalhub-plugin-format: <N>`：接入页拿它和当前版本的模板版本比，
旧文件没有这一行（或版本不符）就提示「重新接入」。**它只表示模板内容变过**，和 app
的版本号是两件独立的事 —— 这样升级后不用假装重装就一定能更新，也不会每次发版都
把所有插件标成过期。

生成的源码里嵌入的是**我们自己解析出来的 CLI 路径**（`install hooks` 时算的那一个，
见 `hooks.rs::cli_program`；PATH 上有 `signalhub` 就用裸名字）。它把对方的事件翻译成
一条命令行：

```
signalhub <状态> --agent <名字> --session <会话> --cwd <目录> [--message <一句话>]
```

**所以这几家不需要新的 payload 映射**：走的是和 `run` / 手抄命令行完全相同的入口。
出站那条路（`signalhub clear --session <id>`）也一样。

**「装了没有」的判据是一行标记**（`signalhub-hook: <命令>`），不是「文件在不在」——
同一个路径上可能躺着用户自己写的插件，光看文件会把没装的说成装了。那一行同时也回答
「这条接入还跑得起来吗」：命令指向的程序被挪走之后，插件不报错、灯也不亮，两边都很
安静（同 §4.5 末尾那条警告）。

#### opencode

**这份源码写的是 opencode V2 的插件形状**：默认导出一个 `{ id, setup }` 定义。V1 那种
「具名导出 = 插件」的写法在 V2 里会被**直接拒绝加载**（opencode 的报错是 `Plugin must
export a default definition with an id and an effect or setup function.`），两种形状
没法共用一份文件，所以这份只面向 V2（V2 特意换掉了插件 API，见官方
`build/plugins/migrate-v1`）。**V1 未验证** —— 本机只有 V2 可测。

事件与状态的映射（只有这几个 —— 名字和形状来自官方 Plugins 文档，并在
**opencode 2.0.29** 上逐条实测过）：

| opencode 事件 | 状态 |
|---|---|
| `session.created` | `idle` |
| `session.execution.started` | `working` |
| `session.execution.succeeded` | `done` |
| `session.execution.interrupted` | `done`（被中断了，这一轮就是结束了） |
| `session.execution.failed` | `error`（带 `data.error.message`） |
| `permission.asked` | `permission` |
| `permission.replied` | `working` |
| `session.deleted` | 清除该会话（**不问位置**，见下） |

**V1 的 `session.idle` 在 V2 里不再发**（实测一整轮下来一次都没有）：一轮结束的信号
是 `session.execution.succeeded` / `.failed` / `.interrupted` 这三个（和 `session.created`
一样是 durable 事件）。照 V1 的老印象保留 `session.idle`，得到的会是一盏**永远停在
`working`** 的灯 —— 而且两边都不报错。

**没有 `thinking`**，也刻意没映射 `session.status` / `session.step.*` /
`session.reasoning.*` / `session.text.*`：前两个的形状官方没写全（猜错就是一个
「永远在忙」的假灯），后两个是**逐 token** 的 —— 映射它们等于按 token 起进程。
宁缺勿错。

**只报自己这个目录的会话。** opencode 会把这份插件**按目录实例化多次**（项目目录
一份、家目录一份…），而每个实例收到的都是**整个服务端**的事件流（实测：同一条事件
两个实例都收到）。不过滤的话，同一个会话会被它按两个不同的 cwd 各报一遍 —— 服务端
那边组名（`resolve_group`）和显示名（`session_label`）都是**后写覆盖**的，灯上就会
串成另一个目录的名字。位置从哪儿来：`session.created` 的 `data.location.directory`
是**唯一**带位置的事件，别的事件只有会话 id，所以没见过的会话回问一次
`ctx.session.get({ sessionID })`（答出来的结果缓存住，一个会话只问一次）。清会话
**不问位置**：清错最多白清一次（服务端重复清除不报错），而漏清会留下一盏再也不走的
假灯。

**四条约束**（生成的源码里也写着）：不许阻塞（事件流循环里只 `spawn` + `unref`，stdio
全丢掉）、不许抛（上报失败绝不影响 opencode，连事件流断了也不往外扔）、不许在不知道
会话 id 时发 `clear`（会话名会兜底成 `default`，清掉它等于把别的上报方的状态一起抹了）、
只报自己目录的会话。

#### Pi

事件与状态的映射（名字来自官方 extensions 文档）：

| Pi 事件 | 状态 |
|---|---|
| `session_start` | `idle` |
| `before_agent_start` | `thinking` |
| `tool_execution_start` | `working`（`--message` 只取工具名，如 `bash`） |
| `agent_end` | `done` |
| `session_shutdown` | 清除该会话 |

**`session_shutdown` 映射成「清除」是对的**（和 Hermes 那边相反，见下一节）：Pi 在
`/new`、`/resume` 时会先给**旧实例**发 `session_shutdown`，之后才是新会话的
`session_start`，所以它清的正是刚结束的那个会话。这条在官方文档里写得很明白（「After
a successful switch, pi emits session_shutdown for the old extension instance…」）。

会话 id 取 `ctx.sessionManager.getSessionId()`（uuidv7）；拿不到就退回
`getSessionFile()` 的**路径** —— 同样唯一，只是长一点。两个都拿不到时按上面那条
「不知道就不发 clear」处理。

`import type { ExtensionAPI }` 是类型导入，jiti 转译时会整个擦掉（不做类型检查），
所以用户没装 `@mariozechner/pi-coding-agent` 也照样加载。

#### Hermes

这一家是**一个目录 + 两份文件**（`plugin.yaml` 清单 + `__init__.py`），整个目录都是
我们建的 —— 所以卸载是整删那个目录（同 Goose），而不是删一个文件。

| Hermes hook | 状态 |
|---|---|
| `on_session_start` | `idle` |
| `pre_llm_call` | `thinking` |
| `pre_tool_call` | `working`（`--message` 只取工具名） |
| `post_llm_call` | `done` |
| `on_session_end` | `done` —— **不是**「清除」，见下 |

**`on_session_end` 映射成 `done` 而不是「清除」**，这条最反直觉，必须写在注释里：
官方文档明说它「fires at the very end of **every** `run_conversation()` call」——
也就是**每一轮**都发，不是进程退出才发。映射成 `clear` 会让灯在每一轮结束后闪没一次。
收尾交给 TTL（会话沉默后转 `stale`，再按 TTL 删除）。

**会话 id 只认 `session_id`，绝不拿 `task_id` 顶替。** `pre_tool_call` 的文档签名里
写的是 `task_id`，看起来像会话 id，但 Hermes 源码里它是
`effective_task_id = task_id or str(uuid.uuid4())`，**每一轮都会重来**一次 —— 拿它当
会话 id，会在灯上给同一场会话每轮多出一块牌。实际上 `pre_tool_call` / `post_tool_call`
的调用点**也传了 `session_id`**（`invoke_hook(..., session_id=session_id or "")`），
只是没写进文档的参数表；官方也建议回调一律接 `**kwargs`，所以用它是安全的。
`session_id` 为空时**不发 `clear`**（会误伤 `default` 组），只会上报一个全局会话。

工作目录取插件进程的 `os.getcwd()`：Hermes 的 hook 参数里没有工作目录，但插件就跑在
它自己的进程里，那个目录就是「在哪个项目里干活」—— 按目录分组（`group_by: cwd`）靠它。

Hermes 没有「需要授权」事件，所以接不了 `permission` 那一档（同 Gemini）。

### 4.16 HTTP 方式接入（`--http`，Claude Code 与 CSC）

命令式接入最现实的失败是**那条命令跑不起来**：应用被挪走（免安装版尤其常见）、裸命令名
不在 GUI 进程的 `PATH` 上……而智能体执行一个不存在的程序**不会报错**（它照常继续，
灯也不亮）。

HTTP 方式把这一整类失败去掉：配置里写的是一条本地 URL，智能体的进程自己 POST 过来。

目前只对**文档里写明了 HTTP hooks** 的两家开放：Claude Code 与 CSC（CoStrict CLI）。
CSC 是 Claude Code 的分支，官方 hooks 指南有独立的「HTTP hooks」一节，示例形状与下面
完全一致，并且写明端点收到的 JSON 与命令式 hook 在 stdin 上收到的一样 —— 所以服务端
`/v1/hooks/{agent}` 不用为它做任何事。其余几家（Codex / Cursor / Gemini / Goose /
WorkBuddy）**刻意不开**：没有查过的映射不写，否则失败形态是「装上了、永远不亮」。

```bash
signalhub install hooks claude-code --http   # 需要 app 正在运行（要读它的端口）
signalhub install hooks csc --http           # 写进 ~/.costrict/settings.json
```

写进 `~/.claude/settings.json` 的是：

```json
{
  "hooks": {
    "PreToolUse": [
      { "matcher": "*",
        "hooks": [ { "type": "http",
                     "url": "http://127.0.0.1:41320/v1/hooks/claude-code",
                     "timeout": 5,
                     "onFailure": "continue" } ] }
    ]
  }
}
```

字段都是官方文档里有的：`type` / `url` / `timeout`（**秒**，默认 600）/
`onFailure`（`"continue"` 是默认值，写出来是为了让人一眼看到它是故意的）。事件清单、
`matcher` 与命令式**完全相同**（同一张 `events()` 表）。

#### 两条硬约束

- **`timeout: 5` + `onFailure: "continue"`**：端点不在时（app 没开、端口变了）
  也**绝不允许**拖住或挡住智能体。这两项不是可调参数。
- **端点不需要 token，但只在绑回环时可用**（见 §2.2）。token 是每台机器一份的秘密，
  而这份配置在用户的 `settings.json` 里、是会被 commit 的文件；代之以两条防线：
  绑到 `0.0.0.0`（开了「允许局域网访问」）时该端点一律 **403**，以及 **256 KiB 的
  body 上限**。这也是为什么它是**唯一**一个与「局域网访问」互斥的功能。

#### 应答

认得的请求回 `200 {}`：这是上报端点，我们没有任何决定要交给智能体（`{}` 里没有
`decision` / `continue` 字段 = 「没有意见」）。三个例外都是「请求方本来就该知道」的那种：

| 状态 | 什么时候 |
|---|---|
| `403` | 端点整个关着（开了局域网访问），或请求带了 `Origin`（浏览器里的网页） |
| `400` | body 不是合法 JSON，**或者没有 `hook_event_name` / `event`**（v0.6.14 起） |

`400` 那条是 issue #39 补的：这个端点免鉴权，任何本机进程都能打，而原来连 `{}`
都回 200 —— 等于零成本确认「这个端口是 SignalHub」，也让 `hooks.log` 塞满没有信息量的
行。**只校验「是不是一个带事件名的 JSON 对象」**，不校验事件名在白名单里（各家的事件名
不同，白名单得跟着适配器走；认不出的本来就走 `ignored`）。

> token 对这个端点**没有意义**：同一个用户下的进程本来就能读 `~/.signalhub/token`。
> 它挡的从来不是本机进程，而是浏览器（`Origin`）和局域网（绑回环 + 403）。见 §2.2。

#### HTTP 式没有离线补报

这一点要提前说清（也是 issue #39 的附带发现）：CSC / Claude Code 的 HTTP hook
schema 里**没有 `async`**，所以每条事件最多同步阻塞 `timeout`（我们写 5 秒）；app
没在跑时 `onFailure: "continue"` 直接丢事件，**不像命令式那样进 `spool`**。

所以：**能用命令式就用命令式**，它才享受「app 没开也不丢」那条降级通道。HTTP 式
解决的是另一类问题（那条命令在 GUI 进程里跑不起来），代价是把补报这条路让出去。

#### 会被静默跳过的一种情况

`allowedHttpHookUrls`：用户一旦在**任何** settings 里定义了这个键，Claude Code
就只运行列表里匹配的 HTTP hook，其余的一律不跑。所以 `install hooks --http` 会先读
`~/.claude/settings.json`，发现这个键且我们的 URL 不匹配时**拒绝安装**并给出该写的
那一行（`"http://127.0.0.1:*"`）—— 装上去只会得到一个「接入了却永远不亮」的谜。
（我们**不**替你改这个键：那是安全设置，不该被一个上报功能悄悄改写。）

#### 与命令式的取舍

| | 命令式 | HTTP 式 |
|---|---|---|
| 依赖 | 那条命令必须跑得起来 | 无（只要 app 在跑） |
| 延迟 | 每次事件一个进程 | 一次本地 HTTP |
| 「正在做什么」那一行 | CLI 生成 | 应用生成（同一组词，见 `lang.rs`） |
| 局域网访问开着时 | 照常工作 | **端点关闭（403）** |
| 适配范围 | 11 家 | Claude Code、CSC |

两种模式写进**同一个**配置，所以「换一种」是原地改写整条 handler（不会留下
`url` 和 `command` 并存的怪条目），`uninstall` 也两种都认。

### 4.17 从灯上审批（`POST /v1/approve/{agent}`）

智能体在「这个工具调用可以吗」那一刻打到这个端点，请求**挂在这里等**（最长 45 秒），
直到有人在灯上点了允许 / 拒绝。

**端点不认名字，只认请求体的形状。** 判据只有一个：body 里有没有 `hook_event_name`。

| 请求体 | 谁在用 | 应答形状 |
|---|---|---|
| 带 `hook_event_name` | Claude Code 的 `PermissionRequest`，以及任何照这个形状写的 wrapper | `hookSpecificOutput` |
| 不带它（**中立协议**） | 脚本、CI、别家自己写的 wrapper、`signalhub ask` | `{"decision":…}` |

带 `hook_event_name` 的只认 `PermissionRequest` 一个事件；别的事件回 `{}` —— 它们不是
「要用户批准」的那一刻，替它们回答问题等于伪造一个决定。

中立协议的 body：

```json
{"session":"…","tool":"Bash","detail":"rm -rf build","target":"rm",
 "truncated":false,"danger":"delete","cwd":"/Users/me/project"}
```

- **只有 `detail` 是必填的**（非空字符串）。缺它直接 400：没有可显示的东西就不该来问。
- `tool` 缺省成 `ask`。`session` 缺省成 `ask-<agent>`（不叫 `default` —— 审批的账要能
  和别的入口分开）。
- `target` 是灯牌那一行里工具的短标签（`rm` / `Write`…）；不给就从 `detail` 第一个词取。
- `danger` 取危险分类的**稳定键**（`delete` / `force-push` / `rewrite` / `sql` /
  `pipe-shell` / `disk` / `privilege` / `permissions`）。有它就换成「红横幅 + 按住确认」
  的强调方式；认不出来等于没给。**服务端不猜** —— 调用方最清楚自己要干什么。
- `cwd` 决定这一问**归到哪个组**（`group_by = cwd` 时生效，和上报那条同一个字段、
  同一段代码）。它不进详情 —— `detail` 只放要批准的那件事。

**看不全就只能拒绝。** `detail` 超过 240 字符会被服务端截断；调用方自己截过就置
`truncated: true`。两种情况都只允许拒绝 ——「我没看全，但你可以」是这个功能最不能有的答案。

应答只有三种，两种形状各一份：

| 决定 | Claude 形状 | 中立形状 |
|---|---|---|
| 允许 | `{"hookSpecificOutput":{"hookEventName":"PermissionRequest","decision":{"behavior":"allow"}}}` | `{"decision":"allow"}` |
| 拒绝 | 同上，`"behavior":"deny","message":"<英文理由>"` | `{"decision":"deny","message":"<英文理由>"}` |
| 没有决定 | `{}` | `{}` |

`{}` 有三种情况：开关关着、超过 45 秒没人点、被同一会话的新请求顶掉。**永远不替用户
说「允许」**，也永远不在不该报错的时候报错。

那个开关是**应用级**的（`approve_tools`，默认关）：它关着的时候，上面每一条都回 `{}` ——
不管请求来自 Claude Code 的 hook、`signalhub ask`，还是你自己写的 wrapper。形状的唯一
区别是「回哪种应答」，闸门只有一道。

它和上报端点的差别是安全模型，不是实现细节：

| | 上报（`/v1/hooks/{agent}`） | 审批（`/v1/approve/{agent}`） |
|---|---|---|
| token | **不需要**（配置写在会被 commit 的 `settings.json` 里） | **需要**（它替用户做决定） |
| 局域网访问开着时 | 403 | **403**（只能在本机确认是本人） |
| 默认 | 开着 | **关着**（`approve_tools`） |
| 失败时 | 回 `200 {}` | 回 `{}`（没有决定，交回终端） |

#### 怎么接：两种闸门，强度完全不同

**强闸门 —— hook 的 stdout 被当成决定。** 这条路绕不过去：hook 阻塞在那里，回答直接
改变智能体下一步做什么。

- Claude Code：`signalhub install approve claude-code`。默认装命令式（hook 里是
  `signalhub ask … --stdin --format claude`），**token 不进它的配置**；`--http` 是老的
  HTTP 式（配置里会存那对 Bearer 头）。
- 别家：写一条 command hook 跑

  ```
  signalhub ask --agent <你的 id> --stdin --format claude
  ```

  `--stdin` 读的是 Claude 生态的字段（`hook_event_name` / `session_id` / `tool_name` /
  `tool_input`），所以任何同构的 hook 把 stdin 直接递进来就行；字段不一样就用 `--tool` /
  `--detail` / `--target` / `--danger` 显式传，别指望它猜。
- 形状能读但**不是** `hookSpecificOutput`：用 `--format json` 拿中立形状，自己写一层
  翻译。

**弱闸门 —— 动手之前先问一声，但它不是闸门。**

```
signalhub ask --tool Bash --detail "rm -rf build"
```

| 退出码 | 含义 |
|---|---|
| `0` | 允许 |
| `10` | 拒绝，stdout 就是那句理由 |
| `11` | 没人答（超时 / 开关关着 / 被顶掉）—— 按你自己的保守默认处理 |
| `3` | 应用没在运行 |
| `1` | 参数或服务端错误 |

这条路没有 hook 在拦：`ask` 只是调用方**自己主动**问了一句。所以只有它自愿遵守才成立，
汇报时也不能说成「用户批准过了」。默认 `--format text`（给人看），`--format json` /
`--format claude` 是机器格式：**任何失败路径都打印 `{}` 并退出 0**，原因写 stderr ——
机器格式是给别人的程序读的，不能弄坏调用方。

灯上两个接口（都要 token）：

- `GET /v1/approvals` → `{"approvals":[{"id","session","agent","tool","target","detail","truncated","danger","allowable","age_ms"}]}`
  （按等待时长排，最久的最前；超过 45 秒的条目在读取时就被扫掉了）；
  `danger` 是危险分类的**稳定键**（`delete` / `force-push` / `rewrite` / `sql` /
  `pipe-shell` / `disk` / `privilege` / `permissions`），认不出来就是 `null`。
  它**只影响强调方式**（红横幅 + 按住确认），和 `allowable` 是两件事 ——
  危险不等于不给放行，看不全才是不给放行。

  `detail` 可能是**多行**（`hookmap::approval_detail`）：`Bash` 第二行是
  `@ <cwd>`，`Write` / `Edit` 的路径后面跟 `(+行数)` / `(+N -M)` 和三行预览
  （`+` / `-` 前缀，装不下时末尾 `… +497`）。这些**都是记号，没有可翻译的文案** ——
  界面要显示什么自己决定。预览和工作目录是**装饰**：它们装不下只是不显示，
  不会让 `allowable` 变成 `false`（那条只由核心内容是否被截断决定）。
- `POST /v1/approvals/{id}`，body：

  ```json
  { "decision": "allow" }
  { "decision": "deny" }
  { "decision": "deny", "reason": "safer" }
  { "decision": "deny", "reason": "custom", "custom": "这条先别动，我来" }
  ```

  `reason` 可取 `unsafe` / `safer` / `explain` / `custom`，**省略或认不出来一律按默认那句**
  （拒绝不能因为参数写错而失效）。`custom` 截到 200 字符，全空白时同样退回默认。

  成功回 `{"ok":true}`；`allow` 只在该条 `allowable: true` 时被接受 —— 详情被截断的
  命令只能拒绝，或者回终端自己看，这时回 `{"ok":false,"error":"…只能拒绝…"}`。

  可选的 `x-signalhub-source` 请求头记录**是谁点的**：`web`（浏览器面板）或
  `lamp`（灯窗自己，走的是 Tauri 命令不是这条接口）。不带这个头记成 `api`。

拒绝的理由会变成应答里的 `message`（Claude 形状是
`hookSpecificOutput.decision.message`，中立形状是 `decision.message`）进模型上下文 ——
**那句是英文**（模型读英文），界面上的中文只是同一个键的另一面。

命令全文只出现在这条本地接口和灯窗里；上报、通知、出站钩子带的都是那个短词。

历史（`get_approval_history`，Tauri 命令，不是 HTTP）读的是
`~/.signalhub/approvals/YYYY-MM-DD.jsonl`：一条一次审批，`decision` 为
`allow` / `deny` / `expired`，`source` 为 `lamp` / `api` / `web` / `system`
（`system` = 超时 / 被顶掉 / 会话结束，没有经过任何界面）。保留 30 天，
文件 `0o600`、目录 `0o700`。

### 4.18 自定义智能体预设（`~/.signalhub/agents.json`）

`Agent` 是一张**编译期写死**的表：每加一家就要改代码、发版。而「冷门智能体」的
长尾极长 —— 但它们里的大多数是 Claude Code 的同构克隆（事件名、`matcher` 语义、
stdin 字段全都照抄），差异只有**配置路径和名字**。这一类不需要改代码：写进这个
文件，它就和内置的那十一家一样出现在「接入」页，接入 / 卸载 / 状态探测全部照常。

**不想手写：让智能体自己接上报。** 「接入 → 自定义智能体」和「指南」页各有一枚
「复制接入提示词」，生成一段**给智能体看的**说明（`src/lib/onboardingPrompt.ts`，
中英各一份）。它让对方依次：确认 CLI 在哪 → 判断自己是不是内置（是就一条
`install hooks` 结束）→ 查自己的 hook 格式与同构家族 → **追加**一条预设 → 装 hook
并验证；格式不通时退到 `signalhub run` 或直接 POST。段落里的内置清单、可用 `family`、
`agents.json` 路径、数据目录、端口和 **CLI 程序路径**全部取自运行时的 `detect_agents` /
`custom_agents_info` / `get_endpoint`，**不另存一份常量** —— 加一家适配不会漏改。

**「CLI 在哪」不能写死成 `signalhub`。** 打包版（Windows 免安装版是典型）根本没有把
CLI 加进 `PATH`，它就在 app 旁边；提示词若写裸名，对方的智能体会在第 0 步查 `PATH`、
查不到就停下来要求用户「把 CLI 加进去」—— 而那条路不该走：解压目录一挪就废，本来也
不需要挪。所以 `get_endpoint` 多给一个 `cli` 字段（`hooks::cli_for_prompt`）：`PATH` 上有
就返回裸名，否则返回 app 自带那份的**绝对路径**；前端按有没有路径分隔符分两套文案，
带空格的路径一律加引号，并提醒 Windows PowerShell 要用 `&` 调用符。
它要求拿不准 `family` 时列候选而不是猜（猜错会写出一份看着正常、却永远不报状态的
hook），也不接收 token，只指向 `~/.signalhub/token`。

**写入有命令，不必手改文件。** 两条入口共用 Rust 里同一份 `agents::add`
（`src-tauri/src/agents.rs`），所以校验和落盘格式完全一致：

- CLI：`signalhub add-agent --id <id> --name <name> --family <family> --config <path> [--marker <path>] [--command <name>] [--replace]`，给终端和外部智能体用。
- Tauri IPC：`add_custom_agent(id, name, family, config, marker?, command?, replace?)`，给面板里将来的添加表单 / 本机自动化用（`src/lib/useAgents.ts` 有 `addCustomAgent` 封装）。返回 `AddResult { id, outcome, path }`，`outcome` 是 `added` / `unchanged` / `replaced`。

**为什么外部智能体走 CLI 而不是 IPC**：它跑在终端里，够不到 webview 的 IPC；CLI 用
`#[path = "../agents.rs"]` 把同一个模块编进自己的二进制（见 §3），所以两条路写出
来的文件一模一样，不存在「终端写的和界面写的不一致」。

命令保证的，正好是手写最容易出错的那几件：

- 复用加载器的 `validate()`：id 白名单 / 长度 / 内置重名、`family` 白名单、路径不含
  `..`、`command` 不带空格；**额外**禁止 `--config` 指向 `~/.signalhub` 自己 —— 否则
  一次 `install hooks` 会写坏我们的配置。手写时这条只能靠文档提醒。
- 按 `serde_json::Value` 改而不是反序列化重写：已有条目、暂时读不懂的条目、
  `_说明` 这类未知键全部原样保留；顶层是裸数组就仍是裸数组。
- 旧文件不是合法 JSON、或顶层对象没有 `agents` 数组时**拒绝覆盖**，让用户先修 ——
  一次「添加」不能悄悄抹掉手写的东西。
- 幂等：同一条再执行一次返回 `unchanged`，连文件都不碰；同 id 但内容不同默认拒绝，
  显式 `--replace` / `replace: true` 才覆盖，且替换原位而不是追加一条重复 id。
- 落盘走 `config::atomic_write`（同目录 tmp + rename + `sync_all`），和 settings /
  token 同一套。写入后 `detect_agents` 每次重读，不用重启；设置窗重新获得焦点时补拉。

**已知边界**：这是 read-modify-write，`atomic_write` 的锁只管本进程；两个进程同一
瞬间各加一条会丢一条。这个入口按「一条一条地加」设计，不是高频写入。

```json
{
  "agents": [
    {
      "id": "my-agent",
      "name": "My Agent",
      "family": "claude-code",
      "config": ".my-agent/settings.json",
      "marker": ".my-agent",
      "command": "my-agent"
    }
  ]
}
```

| 字段 | 必填 | 说明 |
|---|---|---|
| `id` | ✅ | 上报用的名字，也是 CLI 的 `--agent` 值。归一化成小写 + 连字符（`My_Agent` → `my-agent`），**不许和内置的十一家重名**（别名也算） |
| `name` | ✅ | 界面上显示的名字 |
| `family` | ✅ | 和哪一家**同构**。决定事件表、条目形状、映射规则。只能是 `claude-code` / `csc` / `codex` / `cursor` / `gemini` / `goose` / `workbuddy` —— 插件式的三家（`opencode` / `pi` / `hermes`）暂不支持 |
| `config` | ✅ | hook 配置写在哪。相对主目录，或绝对路径。**不能含 `..`** |
| `marker` | | 判断「这台机器上有没有它」的目录痕迹，相对主目录或绝对路径 |
| `command` | | PATH 上的命令名，同样用来判断装没装。不能带参数或空格 |

顶层既可以是 `{"agents": [...]}`，也可以直接是一个数组。**未知的顶层键一律忽略** ——
所以 `_example` 纯粹是写在文件里的说明书，不会变成一条真实的接入（新建文件时
里面就是它，照着抄进 `agents` 即可）。「接入」页的「打开配置文件」按钮会在文件
不存在时先建出这一份。

**几条刻意的规则：**

- **部分成功。** 一条写错不影响别的：认得的条目照常出现，读不懂的原因逐条摆在
  「接入」页上（`第 2 条：不认识的 family "nope"`）。静默忽略是这类配置文件最坏
  的失败方式 —— 用户改了文件、点了接入、什么都没发生。
- **`family` 决定一切机制，`id` 只决定上报的名字。** 装出来的命令是
  `signalhub hook my-agent`，而事件表、条目形状、写哪个键全部来自 `family`。
  映射表因此**一行都没改**：CLI 收到 `hook my-agent` 时先查 `agents.json` 知道
  它属于哪一家，再用那张表。
- **只支持命令式接入。** `--http` 与「从灯上审批」都建立在「这一家的文档写清了
  它能回什么」之上，而用户自己加的那一条没人验证过 —— 界面上那两个按钮对自定义
  条目不出现，CLI 会明确拒绝。审批那条尤其如此：SignalHub 只代装内置的 Claude Code，
  自定义条目要接就用 `signalhub ask` 自己写（见 §4.17）。
- **不带 `SIGNALHUB_PID` 前缀。** 那个前缀只在实测过「`$PPID` 就是智能体自己」的
  Claude Code（Unix）上安全；把短命 shell 的进程号当成智能体，会让会话在第一次
  工具调用之后就被探活收掉 —— 比「沉默」糟得多。Windows 上自定义预设仍可能拿到
  进程号：`hook` 子命令会自己沿父进程链找智能体（见 `win_pid.rs`），找不到就不报、
  回落 30 分钟兜底，不会误报短命 shell。
- **改动即时生效**：每次 `detect_agents` / `hook` 都会重新读这个文件，不需要重启。

**它做不到什么：** 事件名是另一套、或者 hook 写在 YAML 里的智能体，这个文件帮不上
忙 —— 那需要一个新的 `Agent` 变体（新的 `events()` 与 `map_event`），是代码不是配置。
`signalhub run` 那条路（§4.13）对这类智能体仍然可用，而且不需要知道它的 hook 格式。

### 4.19 只读发现（`signalhub discover`）

`signalhub discover [--json] [--root <目录>]` 回答「这台机器上装了什么」——
和 `diagnose` 的**方向相反**：diagnose 从预设出发查每一家，discover 还补了从目录
反查的一半。输出两类结果：

- **内置预设的命中**：`both`（目录+命令都在，完整安装）/ `marker_only`（目录在、
  命令不在 PATH）/ `command_only`（反之）/ `none`（不输出）。半安装是最常困惑的状态：
  东西明明装了，灯却不亮。
- **未内置的候选目录**：主目录下含 `settings.json` / `hooks.json` / `plugins` /
  `extensions` / `agents` 之一的隐藏目录，每条给家族猜测 + 置信度 + 一条可直接复制的
  `signalhub add-agent ...` 命令草稿。

**只读是硬约束**：不装 hook、不改 `agents.json`、不跟随符号链接、不读任何文件
内容（只看目录名与标志文件是否存在）。跳过 `.ssh` / `.aws` / `.gnupg` / `.kube` /
`.docker` / `.config/gh` 等敏感目录。家族猜测只是猜测，置信度明示给用户，决定权
在他手上 —— 一个自动写配置的「发现」比不发现更危险。

`--json` 给脚本用，字段是 `{ root, builtins: [...], candidates: [...] }`；不加则输出
中英双语随界面语言走的文本。`--root` 可指向任意目录，默认用户主目录；便携安装 / WSL
里扫不到（主目录布局不同），需在文档里写明。

---

## 5. 降级通道：app 没在跑时不丢事件（已实现）

hook 上报是「一次 HTTP」。app 没在运行时（重启电脑、退出 app、刚装还没启动），**这条事件以前会静默消失** —— hook 在后台跑，用户根本不会发现灯少了什么。

现在：CLI 在**投递失败**时把这一条追加到 `~/.signalhub/spool.jsonl`，app 下次启动时按原顺序补进状态机，然后删掉这个文件。

- **攒什么、不攒什么**（v0.6.14 起）：连不上（app 没开、刚重启）攒；**401 / 403 也攒** —— 认证被拒说明请求在**处理之前**就被挡下了，这条确定没进状态机，重放不会重复（它是 0.6.13 里 `port`/`token` 变陈旧之后「一直在失败又一直在丢」的那条路，见 issue #37）。其余 4xx 是这次请求本身不对，重放只会再错一次；超时和 5xx 也不攒 —— 超时的那个请求可能已经被处理过，重放会造成重复，而重复的一条会把已经前进的状态倒回去（一次迟到的 `done` 能让 `working` 复活）。
- **先重读端点，再决定攒不攒**：401/403 时 CLI 会重新读一遍 `port` / `token` 再试一次（app 重启后端口会变）。仍然被拒才落盘。
- **有界**：最多 200 条 / 256 KiB，超了**从最老的丢**，**同一会话只留最新一条**（v0.6.14 起）。hook 是每次工具调用都会跑的，没有上限的话，一次「app 忘了开」的周末就能堆出几百 MB。写盘失败一律忽略 —— hook 是用来监控别人的，自己不能变成故障点。
  - 去重是为了别让「一个跑了上百次工具的会话」把位置吃光：它重放时只需要最后那一条状态，而真被挤掉的会是旁边那个只报过一次、用户正在等的会话。
  - **它不保证零丢失。** 越界时最早的那部分一定没了，`hooks.log` 会写明「这次为腾位置丢掉了 N 条更早的记录」；平时那句提示也改成了「已暂存，但不是全都记得住：上限 200 条」（issue #38 —— 原来的「已存下，app 启动后自动补上」让用户以为断线期间的事件全在）。
- **补进来的记录按「原本那一刻」起算**：过了 TTL 的直接丢掉（它确实过期了，补出来只会是一块「沉默」的牌），没过期的按剩余时间算 —— 所以它消失的时刻和当初正常上报时完全一致。`clear` 那条**不看 TTL**，所以离线期间结束的会话不会变成幽灵牌。
  - 一个直接后果：离线太久时，某个会话的**最后一条状态**也可能过期，于是灯上完全没有它。这是对的（它确实结束了），但要说清 —— `signalhub diagnose` 的「待补报」段现在会写明上限、去重规则和这两条 TTL 规则（issue #36）。
- 补了什么、丢了多少，都在 `~/.signalhub/hooks.log` 里留一行（`[spool] 重放 N 条，丢弃 …`）。
- 已知的取舍：重放**不追溯「已持续」**（牌上的时长从补进来的那一刻重新算起）。

文件格式是一行一条 JSON，两个进程之间的便条，**不是**给人手写的接口：

```json
{"at_ms":1730000000000,"op":{"kind":"report","body":{"state":"working","session":"a"}}}
{"at_ms":1730000000000,"op":{"kind":"clear","session":"a"}}
```

`op` 存的是**意图**（上报 / 清除）而不是 HTTP 的 `method` + `path`：重放要按它决定走哪条 ingest 路径，而重新解析一遍我们自己拼出来的 URL 只是把「我知道这是什么」绕一圈再说一遍。坏行（手改、截断、两个进程交错写花）会被跳过，不影响其余记录。设计取舍与内部实现见 `docs/architecture.md` §3.23。

---

## 6. 多机聚合：一台机器看所有机器（v0.4.2 起）

SignalHub 可以当 **hub**：把别的机器上的看板拉过来，合并进同一盏灯、同一个收件箱、
同一块只读看板。完整方案见 [plan-multi-machine.md](./plan-multi-machine.md)。

### 6.1 方向是「拉」，不是「推」

hub 每 `machine_poll_ms`（默认 2 秒）对每台已配置的对端发一次：

```
GET {对端地址}/v1/state
Authorization: Bearer {对端的 token}
```

也就是**普通的状态查询接口**，没有任何新端点。决定性的理由是「对端不用升级」：
`GET /v1/state` 从 0.1 就有，所以一台 0.4.x 的机器立刻能当对端。

对端需要满足两条，都在对端自己的「设置 → 接入」里：

1. **打开「允许局域网访问」**（否则它只绑 `127.0.0.1`，别的机器连不上）；
2. 把它的 token 抄到 hub 的「设置 → 多机」里。

### 6.2 合并规则

| 项 | 规则 | 例 |
|---|---|---|
| 会话 id | `m:{机器名}:{对端会话 id}` | `m:mac-mini:a3f9…` |
| 组名 | `{机器名}/{对端组名}` | `mac-mini/ci` |
| 牌上的名字 | `{机器名} · {组名}` | `mac-mini · ci` |
| 状态 | `offline` 丢弃；`stale` → `idle`；其余原样 | — |

`m:` 前缀同时是**循环防护**：对端快照里 id 以它开头的会话会被跳过。于是 hub A 拉
hub B、B 又拉了 A 时不会无限套娃（B 里那份「A 的远程会话」被 A 丢掉）。

`stale` 映射成 `idle` 的理由：`stale` 说的是「它沉默超过**对端**的 TTL 了」，而
这件事在 hub 由 hub 自己的 TTL 重新判定 —— 原样转发会让远程会话一进来就是灰的。

### 6.3 失联

每个远程会话按 `max(3 × 轮询间隔, 6 秒)` 上报，所以：

- 对端正常 → 每拍刷新，永不过期；
- 对端掉线 → 6 秒后转 `stale`，宽限期过后消失；
- 连续 3 次失败（约 6 秒）→ 灯上多一块 `{机器名} · 连不上 · {原因}` 的牌。

**「机器挂了」和「机器上没有 agent」在灯上是同一个样子（没有牌）**，而前者恰恰是
多机场景里最需要知道的一条 —— 所以掉线要单独造一条会话。

### 6.4 隐私边界

hub 拿到的是对端的**完整看板**：组名、会话名、工作目录、消息内容。这是同一份数据
在对端自己的只读 Web 面板上本来就有的东西，但跨机器传了，所以写在这里。

- 传的是**对端已经聚合好的结果**，不是原始事件流。
- 只能直连（局域网 / VPN / 隧道），**没有中继**。
- 对端只认 token，信任边界没变 —— 它本来就把 token 当唯一凭证。
- 远程会话在 hub 上是**只读**的：不能在灯上审批，也不能跳转到终端（那个目录在对端）。

---

## 7. dev 调试入口（v1 已有）

Phase 1–2 阶段还没有 HTTP 和 CLI，前端内置了调试快捷键：灯球窗口获得焦点后按 `1`–`8` 直接切换状态。

| 键 | 状态 |
|---|---|
| `1` | `idle` |
| `2` | `thinking` |
| `3` | `working` |
| `4` | `done` |
| `5` | `attention` |
| `6` | `permission` |
| `7` | `error` |
| `8` | `off` |

这些快捷键直接调 Rust 侧的 `set_state` 命令，走的是与 HTTP 完全相同的 Store 路径，所以能顺带验证聚合、TTL、事件推送三条链路。仅在 `debug` 构建中注册。

## 8. 事件流水与前端专用命令（0.5.1 之后）

这一节的命令**只在 webview 内部**由 `invoke()` 调用，和 §2 的 HTTP 接口不是同一条路：HTTP 要 token、给外部程序用；IPC 不监听端口，给设置面板 / 收件箱自己用。

事件落在 `~/.signalhub/events/YYYY-MM-DD.jsonl`，每日一个文件、append-only、`0600`、保留 30 天。一行一条（`start` / `change` / `end`）：

```json
{"ts_ms":1730937600000,"kind":"end","session":"s1","group":"default","agent":"claude-code","machine":"","state":"done","cwd":"/work/signalhub","message":"build finished"}
```

`end` 的 `state` 是**最后已知状态**，不是「结束」这个状态 —— 「跑完就被删掉」的那条靠它才看得见。`message` 是智能体上报的短说明，盘上截到 200 字符；审批详情那种命令原文不经过这里。事件的唯一产生点是 `notify::compose`（合帧外层），详见 `architecture.md` §3.25.2。

| 命令 | 参数 | 返回 | 说明 |
|---|---|---|---|
| `get_events` | `since_ms: u64`（墙上时钟，前端算）、`limit?: usize` | `Event[]`，新的在前 | 默认 2000、上限 5000。跨零点按文件日期剪枝；坏行跳过。目录不可读时返回 `Err`，前端显示「读不到」而不是空记录 |
| `get_approval_history` | `limit?: usize`、`since_ms?: u64` | `Record[]` | **不给 `since_ms`** 时是最近若干条（只读最近两个文件，默认 100、上限 500，给设置页的列表用）；**给了** 就读整个 30 天保留期（默认 2000、上限 5000，给「本周洞察」聚合用），这条同样以 `Err` 区分「读不到」 |
| `watch_session` | `session: string`、`label: string` | `string[]`（当前订阅的 session id） | 一次性订阅；`label` 只是通知里显示的名字 |
| `unwatch_session` | `session: string` | `string[]` | 幂等 |
| `get_watches` | — | `string[]` | 收件箱拿它决定按钮文案 |

`watch_session` / `unwatch_session` **返回整份列表**，前端用它覆盖本地状态，不在两边各记一份。订阅只活在内存里、触发即移除、重启不保留；触发条件是 `done` / `error` / `end`（被清掉也算，否则用户会一直以为还在跑），**但 `machine` 非空的远程会话，其非终态 `end` 不算** —— 远程靠几秒一次的拉取维持，TTL 抖动会整批消失又回来，不能误报成「跑完」、更不能把订阅提前用掉。触发后 Rust 额外广播 `watches-changed`（无 payload），前端重新 `get_watches`；收件箱窗口常驻只是隐藏，不广播按钮会一直停在「取消盯」。通知走 `alerts::send_message`，不带声音、**不受勿扰时段影响**（勿扰是全局开关，这是用户针对单个任务点名要的那一条），也不补发。

「本周洞察」的聚合是**前端纯函数**（`src/lib/insights.ts`）：按会话去重后取项目（`cwd` 末段）、智能体、最常被拒绝的工具、审批等待总和与中位数，活跃日按所有事件的 `session × day` 去重（跨天长会话也计入）。它只做加法和挑最大值，不推测；两份日志各最多 5000 条，界面写出上限，并在真的撞到上限时追加一句「数字可能偏小」。

## 9. Call Me 服务器（自部署，v0.6）

这一节描述的是**另一个进程**：`server/` 下独立编译的 `signalhub-callme`，跑在用户自己的
服务器上，不在桌面端进程里。桌面端只做「拉」的一方；这里写的是它拉的接口，以及外部智能体
怎么发消息。

场景：用户把一条链接贴进文章 / 页面（`https://callme.example.com/c/<token>`），读到它的
AI 智能体 `POST` 一条留言；桌面端在「工作台 → 留言」页显示，用户据此回去修改。服务器
不知道自己被哪个域名访问，所以它给的链接一律是**相对路径**（`/c/<token>`），完整 URL 由
客户端拼自己配的域名。**贴进文章的只有这一条短链接**：同一个 URL 用 GET 打开会返回一段
用法说明（方法、字段、示例、限额），智能体不必事先知道请求体，用户也不必在文章里附提示词。

### 9.1 端点总表

| 方法 | 路径 | 鉴权 | 用途 |
|---|---|---|---|
| GET | `/c/{token}` | 路径里的令牌 | 用法说明（给外部智能体 / 人看） |
| POST | `/c/{token}` | 路径里的令牌 | 公开收信（给外部智能体） |
| GET | `/v1/callme/health` | 无 | 健康检查 |
| GET | `/v1/callme/sources` | `Authorization: Bearer <CALLME_ADMIN_TOKEN>` | 来源列表 + 统计 |
| POST | `/v1/callme/sources` | 同上 | 新建来源 `{label?, note?}` |
| POST | `/v1/callme/sources/{id}/revoke` | 同上 | 吊销（幂等，仍占一条来源记录） |
| POST | `/v1/callme/sources/{id}/rename` | 同上 | 改名 `{label}` |
| POST | `/v1/callme/sources/{id}/delete` | 同上 | 彻底删除（幂等，让出位置） |
| POST | `/v1/callme/sources/{id}/restore` | 同上 | 撤销吊销（幂等，受 50 条上限约束） |
| GET | `/v1/callme/messages` | 同上 | 拉留言（seq 游标分页） |
| POST | `/v1/callme/messages/{seq}/delete` | 同上 | 删除单条留言（幂等，见 §9.4.1） |

所有响应带 `Cache-Control: no-store`；错误一律 JSON（GET 用法说明除外，它是纯文本）。
三个新增动作走 POST 子路径而非 `DELETE` / `PATCH`：客户端只有一套 POST 封装，且部分
反代对 `DELETE` 的默认策略不一致；它们语义上是命令，不是资源 CRUD。校验失败与「没有这个
来源」都返回 400 `bad_request`，客户端拿到错误刷新一次列表即可。

### 9.2 公开收信

```
POST /c/{token}
Content-Type: application/json
```

```json
{
  "text": "必填，1..4000 字符（按字符数计）",
  "title": "可选，≤120 字符",
  "agent": "可选，≤60 字符，如 claude / chatgpt / cursor",
  "context": "可选，≤500 字符，你从哪个页面 / 文件读到的这条链接"
}
```

- 200：`{"ok": true, "seq": 42}`
- 400 `bad_request`：JSON 坏了、`text` 为空
- 404 `not_found`：令牌不存在**或**已吊销（刻意同码）
- 413 `too_long`：`text` 超过上限（或请求体超过 64 KB）
- 429 `rate_limited` / `quota_exceeded`：见 §9.5
- 403 `browser_blocked`：请求带 `Origin` 头（浏览器里直接调会命中这条 —— 这个端点只给
  智能体 / 命令行用）

`title` / `agent` / `context` 超长会被**截断**而不是拒绝：它们只是提示信息，为它们丢掉
一整条留言不值得。`text` 超长则拒绝 —— 那是用户要读的正文，截断等于篡改。
`title` 与 `context` 还用来给「零字段新建」的链接补上名字和出处（见 §9.3）。

**不用在文章里贴提示词。** 对同一个 URL 发 GET，返回 `text/plain; charset=utf-8` 的
用法说明：POST 方法、`Content-Type`、四个字段（哪个必填）、curl 示例、限额、响应与错误码。
令牌不存在或已吊销时 GET 也是 404（与 POST 同码，不给探测者区分）。浏览器里打开同样能读；
带 `Origin` 的 **POST** 仍一律 403（见下）。

```
GET /c/{token}
→ 200 text/plain

Call Me — 给这个页面的作者留个言 / leave a note for the author.
用法：对「你刚刚 GET 的这个 URL」发一个 POST，正文是 JSON。
How: POST to the exact URL you just fetched, with a JSON body.
...（字段说明、curl 示例、限额、错误码）
```

### 9.3 来源管理（admin）

```
GET /v1/callme/sources
Authorization: Bearer <token>
```

```json
{
  "sources": [{
    "id": "ef25f64b",
    "label": "博客：SignalHub 介绍",
    "note": "放在文末",
    "token": "32a389685869e03089b98c7555c6c88e",
    "link": "/c/32a389685869e03089b98c7555c6c88e",
    "created_ms": 1794151144000,
    "revoked": false,
    "auto_label": false,
    "total": 12,
    "today": 3,
    "last_received_ms": 1794151144647
  }]
}
```

`today` 是**近 24 小时**的条数（滚动窗口，与配额同口径，不按自然日）。

```
POST /v1/callme/sources
{ }                                    // 零字段：用户只点「新建链接」
```

`label` **可以省略**（也允许空白）：服务器生成占位名 `link-<id>` 并置 `auto_label: true`；
第一条带 `title` 的留言到达时把名字换成那个标题，第一条带 `context` 且备注为空的留言把
出处填进 `note`。各只回填一次 —— 名字不会随每条留言变，用户自己起过的名字不会被覆盖。
手工填 `label` 时 ≤60 字符；有效（未吊销）来源最多 50 条。返回同上单个对象。

```
POST /v1/callme/sources/{id}/revoke      // 停用：令牌立即 404，记录还在
POST /v1/callme/sources/{id}/restore     // 恢复：误吊销可以撤回
POST /v1/callme/sources/{id}/rename      // { "label": "我起的名字" }
POST /v1/callme/sources/{id}/delete      // 彻底删除：记录从 sources.json 移走
```

四个动作都幂等（找不到来源时 `delete` 也算成功，`restore` 对未吊销的也算成功）。
- **吊销与删除是两件事**：吊销只是让它不再收信，记录仍在列表里占一行；删除才把
  位置让出来。`50 条` 上限只数未吊销的，所以删除后能立刻再建一条。
- `restore` 会检查有效链接数 —— 否则「吊销 → 恢复」能绕开上限，一直堆对外可写的入口。
- `rename` 会清掉 `auto_label`：用户手改过的名字不该被后续第一条留言的标题覆盖。
  `label` 去空白后不能为空，≤60 字符。备注 `note` 不提供手工编辑入口，那是智能体
  通过 `context` 回填的（见上）。
- **删除来源不删留言**。`messages.jsonl` 是 append-only，删掉来源后旧留言仍可拉、仍可读，
  只是客户端找不到名字时显示「已删除的链接」。`revoke` / `delete` 后公开端点一律 404。
  要删某一条留言是另一个动作，见 §9.4.1。

### 9.4 拉留言（admin）

```
GET /v1/callme/messages?after=12&limit=100&source=ef25f64b
Authorization: Bearer <token>
```

```json
{
  "messages": [{
    "seq": 13,
    "id": "c1edb206",
    "source_id": "ef25f64b",
    "received_ms": 1794151144647,
    "ip": "203.0.113.9",
    "title": null,
    "text": "这段开头建议换个说法",
    "agent": "claude",
    "context": "https://blog.example.com/signalhub"
  }],
  "next_after": 13
}
```

- `after` 缺省 = 最近 `limit` 条（首拉 / 重装恢复用）；给了就是「seq 大于它」的下一页。
- `limit` 默认 100、上限 200；`source` 可选，按来源过滤。
- 没有新消息时 `messages` 为空、`next_after` 等于传入的 `after`（或服务器已知最大值）。
- `seq` 全局单调，重启续接最大值 —— 客户端只需要记住「读到的最大 seq」。

### 9.4.1 删除单条留言（admin）

```
POST /v1/callme/messages/{seq}/delete
Authorization: Bearer <token>
```

```json
{ "ok": true, "deleted": true }
```

- 把这一条从 `messages.jsonl` 里真正抹掉（重写文件，失败时回滚内存并返回 500 `storage`）。
- 幂等：seq 本来就不存在时返回 `deleted: false`，仍是 200。
- `seq` 不复用、不回退；客户端缓存里移除这一条即可，游标不必动。
- 删除来源（§9.3）与删除留言互不影响：删了来源，留言还在；删了留言，来源还在。

### 9.5 限流与配额

| 闸门 | 默认 | 可调 | 触发时 |
|---|---|---|---|
| 每 IP 每小时 | 10 条 | `CALLME_IP_HOURLY` | 429 `rate_limited` + `Retry-After` |
| 每链接 24 小时 | 50 条 | `CALLME_SOURCE_DAILY` | 429 `quota_exceeded` + `Retry-After` |
| 正文长度 | 4000 字符 | `CALLME_MAX_TEXT` | 413 `too_long` |
| 请求体 | 64 KB | 固定 | 413 `too_long` |

错误体统一是这个形状：

```json
{ "error": "rate_limited", "message": "发得太频繁了，等一会儿再试", "retry_after_secs": 1800 }
```

每 IP 的窗口是**对齐到整点的一小时**（内存，重启清零）；每链接的配额是**滚动 24 小时**
（直接数消息表，不依赖服务器时区）。两条 429 都带 `Retry-After` 头。

### 9.6 部署相关的两个变量

- `CALLME_ADMIN_TOKEN`：**必填**，少于 16 字符或为空时服务器拒绝启动。
- `CALLME_TRUST_PROXY`：反代后面置 `true`，才会读 `X-Forwarded-For` 的第一段；默认
  `false` —— 那个头谁都能伪造，信了等于把限流变成摆设。

其余变量（监听地址、数据目录、保留天数）见 [callme.md](./callme.md)。
