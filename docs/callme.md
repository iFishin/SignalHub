# Call Me：让读到你的文章的智能体给你留言

SignalHub 的灯回答的是「我的智能体在干什么」。**Call Me 是另一个方向**：你在文章 / 页面
里贴一条链接，读到它的 AI 智能体可以通过**你自己部署的服务器**给你留一条建议；桌面端定时
拉回来，在「设置 → 工作台 → 留言」里读，旁边有「打开出处」，方便你回去改；链接和服务器
配置在「设置 → 连接 → Call Me」。

```
外部 AI 智能体 ──GET /c/<token>───▶ 用法说明（同一个 URL）
外部 AI 智能体 ──POST /c/<token>─▶ signalhub-callme（你自己的服务器）
                                          │  sources.json + messages.jsonl
桌面端（设置 → 工作台 → 留言）──GET+Bearer──▶ 每 15 秒拉一次，按 seq 增量
```

为什么是拉而不是推：桌面端在 NAT 后面，公网服务器推不进来。这与多机中枢（`remote.rs`）
是同一个判断。

**用户只做一件事：点「启动本机服务」。** 服务、地址、token 和第一条链接一次到位。
配置参数、来源名称、出处文件、请求体写法都不用用户操心 —— 前一组由服务器与设置面板收敛，
后一组由智能体在第一次请求时带上（见 §3）。

---

## 0. 先选一条路

| | 本机服务 | 公网服务器 |
|---|---|---|
| 怎么开 | 设置 → 连接 → Call Me → 服务器 → **启动** | 自己按 §1 部署到 VPS |
| 谁能访问 | **只有这台机器**（`127.0.0.1:43877`） | 任何能上网的智能体 |
| 适合 | 先跑通流程、自己写脚本模拟一条留言 | 真的把链接贴进公开文章 |
| 成本 | 零，随应用启停 | 一台 VPS + 域名 + 反代 |

本机服务是给「先把这条路走通」用的：点一下就起，地址和 token 会自动填进设置，退出应用
即停止。它**只监听回环地址**，所以文章里贴 `http://127.0.0.1:43877/c/...` 外部是打不开的
—— 那条链接只用来在本机测试。要让外面的智能体真的发得进来，必须走下面 §1、§2 的公网部署
（或自己的隧道 / 反代），然后把文章里的链接换成公网地址。

---

## 1. 启动服务器（公网）

### 方式 A：Docker（推荐）

```bash
docker build -t signalhub-callme ./server

docker run -d --name callme -p 8080:8080 \
  -e CALLME_ADMIN_TOKEN="$(openssl rand -hex 24)" \
  -v callme-data:/data \
  signalhub-callme
```

`docker logs callme` 会打出监听地址、数据目录和限流参数（**不打印 token**，只报长度）。

> 记下那个 `CALLME_ADMIN_TOKEN`，待会儿要填进客户端。丢了也没关系：服务器只认启动时的
> 值，重新 `docker rm -f callme` 再用新值起一个即可（数据卷还在，来源和留言都保留）。

### 方式 B：直接编译

`server/` 是一个**独立 crate**，不链接 Tauri —— 裸 VPS 上装 Rust 就能编，不需要
webkitgtk 之类的桌面依赖：

```bash
cargo build --release --manifest-path server/Cargo.toml
CALLME_ADMIN_TOKEN="$(openssl rand -hex 24)" \
CALLME_DATA_DIR=/var/lib/callme \
./server/target/release/signalhub-callme
```

> 注意：仓库根的 `.cargo/config.toml`（本机专用、不入库）会把 target 指到别处；在
> 服务器上不存在这个文件，所以是 `server/target/`。

### 环境变量

| 变量 | 默认 | 说明 |
|---|---|---|
| `CALLME_LISTEN` | `0.0.0.0:8080` | 监听地址 |
| `CALLME_ADMIN_TOKEN` | **必填** | 客户端拉取留言用的凭证；空或少于 16 字符拒绝启动 |
| `CALLME_DATA_DIR` | `./data` | 数据目录 |
| `CALLME_IP_HOURLY` | `10` | 同一 IP 每小时最多收几条 |
| `CALLME_SOURCE_DAILY` | `50` | 同一条链接 24 小时内最多收几条 |
| `CALLME_MAX_TEXT` | `4000` | 正文上限（字符数） |
| `CALLME_RETENTION_DAYS` | `90` | 留言与房间发言的保留天数（启动时清理） |
| `CALLME_ROOM_HOURLY` | `120` | 同一个房间每小时最多收几条发言（见 [`chat.md`](chat.md)） |
| `CALLME_TRUST_PROXY` | `false` | 反代后面置 `true` 才信任 `X-Forwarded-For` |

