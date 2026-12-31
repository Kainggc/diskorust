use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// Идентификатор задачи (UUID v4).
pub type TaskId = String;

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum TaskKind {
    /// Скачивание по публичной ссылке.
    Download,
    /// Загрузка локальных файлов/папок на свой Диск.
    Upload,
    /// Только проверка хэшей (verify-only) для существующей загрузки.
    Verify,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum TaskStatus {
    Queued,
    /// Обход ссылки/папки, сбор списка файлов.
    Scanning,
    Running,
    Paused,
    Verifying,
    Completed,
    Failed,
    Canceled,
}

impl TaskStatus {
    pub fn is_terminal(self) -> bool {
        matches!(self, Self::Completed | Self::Failed | Self::Canceled)
    }

    pub fn is_active(self) -> bool {
        matches!(self, Self::Scanning | Self::Running | Self::Verifying)
    }
}

impl std::fmt::Display for TaskStatus {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let s = match self {
            Self::Queued => "queued",
            Self::Scanning => "scanning",
            Self::Running => "running",
            Self::Paused => "paused",
            Self::Verifying => "verifying",
            Self::Completed => "completed",
            Self::Failed => "failed",
            Self::Canceled => "canceled",
        };
        f.write_str(s)
    }
}

/// Откуда задача берёт данные.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum TaskSource {
    /// Публичная ссылка Яндекс.Диска.
    PublicLink { url: String, public_key: String },
    /// Локальные пути (для выгрузки на свой Диск): `dest_dir` — папка на
    /// Диске, куда выгружаем (например `/backups` или `/`).
    LocalPaths {
        paths: Vec<PathBuf>,
        dest_dir: String,
    },
    /// Пути на своём Диске (для листинга/скачивания).
    AccountPaths { paths: Vec<String> },
}

/// Настройки конкретной задачи.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct TaskOptions {
    /// Сколько файлов качать одновременно; `None` — глобальная настройка (16).
    pub concurrency: Option<usize>,
    /// Проверять хэши после скачивания.
    pub verify: bool,
    /// Оставлять `.part` после отмены (даёт докачку позже).
    pub keep_part_on_cancel: bool,
    /// Сохранять корневую папку публичной ссылки в дереве.
    pub preserve_root_folder: bool,
    /// Перезаписывать существующие файлы на Диске при выгрузке.
    pub overwrite_uploads: bool,
}

impl Default for TaskOptions {
    fn default() -> Self {
        Self {
            concurrency: None,
            verify: true,
            keep_part_on_cancel: true,
            preserve_root_folder: true,
            overwrite_uploads: false,
        }
    }
}

/// Задача: одна строка «скачать/загрузить/проверить» со списком файлов.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Task {
    pub id: TaskId,
    pub kind: TaskKind,
    pub status: TaskStatus,
    pub source: TaskSource,
    /// Название задачи: по умолчанию имя корня публичной ссылки;
    /// пользователь может переименовать (`None` — название по умолчанию).
    #[serde(default)]
    pub title: Option<String>,
    pub dest_dir: PathBuf,
    pub total_files: u64,
    pub done_files: u64,
    pub total_bytes: u64,
    /// Скачано/отправлено байт (сумма по файлам, включая `.part`).
    pub done_bytes: u64,
    /// Сколько файлов скачивания пропущено («не скачивать»); в `total_files`
    /// и `total_bytes` они не входят.
    #[serde(default)]
    pub skipped_files: u64,
    /// Объём пропущенных файлов, байт.
    #[serde(default)]
    pub skipped_bytes: u64,
    pub error: Option<String>,
    /// Unix ms.
    pub created_at: i64,
    /// Unix ms.
    pub updated_at: i64,
    pub options: TaskOptions,
    /// Автопроверка публичной ссылки на новые файлы (только скачивание).
    #[serde(default)]
    pub auto_rescan_enabled: bool,
    /// Интервал автопроверки, минут (1..=1440; по умолчанию 15).
    #[serde(default = "default_auto_rescan_minutes")]
    pub auto_rescan_interval_minutes: u32,
    /// Когда следующая автопроверка (Unix, секунды); `None` — не запланирована.
    #[serde(default)]
    pub auto_rescan_next_at: Option<i64>,
    /// Накопленное время активной передачи/выгрузки, миллисекунды. Паузы,
    /// ожидание в очереди, обход ссылки и проверка хэшей не учитываются.
    #[serde(default)]
    pub active_ms: u64,
    /// Байты, реально полученные/отправленные по сети за активное время.
    /// Не включает уже лежащие на диске `.part` и готовые файлы — чтобы
    /// докачка/новый запуск не завышали среднюю скорость.
    #[serde(default)]
    pub active_bytes: u64,
}

