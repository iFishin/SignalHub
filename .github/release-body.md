### 本次更新（0.6.14）

**审批不再只认 Claude Code。** 原来「从灯上审批」在四处各自写死了同一家（安装、落点、服务端判定、界面开关），所以别人家的智能体、脚本、CI 都接不上 —— 加一段提示词也解决不了，门在协议上。这一版把协议换掉：

- **端点认形状，不认名字。** 请求体里带 `hook_event_name` 的走 Claude 那一套（只认 `PermissionRequest`，回 `hookSpecificOutput`）；不带的走中立协议 `{session, tool, detail, target?, truncated?, danger?, cwd?}`，回 `{"decision":"allow"}` / `{"decision":"deny","message":…}` / `{}`。任何 agent id 都能用后者。
- **新增 `signalhub ask`。** 两种用法：`ask --agent <id> --stdin --format claude` 给 hook 当**强闸门**（读 stdout 当决定，绕不过去）；`ask --tool Bash --detail "…"` 给别家当**弱闸门**（看退出码 `0` 允许 / `10` 拒绝 / `11` 没人答 —— 它只是「动手前问一声」，不是拦得住的那种闸门，文档和帮助里都写明了）。机器格式在任何失败路径上都打印 `{}` 并退出 0，不会弄坏调用方。
- **`signalhub install approve <agent>`** 装命令式审批：hook 里是 `signalhub ask …`，token 留在 `~/.signalhub/token`，不写进别人的配置。
- **开关升成应用级。** 关着的时候，Claude Code 的 hook 与 `signalhub ask` 一律拿不到决定，各自回保守默认。
- 接入页多了一段「复制审批提示词」：不写支持清单（会过期），让智能体自己查三件事 —— 有没有「本来就要问你」的那一刻、stdout 能不能被当成决定读回去、最多等多久，并要求允许 / 拒绝各测一次。

**断线期间的事件不再静默消失（四个洞一起补）。**

- `port` / `token` 被删掉后应用会**自愈**（挂在现成心跳上核对，内容对就不碰盘），不用重启；客户端提示也把「文件缺失」与「应用没在运行」分开说。
- 认证被拒（401 / 403）现在**会落盘**，并先重读一次端点再试（应用重启后端口会变）；超时与 5xx 仍然不攒 —— 那些请求可能已经被处理过，重放会让状态倒退。
- 离线暂存越界时**按会话去重**（同一会话只留最新一条），200 个位置大致等于 200 个会话各自的最新状态；丢的时候报出条数。
- 文案不再承诺零丢失：「已暂存，但不是全都记得住：上限 200 条，app 起来后只补报未过期的部分」。`signalhub diagnose` 会把规则与待补报条数一起报出来。

**hook 端点开始校验入参。** 不带非空 `hook_event_name` / `event` 的请求现在回 **400**（以前什么都回 200，空 `{}` 也能伪造一条会话）。不校验事件白名单 —— 认不出的本来就走 `ignored`。

**安装不再覆盖你的原始配置备份。** `<配置>.signalhub-backup` 的语义是「装之前那份原文」，但以前 `uninstall` 会把「已经装了 hook 的当前版本」写进去，原文永久丢失，而拿它还原等于把 hook 装回去。现在只在第一次写，之后不再覆盖，卸载也不碰它。

**接入页上两段提示词不再长得一样。** 「复制接入提示词」与「复制审批提示词」原来同版式、同反馈，容易点错；现在审批那枚与开关排在同一行，复制反馈各自带上名称。

**顺手修掉一个 debug 构建会 panic 的占位符。** 「应用没跑就先装 `--http`」时，错误文案模板写的是 `{err}` 而填充函数只认 `{}`：release 里输出字面量，debug 里直接断言失败。

**升级须知：** 没有破坏性变化，配置不用迁移。三处行为变了：hook 端点对空请求体由 200 改 400；普通「接入 / 改用 HTTP」不再悄悄摘掉已开的审批（之前会得到「开关开着、气泡永远不出现」）；`signalhub ask` 不吃 `--never-fail` —— 那会把「拒绝」（10）压成「允许」（0）。原来只给 Claude Code 用的 `install hooks` 行为不变。

