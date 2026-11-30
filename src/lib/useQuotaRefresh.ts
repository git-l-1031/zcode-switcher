import { useEffect } from "react";

export interface RefreshClock {
  now: () => number;
  set: (callback: () => void, delay: number) => number;
  clear: (id: number) => void;
}

export function createQuotaRefreshTimer(interval: number, refresh: () => void, clock: RefreshClock) {
  let deadline = clock.now() + interval;
  let stopped = false;
  let timer: number;

  const runIfDue = () => {
    const now = clock.now();
    if (stopped || now < deadline) return false;
    clock.clear(timer);
    deadline = now + interval;
    timer = clock.set(tick, interval);
    refresh();
    return true;
  };
  const tick = () => {
    if (!stopped && !runIfDue()) timer = clock.set(tick, Math.max(1, deadline - clock.now()));
  };

  timer = clock.set(tick, interval);
  return {
    runIfDue,
    stop: () => { stopped = true; clock.clear(timer); },
  };
}

export function useQuotaRefresh(interval: number, refresh: () => void, resetKey: string | number) {
  useEffect(() => {
    if (interval <= 0) return;
    const timer = createQuotaRefreshTimer(interval, refresh, {
      now: Date.now,
      set: (callback, delay) => window.setTimeout(callback, delay),
      clear: (id) => window.clearTimeout(id),
    });
    const resume = () => {
      if (document.visibilityState !== "hidden") timer.runIfDue();
    };
    window.addEventListener("focus", resume);
    document.addEventListener("visibilitychange", resume);
    return () => {
      timer.stop();
      window.removeEventListener("focus", resume);
      document.removeEventListener("visibilitychange", resume);
    };
  }, [interval, refresh, resetKey]);
}
