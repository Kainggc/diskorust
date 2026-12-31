use crate::error::{CoreError, CoreResult};
use crate::model::{FileEntry, Task, TaskId, TaskStatus};
use redb::{Database, Durability, ReadableDatabase, ReadableTable, TableDefinition};
use std::path::Path;

/// Задачи: id → JSON(Task).
const TASKS: TableDefinition<&str, &[u8]> = TableDefinition::new("tasks");
/// Файлы задач: "<task_id>:<idx:010>" → JSON(FileEntry).
const FILES: TableDefinition<&str, &[u8]> = TableDefinition::new("task_files");
/// Настройки: ключ → значение.
const SETTINGS: TableDefinition<&str, &str> = TableDefinition::new("settings");
/// Публичные ссылки задач: task_id → JSON(Vec<PublicLink>).
const PUBLIC_LINKS: TableDefinition<&str, &str> = TableDefinition::new("public_links");
/// Чекпоинты обхода публичной ссылки: task_id → JSON состояния обхода
/// (позволяет продолжить обход с сохранённой папки/смещения после сбоя).
const SCAN_CHECKPOINTS: TableDefinition<&str, &[u8]> = TableDefinition::new("scan_checkpoints");

/// Версия схемы базы `state.db` (ключ `db_schema_version` в таблице настроек).
/// При несовместимом изменении таблиц увеличивать: старый бинарь откажется
/// открывать базу новой версии, а не испортит данные.
pub const DB_SCHEMA_VERSION: u32 = 1;

const SCHEMA_KEY: &str = "db_schema_version";

fn file_key(task_id: &str, idx: u32) -> String {
    format!("{task_id}:{idx:010}")
}

/// Диапазон ключей файлов задачи в таблице `FILES`: `task_id:`..`task_id;`
/// (`:` = 0x3A, `;` = 0x3B — верхняя граница исключительная). Позволяет читать
/// и удалять файлы задачи через `range(..)`, не сканируя всю таблицу: важно
/// для базы с сотнями тысяч файлов.
fn task_file_bounds(task_id: &str) -> (String, String) {
    (format!("{task_id}:"), format!("{task_id};"))
}

/// Локальное хранилище состояния (redb — ACID key-value на чистом Rust).
///
/// Таблицы создаются при первом открытом write-транзакции в `init`.
pub struct Store {
    db: Database,
}

impl Store {
    /// Открыть (или создать) базу по пути.
    pub fn open(path: impl AsRef<Path>) -> CoreResult<Self> {
        let db = Database::create(crate::paths::fs_path(path.as_ref()))?;
        let store = Self { db };
        store.init()?;
        store.check_schema()?;
        Ok(store)
    }

    /// Полностью переписать файл базы, убрав освободившиеся страницы (в них
    /// могли остаться старые значения — например, перенесённый в хранилище
    /// Windows Client secret). Вызывать до оборачивания в `Arc`.
    pub fn compact(&mut self) -> CoreResult<()> {
        // Maximum упаковывает записи недозаполненных страниц в новые страницы:
        // старые байты (в т.ч. секрет в свободном месте страницы) уходят в
        // освободившиеся страницы и обрезаются с конца файла.
        for _ in 0..10_000 {
            match self.db.compact(redb::CompactionMode::Maximum) {
                Ok(true) => {}
                Ok(false) => break,
                Err(e) => {
                    return Err(CoreError::InvalidInput(format!(
                        "сжатие базы state.db: {e}"
                    )));
                }
            }
        }
        Ok(())
    }

