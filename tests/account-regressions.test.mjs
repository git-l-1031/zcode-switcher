import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { build } from "esbuild";
import { JSDOM } from "jsdom";

const packageVersion = JSON.parse(readFileSync(new URL("../package.json", import.meta.url), "utf8")).version;
const nativeModules = {
  "api/core": "export const invoke = (...args) => window.fixture.invoke(...args);",
  "api/window": "export const getCurrentWindow = () => window.fixture.nativeWindow; export class LogicalSize { constructor(width, height) { Object.assign(this, { width, height }); } }",
  "api/app": `export const getVersion = async () => ${JSON.stringify(packageVersion)};`,
  "plugin-dialog": "export const open = async () => null; export const save = async () => null;",
  "plugin-opener": "export const openUrl = async () => {};",
  "plugin-updater": "export const check = async () => null;",
  "plugin-process": "export const relaunch = async () => {};",
};
const bundle = (await build({
  stdin: {
    contents: 'export { default as App } from "./src/App"; export { useStore } from "./src/store"; export { planExpiration } from "./src/lib/planExpiration"; export { act, createElement } from "react"; export { createRoot } from "react-dom/client";',
    resolveDir: process.cwd(), loader: "ts",
  },
  bundle: true, write: false, format: "iife", globalName: "Fixture",
  loader: { ".png": "empty" },
  define: { "process.env.NODE_ENV": '"development"' },
  plugins: [{
    name: "mock-tauri",
    setup(builder) {
      builder.onResolve({ filter: /^@tauri-apps\// }, ({ path }) => ({
        path: path.slice("@tauri-apps/".length), namespace: "mock-tauri",
      }));
      builder.onLoad({ filter: /.*/, namespace: "mock-tauri" }, ({ path }) => {
        assert.ok(nativeModules[path], "Missing native mock: " + path);
        return { contents: nativeModules[path] };
      });
    },
  }],
})).outputFiles[0].text;

const profile = (id, name, active = false) => ({
  id, name, active, email: id + "@example.invalid",
  phone: "", user_id: id, short_id: id, avatar: "",
  cred_hash: "fixture-v1", cred_file: "fixture.json", created_at: 0, updated_at: 0,
});
const quota = (remaining = 700_000, endsAt = null) => ({
  plan_name: "Fixture plan", plan_description: null, plan_status: "active", plan_ends_at: endsAt,
  balances: [
    { show_name: "GLM-5.4", total_units: 1_000_000, used_units: 100_000, remaining_units: remaining, unit_type: null, period: null },
    { show_name: "Weekly usage", total_units: 100, used_units: 10, remaining_units: 90, unit_type: "points", period: "weekly" },
    { show_name: "Monthly MCP", total_units: 100, used_units: 20, remaining_units: 80, unit_type: "calls", period: "monthly" },
  ],
});
const current = (profile) => ({
  credential_state: profile ? "ready" : "missing", logged_in: !!profile,
  current_username: profile?.name ?? "", current_email: profile?.email ?? "", current_phone: "",
  active_profile_id: profile?.id ?? null, active_profile_name: profile?.name ?? null,
});

