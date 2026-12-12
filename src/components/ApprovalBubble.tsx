import { useMemo, useState } from "react";
import type { Approval, DenyReason } from "../lib/useApprovals";
import { useMessages } from "../lib/i18n";
import { useNow } from "../lib/useNow";
import { dangerLabel, reasonLabel } from "../lib/approvalLabels";
import { HoldButton } from "./HoldButton";

/**
 * 灯上一叠「等着你点」的气泡（从灯上审批，见 `approvals.rs`）。
 *
 * 几件事是刻意的：
 *
 * - **最多画 `MAX_APPROVAL_BUBBLES` 条**，和 Rust 的 `approval_area` 是同一个数。
 *   多出来的不画也不占地方 —— 它们不会丢（那几条的牌在灯上是黄的），答完一条
 *   下一条自己冒出来。
 * - **「允许」在看不全的时候不画**。长命令只能拒绝、或者回终端自己看：在灯上
 *   放行一条自己没看全的命令，正是这个功能最不该做的事。
 * - **危险命令要按住**（`docs/plan-approval.md` A3）。横幅只强调，不改可用性 ——
 *   「危险」和「看不全」是两件事。
 * - 命令全文**只在这里出现**。状态上报用的是那个短词，通知和出站钩子都不带它。
 */
export const MAX_APPROVAL_BUBBLES = 3;

/** 灯上只给三个预设：自定义要打字，那是收件箱（更大的窗口）该干的事。 */
const PRESET_REASONS: DenyReason[] = ["unsafe", "safer", "explain"];

interface Props {
  approvals: Approval[];
  onDecide: (
    id: string,
    decision: "allow" | "deny",
    reason?: DenyReason,
    custom?: string,
  ) => void;
}

