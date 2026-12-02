import { describe, expect, it } from "vitest";
import {
  comparePinned,
  composeLabel,
  DEFAULT_LABEL_PREF,
  labelOf,
  labelParts,
  labelPrefOf,
  orderVisible,
  worstState,
} from "./lampSort";
import type { GroupView, SignalState } from "./types";
import type { GroupMeta } from "./useSettings";
import { DEFAULTS } from "./useSettings";

/** 造一个组。`state` 只用来占位 —— 这个文件测的是排序和显示名，不是聚合。 */
function group(name: string, defaultLabel: string | null = null): GroupView {
  return {
    name,
    default_label: defaultLabel,
    aggregate: "working",
    message: null,
    since_ms: 0,
    stale_progress: null,
    snooze_until_ms: 0,
    sessions: [],
  };
}

const names = (groups: GroupView[]) => groups.map((g) => g.name);

describe("comparePinned / orderVisible", () => {
  /**
   * 没置顶时**原样保序**。
   *
   * 这一条是整套里最要紧的：服务端给的顺序就是**紧急度**顺序（最要紧的在最前），
   * 而灯是拿来「瞥一眼」的 —— 打乱它等于把最重要的那块牌挪到看不见的地方。
   */
  it("keeps the server's urgency order when nothing is pinned", () => {
    const groups = [group("api"), group("web"), group("docs")];
    expect(names(orderVisible(groups, [], {}))).toEqual(["api", "web", "docs"]);
  });

  /**
   * 置顶的排到前面，按权重从小到大。
   *
   * 权重是「先钉的先看」由界面分配的 —— 所以数字小 = 更靠前。
   */
  it("moves pinned groups to the front, ordered by weight", () => {
    const groups = [group("api"), group("web"), group("docs")];
    const meta: Record<string, GroupMeta> = {
      docs: { order: 0 },
      web: { order: 1 },
    };
    expect(names(orderVisible(groups, [], meta))).toEqual(["docs", "web", "api"]);
  });

  /**
   * 置顶**只把置顶的拎到前面**，没置顶的仍然按紧急度排。
   *
   * 这是「pin 而不是自定义排序」的全部含义：不能让用户把顺序整个接管过来，
   * 否则一盏红灯可能被排在绿灯下面。
   */
  it("leaves the unpinned ones in urgency order after the pinned block", () => {
    const groups = [group("red"), group("amber"), group("green"), group("blue")];
    const meta: Record<string, GroupMeta> = { green: { order: 0 } };
    expect(names(orderVisible(groups, [], meta))).toEqual([
      "green",
      "red",
      "amber",
      "blue",
    ]);
  });

  /**
   * 权重相同的置顶组保持它们的原始相对顺序。
   *
   * 靠的是 `Array.prototype.sort` 的**稳定性**（ES2019 起规范保证）。Rust 那边用
   * `sort_by_key`，同样是稳定排序 —— 两边必须都是稳定的，否则同一份数据会算出
   * 不同的牌序，而窗口高度依赖「哪几块可见」。
   */
  it("keeps a stable order among pinned groups with equal weight", () => {
    const groups = [group("a"), group("b"), group("c")];
    const meta: Record<string, GroupMeta> = {
      a: { order: 5 },
      b: { order: 5 },
      c: { order: 5 },
    };
    expect(names(orderVisible(groups, [], meta))).toEqual(["a", "b", "c"]);
  });

  it("filters hidden groups out before ordering", () => {
    const groups = [group("api"), group("web"), group("docs")];
    expect(names(orderVisible(groups, ["web"], {}))).toEqual(["api", "docs"]);
    // 隐藏和置顶可以同时生效：先滤掉，再排
    expect(
      names(orderVisible(groups, ["api"], { docs: { order: 0 } })),
    ).toEqual(["docs", "web"]);
  });

  /**
   * `order` 缺失、`null`、以及整个条目缺失都读作「没置顶」。
   *
   * `null` 这一种是 Rust 侧 `Option<i16>` 序列化过来的形状 —— 漏掉它就等于
   * 「用户在界面上取消置顶之后，牌的顺序和 Rust 算的不一样」。
   */
  it("treats a missing or null order as not pinned", () => {
    const groups = [group("api"), group("web")];
    for (const meta of [
      {},
      { api: {} } as Record<string, GroupMeta>,
      { api: { order: null } } as Record<string, GroupMeta>,
    ]) {
      expect(names(orderVisible(groups, [], meta))).toEqual(["api", "web"]);
    }
  });

  /**
   * 比较器本身要是**自洽的**：`a` 对 `b` 与 `b` 对 `a` 必须相反。
   *
   * 写反一个分支（比如两个 `null` 判断都用同一个返回值）会让排序结果取决于
   * 引擎的实现细节 —— 那种 bug 在小数组上常常看不出来。
   */
  it("is antisymmetric", () => {
    const meta: Record<string, GroupMeta> = { a: { order: 1 }, b: { order: 2 } };
    const [a, b] = [group("a"), group("b")];
    expect(Math.sign(comparePinned(a, b, meta))).toBe(
      -Math.sign(comparePinned(b, a, meta)),
    );
    // 自己和自己比必须是 0
    expect(comparePinned(a, a, meta)).toBe(0);
    expect(comparePinned(group("z"), group("z"), {})).toBe(0);
  });
});