    /// Проверить версию схемы базы: новая база получает текущую версию,
    /// база от более новой программы — ошибка (не открываем, чтобы не портить).
    fn check_schema(&self) -> CoreResult<()> {
        let cur = self
            .get_setting(SCHEMA_KEY)?
            .and_then(|v| v.trim().parse::<u32>().ok());
        match cur {
            Some(v) if v > DB_SCHEMA_VERSION => Err(CoreError::InvalidInput(format!(
                "база state.db создана более новой версией Diskorust (схема {v}, поддерживается {DB_SCHEMA_VERSION}) — обновите программу"
            ))),
            Some(_) => Ok(()),
            None => self.set_setting(SCHEMA_KEY, &DB_SCHEMA_VERSION.to_string()),
        }
    }

    fn init(&self) -> CoreResult<()> {
        let write_txn = self.db.begin_write()?;
        {
            write_txn.open_table(TASKS)?;
            write_txn.open_table(FILES)?;
            write_txn.open_table(SETTINGS)?;
            write_txn.open_table(PUBLIC_LINKS)?;
            write_txn.open_table(SCAN_CHECKPOINTS)?;
        }
        write_txn.commit()?;
        Ok(())
    }

    // ----- Задачи -----

    pub fn upsert_task(&self, task: &Task) -> CoreResult<()> {
        let bytes = serde_json::to_vec(task)?;
        let write_txn = self.db.begin_write()?;
        {
            let mut table = write_txn.open_table(TASKS)?;
            table.insert(task.id.as_str(), bytes.as_slice())?;
        }
        write_txn.commit()?;
        Ok(())
    }

    /// Записать название задачи, только если оно ещё пустое (одна транзакция:
    /// не перезаписывает статус/счётчики, изменённые параллельно завершением).
    /// Возвращает `true`, если название записано.
    pub fn set_task_title_if_empty(&self, id: &str, title: &str) -> CoreResult<bool> {
        let write_txn = self.db.begin_write()?;
        {
            let mut table = write_txn.open_table(TASKS)?;
            let raw = match table.get(id)? {
                Some(v) => v.value().to_vec(),
                None => return Ok(false),
            };
            let mut task: Task = serde_json::from_slice(&raw)?;
            if task.title.is_some() {
                return Ok(false);
            }
            task.title = Some(title.to_string());
            let bytes = serde_json::to_vec(&task)?;
            table.insert(id, bytes.as_slice())?;
        }
        write_txn.commit()?;
        Ok(true)
    }

    pub fn get_task(&self, id: &str) -> CoreResult<Option<Task>> {
        let read_txn = self.db.begin_read()?;
        let table = read_txn.open_table(TASKS)?;
        match table.get(id)? {
            Some(v) => Ok(Some(serde_json::from_slice(v.value())?)),
            None => Ok(None),
        }
    }

    /// Все задачи, новые сверху.
    pub fn list_tasks(&self) -> CoreResult<Vec<Task>> {
        let read_txn = self.db.begin_read()?;
        let table = read_txn.open_table(TASKS)?;
        let mut tasks = Vec::new();
        for item in table.iter()? {
            let (_k, v) = item?;
            tasks.push(serde_json::from_slice::<Task>(v.value())?);
        }
        tasks.sort_by_key(|t| std::cmp::Reverse(t.created_at));
        Ok(tasks)
    }

    // ----- Публичные ссылки -----

    /// Сохранить публичные ссылки задачи (JSON).
    pub fn set_public_links(&self, task_id: &str, json: &str) -> CoreResult<()> {
        let write_txn = self.db.begin_write()?;
        {
            let mut table = write_txn.open_table(PUBLIC_LINKS)?;
            table.insert(task_id, json)?;
        }
        write_txn.commit()?;
        Ok(())
    }

    /// Публичные ссылки задачи (JSON), если сохранялись.
    pub fn get_public_links(&self, task_id: &str) -> CoreResult<Option<String>> {
        let read_txn = self.db.begin_read()?;
        let table = read_txn.open_table(PUBLIC_LINKS)?;
        Ok(table.get(task_id)?.map(|v| v.value().to_string()))
    }

