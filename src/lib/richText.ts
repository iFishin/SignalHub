/**
 * 文案里的强调标记。
 *
 * i18n 里不少说明句用 `**…**` 标出那一句里真正要记住的短句（「hook 是它在启动时
 * 读一次的」「唯一的总闸」……）。这些星号以前直接印在界面上，读起来像乱码。
 * 这里只做一件事：把成对的 `**…**` 切成「普通 / 加粗」段，交给组件渲染成
 * `<strong>`。落单的星号保持原样 —— 不替用户猜它想强调到哪儿。
 *
 * 不做完整的 Markdown：设置页只需要这一种标记，多一套解析就多一处会和文案打架的
 * 语法。
 */
export interface RichSegment {
  text: string;
  strong: boolean;
}

export function richSegments(text: string): RichSegment[] {
  const segments: RichSegment[] = [];
  let cursor = 0;
  while (cursor < text.length) {
    const open = text.indexOf("**", cursor);
    if (open === -1) {
      segments.push({ text: text.slice(cursor), strong: false });
      break;
    }
    const close = text.indexOf("**", open + 2);
    // 落单的 `**` 或空强调（`****`）：整段当普通文字，接着往后找
    if (close === -1) {
      segments.push({ text: text.slice(cursor), strong: false });
      break;
    }
    if (close === open + 2) {
      segments.push({ text: text.slice(cursor, close + 2), strong: false });
      cursor = close + 2;
      continue;
    }
    if (open > cursor) segments.push({ text: text.slice(cursor, open), strong: false });
    segments.push({ text: text.slice(open + 2, close), strong: true });
    cursor = close + 2;
  }
  if (segments.length === 0) segments.push({ text, strong: false });
  return segments;
}

/** 去标记后的纯文本：给 `title` 之类只吃字符串的地方用。 */
export function plainRich(text: string): string {
  return richSegments(text)
    .map((segment) => segment.text)
    .join("");
}
