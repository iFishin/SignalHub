import { describe, expect, it } from "vitest";
import { groupHasFinished, hasAnyFinished, type FinishedState } from "./finished";

function state(overrides: Partial<FinishedState> = {}): FinishedState {
  return {
    enabled: true,
    rows: [],
    groups: [],
    read_at_ms: 0,
    ...overrides,
  };
}

describe("完成回执的小点判据", () => {
  it("开关关着时任何一组都不亮", () => {
    const off = state({ enabled: false, groups: ["g1"] });
    expect(groupHasFinished(off, "g1")).toBe(false);
    expect(hasAnyFinished(off)).toBe(false);
  });

  it("只认精确组名，空组名不亮", () => {
    const s = state({ groups: ["g1", "g2"] });
    expect(groupHasFinished(s, "g1")).toBe(true);
    expect(groupHasFinished(s, "g2")).toBe(true);
    expect(groupHasFinished(s, "g3")).toBe(false);
    // 占位牌没有组名，不该替任何组宣布
    expect(groupHasFinished(s, "")).toBe(false);
  });

  it("有回执行才亮全局点", () => {
    expect(hasAnyFinished(state({ groups: ["g1"] }))).toBe(false);
    expect(
      hasAnyFinished(
        state({
          rows: [
            {
              session: "s1",
              group: "g1",
              agent: "",
              cwd: "",
              message: "",
              done_ms: 1,
              machine: "",
            },
          ],
          groups: ["g1"],
        }),
      ),
    ).toBe(true);
  });

  it("没拉到数据时不亮", () => {
    expect(groupHasFinished(null, "g1")).toBe(false);
    expect(hasAnyFinished(null)).toBe(false);
  });
});
