import { describe, expect, it } from "vitest";
import lampCss from "./lamp.css?raw";
import settingsCss from "./settings.css?raw";
import themeCss from "./theme.css?raw";
import stateCss from "./state.css?raw";
import inboxCss from "./inbox.css?raw";
import demoCss from "./demo.css?raw";
import stageCss from "./stage.css?raw";
import settingsPanelSource from "../components/SettingsPanel.tsx?raw";
import settingsPageSource from "../components/settings/SettingsPage.tsx?raw";
import lampSource from "../components/SignalLamp.tsx?raw";
import stageSource from "../components/StageWindow.tsx?raw";
import demoPanelSource from "../components/DemoPanel.tsx?raw";
import inboxMessagesSource from "../components/InboxMessages.tsx?raw";
import lampMenuSource from "../components/LampMenu.tsx?raw";
import appSource from "../App.tsx?raw";
import chatRoomsSource from "../components/ChatRooms.tsx?raw";
import chatComposerSource from "../components/ChatComposer.tsx?raw";
import callMeMessagesSource from "../components/CallMeMessages.tsx?raw";
import inboxRoomsSource from "../components/InboxRooms.tsx?raw";
import inboxWindowSource from "../components/InboxWindow.tsx?raw";
import useRoomThreadSource from "../lib/useRoomThread.ts?raw";
import useThreadScrollSource from "../lib/useThreadScroll.ts?raw";
import chatScrollSource from "../lib/chatScroll.ts?raw";
import approvalBubbleSource from "../components/ApprovalBubble.tsx?raw";
import settingsSource from "../lib/useSettings.ts?raw";

/**
 * 样式表的两条「静默失效」防线。
 *
 * 起因是一次真实事故：在 `lamp.css` 里加一节新样式时**忘了闭合注释**，于是后面
 * 三条规则（`.sign-state` / `.sign-message` / `.sign-age`）被整段吞掉。表现是
 * 牌上的状态词竖着排、消息折成两行、字被裁掉 —— 而**没有任何报错**：CSS 解析器
 * 遇到未闭合的注释只会一路吃到文件末尾（或下一个闭合标记），谁也不告诉我们。
 *
 * 这类故障和项目里别的「两处真值」是同一个性质：改错了不报错，只会在真机上
 * 难看。所以拿测试兜住它 —— 成本是一行 `?raw` 导入。
 */
const SHEETS: [string, string][] = [
  ["lamp.css", lampCss],
  ["settings.css", settingsCss],
  ["state.css", stateCss],
  ["inbox.css", inboxCss],
  ["demo.css", demoCss],
  ["stage.css", stageCss],
];

