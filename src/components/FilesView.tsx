import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { api, errorText, formatBytes, formatDate, kindOfName, mediaUrl } from "../api";
import { useToast } from "../toast";
import type { ExternalEditSession, FileEntry, SyncProgress, ViewerItem } from "../types";
import ConfirmDialog from "./ConfirmDialog";
import ArchiveViewer from "./ArchiveViewer";

interface Props {
  onOpenViewer: (item: ViewerItem) => void;
  refreshToken: number;
  backToken: number;
  openPath?: string;
  openPathToken?: number;
  android: boolean;
  viewMode: "list" | "details";
  onPathChange: (path: string) => void;
  onExternalEdit: (session: ExternalEditSession) => void;
  externalDocuments: boolean;
}

type SortMode = "date-desc" | "date-asc" | "name-asc" | "name-desc";

function iconFor(entry: FileEntry): string {
  if (entry.isDir) return "DIR";
  const kind = kindOfName(entry.name);
  if (kind === "video") return "VID";
  if (kind === "gif") return "GIF";
  if (kind === "image") return "IMG";
  if (kind === "pdf") return "PDF";
  if (kind === "text") return "TXT";
  return "FILE";
}

function typeLabel(entry: FileEntry): string {
  if (entry.isDir) return "Папка с файлами";
  const kind = kindOfName(entry.name);
  if (kind === "video") return "Видеофайл";
  if (kind === "gif") return "Изображение GIF";
  if (kind === "image") {
    const extension = entry.name.split(".").pop()?.toUpperCase();
    return extension ? `Изображение ${extension}` : "Изображение";
  }
  if (kind === "pdf") return "PDF-документ";
  if (kind === "text") return "Текстовый документ";
  return "Файл";
}

function parentOf(path: string): string {
  const segments = path.split("/").filter(Boolean);
  segments.pop();
  return segments.join("/");
}

