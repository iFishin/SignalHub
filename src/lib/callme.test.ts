import { describe, expect, it } from "vitest";
import {
  canEnableLocalServer,
  filterBySource,
  filterMessages,
  fullLink,
  groupMessages,
  isLoopbackUrl,
  lastSeqOf,
  localServerPort,
  newestFirst,
  normalizeBase,
  openableUrl,
  unreadBySource,
  unreadCount,
  type CallMeMessage,
  type CallMeSource,
} from "./callme";

function message(seq: number, sourceId: string): CallMeMessage {
  return {
    seq,
    id: `id${seq}`,
    source_id: sourceId,
    received_ms: seq,
    title: null,
    text: `第 ${seq} 条`,
    agent: null,
    context: null,
  };
}

const source: CallMeSource = {
  id: "abc12345",
  label: "博客",
  note: null,
  token: "0123456789abcdef0123456789abcdef",
  link: "/c/0123456789abcdef0123456789abcdef",
  created_ms: 0,
  revoked: false,
  total: 0,
  today: 0,
  last_received_ms: 0,
};

describe("normalizeBase", () => {
  it("补 https，去掉尾斜杠", () => {
    expect(normalizeBase("callme.example.com")).toBe("https://callme.example.com");
    expect(normalizeBase("https://callme.example.com/")).toBe(
      "https://callme.example.com",
    );
  });

  it("明确写出的 http 不升级（本地调试）", () => {
    expect(normalizeBase("http://127.0.0.1:8080/")).toBe("http://127.0.0.1:8080");
  });

  it("误粘的接口路径会被去掉", () => {
    expect(normalizeBase("  https://callme.example.com/v1/callme  ")).toBe(
      "https://callme.example.com",
    );
  });
});

describe("fullLink", () => {
  it("拼接域名与相对路径", () => {
    expect(fullLink("https://callme.example.com", source)).toBe(
      "https://callme.example.com/c/0123456789abcdef0123456789abcdef",
    );
  });

  it("相对路径缺斜杠也能拼对", () => {
    expect(fullLink("callme.example.com/", { ...source, link: "c/x" })).toBe(
      "https://callme.example.com/c/x",
    );
  });
});

describe("未读", () => {
  const messages = [message(1, "a"), message(2, "a"), message(3, "b")];

  it("没有已读记录时全部未读", () => {
    expect(unreadCount(messages, {})).toBe(3);
  });

  it("按来源各自的游标计算", () => {
    expect(unreadCount(messages, { a: 1 })).toBe(2);
    expect(unreadCount(messages, { a: 2, b: 3 })).toBe(0);
  });

  it("可以只看某个来源", () => {
    expect(unreadCount(messages, {}, "a")).toBe(2);
    expect(unreadCount(messages, { a: 2 }, "a")).toBe(0);
  });

  it("按来源分组计数", () => {
    expect(unreadBySource(messages, { a: 1 })).toEqual({ a: 1, b: 1 });
    expect(unreadBySource(messages, { a: 2, b: 3 })).toEqual({});
  });
});

describe("列表辅助", () => {
  const messages = [message(1, "a"), message(2, "b"), message(3, "a"), message(4, "b")];

  it("lastSeqOf 取该来源最大值（没有就是 0）", () => {
    expect(lastSeqOf(messages, "a")).toBe(3);
    expect(lastSeqOf(messages, "b")).toBe(4);
    expect(lastSeqOf(messages, "zzz")).toBe(0);
  });

  it("按来源过滤", () => {
    expect(filterBySource(messages, null)).toHaveLength(4);
    expect(filterBySource(messages, "a").map((m) => m.seq)).toEqual([1, 3]);
  });

  it("展示顺序是新→旧", () => {
    expect(newestFirst(messages).map((m) => m.seq)).toEqual([4, 3, 2, 1]);
    // 不改原数组
    expect(messages[0].seq).toBe(1);
  });

  it("留言筛选：来源 / 只看未读 / 文本搜索可以同时生效", () => {
    const list: CallMeMessage[] = [
      { ...message(1, "a"), title: "部署清单", text: "先跑 make test", agent: "claude" },
      { ...message(2, "b"), title: null, text: "另外记得补文档", agent: "codex" },
      { ...message(3, "a"), title: null, text: "还有一条没读", agent: "claude" },
    ];
    const read = { a: 1, b: 0 };

    expect(filterMessages(list, read, {}).map((m) => m.seq)).toEqual([1, 2, 3]);
    expect(
      filterMessages(list, read, { sourceId: "a" }).map((m) => m.seq),
    ).toEqual([1, 3]);
    expect(
      filterMessages(list, read, { unreadOnly: true }).map((m) => m.seq),
    ).toEqual([2, 3]);
    // 大小写不敏感，正文 / 标题 / 智能体名都能命中
    expect(filterMessages(list, read, { query: "MAKE" }).map((m) => m.seq)).toEqual([1]);
    expect(filterMessages(list, read, { query: "codex" }).map((m) => m.seq)).toEqual([2]);
    expect(
      filterMessages(list, read, { sourceId: "a", unreadOnly: true, query: "没读" }).map(
        (m) => m.seq,
      ),
    ).toEqual([3]);
    // 前后空格不影响搜索
    expect(filterMessages(list, read, { query: "  文档  " }).map((m) => m.seq)).toEqual([2]);
  });
});