describe("样式表", () => {
  /** 注释开闭必须配平。少一个会吞掉后面的规则，多一个会把规则变成垃圾。 */
  it("每条注释都闭合了", () => {
    for (const [name, css] of SHEETS) {
      const opens = (css.match(/\/\*/g) ?? []).length;
      const closes = (css.match(/\*\//g) ?? []).length;
      expect(closes, `${name} 的注释没闭合（多出或缺少闭合标记）`).toBe(opens);
    }
  });

  /**
   * 「牌面」那几条**不能被删掉**的规则。
   *
   * 不是给重构设障碍，而是这几处一旦消失，表现是「文字换行、牌被撑高、最后一块
   * 被 `overflow: hidden` 裁掉」—— 和 Rust 算出来的牌高对不上，而界面上只表现为
   * 「有点挤」，很难联想到是 CSS 没了。
   */
  it("牌面的关键规则还在", () => {
    for (const needle of [
      "white-space: nowrap", // 组名 / 消息不换行（靠省略号截断）
      ".sign-corner", // 行尾四格微记号
      '.sign-corner[data-kind="passthrough"]', // 穿透角灯（旧角标删掉后唯一的画法）
      // 0.6.5：一条轨拆成上下两条边，各挂各的画法。少了这两个伪元素，
      // 六行设置里「上边 / 下边」两行会一起变成「点了没反应」。
      ".sign::before",
      ".sign::after",
      '.sign[data-edge-top="off"]::before',
      '.sign[data-edge-bottom="off"]::after',
      '.sign[data-edge-top="glow"]',
      '.sign[data-edge-bottom="fade"]',
      // 0.6.7：上下两条边只落在牌的**首行上沿 / 末行下沿**。原来六个槽每行都画，
      // 于是多行牌中间每道分隔线两侧各压着一条 —— 上一行的「下」和下一行的「上」，
      // 颜色跟各自状态走、长度跟各自档走，看起来就是两截不同颜色的短线粘在同一道
      // 缝上。只有一行时看不出来，而设置页的预览画三块牌。删掉这两条不报错，
      // 只是那条「双色双线」会回来。
      ".sign-board > .sign:not(:first-child)::before",
      ".sign-board > .sign:not(:last-child)::after",
      '.dot[data-shape="diamond"]', // 六档灯珠形状里唯一靠 clip-path 画的
      '[data-sign-outline="leaf"]', // 四档牌轮廓
      '[data-effect="sweep"]', // 动效档（0.6.13 起共八档）
      // 0.6.6：边灯 / 角灯的闪烁。少了 @keyframes 或那两条选择器，
      // 「外观页打开发光项」会变成一次静默无效 —— 开关亮着，灯纹丝不动。
      "@keyframes light-blink",
      ".sign[data-blink-top]::before",
      ".sign-corner[data-blink]",
      "--blink-a", // 闪烁两端的透明度基线，丢了闪起来会抹平明暗档
      // 0.6.7：同屏多块牌错相呼吸。少了这个变量，三四个 working 组又会同频
      // 同相地闪（读起来像灯坏了）—— 删掉不报错，只是又变回「集体抽搐」。
      "--rhythm-delay",
      // 0.6.7：多组共享一块板。少了这层，就会退回「几张独立卡片 + 11px 断口」，
      // 而 CSS 不报错、只是看着散。
      ".sign-board {",
      "row-gap: var(--row-gap", // 行距是牌之间的缝，不是非末行自己长高
      ".sign-board > .sign:not(:first-child)", // 非首块上移半个行距，文字才在视觉区域里居中
      "--mark-stack-h", // 行尾四格竖排一列
      // 0.6.7：折叠形态两轴。少了 `.fold-board` 或格宽变量，「折叠内容」
      // 四档里后三档会静默退化成裸点，窗口却仍按窄板尺寸开着。
      ".fold-board {",
      ".fold-row {",
      "--fold-cell-w",
      '.fold-board[data-axis="horizontal"]',
      "text-overflow: ellipsis", // 长组名不能撑破固定格宽
      ".fold-board .lamp-dot-more", // 板里那枚 +N 不叠第二层牌底
      "data-sign-light-scale", // 粗细尺子
      "overflow: hidden", // 裁掉超出牌面的内容
    ]) {
      expect(lampCss.includes(needle), `lamp.css 里找不到 ${needle}`).toBe(true);
    }
    // 0.6.4 那条单一轨不能再留：它和新的上下两条边抢同一对伪元素，
    // 两条规则都在的话「只亮上边」会变成「整圈都亮」。
    expect(lampCss.includes('.sign[data-edge="frame"]')).toBe(false);
    // 旧「灵动效果」开关已换成 `data-effect` 五档；留着 `[data-lively]` 的话
    // 预览和真灯会各自读一个不存在的属性，柔光一眼就消失。
    expect(lampCss.includes("[data-lively]")).toBe(false);
    // 穿透那枚常驻 `ban` 角标已经删掉了：CSS 里不该再留「穿透时给 .lamp-flag
    // 换描边色」那条规则（留着的话暂停角标会在穿透时莫名变色，而图标还是暂停）
    expect(lampCss.includes("[data-pass-through] .lamp-flag")).toBe(false);
    // 0.6.7 的形状词汇：圆只归主信号灯。旧的四角落点、整条彩边、发光和渐变
    // 一样都不该回来 —— 这些全是「静默变丑」，没有报错。
    expect(lampCss.includes("--corner-arc")).toBe(false);
    expect(lampCss.includes("mask-image")).toBe(false);
    expect(lampCss.includes("border-top-color: transparent")).toBe(false);
    // `.sign-corner` 本身不能是圆：方 / 短横 / 竖条才是记号
    const cornerRule = /\.sign-corner\s*\{[^}]*\}/.exec(lampCss)?.[0] ?? "";
    expect(cornerRule, "lamp.css 里找不到角灯的基础规则").not.toBe("");
    expect(cornerRule).not.toContain("border-radius: 50%");
    // 角灯列不能再减一次行距。行距现在是板的 row-gap，不进牌的盒子；
    // 再减一次会让整列偏上半个行距（22px 档 5.5px），看起来就是「灯浮在行的
    // 上半截」。只有一行时没有行距，所以这个偏差一直没被发现 —— 去掉它不报错，
    // 只是角灯又歪。
    expect(cornerRule).not.toContain("row-pad");
    // 刻线必须**水平居中**：`left/right: 0` + `margin-inline: auto`，按整牌的宽算。
    // 它原先是 `left: calc(var(--size) * 0.36)` —— 那是**文字**的左边距，当初只是
    // 为了躲板的圆角才比进来，顺带把参照系也换错了：边上的记号去对齐文字起点，
    // 于是它既不是边框光、也不是对称记号，读起来就是「一条悬在左上方的短线」。
    // 改回左对齐不会报错、也不会裁掉任何东西，只是又不居中了。
    const tickRule = /\.sign::before,\s*\.sign::after\s*\{[^}]*\}/.exec(lampCss)?.[0] ?? "";
    expect(tickRule, "lamp.css 里找不到刻线的基础规则").not.toBe("");
    expect(tickRule).toContain("left: 0");
    expect(tickRule).toContain("right: 0");
    expect(tickRule).toContain("margin-inline: auto");
    expect(tickRule).not.toContain("0.36");
    // 状态色角灯必须取 `--state` 而不是 `--light-c`：后者在中性档下是灰的，
    // 而「灰的状态点」不表达任何状态（0.6.6 修的就是这个）。整条规则单独取出来
    // 判，避免用到别处（比如注释里）的同名文本。
    const stateCorner =
      /\.sign-corner\[data-kind="state"\]\s*\{[^}]*\}/.exec(lampCss)?.[0] ?? "";
    expect(stateCorner, "lamp.css 里找不到状态色角灯的规则").not.toBe("");
    expect(stateCorner).toContain("var(--state");
    expect(stateCorner).not.toContain("--light-c");
    // 板必须**按内容宽**：真窗口里 `100%` 与 `max-content` 等价（窗口宽恰好是
    // 牌宽 + `LAMP_MARGIN`），可设置页的预览把 `.lamp-root` 放进一块宽画布 ——
    // 写成 `100%` 时板被拉成一面墙、行还停在 154px，右边留一片空的深色，
    // 用户看到的就是「预览里的牌比真灯胖一截」。改回去不会报错，只会静默变样。
    const boardRule = /\.sign-board\s*\{[^}]*\}/.exec(lampCss)?.[0] ?? "";
    expect(boardRule, "lamp.css 里找不到 .sign-board 的基础规则").not.toBe("");
    expect(boardRule).toContain("width: max-content");
    expect(boardRule).not.toContain("width: 100%");
    // 文件以 `}` 收尾：尾巴被吞掉时，最后几行会是一条没结束的注释或声明
    expect(lampCss.trimEnd().endsWith("}")).toBe(true);
  });

  /**
   * 折叠默认竖排：这一条是用户明确要的默认改动。横排必须由
   * `[data-fold-axis="horizontal"]` 显式覆盖 —— 把基础规则改回 `row` 的话
   * 不会报错，只是所有升级上来的人又看到那条长条。
   */
  it("折叠默认竖排，横排是显式的一档", () => {
    const start = lampCss.indexOf('.lamp-root[data-collapsed="true"] {');
    expect(start, "lamp.css 里找不到折叠态基础规则").toBeGreaterThan(-1);
    const rule = lampCss.slice(start, lampCss.indexOf("}", start));
    expect(rule).toContain("flex-direction: column");
    expect(rule).not.toContain("flex-direction: row");
    expect(lampCss).toContain(
      '.lamp-root[data-collapsed="true"][data-fold-axis="horizontal"]',
    );
    // 点距走整数 px 变量，不能退回小数 calc —— 那是旧折叠态差半像素的来源
    expect(rule).toContain("var(--fold-gap");
    expect(rule).not.toContain("calc(var(--size) / 3)");
    // 带文字的窄板在设置页有实时预览，不能只剩孤零零的一行 seg
    expect(settingsCss).toContain(".settings .fold-preview");
  });

  /**
   * 折叠板是**一格宽的窄板**，不能直接套展开牌那套尺寸。
   *
   * 用户报的「折叠起来左边有个边框、间隙很大」，根因是牌轮廓（叶片 / 拱形 /
   * 胶囊）的圆角按**牌宽**取到 0.62–0.75×size（13–16px），而折叠板行高只有
   * 1.5×size、灯珠左边距 5px —— 那道弧横跨第一行的整个左上角，看起来就像板
   * 缺了一块、灯珠被削掉。三条不变量，改回去都不报错、只是静默变丑：
   * ① 折叠板圆角封在「标准」档；② 轮廓那两条大圆角只管 `.sign-board`；
   * ③ 带文字的格里灯珠按 0.8×size 画，不满格。
   */
  it("折叠板按自己的尺寸收圆角，不跟展开牌", () => {
    const start = lampCss.indexOf(".fold-board {");
    expect(start, "lamp.css 里找不到 .fold-board").toBeGreaterThan(-1);
    const rule = lampCss.slice(start, lampCss.indexOf("}", start));
    // 封顶：min(用户圆角倍率, 0.32)。少了 min 的话「圆角 → 大」会把灯珠包进弧里
    expect(rule).toContain("min(var(--sign-radius");
    expect(rule).toContain("0.32");
    // 轮廓的大圆角只作用于展开牌；`:is(.sign-board, .fold-board)` 会把它也套上去
    expect(lampCss).toContain('.lamp-root[data-sign-outline="leaf"] .sign-board');
    expect(lampCss).not.toContain(':is(.sign-board, .fold-board)');
    // 带文字的格：灯珠 0.8×size。满格（--size）时它会占掉行高的三分之二
    expect(lampCss).toContain(".fold-row > .lamp-dot");
    expect(lampCss).toContain("--dot: calc(var(--size) * 0.8)");
  });

  /**
   * 折叠窄板**按实际文字收宽**，不再永远按「这一档最多能写几个字」画一整块。
   *
   * 0.6.7 里 `.fold-row` 写死 `width: var(--fold-cell-w)`，于是短组名（「审核」
   * 两字）右边也留着按 5 字算出来的深色空板，三档都有 —— 用户原话「右边都有
   * 很大的空白」。现在宽度交给 `.fold-board` 的 `max-content`（取最宽那行），
   * `max-width` 仍封在容量上限里：长组名照旧省略号、不会撑出窗口，窗口也
   * 不必随文字长短重算。改回写死 width 不报错，只会又空一截。
   */
  it("折叠窄板按文字收宽，长组名仍封在容量上限里", () => {
    const rowStart = lampCss.indexOf(".fold-row {");
    expect(rowStart, "找不到 .fold-row").toBeGreaterThan(-1);
    const rowRule = lampCss.slice(rowStart, lampCss.indexOf("}", rowStart));
    // `max-width:` 里也含 "width:"，所以按「行首就是 width」判，别用 toContain
    expect(rowRule).not.toMatch(/(?:^|\n)\s*width:\s*var\(--fold-cell-w/);
    expect(rowRule).toContain("max-width: var(--fold-cell-w");

    const boardStart = lampCss.indexOf(".fold-board {");
    const boardRule = lampCss.slice(boardStart, lampCss.indexOf("}", boardStart));
    expect(boardRule).toContain("width: max-content");

    const textStart = lampCss.indexOf(".fold-text {");
    const textRule = lampCss.slice(textStart, lampCss.indexOf("}", textStart));
    expect(textRule).toContain("text-overflow: ellipsis");
  });

  /**
   * 预览**是一张居中的图，不是一块样品台**。
   *
   * 这块位置被报过三次，每次都是「换个方向过头」：
   * ① `--hover` 灰底 + `min-width: 240px` + 居中 —— 牌 154px 摆在 240px 灰块
   *    中间，左右各留五十多像素，用户说「缩起来的信号灯左侧有个空隙」「把界面
   *    改乱了」；
   * ② 去掉灰底之后改成左对齐 —— 牌贴着左边缘、右边空五百多像素，视觉重心全歪，
   *    用户又说「预览没有居中」。
   *
   * 正确解是两条**分开**的：居中是几何（`margin-inline: auto`），不能借色块去
   * 「托住」它。四条不变量，改回去都不报错、只是静默变丑：
   * ① `width: fit-content`（铺满整列会变成一面墙）；
   * ② 水平居中（去掉 auto 就退回「贴左边、右边一大片空」）；
   * ③ 不画底色 / 圆角 / 最小宽度（那就是又摆回一块灰样品台）；
   * ④ 图注跟着居中（板居中、字左对齐会差出半个屏）。
   */
  it("预览按内容宽居中，不画样品台", () => {
    const selector = ".settings .lamp-preview,";
    const start = settingsCss.indexOf(selector);
    expect(start, "settings.css 里找不到预览那条合并规则").toBeGreaterThan(-1);
    const rule = settingsCss.slice(start, settingsCss.indexOf("}", start));
    expect(rule).toContain("width: fit-content");
    expect(rule).toContain("margin: 0 auto 6px");
    expect(rule).not.toContain("min-width");
    expect(rule).not.toContain("background");
    expect(rule).not.toContain("border-radius");

    // 图注一行小字（「展开后」或「折叠后」，跟着形态走），字号与灰度只有这一条；
    // 不居中则板居中、字左对齐，两个左边缘差着半个屏。
    const captionStart = settingsCss.indexOf(".settings .preview-caption {");
    expect(captionStart, "找不到 .preview-caption").toBeGreaterThan(-1);
    const captionRule = settingsCss.slice(captionStart, settingsCss.indexOf("}", captionStart));
    expect(captionRule).toContain("text-align: center");
  });

  /**
   * 外观页**只有一块预览**，而且它下面紧接设置入口。
   *
   * 0.6.7 里两张样机分散在页顶和「基础」子页中间，设置项被一张图截断，看效果
   * 得上下找两处。收进 `LookPreview` 之后，「说明在上 → 一张预览区 → 三个子页
   * 切换条」这条顺序就是需求本身；改回去不报错，只是又变回「两块预览」。
   * 读 TSX 源文本比渲染整页设置面板便宜得多。
   */
  it("外观页只有一块预览区，说明在上、切换条紧贴在下", () => {
    const lookStart = settingsPanelSource.indexOf("function LookPreview(");
    expect(lookStart, "找不到 LookPreview").toBeGreaterThan(-1);
    const lookBlock = settingsPanelSource.slice(
      lookStart,
      settingsPanelSource.indexOf("\n}\n", lookStart),
    );
    // 两种形态都在这一块里（二选一），且都只出现这一次 —— 再出现在「基础」
    // 子页里，就是又被夹进设置项中间。
    expect(lookBlock, "展开样机没进预览区").toContain(
      "<LampPreview settings={settings} />",
    );
    expect(lookBlock, "折叠样机没进预览区").toContain(
      "<FoldPreview settings={settings} />",
    );
    expect(settingsPanelSource.split("<FoldPreview settings={settings} />").length - 1).toBe(1);
    expect(settingsPanelSource.split("<LampPreview settings={settings} />").length - 1).toBe(1);

    const hintAt = settingsPanelSource.indexOf("{m.previewHint}");
    const previewAt = settingsPanelSource.indexOf("<LookPreview settings={settings} />");
    const tabsAt = settingsPanelSource.indexOf("<LocalTabs", previewAt);
    expect(hintAt, "找不到预览说明").toBeGreaterThan(-1);
    expect(previewAt, "找不到统一预览区").toBeGreaterThan(-1);
    expect(tabsAt, "预览下面找不到子页切换条").toBeGreaterThan(-1);
    expect(hintAt, "说明必须在预览上方").toBeLessThan(previewAt);
    expect(previewAt, "预览正下方必须是切换条").toBeLessThan(tabsAt);
  });

  /**
   * 预览**跟着当前形态走，并且画三个会话**。
   *
   * 0.6.8 的约定正好相反：`LookPreview` 同时画「展开」和「折叠」两张，理由是
   * 展开态下点折叠那三档时预览得能看见效果。用户的反馈是这两张里有一张**不是
   * 他现在的样子** —— 一进外观页还得自己判断哪张是真的。现在只画当前那张，
   * 折叠那三档的可发现性交给「形态」那一行的说明（`m.formHint`）承担。
   *
   * 三个是刻意的：两块牌看不出「多组才分层」，也演示不了 `done` 那档的 calm；
   * 而 `max_signs` 最小是 4，三个不会让预览超出真灯能画的上限。
   *
   * 这条读的是 TSX 源文本（不是 CSS）：它钉的是呈现约定，用 `?raw` 比渲染
   * 整页设置面板便宜得多。改回「两张同屏」不会报错，只是用户又要猜哪张是对的。
   */
  it("预览跟着当前形态走，只画一张，且画三个会话", () => {
    const lookStart = settingsPanelSource.indexOf("function LookPreview(");
    const lookBlock = settingsPanelSource.slice(
      lookStart,
      settingsPanelSource.indexOf("\n}\n", lookStart),
    );
    expect(lookBlock, "预览没跟 settings.collapsed 走").toContain(
      "collapsed ? <FoldPreview settings={settings} /> : <LampPreview settings={settings} />",
    );

    const lampStart = settingsPanelSource.indexOf("function LampPreview(");
    const lampBlock = settingsPanelSource.slice(
      lampStart,
      settingsPanelSource.indexOf("\n}\n", lampStart),
    );
    expect(
      lampBlock.split("previewGroup(").length - 1,
      "展开预览要画三块牌（三个会话）",
    ).toBe(3);
  });

  /**
   * 「圆角」在四种轮廓下都必须生效。
   *
   * 用户报的原话是「设置牌的形状和设置圆角冲突了，导致设置圆角不生效」。根因是
   * 三个属性选择器争同一个属性：胶囊直接写 `--sign-radius: 0.75`、叶片 / 拱形
   * 把四角写死成 0.62 / 0.1，它们和 `[data-sign-radius]` 那三条同为 (0,2,0) 的
   * 特异性、落在同一个 `.lamp-root` 上，靠源码顺序取胜 —— 选了这三种轮廓，
   * 圆角四档就整组按不动。
   *
   * 现在的分工：圆角给 `--radius-mult`（0 / 0.5625 / 1 / 2.25），轮廓只改基准数
   * （rect 0.32、capsule 0.75、leaf 0.62、arch 0.6），乘出来才是角。三条不变量：
   * ① 轮廓规则**不许再直接写 `--sign-radius`**；
   * ② 每个轮廓都按 `--radius-mult` 缩放；
   * ③ 矩形（默认档）的观感和改之前逐像素相同（0.18 / 0.32 / 0.72 三档的比值
   *    正好是 0.5625 / 1 / 2.25）。
   */
  it("圆角在四种轮廓下都生效，轮廓只决定哪几个角大", () => {
    // ① 胶囊不再覆盖 --sign-radius
    const capsule = /\.lamp-root\[data-sign-outline="capsule"\]\s*\{[^}]*\}/.exec(lampCss)?.[0] ?? "";
    expect(capsule, "lamp.css 里找不到胶囊轮廓").not.toBe("");
    expect(capsule, "轮廓不许再直接改 --sign-radius，那会盖掉圆角四档").not.toContain(
      "--sign-radius:",
    );
    expect(capsule).toContain("--radius-big");
    expect(capsule).toContain("var(--radius-mult)");

    // ② 四条轮廓都乘同一个倍率
    for (const outline of ["capsule", "leaf", "arch"]) {
      const rule =
        new RegExp(`\\.lamp-root\\[data-sign-outline="${outline}"\\]\\s*\\{[^}]*\\}`).exec(
          lampCss,
        )?.[0] ?? "";
      expect(rule, `找不到 ${outline} 轮廓`).toContain("var(--radius-mult)");
    }

    // ③ 圆角四档都带倍率，且比值与 --sign-radius 一致（矩形观感不变）
    const mults: Record<string, [string, string]> = {
      square: ["0", "0"],
      soft: ["0.18", "0.5625"],
      round: ["0.72", "2.25"],
    };
    for (const [level, [radius, mult]] of Object.entries(mults)) {
      const rule =
        new RegExp(`\\.lamp-root\\[data-sign-radius="${level}"\\]\\s*\\{[^}]*\\}`).exec(
          lampCss,
        )?.[0] ?? "";
      expect(rule, `找不到圆角 ${level}`).toContain(`--sign-radius: ${radius}`);
      expect(rule, `圆角 ${level} 少了倍率`).toContain(`--radius-mult: ${mult}`);
    }

    // 大角走 `--radius-big`，小角走 `--radius-small`：叶片 / 拱形只是把这两个
    // 值分到不同的角上，不再各自写死数字。
    const board = /\.sign-board\s*\{[^}]*\}/.exec(lampCss)?.[0] ?? "";
    expect(board).toContain("border-radius: var(--radius-big)");
    expect(lampCss).toContain("var(--radius-big) var(--radius-small) var(--radius-big)");
  });

  /**
   * 折叠预览**不能被「形态」门控**。
   *
   * 历史：上一版把折叠预览写成 `{settings.collapsed && <FoldPreview/>}`，展开态下
   * 点「组名 / 序号 / 状态」三档，按钮只换一个高亮、真灯一个像素不动、预览整块
   * 不出现 —— 用户读成「选择都选择不了」。当时的解法是两种形态同屏恒显。
   *
   * 现在反过来按用户要求绑定形态（见上一条测试），但**不能退回
   * `{settings.collapsed && ...}` 那种「展开时整块不画」**：那样折叠那张图在
   * 展开态下连图注都不出现，用户又要问「折叠长什么样」。所以这里钉的是
   * 「二选一、两态都有图」，而不是「必须有图但不许看形态」。
   */
  it("折叠与展开各自有图，不走「展开时整块不画」的旧写法", () => {
    expect(settingsPanelSource).toContain("<FoldPreview settings={settings} />");
    expect(settingsPanelSource).not.toMatch(/settings\.collapsed\s*&&\s*<FoldPreview/);
  });

  /**
   * 推迟（「先放一边 15 分钟」）的画法。
   *
   * 三样东西缺一样都不报错，只是那块牌会继续红着闪、或者淡一下又自己变回来：
   * ① 文字退成灰的（名字 400 + 状态词 muted）；
   * ② `animation: none` **必须写在所有 `[data-state]` 动画规则之后** —— 它们和
   *    本条特异性相同，靠源码顺序取胜，挪到上面就会被状态规则顶掉；
   * ③ 变暗用 `filter` 而不是 `opacity`：`.dot` 的 opacity 同时被状态（idle 的
   *    0.45）和 `pulse` 动画占着，再写一条要么被动画覆盖回原亮度，要么和状态
   *    自身那档打架。
   *
   * **点径不许动**：试过压到 0.55 那一档，同一块牌里那一行的文字会跟着左移
   * 3.7px（flex 里点窄了，后面的内容就往前挪），两行行首不齐。推迟是「别催我」，
   * 不是「这一行重排」。
   */
  it("推迟的画法不跟状态动画抢同一组属性", () => {
    expect(lampCss).toContain(".sign[data-snoozed] .sign-name");
    expect(lampCss).toContain(".sign[data-snoozed] .sign-state");
    expect(lampCss).not.toMatch(/\.sign\[data-snoozed\]\s+\.dot\s*\{[^}]*--dot-scale/);

    const quiet = /\.dot\[data-snoozed\]\s*\{[^}]*\}/.exec(lampCss)?.[0] ?? "";
    expect(quiet, "lamp.css 里找不到推迟时停闪那条规则").not.toBe("");
    expect(quiet).toContain("animation: none");
    expect(quiet).toContain("filter: opacity");
    expect(quiet).not.toMatch(/^\s*opacity:/m);
    // 柔光也得停，否则外圈还在呼吸，像「关了一半」
    expect(lampCss).toContain(".dot[data-snoozed]::before");

    // 顺序：状态动画（thinking / working / …）必须在它前面
    expect(lampCss.indexOf(".dot[data-snoozed]")).toBeGreaterThan(
      lampCss.indexOf('.dot[data-state="working"]'),
    );

    // 折叠形态：裸点共用 `.dot[data-snoozed]`，带文字的格还要把名字退成灰的
    expect(lampCss).toContain(".fold-row[data-snoozed] .fold-text");
  });

  /**
   * 收起之后一颗还在闪的红点比什么都催人 —— 折叠格必须也带 `data-snoozed`，
   * 而且推迟期间「已持续」那一格要说「14m 后」而不是「45s」。
   *
   * 这条读的是 TSX 源文本：改坏不会报错，只会让折叠形态下的推迟静默失效。
   */
  it("折叠格也表达推迟，牌上那一格换成倒计时", () => {
    expect(lampSource).toContain("data-snoozed={snoozed || undefined}");
    expect(lampSource).toContain("m.snoozeLeft(formatRemaining(");
  });

  /**
   * 子页切换（`LocalTabs`）必须是**分区条**，不能退回成一排小字。
   *
   * 0.6.6 的起因是用户根本没看出「基础 / 质感」是个会换掉大半页内容的开关 ——
   * 它当时是 12.5px 的透明文字。让它退回去只需要删几行样式，而「顺手简化掉
   * 一个看着多余的控件」正是这类回归最常见的来路，所以拿测试钉住那三个特征：
   * 吸顶、等宽铺满、细线轨道。
   */
  it("子页切换是等宽分区条，不是一排链接", () => {
    const start = settingsCss.indexOf(".settings .local-tabs {");
    expect(start, "settings.css 里找不到 .local-tabs").toBeGreaterThan(-1);
    const rule = settingsCss.slice(start, settingsCss.indexOf("}", start));
    // 吸顶：子页比一屏长时，另一边还有一页这件事得一直看得见
    expect(rule).toContain("position: sticky");
    // 细线轨道：有它才像「分区边界」，没它就是一排漂浮的文字
    expect(rule).toContain("border-top: 1px solid var(--line)");

    // 等宽铺满：靠 flex 让每一格自己撑开，而不是按文字长度挤在左边
    const btnStart = settingsCss.indexOf(".settings .local-tabs button {");
    expect(btnStart, "settings.css 里找不到 .local-tabs button").toBeGreaterThan(-1);
    const btn = settingsCss.slice(btnStart, settingsCss.indexOf("}", btnStart));
    expect(btn).toContain("flex: 1 1 0");

    // 每格下面的那行说明（三个子页靠它区分）
    expect(settingsCss).toContain(".settings .local-tabs .tab-hint");
    // 旧的紧凑内边距不能再回来 —— 3px 9px 是页脚链接的分量
    expect(settingsCss.includes("padding: 3px 9px")).toBe(false);
  });

  /**
   * 面板顶部那两个页签的选中态只有一处定义。
   *
   * 和设置面板的 `seg` / 左栏 `rail-item` 是同一条约定：**浅灰底 + 正文字色 +
   * 500 字重**。0.6.6 之前这里根本没有页签（收件箱和留言分在两个地方），所以
   * 「选中态丢了」不会报错、只会在真机上退回成一排分不清的灰字 —— 钉住它。
   */
  it("面板页签的选中态是浅灰底而不是透明文字", () => {
    const active = inboxCss.indexOf(".inbox-tab[data-active] {");
    expect(active, "inbox.css 里找不到 .inbox-tab[data-active]").toBeGreaterThan(-1);
    const rule = inboxCss.slice(active, inboxCss.indexOf("}", active));
    expect(rule).toContain("background: rgba(255, 255, 255, 0.1)");

    // 未读是整条左边一条蓝线（不再是一颗圆点）：红在这个窗口里专指「有事在
    // 等你」，两种标记不能同色；`inset` 阴影不占位，读/未读的正文起始位置一致
    expect(inboxCss).toContain("box-shadow: inset 2px 0 0 #4a7dfa");
    // 正文收起时两行截断 —— 少了它，一条长留言会把整列挤成一面墙
    expect(inboxCss).toContain("-webkit-line-clamp: 2");
  });

  /**
   * 演示里的收件箱 / 圆环菜单是**同一套真实样式**，不是另画一张示意图。
   *
   * 这里钉住三件容易「静默变样」的事：① 画框得给面板留出高度，并把
   * `100vh` 收回来；② 圆环得有和灯窗一样的正方形根；③ 演示面板复用的
   * `.inbox-*` 类名仍存在于 inbox.css —— 少一条不会报错，只是某一行悄悄
   * 变成没有样式的裸文字。
   */
  it("演示舞台复用真实面板样式，并把窗口尺寸收回画框", () => {
    expect(demoCss).toContain('.demo-stage[data-stage="panel"]');
    expect(demoCss).toContain(".demo-inbox");
    expect(demoCss).toContain(".demo-menu-root");
    const panel = /\.demo-stage\[data-stage="panel"\]\s*\{[^}]*\}/.exec(demoCss)?.[0] ?? "";
    expect(panel, "demo.css 里找不到面板舞台规则").not.toBe("");
    expect(panel).toContain("height: 420px");
    const inbox = /\.demo-inbox\s*\{[^}]*\}/.exec(demoCss)?.[0] ?? "";
    expect(inbox, "demo.css 里找不到 .demo-inbox").not.toBe("");
    expect(inbox).toContain("height: 100%");
    // 「看不全就不给放行」：演示里那枚 span 也得跟着真按钮一起灰掉
    expect(demoCss).toContain('.inbox-btn[data-disabled="true"]');
    expect(demoPanelSource).toContain('data-disabled={allow && unavailable ? "true" : undefined}');
    // 用到的类名必须还在收件箱那张表里
    for (const needle of [
      ".inbox-window",
      ".inbox-head",
      ".inbox-tabs",
      ".inbox-tab-badge",
      ".inbox-scroll",
      ".inbox-section",
      ".inbox-row",
      ".inbox-approval",
      ".inbox-actions",
      ".inbox-btn",
      ".inbox-empty",
      ".inbox-foot",
      ".inbox-away",
      ".inbox-msg-row[data-unread]",
    ]) {
      expect(inboxCss, `inbox.css 里找不到 ${needle}`).toContain(needle);
    }
  });

  /**
   * 演示页底部那颗「进入展示模式」是**出口**，不是第三个舞台：它只用一条 1px
   * 上边线分段，底色 / 阴影 / 圆角一个都不加，宽度和 `.demo` 一样是 680。
   * 这三样里任意一样跑偏，它就会变成一块和舞台抢主角的卡片 —— 而那正是被
   * 否掉的那种装饰性色块，且不会有任何报错。
   */
  it("演示页底部的展示模式入口只是一条分隔线", () => {
    const real = /\.demo-real\s*\{[^}]*\}/.exec(demoCss)?.[0] ?? "";
    expect(real, "demo.css 里找不到 .demo-real").not.toBe("");
    expect(real).toContain("max-width: 680px");
    expect(real).toContain("border-top: 1px solid var(--line)");
    expect(real).not.toContain("background");
    expect(real).not.toContain("box-shadow");
    expect(real).not.toContain("border-radius");
  });

  /**
   * 演示在**真的 Tauri 进程**里跑（设置页），所以两个被复用的组件必须一直
   * 带着 preview 闸门。删掉任一条不会报错，只会让演示顺手改掉真状态：
   * 标已读 / 写剪贴板 / 打开浏览器 / 抢焦点 / 挂 window 键盘 / 退出应用。
   */
  it("演示复用的组件始终关掉真实副作用", () => {
    expect(demoPanelSource).toContain("buildInbox(");
    expect(demoPanelSource).toContain("<InboxMessages");
    expect(demoPanelSource).toContain("preview");
    expect(inboxMessagesSource).toContain("if (preview) return;");
    expect(inboxMessagesSource).toContain("preview?: boolean");
    expect(lampMenuSource).toContain("if (preview) return;");
    expect(lampMenuSource).toContain("onClick={preview ? undefined : onClose}");
    expect(lampMenuSource).toContain("preview?: boolean");
  });

  /**
   * 灯牌上限从硬编码 4 改成设置项，默认 6。前端 `SignalLamp` 的截断、Rust 的
   * `visible_groups` / 窗口几何必须读**同一个值**，否则会裁掉最后一块牌。
   * 这里盯住前端这一侧：不许再冒出一个 `= 4` 的常量，也不许漏读 settings。
   */
  it("灯牌上限读设置而不是硬编码 4", () => {
    expect(lampSource).not.toMatch(/const MAX_SIGNS\s*=\s*\d/);
    expect(lampSource).toContain("settings.max_signs");
    expect(lampSource).toContain("visible.slice(0, maxSigns)");
    // 设置页得有这一项，且选中态沿用 seg 的浅灰底（见项目约定）
    expect(settingsPanelSource).toContain('resetFor(settings, "max_signs", patch)');
    expect(settingsPanelSource).toContain("patch({ max_signs: n })");
  });

  /**
   * `+N` 汇总牌带「被折起来那堆里最紧急的状态色」。这条纯属观感/语义：
   * 改回去不报错，只会让「折叠后有人在等你」被一枚灰数字藏掉。
   * 三处渲染（展开牌尾 / 折叠窄板 / 折叠圆点）都要挂 data-state。
   */
  it("+N 汇总牌带最紧急状态色", () => {
    const badges = lampSource.match(/className="(?:sign-more|lamp-dot-more)"/g) ?? [];
    const withState = lampSource.match(/data-state=\{hiddenWorst\}/g) ?? [];
    expect(badges.length).toBeGreaterThanOrEqual(3);
    expect(withState.length).toBeGreaterThanOrEqual(3);
    // 圆点靠 --state 取色，折叠圆那一枚则靠描边；两种上色方式都在
    expect(lampCss).toContain(".sign-more-dot");
    expect(lampCss).toContain("background: var(--state");
    expect(lampCss).toContain("border-color: var(--state");
  });

  /**
   * 折叠 `name` 档里名字解析成空串时（沉默会话不再带 cwd/agent），必须回退到状态词。
   * 否则那一行只剩左边一颗灯珠、右边空一大截 —— 折叠板按最宽行定宽、其余行拉伸，
   * 这是纯观感问题，不会报错。钉住「回退存在」且不走居中（居中会让中间行灯珠错位）。
   */
  it("折叠 name 档空名字回退状态词，不靠居中", () => {
    // labelOf 的结果要 trim 后才判空，避免一串空格也算「有名字」
    expect(lampSource).toContain("labelOf(group, settings.group_meta, labelPref).trim()");
    expect(lampSource).toMatch(
      /\.trim\(\)\s*\|\|\s*signalLabel\(lang, group\.aggregate\)/,
    );
    // 不许把空行改成 justify-content:center —— 板内其余行的灯珠是左对齐的，
    // 只有空行居中会让那颗灯珠和上下行错开，比留白更显眼
    expect(lampCss).not.toContain(".fold-row[data-empty]");
    expect(lampCss).not.toMatch(/\.fold-row[^{]*\{[^}]*justify-content:\s*center/);
  });

  /**
   * 展开牌的名字被省略号截断后，hover 还能读到全名。
   *
   * 牌宽固定 `size × 7`，同一行还要给状态词让位 —— 会话标题（「修留言板分组和
   * 设置页搜索」这种）几乎一定会被吃掉。折叠行早就用原生 `title` 兜了同一件事
   * （上面 `.fold-row` 的 `title={foldText}`），展开牌当时漏了。改回不带 title
   * 不报错，只会让「牌名用会话标题」变成「牌名用标题的前五个字」。
   */
  it("展开牌的名字带悬停全名", () => {
    expect(lampSource).toContain("const signLabel = labelOf(");
    expect(lampSource).toContain("title={signLabel || undefined}");
  });
});

