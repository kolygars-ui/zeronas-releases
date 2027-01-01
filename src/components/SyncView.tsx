import { useEffect, useRef, useState } from "react";
import { api, errorText, formatBytes } from "../api";
import type {
  PublicConfig,
  SyncActive,
  SyncJob,
  SyncMode,
  SyncProgress,
  SyncSummary,
} from "../types";
import FolderPickerDialog from "./FolderPickerDialog";

interface Props {
  android: boolean;
  config: PublicConfig;
  onConfigChange: (config: PublicConfig) => void;
}

const MODE_OPTIONS: { value: SyncMode; label: string }[] = [
  { value: "upload_manual", label: "Только по кнопке: локальная → NAS" },
  { value: "download_manual", label: "Только по кнопке: NAS → локальная" },
  { value: "upload_auto", label: "Автоматически: локальная → NAS" },
  { value: "download_auto", label: "Автоматически: NAS → локальная" },
  {
    value: "mirror_auto",
    label: "Автоматически: одинаково в обе стороны",
  },
];

const INTERVAL_OPTIONS = [1, 5, 15, 30, 60, 180, 360, 720, 1440];

function folderName(path: string): string {
  return path
    .split(/[\\/]/)
    .map((part) => part.trim())
    .filter(Boolean)
    .pop() ?? "";
}

function modeLabel(mode: SyncMode): string {
  return MODE_OPTIONS.find((option) => option.value === mode)?.label ?? mode;
}

function intervalLabel(minutes: number): string {
  if (minutes % 1440 === 0) return `${minutes / 1440} дн.`;
  if (minutes % 60 === 0) return `${minutes / 60} ч.`;
  return `${minutes} мин.`;
}

function formatDateTime(seconds: number): string {
  if (!seconds) return "";
  return new Date(seconds * 1000).toLocaleString("ru-RU");
}

function phaseLabel(phase: string): string {
  switch (phase) {
    case "starting":
      return "Подготовка";
    case "upload":
      return "Загрузка на NAS";
    case "download":
      return "Скачивание с NAS";
    case "delete":
      return "Удаление";
    case "gallery":
      return "Галерея";
    case "android":
      return "Android → NAS";
    case "done":
      return "Завершение";
    default:
      return phase || "Выполняется";
  }
}

function runLabel(job: SyncJob): string {
  if (job.mode === "upload_manual") return "Синхронизировать на NAS";
  if (job.mode === "download_manual") return "Синхронизировать с NAS";
  return "Запустить сейчас";
}