    /// Все сохранённые публичные ссылки: (task_id, JSON).
    pub fn list_public_links(&self) -> CoreResult<Vec<(String, String)>> {
        let read_txn = self.db.begin_read()?;
        let table = read_txn.open_table(PUBLIC_LINKS)?;
        let mut out = Vec::new();
        for item in table.iter()? {
            let (k, v) = item?;
            out.push((k.value().to_string(), v.value().to_string()));
        }
        Ok(out)
    }

    /// Удалить сохранённые публичные ссылки задачи.
    pub fn delete_public_links(&self, task_id: &str) -> CoreResult<()> {
        let write_txn = self.db.begin_write()?;
        {
            let mut table = write_txn.open_table(PUBLIC_LINKS)?;
            table.remove(task_id)?;
        }
        write_txn.commit()?;
        Ok(())
    }

    pub fn set_task_status(&self, id: &TaskId, status: TaskStatus) -> CoreResult<()> {
        let Some(mut task) = self.get_task(id)? else {
            return Err(CoreError::NotFound(format!("задача {id}")));
        };
        task.status = status;
        self.upsert_task(&task)
    }

    pub fn delete_task(&self, id: &str) -> CoreResult<()> {
        let write_txn = self.db.begin_write()?;
        {
            let mut tasks = write_txn.open_table(TASKS)?;
            tasks.remove(id)?;
            let mut files = write_txn.open_table(FILES)?;
            let (lo, hi) = task_file_bounds(id);
            let mut stale: Vec<String> = Vec::new();
            for item in files.range(lo.as_str()..hi.as_str())? {
                let (k, _v) = item?;
                stale.push(k.value().to_string());
            }
            for key in stale {
                files.remove(key.as_str())?;
            }
            let mut cps = write_txn.open_table(SCAN_CHECKPOINTS)?;
            cps.remove(id)?;
        }
        write_txn.commit()?;
        Ok(())
    }

    // ----- Чекпоинты обхода ссылок -----

    /// Сохранить чекпоинт обхода задачи (JSON состояния обхода).
    pub fn set_scan_checkpoint(&self, task_id: &str, json: &[u8]) -> CoreResult<()> {
        let write_txn = self.db.begin_write()?;
        {
            let mut table = write_txn.open_table(SCAN_CHECKPOINTS)?;
            table.insert(task_id, json)?;
        }
        write_txn.commit()?;
        Ok(())
    }

    /// Прочитать чекпоинт обхода задачи (None — не сохранён).
    pub fn get_scan_checkpoint(&self, task_id: &str) -> CoreResult<Option<Vec<u8>>> {
        let read_txn = self.db.begin_read()?;
        let table = read_txn.open_table(SCAN_CHECKPOINTS)?;
        Ok(table.get(task_id)?.map(|v| v.value().to_vec()))
    }

    /// Удалить чекпоинт обхода задачи (нет записи — не ошибка).
    pub fn delete_scan_checkpoint(&self, task_id: &str) -> CoreResult<()> {
        let write_txn = self.db.begin_write()?;
        {
            let mut table = write_txn.open_table(SCAN_CHECKPOINTS)?;
            table.remove(task_id)?;
        }
        write_txn.commit()?;
        Ok(())
    }

    // ----- Файлы задач -----

    /// Полностью заменить список файлов задачи.
    pub fn replace_files(&self, task_id: &str, files: &[FileEntry]) -> CoreResult<()> {
        let (lo, hi) = task_file_bounds(task_id);
        let write_txn = self.db.begin_write()?;
        {
            let mut table = write_txn.open_table(FILES)?;
            let mut stale: Vec<String> = Vec::new();
            for item in table.range(lo.as_str()..hi.as_str())? {
                let (k, _v) = item?;
                stale.push(k.value().to_string());
            }
            for key in stale {
                table.remove(key.as_str())?;
            }
            for f in files {
                let key = file_key(task_id, f.idx);
                let bytes = serde_json::to_vec(f)?;
                table.insert(key.as_str(), bytes.as_slice())?;
            }
        }
        write_txn.commit()?;
        Ok(())
    }

