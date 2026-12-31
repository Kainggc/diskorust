//! Фоновый поток снимков для GUI: читает задачи и окно файлов выбранной
//! задачи вне UI-потока и отдаёт готовый снимок (события движка + будильник).

use crate::prelude::*;

/// Флаги задачи для ПКМ-меню (считаются в фоновом потоке снимков).
#[derive(Clone, Copy, Default)]
pub(crate) struct TaskFlags {
    /// Есть хотя бы один готовый файл (для «Проверить хэши»).
    pub(crate) has_done: bool,
    /// Есть недокачанные файлы (для «Докачать» у завершённой задачи).
    pub(crate) can_resume: bool,
}

/// Снимок состояния для GUI, подготовленный вне UI-потока.
pub(crate) struct UiSnapshot {
    pub(crate) tasks: Vec<Task>,
    pub(crate) queue: QueueStatus,
    /// Выбор, для которого прочитана деталь.
    pub(crate) selected: Option<String>,
    pub(crate) detail: Option<TaskDetail>,
    pub(crate) flags: HashMap<String, TaskFlags>,
}

/// Размер окна файлов, которое GUI запрашивает у детали задачи (первая
/// порция). Больше — по кнопке «Показать ещё» (+400, не больше 4000).
pub(crate) const DETAIL_WINDOW: u32 = 400;
pub(crate) const DETAIL_WINDOW_MAX: u32 = 4000;

/// Фоновый поток снимков. Просыпается ПО СОБЫТИЯМ движка (`EngineEvent`:
/// прогресс, изменения файлов, смена статуса), по будильнику из UI (смена
/// выбора, «Показать ещё», действия) или по таймауту-подстраховке (500 мс
/// при активных задачах, 2 с в покое). Читает список задач и ОКНО файлов
/// выбранной задачи и кладёт готовый снимок в слот; UI-поток диск не читает.
pub(crate) fn snapshot_loop(
    svc: Arc<AppService>,
    rt: tokio::runtime::Handle,
    selected_shared: Arc<Mutex<Option<String>>>,
    window_shared: Arc<Mutex<u32>>,
    slot: Arc<Mutex<Option<UiSnapshot>>>,
    mut rx: tokio::sync::mpsc::UnboundedReceiver<()>,
) {
    // События движка вместо опроса по таймеру (раньше будили каждые 250 мс).
    let mut events = svc.engine().subscribe();
    let mut last_snap = Instant::now() - Duration::from_secs(1);
    loop {
        let has_active = slot
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
            .map(|s| {
                s.tasks.iter().any(|t| {
                    t.status.is_active()
                        || matches!(t.status, TaskStatus::Queued | TaskStatus::Scanning)
                })
            })
            .unwrap_or(true);
        let wait = if has_active {
            Duration::from_millis(500)
        } else {
            Duration::from_secs(2)
        };
        rt.block_on(async {
            tokio::select! {
                _ = rx.recv() => {}
                ev = events.recv() => { let _ = ev; }
                _ = tokio::time::sleep(wait) => {}
            }
        });
        // Склеиваем частые события (прогресс/FileChanged): не чаще ~7 раз в секунду.
        let min_gap = Duration::from_millis(150);
        if let Some(rest) = min_gap.checked_sub(last_snap.elapsed()) {
            std::thread::sleep(rest);
        }
        // Сбрасываем накопившиеся события и будильники — снимок один на пачку.
        while events.try_recv().is_ok() {}
        while rx.try_recv().is_ok() {}
        last_snap = Instant::now();
        let selected = selected_shared
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        let window = *window_shared.lock().unwrap_or_else(|e| e.into_inner());
        let tasks = svc.list_tasks().unwrap_or_default();
        // Только окно `0..window`: для 100-тысячной задачи читается и
        // разбирается 400 записей, а не весь список.
        let detail = selected
            .as_ref()
            .and_then(|id| svc.task_detail_page(id, false, 0, window).ok());
        // Флаги для ПКМ-меню — O(1) по счётчикам задачи (пропущенные не
        // входят ни в total_files, ни в done_files):
        //   has_done   — есть готовые файлы;
        //   can_resume — у завершённой задачи есть неготовые (после возврата
        //                файла из «не скачивать» done_files < total_files).
        let mut flags = HashMap::new();
        for t in &tasks {
            if t.kind == TaskKind::Upload {
                continue;
            }
            flags.insert(
                t.id.clone(),
                TaskFlags {
                    has_done: t.done_files > 0,
                    can_resume: t.status == TaskStatus::Completed && t.done_files < t.total_files,
                },
            );
        }
        *slot.lock().unwrap_or_else(|e| e.into_inner()) = Some(UiSnapshot {
            queue: svc.queue_status(),
            tasks,
            selected,
            detail,
            flags,
        });
    }
}
