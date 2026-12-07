import type { Lang } from "./i18n";
import { cliFacts, factPaths, type OnboardingContext } from "./onboardingPrompt";

/**
 * 一段**给别的智能体看的**「从灯上审批」接入提示词。
 *
 * 和 [`buildOnboardingPrompt`] 同源（同一批事实、同一种口吻），但回答的是另一个
 * 问题：**上报**只要能 POST 就成立，**审批**必须先有一条「能停住、而且回答能改变
 * 它下一步行为」的通道。那条通道每家都不一样，而且除 Claude Code 外没有一家把
 * 「hook 返回值怎么被处理」写清楚 —— 所以我们不硬编码一张支持清单，而是让智能体
 * 用它自己最清楚的那份文档去判断，并且**必须实测**。
 *
 * 三种接法按「绕不绕得过去」排：
 *
 * - A. hook 能读 stdout 当决定、形状与 Claude 一致 → 强闸门
 * - B. hook 能读 stdout、形状不同 → 写一层翻译，仍是闸门
 * - C. 没有能阻塞的权限 hook → 动手前跑 `signalhub ask`，**靠自觉，不是闸门**
 *
 * **不接收 token。** 和接入提示词同一条理由：它会进聊天框、日志和 shell 历史。
 */
export interface ApprovalPromptContext {
  lang: Lang;
  /** `~/.signalhub`，token / port / hooks.log 都在里面 */
  dataDir: string | null;
  /** 当前上报端口。null 时正文改让 agent 去读 `port` 文件 */
  port: number | null;
  /** 这台机器上该用哪个程序调 CLI（`get_endpoint` 的 `cli`） */
  cli: string | null;
}

/** 和接入提示词共用同一份事实来源，只是字段更少。 */
function facts(ctx: ApprovalPromptContext) {
  return factPaths({
    lang: ctx.lang,
    builtin: [],
    families: [],
    agentsFile: null,
    dataDir: ctx.dataDir,
    port: ctx.port,
    cli: ctx.cli,
  } satisfies OnboardingContext);
}

/** 第 0 步：CLI 在哪。两种安装形态问的是不同的问题。 */
function cliHeader(ctx: ApprovalPromptContext, dir: string): string[] {
  const cli = cliFacts(ctx.cli);
  if (ctx.lang === "en") {
    if (cli.portable) {
      return [
        "Step 0 - Find the CLI first",
        "This build ships its own CLI and it is not on PATH - that is the normal install state. Do not change PATH.",
        `The full path is ${cli.token}. Check that the file exists; if it does not, tell me and stop.`,
        "On Windows PowerShell a quoted path needs the call operator `&` (cmd and Git Bash do not).",
        `Data directory: ${dir} (port, token, hooks.log).`,
      ];
    }
    return [
      "Step 0 - Check the CLI first",
      "Run `command -v signalhub` (PowerShell: `Get-Command signalhub`). If it is missing, stop and tell me - do not guess another path.",
      `Data directory: ${dir} (port, token, hooks.log).`,
    ];
  }
  if (cli.portable) {
    return [
      "【第 0 步 · 先确认 CLI 在哪】",
      "这个版本自带一个 CLI，它没有加进 PATH —— 这是正常的安装状态，不要去改环境变量。",
      `完整路径是 ${cli.token}。先确认这个文件存在；不存在就直接告诉我并停下，不要猜别的路径。`,
      "Windows PowerShell 里执行带引号的路径要先加调用符 `&`（cmd 与 Git Bash 不需要）。",
      `数据目录是 ${dir}，port / token / hooks.log 都在里面。`,
    ];
  }
  return [
    "【第 0 步 · 先确认 CLI 能用】",
    "执行 `command -v signalhub`（Windows PowerShell 用 `Get-Command signalhub`）。找不到就停下告诉我，不要猜别的路径。",
    `数据目录是 ${dir}，port / token / hooks.log 都在里面。`,
  ];
}

