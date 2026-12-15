/**
 * 发言人 / 来源的「身份色」：同一名字永远拿到同一档色，头像、房间预览里的作者名
 * 和留言筛选上的小圆点因此互相对得上。
 *
 * 只是**身份标识**，不是状态色 —— 六档都压低了饱和度、亮暗两套各自过 WCAG AA
 * （见 `styles/theme.css` 的 `--who-*`），出现多列时也不会把界面变成调色板。
 * 色值归 CSS，这里只决定拿哪一档。
 */

const TONES = 6;

/** 名字 → 0..5 的稳定档位。用码点乘位置混入，中文名和 `codex` / `gemini` 不会全撞一档。 */
export function toneOf(name: string): number {
  let hash = 0;
  let index = 0;
  for (const char of name) {
    const code = char.codePointAt(0) ?? 0;
    hash = (hash * 31 + code * (index + 1)) >>> 0;
    index += 1;
  }
  return hash % TONES;
}

/** 给元素挂上的 class：`who-3` 之类，具体颜色在 `settings.css` 的 `.who-*` 里。 */
export function toneClass(name: string): string {
  return `who-${toneOf(name)}`;
}

/** 头像上的首字符。空名字给 `?`，别给一个空圆。 */
export function initialOf(name: string): string {
  const trimmed = name.trim();
  if (!trimmed) return "?";
  return [...trimmed][0].toUpperCase();
}