/// Минимальное активное время, после которого показываем среднюю скорость:
/// на первой секунде значение шумное (разгон соединений, кэш).
pub const AVERAGE_SPEED_MIN_ACTIVE_MS: u64 = 5_000;
/// Минимальный объём реально переданных байт для показа средней скорости.
pub const AVERAGE_SPEED_MIN_BYTES: u64 = 1_000_000;

/// Интервал автопроверки по умолчанию, минут.
pub const AUTO_RESCAN_DEFAULT_MINUTES: u32 = 15;
/// Допустимый диапазон интервала автопроверки, минут.
pub const AUTO_RESCAN_MIN_MINUTES: u32 = 1;
pub const AUTO_RESCAN_MAX_MINUTES: u32 = 1440;

pub fn default_auto_rescan_minutes() -> u32 {
    AUTO_RESCAN_DEFAULT_MINUTES
}

impl Task {
    /// Доля готовности 0.0..=1.0 (по байтам, если они известны, иначе по файлам).
    pub fn progress_fraction(&self) -> f32 {
        if self.total_bytes > 0 {
            (self.done_bytes as f64 / self.total_bytes as f64).clamp(0.0, 1.0) as f32
        } else if self.total_files > 0 {
            (self.done_files as f64 / self.total_files as f64).clamp(0.0, 1.0) as f32
        } else {
            0.0
        }
    }

