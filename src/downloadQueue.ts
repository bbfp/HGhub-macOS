import { useSyncExternalStore } from "react";
import { api, DOWNLOADS_CHANGED_EVENT, platform } from "./api";
import { coalesceRefresh, summarizeDownloads } from "./downloadsSummary";
import type { DownloadTask } from "./types";

const listeners = new Set<() => void>();
let timer: number | undefined;
let snapshot = {
  ready: false, error: "", tasks: [] as DownloadTask[], overview: summarizeDownloads([]),
  warnings: [] as string[],
};


export const refreshDownloads = coalesceRefresh(async () => {
  window.clearTimeout(timer);
  try {
    const tasks = await api.downloadTasks();
    const warnings = await api.downloadWarnings().catch((e) => [String(e)]);
    snapshot = { ready: true, tasks, overview: summarizeDownloads(tasks), error: "", warnings };
  } catch (reason) {
    snapshot = { ...snapshot, error: String(reason) };
  }
  listeners.forEach((notify) => notify());
  if (listeners.size) {
    const { downloading, queued } = snapshot.overview;
    timer = window.setTimeout(refreshDownloads, snapshot.error || downloading || queued ? 1200 : 10000);
  }
});

function subscribe(notify: () => void) {
  if (platform !== "macos") return () => {};
  listeners.add(notify);
  if (listeners.size === 1) {
    window.addEventListener(DOWNLOADS_CHANGED_EVENT, refreshDownloads);
    void refreshDownloads();
  }
  return () => {
    listeners.delete(notify);
    if (!listeners.size) {
      window.clearTimeout(timer);
      window.removeEventListener(DOWNLOADS_CHANGED_EVENT, refreshDownloads);
    }
  };
}

// Hidden tabs stay mounted to preserve their scroll position and choices.
// Only the sidebar needs to react to background count changes.
const inactive = () => () => {};
export const useDownloadQueue = (visible = true) =>
  useSyncExternalStore(visible ? subscribe : inactive, () => snapshot);
export const useDownloadCount = () => useSyncExternalStore(subscribe, () => snapshot.overview.unfinished_tasks);
