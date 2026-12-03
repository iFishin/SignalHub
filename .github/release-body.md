### 本次更新（0.6.12）

**「执行中」不再赖着不走。** 以前状态灯把「进程还活着」当成了「正在干活」：API 超时卡在重试、
会话被关掉、智能体意外终止，只要那个进程没退，灯就一直亮着「执行中」—— 而设置里的「静默超时」
对它完全无效。现在拆成两条判据：普通执行 3 分钟、思考 5 分钟没有新消息就转灰「会话已沉默」
（牌还在、画细环，不消失）；工具正在跑的那一帧（`PreToolUse`）自动延长到 30 分钟，进程在就保持
绿色，最长 60 分钟；会话真被关掉时进程探测立刻收牌。续期只认上报方显式声明的长任务，不认
「你调大的静默上限」—— 否则把容忍调到 20 分钟等于把这次修正绕过去。

**Windows 免安装版接入 CoStrict 不再失败。** 查下来是三处平台差异：npm 装的 CLI 在 Windows 上
是 `.cmd` 转发脚本（我们原来只找 `.exe`，于是把「装了」判成「未安装」）；配置文件被记事本
「另存为 UTF-8」或 PowerShell 写过之后带 BOM（`serde_json` 报「不是合法 JSON」，而文件一个字
都没错）；以及命令式接入写的是绝对路径，免安装目录一挪就失效。前两处已修，第三处给了两条路：
CSC 现在支持 HTTP 式接入（官方 hooks 指南有独立的「HTTP hooks」一节，端点收到的 JSON 与命令式
完全一致），点「改用 HTTP」就不再依赖任何可执行文件位置。带注释的配置文件会明确告诉你该
怎么办，而不是只丢一句「不是合法 JSON」。

**「复制接入提示词」会照着这台机器上 CLI 的真实位置写。** 以前那段文本里写死的是裸名
`signalhub`，免安装版从没把它加进 PATH，把提示词丢给智能体，它第一步就找不到，还会反过来
让你去「把 CLI 加进 PATH」—— 而那条路不该走。现在提示词直接给 app 自带那份 `signalhub.exe`
的绝对路径（带空格自动加引号、提醒 PowerShell 要加 `&`），并说清「没进 PATH 是正常的，不要
改环境变量」。另外，免安装版请先把压缩包解压到一个固定目录再运行：直接双击压缩包里的 exe
会被系统解到临时目录，绝对路径随之失效。

**灯上可以右键把某个会话移除了。** 单会话组直接一项，多会话组收进子菜单；移掉的是灯面，
下次这个会话再有上报会自动回来，不落盘、不留隐藏名单。适合那种「已经关掉但还挂在灯上」的残留。

**重要通知的常驻可以只给指定会话。** 「通知 → 重要告警常驻」现在能挑会话：在会话页点行尾的
铃铛标记，只有被标记的会话才常驻；一个都没标时维持旧行为（全部常驻），升级不会让老用户
的重要通知突然消失。

**会话名会跟着智能体自己的标题走。** Claude Code / Codex / Cursor / Gemini 的 hook 都不带
会话名，但会带 transcript 路径，标题就写在那个 jsonl 里。现在从里面只读有界地取
`custom-title` / `ai-title`，灯上显示会话标题而不是「项目名 · 智能体」；手动改过的组名仍然
优先，读不到就降级回原来的拼法。

**外观预览跟着当前形态走，圆角也能生效了。** 折叠就画折叠、展开就画展开，展开态用三块牌
演示分层与完成态。同时修掉一个真 bug：牌的轮廓（胶囊 / 叶片 / 拱形）与圆角档位用了同一个
属性选择器特异性，后者靠源码顺序把前者整个盖掉 —— 选非矩形轮廓时圆角怎么调都无效。现在圆角
改成「倍率」、轮廓自己给基准数，四种轮廓下都真的生效，矩形观感逐像素不变。

**新增 `signalhub discover`：只读扫描本机有哪些智能体。** 反向查主目录，内置的给完整 / 半
安装状态，没见过的隐藏目录给家族猜测、置信度和可直接复制的 `add-agent` 命令草稿。只读是硬
约束：不装 hook、不写 agents.json、不跟随符号链接、不读文件内容，跳过 `.ssh` / `.aws` 这类
敏感目录；`--json` 给脚本用。

**升级须知：** 没有破坏性变化，但有一处观感会变 —— 没有进程号的接入（Codex / Cursor /
Gemini / Goose 的命令式 hook、HTTP 接入）在静默 3 分钟（执行）/ 5 分钟（思考）后会转灰，
而不是像之前那样亮 10 分钟。这是有意的：原来那 10 分钟同样是猜的，而且探活会把它变成无限期。
想更宽容就去「行为 → 静默超时」调大，这次它真的生效了。新增的会话白名单默认空 = 全部常驻，
老配置不受影响。

详见
[architecture.md](https://github.com/iFishin/SignalHub/blob/main/docs/architecture.md)
§3.35.33（右键移除会话）、§3.35.34（常驻白名单）、§3.35.35（会话标题）、
§3.35.36（预览与圆角）、§3.35.37（静默与探活）与 §3.35.38（CSC 的 HTTP 接入），以及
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
