import React, { useEffect, useState } from 'react';
import {
  CheckCircle2,
  Database,
  FileSearch,
  FolderOpen,
  FolderPlus,
  Layers,
  RefreshCw,
  Search,
  ShieldCheck,
  Sparkles,
  Trash2,
  X
} from 'lucide-react';
import { api } from '../../services/api';
import {
  EnabledFolderItem,
  FileSearchResult,
  OrganizePreviewResponse
} from '../../types';

export const FileFinderOrganizerCard: React.FC = () => {
  const [folders, setFolders] = useState<EnabledFolderItem[]>([]);
  const [customFolderPath, setCustomFolderPath] = useState('');
  const [notice, setNotice] = useState<{ text: string; isError?: boolean } | null>(null);

  // Search state
  const [searchQuery, setSearchQuery] = useState('');
  const [fileType, setFileType] = useState('all');
  const [searchFolderId, setSearchFolderId] = useState('');
  const [minSizeKb, setMinSizeKb] = useState('');
  const [modifiedAfter, setModifiedAfter] = useState('');
  const [useContentIndex, setUseContentIndex] = useState(false);
  const [searching, setSearching] = useState(false);
  const [indexingId, setIndexingId] = useState<string | null>(null);
  const [results, setResults] = useState<FileSearchResult[]>([]);
  const [searchMeta, setSearchMeta] = useState<{ total: number; fts: boolean } | null>(null);

  // Organizer state
  const [orgFolderKey, setOrgFolderKey] = useState('downloads');
  const [orgGroupBy, setOrgGroupBy] = useState<'type' | 'date'>('type');
  const [orgSubfolder, setOrgSubfolder] = useState('');
  const [orgFilter, setOrgFilter] = useState('');
  const [orgPreview, setOrgPreview] = useState<OrganizePreviewResponse | null>(null);
  const [orgBusy, setOrgBusy] = useState(false);

  const loadFolders = async () => {
    const list = await api.files.listFolders();
    setFolders(list);
  };

  useEffect(() => {
    void loadFolders();
  }, []);

  const handleTogglePreset = async (fld: EnabledFolderItem) => {
    setNotice(null);
    try {
      await api.files.toggleFolder(fld.folder_key, !fld.enabled);
      await loadFolders();
    } catch (err: any) {
      setNotice({ text: err?.message || 'Could not update folder state.', isError: true });
    }
  };

  const handlePickCustomFolder = async () => {
    setNotice(null);
    let pathToAdd = customFolderPath.trim();
    if (!pathToAdd && window.nexusAPI?.system?.pickFolder) {
      const picked = await window.nexusAPI.system.pickFolder();
      if (!picked) return;
      pathToAdd = picked;
    }
    if (!pathToAdd) return;
    try {
      const added = await api.files.addFolder(pathToAdd);
      setCustomFolderPath('');
      setNotice({ text: `Enabled folder "${added.display_name}".` });
      await loadFolders();
    } catch (err: any) {
      setNotice({ text: err?.message || 'Folder blocked or invalid.', isError: true });
    }
  };

  const handleToggleContentIndex = async (fld: EnabledFolderItem) => {
    setNotice(null);
    try {
      await api.files.setContentIndex(fld.id, !fld.content_index_enabled);
      await loadFolders();
    } catch (err: any) {
      setNotice({ text: err?.message || 'Could not toggle content index.', isError: true });
    }
  };

  const handleIndexNow = async (fld: EnabledFolderItem) => {
    setNotice(null);
    setIndexingId(fld.id);
    try {
      const res = await api.files.indexFolder(fld.id);
      setNotice({
        text: `Indexed ${res.indexed_files} text files in ${res.display_name}${res.skipped_secrets > 0 ? ` (${res.skipped_secrets} secret-bearing files skipped)` : ''}.`,
      });
      await loadFolders();
    } catch (err: any) {
      setNotice({ text: err?.message || 'Could not index folder.', isError: true });
    } finally {
      setIndexingId(null);
    }
  };

  const handleSearch = async (e: React.FormEvent) => {
    e.preventDefault();
    setNotice(null);
    setSearching(true);
    try {
      const res = await api.files.search({
        query: searchQuery.trim(),
        file_type: fileType === 'all' ? '' : fileType,
        folder_id: searchFolderId || undefined,
        min_size_kb: minSizeKb ? Number(minSizeKb) : undefined,
        modified_after: modifiedAfter || undefined,
        use_content_index: useContentIndex,
        limit: 100,
      });
      setResults(res.results || []);
      setSearchMeta({ total: res.total_found, fts: res.content_fts_used });
    } catch (err: any) {
      setNotice({ text: err?.message || 'Search failed.', isError: true });
    } finally {
      setSearching(false);
    }
  };

  const handlePreviewOrganize = async () => {
    setNotice(null);
    setOrgBusy(true);
    try {
      const prev = await api.actions.organizePreview({
        folder_key: orgFolderKey,
        group_by: orgGroupBy,
        filter_keyword: orgFilter.trim() || undefined,
        target_subfolder: orgSubfolder.trim() || undefined,
      });
      setOrgPreview(prev);
      if (!prev.has_changes) {
        setNotice({ text: prev.reply });
      }
    } catch (err: any) {
      setNotice({ text: err?.message || 'Could not generate organize preview.', isError: true });
    } finally {
      setOrgBusy(false);
    }
  };

  const handleExecuteOrganize = async (approved: boolean) => {
    if (!orgPreview?.plan_id) return;
    setNotice(null);
    setOrgBusy(true);
    try {
      const res = await api.actions.organizeExecute(orgPreview.plan_id, approved);
      setOrgPreview(null);
      setNotice({ text: res.reply });
    } catch (err: any) {
      setNotice({ text: err?.message || 'Could not execute organize plan.', isError: true });
    } finally {
      setOrgBusy(false);
    }
  };

  const enabledFoldersList = folders.filter((f) => f.enabled);

  return (
    <div className="vision-pill rounded-3xl p-5 space-y-4">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <div>
          <div className="flex items-center gap-2">
            <FileSearch className="w-4 h-4 text-spatial-teal" />
            <h2 className="text-sm font-semibold text-spatial-ink">File Finder &amp; Safe Organizer</h2>
          </div>
          <p className="text-[11.5px] text-spatial-muted mt-0.5">
            Search &amp; organize only folders you enable (Windows, Program Files &amp; AppData are blocked). Moves only, never overwrites, full Undo.
          </p>
        </div>
        <span className="inline-flex items-center gap-1 px-2.5 py-1 rounded-full bg-emerald-500/10 border border-emerald-500/25 text-[11px] font-medium text-spatial-green">
          <ShieldCheck className="w-3.5 h-3.5" />
          Preview + Undo Required
        </span>
      </div>

      {notice && (
        <div
          className={`flex items-center justify-between gap-2 px-3.5 py-2 rounded-2xl border text-xs ${
            notice.isError
              ? 'bg-red-500/10 border-red-500/25 text-spatial-red'
              : 'bg-emerald-500/10 border-emerald-500/25 text-spatial-green'
          }`}
        >
          <span>{notice.text}</span>
          <button type="button" onClick={() => setNotice(null)}>
            <X className="w-3.5 h-3.5" />
          </button>
        </div>
      )}

      {/* Enabled Folders + One-Click Presets + Folder Picker */}
      <div className="rounded-2xl vision-field p-4 space-y-3">
        <div className="flex flex-wrap items-center justify-between gap-2">
          <span className="text-xs font-semibold text-spatial-ink">Enabled Personal Folders</span>
          <div className="flex items-center gap-1.5 flex-wrap">
            <input
              type="text"
              value={customFolderPath}
              onChange={(e) => setCustomFolderPath(e.target.value)}
              placeholder="Paste safe custom folder path..."
              className="h-8 px-3 rounded-full vision-field text-xs text-spatial-ink placeholder:text-spatial-muted focus:outline-none w-52"
            />
            <button
              type="button"
              onClick={() => void handlePickCustomFolder()}
              className="inline-flex items-center gap-1 h-8 px-3 rounded-full bg-spatial-ink text-spatial-inv text-[11px] font-semibold hover:opacity-90"
            >
              <FolderPlus className="w-3.5 h-3.5" />
              <span>{customFolderPath.trim() ? 'Add Folder' : 'Pick Folder'}</span>
            </button>
          </div>
        </div>

        <div className="grid grid-cols-1 md:grid-cols-3 gap-2.5">
          {folders.map((fld) => (
            <div key={fld.id} className="rounded-2xl bg-black/[0.03] dark:bg-white/[0.04] p-3 space-y-2 text-xs">
              <div className="flex items-center justify-between gap-2">
                <span className="font-semibold text-spatial-ink truncate">{fld.display_name}</span>
                <div className="flex items-center gap-1 shrink-0">
                  <button
                    type="button"
                    onClick={() => void handleTogglePreset(fld)}
                    className={`px-2.5 py-0.5 rounded-full text-[10.5px] font-semibold border transition-colors ${
                      fld.enabled
                        ? 'bg-emerald-500/15 border-emerald-500/30 text-spatial-green'
                        : 'vision-field text-spatial-muted hover:text-spatial-ink'
                    }`}
                  >
                    {fld.enabled ? 'Enabled' : 'Enable'}
                  </button>
                  {!fld.is_preset && (
                    <button
                      type="button"
                      onClick={() => void api.files.removeFolder(fld.id).then(loadFolders)}
                      className="p-1 text-spatial-muted hover:text-spatial-red"
                      title="Remove custom folder"
                    >
                      <Trash2 className="w-3 h-3" />
                    </button>
                  )}
                </div>
              </div>
              <p className="text-[10.5px] font-mono text-spatial-muted truncate" title={fld.folder_path}>
                {fld.folder_path}
              </p>
              {fld.enabled && (
                <div className="flex items-center justify-between gap-1.5 pt-1 border-t border-black/10 dark:border-white/10">
                  <button
                    type="button"
                    onClick={() => void handleToggleContentIndex(fld)}
                    className={`inline-flex items-center gap-1 px-2 py-0.5 rounded-full text-[10px] font-medium border ${
                      fld.content_index_enabled
                        ? 'bg-sky-500/12 border-sky-500/30 text-spatial-teal'
                        : 'vision-field text-spatial-muted'
                    }`}
                    title="Opt-in FTS5 text indexing"
                  >
                    <Database className="w-2.5 h-2.5" />
                    <span>{fld.content_index_enabled ? 'FTS5 ON' : 'FTS5 OFF'}</span>
                  </button>
                  {fld.content_index_enabled && (
                    <button
                      type="button"
                      disabled={indexingId === fld.id}
                      onClick={() => void handleIndexNow(fld)}
                      className="inline-flex items-center gap-1 px-2 py-0.5 rounded-full vision-field hover:bg-black/[0.06] dark:hover:bg-white/[0.08] text-[10px] font-medium text-spatial-ink"
                    >
                      <RefreshCw className={`w-2.5 h-2.5 ${indexingId === fld.id ? 'animate-spin' : ''}`} />
                      <span>{indexingId === fld.id ? 'Indexing...' : `Index (${fld.indexed_files_count ?? 0})`}</span>
                    </button>
                  )}
                </div>
              )}
            </div>
          ))}
        </div>
      </div>

      {/* File Search Bar */}
      <form onSubmit={handleSearch} className="rounded-2xl vision-field p-4 space-y-3">
        <div className="flex flex-wrap items-center gap-2">
          <div className="relative flex-1 min-w-[180px]">
            <Search className="w-3.5 h-3.5 text-spatial-muted absolute left-3 top-1/2 -translate-y-1/2" />
            <input
              type="text"
              value={searchQuery}
              onChange={(e) => setSearchQuery(e.target.value)}
              placeholder="Search filename or indexed text..."
              className="w-full h-9 pl-8 pr-3 rounded-full vision-field text-xs text-spatial-ink placeholder:text-spatial-muted focus:outline-none"
            />
          </div>
          <select
            value={fileType}
            onChange={(e) => setFileType(e.target.value)}
            className="h-9 px-3 rounded-full vision-field text-xs text-spatial-ink focus:outline-none"
          >
            <option value="all">All Types</option>
            <option value="documents">Documents</option>
            <option value="images">Images</option>
            <option value="videos">Videos</option>
            <option value="audio">Audio</option>
            <option value="archives">Archives</option>
            <option value="code">Code</option>
          </select>
          <select
            value={searchFolderId}
            onChange={(e) => setSearchFolderId(e.target.value)}
            className="h-9 px-3 rounded-full vision-field text-xs text-spatial-ink focus:outline-none"
          >
            <option value="">All Enabled Folders</option>
            {enabledFoldersList.map((f) => (
              <option key={f.id} value={f.id}>
                {f.display_name}
              </option>
            ))}
          </select>
          <input
            type="number"
            min="0"
            value={minSizeKb}
            onChange={(e) => setMinSizeKb(e.target.value)}
            placeholder="Min KB"
            className="h-9 w-24 px-3 rounded-full vision-field text-xs text-spatial-ink placeholder:text-spatial-muted focus:outline-none"
          />
          <input
            type="date"
            value={modifiedAfter}
            onChange={(e) => setModifiedAfter(e.target.value)}
            title="Modified after date"
            className="h-9 px-3 rounded-full vision-field text-xs text-spatial-ink focus:outline-none"
          />
          <button
            type="button"
            onClick={() => setUseContentIndex((p) => !p)}
            className={`h-9 px-3 rounded-full text-[11px] font-medium border ${
              useContentIndex
                ? 'bg-sky-500/12 border-sky-500/30 text-spatial-teal'
                : 'vision-field text-spatial-muted'
            }`}
          >
            <Sparkles className="w-3 h-3 inline mr-1" />
            {useContentIndex ? 'Content FTS5' : 'Name/Meta'}
          </button>
          <button
            type="submit"
            disabled={searching}
            className="h-9 px-4 rounded-full bg-spatial-ink text-spatial-inv text-xs font-semibold hover:opacity-90"
          >
            {searching ? 'Searching...' : 'Find Files'}
          </button>
        </div>

        {searchMeta && (
          <div className="space-y-1.5 pt-2 border-t border-black/10 dark:border-white/10">
            <div className="text-[11px] text-spatial-muted">
              Found <strong className="text-spatial-ink">{searchMeta.total}</strong> match(es)
              {searchMeta.fts ? ' (with opt-in FTS5 content search)' : ''}.
            </div>
            {results.length > 0 && (
              <div className="max-h-44 overflow-y-auto divide-y divide-black/10 dark:divide-white/10">
                {results.map((r) => (
                  <div key={r.full_path} className="py-1.5 flex items-center justify-between gap-3 text-xs">
                    <div className="min-w-0">
                      <div className="font-mono text-spatial-ink truncate">{r.relative_path}</div>
                      {r.snippet && (
                        <div className="text-[10.5px] text-spatial-teal truncate">{r.snippet}</div>
                      )}
                    </div>
                    <div className="flex items-center gap-2 text-[10.5px] font-mono text-spatial-muted shrink-0">
                      <span>{r.folder_name}</span>
                      <span>{r.size_kb} KB</span>
                      <span>{r.modified_at}</span>
                    </div>
                  </div>
                ))}
              </div>
            )}
          </div>
        )}
      </form>

      {/* Safe Organizer Preview + Approve */}
      <div className="rounded-2xl vision-field p-4 space-y-3">
        <div className="flex flex-wrap items-center gap-2">
          <span className="text-xs font-semibold text-spatial-ink flex items-center gap-1.5 mr-1">
            <Layers className="w-3.5 h-3.5 text-spatial-teal" />
            Organize Folder
          </span>
          <select
            value={orgFolderKey}
            onChange={(e) => setOrgFolderKey(e.target.value)}
            className="h-8 px-3 rounded-full vision-field text-xs text-spatial-ink focus:outline-none"
          >
            <option value="downloads">Downloads</option>
            <option value="documents">Documents</option>
            <option value="desktop">Desktop</option>
            {enabledFoldersList
              .filter((f) => !f.is_preset)
              .map((f) => (
                <option key={f.id} value={f.folder_key}>
                  {f.display_name}
                </option>
              ))}
          </select>
          <select
            value={orgGroupBy}
            onChange={(e) => setOrgGroupBy(e.target.value as 'type' | 'date')}
            className="h-8 px-3 rounded-full vision-field text-xs text-spatial-ink focus:outline-none"
          >
            <option value="type">By File Type</option>
            <option value="date">By Date (YYYY-MM)</option>
          </select>
          <input
            type="text"
            value={orgFilter}
            onChange={(e) => setOrgFilter(e.target.value)}
            placeholder="Keyword filter (optional)"
            className="h-8 px-3 rounded-full vision-field text-xs text-spatial-ink placeholder:text-spatial-muted focus:outline-none w-40"
          />
          <input
            type="text"
            value={orgSubfolder}
            onChange={(e) => setOrgSubfolder(e.target.value)}
            placeholder="Target subfolder (optional)"
            className="h-8 px-3 rounded-full vision-field text-xs text-spatial-ink placeholder:text-spatial-muted focus:outline-none w-44"
          />
          <button
            type="button"
            disabled={orgBusy}
            onClick={() => void handlePreviewOrganize()}
            className="h-8 px-4 rounded-full bg-spatial-ink text-spatial-inv text-xs font-semibold hover:opacity-90 ml-auto"
          >
            {orgBusy ? 'Scanning...' : 'Preview Organize'}
          </button>
        </div>

        {orgPreview?.has_changes && (
          <div className="rounded-2xl bg-black/[0.04] dark:bg-white/[0.05] p-3.5 space-y-2.5">
            <div className="flex flex-wrap items-center justify-between gap-2 text-xs">
              <span className="font-semibold text-spatial-ink">
                Preview: {orgPreview.total_files} move(s) in {orgPreview.folder_display} (Nothing moved yet)
              </span>
              <div className="flex items-center gap-2">
                <button
                  type="button"
                  disabled={orgBusy}
                  onClick={() => void handleExecuteOrganize(false)}
                  className="px-3 py-1 rounded-full vision-field text-[11px] font-medium text-spatial-ink"
                >
                  Deny
                </button>
                <button
                  type="button"
                  disabled={orgBusy}
                  onClick={() => void handleExecuteOrganize(true)}
                  className="inline-flex items-center gap-1 px-3.5 py-1 rounded-full bg-emerald-500/20 border border-emerald-500/35 text-spatial-green text-[11px] font-semibold"
                >
                  <CheckCircle2 className="w-3 h-3" />
                  <span>Approve &amp; Move</span>
                </button>
              </div>
            </div>
            <div className="max-h-36 overflow-y-auto space-y-1 font-mono text-[10.5px]">
              {orgPreview.moves.map((m, idx) => (
                <div key={idx} className="text-spatial-muted truncate">
                  <span className="text-spatial-ink">{m.filename}</span> →{' '}
                  <span className="text-spatial-teal">{m.category}/{m.filename}</span>
                </div>
              ))}
            </div>
          </div>
        )}
      </div>
    </div>
  );
};
