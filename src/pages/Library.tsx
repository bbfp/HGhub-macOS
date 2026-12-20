import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { api, localFile, localImage, notifyDownloadsChanged } from "../api";
import { useDownloadQueue } from "../downloadQueue";
import type { LibraryRecord, LibraryUpdate } from "../types";
import { useStore } from "../store";
import { Empty, Img } from "../components/ui";
import Player from "../components/Player";
import { IDownload, IRefresh, IChevronDown, IChevronUp, ICheck } from "../icons";

function coverSrc(item: LibraryRecord): { src: string; raw: boolean } | null {
  if (item.cover_path) return { src: localImage(item.cover_path), raw: true };
  if (item.cover_url) return { src: item.cover_url, raw: false };
  return null;
}

export default function Library() {
  const { toast, setTab, tab } = useStore();
  const { tasks, ready, overview, error: queueError } = useDownloadQueue(tab === "library");
  const [records, setRecords] = useState<LibraryRecord[]>([]);
  const [limit, setLimit] = useState(20);
  const [loaded, setLoaded] = useState(false);
  const [error, setError] = useState("");
  const [updates, setUpdates] = useState<Record<number, LibraryUpdate>>({});
  const [selected, setSelected] = useState<Set<number>>(new Set());
  const [expanded, setExpanded] = useState<Set<number>>(new Set());
  const [playing, setPlaying] = useState<{ key: string; path: string } | null>(null);
  const [busy, setBusy] = useState(false);
  const [checking, setChecking] = useState(false);
  const [checkedCount, setCheckedCount] = useState(0);
  const checked = useRef(new Set<number>());
  const checkingNow = useRef(false);
  const sentinel = useRef<HTMLDivElement>(null);
  const visible = tab === "library";
  const items = useMemo(() => records.slice(0, limit), [records, limit]);

  // Reuse the verified local index. Neither scrolling nor a slow remote
  // response should trigger another pass over the external download drive.
  useEffect(() => {
    if (!visible || !ready) return;
    let current = true;
    api.downloadLibraryIndex().then((rows) => {
      if (!current) return;
      setRecords(rows);
      setLoaded(true);
      setError("");
    }).catch((reason) => { if (current) setError(String(reason)); });
    return () => { current = false; };
  }, [visible, ready, overview.completed]);

  useEffect(() => {
    const element = sentinel.current;
    if (!visible || !element || limit >= records.length) return;
    const observer = new IntersectionObserver((entries) => {
      if (entries.some((entry) => entry.isIntersecting)) setLimit((n) => n + 20);
    }, { rootMargin: "500px" });
    observer.observe(element);
    return () => observer.disconnect();
  }, [visible, limit, records.length]);

  const check = useCallback(async (rows: LibraryRecord[], manual: boolean) => {
    if (checkingNow.current || !rows.length) return;
    if (manual) checked.current.clear();
    const pending = rows.filter((item) => !checked.current.has(item.drama_id));
    if (!pending.length) return;
    checkingNow.current = true;
    setChecking(true);
    setCheckedCount(rows.length - pending.length);
    let failures = 0;
    try {
      // Publish every four results while checking the remaining dramas in
      // the background. Only one sweep runs, even after a rapid tab switch.
      for (let i = 0; i < pending.length; i += 4) {
        const batch = pending.slice(i, i + 4);
        const ids = batch.map((item) => item.drama_id);
        const results = await api.downloadLibraryUpdateCheck(ids).catch(() => []);
        const response = new Map(results.map((u) => [u.drama_id, u]));
        const changes: Record<number, LibraryUpdate> = {};
        for (const item of batch) {
          const id = item.drama_id;
          checked.current.add(id);
          changes[id] = response.get(id) ?? {
            drama_id: id, title: item.title, status: "unknown", checked_at: "",
            remote_episode_count: 0, new_episodes: [], cover_url: item.cover_url,
          };
          if (changes[id].status === "unknown") failures++;
        }
        setUpdates((previous) => ({ ...previous, ...changes }));
        setCheckedCount(rows.length - pending.length + i + batch.length);
      }
      if (manual) toast(failures ? `检查完成，${failures} 部未检测成功` : "更新检查完成", failures ? "info" : "ok");
    } finally {
      checkingNow.current = false;
      setChecking(false);
    }
  }, [toast]);

  useEffect(() => {
    if (visible && !checking) void check(records, false);
  }, [visible, records, check, checking]);

  const byEpisode = useMemo(() => {
    const completed = new Map<string, string[]>();
    const scheduled = new Set<string>();
    for (const task of tasks) {
      const key = `${task.drama_id}:${task.episode}`;
      if (task.status === "completed") {
        const ids = completed.get(key) ?? [];
        ids.push(task.id);
        completed.set(key, ids);
      } else if (task.status === "queued" || task.status === "downloading" || task.status === "paused") {
        scheduled.add(key);
      }
    }
    return { completed, scheduled };
  }, [tasks]);

  const play = async (key: string) => {
    if (playing?.key === key) { setPlaying(null); return; }
    // A previously used directory may now be offline. Try any other
    // registered copies, verifying the matching receipt before playback.
    for (const id of byEpisode.completed.get(key) ?? []) {
      try {
        const path = await api.downloadLocalPath(id);
        setPlaying({ key, path });
        return;
      } catch { /* try the next recorded copy */ }
    }
    toast("未找到可播放的本地视频，请检查下载磁盘和校验记录", "info");
  };

  const currentUpdates = useMemo(() => {
    const result: Record<number, LibraryUpdate> = {};
    for (const update of Object.values(updates)) {
      const new_episodes = update.new_episodes.filter(({ episode }) => {
        const key = `${update.drama_id}:${episode}`;
        return !byEpisode.completed.has(key) && !byEpisode.scheduled.has(key);
      });
      result[update.drama_id] = { ...update, new_episodes };
    }
    return result;
  }, [updates, byEpisode]);

  const downloadUpdates = async (all: boolean) => {
    const latest = all ? availableUpdates : selectedUpdates;
    const episodes = latest.flatMap((update) => update.new_episodes.map((episode) => ({
      dramaId: update.drama_id, dramaTitle: update.title,
      episode: episode.episode, episodeTitle: episode.title || `第 ${episode.episode} 集`,
      sourceUrl: "", coverUrl: update.cover_url || undefined,
    })));
    if (!episodes.length || busy) return;
    setBusy(true);
    try {
      const added = await api.downloadEnqueueBatch(episodes);
      notifyDownloadsChanged();
      setTab("downloads");
      setSelected(new Set());
      toast(`已加入 ${added.length} 集更新`, "ok");
    } catch (reason) { toast(String(reason), "info"); }
    finally { setBusy(false); }
  };

  const availableUpdates = Object.values(currentUpdates).filter((item) => item.status === "ok" && item.new_episodes.length > 0);
  const updateDramaCount = availableUpdates.length;
  const updateEpisodeCount = availableUpdates.reduce((sum, item) => sum + item.new_episodes.length, 0);
  const selectedUpdates = availableUpdates.filter((item) => selected.has(item.drama_id));
  const selectedDramaCount = selectedUpdates.length;
  const selectedEpisodeCount = selectedUpdates.reduce((sum, item) => sum + item.new_episodes.length, 0);

  return (
    <div className="absolute inset-0 bg-bg flex flex-col">
      <div className="shrink-0 px-4 pb-2" style={{ paddingTop: "calc(var(--sat, 0px) + 14px)" }}>
        <div className="text-[24px] font-bold text-on leading-none">我下载的</div>
        <div className="text-[11px] text-mut mt-1.5">本地视频库 · 按短剧归类{loaded ? ` · ${records.length} 部` : ""}</div>
      </div>
      <div className="shrink-0 flex items-center gap-2 px-4 pb-3">
        <button type="button" onClick={() => { void check(records, true); }} disabled={busy || checking || !records.length} className="flex items-center gap-1 h-8 px-3 rounded-(--r-ctl) bg-s3 text-[11px] text-on pressable disabled:opacity-50"><IRefresh size={13} />{checking ? `检查中 ${checkedCount}/${records.length}` : "检查更新"}</button>
        <button type="button" onClick={() => { void downloadUpdates(true); }} disabled={busy || updateDramaCount === 0} className="flex items-center gap-1 h-8 px-3 rounded-(--r-ctl) bg-primary text-[11px] text-on-primary font-semibold pressable disabled:opacity-50"><IDownload size={13} />下载全部更新{updateDramaCount ? ` · ${updateDramaCount} 部（${updateEpisodeCount} 集）` : ""}</button>
        {selectedDramaCount > 0 && <button type="button" onClick={() => { void downloadUpdates(false); }} disabled={busy} className="h-8 px-3 rounded-(--r-ctl) bg-s3 text-[11px] text-primary pressable disabled:opacity-50">下载所选 · {selectedDramaCount} 部（{selectedEpisodeCount} 集）</button>}
      </div>
      <div className="flex-1 scroll-y px-4 pb-24">
        {(error || queueError) && <div role="alert" className="mb-3 text-[11px] text-danger">{error || queueError}</div>}
        {!loaded ? <p role="status" className="text-mut text-[11px]">{error ? "请重新进入本地库重试" : "正在读取本地索引…"}</p> : !items.length ? <Empty icon={<IDownload size={24} />} title="还没有本地短剧" sub="下载完成后，短剧会出现在这里" /> : (
          <div className="space-y-3">
            {items.map((item) => {
              const update = currentUpdates[item.drama_id];
              const inQueue = updates[item.drama_id]?.new_episodes.filter(({ episode }) => byEpisode.scheduled.has(`${item.drama_id}:${episode}`)).length ?? 0;
              const open = expanded.has(item.drama_id);
              const image = coverSrc(item);
              return (
                <article key={item.drama_id} className="rounded-(--r-md) bg-s2 overflow-hidden">
                  <div className="flex gap-3 p-3">
                    <div className="relative w-14 h-20 shrink-0 rounded-(--r-sm) overflow-hidden bg-s3">
                      {image ? <Img src={image.src} raw={image.raw} alt={item.title} /> : <div className="w-full h-full flex items-center justify-center text-dim text-[10px]">无封面</div>}
                    </div>
                    <div className="flex-1 min-w-0">
                      <div className="flex items-start gap-2">
                        <button type="button" onClick={() => setExpanded((current) => { const next = new Set(current); if (next.has(item.drama_id)) next.delete(item.drama_id); else next.add(item.drama_id); return next; })} className="flex-1 text-left pressable">
                          <div className="text-[13px] font-semibold text-on truncate">{item.title}</div>
                          <div className="text-[10.5px] text-mut mt-1">已下载 {item.downloaded_episodes.length} 集</div>
                        </button>
                        {open ? <IChevronUp size={15} className="text-mut" /> : <IChevronDown size={15} className="text-mut" />}
                      </div>
                      <div className="flex items-center gap-2 mt-2 text-[10.5px]">
                        {!update && <span className="text-mut">等待检测</span>}
                        {inQueue > 0 && <span className="text-primary">{inQueue} 集已在下载队列</span>}
                        {update?.status === "unknown" && <span className="text-mut">未检测</span>}
                        {update?.status === "ok" && !update.new_episodes.length && !inQueue && <span className="text-mint">已是最新</span>}
                        {update?.status === "ok" && update.new_episodes.length > 0 && <>
                          <label className="flex items-center gap-1 text-primary"><input type="checkbox" checked={selected.has(item.drama_id)} onChange={(event) => setSelected((current) => { const next = new Set(current); if (event.target.checked) next.add(item.drama_id); else next.delete(item.drama_id); return next; })} />更新 {update.new_episodes.length} 集</label>
                        </>}
                      </div>
                    </div>
                  </div>
                  {open && <div className="border-t border-white/5 px-3 py-2 space-y-1.5">
                    {item.downloaded_episodes.map((episode) => (
                      <div key={episode}>
                        <div className="flex items-center gap-2 rounded-(--r-sm) bg-s3 px-2.5 py-2">
                        <span className="flex-1 text-[11px] text-on">第 {episode} 集</span>
                        <button type="button" onClick={() => { void play(`${item.drama_id}:${episode}`); }} className="text-[10.5px] text-primary pressable">{playing?.key === `${item.drama_id}:${episode}` ? "收起" : "播放"}</button>
                        <ICheck size={13} className="text-mint" />
                        </div>
                        {playing?.key === `${item.drama_id}:${episode}` && <Player src={localFile(playing.path)} controls className="mt-2 h-48 rounded-(--r-sm)" />}
                      </div>
                    ))}
                  </div>}
                </article>
              );
            })}
            <div ref={sentinel} className="h-10 flex items-center justify-center text-[10.5px] text-dim">{limit >= records.length ? "— 到底啦 —" : "继续下滑加载"}</div>
          </div>
        )}
      </div>
    </div>
  );
}
