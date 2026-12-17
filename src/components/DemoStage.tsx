import { useEffect, useMemo, useRef, useState } from "react";
import { SignalLamp } from "./SignalLamp";
import { DemoPanel } from "./DemoPanel";
import { LampMenu, type MenuItemSpec } from "./LampMenu";
import {
  DEMO_CORNER_GROUP,
  DEMO_SCENARIOS,
  DEMO_STEPS,
  demoDeepLink,
  demoSnapshot,
  nextDemoStep,
  prevDemoStep,
  scenarioStart,
  scenarioSteps,
  stepScenario,
  type DemoGroupId,
  type DemoScenarioId,
} from "../lib/demo";
import { useLang, useMessages } from "../lib/i18n";
import { RichText } from "./RichText";
import { skins } from "../lib/presets";
import { demoPanelFrame } from "../lib/demoPanel";
import { lampVars } from "../lib/lampStyle";
import {
  DEFAULT_SIGN_LABEL_TEMPLATE,
  useSettings,
  type Settings,
} from "../lib/useSettings";

interface Props {
  /** 设置窗里那一页空间小，牌缩小一档；独立演示页用大一号。 */
  compact?: boolean;
}

/** 演示里所有动作都退化成空实现：两个 preview 开关已经保证它们不会被调到。 */
const NOOP = () => {};

/**
 * 一段会自己播的「产品说明」。
 *
 * 画面**直接复用 SignalLamp 的 preview 模式**，不是另抄一份牌的标记 —— 灯牌
 * 改了颜色、形状、节奏，这里跟着变，不会慢慢变成一份过时的说明书。
 * 交互全部关掉：这是给人看的，不是给人点的（点一下不该打开收件箱）。
 *
 * **按场景播，不是一条长剧本**：上面一排场景 chip，每个场景自己循环。想看
 * 「折叠成一颗灯」不用先等 20 秒别的步骤 —— 那正是这类演示最容易劝退人的地方。
 *
 * **三种舞台**：灯牌 / 只读收件箱面板 / 长按呼出的圆环菜单。后两个也是**产品里
 * 那个组件的本体**（各自带 preview 开关），不是另画一张示意图 —— 灯牌改了颜色、
 * 收件箱改了分段、圆环改了图标，演示都跟着变。
 */
