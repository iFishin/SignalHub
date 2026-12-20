import { useLayoutEffect, useRef, useState, type KeyboardEvent } from "react";
import { CHAT_MAX_TEXT, CHAT_MAX_TEXT_WARN } from "../lib/chat";
import type { Messages } from "../lib/i18n";

interface Props {
  r: Messages["rooms"];
  /** 按房间存草稿：切房间 / 切页签 / 返回列表再点回来，没发出去的半句话还在。 */
  draftKey: string;
  sending: boolean;
  variant: "settings" | "inbox";
  /** 发一句；返回 true 表示成功（清空输入框并回到底部）。 */
  onSend: (text: string) => Promise<boolean>;
  /** 发送成功后调用：让线程滚回最新一条。 */
  onSent?: () => void;
  disabled?: boolean;
}

const MAX_HEIGHT = 120;

/**
 * 草稿只活在这个运行期模块里（不进设置文件、不跨重启）：它不是偏好，
 * 浏览器 / 应用一关就该消失。两个入口（设置页、收件箱面板）共用同一份，
 * 在面板里打了一半、打开设置页还能接着写。
 */
const drafts = new Map<string, string>();

/**
 * 聊天室的发言框：以用户身份（`you`）说话，设置页与收件箱面板共用。
 *
 * Enter 发送、Shift+Enter 换行，输入法组字时的 Enter 不触发发送。发失败时保留
 * 草稿（错误由 `useRoomThread` 的 `error` 展示），发成功则清空并让线程回到底部。
 * 文字长度上限、房间限速这些校验都在服务器（和 CLI 走同一条接口），这里不重复。
 */
export function ChatComposer({
  r,
  draftKey,
  sending,
  variant,
  onSend,
  onSent,
  disabled = false,
}: Props) {
  const [text, setText] = useState(() => drafts.get(draftKey) ?? "");
  const areaRef = useRef<HTMLTextAreaElement | null>(null);
  const prefix = variant === "inbox" ? "inbox-chat-composer" : "chat-composer";
  const body = text.trim();
  const canSend = !disabled && !sending && body.length > 0;
  const showCount = text.length >= CHAT_MAX_TEXT_WARN;

  const updateText = (value: string) => {
    setText(value);
    if (value) drafts.set(draftKey, value);
    else drafts.delete(draftKey);
  };

  // 输入框随内容长高、到上限后自己滚：只给一行高会让人不知道这里能换行。
  useLayoutEffect(() => {
    const area = areaRef.current;
    if (!area) return;
    area.style.height = "auto";
    area.style.height = `${Math.min(area.scrollHeight, MAX_HEIGHT)}px`;
  }, [text]);

  const submit = async () => {
    if (!canSend) return;
    const ok = await onSend(body);
    if (!ok) return;
    drafts.delete(draftKey);
    setText("");
    onSent?.();
    areaRef.current?.focus();
  };

  const onKeyDown = (event: KeyboardEvent<HTMLTextAreaElement>) => {
    if (event.key !== "Enter" || event.shiftKey) return;
    if (event.nativeEvent.isComposing) return;
    event.preventDefault();
    void submit();
  };

  return (
    <form
      className={prefix}
      onSubmit={(event) => {
        event.preventDefault();
        void submit();
      }}
    >
      <textarea
        ref={areaRef}
        className={`${prefix}-input`}
        value={text}
        rows={1}
        placeholder={r.composerPlaceholder}
        aria-label={r.composerPlaceholder}
        title={r.composerHint}
        disabled={disabled}
        onChange={(event) => updateText(event.target.value)}
        onKeyDown={onKeyDown}
      />
      {showCount && (
        <span
          className={`${prefix}-count`}
          data-over={text.length > CHAT_MAX_TEXT || undefined}
          aria-live="polite"
        >
          {r.composerCount(text.length, CHAT_MAX_TEXT)}
        </span>
      )}
      <button type="submit" className={`${prefix}-send`} disabled={!canSend}>
        {sending ? r.sending : r.send}
      </button>
    </form>
  );
}
