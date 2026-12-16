import { describe, expect, it } from "vitest";
import {
  SELF_AUTHOR,
  authorLabel,
  canRevoke,
  latestMessagesByRoom,
  latestSeqOf,
  mentionUnread,
  mentionsInRoom,
  mergeRoomThread,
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
    text: mentionsMe ? "@you 看一下" : "普通发言",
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
  it("灯上 / 页签只数未读的 @you，普通房间发言不上灯", () => {
    // 一条都没读：只有 2 和 4 是 @you
    expect(mentionUnread(messages, {})).toBe(2);
    // 读完 dev（到 5）：还剩 design 的 4
    expect(mentionUnread(messages, { dev: 5 })).toBe(1);
    // 两间都读完：0
    expect(mentionUnread(messages, { dev: 5, design: 4 })).toBe(0);
  });

  it("房间列表的普通未读和 @you 未读分开算", () => {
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
  it("自己固定是 you，展示时换成界面语言的「你 / You」", () => {
    expect(SELF_AUTHOR).toBe("you");
    expect(authorLabel("you", "你")).toBe("你");
    expect(authorLabel("you", "You")).toBe("You");
    expect(authorLabel("claude", "你")).toBe("claude");
  });
});

describe("撤回自己的消息", () => {
  it("只有自己（you）的、还没撤回的消息露出撤回入口", () => {
    const mine = { ...message(9, "dev"), author: "you", mentions_me: false };
    expect(canRevoke(mine)).toBe(true);
    expect(canRevoke({ ...mine, revoked: true })).toBe(false);
    expect(canRevoke(message(10, "dev"))).toBe(false);
  });
});