/**
 * 展示模式最容易走回头路的地方：为了「显得像信号灯」把 `--size` 抬大，或顺手
 * 把收件箱详情 / 审批气泡搬上大屏。两者都不会报错 —— 前者只会得到一块比例崩掉
 * 的桌面小牌，后者会让会议投屏直接泄密 —— 所以用源文本钉住。
 */
describe("展示模式大屏版式", () => {
  it("另起一套版式，不复用灯牌的 --size 几何", () => {
    expect(stageCss).toContain('html[data-window="stage"]');
    expect(stageCss).toContain(".stage-card-state");
    expect(stageCss).toContain("var(--state");
    expect(stageCss).toContain("--stage-line");
    expect(stageCss).not.toContain("var(--size");
    expect(stageCss).not.toContain("box-shadow");
    expect(stageCss).not.toContain("linear-gradient");
  });

  it("默认档只画灯牌本来就有的语义，摘要复用既有纯函数", () => {
    expect(stageSource).toContain("buildInbox(");
    expect(stageSource).toContain("buildAwaySummary(");
    expect(stageSource).toContain("signalLabel(");
    // 审批与它那套详情永远不上大屏 —— 这条不是「默认关」，是「没有这条路」
    expect(stageSource).not.toContain("ApprovalBubble");
    expect(stageSource).not.toContain("set_stage(true)");
  });

  /**
   * 消息那一行是**脱敏边界**，不是排版选择：`group.message` 多半是命令或文件名，
   * 投屏时整间会议室都看得见。所以它必须被 `stage_detail` 挡在默认档之外 ——
   * 写成无条件渲染不会报错，只会在下一次会议上泄露一次。
   *
   * 同一条防线也管会话明细：它同样只允许在 `sessions` 那一档出现。
   */
  it("消息与会话明细都由 stage_detail 挡着，默认档一个字都不多", () => {
    // 取消息本身没问题，取完必须挂在开关后面
    expect(stageSource).toContain("settings.stage_detail !== \"state\"");
    expect(stageSource).toContain("settings.stage_detail === \"sessions\"");
    // 两处渲染都必须在 `&&` 的保护里，不能出现裸的 `card.message` 渲染
    expect(stageSource).toMatch(/settings\.stage_detail !== "state" && card\.message/);
    expect(stageSource).toMatch(/settings\.stage_detail === "sessions" && card\.sessions\.length/);
    // 会话明细最多三行 + `+N`：上限在源码里也得看得见，别只在 CSS 里靠裁切
    expect(stageSource).toContain("SESSION_ROWS");
  });

  /**
   * 这一屏的灵魂是那盏灯。第一版只画了「组名 + 状态词 + 时长」，看起来像一块
   * 状态表 —— 灯珠缺席没有任何报错，只是「不像信号灯了」。所以从**三个入口**
   * 钉住它：颜色 / 节奏来自 `lampVars`、形状来自 `resolveShapes`、CSS 里六档
   * 形状与逐状态节奏都在。
   */
  it("灯珠在场，且和桌面上的灯同源", () => {
    expect(stageSource).toContain("lampVars(settings)");
    expect(stageSource).toContain("resolveShapes(settings)");
    expect(stageSource).toContain('className="stage-dot"');
    // 标题旁那颗总览灯（整屏 aggregate）—— 它是「远处先看是红是绿」的唯一入口
    expect(stageSource).toContain("stage-head-dot");
    // 六档形状一个都不能少 —— 少一档就是「用户在外观里选了菱形，大屏却是圆的」
    for (const shape of ["rounded", "square", "diamond", "capsule", "ring"]) {
      expect(stageCss).toContain(`.stage-dot[data-shape="${shape}"]`);
    }
    // 节奏按状态分档，且出错那档必须是硬闪（与灯珠同一个判据）
    expect(stageCss).toContain("var(--anim-error");
    expect(stageCss).toContain("steps(2, end)");
    // 错相只给「在干活」两种
    expect(stageCss).toContain("--rhythm-delay");
    // 整屏闪烁比桌面上更容易让人不适，减少动态效果必须也管到这里
    expect(stageCss).toContain("prefers-reduced-motion");
    // 灯牌上那条 `transition: background-color` 不能抄过来：首帧会读到过渡起点，
    // 灯珠先画成空心圈（第一版截图就是这样）
    expect(stageCss).not.toContain("transition: background-color");
  });

  it("进入 / 退出展示模式的所有入口都汇到同一个 Rust 命令", () => {
    expect(stageSource).toContain("setStage(false)");
    // 系统 → 通用 与 演示页 各有一颗，文案都跟着真值走（托盘 / ⌥⌘P 也能改）
    expect(settingsPanelSource).toContain("setStage(!toggles.stage)");
    // 演示页那颗必须在舞台**之后**：这一页的主角是上面那段剧本，入口是一条
    // 「看完演的去看真的」的出口；搬到页头就会先问「要不要全屏」。删掉它不会
    // 报错，只是刚看完演示的人无处可去。
    expect(settingsPanelSource).toMatch(
      /case "demo":[\s\S]*?<DemoStage compact \/>[\s\S]*?setStage\(!toggles\.stage\)/,
    );
  });

  /**
   * 列数必须由组数算（`lib/stageGrid.ts`），不能交回 CSS 的 `auto-fit`：它只认
   * 「一格至少多宽」，5 组会排成 4 + 1、9 组排成 4 + 4 + 1 —— 最后一行永远填不满，
   * 而且不会有任何报错。
   */
  it("列数由组数决定，不靠 auto-fit", () => {
    expect(stageCss).toContain("--stage-cols");
    // 注释里可以提「不用 auto-fit」，实际规则不能手滑写回去
    expect(stageCss).not.toContain("repeat(auto-fit");
    // 列数按**截断后**还画得下的那批算，不是按总组数 —— 否则被截掉的那几组
    // 仍然参与分列，最后一行会空出几格，而屏幕上只看得出「右边缺一块」。
    expect(stageSource).toContain("stageColumns(shown.length)");
  });
});

