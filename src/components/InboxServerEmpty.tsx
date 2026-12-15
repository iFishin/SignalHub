import type { Messages } from "../lib/i18n";

interface Props {
  m: Messages;
  hint: string;
  detail?: string | null;
  /** 一键启用失败时的原因（端口被占之类），就地说清楚，不弹 toast。 */
  error?: string | null;
  /** 之前开过本机服务（配置还在）且当前地址空着 / 指向本机 —— 可以直接启用。 */
  canEnable: boolean;
  busy?: boolean;
  /** 不能一键启用时的按钮文案：把人送去设置页完成配置。 */
  configureLabel: string;
  onConfigure: () => void;
  onEnable: () => void;
}

/**
 * 留言 / 聊天室页签共用的「Call Me 服务器不可用」空态。
 *
 * 之前启动过本机服务（`callme-local.json` 还在）且地址没指向别的服务器时，主按钮
 * 是「启用」：点一下就在这里把本机服务拉起来，不用绕去设置页；从没启用过的人没有
 * 可拉起的服务，按钮把人送去「设置 → 连接 → Call Me → 服务器」。两个页签共用这一
 * 份，免得一边改了判据、另一边还停在旧文案上。
 */
export function InboxServerEmpty({
  m,
  hint,
  detail,
  error,
  canEnable,
  busy = false,
  configureLabel,
  onConfigure,
  onEnable,
}: Props) {
  const c = m.callme;
  return (
    <>
      <p className="inbox-empty-hint">{hint}</p>
      {detail && <p className="inbox-empty-error">{detail}</p>}
      {error && <p className="inbox-empty-error">{error}</p>}
      <div className="inbox-empty-actions">
        {canEnable ? (
          <button
            type="button"
            className="inbox-btn inbox-btn-allow"
            disabled={busy}
            onClick={onEnable}
          >
            {busy ? c.enablingLocal : c.enableLocal}
          </button>
        ) : (
          <button type="button" className="inbox-btn" onClick={onConfigure}>
            {configureLabel}
          </button>
        )}
      </div>
    </>
  );
}
