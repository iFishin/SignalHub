import { describe, expect, it } from "vitest";
import { buildApprovalPrompt, type ApprovalPromptContext } from "./approvalPrompt";

const base: ApprovalPromptContext = {
  lang: "zh",
  dataDir: "/Users/me/.signalhub",
  port: 8787,
  cli: "signalhub",
};

describe("buildApprovalPrompt", () => {
  it("把运行时的真值写进提示词：端口、token / port 文件、数据目录", () => {
    for (const lang of ["zh", "en"] as const) {
      const text = buildApprovalPrompt({ ...base, lang });
      expect(text).toContain("http://127.0.0.1:8787/v1/approve/");
      expect(text).toContain("/Users/me/.signalhub/token");
      expect(text).toContain("/Users/me/.signalhub/port");
      // 这条是审批的底线，缺了就变成一个「原子弹级」的假闸门
      expect(text).toContain("240");
    }
  });

  /**
   * 审批能不能成立，取决于调用方有没有一条**能停住、而且回答能改变它下一步**
   * 的通道。三档必须都写进去 —— 只写「装个 hook」会让没有这种 hook 的智能体
   * 编一个出来，而那正是最难查的一种失败。
   */
  it("三条路都在：强闸门两档 + 明说不是闸门的弱闸门", () => {
    for (const lang of ["zh", "en"] as const) {
      const text = buildApprovalPrompt({ ...base, lang });
      expect(text).toContain("--stdin --format claude");
      expect(text).toContain("--format json");
      // 弱闸门那条：不带 --stdin，自己把工具名和打算做什么传进去
      expect(text).toContain("ask --tool");
      expect(text).toContain("--detail");
      // 退出码是弱闸门唯一的判据，写错就等于没用
      expect(text).toContain("0 = ");
      expect(text).toContain("10");
      expect(text).toContain("11");
      expect(text).toContain(lang === "zh" ? "它不是闸门" : "It is not a gate");
    }
  });

  it("中立协议的三种应答形状一字不差，接口对不上就白接", () => {
    for (const lang of ["zh", "en"] as const) {
      const text = buildApprovalPrompt({ ...base, lang });
      expect(text).toContain('{"decision":"allow"}');
      expect(text).toContain('{"decision":"deny","message"');
      // `{}` 是「没有决定」，和 deny 含义完全不同：混起来会把「没人答」
      // 当成用户拒绝
      expect(text).toContain("{}");
      expect(text).toContain("Authorization: Bearer");
    }
  });

  /**
   * 装了 hook 不等于生效：真正的闸门是设置里那个开关（默认关）。提示词里不写
   * 这一句，用户会得到「装好了、灯上永远不弹」的状态。
   */
  it("提醒开关默认是关的，并且不许把弱闸门汇报成「用户批准过了」", () => {
    for (const lang of ["zh", "en"] as const) {
      const text = buildApprovalPrompt({ ...base, lang });
      expect(text).toContain(lang === "zh" ? "默认是关的" : "off by default");
      expect(text).toContain(
        lang === "zh" ? "别在汇报里把它说成" : 'Do not report it as "the user approved this"',
      );
    }
  });

  /** 「只测一次」是这类接入最常见的假验收：允许过了，拒绝那条其实没通。 */
  it("要求允许 / 拒绝各测一次，不验过就得说没验过", () => {
    for (const lang of ["zh", "en"] as const) {
      const text = buildApprovalPrompt({ ...base, lang });
      expect(text).toContain(lang === "zh" ? "必须两次都测" : "must be tested twice");
      expect(text).toContain(lang === "zh" ? "没验过的就说没验过" : "say it is untested");
    }
  });

  it("只指向 token 文件，不把凭据明文写进这段会被粘贴的文本", () => {
    const text = buildApprovalPrompt(base);
    expect(text).toContain("/Users/me/.signalhub/token");
    expect(text).not.toMatch(/Bearer [A-Za-z0-9_-]{8,}/);
  });

  it("数据还没从 IPC 回来时不漏 undefined / null，改让 agent 去读 port 文件", () => {
    const empty: ApprovalPromptContext = {
      lang: "zh",
      dataDir: null,
      port: null,
      cli: null,
    };
    for (const lang of ["zh", "en"] as const) {
      const text = buildApprovalPrompt({ ...empty, lang });
      expect(text).not.toMatch(/undefined|null/);
      expect(text).toContain("<port>");
      expect(text).toContain("token");
    }
  });

  /**
   * 打包版的 CLI 不在 PATH 上（Windows 免安装版是典型）。提示词里每条命令都得
   * 照那个真实路径写，否则 agent 会在第一步就要求用户「把 CLI 加进 PATH」——
   * 而解压目录一挪就失效，那条路本来不该走。
   */
  it("打包版按本机 CLI 的绝对路径写命令，并提醒 PowerShell 的调用符", () => {
    const portable = "C:\\Users\\me\\Downloads\\SignalHub (2)\\signalhub.exe";
    for (const lang of ["zh", "en"] as const) {
      const text = buildApprovalPrompt({ ...base, lang, cli: portable });
      expect(text).toContain(`"${portable}" ask`);
      // 带空格的路径不引起来会被 shell 拆成两个参数
      expect(text).not.toContain("command -v signalhub");
      expect(text).toContain("&");
      expect(text).toContain(lang === "zh" ? "不要去改环境变量" : "Do not change PATH");
    }
  });

  it("拿不到 CLI 路径时退回裸名，让 agent 自己找而不是凭空造一条", () => {
    const text = buildApprovalPrompt({ ...base, cli: null });
    expect(text).toContain("command -v signalhub");
    expect(text).toContain("signalhub ask --");
  });

  it("英文版不带中文段落", () => {
    const text = buildApprovalPrompt({ ...base, lang: "en" });
    expect(text).toContain("approval-from-the-lamp");
    expect(text).not.toContain("从灯上审批");
  });
});