async function mount(t, { profiles = [], settings = {}, native = {} } = {}) {
  const dom = new JSDOM('<html lang="en"><body><div id="root"></div></body></html>', {
    url: "https://fixture.invalid/", runScripts: "outside-only", pretendToBeVisual: true,
  });
  const w = dom.window;
  const doc = w.document;
  w.IS_REACT_ACT_ENVIRONMENT = true;
  w.MessageChannel = class {
    constructor() {
      this.port1 = { onmessage: null };
      this.port2 = { postMessage: (data) => setTimeout(() => this.port1.onmessage?.({ data }), 0) };
    }
  };
  const invocations = [];
  const state = { profiles, activation: "local_only", ...native };
  let now = 1_790_000_000_000;
  let seq = 0;
  const timers = new Map();
  w.Date.now = () => now;
  w.setTimeout = (f, ms) => {
    timers.set(++seq, { f, due: now + ms });
    return seq;
  };
  w.clearTimeout = (id) => timers.delete(id);
  w.fetch = async () => ({ ok: true, json: async () => ({ enabled: true, notices: [] }) });
  for (const [key, value] of Object.entries({ "zcs:language": "en", ...settings })) {
    w.localStorage.setItem(key, value);
  }
  w.fixture = {
    nativeWindow: Object.fromEntries(
      ["setBackgroundColor", "setMinSize", "setAlwaysOnTop", "setResizable", "setDecorations", "setShadow", "setSize", "center"].map(
        (method) => [method, async (args) => { invocations.push({ cmd: method, args }); }],
      ),
    ),
    async invoke(cmd, args) {
      invocations.push({ cmd, args });
      switch (cmd) {
        case "list_profiles": return state.profiles.map((p) => ({ ...p }));
        case "current_status": return state.current ?? current(state.profiles.find((p) => p.active));
        case "oauth_available": return false;
        case "fetch_quota": return state.fetchQuota ? state.fetchQuota(args.id) : quota();
        case "capture_current": return state.profiles.find((p) => p.active);
        case "switch_to": {
          state.profiles = state.profiles.map((p) => ({ ...p, active: p.id === args.id }));
          return { id: args.id, name: state.profiles.find((p) => p.active).name,
            activation: state.activation, restart_error: state.restartError ?? null };
        }
        case "zcode_launcher_scan": return [];
        case "zcode_launcher_enable": return { modified: 0, already: 0, total: 0 };
        default: throw new Error("Unexpected native command " + cmd);
      }
    },
  };
  w.eval(bundle + "\nwindow.Fixture = Fixture;");
  const { App, useStore, act, createElement, createRoot, planExpiration } = w.Fixture;
  const app = createRoot(doc.getElementById("root"));
  t.after(async () => {
    await act(async () => app.unmount());
    dom.window.close();
  });
  await act(async () => app.render(createElement(App)));
  const calls = (cmd) => invocations.filter((entry) => entry.cmd === cmd);
  const button = (text) => [...doc.querySelectorAll("button")].find(
    (el) => el.title === text || el.textContent.trim() === text || el.getAttribute("aria-label") === text,
  );
  const click = async (target) => {
    const el = typeof target === "string" ? button(target) : target;
    assert.ok(el, "Button not found: " + target);
    await act(async () => { el.focus(); el.click(); });
  };
  const key = async (value, options = {}) => act(async () => {
    doc.activeElement.dispatchEvent(new w.KeyboardEvent("keydown", {
      key: value, bubbles: true, cancelable: true, ...options,
    }));
  });
  const advance = async (ms) => {
    const end = now + ms;
    for (;;) {
      const next = [...timers.entries()].filter(([, v]) => v.due <= end).sort((a, b) => a[1].due - b[1].due)[0];
      if (!next) break;
      const [id, timer] = next;
      timers.delete(id);
      now = timer.due;
      await act(async () => timer.f());
    }
    now = end;
  };
  const resumeAfterPause = (ms) => act(async () => {
    now += ms;
    w.dispatchEvent(new w.Event("focus"));
    doc.dispatchEvent(new w.Event("visibilitychange"));
  });
  return { w, doc, state, store: useStore, planExpiration, act, calls, click, button, key, advance, resumeAfterPause };
}

test("active-quota updates do not starve the scheduled batch", async (t) => {
  const app = await mount(t, { profiles: [profile("active", "Active", true), profile("standby", "Standby")] });
  const startup = app.calls("fetch_quota").length;
  await app.advance(21 * 60_000);
  const ids = app.calls("fetch_quota").slice(startup).map(({ args }) => args.id);
  assert.equal(ids.filter((id) => id === "standby").length, 2);
  assert.ok(ids.filter((id) => id === "active").length >= 21);
});

test("focus and visibility after sleep run one overdue batch and respect the disabled interval", async (t) => {
  const app = await mount(t, { profiles: [profile("a", "Alpha", true), profile("b", "Beta")] });
  const start = app.calls("fetch_quota").length;
  await app.resumeAfterPause(42 * 60_000);
  const ids = app.calls("fetch_quota").slice(start).map(({ args }) => args.id);
  assert.deepEqual(ids, ["a", "b"]);
  await app.act(async () => app.store.getState().setQuotaRefreshIntervalMinutes(0));
  const after = app.calls("fetch_quota").length;
  await app.resumeAfterPause(42 * 60_000);
  assert.deepEqual(app.calls("fetch_quota").slice(after).map(({ args }) => args.id), ["a"]);
});

