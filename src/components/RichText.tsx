import { richSegments } from "../lib/richText";

/**
 * 渲染带 `**…**` 强调的说明文案（切段逻辑在 `lib/richText.ts`）。
 *
 * 没有强调标记时直接返回原字符串，DOM 里不会多包一层节点。
 */
export function RichText({ text }: { text: string }) {
  const segments = richSegments(text);
  if (segments.length === 1 && !segments[0].strong) return <>{text}</>;
  return (
    <>
      {segments.map((segment, index) =>
        segment.strong ? <strong key={index}>{segment.text}</strong> : segment.text,
      )}
    </>
  );
}