export function DemoStage({ compact = false }: Props) {
  const m = useMessages();
  const lang = useLang();
  const settings = useSettings();
  const size = compact ? 22 : 30;
  // 深链是「停在这一帧」的工具：给 README 动图 / 视觉核对用，所以默认不播，
  // 点一下「播放」才往下走。没有深链时一切照旧，从第一场自动播。
  const deepLink = useRef(
    demoDeepLink(typeof window === "undefined" ? "" : window.location.search),
  ).current;
  // `step` 始终是 `DEMO_STEPS` 的全局下标，场景只是它的一段区间。
  const [step, setStep] = useState(deepLink ?? 0);
  const [playing, setPlaying] = useState(deepLink === null);

  // since_ms / lastDoneMs 都以挂载时刻为基准固定下来，牌上的「已持续」和
  // 「刚完成 · N 分钟前」由 SignalLamp 自己的钟往前走。这样 DemoStage 不必每秒
  // 重渲染一次（也就不会因为 groups 换了引用而反复触发跃迁判定）。
  const startedAt = useRef(Date.now()).current;

  const scenario = stepScenario(step);
  const start = scenarioStart(scenario);
  const steps = scenarioSteps(scenario);
  const offset = step - start;

  // 每一步一个定时器，暂停时自然不再排下一个。逐步而不是一条长 timeline，
  // 是为了「点上一/下一步」和「点进度条」能立刻对齐，不用处理剩余时间。
  useEffect(() => {
    if (!playing) return;
    const timer = window.setTimeout(
      () => setStep((current) => nextDemoStep(current)),
      DEMO_STEPS[step].durationMs,
    );
    return () => window.clearTimeout(timer);
  }, [playing, step]);

  const labels: Record<DemoGroupId, string> = m.demoGroup;
  // frame 里的 collapsed / quiet 由剧本给，不是用户设置 —— 演示要能展示
  // 「收起来」「安静」这两种真实存在的形态，而不只是跟着用户当前的设置走。
  const frame = useMemo(
    () => demoSnapshot(step, startedAt, labels),
    [step, startedAt, labels],
  );

  const demoSettings: Settings = useMemo(() => {
    // 整套皮肤那一步从 `skins()` 里按 id 取，剧本不复制那十一项 —— 皮肤改了，
    // 演示跟着变。放在对象**最后**展开，好压过下面那些「默认语义」的值。
    const skinApply = frame.skin
      ? skins(m).find((skin) => skin.id === frame.skin)?.apply
      : undefined;
    return {
      ...settings,
      collapsed: frame.collapsed,
      quiet: frame.quiet,
      shape: frame.shape ?? settings.shape,
      size,
      sign_opacity: 100,
      show: { name: true, state: true, age: true, message: true, dot: true },
      // 不继承用户的个性化：组名、隐藏的组、逐状态的颜色 / 形状覆盖。
      // 演示讲的是产品默认语义，不是「你把这盏灯调成了什么样」。
      // 字体和间距同理 —— 换过等宽 / 宽松间距的人，看演示时该看到默认那张牌。
      sign_font: "system",
      sign_gap: "standard",
      // 六个灯位：**「用光说话」那一场由剧本整份给**，别的场景跟随用户设置。
      // 每个槽自带画法 + 触发，所以剧本一步就能写清「上边出错才亮、下边常亮」。
      // 轮廓和动效跟着用户走（和 `shape` 一样是外观选择），皮肤那一步再覆盖。
      sign_lights: frame.lights ?? settings.sign_lights,
      sign_outline: settings.sign_outline,
      effect: settings.effect,
      // 带参数的三档触发共用这三个值，固定成默认档：演示不该被用户「时段
      // 22:00–06:00」之类带着跑。`state` 那一步由剧本给 `triggerState`。
      sign_trigger_state: frame.triggerState ?? "permission",
      sign_trigger_from: 9 * 60,
      sign_trigger_to: 18 * 60,
      // 标题也走默认：演示讲的是「新装好是什么样」，不该被用户自定义模板带跑。
      sign_label: "session",
      sign_label_template: DEFAULT_SIGN_LABEL_TEMPLATE,
      sign_light_scale: "normal",
      sign_light_alpha: "normal",
      sign_light_color: "state",
      // 角灯里 `pinned` / `muted` 两枚要靠这两个事实才亮。喂的是**组 id**，
      // 出处只有 `demo.ts::DEMO_CORNER_GROUP` 一处。
      group_meta: frame.pinned ? { [DEMO_CORNER_GROUP]: { order: 0 } } : {},
      muted_groups: frame.muted ? [DEMO_CORNER_GROUP] : [],
      hidden_groups: [],
      styles: {},
      lamp_layout: "single",
      ...(skinApply ?? {}),
    };
  }, [
    settings,
    m,
    compact,
    frame.collapsed,
    frame.quiet,
    frame.shape,
    frame.lights,
    frame.skin,
    frame.pinned,
    frame.muted,
    frame.triggerState,
  ]);

  /**
   * 圆环上的四项，和 `SignalLamp::menuOpen` 里那一份**同序、同图标、同文案键**：
   * 顺时针从上开始是收件箱 / 设置 / 暂停 / 退出。演示读的是同一份 `m`，
   * 真菜单改了名字，这里跟着变。
   */
  const menuItems: MenuItemSpec[] = useMemo(
    () => [
      { id: "inbox", icon: "▤", label: m.lampMenuInbox, onSelect: NOOP },
      { id: "settings", icon: "⚙", label: m.lampMenuSettings, onSelect: NOOP },
      {
        id: "pause",
        icon: frame.menuPaused ? "▶" : "‖",
        label: frame.menuPaused ? m.lampMenuResume : m.lampMenuPause,
        onSelect: NOOP,
      },
      { id: "quit", icon: "✕", label: m.lampMenuQuit, onSelect: NOOP, danger: true },
    ],
    [m, frame.menuPaused],
  );

  const info = m.demoStep[DEMO_STEPS[step].id];

  /** 切场景 / 逐步都保持「场景内循环」，这样首尾相接不会跳画面。 */
  const goTo = (index: number) => {
    setStep(index);
    setPlaying(false);
  };

  const pickScenario = (id: DemoScenarioId) => {
    setStep(scenarioStart(id));
    // 点场景 = 想看这一段，所以顺便恢复播放；暂停只用于「停在某一步看细节」。
    setPlaying(true);
  };

  return (
    <div className="demo" data-compact={compact || undefined}>
      <div className="demo-scenarios" role="tablist" aria-label={m.demoTitle}>
        {DEMO_SCENARIOS.map((item) => (
          <button
            key={item.id}
            type="button"
            role="tab"
            data-active={item.id === scenario}
            aria-selected={item.id === scenario}
            onClick={() => pickScenario(item.id)}
          >
            {m.demoScenario[item.id]}
          </button>
        ))}
      </div>

      <div className="demo-stage" data-stage={frame.stage}>
        {frame.stage === "panel" ? (
          // key 换帧重挂载：帧里给的初始页签 / 展开项每切一步都要重新生效。
          <DemoPanel
            key={DEMO_STEPS[step].id}
            frame={demoPanelFrame(frame.panel!, startedAt, m.demoPanel)}
            m={m}
            lang={lang}
            now={startedAt}
          />
        ) : frame.stage === "menu" ? (
          // `.lamp-root-menu` 那套 CSS 变量（--size / --sign-line / 状态色）本来是
          // 灯窗自己挂在根上的。这里没有灯窗，得把同一份 lampVars 补上，否则
          // 圆环会掉回默认字号、描边和颜色。
          <div
            className="lamp-root lamp-root-menu demo-menu-root"
            style={
              { "--size": `${size}px`, ...lampVars(demoSettings) } as React.CSSProperties
            }
            data-aggregate={frame.aggregate}
            data-effect={demoSettings.effect}
          >
            <LampMenu
              preview
              items={menuItems}
              aggregate={frame.aggregate}
              onClose={NOOP}
            />
          </div>
        ) : (
          <div className="demo-lamp">
            <SignalLamp
              preview
              previewPassThrough={frame.passThrough}
              aggregate={frame.aggregate}
              groups={frame.groups}
              settings={demoSettings}
              paused={false}
              lastDoneMs={frame.lastDoneMs}
            />
          </div>
        )}
        <span className="demo-badge">{m.demoNotReal}</span>
      </div>

      <div className="demo-caption" aria-live="polite">
        <div className="demo-caption-head">
          <span className="demo-step-no">
            {m.demoStepCount(offset + 1, steps.length)}
          </span>
          <h2>{info.title}</h2>
        </div>
        <p>
          <RichText text={info.body} />
        </p>
      </div>

      <div className="demo-controls">
        <div className="demo-progress" role="tablist" aria-label={m.demoTitle}>
          {steps.map((item, index) => (
            <button
              key={item.id}
              type="button"
              role="tab"
              className="demo-progress-seg"
              data-active={index === offset}
              data-done={index < offset}
              aria-selected={index === offset}
              aria-label={m.demoStepCount(index + 1, steps.length)}
              onClick={() => goTo(start + index)}
            />
          ))}
        </div>
        <div className="demo-buttons">
          <button
            type="button"
            className="btn"
            onClick={() => goTo(prevDemoStep(step))}
          >
            {m.demoPrev}
          </button>
          <button
            type="button"
            className="btn"
            onClick={() => setPlaying((value) => !value)}
          >
            {playing ? m.demoPause : m.demoPlay}
          </button>
          <button
            type="button"
            className="btn"
            onClick={() => goTo(nextDemoStep(step))}
          >
            {m.demoNext}
          </button>
          <button
            type="button"
            className="btn"
            onClick={() => {
              setStep(start);
              setPlaying(true);
            }}
          >
            {m.demoReplay}
          </button>
        </div>
      </div>
    </div>
  );
}
