import { useState } from "react";
import {
  Archive,
  ChevronDown,
  ChevronRight,
  FileEdit,
  Folder as FolderIcon,
  Inbox,
  MailWarning,
  Paperclip,
  PenSquare,
  Plus,
  RefreshCw,
  Send,
  Settings,
  Sparkles,
  Star,
  Trash2,
} from "lucide-react";
import type {
  AccountWithStats,
  Folder,
  FolderRole,
  SelectedView,
  UpdateStatus,
} from "../types/relay";
import { formatRelativeDate, providerColor } from "../utils/format";

interface SidebarProps {
  accounts: AccountWithStats[];
  folders: Folder[];
  selectedView: SelectedView;
  draftCount: number;
  isSyncing: boolean;
  updateStatus: UpdateStatus;
  appVersion: string;
  onSelectView: (view: SelectedView) => void;
  onCompose: () => void;
  onAddAccount: () => void;
  onSync: () => void;
  onOpenSettings: (tab?: "accounts" | "general" | "rules" | "updates" | "ai") => void;
  onCreateFolder: (accountId: string, name: string) => Promise<void>;
  onToggleAi: () => void;
  onCheckUpdate: () => void;
}

function folderIcon(role: FolderRole) {
  switch (role) {
    case "inbox":
      return <Inbox size={14} />;
    case "sent":
      return <Send size={14} />;
    case "drafts":
      return <FileEdit size={14} />;
    case "trash":
      return <Trash2 size={14} />;
    case "spam":
      return <MailWarning size={14} />;
    case "archive":
      return <Archive size={14} />;
    case "starred":
      return <Star size={14} />;
    case "all_mail":
      return <Paperclip size={14} />;
    default:
      return <FolderIcon size={14} />;
  }
}