test("quota requests coalesce, and results for replaced credentials are ignored", async (t) => {
  const app = await mount(t, { profiles: [profile("a", "Alpha", true)] });
  const pending = [];
  app.state.fetchQuota = () => new Promise((resolve, reject) => pending.push({ resolve, reject }));
  let request;
  await app.act(async () => {
    request = app.store.getState().refreshQuota("a");
    assert.strictEqual(app.store.getState().refreshQuota("a"), request);
  });
  assert.equal(pending.length, 1);
  assert.equal(app.store.getState().loadingQuota.a, true);
  app.state.profiles[0] = { ...app.state.profiles[0], cred_hash: "replaced" };
  await app.act(async () => app.store.getState().refresh(true, true));
  await app.act(async () => { void app.store.getState().refreshQuota("a"); });
  assert.equal(pending.length, 2);
  await app.act(async () => { pending[0].resolve(quota(5)); await request; });
  assert.equal(app.store.getState().quotas.a, undefined);
  assert.equal(app.store.getState().loadingQuota.a, true);
  await app.act(async () => pending[1].resolve(quota(123)));
  const loaded = app.store.getState().quotas.a;
  assert.equal(loaded.balances[0].remaining_units, 123);
  assert.equal(app.store.getState().loadingQuota.a, undefined);
  await app.advance(5000);
  await app.act(async () => { void app.store.getState().refreshQuota("a"); });
  await app.act(async () => pending[2].reject(new Error("fixture offline")));
  assert.equal(app.store.getState().quotas.a.fetched_at, loaded.fetched_at);
  assert.equal(app.store.getState().quotas.a.balances[0].remaining_units, 123);
  assert.match(app.store.getState().quotas.a.error, /offline/);
});

test("re-saving the current account opens update, preserves its name and restores focus", async (t) => {
  const app = await mount(t, { profiles: [profile("a", "Alpha", true)] });
  const saveCurrent = app.button("Save current account");
  await app.click(saveCurrent);
  const dialog = app.doc.querySelector('[role="dialog"]');
  assert.equal(dialog.getAttribute("aria-label"), "Update saved account");
  assert.equal(app.doc.activeElement.value, "Alpha");
  const confirm = app.button("Update profile");
  await app.click(confirm);
  assert.equal(app.calls("capture_current").length, 1);
  assert.equal(app.calls("capture_current")[0].args.name, "Alpha");
  assert.equal(app.doc.activeElement, saveCurrent);
});

test("new protected credentials are explained without allowing save or switch", async (t) => {
  const app = await mount(t, {
    profiles: [profile("a", "Alpha")],
    native: { current: { ...current(), credential_state: "unsupported_format" } },
  });
  assert.match(app.doc.body.textContent, /protected ZCode credential format/);
  assert.equal(app.button("Save current account").disabled, true);
  assert.equal(app.button("Switch account").disabled, true);
  await app.click("List view");
  assert.equal(app.button("Switch account").disabled, true);
  assert.equal(app.calls("capture_current").length, 0);
  assert.equal(app.calls("switch_to").length, 0);
  await app.click("Import account JSON / bundle");
  const oauth = [...app.doc.querySelectorAll("button")].find((el) => el.textContent.startsWith("OAuth login"));
  assert.equal(oauth.disabled, true);
  assert.match(oauth.textContent, /provider-approved/);
});

test("protected empty list points to compatible backups instead of capture", async (t) => {
  const app = await mount(t, {
    native: { current: { ...current(), credential_state: "unsupported_format" } },
  });
  assert.match(app.doc.body.textContent, /import a compatible account backup/);
  assert.doesNotMatch(app.doc.body.textContent, /Sign in to ZCode first, then click|Tip: Settings/);
  assert.equal(app.button("Import account JSON / bundle").disabled, false);
});