/**
 * 牌底：浅色一族是**翻转正负片**的底色（0.6.13 从一档扩到四档）。
 *
 * 深色四档只换 `--sign-rgb`，字色与叠色都不用动；浅色四档把牌底变浅之后，字色、
 * 分隔线、以及「比牌底亮一点点」画出来的那些小块（`+N` 角标、审批按钮、玻璃高光）
 * 必须一起翻成深色。**漏掉任何一处都不会报错**，只会在浅底上得到一片看不见的元素。
 *
 * 四档共用**同一组**翻片变量、只各自覆盖基色，是为了「以后调深一点」时不会漏掉
 * 其中一档 —— 所以这里不逐一核对四份副本（它们本来就不该有四份）。
 */
describe("牌底：浅色一族是一块反过来的牌", () => {
  // 从枚举本身取档位，而不是在测试里再抄一份 —— 以后加档时，
  // 「忘了写 CSS」会在这里失败，而不是等用户点了没反应。
  const union = /export type SignTint =([^;]+);/.exec(settingsSource)?.[1] ?? "";
  const tints = [...union.matchAll(/"([a-z]+)"/g)].map((match) => match[1]);
  const dark = ["black", "warm", "slate"]; // graphite 是根上的默认值，不写规则
  const light = ["paper", "ivory", "frost", "mist"];

  const blockOf = (selector: string): string =>
    new RegExp(`${selector.replace(/[.*+?^${}()|[\]\\]/g, "\\$&")}\\s*\\{([^}]*)\\}`).exec(
      lampCss,
    )?.[1] ?? "";

  /** 去掉注释之后的所有规则：注释会被 `[^{}]+` 一起吃进选择器里。 */
  const rules = [
    ...lampCss.replace(/\/\*[\s\S]*?\*\//g, "").matchAll(/([^{}]+)\{([^}]*)\}/g),
  ].map((match) => ({ selector: match[1].trim(), body: match[2] }));

  /** 某一条规则的规则体。按选择器**全等**取 —— 否则「浅色共用组」那条
   *  （选择器列表里也有 paper / mist）会被误当成单档自己的规则。 */
  const ownBlockOf = (selector: string): string =>
    rules.find((rule) => rule.selector === selector)?.body ?? "";

  /** 那条「多个浅色档共用」的规则：选择器里同时出现纸白与雾灰。 */
  const lightFamily =
    rules.find(
      (rule) =>
        rule.selector.includes('data-sign-tint="paper"') &&
        rule.selector.includes('data-sign-tint="mist"'),
    ) ?? { selector: "", body: "" };

  it("枚举里的每一档都有样式（graphite 就是根上的默认值）", () => {
    expect(tints).toEqual(expect.arrayContaining(light));
    for (const tint of tints) {
      if (tint === "graphite") continue;
      expect(lampCss, `缺少 .lamp-root[data-sign-tint="${tint}"]`).toContain(
        `[data-sign-tint="${tint}"]`,
      );
    }
  });

  it("四档浅底共用一组「翻片」变量（字色 / 分隔线 / 叠色方向 / 危险色）", () => {
    expect(lightFamily.body, "找不到浅色一族共用的那条规则").not.toBe("");
    for (const tint of light) {
      expect(lightFamily.selector, `${tint} 没进共用组`).toContain(
        `[data-sign-tint="${tint}"]`,
      );
    }
    // 深色档不能被拉进这一组：它们要的是白字、白线、加白叠色
    for (const tint of dark) {
      expect(lightFamily.selector, `${tint} 是深色档，不该进浅色组`).not.toContain(
        `[data-sign-tint="${tint}"]`,
      );
    }
    expect(lightFamily.body).toContain("--sign-fg: #141416");
    // 次要文字：白底上沿用深色牌那套 #c2c2cb 只有 1.4:1。四档共用 #2e2e34，
    // 是因为最深的雾灰把 #33333a 拖到 4.4:1，差一点点不到 AA。
    expect(lightFamily.body).toContain("--sign-muted: #2e2e34");
    // 分隔线必须是「加黑」：白底上 14% 白线等于没画
    expect(lightFamily.body).toContain("--sign-line: rgba(0, 0, 0, 0.12)");
    // 叠色方向：这是整块牌能不能读的那一条
    expect(lightFamily.body).toContain("--sign-ink-rgb: 0, 0, 0");
    expect(lightFamily.body).toContain("--sign-danger: #b3261e");
  });

  it("每一档浅底只覆盖基色，不另抄一份翻片变量", () => {
    for (const tint of light) {
      const own = ownBlockOf(`.lamp-root[data-sign-tint="${tint}"]`);
      expect(own, `找不到 ${tint} 自己的基色规则`).toContain("--sign-rgb:");
      // 复制第二份字色 = 以后调深时漏掉其中一档；漏掉不会报错，只会那一档读不清
      expect(own, `${tint} 又抄了一份翻片变量`).not.toContain("--sign-fg");
      expect(own, `${tint} 又抄了一份翻片变量`).not.toContain("--sign-ink-rgb");
    }
  });

  it("牌内的叠色只走 --sign-ink-rgb，不写死白色", () => {
    for (const needle of [
      "rgba(var(--sign-ink-rgb), 0.14)", // 审批的「允许」（主操作实底）
      "rgba(var(--sign-ink-rgb), 0.045)", // calm 那一层薄雾
      "rgba(var(--sign-ink-rgb), 0.1)", // `+N` 角标 / 按钮悬停
      "--sign-border-c: rgba(var(--sign-ink-rgb), 0.32)", // 强描边
    ]) {
      expect(lampCss, `牌内叠色又写回白色了：${needle}`).toContain(needle);
    }

    // 审批气泡整块都跟着牌底：外框底色 + 按钮 + 危险文案，漏一块就是浅底白字。
    // 底色在**外框**（`.approvals`）上，不在单条 `.approval` 上 —— 多条共用一条框
    expect(blockOf(".approvals")).toContain("rgba(var(--sign-rgb, 28, 28, 32), 0.97)");
    expect(blockOf(".approval")).not.toContain("rgba(var(--sign-rgb, 28, 28, 32), 0.97)");
    expect(blockOf(".approval-btn")).not.toContain("255, 255, 255");
    expect(blockOf(".approval-danger")).toContain("var(--sign-danger)");
  });

  it("圆环菜单不跟着翻白：它就地把自己重置成深色表面", () => {
    const menu = blockOf(".lamp-menu");
    expect(menu).toContain("--sign-fg: #ececef");
    expect(menu).toContain("--sign-ink-rgb: 255, 255, 255");
    expect(menu).toContain("--sign-line: rgba(255, 255, 255, 0.14)");
    expect(menu).toContain("--sign-danger: #ff9a9a");
  });
});

/**
 * 闪烁波形：0.6.13 的三档只换灯珠的 `animation-name`。
 *
 * 这几条盯的是两种静默失效：
 *
 * 1. **枚举里加了档、CSS 没写**：用户在下拉里选了，灯一动不动 —— 没有任何报错，
 *    和「牌底少一档」是同一类问题（档位从联合类型取，见上一组测试）。
 * 2. **写成 `animation:` 简写**：逐状态的时长、缓动、循环次数，以及
 *    `.dot[data-state]` 上那条 `animation-delay: var(--rhythm-delay)`，会被一起
 *    重置成初值。表现只是「我设的 300ms 没生效」「节奏滑杆拖了没反应」，而
 *    看起来完全不像 CSS 的问题。所以这里明确禁止简写。
 */
describe("闪烁波形：只换名字，不换节奏", () => {
  // 和牌底那条一样，从联合类型反查档位，不在测试里再抄一份名单。
  const union = /export type Effect =([^;]+);/.exec(settingsSource)?.[1] ?? "";
  const effects = [...union.matchAll(/"([a-z]+)"/g)].map((match) => match[1]);
  const waveforms = ["double", "heartbeat", "strobe"];

  const blockOf = (selector: string): string =>
    new RegExp(`${selector.replace(/[.*+?^${}()|[\]\\]/g, "\\$&")}\\s*\\{([^}]*)\\}`).exec(
      lampCss,
    )?.[1] ?? "";

  it("联合类型里的每一档都有对应的规则（off 不画东西，不用有）", () => {
    expect(effects, "联合类型里找不到三档波形").toEqual(
      expect.arrayContaining(waveforms),
    );
    for (const effect of effects) {
      if (effect === "off") continue;
      expect(lampCss, `lamp.css 里找不到 [data-effect="${effect}"]`).toContain(
        `[data-effect="${effect}"]`,
      );
    }
  });

  it("每档都有自己的 keyframes", () => {
    for (const effect of waveforms) {
      expect(lampCss, `缺少 @keyframes effect-${effect}`).toContain(
        `@keyframes effect-${effect}`,
      );
    }
  });

  it("只覆盖 animation-name，不写简写（否则逐状态节奏被重置）", () => {
    for (const effect of waveforms) {
      const block = blockOf(`.lamp-root[data-effect="${effect}"] .dot`);
      expect(block, `找不到 .lamp-root[data-effect="${effect}"] .dot 的规则`).not.toBe("");
      expect(block, `${effect} 换了名字之外的东西`).toContain(
        `animation-name: effect-${effect}`,
      );
      // 「animation:」只出现在简写里 —— animation-name 里有连字符，不会误报。
      expect(block, `${effect} 用了 animation 简写`).not.toContain("animation:");
      // 这几档不该靠 !important 抢声明：减少动态效果那一节也是 !important，
      // 两张表都important 时只能靠源码顺序取胜，太脆。
      expect(block, `${effect} 不该用 !important`).not.toContain("!important");
    }
  });

  it("只有硬闪自带时间函数：双闪 / 心跳要把 error 的 steps 继承下来", () => {
    // error 的「硬」来自它自己那条 `steps(2, end)`。双闪 / 心跳不另写缓动，
    // 于是落在 error 上就是硬切的双闪 / 心跳 —— 和 permission 的平滑闪仍分得开。
    for (const effect of ["double", "heartbeat"]) {
      expect(
        blockOf(`.lamp-root[data-effect="${effect}"] .dot`),
        `${effect} 不该自己写时间函数`,
      ).not.toContain("animation-timing-function");
    }
    expect(blockOf('.lamp-root[data-effect="strobe"] .dot')).toContain(
      "animation-timing-function: steps(1, end)",
    );
  });
});

/**
 * 0.6.13 的展示模式：三套版式、两档字号、信息量三档、need 竖带、刚更新脉冲、
 * 活动条。
 *
 * 这一组的共同点是「加错了不报错」：版式写成没生效的规则，屏幕只是排得难看；
 * 脉冲写成 `infinite`，投屏会整片呼吸；脱敏档位没挡住，会议里多出一行命令。
 * 所以这里既从**联合类型反查**（加档忘写 CSS 会失败），也从**源码结构**
 * 钉住那几处开关。
 */
describe("展示模式：版式、尺度与信息量", () => {
  const unionOf = (name: string): string[] => {
    const body =
      new RegExp(`export type ${name} =([^;]+);`).exec(settingsSource)?.[1] ?? "";
    return [...body.matchAll(/"([a-z]+)"/g)].map((match) => match[1]);
  };

  it("版式三档各有一套几何，auto 只是解析结果不单独占一条规则", () => {
    for (const layout of ["grid", "hero", "list"]) {
      expect(stageCss, `缺少 [data-layout="${layout}"]`).toContain(
        `[data-layout="${layout}"]`,
      );
    }
    const layouts = unionOf("StageLayout");
    expect(layouts, "StageLayout 联合类型里找不到三档").toEqual(
      expect.arrayContaining(["grid", "hero", "list"]),
    );
    // `auto` 必须由 stageGrid 解析，不能留给 CSS —— 那就成了「按视口猜」，
    // 而判据是组数（见 stageGrid.ts 的注释）。
    expect(stageSource).toContain("resolveStageLayout(");
    expect(stageCss, "auto 不该有自己的 CSS 档").not.toContain('[data-layout="auto"]');
  });

  it("远距只是一条字号系数，不动窗口几何", () => {
    expect(stageCss).toContain('[data-scale="far"]');
    expect(stageCss).toContain("--stage-scale-base: 1.35");
    // 系数在卡片上取乘积：单列版式自带的那一档要能叠上去
    expect(stageCss).toContain("calc(var(--stage-scale-base, 1) * var(--stage-scale-layout, 1))");
    // 窗口尺寸是 Rust 的一处真值：前端不许自己改
    expect(stageSource).not.toContain("setSize");
    expect(stageSource).not.toContain("PhysicalSize");
  });

  /**
   * 「需要你」的左边带用伪元素，不用 `border-left`。
   *
   * 加边框会把内容整体右移几像素，同一列的灯珠和别的行错开 —— 远处看得出来
   * 不对、却说不出哪里不对，是典型的那种「不报错的观感 bug」。
   */
  it("need 竖带是伪元素，不用 border-left 挤内容", () => {
    expect(stageCss).toMatch(/\.stage-card\[data-need\]::before\s*\{/);
    expect(stageSource).toContain('data-need={card.need ? "" : undefined}');
    // 判据和收件箱同一份，不在这里另写一遍 permission/attention/error
    expect(stageSource).toContain("NEED_STATES");
  });

  /**
   * 脉冲必须是一次性的。`infinite` 会让十几张卡一起呼吸 —— 会议室里最烦的
   * 就是这种「明明没有新事，屏幕却一直在动」。
   */
  it("刚更新的脉冲只播一次，并服从减少动态效果", () => {
    const fresh = /\.stage-dot\[data-fresh\]::after\s*\{[^}]*\}/.exec(stageCss)?.[0] ?? "";
    expect(fresh, "找不到刚更新脉冲的规则").not.toBe("");
    expect(fresh).toContain("animation: stage-fresh");
    expect(fresh, "脉冲不能循环").not.toContain("infinite");
    expect(fresh).toContain("1 both");
    // 减少动态效果那一节要一并停掉它（它同样是一次动画）
    expect(stageCss).toMatch(
      /@media \(prefers-reduced-motion: reduce\)[\s\S]*?\[data-fresh\]::after[\s\S]*?animation: none !important/,
    );
    // 20 秒窗口写在源码里，且不依赖事件流水（用组自己的 since_ms 判）
    expect(stageSource).toContain("FRESH_MS");
    expect(stageSource).toContain("now - card.sinceMs < FRESH_MS");
  });

  it("活动条只在开关打开时出现，且分桶不读当前时钟", () => {
    expect(stageSource).toContain("settings.stage_activity &&");
    // 分桶是纯函数、依赖里只有事件与锚点 —— 跟着 useNow 每秒重算会让整条抖
    expect(stageSource).toMatch(/activityBuckets\(events, anchor\)/);
    expect(stageCss).toContain(".stage-bar");
    // 亮度是内联的 --v，且必须有一条固定淡底兜底（calc 在 alpha 里不认时
    // 整条会消失，而不是变暗）
    expect(stageCss).toMatch(/\.stage-bar\s*\{[^}]*background: rgba\(232, 232, 234, 0\.1\)/);
    expect(stageCss).toContain("var(--v, 0)");
  });

  it("超容量时底部说明还有几组没画", () => {
    expect(stageSource).toContain("clipToCapacity(");
    expect(stageSource).toContain("clip.hidden > 0");
    expect(stageSource).toContain("m.stage.moreGroups(clip.hidden)");
    expect(stageCss).toContain(".stage-more");
  });

  it("空态除了「没有组」，还说最近一次完成在哪", () => {
    expect(stageSource).toContain("snapshot.last_done_ms");
    expect(stageSource).toContain("m.stage.lastDone(");
    expect(stageCss).toContain(".stage-empty-last");
  });
});

/**
 * 0.6.15：两处入场动画从 `motion` 换成纯 CSS。
 *
 * 摘掉那个依赖省下的是**整个运行时**（bundle 763.9 → 634.7 KB，gzip 242.8 →
 * 200.4 KB），而它只干这两件事。所以真正要钉住的是「换完之后还动、还受
 * 减少动态效果管、还没把原来那条状态动画挤掉」。
 */
describe("入场动画：从 motion 换成 CSS", () => {
  it("灯珠入场只碰 transform，且由 @starting-style 触发", () => {
    const enter = /\.dot\[data-enter\]\s*\{[^}]*\}/.exec(lampCss)?.[0] ?? "";
    expect(enter, "找不到灯珠入场的过渡规则").not.toBe("");
    expect(enter).toContain("transition: transform");
    // **不能带 opacity**：那一条上压着状态动画、安静模式的 .15 和推迟的 filter，
    // 加 420ms 过渡会让悬停点亮 / 推进推迟全部慢半拍。
    expect(enter, "opacity 上已经有三样东西，别再来一条过渡").not.toContain("opacity");
    expect(lampCss).toContain("@starting-style");
    // 媒体查询必须圈住它：系统开了「减少动态效果」就不该有这一下
    expect(lampCss).toMatch(
      /@media \(prefers-reduced-motion: no-preference\)[\s\S]*?\.dot\[data-enter\]/,
    );
  });

  it("灯珠的逐状态 animation 一条都没被动过", () => {
    // 入场走的是 transition，不占 animation —— 所以十条 `var(--anim-x)` 必须原样
    // 还在。少了哪条，那个状态就不闪了（静默变哑）。
    for (const state of [
      "thinking",
      "working",
      "done",
      "attention",
      "permission",
      "error",
      "idle",
      "stale",
      "offline",
      "off",
    ]) {
      expect(lampCss, `${state} 的动画规则不见了`).toContain(
        `.dot[data-state="${state}"] {`,
      );
    }
    expect(lampCss).toContain("animation: var(--anim-permission, pulse 900ms");
  });

  it("圆环的依次弹出仍由一个数决定延迟", () => {
    expect(lampCss).toContain("@keyframes menu-core-in");
    expect(lampCss).toContain("@keyframes menu-item-in");
    // 第几项 → 晚多久，只有 --menu-i 一处真值（LampMenu 写在 slot 上，子元素继承）
    expect(lampCss).toContain("animation-delay: calc(50ms + var(--menu-i, 0) * 35ms)");
    expect(lampMenuSource).toContain('"--menu-i": index');
    // 定位与动画必须落在两个不同的元素上：scale 和 translate 抢同一个 transform
    // 会把菜单项全挤到中心（原来 motion 那条注释说的就是这件事）。
    expect(lampCss).toMatch(/\.lamp-menu-slot\s*\{[^}]*transform: translate/);
    expect(lampMenuSource).toContain('<span key={item.id} className="lamp-menu-slot"');
  });

  it("两个组件都不再引用 motion", () => {
    for (const [name, source] of [
      ["SignalLamp.tsx", lampSource],
      ["LampMenu.tsx", lampMenuSource],
    ] as const) {
      expect(source, `${name} 还在引 motion`).not.toContain("motion/react");
      expect(source, `${name} 还在用 motion 的标签`).not.toMatch(/<motion\./);
    }
    // 减少动态效果改由 CSS 判，组件里不该再留一份判断（两处真值会打架）
    expect(lampSource).not.toContain("useReducedMotion");
  });
});

