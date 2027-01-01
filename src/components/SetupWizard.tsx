import { useEffect, useState } from "react";
import { api, errorText, parseCertificateError } from "../api";
import CloudMark from "./CloudMark";
import CertificateDialog from "./CertificateDialog";
import FolderPickerDialog from "./FolderPickerDialog";
import type {
  CertificateInfo,
  ConnectionMode,
  FtpsConfig,
  PlanetInfo,
  PublicConfig,
  RuntimeInfo,
  WireGuardStatus,
  ZerotierMode,
  ZtStatus,
} from "../types";

interface Props {
  onDone: (config: PublicConfig) => void;
}

const emptyFtps: FtpsConfig = {
  host: "",
  port: 21,
  tlsMode: "auto",
  domain: "",
  username: "",
};

export default function SetupWizard({ onDone }: Props) {
  const [step, setStep] = useState(0);
  const [mode, setMode] = useState<ConnectionMode>("local");
  const [ztMode, setZtMode] = useState<ZerotierMode>("system");
  const [runtime, setRuntime] = useState<RuntimeInfo | null>(null);
  const [networkId, setNetworkId] = useState("");
  const [zt, setZt] = useState<ZtStatus | null>(null);
  const [ztBusy, setZtBusy] = useState(false);
  const [ztMessage, setZtMessage] = useState("");
  const [planetInfo, setPlanetInfo] = useState<PlanetInfo | null>(null);
  const [planetBusy, setPlanetBusy] = useState(false);
  const [wireguard, setWireguard] = useState<WireGuardStatus | null>(null);
  const [wireguardBusy, setWireguardBusy] = useState(false);
  const [wireguardMessage, setWireguardMessage] = useState("");
  const [ftps, setFtps] = useState<FtpsConfig>(emptyFtps);
  const [certPrompt, setCertPrompt] = useState<{
    certificate: CertificateInfo;
    retry: "test" | "save";
    skipIntegration?: boolean;
  } | null>(null);
  const [certBusy, setCertBusy] = useState(false);
  const [password, setPassword] = useState("");
  const [galleryPath, setGalleryPath] = useState("");
  const [galleryPickerOpen, setGalleryPickerOpen] = useState(false);
  const [systemInstallDir, setSystemInstallDir] = useState("");
  const [systemAutostart, setSystemAutostart] = useState(true);
  const [systemStartMenu, setSystemStartMenu] = useState(true);
  const [systemDesktopShortcut, setSystemDesktopShortcut] = useState(false);
  const [systemTray, setSystemTray] = useState(true);
  const [downloadDir, setDownloadDir] = useState("");
  const [downloadAutoSave, setDownloadAutoSave] = useState(true);
  const [downloadKeepStructure, setDownloadKeepStructure] = useState(true);
  const [systemNotifications, setSystemNotifications] = useState(true);
  const [notifyDownloads, setNotifyDownloads] = useState(true);
  const [notifyUploads, setNotifyUploads] = useState(true);
  const [notifySync, setNotifySync] = useState(true);
  const [notifyErrors, setNotifyErrors] = useState(true);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const [info, setInfo] = useState("");

  const isAndroid = runtime?.android ?? false;
  const isLinux = runtime?.platform === "linux";

  useEffect(() => {
    void api.runtimeInfo().then(setRuntime).catch(() => undefined);
    void api.wireguardStatus().then(setWireguard).catch(() => undefined);
  }, []);

  useEffect(() => {
    if (!runtime) return;
    setZtMode(runtime.android ? "embedded" : "system");
  }, [runtime]);

  useEffect(() => {
    void api.ztStatus(ztMode).then(setZt).catch(() => undefined);
    void api.getPlanet(ztMode).then(setPlanetInfo).catch(() => undefined);
  }, [ztMode]);

  useEffect(() => {
    if (isAndroid && ztMode === "system") setNetworkId("");
  }, [isAndroid, ztMode]);

  const updateFtps = <K extends keyof FtpsConfig>(key: K, value: FtpsConfig[K]) => {
    setFtps((current) => ({ ...current, [key]: value }));
  };

  const chooseMode = (next: ConnectionMode) => {
    setError("");
    setInfo("");
    setMode(next);
    setStep(next === "local" ? 2 : 1);
  };

  const connectZt = async (): Promise<boolean> => {
    setError("");
    setInfo("");
    if (!networkId.trim()) {
      setError("Введите Network ID из ZeroTier Central");
      return false;
    }
    setZtBusy(true);
    try {
      const status = await api.ztJoin(networkId.trim(), ztMode);
      setZt(status);
      setZtMessage(status.message);
      setInfo(status.message);
      return true;
    } catch (cause) {
      setError(errorText(cause));
      return false;
    } finally {
      setZtBusy(false);
    }
  };

  const pickPlanet = async () => {
    setPlanetBusy(true);
    setError("");
    setInfo("");
    try {
      const info = await api.pickPlanet(ztMode);
      setPlanetInfo(info);
      setInfo(
        ztMode === "system"
          ? "Файл planet установлен в системный ZeroTier."
          : "Свой planet выбран. Переподключите ZeroTier, чтобы применить.",
      );
    } catch (cause) {
      setError(errorText(cause));
    } finally {
      setPlanetBusy(false);
    }
  };

  const clearPlanet = async () => {
    setPlanetBusy(true);
    setError("");
    setInfo("");
    try {
      const info = await api.clearPlanet(ztMode);
      setPlanetInfo(info);
      setInfo(info.message);
    } catch (cause) {
      setError(errorText(cause));
    } finally {
      setPlanetBusy(false);
    }
  };

  const refreshWireGuard = async () => {
    setWireguard(await api.wireguardStatus());
  };

  const pickWireGuard = async () => {
    setWireguardBusy(true);
    setError("");
    setWireguardMessage("");
    try {
      const path = await api.wireguardPickConfig();
      if (path) {
        await refreshWireGuard();
        setWireguardMessage("Конфигурация выбрана");
      }
    } catch (cause) {
      setError(errorText(cause));
    } finally {
      setWireguardBusy(false);
    }
  };

  const connectWireGuard = async (): Promise<boolean> => {
    setWireguardBusy(true);
    setError("");
    setWireguardMessage("");
    try {
      setWireguardMessage(await api.wireguardConnect());
      await refreshWireGuard();
      return true;
    } catch (cause) {
      setError(errorText(cause));
      return false;
    } finally {
      setWireguardBusy(false);
    }
  };

  const disconnectWireGuard = async () => {
    setWireguardBusy(true);
    setError("");
    setWireguardMessage("");
    try {
      setWireguardMessage(await api.wireguardDisconnect());
      await refreshWireGuard();
    } catch (cause) {
      setError(errorText(cause));
    } finally {
      setWireguardBusy(false);
    }
  };

  const nextFromVpn = async () => {
    setError("");
    setInfo("");
    if (mode === "zerotier") {
      if (await connectZt()) setStep(2);
      return;
    }
    if (mode === "wireguard") {
      if (!wireguard?.configured) {
        setError("Выберите конфигурацию WireGuard (.conf)");
        return;
      }
      if (wireguard.connected || (await connectWireGuard())) setStep(2);
    }
  };

  const backFromFtps = () => {
    setError("");
    setInfo("");
    setStep(mode === "local" ? 0 : 1);
  };

  const test = async () => {
    setError("");
    setInfo("");
    setBusy(true);
    try {
      if (mode === "wireguard" && !wireguard?.connected) {
        if (!(await connectWireGuard())) return;
      }
      await api.testConnection(ftps, password, networkId.trim(), mode, ztMode);
      setInfo("FTPS-соединение установлено, доступ к папке есть.");
    } catch (cause) {
      const certificate = parseCertificateError(cause);
      if (certificate) {
        setCertPrompt({ certificate, retry: "test" });
      } else {
        setError(errorText(cause));
      }
    } finally {
      setBusy(false);
    }
  };

  const trustCertificate = async () => {
    if (!certPrompt) return;
    const retry = certPrompt.retry;
    const skipIntegration = certPrompt.skipIntegration;
    setCertBusy(true);
    setError("");
    try {
      await api.trustFtpsCertificate(certPrompt.certificate);
      setCertPrompt(null);
      if (retry === "test") {
        await test();
      } else {
        await save(skipIntegration);
      }
    } catch (cause) {
      setCertPrompt(null);
      setError(errorText(cause));
    } finally {
      setCertBusy(false);
    }
  };

  const save = async (skipIntegration = false) => {
    setError("");
    setInfo("");
    setBusy(true);
    try {
      if (mode === "wireguard" && !wireguard?.connected) {
        if (!(await connectWireGuard())) return;
      }
      const installDir = skipIntegration ? "" : systemInstallDir.trim();
      const config = await api.saveSetup({
        zerotierNetworkId: networkId.trim(),
        connectionMode: mode,
        zerotierMode: ztMode,
        ftps,
        password,
        remoteGalleryPath: galleryPath.trim(),
        systemInstallDir: isAndroid ? undefined : installDir,
        systemAutostart: skipIntegration ? false : systemAutostart,
        systemStartMenu: skipIntegration ? false : systemStartMenu,
        systemDesktopShortcut: skipIntegration ? false : systemDesktopShortcut,
        systemTray: skipIntegration ? false : systemTray,
        systemNotifications,
        notifyDownloads,
        notifyUploads,
        notifySync,
        notifyErrors,
        downloadDir: isAndroid ? undefined : downloadDir.trim(),
        downloadAutoSave,
        downloadKeepStructure,
      });
      if (!isAndroid && installDir) {
        setInfo(await api.installSystem(installDir));
        onDone(await api.getConfig());
      } else {
        onDone(config);
      }
    } catch (cause) {
      const certificate = parseCertificateError(cause);
      if (certificate) {
        setCertPrompt({ certificate, retry: "save", skipIntegration });
      } else {
        setError(errorText(cause));
      }
    } finally {
      setBusy(false);
    }
  };

  return (
    <div className="setup-wrap">
      <div className="card setup-card">
        <div className="brand" style={{ padding: 0, marginBottom: 18 }}>
          <div className="brand-mark">
            <CloudMark />
          </div>
          <div>
            <h1>ZeroNAS</h1>
            <small>Первый запуск: подключение, NAS и доступ к файлам</small>
          </div>
        </div>

        <div className="steps">
          <div className={`step-dot ${step >= 0 ? "active" : ""}`} />
          <div className={`step-dot ${step >= 1 ? "active" : ""}`} />
          <div className={`step-dot ${step >= 2 ? "active" : ""}`} />
          {!isAndroid && <div className={`step-dot ${step >= 3 ? "active" : ""}`} />}
        </div>

        {step === 0 && (
          <div className="stack">
            <div>
              <h3>1. Способ подключения</h3>
              <p className="muted small">
                Выберите, как ZeroNAS будет добираться до FTPS-сервера. VPN встроен в
                приложение, отдельная программа не нужна.
              </p>
            </div>
            <div className="setup-choices">
              <button className="setup-choice" onClick={() => chooseMode("zerotier")}>
                <span className="setup-choice-title">ZeroTier</span>
                <span className="setup-choice-text">
                  Системный или встроенный ZeroTier через Network ID. Сервис нужно
                  авторизовать в ZeroTier Central.
                </span>
              </button>
              <button className="setup-choice" onClick={() => chooseMode("wireguard")}>
                <span className="setup-choice-title">WireGuard</span>
                <span className="setup-choice-text">
                  Собственный WireGuard-сервер. Подключение по файлу конфигурации
                  .conf.
                </span>
              </button>
              <button className="setup-choice" onClick={() => chooseMode("local")}>
                <span className="setup-choice-title">Local</span>
                <span className="setup-choice-text">
                  Прямое подключение по локальной сети или IP без VPN.
                </span>
              </button>
            </div>
          </div>
        )}

        {step === 1 && mode === "zerotier" && (
          <div className="stack">
            <div>
              <h3>2. Сеть ZeroTier</h3>
              <p className="muted small">
                Выберите, какой ZeroTier использовать для подключения к NAS. Системный
                рекомендуется на Windows и Linux: он работает отдельно и не нагружает
                процесс ZeroNAS.
              </p>
            </div>
            <div className="setup-choices">
              <button
                className={`setup-choice ${ztMode === "system" ? "active" : ""}`}
                onClick={() => setZtMode("system")}
              >
                <span className="setup-choice-title">
                  Системный ZeroTier {isAndroid ? "" : "(рекомендуется)"}
                </span>
                <span className="setup-choice-text">
                  {isAndroid
                    ? "Откроется приложение ZeroTier One. Сеть и planet настраиваются в нём."
                    : "Установленный ZeroTier One. Управление сетями и planet доступно здесь."}
                </span>
              </button>
              <button
                className={`setup-choice ${ztMode === "embedded" ? "active" : ""}`}
                onClick={() => setZtMode("embedded")}
              >
                <span className="setup-choice-title">Встроенный модуль</span>
                <span className="setup-choice-text">
                  libzt работает внутри ZeroNAS. Ничего устанавливать не нужно.
                </span>
              </button>
            </div>
            {ztMode === "system" && (
              <div className="hint">
                {isAndroid
                  ? "На Android ZeroNAS не управляет сетями ZeroTier: добавьте сеть и авторизуйте устройство в приложении ZeroTier One."
                  : "Для этого режима нужен установленный и запущенный ZeroTier One."}
              </div>
            )}
            {isLinux && ztMode === "system" && (
              <div className="hint">
                Поддерживаются оба варианта установки:{" "}
                <span className="mono">sudo apt install zerotier-one</span> или{" "}
                <span className="mono">sudo snap install zerotier</span>.
              </div>
            )}
            {isAndroid && ztMode === "system" ? (
              <div className="row">
                <button
                  className="btn primary"
                  onClick={() => void api.ztOpenAndroid("")}
                >
                  Открыть приложение ZeroTier
                </button>
                <span className="spacer" />
                <button className="btn ghost" onClick={() => setStep(0)}>
                  Назад
                </button>
                <button className="btn" onClick={() => setStep(2)}>
                  Далее
                </button>
              </div>
            ) : (
              <>
            <div className="row">
              <button className="btn ghost" onClick={() => void api.ztOpenHelp()}>
                {isAndroid ? "Открыть приложение ZeroTier" : "Скачать ZeroTier"}
              </button>
            </div>
            <div className="field">
              <label>ZeroTier Network ID <span className="req">*</span></label>
              <input
                value={networkId}
                onChange={(event) => setNetworkId(event.target.value)}
                placeholder="8056c2e21c000001"
                spellCheck={false}
                autoCapitalize="none"
                autoCorrect="off"
              />
            </div>
            <div className="row">
              <button className="btn primary" onClick={() => void connectZt()} disabled={ztBusy}>
                {ztBusy
                  ? "Подключение…"
                  : ztMode === "system" && isAndroid
                    ? "Открыть ZeroTier"
                    : "Подключить сеть"}
              </button>
              <span className="spacer" />
              <button className="btn ghost" onClick={() => setStep(0)}>
                Назад
              </button>
              <button className="btn" onClick={() => void nextFromVpn()}>
                Далее
              </button>
            </div>

            {!(isAndroid && ztMode === "system") && (
              <div className="field" style={{ marginTop: 4 }}>
                <label>Корневой сервер ZeroTier (planet)</label>
                <span className="hint">
                  {ztMode === "system"
                    ? planetInfo?.systemConfigured
                      ? `Свой planet установлен в систему: ${planetInfo.size} байт`
                      : "Используются стандартные корни системного ZeroTier"
                    : planetInfo?.configured
                      ? `Свой planet: ${planetInfo.size} байт`
                      : "Используются встроенные корни ZeroTier"}
                </span>
                <div className="row" style={{ marginTop: 6 }}>
                  <button
                    className="btn primary"
                    onClick={() => void pickPlanet()}
                    disabled={planetBusy}
                  >
                    {planetBusy ? "Чтение…" : "Выбрать planet"}
                  </button>
                  {(ztMode === "system"
                    ? planetInfo?.systemConfigured
                    : planetInfo?.configured) && (
                    <button
                      className="btn danger ghost"
                      onClick={() => void clearPlanet()}
                      disabled={planetBusy}
                    >
                      Убрать
                    </button>
                  )}
                  {ztMode === "embedded" && planetInfo?.configured && (
                    <button
                      className="btn"
                      onClick={() => void connectZt()}
                      disabled={ztBusy || !networkId.trim()}
                    >
                      Переподключить
                    </button>
                  )}
                </div>
                <span className="hint">
                  {ztMode === "system"
                    ? "planet будет установлен в системный ZeroTier One. Windows запросит UAC, Linux — pkexec; после этого служба перезапустится."
                    : "Необязательно. Свой planet заменяет корневые серверы ZeroTier и применяется после переподключения сети."}
                </span>
              </div>
            )}
            {ztMessage && <div className="hint">{ztMessage}</div>}
            {zt?.address && <div className="hint mono">Node ID: {zt.address}</div>}
            {zt && zt.networks.length > 0 && (
              <div>
                <div className="small muted" style={{ marginBottom: 6 }}>
                  Сети ZeroTier
                </div>
                {zt.networks.map((network) => (
                  <div className="zt-network" key={network.id}>
                    <div>
                      <div className="mono">{network.id}</div>
                      <div className="small muted">{network.name || "Без названия"}</div>
                    </div>
                    <span
                      className={`chip ${
                        network.status === "OK" || network.status === "APP" ? "ok" : "warn"
                      }`}
                    >
                      {network.status === "APP" ? "в приложении" : network.status}
                    </span>
                  </div>
                ))}
              </div>
            )}
            {zt && !zt.available && !isAndroid && ztMode === "embedded" && (
              <div className="hint">
                Встроенный ZeroTier ещё не запущен. Нажмите «Подключить сеть» — приложение
                поднимет его автоматически.
              </div>
            )}
            {zt && !zt.available && !isAndroid && ztMode === "system" && (
              <div className="hint">
                ZeroTier One не найден. Установите его по ссылке выше и запустите службу.
              </div>
            )}
              </>
            )}
          </div>
        )}

        {step === 1 && mode === "wireguard" && (
          <div className="stack">
            <div>
              <h3>2. WireGuard</h3>
              <p className="muted small">
                Выберите файл .conf с ключами и адресом вашего WireGuard-сервера.
                Туннель работает внутри ZeroNAS, отдельное приложение и права
                администратора не нужны.
              </p>
            </div>
            <div className="field">
              <label>Конфигурация WireGuard (.conf)</label>
              <div className="row">
                <input
                  value={wireguard?.configPath || ""}
                  readOnly
                  placeholder="Выберите .conf с сервером WireGuard"
                  spellCheck={false}
                />
                <button
                  className="btn"
                  onClick={() => void pickWireGuard()}
                  disabled={wireguardBusy}
                >
                  Выбрать
                </button>
              </div>
            </div>
            <div className="row">
              <button
                className="btn primary"
                onClick={() => void connectWireGuard()}
                disabled={wireguardBusy || !wireguard?.configured}
              >
                {wireguard?.connected ? "Переподключить" : "Подключить"}
              </button>
              <button
                className="btn"
                onClick={() => void disconnectWireGuard()}
                disabled={wireguardBusy || !wireguard?.connected}
              >
                Отключить
              </button>
              {!isAndroid && (
                <button className="btn ghost" onClick={() => void api.wireguardOpenHelp()}>
                  Помощь
                </button>
              )}
              <span className="spacer" />
              <button className="btn ghost" onClick={() => setStep(0)}>
                Назад
              </button>
              <button className="btn" onClick={() => void nextFromVpn()} disabled={wireguardBusy}>
                Далее
              </button>
            </div>
            {wireguard?.message && <div className="hint">{wireguard.message}</div>}
            {wireguardMessage && <div className="success">{wireguardMessage}</div>}
          </div>
        )}

        {step === 2 && (
          <div className="stack">
            <div>
              <h3>3. Доступ к NAS (FTPS)</h3>
              <p className="muted small">
                Укажите данные FTPS-сервера NAS. Права определяет сам NAS: приложение
                аутентифицируется от вашего пользователя FTPS. Сертификат подтверждается
                при проверке подключения.
              </p>
              <div className="hint">
                {mode === "local" &&
                  "Локальный режим: укажите LAN-имя или IP NAS. Телефон и NAS должны быть в одной сети."}
                {mode === "zerotier" &&
                  "ZeroTier: укажите IP или имя NAS внутри вашей сети ZeroTier."}
                {mode === "wireguard" &&
                  "WireGuard: укажите IP или имя NAS внутри вашей WireGuard-сети. Для внутренних имён используйте IP."}
                <br />
                Файлы и папки открываются от корня FTPS-сервера — все начальные папки видны
                сразу.
              </div>
            </div>
            <div className="grid two">
              <div className="field">
                <label>Host / IP NAS <span className="req">*</span></label>
                <input
                  value={ftps.host}
                  onChange={(event) => updateFtps("host", event.target.value)}
                  placeholder="192.168.191.10 или nas.local"
                  spellCheck={false}
                />
              </div>
              <div className="field">
                <label>Порт <span className="req">*</span></label>
                <input
                  type="number"
                  value={ftps.port}
                  onChange={(event) => updateFtps("port", Number(event.target.value) || 21)}
                />
              </div>
              <div className="field">
                <label>Режим TLS</label>
                <select
                  value={ftps.tlsMode || "auto"}
                  onChange={(event) => updateFtps("tlsMode", event.target.value)}
                >
                  <option value="auto">Авто: explicit (21), затем implicit (990)</option>
                  <option value="explicit">Explicit FTPS (AUTH TLS)</option>
                  <option value="implicit">Implicit FTPS (TLS сразу)</option>
                </select>
              </div>
              <div className="field">
                <label>Домен (если используется)</label>
                <input
                  value={ftps.domain}
                  onChange={(event) => updateFtps("domain", event.target.value)}
                  placeholder="Обычно не требуется"
                  spellCheck={false}
                />
              </div>
              <div className="field">
                <label>Пользователь FTPS <span className="req">*</span></label>
                <input
                  value={ftps.username}
                  onChange={(event) => updateFtps("username", event.target.value)}
                  placeholder="user"
                  autoCapitalize="none"
                  spellCheck={false}
                />
              </div>
              <div className="field">
                <label>Пароль FTPS</label>
                <input
                  type="password"
                  value={password}
                  onChange={(event) => setPassword(event.target.value)}
                  autoComplete="current-password"
                />
              </div>
              <div className="field" style={{ gridColumn: "1 / -1" }}>
                <label>Папка галереи на NAS (полный путь от корня сервера)</label>
                <div className="row">
                  <input
                    value={galleryPath}
                    onChange={(event) => setGalleryPath(event.target.value)}
                    placeholder="Например, Save/Галерея или оставьте пустым (по умолчанию «Галерея»)"
                    spellCheck={false}
                  />
                  <button
                    className="btn"
                    onClick={() => setGalleryPickerOpen(true)}
                    disabled={!password.trim()}
                    title={
                      password.trim()
                        ? "Выбрать папку на NAS"
                        : "Сначала введите пароль FTPS"
                    }
                  >
                    Выбрать папку
                  </button>
                </div>
                <span className="hint">
                  Можно выбрать существующую папку в проводнике (после проверки соединения
                  и подтверждения сертификата) или указать полный путь вручную. Позже папку
                  можно изменить в настройках.
                </span>
              </div>
            </div>
            <div className="row">
              <button className="btn" onClick={test} disabled={busy}>
                Проверить соединение
              </button>
              <span className="spacer" />
              <button className="btn ghost" onClick={backFromFtps} disabled={busy}>
                Назад
              </button>
              <button
                className="btn primary"
                onClick={() => (isAndroid ? void save() : setStep(3))}
                disabled={busy}
              >
                {busy ? "Сохранение…" : isAndroid ? "Сохранить и войти" : "Далее"}
              </button>
            </div>
            <div className="hint">
              Пароль хранится в системном хранилище (Windows Credential Manager / Secret
              Service). На Android — в приватном каталоге приложения, недоступном другим
              приложениям.
            </div>
          </div>
        )}

        {!isAndroid && step === 3 && (
          <div className="stack">
            <div>
              <h3>4. Интеграция с системой</h3>
              <p className="muted small">
                {isLinux
                  ? "ZeroNAS уже интегрирован в систему через пакет. Настройте автозапуск, работу в трее и уведомления."
                  : "Можно установить ZeroNAS в системную папку, включить автозапуск, работу в трее и уведомления. Все параметры потом можно изменить в настройках."}
              </p>
            </div>
            {!isLinux && (
              <div className="field">
                <label>Куда установить</label>
                <div className="row">
                  <input
                    value={systemInstallDir}
                    onChange={(event) => setSystemInstallDir(event.target.value)}
                    placeholder="Оставьте пустым, чтобы не устанавливать"
                    spellCheck={false}
                  />
                  <button
                    className="btn"
                    onClick={async () => {
                      try {
                        const picked = await api.pickLocalFolder();
                        if (picked) setSystemInstallDir(picked);
                      } catch (cause) {
                        setError(errorText(cause));
                      }
                    }}
                  >
                    Выбрать
                  </button>
                </div>
                <span className="hint">
                  Если указать папку, приложение скопируется туда и перезапустится.
                </span>
              </div>
            )}
            <label className="check-row">
              <input
                type="checkbox"
                checked={systemAutostart}
                onChange={(event) => setSystemAutostart(event.target.checked)}
              />
              Запускать при входе в систему
            </label>
            {!isLinux && (
              <label className="check-row">
                <input
                  type="checkbox"
                  checked={systemStartMenu}
                  onChange={(event) => setSystemStartMenu(event.target.checked)}
                />
                Добавить в меню «Пуск» / меню приложений
              </label>
            )}
            {!isLinux && (
              <label className="check-row">
                <input
                  type="checkbox"
                  checked={systemDesktopShortcut}
                  onChange={(event) => setSystemDesktopShortcut(event.target.checked)}
                />
                Создать ярлык на рабочем столе
              </label>
            )}
            <label className="check-row">
              <input
                type="checkbox"
                checked={systemTray}
                onChange={(event) => setSystemTray(event.target.checked)}
              />
              Работать в фоне и сворачиваться в трей
            </label>
            <div className="card" style={{ marginTop: 4, background: "rgba(6, 10, 22, 0.45)" }}>
              <h3>Загрузки на ПК</h3>
              <div className="field">
                <label>Папка, куда сохранять скачанное</label>
                <div className="row">
                  <input
                    value={downloadDir}
                    onChange={(event) => setDownloadDir(event.target.value)}
                    placeholder="Например, G:\Downloads\ZeroNAS"
                    spellCheck={false}
                  />
                  <button
                    className="btn"
                    onClick={async () => {
                      try {
                        const picked = await api.pickLocalFolder();
                        if (picked) setDownloadDir(picked);
                      } catch (cause) {
                        setError(errorText(cause));
                      }
                    }}
                  >
                    Выбрать папку
                  </button>
                </div>
                <span className="hint">
                  Если указана, скачивание идёт сразу туда без диалога.
                </span>
              </div>
              <div className="row" style={{ marginTop: 10 }}>
                <label className="check-row" style={{ marginTop: 0 }}>
                  <input
                    type="checkbox"
                    checked={downloadAutoSave}
                    onChange={(event) => setDownloadAutoSave(event.target.checked)}
                  />
                  Сохранять без подтверждения в выбранную папку
                </label>
                <label className="check-row" style={{ marginTop: 0 }}>
                  <input
                    type="checkbox"
                    checked={downloadKeepStructure}
                    onChange={(event) => setDownloadKeepStructure(event.target.checked)}
                  />
                  Сохранять структуру папок
                </label>
              </div>
            </div>
            <label className="check-row">
              <input
                type="checkbox"
                checked={systemNotifications}
                onChange={(event) => setSystemNotifications(event.target.checked)}
              />
              Показывать системные уведомления
            </label>
            {systemNotifications && (
              <div className="row">
                <label className="check-row" style={{ marginTop: 0 }}>
                  <input
                    type="checkbox"
                    checked={notifyDownloads}
                    onChange={(event) => setNotifyDownloads(event.target.checked)}
                  />
                  Скачивание
                </label>
                <label className="check-row" style={{ marginTop: 0 }}>
                  <input
                    type="checkbox"
                    checked={notifyUploads}
                    onChange={(event) => setNotifyUploads(event.target.checked)}
                  />
                  Загрузка
                </label>
                <label className="check-row" style={{ marginTop: 0 }}>
                  <input
                    type="checkbox"
                    checked={notifySync}
                    onChange={(event) => setNotifySync(event.target.checked)}
                  />
                  Синхронизация
                </label>
                <label className="check-row" style={{ marginTop: 0 }}>
                  <input
                    type="checkbox"
                    checked={notifyErrors}
                    onChange={(event) => setNotifyErrors(event.target.checked)}
                  />
                  Ошибки
                </label>
              </div>
            )}
            <div className="row">
              <button className="btn ghost" onClick={() => setStep(2)} disabled={busy}>
                Назад
              </button>
              <button className="btn" onClick={() => void save(true)} disabled={busy}>
                Пропустить интеграцию
              </button>
              <span className="spacer" />
              <button className="btn primary" onClick={() => void save()} disabled={busy}>
                {busy
                  ? "Сохранение…"
                  : systemInstallDir.trim()
                    ? "Сохранить и установить"
                    : "Сохранить и войти"}
              </button>
            </div>
          </div>
        )}

        {error && <div className="error" style={{ marginTop: 14 }}>{error}</div>}
        {info && <div className="success" style={{ marginTop: 14 }}>{info}</div>}
      </div>
      <CertificateDialog
        certificate={certPrompt?.certificate ?? null}
        busy={certBusy}
        onCancel={() => {
          if (!certBusy) setCertPrompt(null);
        }}
        onTrust={() => void trustCertificate()}
      />
      <FolderPickerDialog
        open={galleryPickerOpen}
        title="Папка галереи на NAS"
        description="Выберите папку от корня FTPS-сервера для сохранения фото и видео."
        confirmLabel="Выбрать для галереи"
        initialPath={galleryPath}
        listPath={(path) =>
          api.ftpsListDraft(
            ftps,
            password,
            path,
            networkId.trim(),
            mode,
            ztMode,
          )
        }
        onCancel={() => setGalleryPickerOpen(false)}
        onSelect={(path) => {
          setGalleryPath(path);
          setGalleryPickerOpen(false);
        }}
      />
    </div>
  );
}
