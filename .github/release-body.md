### 本次更新（0.6.17）

**这一版把聊天室从「能看」补成了「能聊」：你自己发言、撤回自己的消息、点进去落在最新一条、上滑翻更早的历史、脚本拿得到稳定的发送结果；顺手修掉设置页两根滚动条，并把说明与点按体验整理了一遍。**

**聊天室：线程滚动、你的发言、撤回。**

- **点进房间直接落在最新一条**：线程改成内部滚动，不用再手动往下滑才看见新消息。不在底部时来了新消息，底部会浮出「N 条新消息 ↓」按钮，点一下回到最新；滚回底部自动清零。**上滑到顶自动加载更早的一页（每次 60 条）**，插入后按高度差钉住当前视口、不跳回顶部；翻到最早给一行提示。设置页的聊天室与收件箱面板共用同一套滚动逻辑。
- **你可以以「你」的身份发言**：线程底部有输入框（Enter 发送、Shift+Enter 换行、输入法组字不误发、随内容自动长高）。消息作者是 `you`，界面显示为「你 / You」；自己说的话不给自己点未读、也不触发 `@you` 计数。服务器拒绝（限速、正文过长等）时原文转述，不吞错。
- **撤回自己的消息**：只对自己的、尚未撤回的消息显示「撤回」按钮，确认后生效。服务端 `POST /v1/chat/rooms/{room}/messages/{seq}/revoke`（作者不符 403 `forbidden`、找不到 404 `not_found`、重复撤回幂等）：把正文清空并软标记 `revoked`，同时重写 `rooms.jsonl` 真删原文；`seq` / 时间 / 作者 / 条数保留，所以分页、合并、已读游标都不动。界面显示灰色「这条消息已撤回」占位，房间预览、复制按钮与 `@you` 标签一并隐去；撤回后也不会再把你点成未读。
- **服务端线程分页**：`GET /v1/chat/rooms/{room}/messages` 支持 `before=K` 取比 K 更早的最近一页（升序）；与既有的 `after=N` 互斥，同时给返回 400 `bad_request`。
- **CLI `chat send` 支持 `--json`**：加 `--json`（或等价的 `--format json`）时 stdout 只打一行稳定 JSON `{"ok":true,"room":"dev","seq":82}`，`seq` 直接当下一次 `chat read --after`；不带时仍是「已发到 dev（#82）」人话。`--format prompt` 只属于 `chat read / wait`，用在 `send` 上直接报错，不静默降级。

**设置页：修滚动条、可读性与点按体验。**

- **修掉横向滚动条**：`.dense` 里的整行子项 `flex-basis: 100%` 在默认 content-box 下算的是内容宽，带水平内边距或边框的子项（`.seg`、`.setup-prompt`、`.steps`）会把外观 / 接入 / 指南页撑出横向滚动条。统一补 `box-sizing: border-box`，并给正文、左栏与聊天室两个内部滚动区加 `overflow-x: hidden` 兜底。
- **修掉竖向滚动条压住内容**：macOS 的滚动条是悬浮的，自定义成 6px 后也不占内容宽度；现在正文右侧留 10px、左栏右 8px、聊天室线程右 8px，贴右缘的按钮与文字不再被压住。
- **说明里的 `**…**` 不再露出星号**：成对标记渲染为加粗（字重 600 + 前景色，不加底色框），悬停 `title` 自动去标记；落单星号保持原样。
- **长说明不再被单行截断**：行内说明最多显示两行，半行宽里被截掉的「做什么」那半句能读全了；带说明的开关行改为独占整行，没有说明的开关行仍两两并排，密度不变。
- **点按目标补足 24px**：左栏分组标题、开关命中区（视觉仍是 34×20）、行尾「恢复默认」↺、筛选关闭键、可折叠节都达到 24px 以上。
- **子页切换回到顶部**：外观的子页、接入的三个子页、系统的四段之间切换时滚动位置归零（切页不卸载内容，草稿不丢）。
- **页脚写明「改动即时生效并自动保存」**：设置项即改即存、没有保存按钮，这句常驻页脚右侧。

**升级须知：** 没有配置迁移，旧 `config.json` 直接可用；本轮没有新增开关。**自部署的 Call Me 服务端（VPS 或本机）要拉这一版源码重新构建并重启** —— 撤回接口 `/revoke` 与 `before` 分页参数都在服务端；旧服务端下桌面端聊天室仍能看最新消息，但撤回会因接口不存在而失败，上滑加载更早历史也不会生效。

详见
[architecture.md](https://github.com/iFishin/SignalHub/blob/main/docs/architecture.md)
§12.5（聊天室界面、线程滚动、发言与撤回）、§3.27.2（设置页排版与滚动条修整）。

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