/**
 * 灯上那格「信」（未读留言）。
 *
 * 这是灯上唯一不代表「组」的东西，风险有两条：一是它被画成「某个状态」
 * （形状 / 颜色 / 闪烁那套语言），二是它的几何和 Rust 那两处尺寸算岔 ——
 * 后者尤其难发现，因为被裁掉的是灯点后面那一格。
 */
describe("未读留言那一格", () => {
  it("折叠态的方格和一颗灯珠同大（和 Rust 的 badge 是两处真值）", () => {
    const cell = /\.lamp-mail-cell\s*\{[^}]*\}/.exec(lampCss)?.[0] ?? "";
    expect(cell, "找不到 .lamp-mail-cell").not.toBe("");
    expect(cell).toContain("width: var(--size)");
    expect(cell).toContain("height: var(--size)");
    // 圆角方块：**不是** 50%（那就是另一个灯珠），也不是 0（那就和状态形状撞）
    expect(cell).toContain("border-radius: calc(var(--size) * 0.18)");
  });

  it("它不上状态色、不闪，也不进形态切换那一下的闪", () => {
    // 组件里不许给它挂 data-state / data-shape（那两个一挂，颜色和形状就由
    // state.css 接管，读起来就是「某个组在等我」）
    const cellTag = /className="lamp-mail-cell"[^>]*/.exec(lampSource)?.[0] ?? "";
    expect(cellTag).not.toContain("data-state");
    expect(cellTag).not.toContain("data-shape");
    // 形态切换的那下闪（data-flash）不该带上它：来一条留言不是「形态变了」
    const flashRule = /\.lamp-root\[data-flash\][^{]*\{[^}]*\}/.exec(lampCss)?.[0] ?? "";
    expect(flashRule).not.toContain("lamp-mail-cell");
    expect(flashRule).not.toContain("sign-mail");
  });

  it("展开态那一行复用牌的高度，只是换掉左内边距对齐", () => {
    // 高宽由 `.sign` 提供（Rust `sign_height` 同一把尺），这一行只清按钮外观；
    // 写了自己的高度就又多出第三套尺寸。
    const rule = /\.sign-mail\s*\{[^}]*\}/.exec(lampCss)?.[0] ?? "";
    expect(rule, "找不到 .sign-mail").not.toBe("");
    expect(rule).not.toContain("height:");
    expect(rule).not.toContain("width:");
    // 按钮默认字号会盖掉 `.sign` 的 `calc(--size * 0.5)`
    expect(rule).not.toContain("font: inherit");
    expect(lampSource).toContain('className="sign sign-mail"');
  });

  it("点它走「打开留言页」这条命令，不顺手标已读", () => {
    expect(lampSource).toContain('invoke("open_inbox_tab", { tab: "messages" })');
    expect(lampSource).not.toContain("callme_mark_read");
  });
});

