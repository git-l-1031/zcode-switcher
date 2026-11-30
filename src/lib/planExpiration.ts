export function planExpiration(endsAt: number, now = Date.now()) {
  const date = new Date(endsAt * 1000);
  if (!Number.isFinite(date.getTime())) return null;
  const today = new Date(now);
  // Calendar days, independent of daylight-saving changes or the current time of day.
  const localDay = (value: Date) => Date.UTC(value.getFullYear(), value.getMonth(), value.getDate());
  return {
    expired: date.getTime() <= now,
    daysUntil: (localDay(date) - localDay(today)) / 86_400_000,
    date,
  };
}