详见
[architecture.md](https://github.com/iFishin/SignalHub/blob/main/docs/architecture.md)
§3.35.44（投递链路）与 §3.35.45（审批协议），以及
[docs/api.md](https://github.com/iFishin/SignalHub/blob/main/docs/api.md) §4.17（审批：两种请求体、两种闸门）。

### 安装

**macOS** —— 下载 `.dmg`，把 SignalHub 拖进「应用程序」。
Apple Silicon 选 `aarch64` 那个，Intel 选 `x64`。

这一版**没有签名**，所以第一次打开会被 Gatekeeper 拦住。**推荐**在终端里跑：

```
xattr -dr com.apple.quarantine /Applications/SignalHub.app
```

它递归清掉整个包的隔离标记 —— 应用和打包在里面的 `signalhub` 命令都覆盖到。
（右键点图标 →「打开」→ 再点一次也可以，只是不保证覆盖到里面那个命令。）

**macOS 版从 0.2.4 起支持应用内更新**：设置 →「系统 → 更新与诊断」页里会显示有没有新版本，
「下载并安装」**点了才会装**（默认**不**自动装），装完自动重启。验的是我们自己那对更新
密钥（minisign），和 Apple 证书是两回事 —— 所以没签名也能用。万一它没成功，
手动下载照旧可用，不会把应用弄坏。

**Windows 的 `-setup.exe` 安装版从 0.6.11 起支持应用内更新**（设置 →「系统 → 更新与诊断」，
点了才装）。**免安装版仍只能手动下载** —— 解压即用的裸包没有安装器身份，更新器只会去调安装器
替换自己。**Linux 这一版也仍只能手动下载**：AppImage 那条路走得通，但没在真机发行版上验收过。

**Windows** —— 两种拿法：

- `-setup.exe`（NSIS 安装器）—— 装进 Program Files，带开始菜单和卸载项。
- `_x64_portable.zip` —— **免安装**：解压到**一个固定目录**再双击里面的
  `signalhub-app.exe`。不要直接在压缩包里双击可执行文件 —— 系统会把它解到临时目录去跑，
  而「一键接入」写进智能体配置的是一条指向同目录 `signalhub.exe` 的绝对路径，临时目录
  一变就失效（接入页会如实显示「命令跑不起来」，把整个文件夹放好再点一次即可）。
  不需要安装器、不需要管理员权限；**0.6.1 起**首次启动会为了
  Windows 原生通知在自己名下写一个 HKCU 键（`AppUserModelId` 下）和一个当前用户的
  开始菜单项 —— Windows 要求 Toast 必须有带应用身份的快捷方式，安装版由 NSIS 建，
  免安装版只能由应用补上（见 issue #25）。不做这一步，通知会被系统静默丢弃。
  **从 0.6.0 的 portable 包升级**：直接换用这一版的 zip 即可，旧 zip 里没有这个修复；
  也可以改用这一版的 `-setup.exe`。装完若通知仍不弹，先看「设置 → 通知 → 提醒」
  顶部的状态是不是「未注册」，再点「重新注册」，诊断报告末尾会带上具体错误。

两种都**没有签名**，第一次运行会被 SmartScreen 拦一道：点「更多信息」→「仍要运行」。

portable 版解压出来是**两个文件**，两个都要留着：`signalhub-app.exe` 是界面，
`signalhub.exe` 是命令行，应用靠它做「一键接入」。（界面那个不能叫
`SignalHub.exe` —— Windows 文件名不区分大小写，会和命令行那个撞成同一个文件。）

设置和状态仍然存在 `%USERPROFILE%\.signalhub`，所以它「免安装」但不「随身带配置」。

**Linux（beta）** —— 两种拿法：

- `.AppImage` —— 加个执行位直接跑：`chmod +x SignalHub_*_amd64.AppImage`。
- `.deb` —— `sudo dpkg -i SignalHub_*_amd64.deb`（缺依赖就 `sudo apt-get -f install`）。
  WebView 本体和托盘库都在依赖里，不用自己找。

**这一版请当成 beta 用**：没在真机上长期跑过，已知三点：

- 透明窗口和「始终置顶」在 **Wayland** 下不一定生效 —— 那是合成器的限制，不是能改
  的开关。真碰上就用 `GDK_BACKEND=x11` 启动（走 XWayland）：
  `GDK_BACKEND=x11 SignalHub_*_amd64.AppImage`。
- **展示模式在 Wayland 下没验过**：它靠无边框不透明窗 + 无边框全屏占屏，理论上没问题，
  但合成器可能忽略窗口位置。真机上没验过之前，别拿它当会议投屏的唯一方案。
- 在没有 FUSE 的环境里（容器、部分精简发行版），AppImage 要这样跑：
  `./SignalHub_*_amd64.AppImage --appimage-extract-and-run`。

`signalhub` 命令同样**已经打包在里面**（「设置 → 接入」页的一键接入会自己用它），
所以不用另外装：

- deb 装完就在 `/usr/bin/signalhub`。
- AppImage 是解开的目录里那个（`./SignalHub_*_amd64.AppImage --appimage-extract`，
  和 deb 同一个布局：`usr/bin/signalhub`）。

想直接在终端里用，把它链到 PATH 上：

```bash
sudo ln -sfn /usr/bin/signalhub /usr/local/bin/signalhub   # deb
```

### 命令行

`signalhub` 这个命令**已经打包在应用里了**，不用另外装 —— 设置里的「接入」页
一键接入时会自动用它。想在终端里直接用，把它加到 PATH：

macOS：

```
ln -s /Applications/SignalHub.app/Contents/MacOS/signalhub /usr/local/bin/signalhub
```

Windows（管理员 PowerShell，路径按实际安装位置改）：

```
New-Item -ItemType SymbolicLink -Path "$env:LOCALAPPDATA\Microsoft\WindowsApps\signalhub.exe" -Target "C:\Program Files\SignalHub\signalhub.exe"
```