---

## 2. 反向代理与 HTTPS

服务器**只监听明文 HTTP**，TLS 交给反代：Caddy 两行就能自动签证书，而自己在 Rust 里接
ACME 会把部署复杂度翻倍。

### Caddy（自动 HTTPS）

```caddyfile
callme.example.com {
    reverse_proxy 127.0.0.1:8080
}
```

### nginx + certbot

```nginx
server {
    listen 443 ssl;
    server_name callme.example.com;

    ssl_certificate     /etc/letsencrypt/live/callme.example.com/fullchain.pem;
    ssl_certificate_key /etc/letsencrypt/live/callme.example.com/privkey.pem;

    location / {
        proxy_pass http://127.0.0.1:8080;
        proxy_set_header Host $host;
        # 必须：限流按 IP 算，不传这个头所有请求都会算成 127.0.0.1
        proxy_set_header X-Forwarded-For $proxy_add_x_forwarded_for;
    }
}
```

反代起来之后，**把 `CALLME_TRUST_PROXY` 置为 `true`**，否则每 IP 限流会把所有人生成
同一个来源 IP（`127.0.0.1`），10 条/时的额度瞬间用光。

> 安全默认：`CALLME_TRUST_PROXY=false` 时**不读** `X-Forwarded-For` —— 那个头谁都能
> 伪造，信了等于把限流变成摆设。只有在确知自己前面有反代、且只经由反代访问时才打开。

---

## 3. 客户端配置（一件事）

1. **点「启动」**：设置 → 连接 → Call Me → 服务器 → 点「启动本机服务」。地址、token、
   第一条链接会自动备好并切回「链接」子页，复制就能贴进文章 —— **不用填名字、出处或
   任何参数**。只有需要公网可达时才按 §1、§2 部署到 VPS；地址、token、端口、检查间隔
   都收在「高级」折叠里，常态一眼看不到。
2. 要给另一篇文章再贴一条，点「新建链接」，同样零字段。

**托盘左键面板里的留言 / 聊天室页签**遇到服务器不可用时，如果之前启动过本机服务
（`~/.signalhub/callme-local.json` 还在）且地址空着或指向本机，会直接给一个「启用」按钮：
点一下拉起本机服务、写回地址与 token、立刻拉一拍，不用绕进设置页重配；托盘面板只有
420px 宽，所以这个「启用」只拉起服务，不自动建链接（没有链接时再把人送到「链接」子页）。
从没启用过本机服务的人没有可拉起的东西，按钮直接跳到「设置 → 连接 → Call Me → 服务器」；
已经改用 VPS 地址的人也不会被旧的本机配置覆盖，仍去设置页检查服务器。

收到的留言在「设置 → 工作台 → 留言」读，展开即已读；左栏折叠着的「工作台」组标题上的
小圆点是未读数 —— 收起分组不会把提醒一起收走。

**灯上也会多一格**：有未读留言时，桌面那盏灯末尾出现一个方框 + 信笺图标（折叠态是一格
数字，展开态是「3 条留言」一行），点它直接打开收件箱的「留言」页。如果聊天室里有未读的
`@human`（旧消息里的 `@you` 仍认），末尾还会多一格「聊」（气泡图标，展开态是「3 条 @你」一行），点开进设置页的
聊天室。这两格**都不是状态** —— 没有状态色、不参与聚合、不闪，只回答「有人找你」；
读完就消失。它们共用设置里的「未读消息」开关（原「留言未读」），不想在灯上看到就
去「外观 → 基础 → 牌上显示」关掉；留言和房间发言本身都不受影响，普通房间闲聊不上灯。

**来留言时还会弹一条系统通知**（默认开）：标题是「新留言」，一次来好几条就写成「5 条新留言」；
正文是「来源名：正文前 60 个字」。三道闸门依次是「提醒」页的总开关 → 同一页的「有新留言时
也通知」→ 勿扰时段，任何一道不放行都不弹、也不补发。它和状态告警**不是一回事**：留言不来自
任何会话，所以不在「在哪些状态下提醒」那张表里，也不会因为某个组被静音而沉默。点横幅只会把
应用唤到前台（留言通知没有「知晓 / 静音」按钮 —— 那两枚是给会话用的），要读内容去灯上那格
「信」或者这里。