/**
 * 灯上那格「聊」（房间 @human 未读）。和「信」同样的三条纪律，外加一条
 * 「只对 @human 计未读」的判据必须在数据层和灯组件两边同源。
 */
describe("房间 @human 未读那一格", () => {
  it("折叠态方格与灯珠同大，是圆角方而不是灯珠", () => {
    const cell = /\.lamp-chat-cell\s*\{[^}]*\}/.exec(lampCss)?.[0] ?? "";
    expect(cell, "找不到 .lamp-chat-cell").not.toBe("");
    expect(cell).toContain("width: var(--size)");
    expect(cell).toContain("height: var(--size)");
    expect(cell).toContain("border-radius: calc(var(--size) * 0.18)");
  });

  it("它不上状态色、不挂 data-state / data-shape", () => {
    const cellTag = /className="lamp-chat-cell"[^>]*/.exec(lampSource)?.[0] ?? "";
    expect(cellTag).not.toBe("");
    expect(cellTag).not.toContain("data-state");
    expect(cellTag).not.toContain("data-shape");
  });

  it("展开态那一行复用牌的高度，不自己写宽高", () => {
    const rule = /\.sign-chat\s*\{[^}]*\}/.exec(lampCss)?.[0] ?? "";
    expect(rule, "找不到 .sign-chat").not.toBe("");
    expect(rule).not.toContain("height:");
    expect(rule).not.toContain("width:");
    expect(lampSource).toContain('className="sign sign-chat"');
  });

  it("点它打开聊天室页；灯只拿 mentionUnread 的结果", () => {
    expect(lampSource).toContain('requestSettingsTab("rooms")');
    expect(lampSource).toContain("chatUnread");
    const app = appSource;
    // 灯上的数只能来自 mentionUnread（只数 @human），不能是 unreadInRoom 之类的总数
    expect(app).toContain("mentionUnread(");
    expect(app).toContain("chatUnread={chatUnread}");
    // 设置页的聊天室页签和房间页走同一份状态、同一个 @human 未读判据
    expect(settingsPanelSource).toContain('case "rooms"');
    expect(settingsPanelSource).toContain("mentionUnread(");
    expect(settingsPanelSource).toContain("<ChatRooms");
  });

  it("内容比窗矮时 `.dense` 不把剩余高度摊到各行之间", () => {
    const rule = /\.settings \.dense\s*\{[^}]*\}/.exec(settingsCss)?.[0] ?? "";
    expect(rule, "找不到 .settings .dense").not.toBe("");
    // 多行 flex 默认 align-content: stretch；聊天室只有两间房时，页头 / 正文
    // 之间会被撑出上百像素空带。
    expect(rule).toContain("align-content: flex-start");
  });
});

/**
 * 留言页与聊天室的卡片（2026-12-15 用户反馈「可读性很差，换成卡片设计」）。
 *
 * 钉住的不是某一组像素，而是三条不能漂的纪律：**用 `--card` 而不是 `--hover`**
 * （`--muted` 在 `--card` 上过 AA，在 `--hover` 上亮色只有 4.43:1）、**1px 边线
 * + 8px 圆角 + 无阴影无渐变**、以及聊天消息有首字母头像这个锚点。
 */
describe("留言与聊天室的卡片", () => {
  const ruleOf = (css: string, selector: string) => {
    const escaped = selector.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
    return new RegExp(`${escaped}\\s*\\{[^}]*\\}`).exec(css)?.[0] ?? "";
  };

  it("两类条目都是扁平卡片：--card 底 + 1px 边 + 8px 圆角", () => {
    for (const selector of [".callme-msg", ".settings .chat-msg"]) {
      const card = ruleOf(settingsCss, selector);
      expect(card, `找不到 ${selector}`).not.toBe("");
      expect(card).toContain("background: var(--card)");
      expect(card).toContain("border: 1px solid var(--line)");
      expect(card).toContain("border-radius: 8px");
      expect(card).not.toContain("box-shadow");
      expect(card).not.toContain("gradient");
    }
  });

  it("聊天消息的首字母头像在样式和组件里都有", () => {
    const avatar = ruleOf(settingsCss, ".settings .chat-msg-avatar");
    expect(avatar).not.toBe("");
    expect(avatar).toContain("border-radius: 50%");
    expect(chatRoomsSource).toContain("chat-msg-avatar");
    expect(chatRoomsSource).toContain(
      "initialOf(authorLabel(message.author, r.selfName))",
    );
    expect(chatRoomsSource).toContain("toneClass(normalizeAuthor(message.author))");
  });

  it("房间项的 @human 未读是有文字的小行，不再是一个裸数字", () => {
    expect(chatRoomsSource).toContain("chat-room-mention");
    expect(chatRoomsSource).toContain("{r.unread(mentions)}");
    expect(settingsCss).toContain(".settings .chat-room-mention");
    expect(chatRoomsSource).not.toContain("chat-room-count");
  });

  it("身份色只在 CSS 里定义，组件只挂 who-N / 用 var(--who-*)", () => {
    for (const tone of [0, 1, 2, 3, 4, 5]) {
      expect(settingsCss).toContain(`.settings .who-${tone} {`);
      expect(settingsCss).toContain(`--who-fg: var(--who-${tone}-fg)`);
      expect(settingsCss).toContain(`--who-bg: var(--who-${tone}-bg)`);
    }
    expect(themeCss).toContain("--who-0-fg");
    expect(themeCss).toContain("--accent-soft");
    // 头像底色不硬编码色值
    const avatar = ruleOf(settingsCss, ".settings .chat-msg-avatar") ?? "";
    expect(avatar).toContain("background: var(--who-bg)");
    expect(avatar).toContain("color: var(--who-fg)");
    expect(avatar).not.toMatch(/#[0-9a-f]{3,6}/i);
  });

  it("房间列表有最新一句预览和 # 徽标，线程有日期分隔、成员头像", () => {
    expect(chatRoomsSource).toContain("chat-room-preview");
    expect(chatRoomsSource).toContain("latestByRoom");
    expect(chatRoomsSource).toContain("chat-room-badge");
    expect(chatRoomsSource).toContain("chat-thread-badge");
    expect(chatRoomsSource).toContain("chat-members");
    expect(chatRoomsSource).toContain("chat-day");
    expect(settingsCss).toContain(".settings .chat-room-preview");
    expect(settingsCss).toContain(".settings .chat-member");
  });

  it("留言卡片用来源头像、叠角未读点、展开箭头，筛选 chip 带同色圆点", () => {
    const source = callMeMessagesSource;
    expect(source).toContain("callme-msg-avatar");
    expect(source).toContain("callme-msg-unread-dot");
    expect(source).toContain("callme-msg-toggle");
    expect(source).toContain('name="chevron"');
    expect(source).toContain("chip-dot");
    expect(settingsCss).toContain(".callme-msg-unread-dot");
    expect(settingsCss).toContain(".callme-msg-toggle");
    expect(settingsCss).toContain(".chip-source");
  });
});

/**
 * 留言板的「信笺化」和设置页的「减字」都是**结构**上的改动，任何一条规则掉队
 * 都不会报错，只会在真机上退回成原来那种「一叠卡片 / 每项两行」。这里钉住
 * 四处最容易悄悄回退的地方。
 */
describe("留言板与设置页的减字改动", () => {
  it("留言条目是分隔线，不是卡片", () => {
    const rule = /\.inbox-msg-row\s*\{[^}]*\}/.exec(inboxCss)?.[0] ?? "";
    expect(rule, "找不到 .inbox-msg-row").not.toBe("");
    // 有底色 + 圆角就退回成「一叠卡片」了
    expect(rule).toContain("background: transparent");
    expect(rule).toContain("border-radius: 0");
    expect(rule).toContain("border-bottom: 1px solid");
  });

  it("未读是整条左边的竖线，且不占布局宽度", () => {
    const rule = /\.inbox-msg-row\[data-unread\]\s*\{[^}]*\}/.exec(inboxCss)?.[0] ?? "";
    expect(rule).toContain("box-shadow: inset 2px 0 0");
    // border-left 会真的占掉 2px，未读和已读的正文起点就不一样了
    expect(rule).not.toContain("border-left");
  });

  it("设置行是「标签 · 说明」一行，说明不再独占下一行", () => {
    const rule = /\.settings \.row-hint\s*\{[^}]*\}/.exec(settingsCss)?.[0] ?? "";
    expect(rule, "找不到 .settings .row-hint").not.toBe("");
    expect(rule).not.toContain("flex: 1 0 100%");
    // 顺序反了说明会被 space-between 推到控件右边去
    const start = settingsPanelSource.indexOf("function Row(");
    expect(start, "找不到 Row 组件").toBeGreaterThan(-1);
    const row = settingsPanelSource.slice(start, start + 2600);
    expect(row.indexOf("row-hint")).toBeLessThan(row.indexOf("RowLabel.Provider"));
    // 截断的那半句得能悬停读到（title 用去掉 `**` 的纯文本，别把星号带进提示里）
    expect(row).toContain("title={title ?? (hint ? plainRich(hint) : undefined)}");
  });

  it("密排只收窄控件，宽控件自己占整行", () => {
    const box = /\.settings \.dense\s*\{[^}]*\}/.exec(settingsCss)?.[0] ?? "";
    expect(box, "找不到 .settings .dense").not.toBe("");
    expect(box).toContain("flex-wrap: wrap");

    // 不是行的一律整行：少了它，节标题会被塞进半格
    const full = /\.settings \.dense > \*\s*\{[^}]*\}/.exec(settingsCss)?.[0] ?? "";
    expect(full).toContain("flex: 0 0 100%");
    // 100% 是内容宽：不带 border-box，带 padding / 边框的子项（.seg / .setup-prompt /
    // .steps）会多出那几像素，整页长出横向滚动条
    expect(full).toContain("box-sizing: border-box");

    // 并排只给「只有一枚开关」的行；落单时靠 flex-grow 撑满，不留半格空洞
    const narrow =
      /\.settings \.dense > \.row:has\(\.switch\):not\(:has\([^)]*\)\)\s*\{[^}]*\}/.exec(
        settingsCss,
      )?.[0] ?? "";
    expect(narrow, "找不到窄控件的并排规则").not.toBe("");
    expect(narrow).toContain("flex: 1 1 300px");
    // 分段按钮 / chip 排 / 滑块 / 下拉必须留在整行
    expect(narrow).toContain(".seg");
    expect(narrow).toContain(".chips");
    expect(narrow).toContain(".slider");
    expect(narrow).toContain(".select");
  });

  it("密排容器里不丢外边距合并的那 8px", () => {
    // flex 不合并外边距：标题的 8px 下边距 + 说明的 8px 上边距会变成 16px
    const fix = /\.settings \.dense > \.section-title \+ \.hint[^{]*\{[^}]*\}/.exec(
      settingsCss,
    )?.[0] ?? "";
    expect(fix, "找不到「标题 + 说明」的差价补偿").not.toBe("");
    expect(fix).toContain("margin-top: 0");
  });

  it("三层容器都挂了密排", () => {
    // 分页（没有子页的那些）、节、有子页的分页 —— 少一层就有整页回到单栏
    expect(settingsPanelSource).toContain('className="page dense"');
    expect(settingsPanelSource).toContain('className="section dense"');
    expect(settingsPageSource).toContain('className="local-panel dense"');
    // 栅格换成了 flex：栅格落单会留半格空洞
    expect(settingsCss).not.toContain('data-cols="2"');
  });

  it("筛掉的行和筛空的节都不占位", () => {
    const rule = /\.settings \.page \[data-filtered\],\s*\.settings \.page \[data-empty\]\s*\{[^}]*\}/.exec(
      settingsCss,
    )?.[0] ?? "";
    expect(rule, "找不到筛除规则").not.toBe("");
    expect(rule).toContain("display: none");
  });
});