/** 中立协议那一段：A/B 两条路写 wrapper 时要照着它做。 */
function protocol(p: ReturnType<typeof factPaths>): string[] {
  return [
    "【中立协议 · 写 wrapper 时照这个做】",
    `POST http://127.0.0.1:${p.port}/v1/approve/<你的 id>`,
    `  Authorization: Bearer <从 ${p.tokenFile} 读>`,
    '  {"session":"<会话 id>","tool":"Bash","detail":"rm -rf build","target":"rm","truncated":false}',
    "回答只可能是这三种之一：",
    '  {"decision":"allow"}',
    '  {"decision":"deny","message":"<给模型看的英文理由>"}',
    "  {}                              ← 没有决定（开关关着 / 超时 / 被顶掉）",
    "detail 超过 240 字符会被截断，**截断过的只能拒绝** —— 别把整段文件内容塞进来，一行说清要做什么。",
    `port 从 ${p.portFile} 读，token 从 ${p.tokenFile} 读；不要把凭据写进代码、配置或提交进仓库。`,
  ];
}

function chinese(ctx: ApprovalPromptContext): string {
  const p = facts(ctx);
  const cli = cliFacts(ctx.cli).token;

  return [
    "帮我接入 SignalHub 的「从灯上审批」—— 一个桌面小应用，它把「这个工具调用可以吗」那个确认框搬到一盏灯上。",
    "",
    "先说清楚：这一项**不像上报那样贴着接就行**。审批要成立，你必须有一条能停住、而且用户的回答能改变你下一步行为的通道。所以先自己查清楚你属于哪一种，不要猜。",
    "",
    ...cliHeader(ctx, p.dir),
    "",
    "【第 1 步 · 查清你自己的权限机制】",
    "回答这三件事，然后把结论先写给我（不要急着改配置）：",
    "  1. 你有没有「本来就要问用户批准」的那一个时刻？注意：不是 PreToolUse 那种每次调用都拦，而是本来就会弹确认框的那一刻。",
    "  2. 那个 hook 的 stdout 能不能被当成决定读回去？字段名是什么？",
    "  3. 它最多等多久？有没有超时上限、能不能异步、终端里点完之后会不会取消？",
    "查不到就明说查不到 —— 猜错的结局是一个看起来装好了、实际点了没反应的按钮，那比不装更难查。",
    "",
    "【第 2 步 · 按查到的结果选一条路，然后**实测**】",
    "",
    "A) 你的 hook 能读 stdout 当决定，而且形状和 Claude Code 的 hookSpecificOutput 一致：",
    "   - 如果你就是 Claude Code：直接 `signalhub install approve claude-code`（如果前面确认过 CLI 路径，用那个完整路径）。它装的是命令式，token 不写进你的配置。",
    "   - 别家：把配置写成一条 command hook，命令是：",
    `       ${cli} ask --agent <你的 id> --stdin --format claude`,
    "     `--stdin` 读的是 Claude 生态的字段（hook_event_name / session_id / tool_name / tool_input）。你的字段如果不一样，用 --tool 和 --detail 显式传，别指望它猜。",
    "",
    "B) 你的 hook 能读 stdout，但形状完全不同：",
    '   用 `--format json` 拿中立的 {"decision":"allow"|"deny","message":…} 或 {}，再写一层 wrapper 翻成你的形状（协议见下）。',
    "",
    "C) 你没有能阻塞的权限 hook，或者它不能让用户中途改主意：",
    "   退到弱闸门 —— 在你自己动手做危险操作（删文件、push --force、改生产、装依赖、写系统目录…）之前，先跑：",
    `       ${cli} ask --tool <工具名> --detail "<你打算做什么>"`,
    "   退出码 0 = 允许；10 = 拒绝（stdout 是理由那句话）；11 = 没人答（按你自己的保守默认处理）。",
    "   把这条写进你自己的规矩（AGENTS.md / 系统提示 / 你自己的配置），并告诉我写到了哪个文件。",
    "   **它不是闸门**：只有你自愿遵守才成立。别在汇报里把它说成「用户批准过了」。",
    "",
    ...protocol(p),
    "",
    "【第 3 步 · 开关】",
    "SignalHub「接入」页的「从灯上审批」默认是关的。关着的时候上面任何一条都拿不到决定（回 {}）。",
    "装完提醒我去把那一下打开。",
    "",
    "【完成后告诉我】",
    "你属于 A / B / C 哪一种、改了哪个文件、实测做了什么。",
    "A 和 B **必须两次都测**：触发一次权限请求，灯上点允许，确认你真的继续执行；再触发一次点拒绝，确认你真的停下来并读到那句理由。只测一次不算数。",
    "没验过的就说没验过。灯上有个按钮点了没反应，比不做这个功能更糟。",
  ].join("\n");
}