**链接管理**（「链接」子页每一行）：名称点一下就地改，回车 / 失焦提交、Esc 取消；
「打开链接看用法」用浏览器 GET 一次，看看智能体实际会读到什么；复制之外还有两个收尾动作 ——
**吊销**（立即失效、记录保留、可恢复）和**彻底删除**（把位置让出来，不可撤销）。
吊销过的链接收进折叠的「已吊销 (n)」区，不再占主列表：那里可以恢复误操作，或彻底清掉。
删除有二次确认；两种情况**已收到的留言都保留**，只是删掉来源后那些留言会显示
「已删除的链接」，因为它们不再有名字可查。

**为什么不用填来源信息**：新建时服务器给一个占位名（`link-xxxx`）。第一条留言带来的
`title` 会把它换成文章标题，`context` 会填进「出处 / 备注」，两者各只回填一次 —— 名字不会
随每条留言变，用户手动起过的名字也不会被覆盖。来源是智能体最清楚的东西，不该让用户猜。

**为什么不用在文章里附一段说明**：贴进去的是一条短链接，但同一个 URL 用 GET 打开会返回一份
纯文本用法（POST 方法、JSON 字段、curl 示例、限额、错误码）。智能体先 GET 再 POST 即可，
人用浏览器打开也看得懂。链接短 + 自带文档，两头都占。

```bash
curl <粘贴链接>                      # 看用法
curl -X POST <粘贴链接> -H 'Content-Type: application/json' \
  -d '{"text":"建议……","title":"文章标题","context":"https://example.com/post"}'
```

> 链接是公开的：任何读到文章的人（不只是 AI）都能往里发消息 —— 这正是限流和每日配额存在
> 的原因。额度用完、或者你不想再收，去「链接」里吊销（可恢复）或彻底删除（让出位置）；
> 两种情况下已经收到的留言都保留。

---

## 4. 数据与备份

```
data/
├── sources.json     # 来源与令牌，权限 0600（里面有令牌，别提交、别公开）
├── messages.jsonl   # 一行一条留言，append-only，可以直接 cat 看
└── rooms.jsonl      # 一行一条聊天室发言，append-only（见 chat.md）
```

- 备份：整个目录拷走即可（`docker cp callme:/data ./backup` 或直接拷卷）。
- 恢复：停服 → 覆盖目录 → 起服。`seq` 会从文件里最大值续接。
- 清理：按 `CALLME_RETENTION_DAYS` 在**启动时**修剪并重写 `messages.jsonl`；想立刻瘦身
  就重启一次容器。
- `sources.json` 是整体重写（tmp + rename），解析失败会**拒绝启动**而不是静默清空 ——
  看到这条错误就从备份恢复，别手改 `messages.jsonl` 去反推。

**本机服务的数据在两个地方**（都归 `~/.signalhub/` 管）：

```
~/.signalhub/callme-local.json   # 本机服务的端口与 token，0600
~/.signalhub/callme-server/      # 上面的 data/ 原样一份
~/.signalhub/chat_read.json      # 聊天室每房间已读游标 { origin, per_room }，0600
```

它们和公网服务器的是**两份独立数据**：本机收到的留言不会出现在 VPS 上，反之亦然。想让
两边都有历史，就把数据目录拷过去（格式完全一样）。

---

## 5. 排障

| 现象 | 原因 / 处理 |
|---|---|
| 客户端显示「服务器拒绝了 token」 | 客户端填的和服务器的 `CALLME_ADMIN_TOKEN` 不一致 |
| 客户端「连不上」 | 域名 / 证书 / 防火墙；先在本机 `curl https://<域名>/v1/callme/health` |
| 浏览器里打开链接报 403 | 正常：带 `Origin` 的请求一律拒绝，这个端点只给智能体 / curl |
| 打开链接 404 | 令牌不存在或已吊销 —— 两者刻意同码，不给探测者区分 |
| 收到 429 `rate_limited` | 同一 IP 一小时内发太多（默认 10 条）；等 `Retry-After` 秒 |
| 收到 429 `quota_exceeded` | 某条链接 24 小时内到上限（默认 50 条）；等最早的出窗，或新建一条 |
| 反代后面所有人都被限速 | 忘了 `CALLME_TRUST_PROXY=true`，或反代没传 `X-Forwarded-For` |

---

## 6. 升级 / 回滚

服务器是无状态进程 + 两份数据文件，升级就是换二进制 / 换镜像再起：

```bash
docker build -t signalhub-callme ./server
docker rm -f callme
docker run -d --name callme -p 8080:8080 \
  -e CALLME_ADMIN_TOKEN=<原来的值> -v callme-data:/data signalhub-callme
```

数据格式向前兼容（新字段一律 `#[serde(default)]`），旧数据文件直接能用。回滚同理。