export function ApprovalBubble({ approvals, onDecide }: Props) {
  const m = useMessages();
  // `age_ms` 是 Rust 在**拉列表那一刻**算的快照，之后不会自己变（列表只在登记 /
  // 决定 / 过期时重推）。于是「已等待 12 秒」会一直停在收到它的那一刻 —— 而这条
  // 数字唯一的用处就是「还要等多久」。用 `useNow` 每秒自己往前推。
  //
  // **没有待审批时不起定时器**：这个组件在灯窗里是无条件挂着的（它自己 return
  // null），所以「一条都没有」才是常态 —— 那种时候每秒醒一次只为算一个根本不会
  // 画出来的数字，纯白烧。
  const now = useNow(approvals.length > 0);
  // 收到一条时反推出它的开始时刻，之后按 now 算年龄；列表一刷新就跟着重算。
  const startedAt = useMemo(
    () => new Map(approvals.map((approval) => [approval.id, Date.now() - approval.age_ms])),
    [approvals],
  );
  // 哪一条正在选拒绝理由。**只可能有一条**：气泡本身就是「最该先看的那条」的队列。
  const [reasonFor, setReasonFor] = useState<string | null>(null);

  if (approvals.length === 0) return null;

  const shown = approvals.slice(0, MAX_APPROVAL_BUBBLES);
  return (
    /* `data-lamp-island`：整块气泡是「交互岛」，里面的按下既不拖窗口，也不算
       「点了一下灯」（判据在 `SignalLamp.tsx` 的 `inIsland`）。没有它的话，
       按住危险命令那枚「允许」0.8 秒，松手会同时触发灯的单击折叠 —— 用户报的
       「长按允许结果把灯折了」就是这个。和牌尾那些 `stopMouse` 不重复：那是
       逐元素拦冒泡，这里是根容器一个属性罩住整棵子树（气泡里的按钮是会变的，
       三条审批、每条一排，逐个挂迟早漏）。 */
    <div className="approvals" data-lamp-island="">
      {shown.map((approval) => {
        const danger = dangerLabel(m, approval.danger);
        const picking = reasonFor === approval.id;
        return (
          <div className="approval" key={approval.id} data-danger={danger ? "1" : undefined}>
            <div className="approval-head">
              <span className="approval-tool">{approval.tool}</span>
              <span className="approval-session" title={approval.session}>
                {approval.session}
              </span>
              {/* 等宽数字 + 右端对齐（见 lamp.css 的 `.approval-wait`）：几条并排时
                  「4 秒」和「41 秒」不会把右边那一头推来推去。 */}
              <span className="approval-wait">
                {m.approvalWaiting(
                  Math.round(Math.max(0, now - (startedAt.get(approval.id) ?? now)) / 1000),
                )}
              </span>
            </div>

            {/* 危险横幅：只说「这条会干什么」，不替用户拒绝。窄窗口里单行截断，
                完整文案留在 title 上 —— 截断的是这句话，不能连「它到底危险在哪」
                一起看不见。 */}
            {danger && (
              <div className="approval-danger" title={danger}>
                {danger}
              </div>
            )}

            {picking ? (
              /* 选理由时，详情区换成这一排 —— 气泡高度是固定的，只能占这块地方 */
              <div className="approval-reasons">
                {PRESET_REASONS.map((reason) => (
                  <button
                    key={reason}
                    type="button"
                    className="approval-reason"
                    onClick={() => {
                      setReasonFor(null);
                      onDecide(approval.id, "deny", reason);
                    }}
                  >
                    {reasonLabel(m, reason)}
                  </button>
                ))}
                <button
                  type="button"
                  className="approval-reason approval-reason-cancel"
                  onClick={() => setReasonFor(null)}
                >
                  {m.approvalDeny}
                </button>
              </div>
            ) : (
              /* 命令全文 / 文件路径 / 输入 JSON。`pre-wrap` + 滚动（高度是固定的，
                  见 lamp.css —— 不能让它把窗口撑开）。 */
              <div className="approval-detail">{approval.detail}</div>
            )}

            {!approval.allowable && <div className="approval-warn">{m.approvalTooLong}</div>}
            <div className="approval-buttons">
              {/* 「看不全」时这个按钮**不画**：规则在 Rust 里挡着，这里只是不给它
                  一个点了没反应的地方。
                  **不挂 `data-state`**：那会让 `state.css` 给按钮设一个状态色，
                  而状态色在这个界面上表示的是「这盏灯现在什么状态」。原来挂的是
                  `working`，于是红灯下面长出一根绿边，看着像「按了就是安全」。
                  主次由 `.approval-btn[data-decision="allow"]` 的实底表达。 */}
              {approval.allowable &&
                (danger ? (
                  <HoldButton
                    className="approval-btn"
                    data-decision="allow"
                    title={m.approvalHold}
                    ariaLabel={`${m.approvalAllow} · ${m.approvalHold}`}
                    onConfirm={() => onDecide(approval.id, "allow")}
                  >
                    {m.approvalAllow}
                  </HoldButton>
                ) : (
                  <button
                    type="button"
                    className="approval-btn"
                    data-decision="allow"
                    onClick={() => onDecide(approval.id, "allow")}
                  >
                    {m.approvalAllow}
                  </button>
                ))}
              <button
                type="button"
                className="approval-btn"
                onClick={() => onDecide(approval.id, "deny")}
              >
                {m.approvalDeny}
              </button>
              {/* 展开理由。它不占一条按钮的位置 —— 是一个窄窄的下拉指示 */}
              <button
                type="button"
                className="approval-btn approval-btn-reason"
                title={m.approvalReason}
                aria-label={m.approvalReason}
                aria-expanded={picking}
                onClick={() => setReasonFor(picking ? null : approval.id)}
              >
                ▾
              </button>
            </div>
          </div>
        );
      })}
      {approvals.length > shown.length && (
        <div className="approval-warn">
          {m.approvalMore(approvals.length - shown.length)}
        </div>
      )}
    </div>
  );
}
