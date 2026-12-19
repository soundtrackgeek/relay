import { Download, ExternalLink, RefreshCw, X } from "lucide-react";
import type { UpdateStatus } from "../types/relay";

interface UpdateBannerProps {
  status: UpdateStatus;
  onInstall: () => void;
  onOpenRelease: (url: string) => void;
  onDismiss: () => void;
}

export function UpdateBanner({
  status,
  onInstall,
  onOpenRelease,
  onDismiss,
}: UpdateBannerProps) {
  const show =
    status.state === "available" ||
    status.state === "downloading" ||
    status.state === "installing";
  if (!show) return null;

  return (
    <div className="update-banner">
      <div className="update-banner-left">
        <RefreshCw
          size={14}
          className={
            status.state === "downloading" || status.state === "installing"
              ? "spin"
              : undefined
          }
        />
        <span>
          {status.state === "available" && (
            <>
              <strong>Relay v{status.latest_version}</strong> is available
              (you have v{status.current_version}).
            </>
          )}
          {status.state === "downloading" && (
            <>
              Downloading Relay v{status.latest_version}
              {status.progress_percent != null
                ? ` (${status.progress_percent}%)`
                : "…"}
            </>
          )}
          {status.state === "installing" && (
            <>Installing Relay v{status.latest_version} and restarting…</>
          )}
        </span>
        {(status.state === "downloading" || status.state === "installing") && (
          <div className="progress-track">
            <div
              className="progress-fill"
              style={{ width: `${status.progress_percent ?? 10}%` }}
            />
          </div>
        )}
      </div>
      <div className="update-banner-actions">
        {status.state === "available" && status.can_auto_install && (
          <button className="btn btn-primary btn-sm" onClick={onInstall}>
            <Download size={13} />
            Install &amp; Restart
          </button>
        )}
        {status.state === "available" &&
          !status.can_auto_install &&
          status.download_url && (
            <button
              className="btn btn-primary btn-sm"
              onClick={() => onOpenRelease(status.download_url!)}
            >
              <ExternalLink size={13} />
              Download Release
            </button>
          )}
        {status.state === "available" && (
          <button
            className="icon-btn"
            onClick={onDismiss}
            title="Dismiss"
            aria-label="Dismiss update banner"
          >
            <X size={14} />
          </button>
        )}
      </div>
    </div>
  );
}
