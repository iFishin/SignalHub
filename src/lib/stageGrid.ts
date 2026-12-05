/**
 * 展示模式大屏上「每行放几组」。
 *
 * **为什么不用 CSS 的 `auto-fit`**：它只按「一格至少多宽」切列，完全不知道有几
 * 组。实测 5 组在 1600px 上切出 4 列 —— 第一行四张、第二行孤零零一张，那张还
 * 和上面四张一样宽；9 组则是 4 + 4 + 1。大屏是给远处看的，这种「多出来的一张」
 * 比字小得多还刺眼，而且最后一行永远填不满。
 *
 * 所以列数由组数直接定，而不是靠权重算：**同一组数每次必须排成同一个样子**，
 * 而「1.6 的格子比例 + 空格惩罚」这类打分很容易在某个体裁上翻车（试过：3 组会
 * 被算成一列竖排）。表里的每一条都对着真实组数挑过 —— 4 组 2×2 比一条四列窄带
 * 好读；7 组 4 + 3 比 3 + 3 + 1 好看；9 组 3×3 比一行九列强。
 *
 * 超过 12 组退回 `ceil(sqrt(n))`：那时候格子已经小到「排得下」本身就是主要
 * 目标，且灯最多带 8 盏，12 组以上属于长尾。
 */

/** 1..12 组时的列数。下标即组数，`0` 位不用。 */
const COLUMNS = [0, 1, 2, 3, 2, 3, 3, 4, 4, 3, 5, 4, 4] as const;

export function stageColumns(count: number): number {
  if (!Number.isFinite(count)) return 1;
  const total = Math.floor(count);
  if (total <= 0) return 1;
  if (total < COLUMNS.length) return COLUMNS[total];
  return Math.ceil(Math.sqrt(total));
}

/** 用户选过之后落地的三种版式（`auto` 已经在 `resolveStageLayout` 里解析掉）。 */
export type ResolvedLayout = "grid" | "hero" | "list";

/**
 * 每档版式在 1280×800 下一屏能放几组 —— **不出现滚动条的硬上限**。
 *
 * 投屏上滚动条既难看也没人去滚：多出来的组按优先级截掉，底部写一行「另有 N 组」。
 * 这几个数是按最小行高量的，不是拍脑袋：
 *
 * - `grid` 12：4 列 × 3 行（3 列时是 4 行），每行还有 ~120px，够放一行状态词。
 * - `hero` 4：左侧主卡占 2×2 的位置，右侧一列放 3 张。
 * - `list` 7：一行一组，`800 − 上下留白 77 − 页头 40 − 摘要 124 − 页脚 41 ≈ 518`，
 *   每行 60px 加上间隙正好 7 行。单列版式是横排（状态词 / 组名 / 时长在同一行），
 *   所以行高是常量、不随明细档变 —— 会话明细在单列里换成 `×N`（见 stage.css）。
 *
 * 改窗口尺寸或页头结构都要回来重算 —— 这几个值和 `stage.css` 的行高是一对
 * 真值，改一边不改另一边就会「明明算好放得下，却被裁掉最后一行」。
 */
export const STAGE_CAPACITY: Record<ResolvedLayout, number> = {
  grid: 12,
  hero: 4,
  list: 7,
};

/**
 * 把设置里的偏好落成一个具体版式。
 *
 * `auto` 的两条阈值对着真实会议场景挑的：1–3 组时网格会把唯一一张卡丢在大片
 * 空白中间；4–12 组网格最紧凑；**13 组以上**格子已经小到读不出组名，才切单列。
 *
 * 单列放在 13 而不是 10：10–12 组在 4 列网格里每行还有 ~130px、状态词仍有
 * 近 40px，读得出；提前切单列只会凭白截掉两三组（单列一屏只有 7 行），而截掉
 * 的那几组里可能正有一组在等人。
 *
 * **手动选过就不再自动变**：用户按下的那一档是他对现场的判断（比如组名特别长），
 * 而组数是会随线上会话自己变的 —— 让后者覆盖前者，等于「我设的单列过两分钟
 * 自己变回网格了」，还不报错。
 *
 * 0 组落在 `grid`：那时画的是空态，不需要主次也不需要单列。
 */
export function resolveStageLayout(
  pref: "auto" | ResolvedLayout,
  count: number,
): ResolvedLayout {
  if (pref !== "auto") return pref;
  // 0 组画的是空态，不需要主次也不需要单列；`NaN` / 负数这种半截数据当「没有组」
  // 处理，至少不会把空网格画成一条竖排。
  if (!Number.isFinite(count) || count < 1) return "grid";
  if (count <= 3) return "hero";
  return count <= STAGE_CAPACITY.grid ? "grid" : "list";
}

/**
 * 按容量截断。返回能画的那批 + 被截掉的条数。
 *
 * 截断必须发生在 `orderVisible` **之后** —— 那一步已经按「需要你 > 在跑 >
 * 其余」排好，所以被砍掉的永远是离用户最远的那些组。先截再排会随机砍掉一组
 * 正在等授权的，而屏幕上根本看不出来少了谁。
 *
 * 返回的 `hidden` 与灯牌 `+N` 同一种算法（可见总数 − 画得下的数），措辞却不同：
 * 灯上是「还有几块牌折起来了」，这里是「还有几组没画出来」。
 */
export function clipToCapacity<T>(
  cards: T[],
  layout: ResolvedLayout,
): { shown: T[]; hidden: number } {
  const capacity = STAGE_CAPACITY[layout] ?? STAGE_CAPACITY.grid;
  if (cards.length <= capacity) return { shown: cards, hidden: 0 };
  return { shown: cards.slice(0, capacity), hidden: cards.length - capacity };
}
