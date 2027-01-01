import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { api } from "./api/tauri";
import { AccountModal } from "./components/AccountModal";
import { AiDrawer } from "./components/AiDrawer";
import { ComposeModal } from "./components/ComposeModal";
import { MessageDetailPane } from "./components/MessageDetail";
import { MessageList } from "./components/MessageList";
import { SettingsModal, type SettingsTab } from "./components/SettingsModal";
import { Sidebar } from "./components/Sidebar";
import { UpdateBanner } from "./components/UpdateBanner";
import { useServerSearch } from "./hooks/useServerSearch";
import type {
  AccountWithStats,
  AppInfo,
  AppSettings,
  ComposeSeed,
  Draft,
  Folder,
  MessageDetail,
  MessageSummary,
  ProviderKind,
  SearchRequest,
  SelectedView,
  UpdateStatus,
} from "./types/relay";

const DEFAULT_SETTINGS: AppSettings = {
  update_check_on_startup: true,
  update_check_interval_minutes: 30,
  sync_interval_minutes: 5,
  initial_sync_limit: 100,
  theme: "system",
  mcp_allow_send: false,
  mcp_allow_delete: false,
  agy_default_model: "gemini-helium",
  agy_path: null,
};

const DEFAULT_UPDATE_STATUS: UpdateStatus = {
  state: "idle",
  current_version: "0.1.0",
  latest_version: null,
  release_notes: null,
  release_date: null,
  download_url: null,
  can_auto_install: false,
  last_checked_at: null,
  progress_percent: null,
  message: null,
  error: null,
};

