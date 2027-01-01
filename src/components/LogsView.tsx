import { useEffect, useMemo, useState } from "react";
import { api, errorText, formatBytes } from "../api";
import { useToast } from "../toast";
import type { LogEntry, LogsResponse } from "../types";
import ConfirmDialog from "./ConfirmDialog";

const KIND_LABELS: Record<string, string> = {
  upload: "Загрузка",
  download: "Скачивание",
  delete: "Удаление",
  mkdir: "Папка",
  sync: "Синхронизация",
  gallery: "Галерея",
  external_save: "Сохранение файла",
  info: "Информация",
};

type Period = "all" | "hour" | "24h" | "7d" | "30d" | "custom";

const PERIOD_OPTIONS: { value: Period; label: string }[] = [
  { value: "all", label: "Всё время" },
  { value: "hour", label: "Последний час" },
  { value: "24h", label: "Последние 24 часа" },
  { value: "7d", label: "Последние 7 дней" },
  { value: "30d", label: "Последние 30 дней" },
  { value: "custom", label: "Свой период" },
];

const PERIOD_SECONDS: Record<Exclude<Period, "all" | "custom">, number> = {
  hour: 60 * 60,
  "24h": 24 * 60 * 60,
  "7d": 7 * 24 * 60 * 60,
  "30d": 30 * 24 * 60 * 60,
};

function kindLabel(kind: string): string {
  return KIND_LABELS[kind] ?? kind;
}

function statusLabel(status: string): string {
  if (status === "success") return "УСПЕХ";
  if (status === "error") return "ОШИБКА";
  if (status === "warning") return "ВНИМАНИЕ";
  return status.toUpperCase();
}

function formatLogTime(timestamp: number): string {
  if (!timestamp) return "—";
  return new Date(timestamp * 1000).toLocaleString("ru-RU");
}

