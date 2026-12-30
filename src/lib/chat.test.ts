import { describe, expect, it, vi } from "vitest";
import {
  SELF_AUTHOR,
  authorLabel,
  canRevoke,
  dayKey,
  dayLabelOf,
  latestMessagesByRoom,
  latestSeqOf,
  mentionUnread,
  mentionsInRoom,
  mergeRoomThread,
  normalizeAuthor,
  readLastRoom,
  rememberLastRoom,
  roomReadOf,
  unreadInRoom,
  type ChatRoomMessage,
} from "./chat";

function message(
  seq: number,
  room: string,
  mentionsMe = false,
): ChatRoomMessage {
  return {
    seq,
    room,
    author: "claude",
    text: mentionsMe ? "@human 看一下" : "普通发言",
    at_ms: seq * 1000,
    mentions_me: mentionsMe,
  };
}

const messages = [
  message(1, "dev", false),
  message(2, "dev", true),
  message(3, "design", false),
  message(4, "design", true),
  message(5, "dev", false),
];

describe("聊天室未读判据", () => {
  it("灯上 / 页签只数未读的 @human，普通房间发言不上灯", () => {
    // 一条都没读：只有 2 和 4 是 @human
    expect(mentionUnread(messages, {})).toBe(2);
    // 读完 dev（到 5）：还剩 design 的 4
    expect(mentionUnread(messages, { dev: 5 })).toBe(1);
    // 两间都读完：0
    expect(mentionUnread(messages, { dev: 5, design: 4 })).toBe(0);
  });

  it("房间列表的普通未读和 @human 未读分开算", () => {
    expect(unreadInRoom(messages, { dev: 1 }, "dev")).toBe(2);
    expect(mentionsInRoom(messages, { dev: 1 }, "dev")).toBe(1);
    expect(unreadInRoom(messages, { dev: 2 }, "dev")).toBe(1);
    expect(mentionsInRoom(messages, { dev: 2 }, "dev")).toBe(0);
    expect(roomReadOf({}, "dev")).toBe(0);
    expect(latestSeqOf(messages, "dev")).toBe(5);
    expect(latestSeqOf(messages, "nope")).toBe(0);
  });
});

describe("线程合并与房间预览", () => {
  it("缓存 + 补拉按 seq 去重，只留这间房", () => {
    const fetched = [
      message(2, "dev", true),
      message(6, "dev", false),
      message(4, "design", true),
    ];
    const merged = mergeRoomThread(messages, fetched, "dev");
    expect(merged.map((m) => m.seq)).toEqual([1, 2, 5, 6]);
    expect(merged.every((m) => m.room === "dev")).toBe(true);
  });

  it("房间预览取每间房 seq 最大的那条", () => {
    const latest = latestMessagesByRoom(messages);
    expect(latest.get("dev")?.seq).toBe(5);
    expect(latest.get("design")?.seq).toBe(4);
    expect(latest.get("nope")).toBeUndefined();
  });
});

describe("用户自己的发言身份", () => {
  it("自己固定是 human，展示时换成界面语言的「你 / You」；旧消息里的 you 也认", () => {
    expect(SELF_AUTHOR).toBe("human");
    expect(authorLabel("human", "你")).toBe("你");
    expect(authorLabel("human", "You")).toBe("You");
    expect(authorLabel("you", "你")).toBe("你");
    expect(authorLabel("you", "You")).toBe("You");
    expect(authorLabel("claude", "你")).toBe("claude");
    // 颜色 / 成员去重按规范名走：改名前后的同一个人不分裂成两格
    expect(normalizeAuthor("human")).toBe("human");
    expect(normalizeAuthor("you")).toBe("human");
    expect(normalizeAuthor("claude")).toBe("claude");
  });
});

describe("撤回自己的消息", () => {
  it("只有自己（human，或旧别名 you）的、还没撤回的消息露出撤回入口", () => {
    const mine = { ...message(9, "dev"), author: "human", mentions_me: false };
    expect(canRevoke(mine)).toBe(true);
    expect(canRevoke({ ...mine, author: "you" })).toBe(true);
    expect(canRevoke({ ...mine, revoked: true })).toBe(false);
    expect(canRevoke(message(10, "dev"))).toBe(false);
  });
});

describe("日期分隔与上次打开的房间", () => {
  const labels = {
    today: "今天",
    yesterday: "昨天",
    dayLabel: (month: number, day: number) => `${month} 月 ${day} 日`,
  } as Parameters<typeof dayLabelOf>[2];
  const NOW = new Date(2026, 11, 20, 12, 0, 0).getTime();

  it("同一天归到同一个 key；今天 / 昨天 / 同年 / 跨年各有写法", () => {
    const morning = new Date(2026, 11, 20, 8, 0, 0).getTime();
    const yesterday = new Date(2026, 11, 19, 23, 0, 0).getTime();
    const earlier = new Date(2026, 10, 3, 9, 0, 0).getTime();
    const lastYear = new Date(2025, 0, 2, 9, 0, 0).getTime();
    expect(dayKey(morning)).toBe(dayKey(NOW));
    expect(dayKey(yesterday)).not.toBe(dayKey(NOW));
    expect(dayLabelOf(morning, NOW, labels)).toBe("今天");
    expect(dayLabelOf(yesterday, NOW, labels)).toBe("昨天");
    expect(dayLabelOf(earlier, NOW, labels)).toBe("11 月 3 日");
    expect(dayLabelOf(lastYear, NOW, labels)).toBe("2025-01-02");
  });

  it("记住上次打开的房间；清空与存储不可用都静默降级", () => {
    const store = new Map<string, string>();
    vi.stubGlobal("window", {
      localStorage: {
        getItem: (key: string) => store.get(key) ?? null,
        setItem: (key: string, value: string) => void store.set(key, value),
        removeItem: (key: string) => void store.delete(key),
      },
    });
    try {
      expect(readLastRoom()).toBeNull();
      rememberLastRoom("dev");
      expect(readLastRoom()).toBe("dev");
      rememberLastRoom(null);
      expect(readLastRoom()).toBeNull();
    } finally {
      vi.unstubAllGlobals();
    }
    // node 环境里没有 window：读返回 null，写不抛错
    expect(readLastRoom()).toBeNull();
    expect(() => rememberLastRoom("dev")).not.toThrow();
  });
});
