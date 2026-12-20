use super::{hls, DownloadSettings, DownloadStatus, DownloadTask, SCHEMA_VERSION};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::sync::atomic::{AtomicU64, Ordering};
use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
};
use tokio::io::AsyncWriteExt;

static SERIAL: AtomicU64 = AtomicU64::new(0);

pub fn now() -> String {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
        .to_string()
}

pub fn unique_stamp() -> String {
    format!(
        "{}-{}-{}",
        now(),
        std::process::id(),
        SERIAL.fetch_add(1, Ordering::Relaxed)
    )
}

pub async fn atomic_bytes(path: &Path, bytes: &[u8]) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        tokio::fs::create_dir_all(parent)
            .await
            .map_err(|e| e.to_string())?;
    }
    let temporary = path.with_extension(format!("{}.part", unique_stamp()));
    let result = async {
        let mut file = tokio::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temporary)
            .await
            .map_err(|e| e.to_string())?;
        file.write_all(bytes).await.map_err(|e| e.to_string())?;
        file.sync_all().await.map_err(|e| e.to_string())?;
        drop(file);
        tokio::fs::rename(&temporary, path)
            .await
            .map_err(|e| e.to_string())
    }
    .await;
    if result.is_err() {
        let _ = tokio::fs::remove_file(temporary).await;
    }
    result
}

pub async fn atomic_json<T: Serialize + ?Sized>(path: &Path, value: &T) -> Result<(), String> {
    let bytes = serde_json::to_vec_pretty(value).map_err(|e| e.to_string())?;
    atomic_bytes(path, &bytes).await
}

#[derive(Default)]
struct Snapshot {
    hash: String,
    bytes: Vec<u8>,
}

pub struct Store {
    dir: PathBuf,
    // Only the download actor publishes snapshots and checkpoints.
    snapshot: tokio::sync::Mutex<Snapshot>,
}

#[derive(Serialize, Deserialize)]
struct Checkpoint<T> {
    snapshot_hash: String,
    active: Vec<T>,
}

#[derive(Serialize)]
#[serde(untagged)]
enum Row<'a> {
    Known(&'a DownloadTask),
    Preserved(Value),
}

pub struct Loaded {
    pub tasks: Vec<DownloadTask>,
    pub raw: Vec<Value>,
    pub warnings: Vec<String>,
}

impl Store {
    pub fn new(dir: PathBuf) -> Self {
        Self {
            dir,
            snapshot: Default::default(),
        }
    }
    fn path(&self, name: &str) -> PathBuf {
        self.dir.join("downloads").join(name)
    }

    pub async fn load(&self) -> Result<Loaded, String> {
        let path = self.path("tasks.json");
        let bytes = match tokio::fs::read(&path).await {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
            Err(e) => return Err(format!("无法读取下载记录：{e}")),
        };
        let mut warnings = Vec::new();
        let raw: Vec<Value> = if bytes.is_empty() {
            Vec::new()
        } else {
            match serde_json::from_slice(&bytes) {
                Ok(raw) => raw,
                Err(error) => {
                    let backup = self.path(&format!("tasks.json.corrupt-{}", unique_stamp()));
                    tokio::fs::rename(&path, &backup)
                        .await
                        .map_err(|e| format!("下载记录损坏，保留原文件失败，已停止写入：{e}"))?;
                    warnings.push(format!(
                        "下载记录损坏，原文件已保留在 {}。视频文件未删除。原因：{error}",
                        backup.display()
                    ));
                    Vec::new()
                }
            }
        };
        let mut tasks = Vec::new();
        let mut preserved = Vec::new();
        // Retain opaque rows and rows with extension fields. Ordinary v1 rows
        // need only the typed copy, including all their segment checksums.
        let mut known_fields = HashSet::new();
        for entry in raw {
            if entry.get("schema_version").and_then(Value::as_u64) != Some(SCHEMA_VERSION as u64) {
                warnings.push("有其他版本的下载记录，已保留，当前版本不修改它们。".into());
                preserved.push(entry);
                continue;
            }
            match DownloadTask::deserialize(&entry) {
                Ok(task) => {
                    if known_fields.is_empty() {
                        if let Value::Object(fields) =
                            serde_json::to_value(&task).map_err(|e| e.to_string())?
                        {
                            known_fields.extend(fields.into_iter().map(|(k, _)| k));
                        }
                    }
                    if entry
                        .as_object()
                        .is_some_and(|obj| obj.keys().any(|k| !known_fields.contains(k)))
                    {
                        preserved.push(entry);
                    }
                    tasks.push(task);
                }
                Err(error) => {
                    warnings.push(format!("一条下载记录无法读取，已保留原记录：{error}"));
                    preserved.push(entry);
                }
            }
        }
        // A crash between atomic renames can leave an older checkpoint. Never
        // let stale data override a different queue, pause, deletion or retry.
        match tokio::fs::read(self.path("progress.json")).await {
            Ok(data) => match serde_json::from_slice::<Checkpoint<DownloadTask>>(&data) {
                Ok(cp) if cp.snapshot_hash == hls::hash(&bytes) => {
                    for saved in cp.active {
                        if let Some(task) = tasks.iter_mut().find(|t| {
                            t.status == DownloadStatus::Downloading
                                && t.id == saved.id
                                && t.created_at == saved.created_at
                                && t.root_dir == saved.root_dir
                                && t.drama_id == saved.drama_id
                                && t.episode == saved.episode
                        }) {
                            task.apply_progress(saved);
                        }
                    }
                }
                Ok(_) => {}
                Err(_) => warnings
                    .push("分片进度文件损坏，已使用上一次完整下载记录，恢复时会重新校验。".into()),
            },
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(format!("无法读取分片进度：{e}")),
        }
        Ok(Loaded {
            tasks,
            raw: preserved,
            warnings,
        })
    }

