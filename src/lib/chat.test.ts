import { describe, expect, it } from "vitest";
import {
  latestSeqOf,
  mentionUnread,
  mentionsInRoom,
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
