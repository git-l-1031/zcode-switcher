import { memo, useRef, useState } from "react";
import {
  MoreVertical,
  RefreshCw,
  Trash2,
  Pencil,
  CalendarClock,
  Upload,
  LogIn,
  CheckCircle2,
} from "lucide-react";
import type { ProfileView, QuotaInfo } from "../lib/api";
import { isUnsupportedCredentialError } from "../lib/api";
import { planExpiration } from "../lib/planExpiration";
import { gradientFor, initialOf } from "../lib/avatar";
import { QuotaBar } from "./QuotaBar";
import { formatText, getTexts, type Language } from "../i18n";

interface Props {
  profile: ProfileView;
  index: number;
  busy: boolean;
  switchDisabled?: boolean;
  viewMode?: "card" | "list";
  quota?: QuotaInfo;
  quotaLoading?: boolean;
  /** 刚刷新成功：短暂显示绿色"刷新成功" */
  refreshOk?: boolean;
  hideIdentity?: boolean;
  onSwitch: (id: string) => void;
  onRename: (id: string) => void;
  onDelete: (id: string) => void;
  onExport: (id: string) => void;
  onRefreshQuota: (id: string) => void;
  language: Language;
}

/** 格式化日期：YYYY-MM-DD */
function formatDate(d: Date): string {
  const p = (n: number) => String(n).padStart(2, "0");
  return `${d.getFullYear()}-${p(d.getMonth() + 1)}-${p(d.getDate())}`;
}

/** quota 错误 → {文本, 颜色类}：超时/未登录/缓存额度黄，其它红 */
function describeQuotaError(
  error: string,
  t: ReturnType<typeof getTexts>,
  hasDisplayableQuota: boolean,
  isActiveProfile: boolean
): { text: string; className: string; title: string } {
  if (isUnsupportedCredentialError(error)) {
    return { text: t.quotaUnsupportedFormat, className: "text-warn", title: t.unsupportedCredentials };
  }
  const lower = error.toLowerCase();
  const isTimeout = error.includes("请求超时") || lower.includes("timeout");
  const isRateLimited =
    error.includes("429") ||
    error.includes("限流") ||
    lower.includes("too many requests");
  const reason =
    error.includes("billing/balance") ||
    error.includes("app_version") ||
    error.includes("额度明细获取失败") ||
    error.includes("套餐额度刷新失败")
      ? t.quotaPlanRefreshFailed
      : error;
  if (isTimeout) {
    return { text: t.quotaRefreshTimeoutLabel, className: "text-warn", title: reason };
  }
  if (isRateLimited) {
    return { text: t.quotaRateLimited, className: "text-warn", title: reason };
  }
  if (hasDisplayableQuota) {
    return { text: t.quotaRefreshUsingCachedLabel, className: "text-warn", title: reason };
  }
  if (!isActiveProfile) {
    return { text: t.quotaNeedLogin, className: "text-warn", title: reason };
  }
  return {
    text: formatText(t.quotaRefreshFailedLabel, { reason }),
    className: "text-danger",
    title: reason,
  };
}

function planBadgeClass(status?: string | null): string {
  const s = (status || "").trim().toLowerCase();
  if (s.includes("expire") || s.includes("过期") || s === "inactive") {
    return "bg-danger/15 text-danger";
  }
  if (s === "active" || s === "有效" || s === "running") return "bg-ok/15 text-ok";
  return "bg-accent/15 text-accent";
}