function english(ctx: ApprovalPromptContext): string {
  const p = facts(ctx);
  const cli = cliFacts(ctx.cli).token;

  return [
    "Help me wire up SignalHub's approval-from-the-lamp - a small desktop app that moves the \"may I run this tool call?\" prompt onto a lamp.",
    "",
    "To be clear up front: this is not like reporting, where any POST will do. Approval needs a channel that can **block** and where the user's answer actually changes what you do next. Figure out which case you are in; do not guess.",
    "",
    ...cliHeader(ctx, p.dir),
    "",
    "Step 1 - Determine your own permission mechanism",
    "Answer these three, and tell me the answers before you touch any config:",
    "  1. Do you have a moment that already asks the user for approval? Not a PreToolUse-style block on every call - the point where a confirmation box would appear anyway.",
    "  2. Can that hook's stdout be read back as a decision? What are the field names?",
    "  3. How long may it wait? Is there a timeout, can it be async, and does it get cancelled when the user answers in the terminal?",
    "If you cannot find out, say so. A button that looks installed and does nothing is worse than no button.",
    "",
    "Step 2 - Pick one route based on what you found, then **actually test it**",
    "",
    "A) Your hook can read stdout as the decision, and the shape matches Claude Code's hookSpecificOutput:",
    "   - If you are Claude Code: run `signalhub install approve claude-code` (use the full path if that is what step 0 found). It installs the command form, so no token goes into your config.",
    "   - Otherwise: add a command hook to your config that runs",
    `       ${cli} ask --agent <your id> --stdin --format claude`,
    "     `--stdin` reads Claude-style fields (hook_event_name / session_id / tool_name / tool_input). If yours differ, pass --tool and --detail explicitly instead of hoping it guesses.",
    "",
    "B) Your hook can read stdout, but the shape is different:",
    '   Use `--format json` to get the neutral {"decision":"allow"|"deny","message":…} or {}, and write a thin wrapper that translates it into your shape (protocol below).',
    "",
    "C) You have no blocking permission hook, or it cannot change the user's mind mid-flight:",
    "   Fall back to the soft gate - before you do something destructive (delete files, force-push, touch production, install dependencies, write system dirs), run",
    `       ${cli} ask --tool <tool name> --detail "<what you are about to do>"`,
    "   Exit code 0 = allow; 10 = deny (stdout carries the reason); 11 = no answer (apply your own conservative default).",
    "   Write that rule into your own instructions (AGENTS.md / system prompt / your config) and tell me which file you wrote it to.",
    "   **It is not a gate**: it only holds if you follow it. Do not report it as \"the user approved this\".",
    "",
    ...protocol(p),
    "",
    "Step 3 - The switch",
    "The \"Approve from the lamp\" switch on SignalHub's Connect page is off by default. While it is off, none of the routes above gets a decision (they get {}).",
    "Remind me to turn it on when you are done.",
    "",
    "When you are done, tell me",
    "Which route (A / B / C), which file you changed, and what you tested.",
    "A and B **must be tested twice**: trigger a permission request, click Allow on the lamp, confirm you actually continue; then trigger another one, click Deny, confirm you actually stop and see the reason. One test is not enough.",
    "If something is untested, say it is untested. A lamp button that does nothing is worse than not shipping this.",
  ].join("\n");
}

export function buildApprovalPrompt(ctx: ApprovalPromptContext): string {
  return ctx.lang === "en" ? english(ctx) : chinese(ctx);
}