export function Sidebar({
  accounts,
  folders,
  selectedView,
  draftCount,
  isSyncing,
  updateStatus,
  appVersion,
  onSelectView,
  onCompose,
  onAddAccount,
  onSync,
  onOpenSettings,
  onCreateFolder,
  onToggleAi,
  onCheckUpdate,
}: SidebarProps) {
  const [collapsed, setCollapsed] = useState<Record<string, boolean>>({});
  const [addingFor, setAddingFor] = useState<string | null>(null);
  const [newFolderName, setNewFolderName] = useState("");
  const [creatingFolder, setCreatingFolder] = useState(false);

  const submitNewFolder = async (accountId: string) => {
    const trimmed = newFolderName.trim();
    if (!trimmed) {
      setAddingFor(null);
      return;
    }
    setCreatingFolder(true);
    try {
      await onCreateFolder(accountId, trimmed);
      setNewFolderName("");
      setAddingFor(null);
    } finally {
      setCreatingFolder(false);
    }
  };
  const totalUnread = accounts.reduce((sum, a) => sum + a.unread_count, 0);
  const lastSync = accounts
    .map((a) => a.last_synced_at)
    .filter((v): v is string => !!v)
    .sort()
    .pop();

  const toggleAccount = (id: string) => {
    setCollapsed((prev) => ({ ...prev, [id]: !prev[id] }));
  };

  return (
    <aside className="sidebar">
      <div className="sidebar-header">
        <div className="brand-row">
          <div className="brand-title">
            <div className="brand-mark">
              <Send size={13} />
            </div>
            Relay
          </div>
          <button
            className="icon-btn"
            onClick={onSync}
            disabled={isSyncing || accounts.length === 0}
            title={
              lastSync
                ? `Sync now (last: ${formatRelativeDate(lastSync)})`
                : "Sync all accounts"
            }
          >
            <RefreshCw size={14} className={isSyncing ? "spin" : undefined} />
          </button>
        </div>
        <button
          className="compose-btn"
          onClick={onCompose}
          disabled={accounts.length === 0}
        >
          <PenSquare size={14} />
          Compose
        </button>
      </div>

      <div className="sidebar-scroll">
        <button
          className={`nav-item ${selectedView.kind === "unified_inbox" ? "active" : ""}`}
          onClick={() =>
            onSelectView({
              kind: "unified_inbox",
              folderRole: "inbox",
              label: "All Inboxes",
            })
          }
        >
          <span className="nav-item-left">
            <Inbox size={15} />
            <span>All Inboxes</span>
          </span>
          {totalUnread > 0 && <span className="nav-badge">{totalUnread}</span>}
        </button>

        <button
          className={`nav-item ${selectedView.kind === "starred" ? "active" : ""}`}
          onClick={() =>
            onSelectView({
              kind: "starred",
              label: "Starred",
            })
          }
        >
          <span className="nav-item-left">
            <Star size={15} />
            <span>Starred</span>
          </span>
        </button>

        <button
          className={`nav-item ${selectedView.kind === "drafts" ? "active" : ""}`}
          onClick={() =>
            onSelectView({
              kind: "drafts",
              label: "Drafts",
            })
          }
        >
          <span className="nav-item-left">
            <FileEdit size={15} />
            <span>Local Drafts</span>
          </span>
          {draftCount > 0 && <span className="nav-badge">{draftCount}</span>}
        </button>

        {accounts.map((acc) => {
          const isOpen = !collapsed[acc.id];
          const accFolders = folders.filter((f) => f.account_id === acc.id);
          return (
            <div key={acc.id} className="account-group">
              <div style={{ display: "flex", alignItems: "center", gap: 2 }}>
                <button
                  className="account-group-header"
                  style={{ flex: 1, minWidth: 0 }}
                  onClick={() => toggleAccount(acc.id)}
                  title={acc.email}
                >
                  <span className="account-group-left">
                    {isOpen ? <ChevronDown size={13} /> : <ChevronRight size={13} />}
                    <span
                      className="provider-dot"
                      style={{ background: providerColor(acc.provider) }}
                    />
                    <span style={{ overflow: "hidden", textOverflow: "ellipsis" }}>
                      {acc.display_name || acc.email}
                    </span>
                  </span>
                  {acc.unread_count > 0 && (
                    <span className="nav-badge">{acc.unread_count}</span>
                  )}
                </button>
                <button
                  className="icon-btn"
                  style={{ padding: 4, flexShrink: 0 }}
                  title={`New folder / label in ${acc.display_name || acc.email}`}
                  onClick={() => {
                    setAddingFor((cur) => (cur === acc.id ? null : acc.id));
                    setNewFolderName("");
                    if (collapsed[acc.id]) {
                      setCollapsed((prev) => ({ ...prev, [acc.id]: false }));
                    }
                  }}
                >
                  <Plus size={12} />
                </button>
              </div>

              {addingFor === acc.id && (
                <div style={{ padding: "4px 6px 6px 14px", display: "flex", gap: 4 }}>
                  <input
                    className="input"
                    style={{ padding: "4px 7px", fontSize: 12 }}
                    placeholder="New folder / label…"
                    value={newFolderName}
                    autoFocus
                    disabled={creatingFolder}
                    onChange={(e) => setNewFolderName(e.target.value)}
                    onKeyDown={(e) => {
                      if (e.key === "Enter") submitNewFolder(acc.id);
                      if (e.key === "Escape") {
                        setAddingFor(null);
                        setNewFolderName("");
                      }
                    }}
                  />
                  <button
                    className="btn btn-primary btn-sm"
                    style={{ padding: "4px 8px" }}
                    disabled={creatingFolder || !newFolderName.trim()}
                    onClick={() => submitNewFolder(acc.id)}
                  >
                    Add
                  </button>
                </div>
              )}

              {isOpen && (
                <div className="folder-sublist">
                  {accFolders.length === 0 ? (
                    <button
                      className="nav-item"
                      onClick={onSync}
                      style={{ color: "var(--text-muted)", fontSize: 12 }}
                    >
                      <span className="nav-item-left">
                        <RefreshCw size={12} />
                        <span>Sync to load folders</span>
                      </span>
                    </button>
                  ) : (
                    accFolders.map((folder) => {
                      const active =
                        selectedView.kind === "folder" &&
                        selectedView.folderId === folder.id;
                      return (
                        <button
                          key={folder.id}
                          className={`nav-item ${active ? "active" : ""}`}
                          onClick={() =>
                            onSelectView({
                              kind: "folder",
                              accountId: acc.id,
                              folderId: folder.id,
                              folderName: folder.remote_name,
                              folderRole: folder.role,
                              label: `${folder.display_name} · ${acc.display_name}`,
                            })
                          }
                        >
                          <span className="nav-item-left">
                            {folderIcon(folder.role)}
                            <span>{folder.display_name}</span>
                          </span>
                          {folder.unread_count > 0 && (
                            <span className="nav-badge">{folder.unread_count}</span>
                          )}
                        </button>
                      );
                    })
                  )}
                </div>
              )}
            </div>
          );
        })}

        <button className="add-account-btn" onClick={onAddAccount}>
          <Plus size={14} />
          Add Gmail or Yahoo Account
        </button>
      </div>

      <div className="sidebar-footer">
        <div className="footer-row">
          <button className="footer-btn highlight" onClick={onToggleAi}>
            <Sparkles size={13} />
            Ask agy
          </button>
          <button
            className="footer-btn"
            onClick={() => onOpenSettings("general")}
          >
            <Settings size={13} />
            Settings
          </button>
        </div>
        <div className="update-pill-row">
          <span className="version-tag">v{appVersion}</span>
          <button
            className="check-update-btn"
            onClick={onCheckUpdate}
            disabled={updateStatus.state === "checking"}
            title={updateStatus.message ?? "Check GitHub Releases for updates"}
          >
            {updateStatus.state === "checking" ? (
              <RefreshCw size={11} className="spin" />
            ) : (
              updateStatus.state === "available" && <span className="update-dot" />
            )}
            <span>
              {updateStatus.state === "checking"
                ? "Checking…"
                : updateStatus.state === "available"
                  ? `Update v${updateStatus.latest_version}`
                  : "Check for Update"}
            </span>
          </button>
        </div>
      </div>
    </aside>
  );
}