    /// Файлы задачи в порядке `idx`.
    pub fn list_files(&self, task_id: &str) -> CoreResult<Vec<FileEntry>> {
        let (lo, hi) = task_file_bounds(task_id);
        let read_txn = self.db.begin_read()?;
        let table = read_txn.open_table(FILES)?;
        let mut files = Vec::new();
        for item in table.range(lo.as_str()..hi.as_str())? {
            let (_k, v) = item?;
            files.push(serde_json::from_slice::<FileEntry>(v.value())?);
        }
        files.sort_by_key(|f| f.idx);
        Ok(files)
    }

    /// Пакетно записать/обновить файлы (без удаления остальных файлов задачи).
    /// Одна write-транзакция на весь батч — используется чекпоинтами движка.
    pub fn upsert_files(&self, files: &[FileEntry]) -> CoreResult<()> {
        if files.is_empty() {
            return Ok(());
        }
        let write_txn = self.db.begin_write()?;
        {
            let mut table = write_txn.open_table(FILES)?;
            for f in files {
                let key = file_key(&f.task_id, f.idx);
                let bytes = serde_json::to_vec(f)?;
                table.insert(key.as_str(), bytes.as_slice())?;
            }
        }
        write_txn.commit()?;
        Ok(())
    }

    /// Число файлов задачи (только ключи диапазона, без разбора JSON).
    pub fn files_count(&self, task_id: &str) -> CoreResult<u32> {
        let (lo, hi) = task_file_bounds(task_id);
        let read_txn = self.db.begin_read()?;
        let table = read_txn.open_table(FILES)?;
        let mut n: u32 = 0;
        for item in table.range(lo.as_str()..hi.as_str())? {
            let _ = item?;
            n += 1;
        }
        Ok(n)
    }

    /// Окно файлов задачи в порядке `idx`: пропустить `offset` ключей и
    /// прочитать `limit` записей (JSON разбирается только для окна).
    pub fn files_page(&self, task_id: &str, offset: u32, limit: u32) -> CoreResult<Vec<FileEntry>> {
        let (lo, hi) = task_file_bounds(task_id);
        let read_txn = self.db.begin_read()?;
        let table = read_txn.open_table(FILES)?;
        let mut files = Vec::new();
        if limit == 0 {
            return Ok(files);
        }
        for (i, item) in table.range(lo.as_str()..hi.as_str())?.enumerate() {
            let (_k, v) = item?;
            if (i as u32) < offset {
                continue;
            }
            if files.len() as u32 >= limit {
                break;
            }
            files.push(serde_json::from_slice::<FileEntry>(v.value())?);
        }
        Ok(files)
    }

    /// Как `upsert_files`, но без fsync (`Durability::None`) — для частых
    /// чекпоинтов прогресса (движок пишет их несколько раз в секунду). Данные
    /// попадают на диск со следующим durable-коммитом (сводка задачи раз в
    /// секунду, пауза, завершение): меньше износ SSD и не блокируются потоки.
    pub fn upsert_files_relaxed(&self, files: &[FileEntry]) -> CoreResult<()> {
        if files.is_empty() {
            return Ok(());
        }
        let mut write_txn = self.db.begin_write()?;
        write_txn
            .set_durability(Durability::None)
            .map_err(|e| CoreError::Durability(e.to_string()))?;
        {
            let mut table = write_txn.open_table(FILES)?;
            for f in files {
                let key = file_key(&f.task_id, f.idx);
                let bytes = serde_json::to_vec(f)?;
                table.insert(key.as_str(), bytes.as_slice())?;
            }
        }
        write_txn.commit()?;
        Ok(())
    }