export function App() {
  const [appInfo, setAppInfo] = useState<AppInfo | null>(null);
  const [settings, setSettings] = useState<AppSettings>(DEFAULT_SETTINGS);
  const [accounts, setAccounts] = useState<AccountWithStats[]>([]);
  const [folders, setFolders] = useState<Folder[]>([]);
  const [drafts, setDrafts] = useState<Draft[]>([]);
  const [messages, setMessages] = useState<MessageSummary[]>([]);
  const [selectedView, setSelectedView] = useState<SelectedView>({
    kind: "unified_inbox",
    folderRole: "inbox",
    label: "All Inboxes",
  });
  const [selectedMessage, setSelectedMessage] = useState<MessageDetail | null>(null);
  const [thread, setThread] = useState<MessageDetail[]>([]);
  const [searchQuery, setSearchQuery] = useState("");
  const [debouncedQuery, setDebouncedQuery] = useState("");
  const [filterMode, setFilterMode] = useState<"all" | "unread" | "starred">("all");
  const [loadingMessages, setLoadingMessages] = useState(false);
  const [isSyncing, setIsSyncing] = useState(false);

  const [updateStatus, setUpdateStatus] = useState<UpdateStatus>(DEFAULT_UPDATE_STATUS);
  const [bannerDismissed, setBannerDismissed] = useState(false);

  const [composeSeed, setComposeSeed] = useState<ComposeSeed | null>(null);
  const [accountModalProvider, setAccountModalProvider] = useState<ProviderKind | null>(
    null,
  );
  const [settingsTab, setSettingsTab] = useState<SettingsTab | null>(null);
  const [showAiDrawer, setShowAiDrawer] = useState(false);

  const [aiSummary, setAiSummary] = useState<string | null>(null);
  const [isAiBusy, setIsAiBusy] = useState(false);
  const [toasts, setToasts] = useState<{ id: number; text: string }[]>([]);
  const [isDark, setIsDark] = useState(false);

  const searchInputRef = useRef<HTMLInputElement | null>(null);
  const toastSeq = useRef(0);
  const messageFetchSeqRef = useRef(0);
  const refreshMessagesRef = useRef<() => Promise<void>>(async () => {});
  const refreshMetadataRef = useRef<() => Promise<void>>(async () => {});
  const syncingFoldersRef = useRef<Set<string>>(new Set());

  const pushToast = useCallback((text: string) => {
    const id = ++toastSeq.current;
    setToasts((prev) => [...prev, { id, text }]);
    window.setTimeout(() => {
      setToasts((prev) => prev.filter((t) => t.id !== id));
    }, 3400);
  }, []);

  // Theme handling
  useEffect(() => {
    const media = window.matchMedia("(prefers-color-scheme: dark)");
    const apply = () => {
      const dark =
        settings.theme === "dark" ||
        (settings.theme === "system" && media.matches);
      setIsDark(dark);
      document.documentElement.dataset.theme = dark ? "dark" : "light";
    };
    apply();
    media.addEventListener("change", apply);
    return () => media.removeEventListener("change", apply);
  }, [settings.theme]);

  // Debounce search input
  useEffect(() => {
    const timer = window.setTimeout(() => setDebouncedQuery(searchQuery), 150);
    return () => window.clearTimeout(timer);
  }, [searchQuery]);

  const refreshMetadata = useCallback(async () => {
    try {
      const [accList, folderList, draftList] = await Promise.all([
        api.listAccounts(),
        api.listFolders(),
        api.listDrafts(),
      ]);
      setAccounts(accList);
      setFolders(folderList);
      setDrafts(draftList);
    } catch (e) {
      pushToast(`Failed loading mailbox metadata: ${e}`);
    }
  }, [pushToast]);

  const searchRequest = useMemo<SearchRequest | null>(() => {
    const query = debouncedQuery.trim();
    if (!query || selectedView.kind === "drafts") return null;
    return {
      query,
      account_id: selectedView.accountId,
      folder_id: selectedView.folderId,
      unread_only: filterMode === "unread",
      starred_only: selectedView.kind === "starred" || filterMode === "starred",
    };
  }, [debouncedQuery, selectedView, filterMode]);

  const { status: serverSearch, getHitIds } = useServerSearch(
    searchRequest,
    () => refreshMessagesRef.current(),
    () => refreshMetadataRef.current(),
  );

  const refreshMessages = useCallback(async () => {
    const seq = ++messageFetchSeqRef.current;

    if (selectedView.kind === "drafts") {
      setLoadingMessages(false);
      try {
        setDrafts(await api.listDrafts());
      } catch (e) {
        pushToast(`Failed loading drafts: ${e}`);
      }
      return;
    }

    setLoadingMessages(true);
    try {
      let list: MessageSummary[];
      if (searchRequest) {
        list = await api.searchMessages({
          ...searchRequest,
          include_ids: getHitIds(searchRequest),
          limit: 500,
        });
        // Newest first, so server matches slot into place as they arrive.
        list.sort((a, b) => b.date_ts - a.date_ts);
      } else {
        list = await api.listMessages({
          account_id: selectedView.accountId,
          folder_id: selectedView.folderId,
          folder_role:
            selectedView.kind === "unified_inbox" ? "inbox" : undefined,
          unread_only: filterMode === "unread",
          starred_only: selectedView.kind === "starred" || filterMode === "starred",
          limit: 100,
        });
      }
      if (seq !== messageFetchSeqRef.current) return;
      setMessages(list);
    } catch (e) {
      if (seq !== messageFetchSeqRef.current) return;
      pushToast(`Failed loading messages: ${e}`);
    } finally {
      if (seq === messageFetchSeqRef.current) {
        setLoadingMessages(false);
      }
    }
  }, [selectedView, searchRequest, getHitIds, filterMode, pushToast]);

  useEffect(() => {
    refreshMetadataRef.current = refreshMetadata;
  }, [refreshMetadata]);

  useEffect(() => {
    refreshMessagesRef.current = refreshMessages;
  }, [refreshMessages]);

  // Initial load & Tauri event listeners (subscribe once on mount)
  useEffect(() => {
    Promise.all([api.getAppInfo(), api.getSettings(), api.getUpdateStatus()])
      .then(([info, cfg, upd]) => {
        setAppInfo(info);
        setSettings(cfg);
        setUpdateStatus(upd);
      })
      .catch(() => {});

    refreshMetadataRef.current();

    let unlistenUpdate: (() => void) | undefined;
    let unlistenSync: (() => void) | undefined;

    api
      .onUpdateStatus((status) => {
        setUpdateStatus(status);
        if (status.state === "available") setBannerDismissed(false);
      })
      .then((fn) => {
        unlistenUpdate = fn;
      });

    api
      .onSyncComplete((report) => {
        refreshMetadataRef.current();
        refreshMessagesRef.current();
        if (report.total_new_messages > 0) {
          pushToast(`Synced ${report.total_new_messages} new message(s)`);
        }
      })
      .then((fn) => {
        unlistenSync = fn;
      });

    return () => {
      unlistenUpdate?.();
      unlistenSync?.();
    };
  }, [pushToast]);

  useEffect(() => {
    refreshMessages();
  }, [refreshMessages]);

  const handleSync = useCallback(async () => {
    if (isSyncing || accounts.length === 0) return;
    setIsSyncing(true);
    try {
      const report = await api.syncAll();
      await refreshMetadata();
      await refreshMessages();
      const firstErr = report.accounts.find((a) => a.error)?.error;
      if (firstErr) {
        pushToast(`Sync error: ${firstErr}`);
      } else {
        pushToast(`Synced (${report.total_new_messages} new)`);
      }
    } catch (e) {
      pushToast(`Sync failed: ${e}`);
    } finally {
      setIsSyncing(false);
    }
  }, [isSyncing, accounts.length, refreshMetadata, refreshMessages, pushToast]);

  const handleSelectMessage = useCallback(
    async (msg: MessageSummary) => {
      setAiSummary(null);
      try {
        const [detail, threadMsgs] = await Promise.all([
          api.getMessage(msg.id),
          api.getThread(msg.id),
        ]);
        setSelectedMessage(detail);
        setThread(threadMsgs);

        if (!msg.is_read) {
          setMessages((prev) =>
            prev.map((m) => (m.id === msg.id ? { ...m, is_read: true } : m)),
          );
          api
            .markMessage(msg.id, true, undefined)
            .then(() => refreshMetadata())
            .catch(() => {});
        }
      } catch (e) {
        pushToast(`Failed to open message: ${e}`);
      }
    },
    [refreshMetadata, pushToast],
  );

  const handleToggleRead = useCallback(
    async (msg: MessageSummary | MessageDetail) => {
      const next = !msg.is_read;
      try {
        await api.markMessage(msg.id, next, undefined);
        setMessages((prev) =>
          prev.map((m) => (m.id === msg.id ? { ...m, is_read: next } : m)),
        );
        if (selectedMessage?.id === msg.id) {
          setSelectedMessage({ ...selectedMessage, is_read: next });
        }
        refreshMetadata();
      } catch (e) {
        pushToast(`Failed to update read status: ${e}`);
      }
    },
    [selectedMessage, refreshMetadata, pushToast],
  );

  const handleToggleStar = useCallback(
    async (msg: MessageSummary | MessageDetail) => {
      const next = !msg.is_starred;
      try {
        await api.markMessage(msg.id, undefined, next);
        setMessages((prev) =>
          prev.map((m) => (m.id === msg.id ? { ...m, is_starred: next } : m)),
        );
        if (selectedMessage?.id === msg.id) {
          setSelectedMessage({ ...selectedMessage, is_starred: next });
        }
      } catch (e) {
        pushToast(`Failed to update star: ${e}`);
      }
    },
    [selectedMessage, pushToast],
  );

  const handleArchive = useCallback(
    async (msg: MessageSummary | MessageDetail) => {
      try {
        await api.archiveMessage(msg.id);
        setMessages((prev) => prev.filter((m) => m.id !== msg.id));
        if (selectedMessage?.id === msg.id) {
          setSelectedMessage(null);
          setThread([]);
        }
        refreshMetadata();
        pushToast("Archived");
      } catch (e) {
        pushToast(`Archive failed: ${e}`);
      }
    },
    [selectedMessage, refreshMetadata, pushToast],
  );

  const handleDelete = useCallback(
    async (msg: MessageSummary | MessageDetail) => {
      // Deleting from Trash is permanent, so the backend requires it to be explicit.
      const permanent = msg.folder_role === "trash";
      if (
        permanent &&
        !window.confirm("Permanently delete this message? This cannot be undone.")
      ) {
        return;
      }
      try {
        await api.deleteMessage(msg.id, permanent);
        setMessages((prev) => prev.filter((m) => m.id !== msg.id));
        if (selectedMessage?.id === msg.id) {
          setSelectedMessage(null);
          setThread([]);
        }
        refreshMetadata();
        pushToast(permanent ? "Permanently deleted" : "Moved to Trash");
      } catch (e) {
        pushToast(`Delete failed: ${e}`);
      }
    },
    [selectedMessage, refreshMetadata, pushToast],
  );

  const handleReply = useCallback(
    (msg: MessageDetail, mode: "reply" | "reply_all" | "forward") => {
      if (mode === "forward") {
        setComposeSeed({
          accountId: msg.account_id,
          subject: msg.subject.startsWith("Fwd:") ? msg.subject : `Fwd: ${msg.subject}`,
          body: `\n\n---------- Forwarded message ----------\nFrom: ${msg.from_name} <${msg.from_email}>\nDate: ${msg.date_iso}\nSubject: ${msg.subject}\n\n${msg.body_text}`,
        });
        return;
      }
      const replyTo = msg.reply_to || msg.from_email;
      const cc =
        mode === "reply_all"
          ? [...msg.to_addrs, ...msg.cc_addrs]
              .filter((a) => !a.toLowerCase().includes(msg.account_email.toLowerCase()))
              .join(", ")
          : "";
      const refs = [msg.references_header, msg.message_id_header]
        .filter(Boolean)
        .join(" ");
      setComposeSeed({
        accountId: msg.account_id,
        to: replyTo,
        cc,
        subject: msg.subject.toLowerCase().startsWith("re:")
          ? msg.subject
          : `Re: ${msg.subject}`,
        body: `\n\nOn ${msg.date_iso}, ${msg.from_name || msg.from_email} wrote:\n> ${msg.body_text.replace(/\n/g, "\n> ")}`,
        inReplyTo: msg.message_id_header,
        referencesHeader: refs || null,
      });
    },
    [],
  );

  const handleCheckUpdate = useCallback(async () => {
    setBannerDismissed(false);
    try {
      const status = await api.checkForUpdate();
      setUpdateStatus(status);
      if (status.state === "up_to_date") {
        pushToast(status.message || `Up to date (v${status.current_version})`);
      } else if (status.state === "error" && status.error) {
        pushToast(status.error);
      }
    } catch (e) {
      pushToast(`Update check failed: ${e}`);
    }
  }, [pushToast]);

  const handleInstallUpdate = useCallback(async () => {
    try {
      await api.installUpdate();
    } catch (e) {
      pushToast(`Install failed: ${e}`);
    }
  }, [pushToast]);

  // Keyboard shortcuts
  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      const tag = (e.target as HTMLElement)?.tagName;
      if (
        tag === "INPUT" ||
        tag === "TEXTAREA" ||
        tag === "SELECT" ||
        composeSeed ||
        accountModalProvider ||
        settingsTab
      ) {
        return;
      }

      if (e.key === "/") {
        e.preventDefault();
        searchInputRef.current?.focus();
      } else if (e.key === "c" && accounts.length > 0) {
        e.preventDefault();
        setComposeSeed({ accountId: selectedView.accountId || accounts[0].id });
      } else if (e.key === "j" && messages.length > 0) {
        const idx = messages.findIndex((m) => m.id === selectedMessage?.id);
        const next = messages[Math.min(messages.length - 1, idx + 1)];
        if (next) handleSelectMessage(next);
      } else if (e.key === "k" && messages.length > 0) {
        const idx = messages.findIndex((m) => m.id === selectedMessage?.id);
        const prev = messages[Math.max(0, idx <= 0 ? 0 : idx - 1)];
        if (prev) handleSelectMessage(prev);
      } else if (e.key === "r" && selectedMessage) {
        e.preventDefault();
        handleReply(selectedMessage, "reply");
      } else if (e.key === "e" && selectedMessage) {
        e.preventDefault();
        handleArchive(selectedMessage);
      } else if (e.key === "s" && selectedMessage) {
        e.preventDefault();
        handleToggleStar(selectedMessage);
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [
    accounts,
    messages,
    selectedMessage,
    selectedView.accountId,
    composeSeed,
    accountModalProvider,
    settingsTab,
    handleSelectMessage,
    handleReply,
    handleArchive,
    handleToggleStar,
  ]);

  return (
    <div className="app-shell">
      {!bannerDismissed && (
        <UpdateBanner
          status={updateStatus}
          onInstall={handleInstallUpdate}
          onOpenRelease={(url) => api.openExternal(url)}
          onDismiss={() => setBannerDismissed(true)}
        />
      )}

      <div className="app-body">
        <Sidebar
          accounts={accounts}
          folders={folders}
          selectedView={selectedView}
          draftCount={drafts.length}
          isSyncing={isSyncing}
          updateStatus={updateStatus}
          appVersion={appInfo?.version ?? updateStatus.current_version}
          onSelectView={(v) => {
            setSelectedView(v);
            setSelectedMessage(null);
            setThread([]);
            setAiSummary(null);
            if (v.kind === "folder" && v.accountId && v.folderId && v.folderRole === "custom") {
              const target = folders.find((f) => f.id === v.folderId);
              if (
                target &&
                target.last_synced_uid === 0 &&
                !syncingFoldersRef.current.has(target.id)
              ) {
                const targetId = target.id;
                syncingFoldersRef.current.add(targetId);
                api
                  .syncAccount(v.accountId, target.remote_name)
                  .then(() => {
                    refreshMetadataRef.current();
                    refreshMessagesRef.current();
                  })
                  .catch(() => {})
                  .finally(() => {
                    syncingFoldersRef.current.delete(targetId);
                  });
              }
            }
          }}
          onCompose={() =>
            setComposeSeed({
              accountId: selectedView.accountId || accounts[0]?.id,
            })
          }
          onAddAccount={() => setAccountModalProvider("gmail")}
          onSync={handleSync}
          onOpenSettings={(tab = "general") => setSettingsTab(tab)}
          onCreateFolder={async (accountId, name) => {
            try {
              await api.createFolder(accountId, name);
              await refreshMetadata();
              pushToast(`Created folder "${name}"`);
            } catch (e) {
              pushToast(`Failed to create folder: ${e}`);
            }
          }}
          onToggleAi={() => setShowAiDrawer((v) => !v)}
          onCheckUpdate={handleCheckUpdate}
        />

        <MessageList
          selectedView={selectedView}
          messages={messages}
          drafts={drafts}
          selectedMessageId={selectedMessage?.id ?? null}
          searchQuery={searchQuery}
          serverSearch={serverSearch}
          filterMode={filterMode}
          isLoading={loadingMessages}
          searchInputRef={searchInputRef}
          onSearchChange={setSearchQuery}
          onFilterModeChange={setFilterMode}
          onSelectMessage={handleSelectMessage}
          onOpenDraft={(draft) =>
            setComposeSeed({
              accountId: draft.account_id,
              draftId: draft.id,
              to: draft.to_addrs.join(", "),
              cc: draft.cc_addrs.join(", "),
              bcc: draft.bcc_addrs.join(", "),
              subject: draft.subject,
              body: draft.body_text,
              inReplyTo: draft.in_reply_to,
              referencesHeader: draft.references_header,
            })
          }
          onDeleteDraft={async (id) => {
            await api.deleteDraft(id);
            refreshMetadata();
            pushToast("Draft deleted");
          }}
          onToggleRead={handleToggleRead}
          onToggleStar={handleToggleStar}
          onArchive={handleArchive}
          onDelete={handleDelete}
        />

        <MessageDetailPane
          hasAccounts={accounts.length > 0}
          message={selectedMessage}
          thread={thread}
          isDark={isDark}
          aiSummary={aiSummary}
          isAiBusy={isAiBusy}
          onSelectThreadMessage={(m) => {
            setSelectedMessage(m);
            setAiSummary(null);
          }}
          onReply={handleReply}
          onToggleRead={handleToggleRead}
          onToggleStar={handleToggleStar}
          onArchive={handleArchive}
          onDelete={handleDelete}
          onSaveAttachment={async (msgId, partIndex) => {
            try {
              const savedPath = await api.saveAttachment(msgId, partIndex);
              pushToast(`Saved to ${savedPath}`);
            } catch (e) {
              pushToast(`Download failed: ${e}`);
            }
          }}
          onSummarizeWithAgy={async (msg) => {
            setIsAiBusy(true);
            try {
              const summary = await api.summarizeMessageWithAgy(msg.id);
              setAiSummary(summary);
            } catch (e) {
              pushToast(`agy summarize failed: ${e}`);
            } finally {
              setIsAiBusy(false);
            }
          }}
          onDraftReplyWithAgy={async (msg) => {
            setIsAiBusy(true);
            try {
              const draftBody = await api.draftReplyWithAgy(msg.id);
              const refs = [msg.references_header, msg.message_id_header]
                .filter(Boolean)
                .join(" ");
              setComposeSeed({
                accountId: msg.account_id,
                to: msg.reply_to || msg.from_email,
                subject: msg.subject.toLowerCase().startsWith("re:")
                  ? msg.subject
                  : `Re: ${msg.subject}`,
                body: draftBody,
                inReplyTo: msg.message_id_header,
                referencesHeader: refs || null,
              });
            } catch (e) {
              pushToast(`agy draft failed: ${e}`);
            } finally {
              setIsAiBusy(false);
            }
          }}
          onClearSummary={() => setAiSummary(null)}
          onAddAccount={(p = "gmail") => setAccountModalProvider(p)}
        />
      </div>

      {composeSeed && (
        <ComposeModal
          accounts={accounts}
          seed={composeSeed}
          onClose={() => setComposeSeed(null)}
          onSent={() => {
            refreshMetadata();
            pushToast("Email sent");
          }}
          onDraftSaved={() => {
            refreshMetadata();
            pushToast("Draft saved");
          }}
        />
      )}

      {accountModalProvider && (
        <AccountModal
          initialProvider={accountModalProvider}
          onClose={() => setAccountModalProvider(null)}
          onAdded={async () => {
            await refreshMetadata();
            pushToast("Account connected! Syncing…");
            handleSync();
          }}
        />
      )}

      {settingsTab && (
        <SettingsModal
          initialTab={settingsTab}
          settings={settings}
          accounts={accounts}
          folders={folders}
          updateStatus={updateStatus}
          appInfo={appInfo}
          onClose={() => setSettingsTab(null)}
          onSaveSettings={async (next) => {
            const saved = await api.updateSettings(next);
            setSettings(saved);
          }}
          onAddAccount={() => {
            setSettingsTab(null);
            setAccountModalProvider("gmail");
          }}
          onAccountsChanged={() => {
            refreshMetadataRef.current();
            refreshMessagesRef.current();
          }}
          onCheckUpdate={handleCheckUpdate}
          onInstallUpdate={handleInstallUpdate}
          onToast={pushToast}
        />
      )}

      <AiDrawer
        open={showAiDrawer}
        defaultModel={settings.agy_default_model}
        onClose={() => setShowAiDrawer(false)}
        onMailboxChanged={() => {
          refreshMetadataRef.current();
          refreshMessagesRef.current();
        }}
      />

      <div className="toast-container">
        {toasts.map((t) => (
          <div key={t.id} className="toast">
            {t.text}
          </div>
        ))}
      </div>
    </div>
  );
}