    pub async fn save_progress(&self, tasks: &[DownloadTask]) -> Result<(), String> {
        let checkpoint = Checkpoint {
            snapshot_hash: self.snapshot.lock().await.hash.clone(),
            active: tasks
                .iter()
                .filter(|t| t.status == DownloadStatus::Downloading)
                .collect(),
        };
        let bytes = serde_json::to_vec(&checkpoint).map_err(|e| e.to_string())?;
        atomic_bytes(&self.path("progress.json"), &bytes).await
    }

    pub async fn save(&self, tasks: &[DownloadTask], raw: &[Value]) -> Result<(), String> {
        self.save_removed(tasks, raw, &HashSet::new()).await
    }

    pub async fn save_removed(
        &self,
        tasks: &[DownloadTask],
        raw: &[Value],
        removed_ids: &HashSet<String>,
    ) -> Result<(), String> {
        let mut rows = Vec::with_capacity(tasks.len() + raw.len());
        let mut extensions = HashMap::new();
        for entry in without_removed(raw, removed_ids) {
            if entry["schema_version"] == SCHEMA_VERSION {
                if let Ok(old) = DownloadTask::deserialize(&entry) {
                    extensions.insert(old.id, entry);
                    continue;
                }
            }
            rows.push(Row::Preserved(entry));
        }
        for task in tasks {
            if let Some(Value::Object(mut fields)) = extensions.remove(&task.id) {
                if let Value::Object(known) =
                    serde_json::to_value(task).map_err(|e| e.to_string())?
                {
                    fields.extend(known);
                }
                rows.push(Row::Preserved(Value::Object(fields)));
            } else {
                rows.push(Row::Known(task));
            }
        }
        rows.extend(extensions.into_values().map(Row::Preserved));
        // Reuse the large v1 serialization buffer across state transitions.
        let mut snapshot = self.snapshot.lock().await;
        snapshot.bytes.clear();
        serde_json::to_writer(&mut snapshot.bytes, &rows).map_err(|e| e.to_string())?;
        let hash = hls::hash(&snapshot.bytes);
        atomic_bytes(&self.path("tasks.json"), &snapshot.bytes).await?;
        snapshot.hash = hash;
        // An interrupted cleanup is harmless: the digest above makes the old
        // progress file inert. No verified segment is discarded on recovery.
        let _ = tokio::fs::remove_file(self.path("progress.json")).await;
        Ok(())
    }

    pub async fn settings(&self, default_root: PathBuf) -> Result<DownloadSettings, String> {
        match self.existing_settings().await? {
            Some(settings) => {
                if !Path::new(&settings.root_dir).is_absolute() {
                    return Err("已保存的下载目录无效，请重新选择目录".into());
                }
                Ok(settings)
            }
            None => {
                let fresh = DownloadSettings::new(default_root);
                self.save_settings(&fresh).await?;
                Ok(fresh)
            }
        }
    }

    /// Read a previously saved settings file without creating one. Recovery
    /// uses this so a fresh test/app data directory keeps the normal default
    /// download location logic in `load_settings`.
    pub async fn existing_settings(&self) -> Result<Option<DownloadSettings>, String> {
        let path = self.path("settings.json");
        let bytes = match tokio::fs::read(&path).await {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(format!("下载并发设置无法读取：{e}")),
        };
        let settings: DownloadSettings = serde_json::from_slice(&bytes)
            .map_err(|e| format!("下载并发设置无法读取，原文件保留在 {}：{e}", path.display()))?;
        if settings.schema_version != SCHEMA_VERSION {
            return Err("下载设置来自其他版本，已保留原文件。请使用较新的版本。".into());
        }
        settings
            .validate()
            .map_err(|e| format!("下载并发设置无效，原文件保留在 {}：{e}", path.display()))?;
        Ok(Some(settings))
    }

    pub async fn save_settings(&self, settings: &DownloadSettings) -> Result<(), String> {
        settings.validate()?;
        let path = self.path("settings.json");
        let mut value = match tokio::fs::read(&path).await {
            Ok(bytes) => {
                let value: Value = serde_json::from_slice(&bytes)
                    .map_err(|e| format!("设置文件损坏，未覆盖：{e}"))?;
                if value.get("schema_version").and_then(Value::as_u64)
                    != Some(SCHEMA_VERSION as u64)
                {
                    return Err("设置来自其他版本，未覆盖".into());
                }
                value
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => serde_json::json!({}),
            Err(e) => return Err(e.to_string()),
        };
        let object = value.as_object_mut().ok_or("设置文件格式无效，未覆盖")?;
        object.extend(
            serde_json::to_value(settings)
                .map_err(|e| e.to_string())?
                .as_object()
                .unwrap()
                .clone(),
        );
        atomic_json(&path, &value).await
    }
}

pub fn without_removed(raw: &[Value], removed_ids: &HashSet<String>) -> Vec<Value> {
    raw.iter()
        .filter(|entry| {
            let schema = entry.get("schema_version").and_then(Value::as_u64);
            let id = entry.get("id").and_then(Value::as_str);
            schema != Some(SCHEMA_VERSION as u64)
                || id.is_none_or(|id| !removed_ids.contains(id))
                || serde_json::from_value::<DownloadTask>((*entry).clone()).is_err()
        })
        .cloned()
        .collect()
}
