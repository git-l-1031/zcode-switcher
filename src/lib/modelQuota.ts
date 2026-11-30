import type { BalanceItem, ProfileView, QuotaInfo } from "./api";

// https://zcode.z.ai/cn/docs/qa#glm-54
export const DEFAULT_AUTO_SWITCH_MODEL = "GLM-5.4";
const MODEL_SUGGESTIONS = [DEFAULT_AUTO_SWITCH_MODEL, "GLM-5.3", "GLM-5.3-Flash"];

function quotaNameKey(name: string): string {
  const key = name.trim().toLowerCase();
  // Normalize spelling only; Flash, Turbo and different generations have distinct quotas.
  return /^glm[\s-]*\d/.test(key) ? key.replace(/^glm[\s-]*/, "glm-") : key;
}

export function modelQuotaOptions(model: string, quotas: Record<string, QuotaInfo>): string[] {
  const names = new Map<string, string>();
  for (const name of [...MODEL_SUGGESTIONS, model, ...Object.values(quotas).flatMap(
    (quota) => quota.error ? [] : quota.balances.map((item) => item.show_name)
  )]) {
    const key = quotaNameKey(name);
    if (key && !names.has(key)) names.set(key, name.trim());
  }
  return [...names.values()];
}

export interface ModelPoolStats {
  totalAccounts: number;
  usedAccounts: number;
  remainingAccounts: number;
  usedUnits: number;
  totalUnits: number;
}

export function findModelBalance(quota: QuotaInfo | undefined, model: string): BalanceItem | undefined {
  const key = quotaNameKey(model);
  if (!key || quota?.error) return undefined;
  return quota?.balances?.find((b) => quotaNameKey(b.show_name) === key);
}

export function modelRemaining(quota: QuotaInfo | undefined, model: string): number | null {
  const item = findModelBalance(quota, model);
  if (!item) return null;
  if (Number.isFinite(item.remaining_units)) return item.remaining_units;
  if (Number.isFinite(item.total_units) && Number.isFinite(item.used_units)) {
    return Math.max(0, item.total_units - item.used_units);
  }
  return null;
}

export function formatQuotaUnits(n: number): string {
  if (!Number.isFinite(n)) return "-";
  const abs = Math.abs(n);
  if (abs >= 1e8) return `${(n / 1e8).toFixed(2)} 亿`;
  if (abs >= 1e4) return `${(n / 1e4).toFixed(2)} 万`;
  return Math.round(n).toLocaleString();
}

export function computeModelPoolStats(
  profiles: ProfileView[],
  quotas: Record<string, QuotaInfo>,
  thresholdWan: number,
  model: string
): ModelPoolStats {
  const thresholdUnits = thresholdWan * 10_000;
  let usedAccounts = 0;
  let usedUnits = 0;
  let rawTotalUnits = 0;
  let usedBelowThresholdUnits = 0;
  let totalAccounts = 0;

  for (const profile of profiles) {
    const quota = quotas[profile.id];
    const item = findModelBalance(quota, model);
    if (!item || modelRemaining(quota, model) === null) continue;
    totalAccounts += 1;

    const total = Number.isFinite(item.total_units) ? Math.max(0, item.total_units) : 0;
    const remaining = Number.isFinite(item.remaining_units)
      ? Math.max(0, item.remaining_units)
      : Math.max(0, total - (Number.isFinite(item.used_units) ? item.used_units : 0));
    const used = Number.isFinite(item.used_units)
      ? Math.max(0, item.used_units)
      : Math.max(0, total - remaining);

    rawTotalUnits += total;
    usedUnits += used;

    if (remaining < thresholdUnits) {
      usedAccounts += 1;
      usedBelowThresholdUnits += thresholdUnits - remaining;
    }
  }

  const totalUnits = Math.max(
    usedUnits,
    rawTotalUnits - totalAccounts * thresholdUnits + usedBelowThresholdUnits
  );

  return {
    totalAccounts,
    usedAccounts,
    remainingAccounts: Math.max(0, totalAccounts - usedAccounts),
    usedUnits,
    totalUnits,
  };
}