    /// Средняя скорость активной передачи, байт/с. Считается только по
    /// реально переданным по сети байтам (`active_bytes`) и активному времени;
    /// до 5 с / 1 МБ, для задачи в очереди и без переданных байт — `None`.
    pub fn average_speed_bps(&self) -> Option<f64> {
        if self.status == TaskStatus::Queued
            || self.active_ms < AVERAGE_SPEED_MIN_ACTIVE_MS
            || self.active_bytes < AVERAGE_SPEED_MIN_BYTES
        {
            return None;
        }
        Some(self.active_bytes as f64 * 1000.0 / self.active_ms as f64)
    }
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum FileStatus {
    Pending,
    Downloading,
    Uploading,
    Paused,
    Verifying,
    Done,
    Failed,
    /// Скачивание: файл отмечен пользователем «не скачивать» (в объём и
    /// количество задачи не входит, воркер его пропускает).
    Skipped,
    /// Выгрузка с `overwrite=false`: файл уже есть на Диске (ответ 409) —
    /// не перезаписан, считается готовым (не ошибка и не «не скачивать»).
    AlreadyExists,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct FileEntry {
    pub task_id: TaskId,
    /// Порядковый номер файла в задаче.
    pub idx: u32,
    /// Путь внутри публичной ссылки / на Диске (например `/photos/1.jpg`).
    pub remote_path: String,
    /// Относительный путь в папке назначения (например `photos/1.jpg`).
    pub local_rel: PathBuf,
    pub size: u64,
    pub md5: Option<String>,
    pub sha256: Option<String>,
    /// Хэш «mrCloud» Облака Mail.ru (SHA1-производный, верхний регистр hex).
    #[serde(default)]
    pub mrcloud_hash: Option<String>,
    /// Время изменения локального файла на момент обхода (мс Unix) — для
    /// выгрузки: перед отправкой сверяем, что файл не изменился.
    #[serde(default)]
    pub local_mtime_ms: Option<u64>,
    pub status: FileStatus,
    pub bytes_done: u64,
    pub error: Option<String>,
}

impl FileEntry {
    /// Полный локальный путь в папке назначения задачи.
    pub fn local_path(&self, dest_dir: &std::path::Path) -> PathBuf {
        dest_dir.join(&self.local_rel)
    }
}

/// Хэш-алгоритм проверки.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HashAlgo {
    Sha256,
    Md5,
    /// Хэш «mrCloud» Облака Mail.ru: `SHA1("mrCloud" + данные + размер)`.
    MrCloud,
}

impl FileEntry {
    /// Какой хэш можно проверить: SHA-256 → MD5 → mrCloud (Mail.ru).
    pub fn best_hash(&self) -> Option<(HashAlgo, &str)> {
        if let Some(s) = self.sha256.as_deref() {
            return Some((HashAlgo::Sha256, s));
        }
        if let Some(s) = self.md5.as_deref() {
            return Some((HashAlgo::Md5, s));
        }
        if let Some(s) = self.mrcloud_hash.as_deref() {
            return Some((HashAlgo::MrCloud, s));
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn progress_prefers_bytes() {
        let mut t = Task {
            id: "t".into(),
            kind: TaskKind::Download,
            status: TaskStatus::Running,
            source: TaskSource::PublicLink {
                url: "https://disk.yandex.ru/d/x".into(),
                public_key: "x".into(),
            },
            title: None,
            dest_dir: PathBuf::from("C:/tmp"),
            total_files: 10,
            done_files: 5,
            total_bytes: 1000,
            done_bytes: 250,
            skipped_files: 0,
            skipped_bytes: 0,
            error: None,
            created_at: 0,
            updated_at: 0,
            options: TaskOptions::default(),
            auto_rescan_enabled: false,
            auto_rescan_interval_minutes: AUTO_RESCAN_DEFAULT_MINUTES,
            auto_rescan_next_at: None,
            active_ms: 0,
            active_bytes: 0,
        };
        assert!((t.progress_fraction() - 0.25).abs() < 1e-6);
        t.total_bytes = 0;
        t.done_bytes = 0;
        assert!((t.progress_fraction() - 0.5).abs() < 1e-6);
    }

    #[test]
    fn average_speed_uses_only_network_bytes_and_waits_for_threshold() {
        let mut t = Task {
            id: "t".into(),
            kind: TaskKind::Download,
            status: TaskStatus::Completed,
            source: TaskSource::PublicLink {
                url: "https://disk.yandex.ru/d/x".into(),
                public_key: "x".into(),
            },
            title: None,
            dest_dir: PathBuf::from("C:/tmp"),
            total_files: 1,
            done_files: 1,
            total_bytes: 1_000_000,
            done_bytes: 1_000_000,
            skipped_files: 0,
            skipped_bytes: 0,
            error: None,
            created_at: 0,
            updated_at: 0,
            options: TaskOptions::default(),
            auto_rescan_enabled: false,
            auto_rescan_interval_minutes: AUTO_RESCAN_DEFAULT_MINUTES,
            auto_rescan_next_at: None,
            active_ms: 0,
            active_bytes: 0,
        };
        assert!(t.average_speed_bps().is_none());
        t.active_ms = AVERAGE_SPEED_MIN_ACTIVE_MS - 1;
        t.active_bytes = AVERAGE_SPEED_MIN_BYTES;
        assert!(t.average_speed_bps().is_none(), "порог по времени 5 с");
        t.active_ms = AVERAGE_SPEED_MIN_ACTIVE_MS;
        t.active_bytes = AVERAGE_SPEED_MIN_BYTES - 1;
        assert!(t.average_speed_bps().is_none(), "порог по объёму 1 МБ");
        t.active_bytes = 2_000_000;
        let bps = t.average_speed_bps().unwrap();
        assert!((bps - 400_000.0).abs() < 1e-6, "{bps}");
        // Старые .part в done_bytes не должны завышать среднюю.
        t.done_bytes = 100_000_000;
        let bps = t.average_speed_bps().unwrap();
        assert!((bps - 400_000.0).abs() < 1e-6, "{bps}");
        // Задача в очереди (даже с прежним активным временем) — прочерк.
        t.status = TaskStatus::Queued;
        assert!(t.average_speed_bps().is_none());
        t.status = TaskStatus::Completed;
        t.active_bytes = 0;
        assert!(t.average_speed_bps().is_none());
    }

    #[test]
    fn sha256_preferred_over_md5() {
        let f = FileEntry {
            task_id: "t".into(),
            idx: 0,
            remote_path: "/a.bin".into(),
            local_rel: PathBuf::from("a.bin"),
            size: 1,
            md5: Some("m".into()),
            sha256: Some("s".into()),
            mrcloud_hash: None,
            local_mtime_ms: None,
            status: FileStatus::Pending,
            bytes_done: 0,
            error: None,
        };
        assert_eq!(f.best_hash(), Some((HashAlgo::Sha256, "s")));
    }
}
