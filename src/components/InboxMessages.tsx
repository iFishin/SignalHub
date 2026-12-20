import { useMemo, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { formatAbsoluteTime, formatAge } from "../lib/age";
import {
  groupMessages,
  lastSeqOf,
  newestFirst,
  openableUrl,
  readOf,
  unreadCount,
  type CallMeMessage,
  type CallMeState,
  type MailBucket,
  type MailGroup,
} from "../lib/callme";
import type { Messages } from "../lib/i18n";
import { InboxServerEmpty } from "./InboxServerEmpty";

/**
 * 面板里的「留言」页签：只负责读。
 *
 * 和设置面板里的「留言」页（`CallMeMessages`）是**同一份数据、两种密度**。设置窗
 * 有 1000px 宽，能放来源筛选、大标题和卡片；面板只有 420px、还常驻在屏幕角落，
 * 所以这里砍成一列「谁发来的 · 多久以前 · 说了什么」，来源名放在行里而不是
 * 一排 chips 上 —— 筛选是「整理」的动作，而这个面板回答的是「刚才有人找我吗」。
 *
 * **列表不是「一条留言一行」，是「一天之内、同一个来源」一组**（见 `groupMessages`）。
 * 同一个链接连发三条时，平铺会把「来源 · 时间」重复三遍，而它们本来就该一起读。
 * 组里只展开最新一条，其余收成「还有 N 条」。
 *
 * 不自己订阅数据：`useCallMe` 由面板壳持有（页签上的未读数也要用它），这里只收
 * 一份 state，两个地方就不会各自记一份「读到第几条」。
 */

interface Props {
  m: Messages;
  state: CallMeState | null;
  refresh: () => void;
  /** 「多久以前」由面板壳那只钟提供，和其它页签用的是同一个 now。 */
  now: number;
  /** 面板里没有配置界面，服务器空态把人送回「设置 → 连接 → Call Me → 服务器」。 */
  onConfigure: () => void;
  /** 没有链接时去 Call Me 的「链接」子页新建；不传就退回 onConfigure。 */
  onOpenLinks?: () => void;
  /** 见 `InboxServerEmpty`：之前开过本机服务时，空态直接给「启用」。 */
  canEnableLocal?: boolean;
  localBusy?: boolean;
  localError?: string | null;
  onEnableLocal?: () => void;
  /**
   * 演示模式：**只画，不动真东西**。标记已读 / 全部已读 / 复制 / 打开来源这些
   * 动作一概不执行（它们会改这台机器的状态或调起系统）。展开收起是纯本地
   * state，留着无妨 —— 演示里能点开一条看看，比一张死图好懂。
   */
  preview?: boolean;
  /** 演示里初始展开哪一条（seq）。真面板永远是 null，由用户自己点开。 */
  initialOpenSeq?: number | null;
}

/** 没有标题的留言用正文首行当标题：「还有 1 条：…」总得说点什么。 */
function firstLine(text: string): string {
  const line = text.split("\n", 1)[0].trim();
  return line.length > 42 ? `${line.slice(0, 42)}…` : line;
}

export function InboxMessages({
  m,
  state,
  refresh,
  now,
  onConfigure,
  onOpenLinks,
  canEnableLocal = false,
  localBusy = false,
  localError = null,
  onEnableLocal,
  preview = false,
  initialOpenSeq = null,
}: Props) {
  const c = m.callme;
  // 同时只展开一条：这个面板高度有限，展开两条就会把「刚才那条」顶出视野。
  const [openSeq, setOpenSeq] = useState<number | null>(initialOpenSeq);
  const [copied, setCopied] = useState<number | null>(null);
  const [error, setError] = useState<string | null>(null);

  const read = state?.read ?? {};
  const sources = state?.sources ?? [];
  // `state.messages` 按 seq 升序（Rust 侧如此），这里翻成最新在前。
  const messages = useMemo(() => newestFirst(state?.messages ?? []), [state?.messages]);
  const unread = unreadCount(messages, read);

  /**
   * 分段 + 同源合并。「天」的边界跟 `now` 走，所以面板一直开着、跨过零点时，
   * 昨天那几条会自己挪到「昨天」那一段 —— 不需要定时器，下次渲染就对了
   * （`now` 由面板壳每分钟推一次）。
   */
  const groups = useMemo(() => groupMessages(messages, read, now), [messages, read, now]);

  /** 连续的同一段并成一组，渲染时就只画一次分段标题。 */
  const sections = useMemo(() => {
    const out: { bucket: MailBucket; groups: MailGroup[] }[] = [];
    for (const group of groups) {
      const last = out[out.length - 1];
      if (last && last.bucket === group.bucket) last.groups.push(group);
      else out.push({ bucket: group.bucket, groups: [group] });
    }
    return out;
  }, [groups]);

  // 来源被彻底删掉后旧留言仍在，但名字找不到了 —— 显示「已删除的链接」比把
  // 8 位内部 id 摊给用户好。
  const labelOf = (sourceId: string) =>
    sources.find((source) => source.id === sourceId)?.label ?? c.deletedSource;

  const bucketLabel = (bucket: MailBucket) =>
    bucket === "today" ? c.dayToday : bucket === "yesterday" ? c.dayYesterday : c.dayEarlier;

  const markRead = (message: CallMeMessage) => {
    if (message.seq <= readOf(read, message.source_id)) return;
    // 演示里绝不发 IPC：展开一条留言是纯本地的看点，不该顺手把真面板里那条
    // 标成已读。
    if (preview) return;
    invoke("callme_mark_read", { sourceId: message.source_id, seq: message.seq })
      .then(refresh)
      .catch((err) => setError(String(err)));
  };

  /**
   * 展开一个组就是「这一串都看了」，所以游标推到这个来源的最新 seq ——
   * 组内其余几条跟着一起变已读。游标本来就是按来源记的，组内只标一条会让
   * 「还有 N 条」里那几条仍然亮着，看着像没生效。
   */
  const toggle = (group: MailGroup) => {
    const next = openSeq === group.latest.seq ? null : group.latest.seq;
    setOpenSeq(next);
    // 展开即「读到了」：点开一条还要再点一次「标为已读」是多余的一步。
    if (next !== null) markRead(group.latest);
  };

  const markAllRead = () => {
    if (preview) return;
    const pending = sources
      .map((source) => ({ source, seq: lastSeqOf(messages, source.id) }))
      .filter(({ source, seq }) => seq > readOf(read, source.id));
    if (pending.length === 0) return;
    Promise.all(
      pending.map(({ source, seq }) =>
        invoke("callme_mark_read", { sourceId: source.id, seq }),
      ),
    )
      .then(refresh)
      .catch((err) => setError(String(err)));
  };

  const copy = (message: CallMeMessage) => {
    // 演示里不碰剪贴板：看演示不该悄悄改掉用户刚复制的东西。
    if (preview) return;
    navigator.clipboard
      .writeText(message.text)
      .then(() => {
        setCopied(message.seq);
        window.setTimeout(() => setCopied(null), 1500);
      })
      .catch((err) => setError(String(err)));
  };

  // 空态按原因区分：没服务器 / 连不上 / 没链接 / 没留言。说错原因会让人去修错的东西
  // ——「连不上」时按「没有链接」去解释，用户会去新建一条注定失败的链接。
  //
  // 服务器不可用又分两种出路：之前开启过本机服务（`canEnableLocal`）就直接给
  // 「启用」按钮在这里把它拉起来；从没配过才把人送去设置页的 Call Me 服务器子页。
  const quickEnable = canEnableLocal && !!onEnableLocal;

  const serverEmpty = (
    hint: string,
    detail?: string | null,
    configureLabel: string = c.goConfigure,
  ) => (
    <InboxServerEmpty
      m={m}
      hint={hint}
      detail={detail}
      error={localError}
      canEnable={quickEnable}
      busy={localBusy}
      configureLabel={configureLabel}
      onConfigure={onConfigure}
      onEnable={onEnableLocal ?? (() => {})}
    />
  );

  const renderEmpty = () => {
    if (!state?.enabled) {
      return quickEnable
        ? serverEmpty(c.localOfflineEnable)
        : serverEmpty(c.messagesEmptyNoServer);
    }
    if (!state.ok && state.error) {
      return quickEnable
        ? serverEmpty(c.localOfflineEnable, state.error)
        : serverEmpty(c.messagesEmptyOffline, state.error, c.checkServer);
    }
    if (sources.length === 0) {
      return (
        <>
          <p className="inbox-empty-hint">{c.messagesEmptyNoSource}</p>
          <div className="inbox-empty-actions">
            <button
              type="button"
              className="inbox-btn"
              onClick={onOpenLinks ?? onConfigure}
            >
              {c.goCreateLink}
            </button>
          </div>
        </>
      );
    }
    return <p className="inbox-empty-hint">{c.messagesEmpty}</p>;
  };

  if (messages.length === 0) {
    return (
      <div className="inbox-scroll">
        {/* 这一页的空态不写标题：页签已经把「留言」说过了，再写一遍只是重复；
            这里该说的是「为什么空」（没有服务器 / 连不上 / 没链接 / 真没有）。 */}
        <div className="inbox-empty">{renderEmpty()}</div>
      </div>
    );
  }

  return (
    <div className="inbox-scroll">
      {/* 全部已读只在真有未读时出现：它是「清一下」的工具，不是常驻按钮。 */}
      {unread > 0 && (
        <div className="inbox-msg-tools">
          <span className="inbox-msg-unread">{c.unread(unread)}</span>
          <button type="button" className="inbox-icon" onClick={markAllRead}>
            {c.markAllRead}
          </button>
        </div>
      )}

      {sections.map((section) => {
        const sectionUnread = section.groups.reduce((n, group) => n + group.unread, 0);
        return (
          <section className="inbox-msg-section" key={section.bucket}>
            {/* 分段标题是 11px 灰 + 一条横线，和收件箱页「需要你」那条泳道同一套
                语言：它只是把时间切开，不是第二级页面标题。 */}
            <div className="inbox-msg-section-head">
              <span className="inbox-msg-section-name">
                {bucketLabel(section.bucket)}
              </span>
              <span className="inbox-msg-section-rule" aria-hidden />
              {sectionUnread > 0 && (
                <span className="inbox-msg-section-count">{c.unread(sectionUnread)}</span>
              )}
            </div>

            {section.groups.map((group) => {
              const latest = group.latest;
              const isOpen = openSeq === latest.seq;
              const from = openableUrl(latest.context);
              return (
                <div
                  key={`${group.bucket}:${group.sourceId}`}
                  className="inbox-row inbox-msg-row"
                  data-unread={group.unread > 0 || undefined}
                  data-open={isOpen || undefined}
                  onClick={() => toggle(group)}
                >
                  {/* 未读从「一颗圆点」改成整条左侧的 2px 竖线（见 `inbox.css`）。
                      线是纯视觉的，读屏器拿不到，所以这里补一句「未读」—— 它必须
                      比线的位置更靠前，否则读屏时先读完正文才知道这条没读过。 */}
                  {group.unread > 0 && <span className="inbox-sr">{c.unreadOne}</span>}
                  <div className="inbox-body">
                    <div className="inbox-line">
                      <span className="inbox-name">{labelOf(group.sourceId)}</span>
                      {/* 组内几条未读：合并之后「有一条没读」和「三条都没读」是
                          两件事，而这个数字只在合并时才存在。 */}
                      {group.unread > 0 && group.rest.length > 0 && (
                        <span className="inbox-msg-count">{c.unread(group.unread)}</span>
                      )}
                      <span
                        className="inbox-age"
                        title={formatAbsoluteTime(latest.received_ms)}
                      >
                        {formatAge(latest.received_ms, now)}
                      </span>
                    </div>
                    {latest.title && (
                      <div className="inbox-msg-title">{latest.title}</div>
                    )}
                    <div className="inbox-msg-text">{latest.text}</div>

                    {/* 组内其余几条：收起时只报一句「还有 N 条：最新那条的标题」，
                        展开时逐条给出标题和正文开头 —— 展开一个组是想把这一串都
                        看完，不该只放出最新一条。 */}
                    {group.rest.length > 0 &&
                      (isOpen ? (
                        <div className="inbox-msg-rest">
                          {group.rest.map((older) => (
                            <div className="inbox-msg-rest-item" key={older.id}>
                              <div className="inbox-msg-rest-head">
                                <span className="inbox-msg-rest-title">
                                  {older.title || firstLine(older.text)}
                                </span>
                                <span
                                  className="inbox-age"
                                  title={formatAbsoluteTime(older.received_ms)}
                                >
                                  {formatAge(older.received_ms, now)}
                                </span>
                              </div>
                              <div className="inbox-msg-rest-text">{older.text}</div>
                            </div>
                          ))}
                        </div>
                      ) : (
                        <div className="inbox-msg-more">
                          {c.moreInGroup(group.rest.length)}
                          <span className="inbox-msg-more-title">
                            {group.rest[0].title || firstLine(group.rest[0].text)}
                          </span>
                        </div>
                      ))}

                    {/* 元信息放在正文之后：留言的名字和内容才是要读的，agent 名字是
                        补充 —— 和收件箱行相反，那边「哪个项目」才是第一眼要找的。 */}
                    <div className="inbox-meta">
                      {latest.agent && (
                        <span className="inbox-agent">{latest.agent}</span>
                      )}
                    </div>
                    {isOpen && (
                      <div
                        className="inbox-actions"
                        onClick={(event) => event.stopPropagation()}
                      >
                        {from && (
                          <button
                            type="button"
                            className="inbox-btn"
                            onClick={() => {
                              // 演示里不打开浏览器：那是「操作这台机器」，不是看演示。
                              if (preview) return;
                              invoke("open_url", { url: from }).catch((err) =>
                                setError(String(err)),
                              );
                            }}
                          >
                            {c.openSource}
                          </button>
                        )}
                        {latest.context && !from && (
                          <span className="inbox-msg-context">{latest.context}</span>
                        )}
                        <button
                          type="button"
                          className="inbox-btn"
                          onClick={() => copy(latest)}
                        >
                          {copied === latest.seq ? c.copiedText : c.copyText}
                        </button>
                      </div>
                    )}
                  </div>
                </div>
              );
            })}
          </section>
        );
      })}

      {error && <p className="inbox-warn">{error}</p>}
    </div>
  );
}