test("switch command reports local-only and restart failures without claiming active ZCode", async (t) => {
  const app = await mount(t, {
    profiles: [profile("a", "Alpha", true), profile("b", "Beta")],
    settings: { "zcs:tryNoRestartSwitch": "1" },
  });
  let ok;
  await app.act(async () => { ok = await app.store.getState().switchTo("b"); });
  assert.equal(ok, true);
  assert.equal(app.calls("switch_to")[0].args.tryNoRestart, true);
  assert.match(app.doc.body.textContent, /Wrote the local profile for "Beta"/);
  assert.doesNotMatch(app.doc.querySelector('[role="status"]').textContent, /Switched to.*without restart/);

  app.state.activation = "restart_failed";
  app.state.restartError = "fixture restart error";
  await app.act(async () => {
    app.store.getState().setTryNoRestartSwitch(false);
    app.store.getState().setAutoRestart(true);
    ok = await app.store.getState().switchTo("a");
  });
  assert.equal(ok, true);
  assert.equal(app.calls("switch_to")[1].args.restart, true);
  assert.match(app.doc.body.textContent, /fixture restart error/);
  assert.equal(app.calls("kill_zcode_for_switch").length, 0);
});

test("settings modal traps focus, labels switches, and Escape restores its trigger", async (t) => {
  const app = await mount(t, { settings: { "zcs:autoSwitchModel": "GLM-5.2" } });
  const settings = app.button("Settings");
  await app.click(settings);
  const dialog = app.doc.querySelector('[role="dialog"]');
  assert.equal(dialog.getAttribute("aria-modal"), "true");
  assert.ok(dialog.contains(app.doc.activeElement));
  const first = app.doc.activeElement;
  const switches = [...dialog.querySelectorAll('[role="switch"]')];
  assert.equal(switches.length, 4);
  assert.ok(switches.every((el) => el.getAttribute("aria-label")));
  assert.equal(dialog.querySelector("input[list]").value, "GLM-5.2");
  assert.ok(dialog.textContent.includes(`v ${packageVersion}`));
  assert.deepEqual([...dialog.querySelectorAll("datalist option")].map((el) => el.value), [
    "GLM-5.4", "GLM-5.3", "GLM-5.3-Flash", "GLM-5.2",
  ]);
  await app.key("Tab", { shiftKey: true });
  assert.equal(app.doc.activeElement, [...dialog.querySelectorAll("button")].at(-1));
  await app.key("Tab");
  assert.equal(app.doc.activeElement, first);
  await app.key("Escape");
  assert.equal(app.doc.querySelector('[role="dialog"]'), null);
  assert.equal(app.doc.activeElement, settings);
});

test("capsule clears normal min size before shrinking and restores normal constraints on close", async (t) => {
  const app = await mount(t, { settings: { "zcs:tryNoRestartSwitch": "1", "zcs:floatingWindowMode": "1" } });
  await app.act(async () => new Promise((resolve) => app.w.requestAnimationFrame(() => resolve())));
  assert.equal(app.calls("setMinSize").at(-1).args, null);
  assert.equal(app.calls("setSize").at(-1).args.width, 460);
  await app.click("Exit floating window");
  assert.equal(app.calls("setMinSize").at(-1).args.width, 760);
  assert.equal(app.calls("setSize").at(-1).args.width, 960);
});

test("both account views show all quota rows and respect an explicit zero", async (t) => {
  const app = await mount(t, {
    profiles: [profile("a", "Alpha")],
    native: { fetchQuota: () => quota(0, 1_790_000_000 - 3600) },
  });
  assert.match(app.doc.body.textContent, /Expired/);
  assert.doesNotMatch(app.doc.body.textContent, /Expires today/);
  assert.match(app.doc.body.textContent, /Monthly MCP/);
  const zero = app.doc.querySelector('[title="GLM-5.4"]').parentElement;
  assert.equal(zero.querySelector('[style*="width"]').style.width, "0%");
  await app.click("List view");
  assert.match(app.doc.body.textContent, /Monthly MCP/);
  assert.equal(app.planExpiration(1_790_000_000, 1_790_000_000_000).expired, true);
});
