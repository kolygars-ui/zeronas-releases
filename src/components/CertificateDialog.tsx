import { formatFingerprint } from "../api";
import type { CertificateInfo } from "../types";

interface Props {
  certificate: CertificateInfo | null;
  busy: boolean;
  onTrust: () => void;
  onCancel: () => void;
}

function formatCertTime(seconds: number): string {
  if (!seconds || !Number.isFinite(seconds)) return "—";
  return new Date(seconds * 1000).toLocaleString();
}

export default function CertificateDialog({
  certificate,
  busy,
  onTrust,
  onCancel,
}: Props) {
  if (!certificate) return null;
  return (
    <div
      className="confirm-backdrop"
      onMouseDown={(event) => {
        if (event.target === event.currentTarget && !busy) onCancel();
      }}
    >
      <div className="confirm-card cert-card" role="dialog" aria-modal="true">
        <h3>Доверять сертификату FTPS?</h3>
        <p>
          Сервер <strong>{certificate.host}</strong> предъявил сертификат, которому
          приложение ещё не доверяет. Обычно так бывает у NAS с самоподписанным
          сертификатом. Подтвердите доверие только если это ваш NAS.
        </p>
        <dl className="cert-details">
          <dt>Fingerprint SHA-256</dt>
          <dd className="mono">{formatFingerprint(certificate.fingerprint)}</dd>
          {certificate.subject && (
            <>
              <dt>Субъект</dt>
              <dd className="mono">{certificate.subject}</dd>
            </>
          )}
          {certificate.issuer && (
            <>
              <dt>Издатель</dt>
              <dd className="mono">{certificate.issuer}</dd>
            </>
          )}
          <dt>Действителен</dt>
          <dd>
            {formatCertTime(certificate.notBefore)} —{" "}
            {formatCertTime(certificate.notAfter)}
          </dd>
        </dl>
        <p className="muted small">
          Решение сохраняется для этого адреса и отпечатка. Если сертификат на NAS
          изменится, приложение снова запросит подтверждение.
        </p>
        <div className="row end">
          <button className="btn" onClick={onCancel} disabled={busy}>
            Отмена
          </button>
          <button className="btn primary" onClick={onTrust} disabled={busy}>
            {busy ? "Сохранение…" : "Доверять и продолжить"}
          </button>
        </div>
      </div>
    </div>
  );
}