describe("labelOf", () => {
  it("falls back to the reporter's own group name", () => {
    expect(labelOf(group("build-1"), {})).toBe("build-1");
  });

  it("uses the display name when one is set", () => {
    expect(labelOf(group("build-1"), { "build-1": { name: "构建" } })).toBe("构建");
  });

  /**
   * `null` 和 `undefined` 都回落到原始组名。
   *
   * 设置面板存的就是 `null`（它把空输入规整成了 `null`，见 `setGroupName`），
   * Rust 那边是 `Option<String>` —— 所以这条是主路径，不是边角。
   */
  it("falls back when the display name is null or absent", () => {
    expect(labelOf(group("build-1"), { "build-1": { name: null } })).toBe("build-1");
    expect(labelOf(group("build-1"), { "build-1": {} })).toBe("build-1");
  });

  /**
   * 空串**不**回落到原始组名 —— 它会被原样透出去。
   *
   * 界面到不了这个状态（`setGroupName` 把空输入规整成了 `null`），所以只有手改
   * `config.json` 才会碰到。这里把它记下来，是为了让「显示名是空串时牌上会空一块」
   * 这件事有个明确的出处 —— 哪天想改成回落到原始名，改这里、这条会提醒你。
   */
  it("passes an empty display name through (reachable only by hand-editing the config)", () => {
    expect(labelOf(group("build-1"), { "build-1": { name: "" } })).toBe("");
  });

  /**
   * 服务端给的默认显示名排在原始组名**之前**。
   *
   * 这一级是为「按会话分组」加的：那种组的原始组名是个会话 id（多半是 UUID），
   * 一排牌全是 `9f3c1a2e-…` 等于没显示。Rust 算好「目录末段 · 智能体」传过来。
   */
  it("prefers the server's default label over the raw group name", () => {
    expect(labelOf(group("9f3c1a2e", "SignalHub · claude-code"), {})).toBe(
      "SignalHub · claude-code",
    );
  });

  /** 用户显式改的名字**压过**默认名 —— 那是明确的意图，不该被一个默认值盖掉。 */
  it("lets a user-set name beat the server's default label", () => {
    expect(
      labelOf(group("9f3c1a2e", "SignalHub · claude-code"), {
        "9f3c1a2e": { name: "重构" },
      }),
    ).toBe("重构");
  });

  /**
   * 隐藏按**原始组名**匹配，不按显示名。
   *
   * 这条是「显示名只是显示」那句注释的落点。哪天有人图省事把隐藏改成按显示名匹配，
   * 用户改一次名就会连带把隐藏规则改掉，而且不会有任何提示；按会话分组时更糟 ——
   * 那个默认名是服务端算的，用户根本没碰过它。
   */
  it("hides by the raw group name, never by the display label", () => {
    const g = group("9f3c1a2e", "SignalHub · claude-code");
    expect(orderVisible([g], ["9f3c1a2e"], {})).toHaveLength(0);
    expect(
      orderVisible([g], ["SignalHub · claude-code"], {}),
      "按显示名隐藏必须无效",
    ).toHaveLength(1);
  });
});

/** 按会话分组出来的组：组名 == 会话 id，`sessions[]` 里带着 agent / cwd。 */
function sessionGroup(
  id: string,
  agent: string | null,
  cwd: string | null,
  defaultLabel: string | null = "SignalHub · workbuddy",
  name: string | null = null,
): GroupView {
  return {
    ...group(id, defaultLabel),
    sessions: [
      {
        id,
        state: "working",
        agent,
        cwd,
        name,
        message: null,
        age_ms: 0,
        stale_progress: null,
      },
    ],
  };
}