/**
 * 审批气泡（0.6.16）两处改动都是「改错了不报错、只在真机上难看」的那种：
 *
 * - 字号从 `calc(var(--size) * …)` 换成固定 px。**换回任何一条都会在默认 22px
 *   的灯上缩成 9.7px 正文**，而单测、类型检查、构建全都不会有反应。
 * - 多条共用一个外框，底色和外框都从 `.approval` 挪到了 `.approvals`。少挪一条
 *   就是「第一条有底、第二条透明」，在深色桌面上根本看不出来。
 */
describe("审批气泡", () => {
  const blockOf = (selector: string): string =>
    new RegExp(`${selector.replace(/[.*+?^${}()|[\]\\]/g, "\\$&")}\\s*\\{([^}]*)\\}`).exec(
      lampCss,
    )?.[1] ?? "";

  it("字号固定，不跟灯珠直径缩放", () => {
    for (const selector of [".approval", ".approval-btn", ".approval-detail"]) {
      const rule = blockOf(selector);
      expect(rule, `找不到 ${selector}`).not.toBe("");
      // 灯珠直径 22 → 0.44 只有 9.7px；调大灯又会撑破 132 的固定高度
      expect(rule, `${selector} 的字号又乘 --size 了`).not.toContain("--size");
    }
    // 三档字号必须真的写出来，否则上面那条「不含 --size」可以靠「干脆不写字号」通过
    expect(blockOf(".approval-head")).toContain("font-size: 11px");
    expect(blockOf(".approval")).toContain("font-size: 12px");
    expect(blockOf(".approval-detail")).toContain("font-size: 11.5px");
  });

  it("多条共用一个外框，分隔线不占高度", () => {
    const outer = blockOf(".approvals");
    expect(outer).toContain("border-radius");
    expect(outer).toContain("overflow: hidden");
    // 单条不再自己长一圈卡片：否则接缝处是两条弧线对着，看着像没画完
    const one = blockOf(".approval");
    expect(one).not.toContain("border-radius");
    expect(one).not.toContain("border: 1px solid");
    // 用 border-top 会真的占 1px，N 条比 Rust 留的 N × 132 高 N 像素，末条被裁
    const divider = blockOf(".approval + .approval");
    expect(divider).toContain("box-shadow");
    expect(divider).not.toContain("border-top");
  });

  it("「允许」不借状态色，主次靠实底表达", () => {
    const allow = blockOf('.approval-btn[data-decision="allow"]');
    expect(allow, "找不到允许按钮").not.toBe("");
    expect(allow, "允许按钮又去借状态色了").not.toContain("var(--state)");
    expect(allow).toContain("background: rgba(var(--sign-ink-rgb), 0.14)");
    // 组件里也不能再挂 data-state：`state.css` 会把它解释成「这盏灯的状态」
    expect(approvalBubbleSource, "允许按钮又挂了 data-state").not.toContain(
      'data-state="working"',
    );
    // 「只剩拒绝」那条 flex-end 从来没生效过（按钮是 flex: 1），别再写回来
    expect(lampCss).not.toContain(".approval-warn + .approval-buttons");
  });

  /**
   * **卡片自己不定宽**：宽度永远是窗口给的（左右各贴 `--lamp-inset`，
   * `left/right` 一起写死）。哪天有人给它写一个 `width`，它就会和窗口宽度打架 ——
   * 要么被裁、要么在窗口里偏到一边。
   *
   * 折叠态的窗口可以为了卡片变宽（`config::APPROVAL_BUBBLE_W`），但那是 Rust 的
   * 事，而且必须带着补偿（见下一条）。CSS 这边只管「铺满窗口」。
   */
  it("气泡按窗口宽度折行，不自己定宽", () => {
    const outer = blockOf(".approvals");
    expect(outer).not.toBe("");
    expect(outer).toContain("left: var(--lamp-inset)");
    expect(outer).toContain("right: var(--lamp-inset)");
    expect(outer, "气泡自己定宽 = 和窗口宽度打架").not.toContain("width:");
    // 灯宽 182 时按钮区只有约 130px：10px 内边距会让「允许」刚好差 1px，
    // 那 1px 正好吃掉半个字。8px 是量出来的，不是随手改的。
    expect(blockOf(".approval-btn")).toContain("padding: 0 8px");
  });

  /**
   * **气泡里的按下不归灯管**（用户报的「长按允许，结果把灯折了」）。
   *
   * 危险命令那枚「允许」要按住 0.8 秒。`useDragOrClick` 是「按下记原点 → 松手
   * 判单击」，所以那 0.8 秒的按下早把原点记下了，一松手就同时折灯。按住期间
   * 鼠标挪一两像素也是常态 —— 只在 `click` 上拦根本来不及。
   *
   * 两端都要钉：属性没了拦不住，判据没了属性就是个摆设；而且判据必须在
   * `mousedown` 里、在记原点**之前**。
   */
  it("气泡是交互岛：按住它不拖窗口，也不算点灯", () => {
    expect(approvalBubbleSource, "气泡根上没挂 data-lamp-island").toContain(
      "data-lamp-island",
    );
    expect(lampSource, "找不到交互岛的选择器").toContain(
      'ISLAND_SELECTOR = "[data-lamp-island]"',
    );
    const start = lampSource.indexOf("function useDragOrClick");
    expect(start).toBeGreaterThan(-1);
    const drag = lampSource.slice(start);
    const down = drag.slice(drag.indexOf("onMouseDown"), drag.indexOf("onMouseMove"));
    expect(down, "onMouseDown 里没判交互岛").toContain("inIsland(event.target)");
    // 顺序：先判岛、再记原点。反过来的话原点已经记下了，后面拦不住。
    expect(down.indexOf("inIsland")).toBeLessThan(down.indexOf("origin.current ="));
  });

  /**
   * **窗口为卡片让开多少，内容就补回多少**（0.6.16 的第三次调整）。
   *
   * 折叠态窗口只有「折叠格宽 + 留白」，卡片被挤成一条（用户：「审批卡片有点小」）。
   * 于是窗口可以为卡片加宽，但牌子在 `.lamp-root` 里是居中的 —— 一加宽就横移半个
   * 差值，正是上一轮报的「灯会跑」。补偿就是这条 `padding-left`：
   *
   *     内容中线 = 窗口中线 + (左内边距 − 右内边距) / 2 = 窗口中线 + shift
   *
   * Rust 把「窗口让出去多少」写进 `documentElement` 的 `--bubble-shift`
   * （`lib.rs::set_bubble_shift`），这里读它。三件事都不能改：**只动左内边距**
   * （改右边会把气泡的右边界一起缩）、**系数是 2**（差别是两倍关系）、**缺省 0px**
   * （没有气泡时它整个不存在）。
   */
  it("窗口为卡片让位时，内容反向补回同样的距离", () => {
    const rule = blockOf(".lamp-root[data-approvals]");
    expect(rule, "找不到让位补偿那条规则").not.toBe("");
    expect(rule).toContain("padding-left: calc(var(--lamp-inset) + 2 * var(--bubble-shift, 0px))");
    // 用简写会把上面那条 `padding-bottom`（气泡占的高度）一起盖掉
    expect(rule).not.toMatch(/(^|\s)padding:/);
    // 变量由 Rust 写在内联样式上；这里不能自己也给它一个值，否则两边打架
    expect(lampCss).not.toContain("--bubble-shift:");
  });

  it("等待时长右对齐，数字等宽", () => {
    const rule = blockOf(".approval-wait");
    expect(rule, "找不到 .approval-wait").not.toBe("");
    expect(rule).toContain("tabular-nums");
    // 组件里这个 span 必须挂上那个类，否则上面全是死规则
    expect(approvalBubbleSource).toContain('className="approval-wait"');
  });
});

/** 收件箱（托盘左键那块面板）也接入聊天室：第三个页签 + 复用同一套打开即已读。 */
describe("收件箱面板的聊天室页签", () => {
  it("面板有第三个页签，未读只挂 @human", () => {
    expect(inboxWindowSource).toContain('tab === "rooms"');
    expect(inboxWindowSource).toContain("<InboxRooms");
    expect(inboxWindowSource).toContain("mentionUnread(");
    expect(inboxWindowSource).toContain("{m.tabRooms}");
    expect(inboxWindowSource).toContain("roomsKeys");
  });

  it("设置页与面板共用线程 hook 和合并纯函数", () => {
    expect(chatRoomsSource).toContain("useRoomThread(");
    expect(inboxRoomsSource).toContain("useRoomThread(");
    expect(inboxRoomsSource).toContain("latestMessagesByRoom(");
    expect(inboxRoomsSource).toContain("mentionsInRoom(");
    // 面板的固定深色身份色不引用会随 data-theme 变的主题变量值
    expect(inboxCss).toContain(".inbox-window .who-0");
    expect(inboxCss).toContain(".inbox-room-row");
    expect(inboxCss).toContain(".inbox-chat-msg");
  });

  it("窗口藏起来时自动已读必须停住", () => {
    expect(useRoomThreadSource).toContain("useVisible()");
    expect(useRoomThreadSource).toContain("if (!selected || !visible) return;");
  });
});