export default function SyncView({ android, config, onConfigChange }: Props) {
  const [label, setLabel] = useState("");
  const [remote, setRemote] = useState("");
  const [remotePickerOpen, setRemotePickerOpen] = useState(false);
  const [localPath, setLocalPath] = useState("");
  const [treeUri, setTreeUri] = useState(config.androidTreeUri ?? "");
  const [treeName, setTreeName] = useState("");
  const [mode, setMode] = useState<SyncMode>("upload_manual");
  const [intervalMinutes, setIntervalMinutes] = useState(15);
  const [deleteEnabled, setDeleteEnabled] = useState(false);
  const [editingId, setEditingId] = useState("");
  const [error, setError] = useState("");
  const [info, setInfo] = useState("");
  const [busy, setBusy] = useState(false);
  const [runningId, setRunningId] = useState("");
  const [progress, setProgress] = useState<SyncProgress | null>(null);
  const [summary, setSummary] = useState<SyncSummary | null>(null);
  const [activeSync, setActiveSync] = useState<SyncActive | null>(null);
  const activeRef = useRef<SyncActive | null>(null);

  useEffect(() => {
    setTreeUri(config.androidTreeUri ?? "");
  }, [config.androidTreeUri]);

  useEffect(() => {
    let disposed = false;
    const poll = async () => {
      try {
        const active = await api.syncStatus();
        if (disposed) return;
        const hadActive = activeRef.current;
        activeRef.current = active;
        setActiveSync(active);
        if (hadActive && !active) {
          try {
            onConfigChange(await api.getConfig());
          } catch {
            // ignore refresh errors while polling
          }
        }
      } catch {
        // backend may be busy; retry on the next tick
      }
    };
    void poll();
    const timer = window.setInterval(() => void poll(), 1000);
    return () => {
      disposed = true;
      window.clearInterval(timer);
    };
  }, [onConfigChange]);

  const resetForm = () => {
    setEditingId("");
    setLabel("");
    setRemote("");
    setLocalPath("");
    setTreeUri(config.androidTreeUri ?? "");
    setTreeName("");
    setMode("upload_manual");
    setIntervalMinutes(15);
    setDeleteEnabled(false);
  };

  const pickLocal = async () => {
    setError("");
    try {
      const picked = await api.pickLocalFolder();
      if (picked) {
        setLocalPath(picked);
        if (!remote.trim()) setRemote(folderName(picked));
      }
    } catch (cause) {
      setError(errorText(cause));
    }
  };

  const pickAndroid = async () => {
    setError("");
    try {
      const picked = await api.androidPickTree();
      if (picked) {
        const name = picked.split(":").pop() ?? "";
        setTreeUri(picked);
        setTreeName(name);
        if (!remote.trim()) setRemote(folderName(name));
      }
    } catch (cause) {
      setError(errorText(cause));
    }
  };

  const createRemoteFolder = async () => {
    setError("");
    setInfo("");
    const name = window.prompt(
      "Имя новой папки на NAS (можно указать вложенный путь через /)",
    );
    if (!name?.trim()) return;
    const clean = name
      .trim()
      .replace(/\\/g, "/")
      .replace(/^\/+|\/+$/g, "");
    if (!clean) return;
    const base = remote
      .trim()
      .replace(/\\/g, "/")
      .replace(/^\/+|\/+$/g, "");
    const target = [base, clean].filter(Boolean).join("/");
    setBusy(true);
    try {
      await api.createFolder(target);
      setRemote(target);
      setInfo(`Папка создана на NAS: /${target}`);
    } catch (cause) {
      setError(errorText(cause));
    } finally {
      setBusy(false);
    }
  };

  const edit = (job: SyncJob) => {
    setEditingId(job.id);
    setLabel(job.label);
    setRemote(job.remotePath);
    setMode(job.mode);
    setIntervalMinutes(job.intervalMinutes);
    setDeleteEnabled(job.deleteEnabled);
    if (job.source.kind === "localPath") {
      setLocalPath(job.source.value);
      setTreeName("");
    } else {
      setTreeUri(job.source.value);
      setTreeName(job.source.value.split(":").pop() ?? "");
    }
    setError("");
    setInfo("");
  };

  const save = async () => {
    setError("");
    setInfo("");
    const sourceName = android ? folderName(treeName || treeUri) : folderName(localPath);
    const effectiveRemote = remote.trim() || sourceName;
    if (!effectiveRemote) {
      setError("Укажите папку на NAS или выберите исходную папку");
      return;
    }
    if (android && !treeUri) {
      setError("Выберите папку Android");
      return;
    }
    if (!android && !localPath) {
      setError("Выберите локальную папку");
      return;
    }
    setBusy(true);
    try {
      const payload = {
        label: label.trim() || undefined,
        localPath: android ? undefined : localPath,
        androidTreeUri: android ? treeUri : undefined,
        remotePath: effectiveRemote,
        mode,
        intervalMinutes,
        deleteEnabled,
      };
      if (editingId) {
        onConfigChange(await api.syncUpdateJob({ id: editingId, ...payload }));
        setInfo("Задание обновлено");
      } else {
        await api.syncAddJob(payload);
        onConfigChange(await api.getConfig());
        setInfo("Задание добавлено");
      }
      resetForm();
    } catch (cause) {
      setError(errorText(cause));
    } finally {
      setBusy(false);
    }
  };

  const toggleDelete = async (job: SyncJob) => {
    setError("");
    setBusy(true);
    try {
      onConfigChange(
        await api.syncUpdateJob({
          id: job.id,
          label: job.label,
          localPath: job.source.kind === "localPath" ? job.source.value : undefined,
          androidTreeUri:
            job.source.kind === "androidTree" ? job.source.value : undefined,
          remotePath: job.remotePath,
          mode: job.mode,
          intervalMinutes: job.intervalMinutes,
          deleteEnabled: !job.deleteEnabled,
        }),
      );
    } catch (cause) {
      setError(errorText(cause));
    } finally {
      setBusy(false);
    }
  };

  const remove = async (job: SyncJob) => {
    setError("");
    try {
      onConfigChange(await api.syncRemoveJob(job.id));
    } catch (cause) {
      setError(errorText(cause));
    }
  };

  const run = async (job: SyncJob) => {
    setRunningId(job.id);
    setProgress(null);
    setSummary(null);
    setError("");
    try {
      const result = await api.syncRunJob(job.id, setProgress);
      setSummary(result);
      onConfigChange(await api.getConfig());
    } catch (cause) {
      setError(errorText(cause));
    } finally {
      setRunningId("");
    }
  };

  const describeLocal = (job: SyncJob) =>
    job.source.kind === "localPath"
      ? job.source.value
      : `Android: ${job.source.value.split(":").pop() ?? job.source.value}`;

  const isAuto = mode.endsWith("_auto");
  const availableModes = android
    ? MODE_OPTIONS.filter(
        (option) => option.value === "upload_manual" || option.value === "upload_auto",
      )
    : MODE_OPTIONS;

  return (
    <div className="stack">
      <div className="card">
        <h3>{editingId ? "Изменить задание" : "Новое задание синхронизации"}</h3>
        <div className="field" style={{ marginTop: 12 }}>
          <label>Название</label>
          <input
            value={label}
            onChange={(event) => setLabel(event.target.value)}
            placeholder="Например, Фото с телефона"
          />
        </div>
        <div className="sync-zone sync-zone-remote">
          <div className="sync-zone-head">
            <span className="sync-badge sync-badge-remote">СЕТЕВАЯ ПАПКА · NAS</span>
            <span className="hint">Полный путь от корня FTPS-сервера</span>
          </div>
          <div className="field" style={{ marginTop: 8 }}>
            <label>Папка назначения на NAS</label>
            <div className="row">
              <input
                value={remote}
                onChange={(event) => setRemote(event.target.value)}
                placeholder="Backup/Phone"
                spellCheck={false}
              />
              <button className="btn" onClick={() => setRemotePickerOpen(true)}>
                Выбрать папку
              </button>
              <button
                className="btn"
                onClick={() => void createRemoteFolder()}
                disabled={busy}
              >
                Создать папку
              </button>
            </div>
            <span className="hint">
              Можно выбрать папку в проводнике или создать новую прямо здесь, не выходя из
              синхронизации. Если оставить путь пустым, будет создана папка с именем исходной
              папки.
            </span>
          </div>
        </div>
        <div className="sync-contents-note">
          СОХРАНЯЕТСЯ СОДЕРЖИМОЕ ВЫБРАННОЙ ПАПКИ, А НЕ САМА ПАПКА С ФАЙЛАМИ.
          <span>Вложенные папки и файлы сохраняют свою структуру.</span>
        </div>
        <div className="sync-zone sync-zone-local">
          <div className="sync-zone-head">
            <span className="sync-badge sync-badge-local">ЛОКАЛЬНАЯ ПАПКА</span>
            <span className="hint">
              {android ? "Хранилище Android" : "Этот компьютер"}
            </span>
          </div>
          <div className="field" style={{ marginTop: 8 }}>
            <label>Локальная папка</label>
            {android ? (
              <div className="row">
                <input
                  value={treeName || treeUri}
                  readOnly
                  placeholder="Папка Android не выбрана"
                  spellCheck={false}
                />
                <button className="btn" onClick={() => void pickAndroid()}>
                  Выбрать
                </button>
              </div>
            ) : (
              <div className="row">
                <input
                  value={localPath}
                  onChange={(event) => setLocalPath(event.target.value)}
                  placeholder="C:\Users\Имя\Documents\ZeroNAS"
                  spellCheck={false}
                />
                <button className="btn" onClick={() => void pickLocal()}>
                  Выбрать
                </button>
              </div>
            )}
          </div>
        </div>
        <div className="field" style={{ marginTop: 12 }}>
          <label>Режим синхронизации</label>
          <select
            value={mode}
            onChange={(event) => setMode(event.target.value as SyncMode)}
          >
            {availableModes.map((option) => (
              <option key={option.value} value={option.value}>
                {option.label}
              </option>
            ))}
          </select>
          {android && (
            <span className="hint">
              На Android доступна синхронизация локальной папки на NAS.
            </span>
          )}
        </div>
        {isAuto && (
          <div className="field" style={{ marginTop: 12, maxWidth: 260 }}>
            <label>Частота автоматической синхронизации</label>
            <select
              value={intervalMinutes}
              onChange={(event) => setIntervalMinutes(Number(event.target.value))}
            >
              {INTERVAL_OPTIONS.map((minutes) => (
                <option key={minutes} value={minutes}>
                  {intervalLabel(minutes)}
                </option>
              ))}
            </select>
          </div>
        )}
        <label className="check-row" style={{ marginTop: 12 }}>
          <input
            type="checkbox"
            checked={deleteEnabled}
            onChange={(event) => setDeleteEnabled(event.target.checked)}
          />
          Удалять файлы, удалённые на другой стороне
        </label>
        <div className="row" style={{ marginTop: 14 }}>
          <button className="btn primary" onClick={() => void save()} disabled={busy}>
            {busy ? "Сохранение…" : editingId ? "Сохранить изменения" : "Добавить задание"}
          </button>
          {editingId && (
            <button className="btn" onClick={resetForm} disabled={busy}>
              Отмена
            </button>
          )}
          <span className="spacer" />
        </div>
        {error && <div className="error" style={{ marginTop: 12 }}>{error}</div>}
        {info && <div className="success" style={{ marginTop: 12 }}>{info}</div>}
      </div>

      <div className="card">
        <h3>Задания</h3>
        {config.syncJobs.length === 0 && (
          <div className="empty">Пока нет заданий синхронизации</div>
        )}
        {config.syncJobs.map((job) => {
          const activeForJob = activeSync?.jobId === job.id ? activeSync : null;
          const localProgress = runningId === job.id ? progress : null;
          const isRunning = Boolean(activeForJob) || Boolean(localProgress);
          const displayTotal = activeForJob?.total ?? localProgress?.total ?? 0;
          const displayCurrent = activeForJob?.current ?? localProgress?.current ?? 0;
          const displayBytes = activeForJob?.bytes ?? localProgress?.bytes ?? 0;
          const displaySkipped = activeForJob?.skipped ?? localProgress?.skipped ?? 0;
          const displayFailed = activeForJob?.failed ?? localProgress?.failed ?? 0;
          const displayFile = activeForJob?.file || localProgress?.file || "";
          const displayMessage = activeForJob?.message ?? localProgress?.message ?? null;
          return (
          <div className="job" key={job.id}>
            <div className="job-head">
              <span className="nav-icon">
                {job.source.kind === "androidTree" ? "AND" : "PC"}
              </span>
              <strong>{job.label}</strong>
              <span className="chip mono sync-job-remote" title="Папка на NAS">
                NAS: /{job.remotePath}
              </span>
              <button
                className="btn"
                onClick={() => void run(job)}
                disabled={isRunning || busy || activeSync !== null}
              >
                {isRunning ? "Синхронизация…" : runLabel(job)}
              </button>
              <button
                className="btn"
                onClick={() => edit(job)}
                disabled={isRunning}
              >
                Изменить
              </button>
              <button
                className="btn danger ghost"
                onClick={() => void remove(job)}
                disabled={isRunning}
              >
                Удалить
              </button>
            </div>
            <div className="hint mono sync-job-local" style={{ marginTop: 6 }}>
              LOCAL: {describeLocal(job)}
            </div>
            <div className="hint sync-last-success" style={{ marginTop: 4 }}>
              {job.lastSuccess
                ? `Последняя успешная синхронизация: ${formatDateTime(job.lastSuccess)}`
                : "Успешных синхронизаций ещё не было"}
              {job.lastSync > job.lastSuccess
                ? ` · последняя попытка: ${formatDateTime(job.lastSync)}`
                : ""}
            </div>
            <div className="row small muted" style={{ marginTop: 6 }}>
              <span>{modeLabel(job.mode)}</span>
              {job.mode.endsWith("_auto") && (
                <span>· каждые {intervalLabel(job.intervalMinutes)}</span>
              )}
              <span className="spacer" />
              <label className="check-row" style={{ marginTop: 0 }}>
                <input
                  type="checkbox"
                  checked={job.deleteEnabled}
                  onChange={() => void toggleDelete(job)}
                  disabled={busy || isRunning}
                />
                Удаление файлов
              </label>
            </div>
            {isRunning && (
              <div className="sync-running-box">
                <div className="row small">
                  <strong>
                    {activeForJob
                      ? `Идёт синхронизация: ${phaseLabel(activeForJob.phase)}`
                      : "Запуск синхронизации…"}
                  </strong>
                  {activeForJob?.startedAt ? (
                    <span className="muted">
                      · начата {formatDateTime(activeForJob.startedAt)}
                    </span>
                  ) : null}
                  <span className="spacer" />
                  {displayTotal > 0 && (
                    <span className="mono">
                      {displayCurrent}/{displayTotal}
                    </span>
                  )}
                </div>
                {displayTotal > 0 && (
                  <div className="progress" style={{ marginTop: 6 }}>
                    <div
                      style={{
                        width: `${Math.min(100, (displayCurrent / displayTotal) * 100)}%`,
                      }}
                    />
                  </div>
                )}
                <div className="row small muted" style={{ marginTop: 5 }}>
                  <span>
                    {formatBytes(displayBytes)} · пропущено: {displaySkipped} · ошибок:{" "}
                    {displayFailed}
                  </span>
                </div>
                {displayFile && <div className="hint mono">{displayFile}</div>}
                {displayMessage && (
                  <div className="error" style={{ marginTop: 6 }}>
                    {displayMessage}
                  </div>
                )}
              </div>
            )}
          </div>
          );
        })}
        {summary && (
          <div className="success" style={{ marginTop: 12 }}>
            Загружено: {summary.uploaded}, скачано: {summary.downloaded}, удалено:{" "}
            {summary.deleted}, пропущено: {summary.skipped}, ошибок: {summary.failed},{" "}
            {formatBytes(summary.bytes)}
            {summary.errors.length > 0 && (
              <div style={{ marginTop: 6 }}>{summary.errors.slice(0, 8).join("\n")}</div>
            )}
          </div>
        )}
      </div>
      <FolderPickerDialog
        open={remotePickerOpen}
        title="Папка назначения на NAS"
        description="Выберите папку от корня FTPS-сервера для синхронизации. Можно создать новую папку."
        confirmLabel="Выбрать эту папку"
        allowCreate
        initialPath={remote}
        onCancel={() => setRemotePickerOpen(false)}
        onSelect={(path) => {
          setRemote(path);
          setRemotePickerOpen(false);
        }}
      />
    </div>
  );
}