describe("会话标题（默认不拼智能体名）", () => {
  const pref = labelPrefOf(DEFAULTS);
  const g = () => sessionGroup("0191f0aa", "workbuddy", "/Users/me/code/SignalHub");

  it("默认只显示会话 / 项目名", () => {
    expect(DEFAULT_LABEL_PREF.mode).toBe("session");
    expect(pref.mode).toBe("session");
    expect(labelOf(g(), {}, pref)).toBe("SignalHub");
    expect(composeLabel(g(), pref)).toBe("SignalHub");
  });

  it("旧观感仍可显式选回来", () => {
    expect(
      labelOf(g(), {}, { mode: "with_agent", template: "" }),
    ).toBe("SignalHub · workbuddy");
  });

  it("自定义模板按占位符拼，空占位符不留尾巴", () => {
    const custom = (template: string) =>
      composeLabel(g(), { mode: "custom", template });
    expect(custom("{session} · {agent}")).toBe("SignalHub · workbuddy");
    expect(custom("{agent}: {session}")).toBe("workbuddy: SignalHub");
    expect(custom("{group}")).toBe("0191f0aa");
    expect(custom("[{session}] · {agent}")).toBe("[SignalHub] · workbuddy");
    // agent 没上报时，模板里那段分隔符要被清掉
    const noAgent = sessionGroup("0191f0aa", null, "/Users/me/code/SignalHub");
    expect(composeLabel(noAgent, { mode: "custom", template: "{session} · {agent}" })).toBe(
      "SignalHub",
    );
    // 全空时回落，绝不显示一个孤零零的「·」
    expect(composeLabel(noAgent, { mode: "custom", template: "{agent}" })).toBe(
      "SignalHub",
    );
  });

  it("逐组改名仍然压过任何标题偏好", () => {
    expect(
      labelOf(g(), { "0191f0aa": { name: "重构" } }, { mode: "custom", template: "{agent}" }),
    ).toBe("重构");
  });

  it("只有智能体名、没有项目名时退回智能体名，而不是一串会话 id", () => {
    const onlyAgent = sessionGroup("0191f0aa", "workbuddy", null, "workbuddy");
    expect(labelParts(onlyAgent)).toEqual({
      session: null,
      agent: "workbuddy",
      group: "0191f0aa",
    });
    expect(composeLabel(onlyAgent, pref)).toBe("workbuddy");
  });

  it("显式组名 / 按目录分组的组没有零件，标题原样不动", () => {
    expect(labelParts(group("build-1", "构建"))).toBeNull();
    expect(labelOf(group("build-1", "构建"), {}, pref)).toBe("构建");
  });

  it("项目末段按路径分隔符取，与 Rust 的 project_name 一致", () => {
    expect(labelParts(sessionGroup("id", "ci", "C:\\work\\api\\"))?.session).toBe("api");
    expect(labelParts(sessionGroup("id", "ci", "/Users/me/code/SignalHub/"))?.session).toBe(
      "SignalHub",
    );
  });

  /**
   * 会话上报名（智能体里的会话标题）替代项目名那一格。
   *
   * 同一个目录开两个会话时，项目名完全一样 —— 只有标题能把它们分开，这正是
   * 「会话名不同步」的原始诉求。空白标题当作没报，别把牌画成一片空白。
   */
  it("会话标题压过项目名，空白标题回落项目名", () => {
    const named = sessionGroup(
      "0191f0aa",
      "workbuddy",
      "/Users/me/code/SignalHub",
      "SignalHub · workbuddy",
      "修登录",
    );
    expect(labelParts(named)).toEqual({
      session: "修登录",
      agent: "workbuddy",
      group: "0191f0aa",
    });
    expect(composeLabel(named, pref)).toBe("修登录");
    expect(composeLabel(named, { mode: "custom", template: "{session} · {agent}" })).toBe(
      "修登录 · workbuddy",
    );
    // with_agent 走 default_label，服务端已经把标题拼进去了，这里不该再动
    expect(composeLabel(named, { mode: "with_agent", template: "" })).toBe(
      "SignalHub · workbuddy",
    );

    const blank = sessionGroup("0191f0aa", "workbuddy", "/x/y", null, "   ");
    expect(labelParts(blank)?.session).toBe("y");
  });
});

describe("worstState（+N 汇总牌的状态色）", () => {
  /** 造一个指定聚合状态的组。 */
  function withState(state: SignalState): GroupView {
    return { ...group(state), aggregate: state };
  }

  /**
   * 优先级必须与 Rust `state.rs::Signal::priority` 逐值对齐 —— 被折起来的那堆里
   * 只要有一个在等人，`+N` 就得是红的，不能让旁边一个 idle 把它冲淡。
   */
  it("取最紧急的一个，不看数组顺序", () => {
    expect(worstState([])).toBe("offline");
    expect(worstState([withState("idle"), withState("working"), withState("permission")])).toBe(
      "permission",
    );
    // 顺序倒过来结果不变 —— 这条正是「不看数组位置」的证明
    expect(worstState([withState("permission"), withState("working"), withState("idle")])).toBe(
      "permission",
    );
  });

  it("关键档位的相对顺序与 Rust 一致", () => {
    // error(50) > permission(40) > attention(30) > working(20) > thinking(15)
    expect(worstState([withState("working"), withState("error")])).toBe("error");
    expect(worstState([withState("attention"), withState("permission")])).toBe("permission");
    expect(worstState([withState("thinking"), withState("working")])).toBe("working");
    // done(6) 比 idle(2) 高，但都低于任何「在干活/在等人」
    expect(worstState([withState("idle"), withState("done")])).toBe("done");
    expect(worstState([withState("done"), withState("stale")])).toBe("done");
    // stale(1) 刻意低于 idle(2)：活着的会话不该被沉默的盖成灰的
    expect(worstState([withState("stale"), withState("idle")])).toBe("idle");
  });
});
