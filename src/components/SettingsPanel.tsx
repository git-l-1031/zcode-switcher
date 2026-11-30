import { useEffect, useMemo, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import {
  Download,
  ExternalLink,
  FolderOpen,
  Info,
  ShieldCheck,
  Power,
  Zap,
  Clock,
  Moon,
  Sun,
  Check,
} from "lucide-react";
import { getVersion } from "@tauri-apps/api/app";
import { openUrl } from "@tauri-apps/plugin-opener";
import { relaunch } from "@tauri-apps/plugin-process";
import { check, type DownloadEvent } from "@tauri-apps/plugin-updater";
import { version as packageVersion } from "../../package.json";
import { useStore, type Theme } from "../store";
import { api } from "../lib/api";
import { modelQuotaOptions } from "../lib/modelQuota";
import { formatText, getTexts, type Language } from "../i18n";
import { UpdateModal } from "./Modal";

const PROJECT_HOMEPAGE_URL = "https://github.com/git-l-1031/zcode-switcher";

function Toggle({
  label,
  on,
  onClick,
  disabled,
}: {
  label: string;
  on: boolean;
  onClick: () => void;
  disabled?: boolean;
}) {
  return (
    <button
      role="switch"
      aria-label={label}
      aria-checked={on}
      onClick={onClick}
      disabled={disabled}
      className="focus-ring relative h-6 w-11 rounded-full transition-colors duration-200 disabled:cursor-not-allowed disabled:opacity-50"
      style={{ backgroundColor: on ? "var(--accent)" : "var(--border)" }}
    >
      <span
        className="absolute top-0.5 h-5 w-5 rounded-full bg-white shadow-md transition-all duration-200"
        style={{ left: on ? "22px" : "2px" }}
      />
    </button>
  );
}

function Row({
  icon,
  title,
  desc,
  children,
}: {
  icon?: React.ReactNode;
  title: string;
  desc?: string;
  children?: React.ReactNode;
}) {
  const hasDesc = !!desc;
  return (
    <div
      className={`flex justify-between gap-3 px-5 py-3.5 ${
        hasDesc ? "items-start" : "items-center"
      }`}
    >
      <div className={`flex min-w-0 gap-3 ${hasDesc ? "items-start" : "items-center"}`}>
        {icon && (
          <div className="flex h-7 w-7 shrink-0 items-center justify-center rounded-lg bg-base-cardhover text-text-secondary">
            {icon}
          </div>
        )}
        <div className="min-w-0">
          <div className="text-sm font-semibold text-text-primary">{title}</div>
          {desc && (
            <div className="mt-0.5 text-xs leading-relaxed text-text-muted">
              {desc}
            </div>
          )}
        </div>
      </div>
      <div className={`shrink-0 ${hasDesc ? "pt-0.5" : ""}`}>{children}</div>
    </div>
  );
}

interface ShortcutInfo {
  path: string;
  target: string;
  arguments: string;
  hasFlag?: boolean;
  // 兼容后端字段命名
  has_flag?: boolean;
}

const IS_MACOS = /Macintosh|Mac OS X/.test(navigator.userAgent);

/** 无感切换合并开关：Windows 配置快捷方式，macOS 由 Switcher 增强启动 ZCode。 */
function NoRestartSwitchRow({
  language,
  on,
  setOn,
  toast,
}: {
  language: Language;
  on: boolean;
  setOn: (v: boolean) => void;
  toast: (text: string, kind?: "info" | "success" | "error" | "warn") => void;
}) {
  const t = getTexts(language);
  const [shortcuts, setShortcuts] = useState<ShortcutInfo[] | null>(null);
  const [busy, setBusy] = useState(false);

  const refresh = async () => {
    try {
      const arr = await invoke<ShortcutInfo[]>("zcode_launcher_scan");
      setShortcuts(arr);
    } catch {
      setShortcuts([]);
    }
  };

  useEffect(() => {
    refresh();
  }, []);

  const enabled = (shortcuts ?? []).filter((s) => s.has_flag ?? s.hasFlag).length;
  const total = (shortcuts ?? []).length;

  let status = IS_MACOS ? t.launcherEnhanceStatusNoneMac : t.launcherEnhanceStatusNone;
  if (total > 0) {
    status =
      enabled === total
        ? IS_MACOS
          ? t.launcherEnhanceStatusAllMac
          : formatText(t.launcherEnhanceStatusAll, { total })
        : formatText(t.launcherEnhanceStatusPartial, { enabled, total });
  }

  const desc = `${IS_MACOS ? t.noRestartDescMac : t.noRestartDesc}\n${status}`;

  const handleToggle = async () => {
    if (busy) return;
    if (on) {
      setOn(false);
      return;
    }
    setBusy(true);
    try {
      const res = await invoke<{ modified: number; already: number; total: number }>(
        "zcode_launcher_enable"
      );
      if (res.total === 0) {
        toast(
          IS_MACOS ? t.launcherEnhanceNoneFoundToastMac : t.launcherEnhanceNoneFoundToast,
          "warn"
        );
      } else if (res.modified + res.already > 0) {
        setOn(true);
        if (IS_MACOS) {
          toast(t.launcherEnhanceEnabledToastMac, "info");
        } else if (res.modified > 0) {
          toast(formatText(t.launcherEnhanceEnabledToast, res), "info");
        }
      } else {
        toast(formatText(t.launcherEnhanceFailedToast, { error: status }), "warn");
      }
      await refresh();
    } catch (e) {
      toast(formatText(t.launcherEnhanceFailedToast, { error: String(e) }), "error");
    } finally {
      setBusy(false);
    }
  };

  const handleRestore = async () => {
    if (busy) return;
    setBusy(true);
    try {
      const restored = await invoke<number>("zcode_launcher_disable");
      setOn(false);
      toast(
        IS_MACOS
          ? t.launcherEnhanceDisabledToastMac
          : formatText(t.launcherEnhanceDisabledToast, { restored }),
        "success"
      );
      await refresh();
    } catch (e) {
      toast(formatText(t.launcherEnhanceFailedToast, { error: String(e) }), "error");
    } finally {
      setBusy(false);
    }
  };

  return (
    <Row icon={<Zap size={15} />} title={t.noRestartTitle} desc={desc}>
      <div className="flex flex-col items-end gap-1.5">
        <Toggle label={t.noRestartTitle} on={on} onClick={handleToggle} disabled={busy} />
        {enabled > 0 && (
          <button
            onClick={handleRestore}
            disabled={busy}
            className="focus-ring rounded-lg border border-base-border bg-base-card px-2.5 py-1 text-[11px] text-text-secondary transition hover:bg-base-cardhover active:scale-[0.97] disabled:opacity-50"
          >
            {IS_MACOS ? t.launcherEnhanceDisableMac : t.launcherEnhanceDisable}
          </button>
        )}
      </div>
    </Row>
  );
}

function SectionTitle({ children }: { children: React.ReactNode }) {
  return (
    <div className="px-5 pb-1 pt-4 text-[11px] font-bold uppercase tracking-wider text-text-muted">
      {children}
    </div>
  );
}

function ActionButton({
  icon,
  label,
  onClick,
  disabled,
}: {
  icon: React.ReactNode;
  label: string;
  onClick: () => void;
  disabled?: boolean;
}) {
  return (
    <button
      onClick={onClick}
      disabled={disabled}
      className="focus-ring flex items-center gap-1.5 rounded-lg border border-base-border bg-base-card px-3 py-1.5 text-xs font-bold text-text-primary transition hover:bg-base-cardhover active:scale-[0.97] disabled:opacity-40 disabled:active:scale-100"
    >
      {icon}
      <span className="max-w-28 truncate">{label}</span>
    </button>
  );
}

/** 主题选项卡片 */
function ThemeOption({
  active,
  label,
  icon,
  onClick,
  previewTheme,
}: {
  active: boolean;
  label: string;
  icon: React.ReactNode;
  onClick: () => void;
  previewTheme: Theme;
}) {
  const isDarkPreview = previewTheme === "dark";
  const previewColors = isDarkPreview
    ? {
        bg: "#111317",
        panel: "#1a1d24",
        rail: "#2a2e38",
        text: "#9aa0b0",
        accent: "#14b8a6",
      }
    : {
        bg: "#f6f7f9",
        panel: "#ffffff",
        rail: "#d9dde5",
        text: "#5b6170",
        accent: "#0d9488",
      };

  return (
    <button
      onClick={onClick}
      title={label}
      className={`focus-ring relative flex flex-1 flex-col items-center gap-2 rounded-xl border-2 px-3 py-3 transition active:scale-[0.98] ${
        active
          ? "border-accent bg-accent-soft"
          : "border-base-border bg-base-card hover:bg-base-cardhover"
      }`}
    >
      {/* 预览色块 */}
      <div
        className="flex h-10 w-full items-center justify-center overflow-hidden rounded-lg"
        style={{
          background: previewColors.bg,
          border: `1px solid ${previewColors.rail}`,
        }}
      >
        <div
          className="flex h-6 w-16 items-center gap-1.5 rounded-md px-2"
          style={{ background: previewColors.panel }}
        >
          <span
            className="h-3 w-3 shrink-0 rounded-full"
            style={{ background: previewColors.accent }}
          />
          <span
            className="h-1.5 flex-1 rounded-full"
            style={{ background: previewColors.text }}
          />
        </div>
      </div>
      <div className="flex items-center gap-1.5 text-xs font-bold text-text-primary">
        {icon}
        {label}
      </div>
      {active && (
        <span className="absolute right-2 top-2 flex h-4 w-4 items-center justify-center rounded-full bg-accent text-white">
          <Check size={10} strokeWidth={3} />
        </span>
      )}
    </button>
  );
}

export default function SettingsPanel() {
  const {
    quotaRefreshIntervalMinutes,
    setQuotaRefreshIntervalMinutes,
    activeQuotaRefreshIntervalMinutes,
    setActiveQuotaRefreshIntervalMinutes,
    autoSwitchEnabled,
    setAutoSwitchEnabled,
    autoSwitchModel,
    setAutoSwitchModel,
    autoSwitchThresholdWan,
    setAutoSwitchThresholdWan,
    quotas,
    autoRestart,
    setAutoRestart,
    tryNoRestartSwitch,
    setTryNoRestartSwitch,
    theme,
    setTheme,
    floatingWindowMode,
    setFloatingWindowMode,
    language,
    toast,
  } = useStore();
  const t = getTexts(language);
  const [modelDraft, setModelDraft] = useState(autoSwitchModel);
  const [thresholdDraft, setThresholdDraft] = useState(String(autoSwitchThresholdWan));
  useEffect(() => setModelDraft(autoSwitchModel), [autoSwitchModel]);
  useEffect(() => setThresholdDraft(String(autoSwitchThresholdWan)), [autoSwitchThresholdWan]);
  const modelOptions = useMemo(() => modelQuotaOptions(autoSwitchModel, quotas), [autoSwitchModel, quotas]);

  const setUpdateAvailable = useStore((s) => s.setUpdateAvailable);

  const [version, setVersion] = useState(`v ${packageVersion}`);
  const [checkingUpdate, setCheckingUpdate] = useState(false);
  const [updateModal, setUpdateModal] = useState<
    | {
        title: string;
        message: string;
        confirmText: string;
        downloading: boolean;
        progress: number | null;
        resolve: ((ok: boolean) => void) | null;
      }
    | null
  >(null);

  useEffect(() => {
    getVersion()
      .then((appVersion) => setVersion(`v ${appVersion}`))
      .catch(() => {});
  }, []);

  const handleCheckUpdate = async () => {
    if (checkingUpdate) return;
    setCheckingUpdate(true);
    try {
      const update = await check();
      if (!update) {
        setUpdateAvailable(false);
        toast(t.updateNoUpdate, "success");
        return;
      }
      setUpdateAvailable(true);
      const releaseNotes = (update.body || "").trim() || t.updateNoNotes;
      const confirmed = await new Promise<boolean>((resolve) => {
        setUpdateModal({
          title: t.updateAvailableTitle,
          message: formatText(t.updateAvailableBody, {
            version: update.version,
            body: releaseNotes,
          }),
          confirmText: t.downloadInstall,
          downloading: false,
          progress: null,
          resolve,
        });
      });
      if (!confirmed) {
        setUpdateModal(null);
        return;
      }

      setUpdateModal((m) =>
        m ? { ...m, downloading: true, progress: 0, resolve: null } : m
      );

      let downloaded = 0;
      let total = 0;
      await update.downloadAndInstall((event: DownloadEvent) => {
        if (event.event === "Started") {
          downloaded = 0;
          total = event.data.contentLength ?? 0;
          setUpdateModal((m) =>
            m ? { ...m, downloading: true, progress: total > 0 ? 0 : null } : m
          );
        } else if (event.event === "Progress") {
          downloaded += event.data.chunkLength;
          if (total > 0) {
            const percent = Math.min(
              100,
              Math.round((downloaded / total) * 100)
            );
            setUpdateModal((m) =>
              m ? { ...m, downloading: true, progress: percent } : m
            );
          }
        } else {
          // 下载完成：进度填满 → 关弹窗 → 重启安装
          setUpdateModal((m) =>
            m ? { ...m, downloading: true, progress: 100 } : m
          );
        }
      });
      setUpdateModal(null);
      await relaunch();
    } catch (e) {
      setUpdateModal(null);
      toast(formatText(t.updateCheckFailed, { error: String(e) }), "error");
    } finally {
      setCheckingUpdate(false);
    }
  };

  return (
    <div className="flex flex-col divide-y divide-base-border/70">
      <SectionTitle>{t.appearance}</SectionTitle>

      <div className="flex gap-2.5 px-5 py-4">
        <ThemeOption
          active={theme === "light"}
          label={t.light}
          icon={<Sun size={13} />}
          onClick={() => setTheme("light" as Theme)}
          previewTheme="light"
        />
        <ThemeOption
          active={theme === "dark"}
          label={t.dark}
          icon={<Moon size={13} />}
          onClick={() => setTheme("dark" as Theme)}
          previewTheme="dark"
        />
      </div>

      <SectionTitle>{t.switching}</SectionTitle>

      <NoRestartSwitchRow
        language={language}
        on={tryNoRestartSwitch}
        setOn={setTryNoRestartSwitch}
        toast={toast}
      />

      <Row
        icon={<Zap size={15} />}
        title={t.floatingWindowTitle}
        desc={
          tryNoRestartSwitch
            ? formatText(t.floatingWindowDesc, { model: autoSwitchModel })
            : t.floatingWindowDescDisabled
        }
      >
        <Toggle
          label={t.floatingWindowTitle}
          on={floatingWindowMode}
          onClick={() => setFloatingWindowMode(!floatingWindowMode)}
          disabled={!tryNoRestartSwitch}
        />
      </Row>

      <Row
        icon={<Power size={15} />}
        title={t.autoRestartTitle}
        desc={
          tryNoRestartSwitch
            ? t.autoRestartDescNoRestart
            : t.autoRestartDescDefault
        }
      >
        <Toggle
          label={t.autoRestartTitle}
          on={autoRestart}
          onClick={() => setAutoRestart(!autoRestart)}
          disabled={tryNoRestartSwitch}
        />
      </Row>

      <SectionTitle>{t.quota}</SectionTitle>

      <Row
        icon={<Zap size={15} />}
        title={t.glmAutoTitle}
        desc={t.glmAutoDesc}
      >
        <Toggle
          label={t.glmAutoTitle}
          on={autoSwitchEnabled}
          onClick={() => setAutoSwitchEnabled(!autoSwitchEnabled)}
        />
      </Row>

      <Row
        icon={<Zap size={15} />}
        title={t.autoSwitchModelTitle}
        desc={t.autoSwitchModelDesc}
      >
        <input
          aria-label={t.autoSwitchModelTitle}
          list="auto-switch-models"
          value={modelDraft}
          placeholder={t.autoSwitchModelPlaceholder}
          onChange={(e) => setModelDraft(e.currentTarget.value)}
          onBlur={() => {
            const model = modelDraft.trim() || autoSwitchModel;
            setAutoSwitchModel(model);
            setModelDraft(model);
          }}
          onKeyDown={(e) => { if (e.key === "Enter") e.currentTarget.blur(); }}
          className="focus-ring h-8 w-44 rounded-lg border border-base-border bg-base-card px-2 text-sm text-text-primary outline-none transition hover:bg-base-cardhover"
        />
        <datalist id="auto-switch-models">
          {modelOptions.map((model) => <option key={model} value={model} />)}
        </datalist>
      </Row>

      <Row
        icon={<Clock size={15} />}
        title={t.glmThresholdTitle}
        desc={formatText(t.glmThresholdDesc, { model: autoSwitchModel })}
      >
        <div className="flex items-center gap-2">
          <input
            type="number"
            aria-label={t.glmThresholdTitle}
            min={0.01}
            step={0.01}
            value={thresholdDraft}
            onChange={(e) => setThresholdDraft(e.currentTarget.value)}
            onBlur={() => {
              setAutoSwitchThresholdWan(Number(thresholdDraft));
              setThresholdDraft(String(useStore.getState().autoSwitchThresholdWan));
            }}
            onKeyDown={(e) => { if (e.key === "Enter") e.currentTarget.blur(); }}
            className="focus-ring h-8 w-20 rounded-lg border border-base-border bg-base-card px-2 text-right text-sm font-semibold text-text-primary outline-none transition hover:bg-base-cardhover"
          />
          <span className="text-xs font-medium text-text-muted">{t.tenThousandUnit}</span>
        </div>
      </Row>

      <Row
        icon={<Clock size={15} />}
        title={t.activeRefreshTitle}
        desc={autoSwitchEnabled ? t.activeRefreshDescAuto : t.activeRefreshDesc}
      >
        <select
          aria-label={t.activeRefreshTitle}
          value={activeQuotaRefreshIntervalMinutes}
          onChange={(e) =>
            setActiveQuotaRefreshIntervalMinutes(Number(e.currentTarget.value))
          }
          disabled={autoSwitchEnabled}
          className="focus-ring h-8 rounded-lg border border-base-border bg-base-card px-2 text-sm font-semibold text-text-primary outline-none transition hover:bg-base-cardhover disabled:opacity-50"
        >
          {[1, 2, 3, 4, 5].map((minute) => (
            <option key={minute} value={minute}>
              {formatText(t.minuteOption, { count: minute })}
            </option>
          ))}
        </select>
      </Row>

      <Row
        icon={<Clock size={15} />}
        title={t.timedRefreshTitle}
        desc={t.timedRefreshDesc}
      >
        <div className="flex items-center gap-2">
          <input
            type="number"
            aria-label={t.timedRefreshTitle}
            min={0}
            max={1440}
            step={1}
            value={quotaRefreshIntervalMinutes}
            onChange={(e) =>
              setQuotaRefreshIntervalMinutes(Number(e.currentTarget.value))
            }
            className="focus-ring h-8 w-20 rounded-lg border border-base-border bg-base-card px-2 text-right text-sm font-semibold text-text-primary outline-none transition hover:bg-base-cardhover"
          />
          <span className="text-xs font-medium text-text-muted">{t.minutesUnit}</span>
        </div>
      </Row>

      <SectionTitle>{t.data}</SectionTitle>

      <Row
        icon={<FolderOpen size={15} />}
        title={t.configDir}
        desc={t.configDirDesc}
      >
        <ActionButton
          icon={<FolderOpen size={13} />}
          label={t.open}
          onClick={() =>
            api
              .openConfigDir()
              .catch((e) =>
                toast(formatText(t.configOpenFailed, { error: String(e) }), "error")
              )
          }
        />
      </Row>

      <SectionTitle>{t.about}</SectionTitle>

      <Row icon={<Info size={15} />} title={formatText(t.version, { version })}>
        <ActionButton
          icon={
            <Download
              size={13}
              className={checkingUpdate ? "animate-pulse" : ""}
            />
          }
          label={checkingUpdate ? t.checkingUpdate : t.checkUpdate}
          onClick={handleCheckUpdate}
          disabled={checkingUpdate}
        />
      </Row>

      <Row
        icon={<ExternalLink size={15} />}
        title={t.projectHomepage}
        desc={PROJECT_HOMEPAGE_URL}
      >
        <ActionButton
          icon={<ExternalLink size={13} />}
          label={t.open}
          onClick={() =>
            openUrl(PROJECT_HOMEPAGE_URL).catch((e) =>
              toast(formatText(t.projectHomepageOpenFailed, { error: String(e) }), "error")
            )
          }
        />
      </Row>

      <div className="px-5 py-4 text-[11px] leading-relaxed text-text-muted">
        <div className="mb-2 flex items-center gap-1.5 text-text-secondary">
          <ShieldCheck size={13} /> {t.localFirst}
        </div>
        {t.privacyBeforePath}{" "}
        <code className="rounded bg-base-cardhover px-1 py-0.5">
          ~/.zcode/v2
        </code>{" "}
        {t.privacyAfterPath}
      </div>

      {updateModal && (
        <UpdateModal
          title={updateModal.title}
          message={updateModal.message}
          confirmText={updateModal.confirmText}
          downloading={updateModal.downloading}
          progress={updateModal.progress}
          language={language}
          onYes={() => updateModal.resolve?.(true)}
          onClose={() => updateModal.resolve?.(false)}
        />
      )}

    </div>
  );
}