/**
 * 聊天室线程像聊天软件那样滚（2026-12-15）：点开落到底、离开底部来新消息给
 * 「N 条新消息 ↓」、滚到顶补更早一页。这些行为靠「滚动 hook + 内部滚动容器
 * + 分页契约」三处同时成立，任何一处掉队都不会报错，只会退回「整页滚、点进去
 * 还得自己往下拉」的旧样子，所以在这里钉住它们。
 */
describe("聊天室线程滚动与历史分页", () => {
  const ruleOf = (css: string, selector: string) => {
    const escaped = selector.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
    return new RegExp(`${escaped}\\s*\\{[^}]*\\}`).exec(css)?.[0] ?? "";
  };

  it("两个入口共用同一支滚动 hook，都接了加载更早与跳转最新", () => {
    expect(chatRoomsSource).toContain("useThreadScroll(");
    expect(inboxRoomsSource).toContain("useThreadScroll(");
    for (const source of [chatRoomsSource, inboxRoomsSource]) {
      expect(source).toContain("onLoadOlder: loadOlder");
      expect(source).toContain("pendingNew > 0");
      expect(source).toContain("jumpToLatest");
      expect(source).toContain("r.jumpNew(pendingNew)");
      expect(source).toContain("r.jumpLatest");
      expect(source).toContain("loadingOlder");
      expect(source).toContain("reachedOldest");
    }
    // 跳转按钮的类名与 CSS 必须成对，不然按钮会裸成一行文字
    expect(chatRoomsSource).toContain('className="chat-jump"');
    expect(inboxRoomsSource).toContain('className="inbox-chat-jump"');
  });

  it("滚动 hook 用统一的判据，且在补历史时把视口钉回原位", () => {
    expect(useThreadScrollSource).toContain("isNearBottom(");
    expect(useThreadScrollSource).toContain("isNearTop(");
    expect(useThreadScrollSource).toContain("scrollTopAfterPrepend(");
    expect(useThreadScrollSource).toContain("countMessagesAfter(");
    expect(useThreadScrollSource).toContain("setPendingNew");
    expect(useThreadScrollSource).toContain("scrollTop = scroller.scrollHeight");
    expect(useThreadScrollSource).toContain("prependRef");
    expect(useThreadScrollSource).toContain("askingRef");
    expect(chatScrollSource).toContain("THREAD_BOTTOM_SLACK");
    expect(chatScrollSource).toContain("THREAD_TOP_SLACK");
  });

  it("线程自己的容器滚，整页 / 整块面板不再替它滚", () => {
    expect(chatRoomsSource).toContain("chat-thread-scroll");
    expect(chatRoomsSource).toContain("chat-thread-note");
    expect(inboxRoomsSource).toContain("inbox-chat-scroll");
    expect(inboxRoomsSource).toContain("inbox-chat-note");

    const threadScroll = ruleOf(settingsCss, ".settings .chat-thread-scroll") ?? "";
    expect(threadScroll).toContain("overflow-y: auto");
    expect(threadScroll).toContain("min-height: 0");
    // 设置页 `.page` 默认整页滚；聊天室得换成受约束的竖列，高度才传得下去
    const pageScope = ruleOf(settingsCss, ".settings .page:has(> .chat-rooms-page)") ?? "";
    expect(pageScope).toContain("overflow: hidden");
    expect(settingsCss).toContain(".settings .chat-rooms-page");
    expect(settingsCss).toContain(".settings .chat-jump");
    expect(settingsCss).toContain("background: var(--fg)");

    const inboxScroll = ruleOf(inboxCss, ".inbox-chat-scroll") ?? "";
    expect(inboxScroll).toContain("overflow-y: auto");
    expect(inboxScroll).toContain("min-height: 0");
    expect(inboxCss).toContain(".inbox-chat {");
    expect(inboxCss).toContain(".inbox-chat-jump");
  });

  it("线程分页走 before 游标，界面命令资源有 has_older", () => {
    expect(chatRoomsSource).toContain("loadingOlder");
    expect(inboxRoomsSource).toContain("hasOlder");
    expect(useRoomThreadSource).toContain("loadOlder");
    expect(useRoomThreadSource).toContain("before:");
    expect(useRoomThreadSource).toContain("hasOlder");
  });
});

/**
 * 用户也能在界面里发言（2026-12-16）：设置页和收件箱的线程底部加同一个发言框，
 * 以固定作者 `you` 走服务端的 `POST /v1/chat/rooms/{room}/messages`。这两处
 * 掉一个，表现都是「设置页能发、面板不能发」或者「输入框在但消息不出现」。
 */
describe("聊天室以用户身份发言", () => {
  const ruleOf = (css: string, selector: string) => {
    const escaped = selector.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
    return new RegExp(`${escaped}\\s*\\{[^}]*\\}`).exec(css)?.[0] ?? "";
  };

  it("两个入口底部都有发言框，都回最新一条并替换成「你 / You」", () => {
    expect(chatRoomsSource).toContain("<ChatComposer");
    expect(chatRoomsSource).toContain('variant="settings"');
    expect(inboxRoomsSource).toContain("<ChatComposer");
    expect(inboxRoomsSource).toContain('variant="inbox"');
    for (const source of [chatRoomsSource, inboxRoomsSource]) {
      expect(source).toContain("onSend={sendMessage}");
      expect(source).toContain("onSent={jumpToLatest}");
      expect(source).toContain("authorLabel(");
      expect(source).toContain("r.selfName");
    }
    expect(chatComposerSource).toContain("r.composerPlaceholder");
    expect(chatComposerSource).toContain("r.composerHint");
    expect(chatComposerSource).toContain("r.sending");
    expect(chatComposerSource).toContain("event.nativeEvent.isComposing");
    expect(chatComposerSource).toContain("event.shiftKey");
    expect(chatComposerSource).toContain('setText("")');
    expect(useRoomThreadSource).toContain('invoke("rooms_send_message"');
    expect(useRoomThreadSource).toContain("sendMessage");
  });

  it("输入框与发送键在设置页和面板各有一整套样式", () => {
    for (const cls of [
      ".chat-thread-body",
      ".chat-composer",
      ".chat-composer-input",
      ".chat-composer-send",
    ]) {
      expect(settingsCss).toContain(`.settings ${cls}`);
    }
    for (const cls of [
      ".inbox-chat-body",
      ".inbox-chat-composer",
      ".inbox-chat-composer-input",
      ".inbox-chat-composer-send",
    ]) {
      expect(inboxCss).toContain(cls);
    }
    // 发言框自己不能撑着容器长高：输入框限高，剩余高度留给线程滚动区
    expect(ruleOf(settingsCss, ".settings .chat-composer") ?? "").toContain("flex: none");
    expect(ruleOf(inboxCss, ".inbox-chat-composer") ?? "").toContain("flex: none");
    expect(ruleOf(settingsCss, ".settings .chat-composer-input") ?? "").toContain(
      "max-height:",
    );
  });
});

/**
 * 托盘面板里 Call Me 服务器不可用时的出路（2026-12-15）：之前开启过本机服务的
 * 人直接给「启用」；从没启用过的人送去设置页的 Call Me 服务器子页。
 */
describe("面板空态的本机服务一键启用", () => {
  it("面板按之前是否配置过本机服务切换「启用」与配置跳转", () => {
    expect(inboxWindowSource).toContain("useCallMeLocal()");
    expect(inboxWindowSource).toContain("canEnableLocalServer(");
    expect(inboxWindowSource).toContain("localServerPort(");
    expect(inboxWindowSource).toContain('updateSettings(');
    expect(inboxWindowSource).toContain('invoke("callme_poll_now")');
    // 「去配置 / 检查服务器」落到 Call Me 页的服务器子页，不是停留在连接首页
    expect(inboxWindowSource).toContain('openSettings("callme", "server")');
    expect(inboxWindowSource).toContain('openSettings("callme", "links")');
    expect(inboxMessagesSource).toContain("InboxServerEmpty");
    expect(inboxMessagesSource).toContain("localOfflineEnable");
    expect(inboxRoomsSource).toContain("InboxServerEmpty");
    expect(inboxRoomsSource).toContain("localOfflineEnable");
  });
});

/**
 * 聊天室撤回自己的消息（2026-12-16）：设置页和收件箱都只对 `author === you`
 * 且还没撤回的消息露撤回按钮，确认后走同一条 `rooms_revoke_message`；正文位置
 * 换成灰色占位，回到已撤回状态不重新露按钮。
 */
describe("聊天室撤回自己的消息", () => {
  const ruleOf = (css: string, selector: string) => {
    const escaped = selector.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
    return new RegExp(`${escaped}\\s*\\{[^}]*\\}`).exec(css)?.[0] ?? "";
  };

  it("两个入口都只撤回自己的消息，确认后走同一命令并换成占位", () => {
    for (const source of [chatRoomsSource, inboxRoomsSource]) {
      expect(source).toContain("canRevoke(message)");
      expect(source).toContain("r.revokeConfirm");
      expect(source).toContain("revokeMessage(");
      expect(source).toContain("r.revoked");
      expect(source).toContain("revokingSeq === message.seq");
      expect(source).toContain("r.revoking");
      expect(source).toContain("data-revoked={message.revoked || undefined}");
      // 撤回后的那条不再露 @你 标签
      expect(source).toContain("!message.revoked && message.mentions_me");
    }
    expect(chatRoomsSource).toContain("chat-msg-revoke");
    expect(chatRoomsSource).toContain("chat-msg-revoked");
    expect(inboxRoomsSource).toContain("inbox-chat-revoke");
    expect(inboxRoomsSource).toContain("inbox-chat-revoked");
    expect(useRoomThreadSource).toContain('invoke("rooms_revoke_message"');
    expect(useRoomThreadSource).toContain("revoked: true");
    expect(useRoomThreadSource).toContain("mentions_me: false");
  });

  it("占位与撤回按钮在两套样式里都有定义，且不靠阴影渐变", () => {
    expect(settingsCss).toContain(".settings .chat-msg-revoke");
    expect(ruleOf(settingsCss, ".settings .chat-msg-revoked")).toContain("var(--muted)");
    // 面板里的撤回 / 复制 / 清空共用同一条按钮样式（选择器列表，不要求单独一条规则）
    const inboxRevoke = /\.inbox-chat-revoke(?=[\s,])[^{]*\{[^}]*\}/.exec(inboxCss)?.[0] ?? "";
    expect(inboxRevoke).toContain("font-size: 10px");
    expect(ruleOf(inboxCss, ".inbox-chat-revoked")).toContain("#86868f");
    for (const css of [settingsCss, inboxCss]) {
      expect(css).not.toMatch(/chat-(msg|chat)-revoke[^}]*box-shadow/);
    }
  });
});

/**
 * 滚动条与溢出：macOS 的滚动条是悬浮的，自定义成 6px 后不占内容宽度；设置页右栏
 * 曾经因此出现「竖滚动条压在贴右缘的按钮 / 文字上」，同时密排的 flex-basis: 100%
 * 把带 padding 的子项顶宽，长出横向滚动条。这里钉住三处修复，别让它们悄悄退回。
 */
describe("设置页滚动条不压内容、不横向滚", () => {
  it("右栏与左栏滚动区都禁横向滚，并给悬浮滚动条留出右边距", () => {
    // `.page` 有多条规则（滚动条配色、正文、降级动效），取那条带 overflow-y 的正文规则
    const page =
      [...settingsCss.matchAll(/\.settings \.page\s*\{[^}]*\}/g)]
        .map((m) => m[0])
        .find((rule) => rule.includes("overflow-y: auto")) ?? "";
    expect(page, "找不到 .settings .page 正文规则").not.toBe("");
    expect(page).toContain("overflow-x: hidden");
    expect(page).toContain("padding-right: 10px");
    expect(page).toContain("box-sizing: border-box");

    const rail = /\.settings \.rail-nav\s*\{[^}]*\}/.exec(settingsCss)?.[0] ?? "";
    expect(rail, "找不到 .settings .rail-nav").not.toBe("");
    expect(rail).toContain("overflow-x: hidden");
    expect(rail).toContain("padding: 3px 8px 3px 0");
  });

  it("聊天室两个内部滚动区同样不横向滚", () => {
    for (const cls of [".chat-room-list", ".chat-thread-scroll"]) {
      const rule = new RegExp(`\\.settings \\${cls}\\s*\\{[^}]*\\}`).exec(settingsCss)?.[0] ?? "";
      expect(rule, `找不到 ${cls}`).not.toBe("");
      expect(rule, cls).toContain("overflow-x: hidden");
    }
  });
});