function AccountCard({
  profile,
  index,
  busy,
  switchDisabled = false,
  viewMode = "card",
  quota,
  quotaLoading,
  refreshOk = false,
  hideIdentity = false,
  onSwitch,
  onRename,
  onDelete,
  onExport,
  onRefreshQuota,
  language,
}: Props) {
  const [menuOpen, setMenuOpen] = useState(false);
  const menuTrigger = useRef<HTMLButtonElement>(null);
  const t = getTexts(language);

  const hasEmail = !!profile.email;
  const hasPhone = !!profile.phone;
  const identityText = hasEmail ? profile.email : hasPhone ? profile.phone : "";
  const sub = hideIdentity
    ? t.accountIdentityHidden
    : hasEmail
    ? profile.email
    : hasPhone
    ? formatText(t.phonePrefix, { phone: profile.phone })
    : profile.short_id
    ? formatText(t.idPrefix, { id: profile.short_id })
    : t.noIdentity;
  const initialSource = hideIdentity ? profile.name : identityText || profile.name;

  // 到期槽位：缺数据用 "—" 占位，保持行高一致
  const endsAt = quota?.plan_ends_at ?? null;
  let dateText: string;
  let dateColor = "text-text-muted";
  const expiration = endsAt ? planExpiration(endsAt) : null;
  if (expiration) {
    const { expired, daysUntil, date: expirationDate } = expiration;
    const date = formatDate(expirationDate);
    if (expired) {
      dateText = formatText(t.expiredAt, { date });
      dateColor = "text-danger/90";
    } else if (daysUntil === 0) {
      dateText = formatText(t.expiresToday, { date });
      dateColor = "text-warn";
    } else if (daysUntil <= 3) {
      dateText = formatText(t.expiresInDays, { days: daysUntil, date });
      dateColor = "text-warn";
    } else {
      dateText = formatText(t.expiresAt, { date });
    }
  } else {
    dateText = "—";
  }

  const hasQuotaBars = !!quota?.balances?.length;
  const isListView = viewMode === "list";
  // 列表视图按"有数据才画"，卡片视图始终画骨架/数据
  const showQuota =
    !!quota && (!!quota.plan_name || hasQuotaBars);

  // 未切到该账号前，首次额度失败才提示切换重试；当前账号失败要显示真实错误。
  const quotaErr = quota?.error
    ? describeQuotaError(quota.error, t, showQuota, profile.active)
    : null;
  const showQuotaLoading = quotaLoading && !showQuota;

  if (!isListView) {
    return (
      <div
        className={`fade-in card-hover group relative flex h-full min-w-0 flex-col overflow-hidden rounded-xl border p-3.5 transition ${
          profile.active
            ? "border-ok/60 bg-accent/5"
            : "border-base-border bg-base-card hover:bg-base-cardhover"
        }`}
      >
        {/* 顶部：头像 + 身份 */}
        <div className="flex items-start gap-2.5">
          {profile.avatar ? (
            <img
              src={profile.avatar}
              alt=""
              className="h-10 w-10 shrink-0 rounded-full object-cover shadow-md ring-2 ring-base-border"
            />
          ) : (
            <div
              className="flex h-10 w-10 shrink-0 items-center justify-center rounded-full text-sm font-bold text-white shadow-md"
              style={{ background: gradientFor(index) }}
            >
              {initialOf(initialSource)}
            </div>
          )}

          <div className="min-w-0 flex-1">
            <div className="flex items-center gap-1.5">
              <span className="truncate text-sm font-bold text-text-primary">
                {profile.name}
              </span>
              {profile.active && (
                <span className="shrink-0 rounded-full bg-ok/15 px-1.5 py-0.5 text-[9px] font-bold text-ok">
                  {t.localAccountBadge}
                </span>
              )}
            </div>
            <span className="mt-0.5 block truncate text-[11px] text-text-secondary">
              {sub}
            </span>
            {/* 到期槽：始终渲染一行 */}
            <span className={`mt-0.5 flex items-center gap-1 truncate text-[10px] ${dateColor}`}>
              <CalendarClock size={10} className="shrink-0" />
              <span className="truncate">{dateText}</span>
            </span>
            {/* 套餐徽章槽：无套餐时透明占位 */}
            <span
              className={`mt-1 inline-flex max-w-full truncate rounded-full px-1.5 py-0.5 text-[10px] font-bold ${
                quota?.plan_name
                  ? planBadgeClass(quota.plan_status)
                  : "invisible bg-base-cardhover text-text-muted"
              }`}
              title={quota?.plan_description || ""}
            >
              {quota?.plan_name || "—"}
            </span>
          </div>
        </div>

        {/* 中部：额度区，缺数据画骨架 */}
        <div className="mt-3 flex min-h-0 flex-col gap-1.5 overflow-hidden border-t border-base-border/70 pt-2.5">
          {hasQuotaBars
            ? quota!.balances.map((b, i) => (
                  <QuotaBar key={`${b.show_name}-${i}`} item={b} compact />
                ))
            : [0, 1].map((i) => (
                <div key={i} className="flex min-w-0 items-center gap-1.5">
                  <span className="w-16 shrink-0 truncate text-[10px] font-medium text-text-muted">
                    —
                  </span>
                  <div className="h-1.5 min-w-0 flex-1 overflow-hidden rounded-full bg-base-cardhover" />
                  <span className="shrink-0 font-mono text-[9px] leading-none text-text-muted">
                    —
                  </span>
                </div>
              ))}
        </div>

        {/* 状态槽：错误 > 刷新成功 > 透明占位 */}
        <span
          className={`mt-1 block truncate text-[10px] ${
            showQuotaLoading
              ? "font-medium text-text-secondary"
              : quotaErr
              ? `font-medium ${quotaErr.className}`
              : refreshOk
              ? "font-medium text-ok"
              : "invisible text-text-muted"
          }`}
          title={quotaErr?.title || ""}
        >
          {showQuotaLoading
            ? t.quotaLoadingLabel
            : quotaErr
            ? quotaErr.text
            : refreshOk
            ? t.quotaRefreshOk
            : "—"}
        </span>

        {/* 底部：常用操作 */}
        <div className="mt-auto flex items-center justify-between gap-1.5 pt-3">
          <button
            onClick={(e) => {
              e.stopPropagation();
              onRefreshQuota(profile.id);
            }}
            title={t.refreshQuota}
            aria-busy={quotaLoading}
            className="focus-ring flex h-8 w-8 items-center justify-center rounded-lg text-text-secondary transition hover:bg-base-cardhover hover:text-text-primary active:scale-[0.92]"
          >
            <RefreshCw size={14} className={quotaLoading ? "animate-spin" : ""} />
          </button>

          <button
            onClick={(e) => {
              e.stopPropagation();
              onRename(profile.id);
            }}
            title={t.rename}
            className="focus-ring flex h-8 w-8 items-center justify-center rounded-lg text-text-secondary transition hover:bg-base-cardhover hover:text-text-primary active:scale-[0.92]"
          >
            <Pencil size={14} />
          </button>

          <button
            onClick={(e) => {
              e.stopPropagation();
              onExport(profile.id);
            }}
            title={t.exportJson}
            className="focus-ring flex h-8 w-8 items-center justify-center rounded-lg text-text-secondary transition hover:bg-base-cardhover hover:text-text-primary active:scale-[0.92]"
          >
            <Upload size={14} />
          </button>

          <button
            onClick={(e) => {
              e.stopPropagation();
              onDelete(profile.id);
            }}
            title={t.deleteProfile}
            className="focus-ring flex h-8 w-8 items-center justify-center rounded-lg text-danger transition hover:bg-danger/10 active:scale-[0.92]"
          >
            <Trash2 size={14} />
          </button>

          {profile.active ? (
            <span
              title={t.localAccountBadge}
              className="flex h-8 w-8 items-center justify-center rounded-lg bg-ok/15 text-ok"
            >
              <CheckCircle2 size={15} />
            </span>
          ) : (
            <button
              disabled={busy || switchDisabled}
              title={t.switchAccount}
              aria-label={t.switchAccount}
              onClick={(e) => {
                e.stopPropagation();
                onSwitch(profile.id);
              }}
              className="focus-ring flex h-8 w-8 items-center justify-center rounded-lg bg-accent/15 text-accent transition enabled:hover:bg-accent enabled:hover:text-white active:scale-[0.92] disabled:cursor-not-allowed disabled:opacity-50 disabled:active:scale-100"
            >
              <LogIn size={15} />
            </button>
          )}
        </div>
      </div>
    );
  }

  return (
    <div
      className={`fade-in card-hover group relative flex flex-col border transition ${
        menuOpen ? "z-20" : "z-0"
      } ${
        profile.active
          ? "border-ok/60 bg-accent/5"
          : "border-base-border bg-base-card hover:bg-base-cardhover"
      } ${
        isListView
          ? "gap-2 rounded-xl px-3.5 py-3"
          : "gap-3 rounded-2xl px-4 py-4"
      }`}
    >
      {/* 顶部：头像 + 身份 + 操作 */}
      <div className={`flex items-center ${isListView ? "gap-3" : "gap-4"}`}>
        {/* 头像：优先 data URI，否则渐变首字母 */}
        {profile.avatar ? (
          <img
            src={profile.avatar}
            alt=""
            className={`shrink-0 rounded-full object-cover shadow-lg ring-2 ring-base-border ${
              isListView ? "h-10 w-10" : "h-14 w-14"
            }`}
          />
        ) : (
          <div
            className={`flex shrink-0 items-center justify-center rounded-full font-bold text-white shadow-lg ${
              isListView ? "h-10 w-10 text-base" : "h-14 w-14 text-xl"
            }`}
            style={{ background: gradientFor(index) }}
          >
            {initialOf(initialSource)}
          </div>
        )}

        {/* 文字区 */}
        <div className="min-w-0 flex-1">
          <div className="flex flex-wrap items-center gap-2">
            <span
              className={`truncate font-bold text-text-primary ${
                isListView ? "text-sm" : "text-base"
              }`}
            >
              {profile.name}
            </span>
            {profile.active && (
              <span className="shrink-0 rounded-full bg-ok/15 px-2 py-0.5 text-[11px] font-bold text-ok">
                ● {t.localAccountBadge}
              </span>
            )}
            {quota?.plan_name && (
              <span
                className={`shrink-0 rounded-full px-2 py-0.5 text-[11px] font-bold ${planBadgeClass(
                  quota.plan_status
                )}`}
                title={quota.plan_description || ""}
              >
                {quota.plan_name}
              </span>
            )}
          </div>
          {/* 副标题 */}
          <div className="mt-1 flex flex-wrap items-center gap-x-2 gap-y-0.5">
            <span className="truncate text-xs text-text-secondary">{sub}</span>
            {dateText && (
              <>
                <span className="text-text-muted">·</span>
                <span
                  className={`inline-flex items-center gap-1 text-xs ${dateColor}`}
                >
                  <CalendarClock size={11} />
                  {dateText}
                </span>
              </>
            )}
          </div>
        </div>

        {/* 操作区 */}
        <div className={`flex shrink-0 items-center ${isListView ? "gap-1" : "gap-2"}`}>
          {profile.active ? (
            <span className="flex items-center gap-1.5 rounded-lg bg-ok/15 px-3 py-2 text-xs font-bold text-ok">
              <span className="h-1.5 w-1.5 rounded-full bg-ok" /> {t.localAccountBadge}
            </span>
          ) : (
            <button
              disabled={busy || switchDisabled}
              aria-label={t.switchAccount}
              onClick={(e) => {
                e.stopPropagation();
                onSwitch(profile.id);
              }}
              className={`focus-ring flex items-center gap-1.5 rounded-lg bg-accent font-bold text-white shadow transition enabled:hover:bg-accent-hover active:scale-[0.97] disabled:cursor-not-allowed disabled:opacity-50 disabled:active:scale-100 ${
                isListView ? "px-3 py-1.5 text-xs" : "px-4 py-2 text-sm"
              }`}
            >
              {t.switch}
            </button>
          )}

          <button
            onClick={(e) => {
              e.stopPropagation();
              onRefreshQuota(profile.id);
            }}
            title={t.refreshQuota}
            aria-busy={quotaLoading}
            className="focus-ring flex h-9 w-9 items-center justify-center rounded-lg text-text-secondary transition hover:bg-base-cardhover hover:text-text-primary active:scale-[0.92]"
          >
            <RefreshCw size={15} className={quotaLoading ? "animate-spin" : ""} />
          </button>

          <div className="relative" onBlur={(e) => {
            if (!e.currentTarget.contains(e.relatedTarget)) setMenuOpen(false);
          }} onKeyDown={(e) => {
            if (e.key === "Escape" && menuOpen) {
              e.stopPropagation();
              setMenuOpen(false);
              menuTrigger.current?.focus();
            }
          }}>
            <button
              ref={menuTrigger}
              onClick={(e) => {
                e.stopPropagation();
                setMenuOpen((v) => !v);
              }}
              title={t.more}
              aria-expanded={menuOpen}
              className="focus-ring flex h-9 w-9 items-center justify-center rounded-lg text-text-secondary transition hover:bg-base-cardhover hover:text-text-primary active:scale-[0.92]"
            >
              <MoreVertical size={18} />
            </button>
            {menuOpen && (
              <div className="fade-in absolute right-0 top-11 z-40 w-36 overflow-hidden rounded-xl border border-base-border bg-base-card py-1 shadow-2xl">
                <button
                  onClick={() => {
                    menuTrigger.current?.focus();
                    setMenuOpen(false);
                    onRename(profile.id);
                  }}
                  className="focus-ring flex w-full items-center gap-2 px-3 py-2 text-sm text-text-primary transition hover:bg-base-cardhover"
                >
                  <Pencil size={14} /> {t.rename}
                </button>
                <button
                  onClick={() => {
                    menuTrigger.current?.focus();
                    setMenuOpen(false);
                    onExport(profile.id);
                  }}
                  className="focus-ring flex w-full items-center gap-2 px-3 py-2 text-sm text-text-primary transition hover:bg-base-cardhover"
                >
                  <Upload size={14} /> {t.exportJson}
                </button>
                <button
                  onClick={() => {
                    menuTrigger.current?.focus();
                    setMenuOpen(false);
                    onDelete(profile.id);
                  }}
                  className="focus-ring flex w-full items-center gap-2 px-3 py-2 text-sm text-danger transition hover:bg-danger/10"
                >
                  <Trash2 size={14} /> {t.deleteProfile}
                </button>
              </div>
            )}
          </div>
        </div>
      </div>

      {/* 底部：额度条 */}
      {showQuota ? (
        <div
          className={`flex flex-col gap-1.5 border-t border-base-border/70 ${
            isListView ? "pt-2" : "pt-3"
          }`}
        >
          {quota!.balances.map((b, i) => (
            <QuotaBar key={`${b.show_name}-${i}`} item={b} />
          ))}
          {showQuotaLoading ? (
            <div className="text-[11px] font-medium text-text-secondary">
              {t.quotaLoadingLabel}
            </div>
          ) : quotaErr ? (
            <div
              className={`text-[11px] font-medium ${quotaErr.className}`}
              title={quotaErr?.title || ""}
            >
              {quotaErr.text}
            </div>
          ) : refreshOk ? (
            <div className="text-[11px] font-medium text-ok">{t.quotaRefreshOk}</div>
          ) : null}
        </div>
      ) : showQuotaLoading ? (
        <div className="border-t border-base-border/70 pt-2 text-[11px] font-medium text-text-secondary">
          {t.quotaLoadingLabel}
        </div>
      ) : quotaErr ? (
        <div
          className={`border-t border-base-border/70 pt-2 text-[11px] font-medium ${quotaErr.className}`}
          title={quotaErr?.title || ""}
        >
          {quotaErr.text}
        </div>
      ) : refreshOk ? (
        <div className="border-t border-base-border/70 pt-2 text-[11px] font-medium text-ok">
          {t.quotaRefreshOk}
        </div>
      ) : null}
    </div>
  );
}

export default memo(AccountCard);