export default function FilesView({
  onOpenViewer,
  refreshToken,
  backToken,
  openPath,
  openPathToken,
  android,
  viewMode,
  onPathChange,
  onExternalEdit,
  externalDocuments,
}: Props) {
  const toast = useToast();
  const [path, setPath] = useState("");
  const [entries, setEntries] = useState<FileEntry[]>([]);
  const [loading, setLoading] = useState(false);
  const [loadError, setLoadError] = useState("");
  const [actionBusy, setActionBusy] = useState(false);
  const [selectMode, setSelectMode] = useState(false);
  const [selected, setSelected] = useState<Set<string>>(new Set());
  const [confirmDelete, setConfirmDelete] = useState(false);
  const [archivePreview, setArchivePreview] = useState<{
    path: string;
    name: string;
  } | null>(null);
  const [sort, setSort] = useState<SortMode>("date-desc");
  const [folderBusy, setFolderBusy] = useState(false);
  const [folderProgress, setFolderProgress] = useState<SyncProgress | null>(null);
  const [singleDownloadPercent, setSingleDownloadPercent] = useState<number | null>(null);
  const [uploadProgress, setUploadProgress] = useState<SyncProgress | null>(null);
  const [compactMenu, setCompactMenu] = useState(false);
  const seenRefreshToken = useRef(refreshToken);
  const uploadToken = useRef(0);
  const downloadToken = useRef(0);
  const menuCardRef = useRef<HTMLDivElement>(null);
  const lastScrollTopRef = useRef(0);
  const ignoreScrollUntilRef = useRef(0);

  useEffect(() => {
    const scroller = menuCardRef.current?.closest(".content") as HTMLElement | null;
    if (!scroller) return;
    const initialTop = scroller.scrollTop;
    lastScrollTopRef.current = initialTop;
    setCompactMenu(initialTop > 140);
    const onScroll = () => {
      const top = scroller.scrollTop;
      const previous = lastScrollTopRef.current;
      lastScrollTopRef.current = top;
      if (performance.now() < ignoreScrollUntilRef.current) return;
      if (top <= 60) {
        setCompactMenu(false);
        return;
      }
      if (top > previous + 0.5 && top > 140) {
        setCompactMenu(true);
      }
    };
    scroller.addEventListener("scroll", onScroll, { passive: true });
    return () => scroller.removeEventListener("scroll", onScroll);
  }, []);

  const expandMenu = () => {
    if (!compactMenu) return;
    ignoreScrollUntilRef.current = performance.now() + 350;
    setCompactMenu(false);
  };

  const load = useCallback(async (nextPath: string) => {
    setLoading(true);
    setLoadError("");
    try {
      const list = await api.ftpsList(nextPath);
      setEntries(list);
      setPath(nextPath);
    } catch (cause) {
      setLoadError(errorText(cause));
    } finally {
      setLoading(false);
    }
  }, []);

  useEffect(() => {
    void load("");
  }, [load]);

  useEffect(() => {
    if (refreshToken === seenRefreshToken.current) return;
    seenRefreshToken.current = refreshToken;
    void load(path);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [refreshToken]);

  useEffect(() => {
    if (backToken > 0 && path) {
      void load(parentOf(path));
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [backToken]);

  useEffect(() => {
    onPathChange(path);
  }, [path, onPathChange]);

  useEffect(() => {
    if (openPathToken && openPath !== undefined) {
      void load(openPath);
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [openPathToken]);

  const sortedEntries = useMemo(() => {
    const list = [...entries];
    if (sort === "name-asc") {
      list.sort((a, b) => a.name.localeCompare(b.name, "ru"));
    } else if (sort === "name-desc") {
      list.sort((a, b) => b.name.localeCompare(a.name, "ru"));
    } else if (sort === "date-asc") {
      list.sort((a, b) => a.modified - b.modified);
    } else {
      list.sort((a, b) => b.modified - a.modified);
    }
    return list;
  }, [entries, sort]);

  const segments = path.split("/").filter(Boolean);

  const openEntry = (entry: FileEntry) => {
    if (selectMode) {
      setSelected((current) => {
        const next = new Set(current);
        if (next.has(entry.path)) next.delete(entry.path);
        else next.add(entry.path);
        return next;
      });
      return;
    }
    if (entry.isDir) {
      void load(entry.path);
      return;
    }
    const kind = kindOfName(entry.name);
    if (kind === "archive") {
      setArchivePreview({ path: entry.path, name: entry.name });
      return;
    }
    if (kind === "document" && !externalDocuments) {
      onOpenViewer({
        remotePath: entry.path,
        relativeDir: android ? undefined : parentOf(entry.path),
        name: entry.name,
        kind,
      });
      return;
    }
    if (kind === "file" || kind === "document") {
      setActionBusy(true);
      void api
        .openRemoteFile(entry.path)
        .then((file) => {
          toast.success(
            kind === "document"
              ? "Документ открыт во внешнем приложении."
              : "Открыто во внешнем приложении",
          );
          if (kind === "document") {
            onExternalEdit({
              remotePath: entry.path,
              localPath: file.localPath,
              name: entry.name,
              signature: file.signature,
            });
          }
        })
        .catch((cause) => toast.error(errorText(cause)))
        .finally(() => setActionBusy(false));
      return;
    }
    const relativeDir = android ? undefined : parentOf(entry.path);
    if (kind === "text" || kind === "pdf") {
      onOpenViewer({
        remotePath: entry.path,
        relativeDir,
        name: entry.name,
        kind,
      });
      return;
    }
    onOpenViewer({
      url: mediaUrl(`ftps/${entry.path}`),
      remotePath: entry.path,
      relativeDir,
      name: entry.name,
      kind,
    });
  };

  const downloadFolder = async () => {
    const token = ++downloadToken.current;
    setFolderBusy(true);
    setFolderProgress(null);
    setSingleDownloadPercent(null);
    const onProgress = (progress: SyncProgress) => {
      if (downloadToken.current !== token) return;
      setFolderProgress(progress);
    };
    try {
      const result = await api.downloadGallery(path, "rename", onProgress);
      const summary = `Скачано: ${result.downloaded}, пропущено: ${result.skipped}, ошибок: ${result.failed}, ${formatBytes(result.bytes)} → ${result.destination}${
        result.errors.length
          ? `\n${result.errors.slice(0, 5).join("\n")}`
          : ""
      }`;
      if (result.failed > 0) toast.error(summary);
      else toast.success(summary);
    } catch (cause) {
      toast.error(errorText(cause));
    } finally {
      if (downloadToken.current === token) {
        downloadToken.current += 1;
        setFolderBusy(false);
        setFolderProgress(null);
        setSingleDownloadPercent(null);
      }
    }
  };
  const upload = async (folder = false) => {
    const token = ++uploadToken.current;
    setActionBusy(true);
    setUploadProgress(null);
    setSingleDownloadPercent(null);
    const onProgress = (progress: SyncProgress) => {
      if (uploadToken.current !== token) return;
      setUploadProgress(progress);
    };
    const finishProgress = () => {
      if (uploadToken.current !== token) return;
      uploadToken.current += 1;
      setUploadProgress(null);
    };
    try {
      const result = folder
        ? await api.uploadFolder(path, onProgress)
        : await api.uploadFiles(path, onProgress);
      finishProgress();
      const summary = `Загружено: ${result.uploaded}, ошибок: ${result.failed}${
        result.errors.length ? `\n${result.errors.slice(0, 5).join("\n")}` : ""
      }`;
      if (result.failed > 0) toast.error(summary);
      else toast.success(summary);
      await load(path);
    } catch (cause) {
      toast.error(errorText(cause));
    } finally {
      finishProgress();
      setActionBusy(false);
    }
  };

  const download = async (entry: FileEntry) => {
    const token = ++downloadToken.current;
    setActionBusy(true);
    setSingleDownloadPercent(0);
    setFolderProgress({
      phase: "download",
      current: 0,
      total: entry.size || 1,
      file: entry.name,
      bytes: 0,
      skipped: 0,
      failed: 0,
      message: null,
    });
    const handleProgress = (progress: SyncProgress) => {
      if (downloadToken.current !== token) return;
      const total = entry.size || progress.total;
      const sent = progress.bytes || progress.current;
      if (total > 0) {
        setSingleDownloadPercent(Math.min(100, Math.round((sent / total) * 100)));
      }
      setFolderProgress({ ...progress, current: sent, total: total || 1 });
    };
    try {
      const saved = await api.downloadFile(
        entry.path,
        android ? undefined : parentOf(entry.path),
        undefined,
        handleProgress,
      );
      toast.success(`Скачано: ${saved}`);
    } catch (cause) {
      toast.error(errorText(cause));
    } finally {
      if (downloadToken.current === token) {
        downloadToken.current += 1;
        setActionBusy(false);
        setFolderProgress(null);
        setSingleDownloadPercent(null);
      }
    }
  };

  const createFolder = async () => {
    const name = window.prompt("Имя новой папки");
    if (!name?.trim()) return;
    const clean = name.trim().replace(/^\/+|\/+$/g, "");
    if (!clean) return;
    const target = [path, clean].filter(Boolean).join("/");
    setActionBusy(true);
    try {
      await api.createFolder(target);
      toast.success(`Папка создана: ${clean}`);
      await load(path);
    } catch (cause) {
      toast.error(errorText(cause));
    } finally {
      setActionBusy(false);
    }
  };

  const deleteSelected = async () => {
    if (selected.size === 0) return;
    setActionBusy(true);
    try {
      const result = await api.deletePaths([...selected]);
      const summary = `Удалено: ${result.deleted}, ошибок: ${result.failed}${
        result.errors.length
          ? `\n${result.errors.slice(0, 5).join("\n")}`
          : ""
      }`;
      if (result.failed > 0) toast.error(summary);
      else toast.success(summary);
      setSelected(new Set());
      setSelectMode(false);
      await load(path);
    } catch (cause) {
      toast.error(errorText(cause));
    } finally {
      setActionBusy(false);
    }
  };

  return (
    <div className="stack">
      <div
        ref={menuCardRef}
        className={`card files-menu-card${compactMenu ? " compact" : ""}`}
        onClick={expandMenu}
        title={compactMenu ? "Нажмите, чтобы развернуть меню" : undefined}
      >
        <div className="row files-toolbar-row">
          <button
            className="btn"
            onClick={() => void load(parentOf(path))}
            disabled={!path || loading}
          >
            Назад
          </button>
          <button
            className="btn"
            onClick={() => void load("")}
            disabled={!path || loading}
          >
            В /
          </button>
          <select
            className="sort-select"
            value={sort}
            onChange={(event) => setSort(event.target.value as SortMode)}
          >
            <option value="date-desc">Дата: новые сначала</option>
            <option value="date-asc">Дата: старые сначала</option>
            <option value="name-asc">Имя: А–Я</option>
            <option value="name-desc">Имя: Я–А</option>
          </select>
          <span className="spacer" />
          <button
            className="btn"
            onClick={() => void load(path)}
            disabled={loading || actionBusy}
          >
            {loading ? "Загрузка…" : "Обновить"}
          </button>
        </div>
        <div className="row files-toolbar-row">
          <button
            className="btn"
            onClick={() => void createFolder()}
            disabled={actionBusy || loading}
          >
            Создать папку
          </button>
          <button
            className="btn"
            onClick={() => void downloadFolder()}
            disabled={folderBusy || loading}
          >
            {folderBusy ? "Скачивание…" : "Скачать папку"}
          </button>
          <button
            className={selectMode ? "btn" : "btn danger"}
            onClick={() => {
              setSelectMode((value) => !value);
              setSelected(new Set());
            }}
            disabled={loading}
          >
            {selectMode ? "Отменить выбор" : "Удаление"}
          </button>
          {selectMode && selected.size > 0 && (
            <button
              className="btn danger"
              onClick={() => setConfirmDelete(true)}
              disabled={actionBusy}
            >
              Удалить выбранное ({selected.size})
            </button>
          )}
          <span className="spacer" />
        </div>
        <div className="row files-toolbar-row">
          <button
            className="btn primary"
            onClick={() => void upload()}
            disabled={actionBusy || loading}
          >
            Загрузить файлы
          </button>
          <button
            className="btn primary"
            onClick={() => void upload(true)}
            disabled={actionBusy || loading}
          >
            Загрузить папку
          </button>
          <span className="spacer" />
        </div>
        {folderProgress && (
          <div className="files-menu-progress" style={{ marginTop: 10 }}>
            <div className="progress">
              <div
                style={{
                  width: `${
                    singleDownloadPercent ??
                    (folderProgress.total
                      ? (folderProgress.current / folderProgress.total) * 100
                      : 0)
                  }%`,
                }}
              />
            </div>
            <div className="row small muted" style={{ marginTop: 5 }}>
              <span>
                {singleDownloadPercent !== null
                  ? `${singleDownloadPercent}%`
                  : `${folderProgress.current}/${folderProgress.total}`}
              </span>
              <span className="spacer" />
              <span>{formatBytes(folderProgress.bytes)}</span>
            </div>
            {folderProgress.file && (
              <div className="hint mono">{folderProgress.file}</div>
            )}
          </div>
        )}
        {uploadProgress && (
          <div className="files-menu-progress" style={{ marginTop: 10 }}>
            <div className="progress">
              <div
                style={{
                  width: `${uploadProgress.total ? (uploadProgress.current / uploadProgress.total) * 100 : 0}%`,
                }}
              />
            </div>
            <div className="row small muted" style={{ marginTop: 5 }}>
              <span>
                {uploadProgress.phase === "done"
                  ? "Загрузка завершена"
                  : `${uploadProgress.current}/${uploadProgress.total}`}
              </span>
              <span className="spacer" />
              <span>{formatBytes(uploadProgress.bytes)}</span>
            </div>
            {uploadProgress.file && (
              <div className="hint mono">{uploadProgress.file}</div>
            )}
          </div>
        )}
        <div className="field files-path-field">
          <label>Текущая папка на NAS</label>
          <div className="files-path-line">
            <div className="path-breadcrumbs mono" aria-label="Текущая папка на NAS">
              <button
                type="button"
                className={`path-crumb ${segments.length === 0 ? "current" : ""}`}
                onClick={() => {
                  if (!loading && path) void load("");
                }}
                aria-current={segments.length === 0 ? "page" : undefined}
                title="Корень NAS"
              >
                /
              </button>
              {segments.map((segment, index) => {
                const target = segments.slice(0, index + 1).join("/");
                const isCurrent = index === segments.length - 1;
                return (
                  <span className="path-crumb-item" key={target}>
                    <span className="path-crumb-sep">/</span>
                    <button
                      type="button"
                      className={`path-crumb ${isCurrent ? "current" : ""}`}
                      onClick={() => {
                        if (!loading && !isCurrent) void load(target);
                      }}
                      aria-current={isCurrent ? "page" : undefined}
                      title={
                        isCurrent
                          ? `Текущая папка: /${target}`
                          : `Перейти в /${target}`
                      }
                    >
                      {segment}
                    </button>
                  </span>
                );
              })}
            </div>
            {compactMenu && (
              <span className="files-menu-expand" aria-hidden="true">
                ▾
              </span>
            )}
          </div>
        </div>
      </div>

      <div className="card" style={{ padding: 10 }}>
        {loadError && (
          <div className="error">
            {loadError}
            <div className="row end" style={{ marginTop: 8 }}>
              <button className="btn" onClick={() => void load(path)}>
                Повторить
              </button>
            </div>
          </div>
        )}
        {!loadError && entries.length === 0 && !loading && (
          <div className="empty">Папка пуста</div>
        )}
        {loading && entries.length === 0 && <div className="empty">Загрузка…</div>}
        {viewMode === "details" ? (
          <div className="details-wrap">
            <table className="details-table">
              <thead>
                <tr>
                  <th>Имя</th>
                  <th>Дата изменения</th>
                  <th>Тип</th>
                  <th>Размер</th>
                  <th />
                </tr>
              </thead>
              <tbody>
                {sortedEntries.map((entry) => {
                  const kind = kindOfName(entry.name);
                  const isPreview = !entry.isDir && kind !== "file";
                  const isSelected = selected.has(entry.path);
                  return (
                    <tr
                      key={entry.path}
                      className={`${isSelected ? "selected" : ""} ${entry.isDir ? "folder" : "file"}`}
                      onClick={() => openEntry(entry)}
                      title={entry.path}
                    >
                      <td>
                        <div className="details-name">
                          <div className="file-icon small">{iconFor(entry)}</div>
                          <strong>{entry.name}</strong>
                        </div>
                      </td>
                      <td className="details-meta">
                        {entry.modified ? formatDate(entry.modified) : ""}
                      </td>
                      <td className="details-meta">{typeLabel(entry)}</td>
                      <td className="details-meta">
                        {entry.isDir ? "" : formatBytes(entry.size)}
                      </td>
                      <td>
                        {selectMode ? (
                          <span className="chip">{isSelected ? "✓ выбран" : "выбрать"}</span>
                        ) : (
                          !entry.isDir && (
                            <div className="file-actions">
                              {isPreview && (
                                <button
                                  className="btn ghost file-action"
                                  title="Предпросмотр"
                                  onClick={(event) => {
                                    event.stopPropagation();
                                    openEntry(entry);
                                  }}
                                >
                                  {android ? "П" : "Просмотр"}
                                </button>
                              )}
                              <button
                                className="btn ghost file-action"
                                disabled={actionBusy}
                                onClick={(event) => {
                                  event.stopPropagation();
                                  void download(entry);
                                }}
                                title="Скачать файл"
                              >
                                Скачать
                              </button>
                            </div>
                          )
                        )}
                      </td>
                    </tr>
                  );
                })}
              </tbody>
            </table>
          </div>
        ) : (
          <div className="list">
            {sortedEntries.map((entry) => {
              const kind = kindOfName(entry.name);
              const isPreview = !entry.isDir && kind !== "file";
              const isSelected = selected.has(entry.path);
              return (
                <div
                  className={`file-row ${isSelected ? "selected" : ""} ${entry.isDir ? "folder" : "file"}`}
                  key={entry.path}
                  onClick={() => openEntry(entry)}
                  role="button"
                  tabIndex={0}
                  onKeyDown={(event) => {
                    if (event.key === "Enter" || event.key === " ") openEntry(entry);
                  }}
                  style={{ cursor: "pointer" }}
                  title={entry.path}
                >
                  <div className="file-icon">{iconFor(entry)}</div>
                  <div className="file-title">
                    <strong>{entry.name}</strong>
                    <span>
                      {entry.isDir
                        ? "Папка"
                        : `${formatBytes(entry.size)}${entry.modified ? ` · ${formatDate(entry.modified)}` : ""}`}
                    </span>
                  </div>
                  {selectMode && (
                    <span className="chip">{isSelected ? "✓ выбран" : "выбрать"}</span>
                  )}
                  {!selectMode && !entry.isDir && (
                    <div className="file-actions">
                      {isPreview && (
                        <button
                          className="btn ghost file-action"
                          title="Предпросмотр"
                          onClick={(event) => {
                            event.stopPropagation();
                            openEntry(entry);
                          }}
                        >
                          {android ? "П" : "Просмотр"}
                        </button>
                      )}
                      <button
                        className="btn ghost file-action"
                        disabled={actionBusy}
                        onClick={(event) => {
                          event.stopPropagation();
                          void download(entry);
                        }}
                        title="Скачать файл"
                      >
                        Скачать
                      </button>
                    </div>
                  )}
                </div>
              );
            })}
          </div>
        )}
      </div>
      <ArchiveViewer
        open={archivePreview !== null}
        path={archivePreview?.path ?? ""}
        name={archivePreview?.name ?? ""}
        externalDocuments={externalDocuments}
        onClose={() => setArchivePreview(null)}
      />
      <ConfirmDialog
        open={confirmDelete}
        title="Удалить выбранные объекты?"
        message={`Будет удалено объектов: ${selected.size}. Папки удаляются со всем содержимым.`}
        busy={actionBusy}
        onCancel={() => setConfirmDelete(false)}
        onConfirm={() => {
          setConfirmDelete(false);
          void deleteSelected();
        }}
      />
    </div>
  );
}
