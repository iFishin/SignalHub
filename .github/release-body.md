### 本次更新（0.6.11）

**跑完的会话会在灯上留一枚角灯，直到你打开收件箱。** 以前任务完成会弹通知、绿牌亮一会儿，
可只要你离开几分钟回来，灯就回到「没有智能体在上报」—— 界面里再没有任何东西能回答
「刚才那个跑完了没」。现在收件箱末尾多一段「最近完成」，列出会话、智能体和上报目录；灯上
在行尾四格的第一格挂一枚近白小方点（可在「外观 → 角灯」改格或关掉），**没有未读回执时它整个
不画**，所以默认牌面不会凭空多出一颗点。它只留痕、不提醒：不弹通知、不闪、不数条数、不弹浮层，
回执里的会话早已离线也不影响记录。点开收件箱的「收件箱」页即标为已读（在「留言」页不算），
默认保留 24 小时，可在「行为 → 完成回执」关掉或改到最长 30 天。折叠态没有牌面，这枚灯不画，
回执仍留在收件箱里。

数据没有另起一套采集：它读的是已经落盘 30 天的状态流水里 `state=done` 的那条跃迁，所以 HTTP、
CLI、hook、远程、TTL 到期等所有上报路径都自动覆盖，状态机一行没动。

**DeepSeek Harness 进了接入预设。** 「设置 → 接入」新增第 11 家，配套 `dsh` 的实验性桥接
说明；挂的是官方 `@deepseek-ai/dsh-hooks-claude-code` 的七类事件，命令式接入，和 Claude Code
一样不支持「从灯上审批」。桥接仍在 developer preview，事件集可能变动，真机上跑通一轮才算接通。

**「设置 → 系统 → 数据」里的「彻底卸载」可以一次清干净。** 以前不想用了只能逐个脚本摘 hook、
再自己删 `~/.signalhub`，漏一步就留下残留。现在是三段式：先看一份只读预览清单，确认，再确认。
执行时按固定顺序摘掉所有已接入智能体的 hook → 关开机自启 → 删整个数据目录；任一步失败会逐项
报告，不中断后面的清理。删完退出时不会再写回灯位文件。**原来的退出按钮没变**：托盘和设置里的
「退出」仍然只停服务、配置原样保留 —— 想留着下次用就走那条。

**更新机制能适配内网和 Windows 安装版了。** 「系统 → 更新」新增自定义更新源、代理地址、忽略
系统代理三项；每次查/装都重读设置，验签公钥不变，指向镜像不绕过校验。Windows 上现在会明确
区分安装版和免安装版：`portable` 会提示换成 `-setup.exe`，不再给一个注定失败的更新按钮。
Release notes 也会跟着版本一起更新（从发布说明的「本次更新」段注入），不用再点进网页看。

**重要告警可以常驻了。** 新增「通知 → 重要告警常驻」开关（默认关），只作用于等授权 / 需要注意 /
出错这三条 —— 通告和定时器仍会照常自动消失。Windows / Linux 上绕过 Tauri 插件走 notify-rust
直接发 Critical 级、不超时通知，保留确认 / 静音和点击回调；macOS 受系统限制做不到常驻，如实
说明并给「打开系统通知设置」的入口。

**灯牌上下留白收紧了。** 展开态正在跑的会话牌之前上下空隙偏大、多会话时第一块还更高。现在
单行 / 双行牌高按字号收紧，行距统一由牌板的 `row-gap` 管，非首块补偿半行距，上下读数一致。
牌高、行距的前端与 Rust 两处真值同步，窗口尺寸不会裁到牌。

**顺手做了些结构整理和体验修补。** 窗口几何算法抽到独立模块（20 个单测随迁，零行为变化），
新增锁毒化兜底，设置数据被污染时不再让整盏灯连锁崩；点击穿透支持 0/5/15/30/60 分钟自动恢复；
退出按钮改成两段确认；审批统计补了中位数和允许 / 拒绝 / 超时占比。

**升级须知：没有破坏性变化。** 没有新增信号状态、没动状态机，接入、留言、审批记录、历史统计
全都不受影响。配置里新增的完成回执开关默认开、角灯默认挂第一格，但都是条件显示；老配置首次
启动会自动补上那枚角灯，自己排过灯位的原样保留。「彻底卸载」是新增按钮，不点不会发生任何事。

详见
[architecture.md](https://github.com/iFishin/SignalHub/blob/main/docs/architecture.md)
§3.35.25（重要告警常驻）、§3.35.28（彻底卸载）、§3.35.29（牌高与行距）、
§3.35.30（DeepSeek Harness）与 §3.35.31（完成回执），以及
[README](https://github.com/iFishin/SignalHub#readme)。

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

**Linux 和 Windows 这一版还只能手动下载**：Windows 那边要用的解包库被上游全量撤下了
（安全和依赖解析都过不去），Linux 侧是还没在真机上验收过。

**Windows** —— 两种拿法：

- `-setup.exe`（NSIS 安装器）—— 装进 Program Files，带开始菜单和卸载项。
- `_x64_portable.zip` —— **免安装**：解压到任意目录，双击里面的
  `signalhub-app.exe` 就跑。不需要安装器、不需要管理员权限；**0.6.1 起**首次启动会为了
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