export default function LogsView() {
  const toast = useToast();
  const [data, setData] = useState<LogsResponse | null>(null);
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState("");
  const [confirmClear, setConfirmClear] = useState(false);
  const [clearBusy, setClearBusy] = useState(false);
  const [kindFilter, setKindFilter] = useState("all");
  const [statusFilter, setStatusFilter] = useState("all");
  const [period, setPeriod] = useState<Period>("all");
  const [from, setFrom] = useState("");
  const [to, setTo] = useState("");

  const load = async (silent = false) => {
    if (!silent) setLoading(true);
    try {
      const response = await api.logsList(2000);
      setData(response);
      setError("");
    } catch (cause) {
      if (!silent) setError(errorText(cause));
    } finally {
      if (!silent) setLoading(false);
    }
  };

  useEffect(() => {
    void load();
    const timer = window.setInterval(() => void load(true), 2000);
    return () => window.clearInterval(timer);
  }, []);

  const clear = async () => {
    setClearBusy(true);
    try {
      await api.logsClear();
      setConfirmClear(false);
      toast.success("Журнал процессов очищен");
      await load();
    } catch (cause) {
      toast.error(errorText(cause));
    } finally {
      setClearBusy(false);
    }
  };

  const entries: LogEntry[] = data?.entries ?? [];

  const kindOptions = useMemo(() => {
    const known = Object.keys(KIND_LABELS);
    const extra = Array.from(new Set(entries.map((entry) => entry.kind))).filter(
      (kind) => !(kind in KIND_LABELS),
    );
    return [...known, ...extra];
  }, [entries]);

  const nowSec = Math.floor(Date.now() / 1000);
  let fromSec = 0;
  let toSec = Number.POSITIVE_INFINITY;
  if (period === "custom") {
    const fromMs = from ? new Date(from).getTime() : Number.NaN;
    const toMs = to ? new Date(to).getTime() : Number.NaN;
    if (!Number.isNaN(fromMs)) fromSec = Math.floor(fromMs / 1000);
    if (!Number.isNaN(toMs)) toSec = Math.floor(toMs / 1000) + 59;
  } else if (period !== "all") {
    fromSec = nowSec - PERIOD_SECONDS[period];
  }

  const filtered = entries.filter((entry) => {
    if (kindFilter !== "all" && entry.kind !== kindFilter) return false;
    if (statusFilter !== "all" && entry.status !== statusFilter) return false;
    if (entry.timestamp < fromSec || entry.timestamp > toSec) return false;
    return true;
  });

  const filtersActive =
    kindFilter !== "all" ||
    statusFilter !== "all" ||
    period !== "all" ||
    from !== "" ||
    to !== "";

  const resetFilters = () => {
    setKindFilter("all");
    setStatusFilter("all");
    setPeriod("all");
    setFrom("");
    setTo("");
  };

  return (
    <div className="stack">
      <div className="card">
        <div className="row">
          <div>
            <h3 style={{ marginBottom: 4 }}>Журнал процессов</h3>
            <div className="small muted">
              Завершённые операции, синхронизации и ошибки с описанием.
            </div>
          </div>
          <span className="spacer" />
          <button className="btn" onClick={() => void load()} disabled={loading}>
            {loading ? "Загрузка…" : "Обновить"}
          </button>
          <button
            className="btn danger ghost"
            onClick={() => setConfirmClear(true)}
            disabled={clearBusy || entries.length === 0}
          >
            Очистить
          </button>
        </div>
        <div className="logs-file-path">
          <span className="muted small">Файл логов:</span>{" "}
          <span className="mono">{data?.path || "ещё не создан"}</span>
        </div>
        <div className="logs-filters">
          <div className="field">
            <label>Тип действия</label>
            <select
              value={kindFilter}
              onChange={(event) => setKindFilter(event.target.value)}
            >
              <option value="all">Все типы</option>
              {kindOptions.map((kind) => (
                <option key={kind} value={kind}>
                  {kindLabel(kind)}
                </option>
              ))}
            </select>
          </div>
          <div className="field">
            <label>Результат</label>
            <select
              value={statusFilter}
              onChange={(event) => setStatusFilter(event.target.value)}
            >
              <option value="all">Успех и ошибки</option>
              <option value="success">Только успех</option>
              <option value="error">Только ошибки</option>
              <option value="warning">Предупреждения</option>
            </select>
          </div>
          <div className="field">
            <label>Время</label>
            <select
              value={period}
              onChange={(event) => {
                const next = event.target.value as Period;
                setPeriod(next);
                if (next !== "custom") {
                  setFrom("");
                  setTo("");
                }
              }}
            >
              {PERIOD_OPTIONS.map((option) => (
                <option key={option.value} value={option.value}>
                  {option.label}
                </option>
              ))}
            </select>
          </div>
          {period === "custom" && (
            <>
              <div className="field">
                <label>С</label>
                <input
                  type="datetime-local"
                  value={from}
                  onChange={(event) => setFrom(event.target.value)}
                />
              </div>
              <div className="field">
                <label>По</label>
                <input
                  type="datetime-local"
                  value={to}
                  onChange={(event) => setTo(event.target.value)}
                />
              </div>
            </>
          )}
        </div>
        <div className="row logs-filter-summary">
          <span className="small muted">
            Показано: <strong>{filtered.length}</strong> из {entries.length}
          </span>
          {filtersActive && (
            <button className="btn ghost" onClick={resetFilters}>
              Сбросить фильтры
            </button>
          )}
        </div>
        {error && <div className="error" style={{ marginTop: 10 }}>{error}</div>}
      </div>

      <div className="card">
        {filtered.length === 0 && !loading && (
          <div className="empty">
            {entries.length === 0
              ? "Журнал пока пуст"
              : "Нет записей по выбранным фильтрам"}
          </div>
        )}
        {filtered.length > 0 && (
          <div className="logs-list">
            {filtered.map((entry) => (
              <div
                key={entry.id}
                className={`log-entry log-entry-${entry.status}`}
              >
                <div className="log-entry-head">
                  <span className={`log-status log-status-${entry.status}`}>
                    {statusLabel(entry.status)}
                  </span>
                  <span className="log-kind">{kindLabel(entry.kind)}</span>
                  <strong>{entry.title}</strong>
                  <span className="spacer" />
                  <span className="log-time mono">
                    {formatLogTime(entry.timestamp)}
                  </span>
                </div>
                {entry.description && (
                  <div className="log-description">{entry.description}</div>
                )}
                {(entry.source || entry.destination) && (
                  <div className="log-route mono">
                    <span className="log-route-source">
                      {entry.source || "—"}
                    </span>
                    <span className="log-route-arrow">→</span>
                    <span className="log-route-destination">
                      {entry.destination || "—"}
                    </span>
                  </div>
                )}
                <div className="log-meta small muted">
                  {entry.files > 0 && <span>Файлов: {entry.files}</span>}
                  {entry.bytes > 0 && <span>Объём: {formatBytes(entry.bytes)}</span>}
                </div>
                {entry.error && (
                  <pre className="log-error">{entry.error}</pre>
                )}
              </div>
            ))}
          </div>
        )}
      </div>
      <ConfirmDialog
        open={confirmClear}
        title="Очистить журнал процессов?"
        message="Все записи журнала будут удалены. Файл логов останется на диске пустым."
        confirmLabel="Очистить"
        busy={clearBusy}
        onCancel={() => setConfirmClear(false)}
        onConfirm={() => void clear()}
      />
    </div>
  );
}