describe("openableUrl", () => {
  it("只放行 http/https", () => {
    expect(openableUrl("https://blog.example.com/a")).toBe(
      "https://blog.example.com/a",
    );
    expect(openableUrl("  http://x.test/  ")).toBe("http://x.test/");
    expect(openableUrl("file:///etc/passwd")).toBeNull();
    expect(openableUrl("javascript:alert(1)")).toBeNull();
    expect(openableUrl(null)).toBeNull();
    expect(openableUrl("我在某篇文章的页脚读到的")).toBeNull();
  });
});

describe("groupMessages", () => {
  // 固定「现在」为本地时间 2026-12-12 10:00，免得测试跟着跑的时刻漂。
  const NOW = new Date(2026, 11, 12, 10, 0, 0, 0).getTime();

  const at = (daysAgo: number, hour: number) => {
    const d = new Date(2026, 11, 12, hour, 0, 0, 0);
    d.setDate(d.getDate() - daysAgo);
    return d.getTime();
  };

  const msg = (seq: number, sourceId: string, received: number): CallMeMessage => ({
    seq,
    id: `id${seq}`,
    source_id: sourceId,
    received_ms: received,
    title: `第 ${seq} 条`,
    text: `正文 ${seq}`,
    agent: null,
    context: null,
  });

  // 输入必须是 newest-first（和面板里一样）
  const list = [
    msg(5, "a", at(0, 9)),
    msg(4, "a", at(0, 8)),
    msg(3, "b", at(0, 7)),
    msg(2, "a", at(1, 15)),
    msg(1, "c", at(3, 12)),
  ];

  it("同一天同一来源合并，最新一条当主条", () => {
    const groups = groupMessages(list, {}, NOW);
    expect(
      groups.map((g) => [g.bucket, g.sourceId, g.latest.seq, g.rest.map((m) => m.seq)]),
    ).toEqual([
      ["today", "a", 5, [4]],
      ["today", "b", 3, []],
      ["yesterday", "a", 2, []],
      ["earlier", "c", 1, []],
    ]);
  });

  it("跨天不合并 —— 否则「今天」那段里会躺着一条昨天的", () => {
    const groups = groupMessages(list, {}, NOW);
    const aGroups = groups.filter((g) => g.sourceId === "a");
    expect(aGroups.map((g) => g.bucket)).toEqual(["today", "yesterday"]);
  });

  it("组内未读按条数算，按来源游标判定", () => {
    expect(groupMessages(list, {}, NOW)[0].unread).toBe(2);
    // 游标读到 4：组里只剩 seq 5 未读
    expect(groupMessages(list, { a: 4 }, NOW)[0].unread).toBe(1);
    // 读到 5：整组都读过了
    expect(groupMessages(list, { a: 5 }, NOW)[0].unread).toBe(0);
  });

  it("零点那一条算今天，不算昨天", () => {
    const edge = [msg(1, "a", at(0, 0))];
    expect(groupMessages(edge, {}, NOW)[0].bucket).toBe("today");
    const beforeMidnight = [msg(1, "a", at(1, 23))];
    expect(groupMessages(beforeMidnight, {}, NOW)[0].bucket).toBe("yesterday");
  });
});

describe("本机服务一键启用判据", () => {
  const local = (configured: boolean, running = false) => ({ configured, running });

  it("之前配过本机服务且地址空着 / 指向本机时才能直接启用", () => {
    expect(canEnableLocalServer("", local(true))).toBe(true);
    expect(canEnableLocalServer("http://127.0.0.1:43877", local(true))).toBe(true);
    expect(canEnableLocalServer("http://localhost:43877", local(true))).toBe(true);
    expect(canEnableLocalServer("https://callme.example.com", local(true))).toBe(false);
  });

  it("从没开过 / 正在跑 / 配置还没回来都不给启用", () => {
    expect(canEnableLocalServer("", local(false))).toBe(false);
    expect(canEnableLocalServer("", local(true, true))).toBe(false);
    expect(canEnableLocalServer("", null)).toBe(false);
  });

  it("回环地址识别不会把外网域名误判成本机", () => {
    expect(isLoopbackUrl("127.0.0.1:43877")).toBe(true);
    expect(isLoopbackUrl("http://[::1]:43877")).toBe(true);
    expect(isLoopbackUrl("https://127.0.0.1.evil.test")).toBe(false);
    expect(isLoopbackUrl("https://callme.example.com")).toBe(false);
  });

  it("端口优先用上次保存的合法值", () => {
    expect(localServerPort({ port: 45678 })).toBe(45678);
    expect(localServerPort({ port: 0 })).toBe(43877);
    expect(localServerPort(null)).toBe(43877);
  });
});