    /// Удалить все файлы задачи (перед повторной записью списка при сканировании).
    pub fn clear_files(&self, task_id: &str) -> CoreResult<()> {
        let (lo, hi) = task_file_bounds(task_id);
        let write_txn = self.db.begin_write()?;
        {
            let mut table = write_txn.open_table(FILES)?;
            let mut stale: Vec<String> = Vec::new();
            for item in table.range(lo.as_str()..hi.as_str())? {
                let (k, _v) = item?;
                stale.push(k.value().to_string());
            }
            for key in stale {
                table.remove(key.as_str())?;
            }
        }
        write_txn.commit()?;
        Ok(())
    }

    // ----- Настройки -----

    pub fn set_setting(&self, key: &str, value: &str) -> CoreResult<()> {
        let write_txn = self.db.begin_write()?;
        {
            let mut table = write_txn.open_table(SETTINGS)?;
            table.insert(key, value)?;
        }
        write_txn.commit()?;
        Ok(())
    }

    pub fn get_setting(&self, key: &str) -> CoreResult<Option<String>> {
        let read_txn = self.db.begin_read()?;
        let table = read_txn.open_table(SETTINGS)?;
        Ok(table.get(key)?.map(|v| v.value().to_string()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{TaskKind, TaskOptions, TaskSource};
    use std::path::PathBuf;

    fn sample_task(id: &str, created_at: i64) -> Task {
        Task {
            id: id.into(),
            kind: TaskKind::Download,
            status: TaskStatus::Queued,
            source: TaskSource::PublicLink {
                url: "https://disk.yandex.ru/d/abc".into(),
                public_key: "abc".into(),
            },
            title: None,
            dest_dir: PathBuf::from("C:/tmp/out"),
            total_files: 0,
            done_files: 0,
            total_bytes: 0,
            done_bytes: 0,
            skipped_files: 0,
            skipped_bytes: 0,
            error: None,
            created_at,
            updated_at: created_at,
            options: TaskOptions::default(),
            auto_rescan_enabled: false,
            auto_rescan_interval_minutes: crate::AUTO_RESCAN_DEFAULT_MINUTES,
            auto_rescan_next_at: None,
            active_ms: 0,
            active_bytes: 0,
        }
    }

    fn sample_file(task_id: &str, idx: u32) -> FileEntry {
        FileEntry {
            task_id: task_id.into(),
            idx,
            remote_path: format!("/dir/f{idx}.bin"),
            local_rel: PathBuf::from(format!("dir/f{idx}.bin")),
            size: 100,
            md5: Some("0".into()),
            sha256: None,
            mrcloud_hash: None,
            local_mtime_ms: None,
            status: crate::model::FileStatus::Pending,
            bytes_done: 0,
            error: None,
        }
    }

    #[test]
    fn task_roundtrip() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path().join("state.db")).unwrap();
        let t = sample_task("t1", 10);
        store.upsert_task(&t).unwrap();
        let got = store.get_task("t1").unwrap().unwrap();
        assert_eq!(got.id, "t1");
        assert_eq!(got.status, TaskStatus::Queued);

        store
            .set_task_status(&"t1".to_string(), TaskStatus::Running)
            .unwrap();
        assert_eq!(
            store.get_task("t1").unwrap().unwrap().status,
            TaskStatus::Running
        );
    }

    #[test]
    fn tasks_sorted_newest_first() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path().join("state.db")).unwrap();
        store.upsert_task(&sample_task("old", 1)).unwrap();
        store.upsert_task(&sample_task("new", 2)).unwrap();
        let ids: Vec<_> = store
            .list_tasks()
            .unwrap()
            .into_iter()
            .map(|t| t.id)
            .collect();
        assert_eq!(ids, vec!["new".to_string(), "old".to_string()]);
    }

    #[test]
    fn files_of_other_tasks_are_not_touched() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path().join("state.db")).unwrap();
        // Соседние id, где ключи пересекаются лексикографически: t1 / t10 / t1x.
        for id in ["t1", "t10", "t1x"] {
            store.upsert_task(&sample_task(id, 1)).unwrap();
            store
                .replace_files(id, &[sample_file(id, 0), sample_file(id, 1)])
                .unwrap();
        }
        store.replace_files("t1", &[sample_file("t1", 5)]).unwrap();
        let idx: Vec<u32> = store
            .list_files("t1")
            .unwrap()
            .iter()
            .map(|f| f.idx)
            .collect();
        assert_eq!(idx, vec![5]);
        assert_eq!(store.list_files("t10").unwrap().len(), 2);
        assert_eq!(store.list_files("t1x").unwrap().len(), 2);

        store.clear_files("t1").unwrap();
        assert!(store.list_files("t1").unwrap().is_empty());
        assert_eq!(store.list_files("t10").unwrap().len(), 2);

        store.delete_task("t10").unwrap();
        assert!(store.list_files("t10").unwrap().is_empty());
        assert_eq!(store.list_files("t1x").unwrap().len(), 2);
    }

    #[test]
    fn scan_checkpoint_roundtrip_and_delete_task_cleans() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path().join("state.db")).unwrap();
        store.set_scan_checkpoint("t1", br#"{"a":1}"#).unwrap();
        assert_eq!(
            store.get_scan_checkpoint("t1").unwrap().as_deref(),
            Some(&br#"{"a":1}"#[..])
        );
        store.set_scan_checkpoint("t1", br#"{"a":2}"#).unwrap();
        assert_eq!(
            store.get_scan_checkpoint("t1").unwrap().as_deref(),
            Some(&br#"{"a":2}"#[..])
        );
        store.set_scan_checkpoint("t2", b"x").unwrap();
        store.delete_task("t1").unwrap();
        assert!(store.get_scan_checkpoint("t1").unwrap().is_none());
        assert!(store.get_scan_checkpoint("t2").unwrap().is_some());
        store.delete_scan_checkpoint("t2").unwrap();
        assert!(store.get_scan_checkpoint("t2").unwrap().is_none());
    }

    #[test]
    fn old_task_json_without_active_ms_loads_as_zero() {
        let mut v = serde_json::to_value(sample_task("old", 1)).unwrap();
        v.as_object_mut().unwrap().remove("active_ms");
        v.as_object_mut().unwrap().remove("active_bytes");
        let old: Task = serde_json::from_value(v).unwrap();
        assert_eq!(old.active_ms, 0);
        assert_eq!(old.active_bytes, 0);
    }

    #[test]
    fn schema_version_is_recorded_and_newer_db_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("state.db");
        {
            let store = Store::open(&p).unwrap();
            assert_eq!(store.get_setting(SCHEMA_KEY).unwrap().as_deref(), Some("1"));
            // Эмулируем базу, записанную более новой версией программы.
            store.set_setting(SCHEMA_KEY, "99").unwrap();
        }
        let err = Store::open(&p)
            .err()
            .expect("новая схема должна отклоняться");
        assert!(matches!(err, CoreError::InvalidInput(_)), "{err}");
        assert!(err.to_string().contains("схема 99"));
    }

    #[test]
    fn relaxed_upsert_merges_and_persists() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("state.db");
        {
            let store = Store::open(&p).unwrap();
            store.replace_files("r1", &[sample_file("r1", 0)]).unwrap();
            let mut f = sample_file("r1", 1);
            f.status = crate::model::FileStatus::Done;
            // None-коммит фиксируется на диск следующим durable-коммитом.
            store.upsert_files_relaxed(&[f]).unwrap();
            store.upsert_task(&sample_task("r1", 1)).unwrap();
            assert_eq!(store.list_files("r1").unwrap().len(), 2);
        }
        let store = Store::open(&p).unwrap();
        let files = store.list_files("r1").unwrap();
        assert_eq!(files.len(), 2);
        assert_eq!(files[1].status, crate::model::FileStatus::Done);
    }

    #[test]
    fn files_page_and_count() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path().join("state.db")).unwrap();
        let files: Vec<FileEntry> = (0..5).map(|i| sample_file("p1", i)).collect();
        store.replace_files("p1", &files).unwrap();
        store.replace_files("p2", &[sample_file("p2", 0)]).unwrap();
        assert_eq!(store.files_count("p1").unwrap(), 5);
        let idx: Vec<u32> = store
            .files_page("p1", 1, 2)
            .unwrap()
            .iter()
            .map(|f| f.idx)
            .collect();
        assert_eq!(idx, vec![1, 2]);
        let idx: Vec<u32> = store
            .files_page("p1", 4, 10)
            .unwrap()
            .iter()
            .map(|f| f.idx)
            .collect();
        assert_eq!(idx, vec![4]);
        assert!(store.files_page("p1", 10, 5).unwrap().is_empty());
        assert!(store.files_page("p1", 0, 0).unwrap().is_empty());
        assert_eq!(store.files_page("p1", 0, 10).unwrap().len(), 5);
        assert_eq!(store.files_count("p2").unwrap(), 1);
    }

    #[test]
    fn files_replace_and_list_ordered() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path().join("state.db")).unwrap();
        store.upsert_task(&sample_task("t1", 1)).unwrap();
        store
            .replace_files("t1", &[sample_file("t1", 2), sample_file("t1", 0)])
            .unwrap();
        let files = store.list_files("t1").unwrap();
        assert_eq!(files.len(), 2);
        assert_eq!(files[0].idx, 0);
        assert_eq!(files[1].idx, 2);

        // Замена не плодит дубли и не трогает чужие задачи.
        store.upsert_task(&sample_task("t2", 2)).unwrap();
        store.replace_files("t2", &[sample_file("t2", 0)]).unwrap();
        store.replace_files("t1", &[sample_file("t1", 1)]).unwrap();
        assert_eq!(store.list_files("t1").unwrap().len(), 1);
        assert_eq!(store.list_files("t1").unwrap()[0].idx, 1);
        assert_eq!(store.list_files("t2").unwrap().len(), 1);
    }

    #[test]
    fn upsert_files_merges_and_updates() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path().join("state.db")).unwrap();
        store
            .replace_files("t1", &[sample_file("t1", 0), sample_file("t1", 1)])
            .unwrap();
        let mut f1 = sample_file("t1", 1);
        f1.bytes_done = 42;
        f1.status = crate::model::FileStatus::Downloading;
        store.upsert_files(&[f1]).unwrap();
        let files = store.list_files("t1").unwrap();
        assert_eq!(files.len(), 2);
        assert_eq!(files[0].bytes_done, 0);
        assert_eq!(files[1].bytes_done, 42);
        assert_eq!(files[1].status, crate::model::FileStatus::Downloading);

        store.clear_files("t1").unwrap();
        assert!(store.list_files("t1").unwrap().is_empty());
    }

    #[test]
    fn delete_task_removes_files() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path().join("state.db")).unwrap();
        store.upsert_task(&sample_task("t1", 1)).unwrap();
        store.replace_files("t1", &[sample_file("t1", 0)]).unwrap();
        store.delete_task("t1").unwrap();
        assert!(store.get_task("t1").unwrap().is_none());
        assert!(store.list_files("t1").unwrap().is_empty());
    }

    #[test]
    fn settings_roundtrip() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path().join("state.db")).unwrap();
        store.set_setting("concurrency", "16").unwrap();
        assert_eq!(
            store.get_setting("concurrency").unwrap().as_deref(),
            Some("16")
        );
        store.set_setting("concurrency", "8").unwrap();
        assert_eq!(
            store.get_setting("concurrency").unwrap().as_deref(),
            Some("8")
        );
        assert!(store.get_setting("none").unwrap().is_none());
    }
}
