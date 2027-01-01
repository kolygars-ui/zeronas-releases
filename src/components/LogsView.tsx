import { useEffect, useState } from "react";
import { api, errorText, formatBytes } from "../api";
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
  const [data, setData] = useState<LogsResponse | null>(null);
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState("");
  const [confirmClear, setConfirmClear] = useState(false);
  const [clearBusy, setClearBusy] = useState(false);

  const load = async (silent = false) => {
    if (!silent) setLoading(true);
    try {
      const response = await api.logsList(1000);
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
    setError("");
    try {
      await api.logsClear();
      setConfirmClear(false);
      await load();
    } catch (cause) {
      setError(errorText(cause));
    } finally {
      setClearBusy(false);
    }
  };

  const entries: LogEntry[] = data?.entries ?? [];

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
        {error && <div className="error" style={{ marginTop: 10 }}>{error}</div>}
      </div>

      <div className="card">
        {entries.length === 0 && !loading && (
          <div className="empty">Журнал пока пуст</div>
        )}
        {entries.length > 0 && (
          <div className="logs-list">
            {entries.map((entry) => (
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
