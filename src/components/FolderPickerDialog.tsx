import { useEffect, useRef, useState } from "react";
import { api, errorText } from "../api";
import type { FileEntry } from "../types";

interface Props {
  open: boolean;
  title: string;
  description?: string;
  confirmLabel?: string;
  allowCreate?: boolean;
  initialPath?: string;
  listPath?: (path: string) => Promise<FileEntry[]>;
  onSelect: (path: string) => void;
  onCancel: () => void;
}

function cleanPath(value: string): string {
  return value
    .replace(/\\/g, "/")
    .split("/")
    .map((part) => part.trim())
    .filter((part) => part && part !== "." && part !== "..")
    .join("/");
}

export default function FolderPickerDialog({
  open,
  title,
  description = "Выберите папку на NAS.",
  confirmLabel = "Выбрать эту папку",
  allowCreate = false,
  initialPath = "",
  listPath,
  onSelect,
  onCancel,
}: Props) {
  const [path, setPath] = useState("");
  const [entries, setEntries] = useState<FileEntry[]>([]);
  const [loading, setLoading] = useState(false);
  const [creating, setCreating] = useState(false);
  const [reloadToken, setReloadToken] = useState(0);
  const [error, setError] = useState("");
  const [note, setNote] = useState("");
  const listPathRef = useRef<(path: string) => Promise<FileEntry[]>>(
    listPath ?? api.ftpsList,
  );

  useEffect(() => {
    listPathRef.current = listPath ?? api.ftpsList;
  }, [listPath]);

  useEffect(() => {
    if (!open) return;
    setPath(cleanPath(initialPath));
    setEntries([]);
    setError("");
    setNote("");
    setReloadToken(0);
  }, [open, initialPath]);

  useEffect(() => {
    if (!open) return;
    let disposed = false;
    setLoading(true);
    setError("");
    void listPathRef
      .current(path)
      .then((list) => {
        if (disposed) return;
        setEntries(
          list
            .filter((entry) => entry.isDir)
            .sort((a, b) => a.name.localeCompare(b.name, "ru")),
        );
      })
      .catch((cause) => {
        if (!disposed) setError(errorText(cause));
      })
      .finally(() => {
        if (!disposed) setLoading(false);
      });
    return () => {
      disposed = true;
    };
  }, [open, path, reloadToken]);

  if (!open) return null;

  const parent = path.includes("/")
    ? path.slice(0, path.lastIndexOf("/"))
    : "";

  const createFolder = async () => {
    const name = window.prompt("Имя новой папки на NAS");
    if (!name?.trim()) return;
    const cleaned = cleanPath(name);
    if (!cleaned) return;
    const target = cleanPath([path, cleaned].filter(Boolean).join("/"));
    setCreating(true);
    setError("");
    setNote("");
    try {
      await api.createFolder(target);
      setNote(`Папка создана: /${target}`);
      setPath(target);
      setReloadToken((value) => value + 1);
    } catch (cause) {
      setError(errorText(cause));
    } finally {
      setCreating(false);
    }
  };

  return (
    <div
      className="confirm-backdrop"
      onMouseDown={(event) => {
        if (event.target === event.currentTarget && !creating) onCancel();
      }}
    >
      <div className="confirm-card folder-pick-card" role="dialog" aria-modal="true">
        <h3>{title}</h3>
        <p>{description}</p>
        <div className="row">
          <button className="btn" onClick={() => setPath(parent)} disabled={!path}>
            Вверх
          </button>
          <button className="btn" onClick={() => setPath("")} disabled={!path}>
            В корень
          </button>
          <span className="folder-pick-path mono">/{path}</span>
          {allowCreate && (
            <button
              className="btn"
              onClick={() => void createFolder()}
              disabled={loading || creating}
            >
              {creating ? "Создание…" : "Создать папку"}
            </button>
          )}
        </div>
        {note && <div className="success" style={{ marginTop: 8 }}>{note}</div>}
        <div className="folder-pick-list">
          {loading && <div className="empty">Загрузка…</div>}
          {!loading && error && <div className="error">{error}</div>}
          {!loading && !error && entries.length === 0 && (
            <div className="hint">В этой папке нет вложенных папок</div>
          )}
          {!loading &&
            !error &&
            entries.map((entry) => (
              <button
                key={entry.path}
                className="folder-pick-row"
                onClick={() => setPath(entry.path)}
              >
                <span className="folder-pick-icon">DIR</span>
                <span>{entry.name}</span>
              </button>
            ))}
        </div>
        <div className="row end" style={{ marginTop: 14 }}>
          <button className="btn" onClick={onCancel} disabled={creating}>
            Отмена
          </button>
          <button
            className="btn primary"
            onClick={() => onSelect(path)}
            disabled={!path || loading || creating}
          >
            {confirmLabel}
          </button>
        </div>
      </div>
    </div>
  );
}
