//! Interface language: Russian (canonical source strings) and English.
//! Call sites keep Russian literals; `tr`/`translate` map them at render
//! time. Missing entries fall back to the Russian original, so new UI
//! strings work in Russian before a translation is added here.
use std::{
    borrow::Cow,
    sync::atomic::{AtomicU8, Ordering},
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Lang {
    #[default]
    Ru,
    En,
}

impl Lang {
    /// Primary language of a Windows LANGID (0x19 Russian, 0x09 English).
    fn from_lang_id(id: u16) -> Self {
        if id & 0x03ff == 0x19 {
            Self::Ru
        } else {
            Self::En
        }
    }

    pub fn detect() -> Self {
        use windows_sys::Win32::Globalization::{
            GetSystemDefaultUILanguage, GetUserDefaultUILanguage,
        };
        let id = unsafe { GetUserDefaultUILanguage() };
        let id = if id == 0 {
            unsafe { GetSystemDefaultUILanguage() }
        } else {
            id
        };
        Self::from_lang_id(id)
    }
}

static CURRENT: AtomicU8 = AtomicU8::new(0);

pub fn set(lang: Lang) {
    CURRENT.store(u8::from(lang == Lang::En), Ordering::Relaxed);
}

pub fn current() -> Lang {
    if CURRENT.load(Ordering::Relaxed) == 0 {
        Lang::Ru
    } else {
        Lang::En
    }
}

pub fn translate_in(lang: Lang, s: &str) -> Cow<'_, str> {
    if lang == Lang::Ru {
        return Cow::Borrowed(s);
    }
    english(s).map_or(Cow::Borrowed(s), Cow::Borrowed)
}

pub fn translate(s: &str) -> Cow<'_, str> {
    translate_in(current(), s)
}

/// Static-string variant for `&'static str` titles returned by helpers.
pub fn tr(s: &'static str) -> &'static str {
    match translate_in(current(), s) {
        Cow::Borrowed(v) => v,
        Cow::Owned(_) => s,
    }
}

/// Format a translated template with `{0}`, `{1}`... placeholders.
/// Single pass, so substituted values are never rescanned and English
/// templates may reorder placeholders relative to the Russian source.
pub fn fmt_tr(template: &'static str, args: &[String]) -> String {
    let text = translate(template);
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '{' {
            let mut index = String::new();
            while let Some(&next) = chars.peek() {
                if next.is_ascii_digit() {
                    index.push(chars.next().unwrap());
                } else {
                    break;
                }
            }
            if chars.peek() == Some(&'}') && !index.is_empty() {
                chars.next();
                if let Some(arg) = index.parse::<usize>().ok().and_then(|i| args.get(i)) {
                    out.push_str(arg);
                    continue;
                }
                out.push('{');
                out.push_str(&index);
                out.push('}');
                continue;
            }
            out.push('{');
            out.push_str(&index);
        } else {
            out.push(c);
        }
    }
    out
}

/// English unit symbols and decimal point for `Unit::format` output.
pub fn localize_units_in(lang: Lang, text: String) -> String {
    if lang == Lang::Ru {
        return text;
    }
    let mut s = text
        .replace("МТ/с", "MT/s")
        .replace("ГТ/с", "GT/s")
        .replace("Гбит/с", "Gbit/s")
        .replace("Мбит/с", "Mbit/s")
        .replace("Кбит/с", "Kbit/s")
        .replace("бит/с", "bit/s")
        .replace("ГиБ", "GiB")
        .replace("ТиБ", "TiB")
        .replace("МиБ", "MiB")
        .replace("КиБ", "KiB")
        .replace("Б/с", "B/s")
        .replace("/с", "/s")
        .replace(" Б", " B")
        .replace("ГГц", "GHz")
        .replace("МГц", "MHz")
        .replace("Вт·ч", "Wh")
        .replace(" Вт", " W")
        .replace("об/мин", "rpm")
        .replace("такт.", "cycles")
        .replace(" мс", " ms")
        .replace(" нс", " ns");
    if let Some(v) = s.strip_suffix(" мВ") {
        s = format!("{v} mV");
    }
    if let Some(v) = s.strip_suffix(" В") {
        s = format!("{v} V");
    }
    if let Some(v) = s.strip_suffix(" А") {
        s = format!("{v} A");
    }
    s.replace(',', ".")
}

pub fn localize_units(text: String) -> String {
    localize_units_in(current(), text)
}

fn english(ru: &str) -> Option<&'static str> {
    Some(match ru {
        // Pages and navigation
        "Процессы" => "Processes",
        "Производительность" => "Performance",
        "Журнал приложений" => "App history",
        "Автозагрузка приложений" => "Startup apps",
        "Пользователи" => "Users",
        "Сведения" => "Details",
        "Службы" => "Services",
        "Параметры" => "Settings",
        "Снимки процессов" => "Process snapshots",
        // Process table fields
        "Имя" => "Name",
        "Состояние" => "Status",
        "ИД процесса" => "PID",
        "ЦП" => "CPU",
        "Память" => "Memory",
        "Диск" => "Disk",
        "Чтение диска" => "Disk read",
        "Запись диска" => "Disk write",
        "Диск, оп/с" => "Disk, ops/s",
        "Чтение I/O" => "I/O read",
        "Запись I/O" => "I/O write",
        "Рабочий набор" => "Working set",
        "Сеть" => "Network",
        "Имя пользователя" => "User name",
        "ИД сеанса" => "Session ID",
        "Потоки" => "Threads",
        "Дескрипторы" => "Handles",
        "Приоритет" => "Priority",
        "Родительский PID" => "Parent PID",
        "Путь к образу" => "Image path",
        "Описание" => "Description",
        "Издатель" => "Publisher",
        "Время ЦП" => "CPU time",
        "Движок GPU" => "GPU engine",
        "Видеопамять" => "Video memory",
        "Общая память GPU" => "Shared GPU memory",
        "Память GPU, всего" => "Total GPU memory",
        "Частная выделенная память" => "Private commit",
        "Поле" => "Field",
        // Extra process columns
        "Архитектура" => "Architecture",
        "Повышенные права" => "Elevated",
        "Объекты GDI" => "GDI objects",
        "Объекты USER" => "USER objects",
        "Пиковый рабочий набор" => "Peak working set",
        "Частный рабочий набор" => "Private working set",
        "Выделенная память" => "Committed memory",
        "Пик выделенной памяти" => "Peak commit",
        "Ошибки страниц" => "Page faults",
        "Выгружаемый пул" => "Paged pool",
        "Невыгружаемый пул" => "Non-paged pool",
        "Время в ядре" => "Kernel time",
        "Время пользователя" => "User time",
        "Операции чтения" => "Read operations",
        "Операции записи" => "Write operations",
        "Прочие операции ввода-вывода" => "Other I/O operations",
        "Байт при чтении" => "Read bytes",
        "Байт при записи" => "Write bytes",
        "Байт в прочих операциях" => "Other I/O bytes",
        "Базовый приоритет" => "Base priority",
        "Рабочий набор (всего)" => "Working set (total)",
        "Виртуализация UAC" => "UAC virtualization",
        // Field help
        "Самый занятый движок GPU за интервал. Для группы складывается время её процессов на одном движке. В заголовке — самый занятый GPU системы." => {
            "The busiest GPU engine over the interval. For a group, process times on the same engine are added. The header shows the busiest GPU in the system."
        }
        "Адаптер и движок, которому соответствует процент в столбце GPU." => {
            "The adapter and engine behind the percentage in the GPU column."
        }
        "В заголовке — занятая выделенная память всех GPU. В строках — память, которую Windows учитывает за процессами. Один ресурс может учитываться у нескольких процессов, а для части памяти нет показаний по процессам." => {
            "The header shows dedicated memory in use across all GPUs. Rows show memory Windows attributes to processes. One resource can be attributed to several processes, and part of the memory has no per-process readings."
        }
        "Системная ОЗУ, используемая GPU. Показана отдельно от выделенной видеопамяти." => {
            "System RAM used by the GPU, shown separately from dedicated video memory."
        }
        "Выделенная и общая память GPU вместе. Общие поверхности могут учитываться в нескольких процессах." => {
            "Dedicated and shared GPU memory together. Shared surfaces can be attributed to several processes."
        }
        "Частная выделенная память (commit) процесса или группы. Это не размер рабочего набора в ОЗУ." => {
            "Private committed memory of the process or group. This is not the RAM working set size."
        }
        "Использование наиболее занятого движка нейронного процессора, если Windows публикует счётчики." => {
            "Usage of the busiest neural processor engine, when Windows publishes counters."
        }
        "Оперативная память: частный рабочий набор." => {
            "RAM: the private working set."
        }
        "Весь резидентный рабочий набор: частные и разделяемые страницы ОЗУ. Общие страницы могут повторяться в строках." => {
            "The whole resident working set: private and shared RAM pages. Shared pages can repeat across rows."
        }
        "В строках — физические чтения и записи процесса. Процент в заголовке «Диск» — активность самого занятого накопителя." => {
            "Rows show the process's physical disk reads and writes. The percentage in the Disk header is the busiest drive's activity."
        }
        "Логический ввод-вывод процесса, включая кэш и устройства. Это не скорость физического диска." => {
            "Logical process I/O, including cache and devices. This is not physical disk speed."
        }
        "Сетевые передачи процесса по ETW. Заголовок берётся со счётчиков интерфейсов; для строк Windows должна разрешить трассировку." => {
            "Per-process network transfers from ETW. The header comes from interface counters; rows need Windows tracing permission."
        }
        // Settings
        "Общие" => "General",
        "Внешний вид" => "Appearance",
        "Управление окнами" => "Window management",
        "Управление процессами" => "Process management",
        "Обновления TM" => "TM updates",
        "Начальная страница" => "Start page",
        "Скорость обновления" => "Refresh rate",
        "Права администратора" => "Administrator rights",
        "Всегда запускать от имени администратора" => {
            "Always run as administrator"
        }
        "Дополнять датчики GPU из HWiNFO" => "Supplement GPU sensors from HWiNFO",
        "Язык интерфейса" => "Interface language",
        "Автоматически по языку Windows или вручную. Переключение применяется сразу." => {
            "Follow the Windows language automatically or pick manually. Applies immediately."
        }
        "Авто (язык Windows)" => "Auto (Windows language)",
        "Русский" => "Russian",
        "Тема приложения" => "App theme",
        "Масштаб интерфейса" => "Interface zoom",
        "Компактные строки таблиц" => "Compact table rows",
        "Исходное оформление" => "Default appearance",
        "Поверх остальных окон" => "Always on top",
        "Сворачивать после переключения" => "Minimize on switch",
        "Скрывать при сворачивании" => "Hide when minimized",
        "Подтверждать режим эффективности" => {
            "Confirm efficiency mode"
        }
        "Обновление приложения с GitHub" => "App updates from GitHub",
        "Последний рабочий раздел" => "Last work page",
        "Часто · 0,5 с" => "Often · 0.5 s",
        "Обычно · 1 с" => "Normal · 1 s",
        "Редко · 4 с" => "Rarely · 4 s",
        "Пауза" => "Paused",
        "Перезапустить…" => "Restart…",
        "Перезапустить с правами администратора" => {
            "Restart as administrator"
        }
        "Как в системе" => "System",
        "Светлая" => "Light",
        "Тёмная" => "Dark",
        "Сбросить оформление" => "Reset appearance",
        // Performance tabs and common controls
        "Обзор" => "Overview",
        "Характеристики" => "Specifications",
        "Датчики" => "Sensors",
        "SMART" => "SMART",
        "3D-тест" => "3D test",
        "Стресс-тесты ПК" => "PC stress tests",
        "Файл подкачки" => "Page file",
        "Диагностика" => "Diagnosis",
        "Модули" => "Modules",
        "Тесты производительности" => "Performance tests",
        "Сводка по файлам" => "Per-file summary",
        "По процессам" => "By process",
        "Подкачка на диске" => "Disk paging",
        "Разобрать всплеск" => "Analyze spike",
        "Датчики процессора" => "CPU sensors",
        "Датчики видеокарты" => "GPU sensors",
        "Состояние накопителя" => "Drive status",
        "Вид" => "View",
        "Зафиксировать снимок" => "Freeze snapshot",
        "Вернуться к текущим" => "Back to live",
        "Сетка графика" => "Chart grid",
        "Мини-графики устройств" => "Device mini charts",
        "Только графики" => "Charts only",
        "Общая загрузка ЦП" => "Overall CPU",
        "Логические процессоры" => "Logical processors",
        "Узлы NUMA" => "NUMA nodes",
        "Показывать время ядра" => "Show kernel time",
        "Открыть монитор ресурсов" => "Open Resource Manager",
        "Копировать показатели" => "Copy readings",
        "Закрыть" => "Close",
        "Отмена" => "Cancel",
        "Удалить" => "Delete",
        "Сбросить" => "Reset",
        // Memory bench and scenarios
        "Память и кэш" => "Memory and cache",
        "Масштабирование памяти" => "Memory scaling",
        "ЦП: SHA-256" => "CPU: SHA-256",
        "Только скорость" => "Speed only",
        "С проверкой данных" => "With data verification",
        "Расширенная проверка" => "Extended verification",
        "Скорость памяти и кэша" => "Memory and cache speed",
        "Однопоточный" => "Single-threaded",
        "Запустить тест" => "Run test",
        "Запустить снова" => "Run again",
        "Остановить" => "Stop",
        "Копировать результат" => "Copy result",
        // Graphics and stress tests
        "3D-тест системы" => "System 3D test",
        "Быстрый тест" => "Quick test",
        "Нагрузка и VRAM" => "Load and VRAM",
        "Запустить 3D-тест" => "Run 3D test",
        "Остановить 3D-тест" => "Stop 3D test",
        "Запустить нагрузку и проверку VRAM" => "Run load and VRAM check",
        "Копировать отчёт 3D-теста" => "Copy 3D test report",
        "Один тест" => "Single test",
        "Все по очереди" => "All in sequence",
        "Время на тест" => "Time per test",
        "Рабочие потоки ЦП" => "CPU worker threads",
        "Видеокарта" => "Graphics card",
        "Буфер ОЗУ" => "RAM buffer",
        "Запустить серию" => "Run series",
        "Остановить тест" => "Stop test",
        "Остановка…" => "Stopping…",
        "Результаты запуска" => "Run results",
        "Копировать отчёт" => "Copy report",
        // Device details (canonical Russian labels stay internal)
        "Температура" => "Temperature",
        "Потребление процессора" => "CPU power consumption",
        "Мощность пакета" => "Package power",
        "Мощность ядер (RAPL)" => "Cores power (RAPL)",
        "Мощность DRAM (RAPL)" => "DRAM power (RAPL)",
        "Самое горячее ядро" => "Hottest core",
        "Температура пакета" => "Package temperature",
        "Температура кристалла (Tdie)" => "Die temperature (Tdie)",
        "Управляющая температура (Tctl)" => "Control temperature (Tctl)",
        "Частота" => "Frequency",
        "Базовая частота" => "Base frequency",
        "Частоты логических процессоров по данным Windows" => {
            "Logical processor frequencies (Windows)"
        }
        "Аппаратная виртуализация" => "Hardware virtualization",
        "Припарковано логических процессоров" => {
            "Parked logical processors"
        }
        "Сокетов" => "Sockets",
        "Ядер" => "Cores",
        "Логических процессоров" => "Logical processors",
        "Время работы" => "Uptime",
        "Ёмкость" => "Capacity",
        "Установлено" => "Installed",
        "Зарезервировано аппаратно" => "Hardware reserved",
        "Использовано гнёзд" => "Slots used",
        "Форм-фактор" => "Form factor",
        "Скорость" => "Speed",
        "Системный кэш" => "System cache",
        "Доступно" => "Available",
        "Интерфейс" => "Interface",
        "Тип" => "Type",
        "Тип подключения" => "Link type",
        "Режим USB" => "USB mode",
        "Скорость соединения" => "Link speed",
        "Скорость на линию" => "Speed per lane",
        "Максимум устройства" => "Device maximum",
        "SSID" => "SSID",
        "Уровень сигнала" => "Signal level",
        "Топология" => "Topology",
        "Адаптер" => "Adapter",
        "Плата и BIOS" => "Board and BIOS",
        "Процессор" => "Processor",
        // Battery and power states
        "Остаток энергии" => "Remaining energy",
        "Остаток заряда" => "Remaining charge",
        "Ёмкость полной зарядки" => "Full-charge capacity",
        "Проектная ёмкость" => "Design capacity",
        "Ёмкость от проектной" => "Of design capacity",
        "Износ (оценка)" => "Wear (estimate)",
        "Циклы зарядки" => "Charge cycles",
        "Дата выпуска" => "Manufacture date",
        "Производитель" => "Manufacturer",
        "Серийный номер" => "Serial number",
        "Химический состав" => "Chemistry",
        "Внешнее питание" => "External power",
        "Предупреждение" => "Warning",
        "Источник данных" => "Data source",
        "Единицы ёмкости" => "Capacity units",
        "Оставшееся время (оценка)" => "Estimated time remaining",
        "Порог предупреждения · критический" => {
            "Critical alert threshold"
        }
        "Порог предупреждения · низкий" => "Low alert threshold",
        "Резерв заряда контроллера" => "Controller charge reserve",
        "Разряжается" => "Discharging",
        "Заряжается" => "Charging",
        "Полностью заряжена" => "Fully charged",
        "Без зарядки и разряда" => "Not charging or discharging",
        "Подключено" => "Connected",
        "Отключено" => "Disconnected",
        "Неизвестно" => "Unknown",
        "Критический заряд" => "Critical charge",
        "* Есть замеры не для всей группы." => {
            "* Measurements are missing for part of the group."
        }
        "Ctrl+Alt+F9 работает и вне окна TM. Записываются 15 секунд до и после нажатия." => {
            "Ctrl+Alt+F9 also works outside the TM window. It records 15 seconds before and after the press."
        }
        "Ctrl+Shift+F — сценарии диагностики, сохранённые запросы и справочник полей." => {
            "Ctrl+Shift+F: diagnostic scenarios, saved queries and the field reference."
        }
        "Ctrl+Shift+G — сводка по всем экземплярам в текущей выборке." => {
            "Ctrl+Shift+G: summary for all instances in the current selection."
        }
        "I/O — обмен, запрошенный процессом. Он включает кэш, сеть и устройства; физические чтения и записи диска измеряются отдельно." => {
            "I/O is exchange requested by the process. It includes cache, network and devices; physical disk reads and writes are measured separately."
        }
        "Windows выполняет команду…" => "Windows is running the command…",
        "Windows и драйвер не предоставили характеристики этого устройства." => {
            "Windows and the driver did not provide specifications for this device."
        }
        "Windows может сохранить здесь редко используемые изменённые страницы памяти. Занятое место и текущая активность диска измеряются отдельно." => {
            "Windows can store rarely used modified memory pages here. Occupied space and current disk activity are measured separately."
        }
        "Windows не вернула графические показатели для этой строки. Прочерк не означает нулевую нагрузку." => {
            "Windows returned no graphics readings for this row. A dash does not mean zero load."
        }
        "Windows сообщает занятый объём, но не публикует перечень содержимого и распределение занятых байтов по процессам. Выгруженная из рабочего набора страница может ещё оставаться в ОЗУ." => {
            "Windows reports the occupied size but does not publish page contents or how occupied bytes split across processes. A page evicted from the working set can still be present in RAM."
        }
        "has:поле — значение известно, missing:поле — значения нет. has:identity — известно время запуска; state:gpu-partial — частичный замер GPU." => {
            "has:field means a value is known, missing:field means it is absent. has:identity means the start time is known; state:gpu-partial means a partial GPU measurement."
        }
        "pid:, parent: и session: — точное число. name:, path:, user:, publisher: и engine: — часть текста." => {
            "pid:, parent: and session: match an exact number. name:, path:, user:, publisher: and engine: match part of the text."
        }
        "type:app, type:background, type:windows; state:eco и state:readonly." => {
            "type:app, type:background, type:windows; state:eco and state:readonly."
        }
        "Автоматическая ширина" => "Automatic width",
        "Атрибуты ATA" => "ATA attributes",
        "Без суффикса: память — МиБ, поток — МиБ/с, время — секунды, размер операции — байты. Примеры: ram>=1GiB, diskread>2МБ/с, cputime>5min." => {
            "Without a suffix: memory in MiB, throughput in MiB/s, time in seconds, operation size in bytes. Examples: ram>=1GiB, diskread>2MB/s, cputime>5min."
        }
        "Бездействие системы — время, когда логические процессоры свободны. Это не нагрузка приложения." => {
            "System idle time: when logical processors are free. This is not application load."
        }
        "Библиотека запросов" => "Query library",
        "Буфер общий для всех потоков. Лимит — четверть доступной ОЗУ на момент запуска теста." => {
            "One buffer shared by all threads. The limit is one quarter of available RAM at test start."
        }
        "Быстрые фильтры" => "Quick filters",
        "В SMBIOS нет описания слотов памяти." => {
            "SMBIOS contains no description of memory slots."
        }
        "В интервале записи пока нет данных. Проверьте, не приостановлено ли обновление." => {
            "No data in the recording interval yet. Check whether updates are paused."
        }
        "В конец таблицы" => "To the end of the table",
        "В окне вращается сетка текстурированных кубов. Разверните его, чтобы рассмотреть мерцание, полосы или искажения. Esc или закрытие окна остановит тест." => {
            "A grid of textured cubes rotates in the window. Expand it to look for flicker, stripes or texture distortion. Esc or closing the window stops the test."
        }
        "В проводнике" => "In Explorer",
        "В снимке нет процессов с известным временем запуска." => {
            "The snapshot has no processes with a known start time."
        }
        "В состав группы входят только процессы, прошедшие фильтры." => {
            "A group includes only processes that passed the filters."
        }
        "В этом сеансе нет видимых процессов." => {
            "No visible processes in this session."
        }
        "Вернуть автоматические размеры" => "Restore automatic sizes",
        "Весь страничный обмен" => "All paging traffic",
        "Ветка" => "Branch",
        "Видеокарты и ускорители" => "Graphics cards and accelerators",
        "Время под нагрузкой" => "Time under load",
        "Все" => "All",
        "Все величины" => "All quantities",
        "Все диски" => "All disks",
        "Все источники" => "All sources",
        "Все столбцы по содержимому" => "Fit all columns to content",
        "Выберите показатель для графика. Источник указан рядом с замером." => {
            "Pick a metric for the chart. The source is shown next to each reading."
        }
        "Выберите хотя бы один ЦП" => "Select at least one CPU",
        "Выбранная видеокарта больше не присутствует в ответе." => {
            "The selected graphics card is no longer present in the response."
        }
        "Выбранный слот" => "Selected slot",
        "Выбрать столбцы" => "Choose columns",
        "Где зарегистрировано" => "Registered where",
        "ГиБ/с" => "GiB/s",
        "Группа ЦП:" => "CPU group:",
        "Группировать по типу" => "Group by type",
        "Далее" => "Next",
        "Данные о файлах недоступны." => "File data is unavailable.",
        "Диагностика памяти" => "Memory diagnosis",
        "Для выбранного графика нет свежего замера. Можно выбрать другой датчик." => {
            "No fresh reading for the selected chart. Pick another sensor."
        }
        "Для этой команды нельзя однозначно определить приложение по пути." => {
            "The application cannot be identified unambiguously by path for this command."
        }
        "Дождитесь окончания другого теста." => {
            "Wait for the other test to finish."
        }
        "Доля времени каждого ЦП, которую заняло приложение. Прочерк — нет полного замера." => {
            "Share of each CPU's time taken by the app. A dash means no complete measurement."
        }
        "Доля свободного локального бюджета после резерва 512 МиБ. Пул округляется вниз до блоков по 64 МиБ. Физическое размещение определяет Windows." => {
            "Share of the free local budget after the 512 MiB reserve. The pool rounds down to 64 MiB blocks. Windows decides physical placement."
        }
        "Ждём ответа накопителя. Если диск или контроллер не передаёт SMART, замера не будет." => {
            "Waiting for the drive to respond. If the disk or controller provides no SMART data, there will be no reading."
        }
        "Живые данные сборщика. Предупреждение появляется после 10 секунд непрерывного дефицита." => {
            "Live collector data. A warning appears after 10 seconds of continuous shortage."
        }
        "Журнал подкачки" => "Paging log",
        "Загрузка потоков, работавших или ожидавших в конце замера, по убыванию." => {
            "Load of threads that were running or waiting at the end of the measurement, descending."
        }
        "Задержка, нс" => "Latency, ns",
        "Записать эпизод" => "Record episode",
        "Записываются 15 секунд до и после нажатия. Системное сочетание Ctrl+Alt+F9 недоступно; используйте кнопку." => {
            "Records 15 seconds before and after the press. The system shortcut Ctrl+Alt+F9 is unavailable; use the button."
        }
        "Запись эпизода…" => "Recording episode…",
        "Запуск этой пакетной задачи меняется в параметрах Windows." => {
            "This scheduled task's launch is changed in Windows settings."
        }
        "Измерена только часть файлов; общий обмен неизвестен." => {
            "Only part of the files was measured; total paging traffic is unknown."
        }
        "Измеряем загрузку потоков…" => "Measuring thread load…",
        "Интенсивная" => "Intensive",
        "Исходного процесса больше нет в текущем снимке." => {
            "The original process is no longer in the current snapshot."
        }
        "К процессу" => "To process",
        "Каждый экземпляр учтён один раз. Сумма известных показаний строк не равна общесистемному счётчику при совместном использовании ресурсов." => {
            "Each instance is counted once. The sum of known row readings differs from the system counter when resources are shared."
        }
        "Как понять, что памяти не хватает?" => {
            "How to tell memory is running low?"
        }
        "Клавиатура" => "Keyboard",
        "Команды" => "Commands",
        "Копирование" => "Copy",
        "Копировать" => "Copy",
        "Копировать CSV" => "Copy CSV",
        "Копировать TSV" => "Copy TSV",
        "Копировать значения (TSV)" => "Copy values (TSV)",
        "Копировать команду" => "Copy command",
        "Копировать регистрацию" => "Copy registration",
        "Копировать сведения" => "Copy details",
        "Копировать сводку" => "Copy summary",
        "Копировать таблицу с заголовками" => {
            "Copy table with headers"
        }
        "Короткий всплеск ввода страниц при запуске программы обычен: Windows загружает её код. Сам по себе большой файл подкачки не говорит о нехватке ОЗУ." => {
            "A short page-in burst at program startup is normal: Windows loads its code. A large page file alone does not prove a RAM shortage."
        }
        "Куда ушла память?" => "Where did the memory go?",
        "Логические ЦП" => "Logical CPUs",
        "Модули памяти" => "Memory modules",
        "Модуль" => "Module",
        "На границе столбца: ← / → меняют ширину; двойной щелчок подбирает её по содержимому." => {
            "At a column border: arrows resize; double-click fits the width to content."
        }
        "Набор каналов зависит от платы и драйвера. Вход 12 В показывается только по датчику разъёма." => {
            "The channel set depends on the board and driver. The 12 V input is shown only from a connector sensor."
        }
        "Наборы столбцов" => "Column sets",
        "Нагрузка" => "Load",
        "Нажмите на состояние в строке, чтобы изменить запуск при входе. Выберите имя для сведений и работающих процессов." => {
            "Click a row status to change sign-in launch. Pick a name for details and running processes."
        }
        "Назад" => "Back",
        "Названия типовые. Единицы RAW зависят от производителя; нормализованное значение не является процентом здоровья." => {
            "Names are typical. RAW units depend on the manufacturer; a normalized value is not a health percentage."
        }
        "Наибольший обмен" => "Largest paging traffic",
        "Нет данных о трафике файлов подкачки." => {
            "No page-file traffic data."
        }
        "Нет датчиков по выбранным условиям." => {
            "No sensors match the selected filters."
        }
        "Нет доступных каналов для графика." => {
            "No channels available for the chart."
        }
        "Нет доступных потоков." => "No threads available.",
        "Нет подтверждённых совпадений по пути приложения." => {
            "No confirmed matches for the application path."
        }
        "Нет подходящих групп" => "No suitable groups",
        "Нет показаний за интервал: нужен второй замер и доступные системные счётчики." => {
            "No readings for the interval: a second sample and available system counters are required."
        }
        "Нет показаний температуры накопителя." => {
            "No drive temperature readings."
        }
        "Нет рядов для графика" => "No series for the chart",
        "Ничего не найдено" => "Nothing found",
        "Нужны два снимка процессов. Для полного сравнения оставьте сбор включённым на пять минут." => {
            "Two process snapshots are required. Keep capture on for five minutes for a full comparison."
        }
        "Обновить запрос" => "Refresh query",
        "Общий обмен включает отображённые файлы, EXE и DLL. Это не скорость одного pagefile.sys." => {
            "Total paging includes mapped files, EXE and DLL images. It is not the speed of a single pagefile.sys."
        }
        "Один поток хеширует данные в памяти: 5 замеров по 32 МиБ после прогрева. Результат — медиана в МиБ/с." => {
            "One thread hashes data in memory: 5 measurements of 32 MiB after warm-up. The result is the median in MiB/s."
        }
        "Ожидание интервала трассировки." => {
            "Waiting for the tracing interval."
        }
        "Ожидание первого замера." => "Waiting for the first reading.",
        "Описание не задано." => "No description set.",
        "Опрос датчиков…" => "Polling sensors…",
        "Оставить только имя и этот столбец" => {
            "Keep only the name and this column"
        }
        "Открыть службы" => "Open Services",
        "Отменить изменение" => "Undo change",
        "Отсутствие журнала не означает, что диск исправен или неисправен." => {
            "A missing log does not mean the disk is healthy or faulty."
        }
        "Очистить запрос" => "Clear query",
        "Очистить поиск" => "Clear search",
        "Параметры Windows" => "Windows settings",
        "Перейти к подробностям" => "Open details",
        "Переносная копия: автоматическая установка доступна в установленном TM." => {
            "Portable copy: automatic installation is available in the installed TM."
        }
        "По возрастанию" => "Ascending",
        "По содержимому" => "By content",
        "Повторить" => "Retry",
        "Повторить сохранение" => "Retry saving",
        "Подсветка нагрузки" => "Load highlighting",
        "Подтверждено Windows" => "Confirmed by Windows",
        "Поиск в процессах и подробностях" => {
            "Search processes and details"
        }
        "Показана маска основной группы. Применение закрепит поток в одной выбранной группе." => {
            "The main group's mask is shown. Applying pins the thread to one selected group."
        }
        "Показаны данные выбранного устройства. Источник указан рядом со значением." => {
            "Showing data for the selected device. The source sits next to each value."
        }
        "Показаны только те каналы, для которых получен замер процессора." => {
            "Only channels with a processor reading are shown."
        }
        "Показать все службы" => "Show all services",
        "Показать выбранный процесс и всех его потомков в «Сведениях»" => {
            "Show the selected process and all descendants in Details"
        }
        "Показать копию" => "Show copy",
        "Показать сам ярлык" => "Show the shortcut itself",
        "Показывать сцену в отдельном окне" => {
            "Show the scene in a separate window"
        }
        "Пороги: cpu>5 и gpu<80 — проценты; ram>512 — МиБ; disk>1 и net>1 — МиБ/с. Нет замера — нет совпадения." => {
            "Thresholds: cpu>5 and gpu<80 are percentages; ram>512 is MiB; disk>1 and net>1 are MiB/s. No reading means no match."
        }
        "Последние 60 с · выберите пик на графике" => {
            "Last 60 s · pick a peak on the chart"
        }
        "Последний" => "Last",
        "Потоки ЦП" => "CPU threads",
        "Потоки приложения" => "App threads",
        "Потребление памяти не изменилось." => {
            "Memory consumption did not change."
        }
        "Предыдущий" => "Previous",
        "Приложение" => "Application",
        "Применить" => "Apply",
        "Проверить hotspot" => "Check hotspot",
        "Проверить сейчас" => "Check now",
        "Проверяйте вместе доступную ОЗУ, запас до лимита и длительное чтение из файла подкачки. Если доступной памяти мало и чтение совпадает с задержками диска, приложения могут ждать возврата страниц." => {
            "Check available RAM, headroom to the limit and sustained page-file reads together. If free memory is low and reads coincide with disk latency, apps may wait for pages to return."
        }
        "Пул VRAM" => "VRAM pool",
        "Разделители столбцов" => "Column separators",
        "Расположение файла" => "File location",
        "Режим контроллера" => "Controller mode",
        "Режим по SMBIOS" => "Mode from SMBIOS",
        "Резервные копии" => "Backups",
        "Ресурсы приложения" => "App resources",
        "Ресурсы…" => "Resources…",
        "Сбросить фильтры" => "Reset filters",
        "Свежих показаний контроллера нет. Настроенный режим выбранного модуля указан выше по данным SMBIOS." => {
            "No fresh controller readings. The selected module's configured mode is shown above from SMBIOS data."
        }
        "Свободный слот" => "Free slot",
        "Сводка выборки" => "Selection summary",
        "Свойства файла" => "File properties",
        "Сдвинуть влево" => "Move left",
        "Сдвинуть вправо" => "Move right",
        "Скопировано" => "Copied",
        "Скрыть столбец" => "Hide column",
        "Следующий" => "Next",
        "Слова сочетаются через пробел. Кавычки сохраняют фразу, минус исключает совпадение." => {
            "Words combine with spaces. Quotes keep a phrase; a minus excludes a match."
        }
        "Снять задачу…" => "End task…",
        "Снять фильтры" => "Clear filters",
        "Совпадений нет." => "No matches.",
        "Состояние установлено политикой Windows." => {
            "Status is set by Windows policy."
        }
        "Сохранить запрос" => "Save query",
        "Справка" => "Help",
        "Сразу после имени" => "Right after the name",
        "Статус предупреждений неизвестен" => {
            "Warning status unknown"
        }
        "Столбцы не найдены." => "No columns found.",
        "Сцена в 4K нагружает ЦП и GPU. Параллельно GPU записывает и сверяет данные во всём выделенном пуле видеопамяти." => {
            "The 4K scene loads the CPU and GPU. In parallel the GPU writes and verifies data across the whole dedicated VRAM pool."
        }
        "Температуры накопителя" => "Drive temperatures",
        "Только закладки" => "Bookmarks only",
        "Только мои записи" => "My entries only",
        "Только с замерами" => "With readings only",
        "Только файл подкачки" => "Page file only",
        "Убрать запись…" => "Remove entry…",
        "Удерживать выбранный процесс в поле зрения" => {
            "Keep the selected process in view"
        }
        "Указан инициатор операции. System может записывать страницы других процессов." => {
            "The operation initiator is shown. System can write out other processes' pages."
        }
        "Умеренная" => "Moderate",
        "Установить и закрыть TM" => "Install and close TM",
        "Устройство не сообщает критических предупреждений" => {
            "The device reports no critical warnings"
        }
        "Файл подкачки занят, но за последний интервал обращений к нему не было." => {
            "The page file is in use, but it saw no accesses in the last interval."
        }
        "Характеристики видеокарты" => "Graphics card specifications",
        "Характеристики процессора" => "Processor specifications",
        "Частоты сообщает SMU для всего контроллера. Прочерк означает, что свежего показания нет." => {
            "SMU reports frequencies for the whole controller. A dash means no fresh reading."
        }
        "Часть событий потеряна." => "Some events were lost.",
        "Чередовать фон строк" => "Alternate row shading",
        "Числа: >, <, >=, <=, =, !=. Диапазон с обеими границами: threads:4..32. Альтернативы разделяйте |, фразы заключайте в кавычки." => {
            "Numbers: >, <, >=, <=, =, !=. A two-sided range looks like threads:4..32. Separate alternatives with | and quote phrases."
        }
        "Читаем описание службы…" => "Reading the service description…",
        "Чтение, запись и операции диска" => {
            "Disk reads, writes and operations"
        }
        "Что хранится в файле подкачки?" => {
            "What does the page file store?"
        }
        "Штатные частоты и расчётная производительность отличаются от показаний датчиков. «Не определено» означает, что для этой видеокарты нет подтверждённых данных." => {
            "Nominal frequencies and rated performance differ from sensor readings. Undefined means no confirmed data exists for this graphics card."
        }
        "Эпизод «Компьютер тормозит»" => "Episode \"Computer is slow\"",
        "Эпизод сохраняется автоматически в %LOCALAPPDATA%\\TM-TaskManager\\Episodes. В окне остаются последние восемь записей." => {
            "The episode is saved automatically to %LOCALAPPDATA%\\TM-TaskManager\\Episodes. The window keeps the last eight entries."
        }
        "Это значения на момент последнего общего опроса." => {
            "These are values from the last general poll."
        }
        "Это страницы памяти, а не папка с файлами. Здесь могут быть изменённые частные данные приложений и выгружаемые данные ядра. Чистые страницы EXE, DLL и отображённых файлов обычно можно прочитать из исходного файла." => {
            "These are memory pages, not a folder of files. Modified private app data and evicted kernel data can live here. Clean EXE, DLL and mapped-file pages usually read back from their source file."
        }
        "Этого экземпляра процесса больше нет в списке." => {
            "This process instance is no longer in the list."
        }
        "−15 с до отметки / +15 с после. Выберите точку для просмотра остальных показателей." => {
            "−15 s before the mark / +15 s after. Pick a point to view the other metrics."
        }
        "Температура GPU" => "GPU temperature",
        "Температура VRAM" => "VRAM temperature",
        "Температура платы" => "Board temperature",
        "Температура цепей питания" => "Power delivery temperature",
        "Напряжение ядра" => "Core voltage",
        "Мощность платы" => "Board power",
        "Температура жидкости" => "Liquid temperature",
        "Напряжение разъёма питания" => "Connector voltage",
        "Hotspot GPU" => "GPU hotspot",
        "Напряжение ядра GPU" => "GPU core voltage",
        "Драйвер NVIDIA" => "NVIDIA driver",
        "Драйвер AMD" => "AMD driver",
        "Драйвер" => "Driver",
        "Критические предупреждения" => "Critical warnings",
        "Ядра GPU" => "GPU cores",
        "Кристалл" => "Die",
        "Кэш" => "Cache",
        "Интерфейсы" => "Interfaces",
        "Технологии" => "Technologies",
        "Штатные частоты" => "Nominal frequencies",
        "Пропускная способность по паспорту" => "Rated throughput",
        "Текущие частоты" => "Current frequencies",
        "Нет данных" => "No data",
        "Нет данных от Windows или драйвера." => {
            "No data from Windows or the driver."
        }
        "Копировать характеристики" => "Copy specifications",
        "Выделено" => "Committed",
        "Использование лимита" => "Limit usage",
        "Запас до лимита" => "Headroom to limit",
        "Пик выделения" => "Peak commit",
        "Размер страницы" => "Page size",
        "Размер файла" => "File size",
        "Занято" => "Used",
        "Занято страниц" => "Pages used",
        "Свободно в файле" => "Free in file",
        "Пик использования" => "Peak usage",
        "Заполнение" => "Fill",
        "Размещение" => "Placement",
        "Настройка размера" => "Size policy",
        "Чтение из подкачки" => "Paging reads",
        "Запись в подкачку" => "Paging writes",
        "Запросы чтения / записи" => "Read / write requests",
        "Средний запрос" => "Average request",
        "Имя исполняемого файла или приложения. Для группы показывается общее имя её процессов." => {
            "Executable or application name. A group shows the common name of its processes."
        }
        "Режим эффективности и состояние запуска процесса по данным Windows." => {
            "Efficiency mode and launch state of the process, as reported by Windows."
        }
        "Идентификатор процесса в Windows. Вместе со временем создания он отличает экземпляры с одинаковым PID после перезапуска." => {
            "Windows process ID. Together with creation time it distinguishes instances that reuse a PID after a restart."
        }
        "Загрузка ЦП процессом за интервал в процентах от всех логических процессоров. 100% означает полную загрузку всех ядер." => {
            "Process CPU load over the interval as a percentage of all logical processors. 100% means every core fully busy."
        }
        "Учётная запись Windows, от имени которой работает процесс." => {
            "The Windows account the process runs as."
        }
        "Номер сеанса Windows, в котором работает процесс." => {
            "The Windows session number the process runs in."
        }
        "Число потоков процесса на момент замера." => {
            "Process thread count at measurement time."
        }
        "Число открытых дескрипторов процесса: файлов, ключей реестра, объектов синхронизации и других объектов ядра." => {
            "Open process handles: files, registry keys, synchronization objects and other kernel objects."
        }
        "Приоритет планирования процесса, заданный Windows приложению." => {
            "Scheduling priority Windows assigned to the application."
        }
        "PID родительского процесса, запустившего этот процесс." => {
            "PID of the parent process that launched this one."
        }
        "Полный путь к исполняемому файлу процесса, если Windows предоставила его для текущего уровня прав." => {
            "Full path to the process executable, when Windows exposes it at the current privilege level."
        }
        "Описание из сведений о файле приложения, если оно записано производителем." => {
            "Description from the application file properties, when the vendor recorded one."
        }
        "Подпись издателя из сведений о файле приложения, если она доступна." => {
            "Publisher signature from the application file properties, when available."
        }
        "Общее процессорное время процесса с момента его запуска." => {
            "Total CPU time of the process since it started."
        }
        "Остановить на текущем снимке графики и значения. Новые замеры продолжат собираться в фоне." => {
            "Freeze charts and values on the current snapshot. New samples keep collecting in the background."
        }
        "Показывать координатную сетку на графиках производительности." => {
            "Show the coordinate grid on performance charts."
        }
        "Показывать мини-графики устройств в списке слева." => {
            "Show device mini charts in the list on the left."
        }
        "Скрыть карточки устройств и оставить только графики выбранного устройства." => {
            "Hide device cards and keep only the selected device's charts."
        }
        "Показывать суммарную загрузку всех логических процессоров." => {
            "Show total load across all logical processors."
        }
        "Показывать загрузку по каждому логическому процессору отдельно." => {
            "Show load per logical processor."
        }
        "Группировать логические процессоры по узлам NUMA." => {
            "Group logical processors by NUMA node."
        }
        "Время ядра в общей загрузке ЦП: работа ядра и драйверов." => {
            "Kernel time inside overall CPU load: kernel and driver work."
        }
        "Источник: диспетчер памяти Windows" => {
            "Source: Windows memory manager"
        }
        "Источник: Windows · активные файлы подкачки" => {
            "Source: Windows · active page files"
        }
        "Источник: сведения оборудования и драйвера" => {
            "Source: hardware and driver data"
        }
        "Источник: системные счётчики производительности" => {
            "Source: system performance counters"
        }
        "Источник: контроллер батареи или сводка Windows" => {
            "Source: battery controller or Windows summary"
        }
        "Источник: контроллер батареи" => "Source: battery controller",
        "Источник: ёмкость полной зарядки и проектная ёмкость контроллера" => {
            "Source: full-charge and design capacity from the controller"
        }
        "Доля оставшейся энергии от ёмкости при полной зарядке. Изношенная батарея тоже может показывать 100 %." => {
            "Share of remaining energy versus full-charge capacity. A worn battery can also show 100%."
        }
        "Отрицательное значение показывает, сколько ватт ноутбук получает от батареи. Положительное — сколько поступает в батарею. Потребление из розетки может отличаться." => {
            "A negative value shows how many watts the laptop draws from the battery. Positive means charging. Wall power draw can differ."
        }
        "Напряжение на клеммах аккумулятора. Оно может меняться при подключении питания и под нагрузкой." => {
            "Voltage at the battery terminals. It can change with external power connected and under load."
        }
        "Сколько энергии аккумулятор способен накопить сейчас по сравнению с паспортной ёмкостью нового. Например, 80 % означает, что при полном заряде доступно около четырёх пятых исходного запаса энергии." => {
            "How much energy the battery can hold now versus its design capacity when new. For example, 80% means about four fifths of the original energy store at full charge."
        }
        "Сколько аккумулятор способен накопить при полном заряде сейчас. Текущий запас энергии зависит также от уровня заряда." => {
            "How much the battery can hold at full charge now. Current remaining energy also depends on charge level."
        }
        "На сколько процентов ёмкость полной зарядки ниже проектной. Оценка зависит от калибровки контроллера и может измениться." => {
            "By what percentage full-charge capacity is below design capacity. The estimate depends on controller calibration and can change."
        }
        "Дата производства самого аккумулятора, если производитель записал её в контроллер и драйвер передал её Windows." => {
            "Manufacture date of the battery pack, when the vendor recorded it in the controller and the driver passed it to Windows."
        }
        "Оперативная память, которая сейчас не доступна для немедленной выдачи. Здесь и приложения, и ядро, и драйверы; сумма строк процессов обычно меньше." => {
            "RAM not currently available for immediate allocation. It includes apps, the kernel and drivers; process rows usually sum to less."
        }
        "Полоса показывает, как Windows распределила доступную ей физическую память. Наведите на отдельную часть, чтобы узнать её назначение. Аппаратный резерв в полосу не входит." => {
            "The bar shows how Windows distributed its physical memory. Hover a segment for its purpose. Hardware-reserved memory is not part of the bar."
        }
        "Объём физической памяти, который Windows может сразу предоставить программам: свободные, обнулённые и ожидающие страницы." => {
            "Physical memory Windows can hand to programs right away: free, zeroed and standby pages."
        }
        "Ожидающие и изменённые страницы. Первые можно сразу переиспользовать; вторые сначала нужно записать. Кэш частично входит в «Доступно»: эти числа не складывают." => {
            "Standby and modified pages. Standby pages can be reused at once; modified pages must be written out first. Cache partly counts toward Available, so do not add these numbers."
        }
        "Текущий commit и его предел. Windows гарантировала программам и ядру место для этих данных в ОЗУ или файлах подкачки; не весь объём уже занят на диске." => {
            "Current commit and its limit. Windows guaranteed programs and the kernel space for this data in RAM or page files; not all of it is on disk yet."
        }
        "Системная память, используемая Windows для кэширования. Помогает при повторном чтении файлов и может уменьшаться по мере роста спроса на ОЗУ." => {
            "System memory Windows uses for caching. It helps repeated file reads and can shrink as RAM demand grows."
        }
        "Память, которую ядро и драйверы выделили для своих данных. При необходимости её страницы можно убрать из ОЗУ. Это не объём, уже записанный на диск." => {
            "Memory the kernel and drivers allocated for their data. Its pages can be evicted from RAM when needed. This is not bytes already written to disk."
        }
        "Данные ядра и драйверов, которые должны оставаться в физической памяти. Рост пула может объяснять, почему свободной ОЗУ меньше при той же нагрузке приложений." => {
            "Kernel and driver data that must stay in physical memory. Pool growth can explain less free RAM at the same app load."
        }
        "Суммарная ёмкость физически установленных модулей по данным прошивки, до аппаратного резерва." => {
            "Total capacity of physically installed modules from firmware data, before hardware reservation."
        }
        "Разница между установленной ОЗУ и физической памятью, доступной Windows. Часть могут занимать прошивка и встроенная графика. Динамическая общая память GPU в этот расчёт не входит." => {
            "Difference between installed RAM and physical memory available to Windows. Firmware and integrated graphics can hold part of it. Dynamic shared GPU memory is excluded."
        }
        "Настроенная скорость передачи данных модулей ОЗУ, в миллионах передач в секунду. Это не частота ядра и не измеренная пропускная способность приложения." => {
            "Configured data transfer rate of RAM modules, in millions of transfers per second. Not core frequency and not measured app throughput."
        }
        "Сколько описанных прошивкой позиций памяти занято модулями. На устройствах с распаянной памятью это не обязательно сменные разъёмы." => {
            "How many firmware-described memory slots hold modules. On soldered-memory devices these are not necessarily replaceable sockets."
        }
        "Исполнение модулей: DIMM обычно применяется в настольных ПК, SO-DIMM — в компактных системах. По нему нельзя определить поколение DDR." => {
            "Module form factor: DIMM is typical for desktops, SO-DIMM for compact systems. It does not identify the DDR generation."
        }
        "Часть доступной ОС физической памяти, занятая сейчас, за вычетом отдельно показанных изменённых страниц." => {
            "Part of OS-available physical memory currently in use, excluding separately shown modified pages."
        }
        "Страницы с изменениями, которые ещё надо записать в файл подкачки или исходный файл, прежде чем память можно будет переиспользовать." => {
            "Pages with changes that still must be written to the page file or source file before reuse."
        }
        "Кэш ранее использованных страниц: их можно быстро вернуть прежнему владельцу или немедленно отдать другой задаче." => {
            "Cache of previously used pages: quickly returnable to their owner or given to another task at once."
        }
        "Свободные и уже обнулённые страницы ОЗУ. Доступной памяти обычно больше: Windows может использовать и список ожидания." => {
            "Free and already zeroed RAM pages. Available memory is usually larger: Windows can also use the standby list."
        }
        "Сколько места на томе сейчас выделено под этот файл. При автоматическом управлении размер может меняться." => {
            "Space this file currently occupies on the volume. With automatic management the size can change."
        }
        "Сколько места Windows учитывает как занятое в файле подкачки. Ненулевой объём не означает, что прямо сейчас идёт обмен с диском." => {
            "Space Windows counts as used in the page file. A nonzero value does not mean disk paging is happening right now."
        }
        "Текущий размер файла минус занятый объём. Это свободное место внутри файла, а не свободное место тома." => {
            "File size minus occupied space. This is free space inside the file, not free volume space."
        }
        "Самая высокая занятость этого файла с начала его работы. Пики разных файлов могут приходиться на разное время, поэтому не складываются." => {
            "Highest occupancy of this file since it started. Peaks of different files occur at different times, so they do not add up."
        }
        "Занятый объём этого файла в процентах от его текущего размера. Высокий процент сам по себе не означает интенсивную работу диска." => {
            "Occupied size of this file as a percentage of its current size. A high percentage alone does not mean heavy disk work."
        }
        "Политика размера, записанная в настройках Windows. После изменения настроек фактический размер активного файла может отличаться до перезагрузки." => {
            "Size policy recorded in Windows settings. After a settings change, the active file's real size can differ until reboot."
        }
        "Физические диски, на которых расположен том с данным файлом. Том может занимать более одного диска." => {
            "Physical disks holding the volume with this file. A volume can span several disks."
        }
        "Сколько дополнительной фиксированной памяти Windows может гарантировать при текущем лимите. Это не свободная оперативная память." => {
            "How much more committed memory Windows can guarantee under the current limit. This is not free RAM."
        }
        "Доля системного лимита, которую уже гарантировали программам и ядру. У предела Windows может отказать в новом выделении памяти, даже если в ОЗУ ещё есть свободные страницы." => {
            "Share of the system limit already guaranteed to programs and the kernel. At the limit Windows can refuse new allocations even with free RAM pages left."
        }
        "Сколько базовых страниц памяти занимает место в этом файле по данным Windows. Счётчик не содержит списка приложений или содержимого этих страниц." => {
            "How many base memory pages this file holds, per Windows. The counter carries no app list or page contents."
        }
        "Наибольшая общесистемная фиксация памяти с загрузки Windows. Помогает сравнить текущий спрос с уже наблюдавшимся максимумом." => {
            "Largest system-wide memory commit since Windows boot. Helps compare current demand with the observed maximum."
        }
        "Размер базовой страницы памяти, используемый Windows. Из числа страниц и этого размера рассчитаны байты." => {
            "Base memory page size used by Windows. Byte counts derive from page counts times this size."
        }
        "Сколько операций с этим файлом завершилось за секунду. Одним запросом Windows может передать несколько страниц." => {
            "Operations completed for this file per second. One Windows request can transfer several pages."
        }
        "Переданные за интервал байты, делённые на число завершённых операций чтения и записи. При отсутствии операций у среднего нет значения." => {
            "Bytes transferred in the interval divided by completed read and write operations. With no operations there is no average."
        }
        "Объём завершённых дисковых операций за интервал только для объектов, чьи полные имена совпали с активным файлом подкачки. Штриховая линия обозначает запись." => {
            "Completed disk operations in the interval, only for objects whose full names matched an active page file. The dashed line marks writes."
        }
        "Системный страничный обмен: число страниц в секунду, умноженное на размер страницы. Сюда может входить чтение образов и отображённых файлов. Это не скорость конкретного pagefile.sys." => {
            "System paging: pages per second times page size. Reading images and mapped files can count here. This is not one pagefile.sys speed."
        }
        "Средняя задержка одной операции чтения или записи за интервал. Учитывает ожидание обслуживания, а не только скорость носителя." => {
            "Mean latency of one read or write operation in the interval. It includes service wait, not just media speed."
        }
        "Доля интервала, в течение которого диск не простаивал. Даже мелкие запросы могут занимать диск на 100 % при небольшой скорости в МБ/с." => {
            "Share of the interval when the disk was not idle. Even small requests can pin a disk at 100% with low MB/s."
        }
        "Фактически переданные байты диска за секунду. Это текущая нагрузка, а не номинальная скорость интерфейса." => {
            "Bytes the disk actually transferred per second. Current load, not interface nominal speed."
        }
        "Тип носителя или класс накопителя. Строка «Интерфейс» отдельно описывает, как этот накопитель подключён." => {
            "Media type or drive class. The separate Interface row describes how the drive connects."
        }
        "Шина, через которую Windows видит этот диск. Внешний корпус USB может скрывать внутренний SATA или NVMe." => {
            "Bus through which Windows sees this disk. A USB enclosure can hide an internal SATA or NVMe drive."
        }
        "Полный размер носителя, включая разделы и неразмеченное пространство. Это не остаток места на томе." => {
            "Full media size including partitions and unallocated space. Not the remaining volume space."
        }
        "На этом физическом диске расположен том с текущей установкой Windows." => {
            "The volume with the current Windows installation sits on this physical disk."
        }
        "Показывает, находится ли на диске хотя бы один активный файл подкачки. Наличие файла и поток обращений к нему — разные вещи." => {
            "Whether at least one active page file sits on this disk. File presence and access flow are different things."
        }
        "Согласованные поколение PCI Express и число активных линий. Режим может снижаться в простое и отличаться от максимума устройства." => {
            "Negotiated PCI Express generation and active lane count. The link can drop in idle and differ from the device maximum."
        }
        "Число передач в секунду по одной линии PCIe. Итоговая полезная скорость зависит от числа линий и накладных расходов протокола." => {
            "Transfers per second on a single PCIe lane. Effective throughput depends on lane count and protocol overhead."
        }
        "Наибольшие поколение и ширина PCIe, опубликованные устройством; слот или режим энергосбережения могут ограничивать текущее подключение." => {
            "Highest PCIe generation and width the device publishes; slot limits or power-saving modes can cap the current link."
        }
        "Номинальный режим установленного соединения, а не измеренная скорость копирования. На результат влияют оба конца соединения." => {
            "Nominal mode of the established link, not measured copy speed. Both link ends affect the result."
        }
        "Источник: параметры управления памятью Windows" => {
            "Source: Windows memory management settings"
        }
        "Источник: Windows · экстенты тома" => {
            "Source: Windows · volume extents"
        }
        "Источник: ETW · завершения дисковых операций" => {
            "Source: ETW · disk operation completions"
        }
        "Источник: ETW · байты и операции одного файла" => {
            "Source: ETW · bytes and operations of one file"
        }
        "Источник: ETW · DiskIo + FileIo" => "Source: ETW · DiskIo + FileIo",
        "Источник: PDH · Memory / Pages Input, Output" => {
            "Source: PDH · Memory / Pages Input, Output"
        }
        "Текущая суммарная мощность пакетов процессоров по датчикам TM, в ваттах. Для нескольких сокетов значения складываются. Это не расход всей системы из розетки; отдельные домены (ядра, DRAM) сюда не добавляются." => {
            "Current total processor package power from TM sensors, in watts. Multiple sockets are summed. This is not whole-system wall power; separate domains (cores, DRAM) are not added."
        }
        "Наибольшая из доступных температур пакетов или Tdie/Tctl-Tdie. Отдельные кристаллы и источник каждого замера показаны на вкладке «Датчики»." => {
            "Highest available package or Tdie/Tctl-Tdie temperature. Individual dies and each reading's source are on the Sensors tab."
        }
        "Температура накопителя по данным устройства. Она может совпадать с одним из датчиков. Если диск не сообщает общее значение, TM не вычисляет его из остальных." => {
            "Drive temperature from the device. It can match one of the sensors. When no overall value is reported, TM does not compute one from the rest."
        }
        "Текущая температура отдельного канала. Номер задаёт накопитель или его драйвер; сам номер не указывает, где установлен датчик." => {
            "Current temperature of a single channel. The drive or its driver assigns the number; it does not locate the sensor."
        }
        "Последняя температура, которую сообщил датчик этого устройства. Порог аварийного отключения здесь не показывается." => {
            "Latest temperature reported by this device's sensor. The emergency shutdown threshold is not shown here."
        }
        "Температура зоны, определённой прошивкой. Название зоны само по себе не определяет, датчик это процессора, платы или корпуса." => {
            "Temperature of a firmware-defined zone. The zone name alone does not say whether it is a CPU, board or chassis sensor."
        }
        "Доля времени работы за интервал. Для ЦП показана общая нагрузка, для ускорителя — загрузка самого занятого движка." => {
            "Share of busy time in the interval. For the CPU this is overall load; for accelerators, the busiest engine."
        }
        "Часть загрузки процессора, приходящаяся на выполнение кода ядра и драйверов. Входит в общую загрузку." => {
            "Part of CPU load spent running kernel and driver code. Included in total load."
        }
        "Windows временно оставила часть логических процессоров без обычных задач для экономии энергии. При росте нагрузки она может снова задействовать их." => {
            "Windows temporarily parked some logical processors to save energy. Under rising load it can bring them back."
        }
        "Минимальная и максимальная частоты среди логических процессоров в этом снимке. Если они равны, показано одно число. На некоторых ПК Windows возвращает номинальную частоту, даже когда ядра ускоряются." => {
            "Minimum and maximum frequencies among logical processors in this snapshot. Equal values show one number. On some PCs Windows returns the nominal frequency even while cores boost."
        }
        "Для этого снимка Windows не сообщила загрузку отдельных движков. На графике показана общая загрузка видеокарты по измерению драйвера." => {
            "Windows reported no per-engine load for this snapshot. The chart shows overall GPU load from the driver measurement."
        }
        "Базовая частота — ориентир процессора, текущая зависит от нагрузки, энергопитания и ускорения отдельных ядер." => {
            "Base frequency is the processor reference point; current frequency depends on load, power and per-core boost."
        }
        "Сокет — физический процессор, ядро выполняет инструкции, а логический процессор — единица, на которую Windows назначает поток." => {
            "A socket is a physical processor, a core executes instructions, and a logical processor is the unit Windows schedules threads on."
        }
        "Показана сумма всех кэшей этого уровня, включая кэш инструкций. В тесте памяти L1D означает только кэш данных одного ядра; размер тестового буфера указан отдельно." => {
            "Sum of all caches at this level, including instruction cache. In the memory test L1D means one core's data cache only; test buffer size is listed separately."
        }
        "Поддержка виртуализации процессором, включённая в прошивке. Это не признак того, что сейчас запущена виртуальная машина." => {
            "Processor virtualization support enabled in firmware. This does not mean a virtual machine is running now."
        }
        "Процессы содержат программы, потоки выполняют их код, дескрипторы дают доступ к объектам Windows, например файлам и событиям." => {
            "Processes hold programs, threads execute their code, and handles grant access to Windows objects such as files and events."
        }
        "Время с загрузки ядра Windows. После быстрого запуска оно может не сбрасываться, в отличие от полной перезагрузки." => {
            "Time since the Windows kernel booted. Fast Startup can keep it across shutdowns, unlike a full restart."
        }
        "Отдельный ресурс памяти графического адаптера. Объём устройства и текущая занятость — разные показатели." => {
            "A separate memory resource of the graphics adapter. Device capacity and current occupancy are different numbers."
        }
        "Системная ОЗУ, которой при необходимости может пользоваться GPU. Доступный максимум не означает, что вся эта память уже занята или изъята из Windows." => {
            "System RAM the GPU can use when needed. The available maximum does not mean all that memory is taken or reserved from Windows."
        }
        "Публичный номер установленного драйвера NVIDIA. Его последние пять цифр совпадают с концом версии Windows. По этому номеру нельзя отличить Studio от Game Ready." => {
            "Public number of the installed NVIDIA driver. Its last five digits match the end of the Windows driver version. Studio and Game Ready cannot be told apart by this number."
        }
        "Версия AMD Software и строка сборки, указанные драйвером именно этой карты. Они отличаются от номера DriverVer, который показывает Windows." => {
            "AMD Software version and build string reported by this card's driver. They differ from the DriverVer number Windows shows."
        }
        "Атрибуты пакета драйвера, выбранного Windows для этого устройства. Дата в INF относится к версии драйвера и может отличаться от даты его установки." => {
            "Attributes of the driver package Windows selected for this device. The INF date belongs to the driver version and can differ from its install date."
        }
        "Версия установленного драйвера и поколение модели WDDM описывают программную поддержку устройства в Windows." => {
            "Installed driver version and WDDM model generation describe software support for the device in Windows."
        }
        "Адрес устройства на шине PCI: номер шины, устройства и функции. Это не обозначение версии или ширины PCIe." => {
            "Device address on the PCI bus: bus, device and function numbers. Not a PCIe version or width label."
        }
        "Текущий сетевой трафик в битах за секунду. Для перевода в байты разделите на восемь." => {
            "Current network traffic in bits per second. Divide by eight for bytes."
        }
        "Сведения текущего сетевого интерфейса: состояние канала, назначенные адреса и параметры беспроводного соединения, если они доступны." => {
            "Current network interface details: link state, assigned addresses and wireless parameters when available."
        }
        "Источник: встроенный сборщик TM" => {
            "Source: built-in TM collector"
        }
        "Источник указан в таблице температур" => {
            "Source shown in the temperature table"
        }
        "Источник: Windows · Parking Status" => "Source: Windows · Parking Status",
        "Источник: Windows · Processor Frequency" => {
            "Source: Windows · Processor Frequency"
        }
        "Источник: драйвер выбранного GPU" => {
            "Source: selected GPU driver"
        }
        "Источник: DXGI и счётчики WDDM" => "Source: DXGI and WDDM counters",
        "Источник: драйвер этого адаптера · схема нумерации NVIDIA" => {
            "Source: this adapter's driver · NVIDIA numbering scheme"
        }
        "Источник: ключ установленного драйвера AMD" => {
            "Source: installed AMD driver key"
        }
        "Источник: свойства Plug and Play этого устройства" => {
            "Source: Plug and Play properties of this device"
        }
        "Источник: сетевые интерфейсы Windows" => {
            "Source: Windows network interfaces"
        }
        "Источник: Windows · сведения прошивки" => {
            "Source: Windows · firmware data"
        }
        "Источники: прошивка, Windows, DXGI / DXCore" => {
            "Sources: firmware, Windows, DXGI / DXCore"
        }
        "Не удалось прочитать настройки: {0}" => {
            "Failed to read settings: {0}"
        }
        "Не удалось сохранить настройки: {0}" => {
            "Failed to save settings: {0}"
        }
        "Не удалось получить процессы: {0}" => {
            "Failed to list processes: {0}"
        }
        "Не удалось сохранить настройку запуска: {0}" => {
            "Failed to save the launch setting: {0}"
        }
        "TM открыт без повышения прав: {0}" => {
            "TM opened without elevation: {0}"
        }
        "Не удалось открыть диспетчер задач.\n\n{0}" => {
            "Failed to open Task Manager.\n\n{0}"
        }
        "Не удалось открыть оболочку Windows: {0}" => {
            "Failed to open the Windows shell: {0}"
        }
        "Диспетчер задач{0}\nЦП: {1}\nПамять: {2}" => {
            "Task Manager{0}\nCPU: {1}\nMemory: {2}"
        }
        " · пауза" => " · paused",
        "Не удалось начать проверку: {0}" => {
            "Failed to start the check: {0}"
        }
        "Скачиваем TM {0} и проверяем SHA-256…" => {
            "Downloading TM {0} and verifying SHA-256…"
        }
        "Доступна версия {0}. Для переносной копии скачайте установщик со страницы релизов." => {
            "Version {0} is available. For a portable copy, download the installer from the releases page."
        }
        "TM {0} скачан и проверен." => "TM {0} downloaded and verified.",
        "Установщик не запущен: {0}. Можно повторить или закрыть TM без обновления." => {
            "Installer not launched: {0}. Retry, or close TM without updating."
        }
        "Текущая версия: {0}" => "Current version: {0}",
        "Автообновление при выходе" => "Auto-update on exit",
        "Проверять GitHub раз в сутки. Если новая версия готова, установить её при закрытии TM без перезагрузки Windows." => {
            "Check GitHub once a day. If a new version is ready, install it when TM closes, without a Windows restart."
        }
        "Обновление не подготовлено: {0}" => "Update not prepared: {0}",
        "Не удалось получить доступ к релизам TeriaGroup/TM (HTTP {0})." => {
            "Failed to access TeriaGroup/TM releases (HTTP {0})."
        }
        "GitHub ограничил доступ (HTTP {0}). Повторите попытку позже." => {
            "GitHub rate-limited access (HTTP {0}). Try again later."
        }
        "GitHub вернул HTTP {0}. Повторите попытку позже." => {
            "GitHub returned HTTP {0}. Try again later."
        }
        "Каталог обновлений недоступен: {0}" => {
            "Update folder unavailable: {0}"
        }
        "Не удалось создать файл: {0}" => "Failed to create the file: {0}",
        "{0} службу «{1}»?" => "{0} the service \"{1}\"?",
        "Запустить" => "Start",
        "Перезапустить" => "Restart",
        "Завершить сеанс {0} (ID {1})? Приложения пользователя закроются, несохранённые данные могут быть потеряны." => {
            "End session {0} (ID {1})? User applications will close and unsaved data may be lost."
        }
        "Отключить сеанс {0} (ID {1})? Приложения пользователя продолжат работать." => {
            "Disconnect session {0} (ID {1})? User applications keep running."
        }
        "{0} «{1}» при входе в Windows?" => "{0} \"{1}\" at Windows sign-in?",
        "Запускать" => "Enable",
        "Отключить запуск" => "Disable launch",
        "Убрать «{0}» из автозагрузки? Будет сохранена резервная копия записи. Само приложение останется на компьютере." => {
            "Remove \"{0}\" from startup? A backup of the entry will be saved. The application itself stays on the computer."
        }
        "Восстановить «{0}»?" => "Restore \"{0}\"?",
        "«{0}»: запуск по этой записи при следующем входе {1}." => {
            "\"{0}\": launch via this entry at next sign-in is {1}."
        }
        "включён" => "enabled",
        "отключён" => "disabled",
        "«{0}» убрано из автозагрузки. Копия сохранена." => {
            "\"{0}\" removed from startup. A backup was saved."
        }
        "Запись «{0}» восстановлена." => "Entry \"{0}\" restored.",
        "Не удалось прочитать описание: {0}" => {
            "Failed to read the description: {0}"
        }
        "Процессы пользователя {0}" => "Processes of {0}",
        "Показано {0} из {1}" => "Showing {0} of {1}",
        "Последнее время BIOS: {0} с" => "Last BIOS time: {0} s",
        "Время инициализации оборудования прошивкой. Программы автозагрузки выполняются позже." => {
            "Firmware hardware initialization time. Startup programs run later."
        }
        "Недоступные источники: {0}" => "Unavailable sources: {0}",
        "Отключено: {0}" => "Disabled: {0}",
        "При входе: ЦП {0} мс · диск {1}" => "At sign-in: CPU {0} ms · disk {1}",
        "Файл: {0}" => "File: {0}",
        "Выберите процесс ({0})" => "Select a process ({0})",
        "Журнал хранится в памяти: {0}" => "Journal is kept in memory: {0}",
        "Существующий журнал не удалось прочитать. Новые данные хранятся в памяти до очистки: {0}" => {
            "Failed to read the existing journal. New data is kept in memory until cleanup: {0}"
        }
        "Не удалось сохранить исходный файл. Очистка отменена: {0}" => {
            "Failed to save the source file. Cleanup cancelled: {0}"
        }
        "Не удалось сохранить очищенный журнал: {0}" => {
            "Failed to save the cleaned journal: {0}"
        }
        "Не удалось сохранить журнал: {0}" => {
            "Failed to save the journal: {0}"
        }
        "{0}: нет замеров" => "{0}: no measurements",
        "{0}: мин. {1} · сред. {2} · макс. {3} · замеров: {4}" => {
            "{0}: min {1} · avg {2} · max {3} · samples: {4}"
        }
        "Секунд до конца окна\tПоказатель\tЗначение\tЕдиница" => {
            "Seconds to window end\tMetric\tValue\tUnit"
        }
        "График: статистика и копирование" => {
            "Chart: statistics and copy"
        }
        "За последние {0} с" => "Over the last {0} s",
        "Нет замеров" => "No measurements",
        "Конец снимка" => "Snapshot end",
        "Сейчас" => "Now",
        "{0} с назад" => "{0} s ago",
        "{0}: {1}. Пояснение" => "{0}: {1}. Explanation",
        "Справка по показателю" => "Metric help",
        "Значение при открытии · Esc — закрыть" => {
            "Value when opened · Esc to close"
        }
        "Встроенная графика: {0}." => "Integrated graphics: {0}.",
        "Для {0} драйвер подтверждает выделение {1} системной ОЗУ при загрузке." => {
            "For {0} the driver confirms {1} of system RAM allocated at boot."
        }
        "Для графики выделено {0} видеопамяти. У встроенного GPU она обычно берётся из ОЗУ. Точную долю в общем резерве {1} Windows не раскрывает." => {
            "Graphics has {0} of video memory. On an integrated GPU it usually comes from RAM. Windows does not disclose its exact share of the {1} reserve."
        }
        "Windows не сообщила, какая часть резерва выделена графике." => {
            "Windows did not report how much of the reserve belongs to graphics."
        }
        "Установлено {0}; Windows доступно {1}." => {
            "Installed {0}; available to Windows {1}."
        }
        "Сейчас до предела остаётся {0}. Фактическое место на диске показано во вкладке «Файл подкачки»." => {
            "Headroom to the limit is now {0}. Actual disk space is shown on the Page file tab."
        }
        "В это число входит память в ожидании: в ней ещё есть полезные данные, но Windows может быстро отдать её программе." => {
            "This includes standby memory: it still holds useful data, but Windows can hand it to a program quickly."
        }
        "Проверьте состояние службы TM на вкладке «Датчики». Термозоны ACPI показаны отдельно." => {
            "Check the TM service state on the Sensors tab. ACPI thermal zones are shown separately."
        }
        "Кнопка «Разобрать подкачку» откроет активные файлы на этом диске." => {
            "The \"Analyze paging\" button opens the active page files on this disk."
        }
        "Источник не вернул показание. Прочерк не означает ноль." => {
            "The source returned no reading. A dash does not mean zero."
        }
        "За {0} с · мин. {1} · сред. {2} · макс. {3} · замеров: {4}" => {
            "Over {0} s · min {1} · avg {2} · max {3} · samples: {4}"
        }
        "Источник: {0}" => "Source: {0}",
        "Нет показаний: {0}." => "No readings: {0}.",
        "Возраст снимка: {0} с" => "Snapshot age: {0} s",
        "{0} · замер {1} с назад" => "{0} · sampled {1} s ago",
        "мощность платы" => "board power",
        "температура GPU" => "GPU temperature",
        "температура VRAM" => "VRAM temperature",
        "напряжение ядра" => "core voltage",
        "напряжение разъёма питания" => "connector voltage",
        "мощность CPU" => "CPU power",
        "температура пакета" => "package temperature",
        "температуры отдельных CCD" => "individual CCD temperatures",
        "Windows не вернула список файлов подкачки." => {
            "Windows returned no page file list."
        }
        "Активных файлов подкачки нет." => "No active page files.",
        "По завершённым обращениям к файлам подкачки." => {
            "From completed page-file accesses."
        }
        "Ожидаем свежий замер подкачки от службы мониторинга TM." => {
            "Waiting for a fresh paging measurement from the TM monitoring service."
        }
        "ETW ждёт привязки имени файла и полного интервала. До этого скорость неизвестна." => {
            "ETW is waiting for the file name binding and a full interval. Speed is unknown until then."
        }
        "Скорость известна для части файлов. Она видна в их карточках; для общей скорости пока не хватает данных." => {
            "Speed is known for part of the files. See their cards; total speed data is still missing."
        }
        "Служба мониторинга TM не предоставила актуальные данные об обмене с файлами подкачки." => {
            "The TM monitoring service did not provide current page-file exchange data."
        }
        "Нет точных данных ETW. Их собирает служба из установщика TM 0.21 или новее, либо TM с правами администратора. Общий обмен страниц доступен отдельно." => {
            "No precise ETW data. It is collected by the service from the TM 0.21 installer or newer, or by TM running as administrator. Overall paging traffic remains available separately."
        }
        "Неполный интервал ETW: часть событий могла быть потеряна. Скорость не рассчитана." => {
            "Incomplete ETW interval: some events may have been lost. Speed not computed."
        }
        "Диск {0}" => "Disk {0}",
        "{0} из {1}" => "{0} of {1}",
        "Занято {0}" => "Used {0}",
        "из {0} · {1}" => "of {0} · {1}",
        "Свободно в файлах: {0} · Активных файлов: {1}" => {
            "Free in files: {0} · Active files: {1}"
        }
        "Последние {0} с · сплошная — чтение, штриховая — запись" => {
            "Last {0} s · solid = read, dashed = write"
        }
        "Активные файлы" => "Active files",
        "Расположение: диск {0}" => "Location: disk {0}",
        "Копировать путь" => "Copy path",
        "Открыть диск {0}" => "Open disk {0}",
        "Windows не подтвердила расположение всех файлов. Откройте «Все диски»." => {
            "Windows did not confirm the location of all files. Open \"All disks\"."
        }
        "На выбранном диске активный файл не найден." => {
            "No active page file found on the selected disk."
        }
        "Windows работает без активного файла подкачки." => {
            "Windows is running without an active page file."
        }
        "Выделенная память и лимит" => "Committed memory and limit",
        "Сейчас Windows может сразу предоставить {0} оперативной памяти." => {
            "Windows can now provide {0} of RAM immediately."
        }
        "Все файлы: занято {0} из {1}, свободно {2}" => {
            "All files: used {0} of {1}, free {2}"
        }
        "{0}. Выполнено: {1} из {2} · пропущено: {3}." => {
            "{0}. Completed: {1} of {2} · skipped: {3}."
        }
        " · {0} с" => " · {0} s",
        " · ЦП: {0}" => " · CPU: {0}",
        "Готово" => "Done",
        "Остановлено" => "Stopped",
        "Прервано из-за ошибки" => "Interrupted by an error",
        "Пропущен: нет выбранного GPU" => "Skipped: no selected GPU",
        "Завершён" => "Completed",
        "Ошибка: {0}" => "Error: {0}",
        "Стресс-тесты TM · {0} · {1} с на тест" => {
            "TM stress tests · {0} · {1} s per test"
        }
        "вся серия" => "full series",
        "\nЦП: {0} · рабочих потоков: {1}" => "\nCPU: {0} · worker threads: {1}",
        "\nБуфер ОЗУ: {0} МиБ" => "\nRAM buffer: {0} MiB",
        "\nGPU: {0}" => "\nGPU: {0}",
        "недоступен" => "unavailable",
        "\nТестовый файл: 32 МиБ · {0}" => "\nTest file: 32 MiB · {0}",
        "Не удалось запустить тест: {0}" => "Failed to start the test: {0}",
        "{0} тестов · до {1} мин {2} с под нагрузкой. При ошибке серия остановится. Если до запуска нет GPU, его тесты будут пропущены." => {
            "{0} tests · up to {1} min {2} s under load in total. The series stops on error. If no GPU is available at start, its tests are skipped."
        }
        "{0} с" => "{0} s",
        "{0} мин" => "{0} min",
        "{0} МиБ" => "{0} MiB",
        "GPU недоступен" => "GPU unavailable",
        "Временный файл 32 МиБ: {0}. Удаляется после теста. В скорость входит сверка прочитанных данных." => {
            "Temporary file 32 MiB: {0}. Deleted after the test. Speed includes verification of read data."
        }
        "{0} из {1} · {2}" => "{0} of {1} · {2}",
        "ЦП: {0} · GPU: {1} · снимок {2} с назад" => {
            "CPU: {0} · GPU: {1} · snapshot {2} s ago"
        }
        "потоков: {0}" => "threads: {0}",
        "один поток, привязка не подтверждена" => {
            "one thread, affinity not confirmed"
        }
        "1 поток · логический ЦП {0}:{1}" => "1 thread · logical CPU {0}:{1}",
        "№{0} · {1} · {2} МиБ · {3}" => "#{0} · {1} · {2} MiB · {3}",
        "Выполняется: {0}" => "Running: {0}",
        "Скорость измерена за {0} с. Проверка целостности не запускалась." => {
            "Speed measured in {0} s. Integrity check was not run."
        }
        "Завершено за {0} с. В проверенном буфере ({1} МиБ) ошибок не найдено." => {
            "Completed in {0} s. No errors found in the verified buffer ({1} MiB)."
        }
        "Остановлено. Показаны только завершённые измерения." => {
            "Stopped. Only completed measurements are shown."
        }
        "TM · тест памяти и кэша" => "TM · memory and cache test",
        "Буфер разделён между потоками. Скорость суммарная; попадание в указанный уровень кэша не проверяется." => {
            "Buffer is shared across threads. Speed is total; fitting the named cache level is not verified."
        }
        "Набор\tКэш опорного ЦП, байт\tБуфер теста, байт\tЧтение, ГиБ/с\tЗапись, ГиБ/с\tКопирование, ГиБ/с\tЗадержка, нс" => {
            "Set\tReference CPU cache, bytes\tTest buffer, bytes\tRead, GiB/s\tWrite, GiB/s\tCopy, GiB/s\tLatency, ns"
        }
        "Изменение для буфера к №{0} (для задержки меньше — лучше):" => {
            "Change versus buffer run #{0} (lower is better for latency):"
        }
        "Потоков: {0} · буфер {1} МиБ" => "Threads: {0} · buffer {1} MiB",
        "SHA-256 · замер {0} из 5" => "SHA-256 · measurement {0} of 5",
        "Подготовка…" => "Preparing…",
        "Тест завершён" => "Test completed",
        "Поток измерения завершился без результата." => {
            "The measurement thread ended without a result."
        }
        "Общий буфер: {0} МиБ\nПотоки\tЧтение, ГиБ/с\tЗапись, ГиБ/с\tКопирование, ГиБ/с\tЗадержка, нс\n" => {
            "Total buffer: {0} MiB\nThreads\tRead, GiB/s\tWrite, GiB/s\tCopy, GiB/s\tLatency, ns\n"
        }
        "1 поток · блок 1 МиБ · 32 МиБ за замер\nЗамер\tSHA-256, МиБ/с\n" => {
            "1 thread · 1 MiB block · 32 MiB per measurement\nMeasurement\tSHA-256, MiB/s\n"
        }
        "Медиана\t{0}\n" => "Median\t{0}\n",
        "Потоки: {0}. На каждом шаге потоки делят один и тот же объём данных. Задержка — время зависимого обращения под нагрузкой." => {
            "Threads: {0}. At each step threads share the same data volume. Latency is dependent-access time under load."
        }
        "Общий буфер" => "Total buffer",
        "Результаты · буфер {0} МиБ" => "Results · buffer {0} MiB",
        "Чтение" => "Read",
        "Запись" => "Write",
        "{0} ГиБ/с" => "{0} GiB/s",
        "{0} нс" => "{0} ns",
        "По горизонтали: от 1 до {0} потоков" => {
            "Horizontal axis: 1 to {0} threads"
        }
        "Медиана: {0} МиБ/с" => "Median: {0} MiB/s",
        "Замер {0}: {1} МиБ/с" => "Measurement {0}: {1} MiB/s",
        "ЦП · обновление сцены" => "CPU · scene update",
        "GPU · рендеринг" => "GPU · rendering",
        "Память GPU · копирование" => "GPU memory · copy",
        "ЦП + GPU · полный кадр" => "CPU + GPU · full frame",
        "обновлений/с" => "updates/s",
        "кадр/с" => "frames/s",
        "млн шагов/с" => "M steps/s",
        "Гфлопс" => "GFLOPS",
        "проходов/с" => "passes/s",
        "МиБ/с" => "MiB/s",
        "ЦП · целые числа" => "CPU · integers",
        "Цепочки сдвигов и XOR. После каждых 16 384 шагов результат сверяется с эталоном." => {
            "Shift and XOR chains. The result is verified against the reference every 16,384 steps."
        }
        "ЦП · скалярное произведение" => "CPU · dot product",
        "Умножение и сложение в FP64. Каждая сумма сверяется с точным значением." => {
            "FP64 multiply-add. Every sum is checked against the exact value."
        }
        "ЦП · матрицы FP64" => "CPU · FP64 matrices",
        "Перемножение матриц 16×16. Каждый элемент результата проверяется по независимой формуле." => {
            "16x16 matrix multiplication. Every result element is checked by an independent formula."
        }
        "ЦП · простые числа" => "CPU · primes",
        "Решето Эратосфена. Полный проход должен найти 3512 простых чисел ниже 32768." => {
            "Sieve of Eratosthenes. A full pass must find 3512 primes below 32768."
        }
        "ОЗУ · адресный шаблон" => "RAM · address pattern",
        "Каждый поток заполняет свой участок адресным шаблоном, затем считывает и сверяет его." => {
            "Each thread fills its partition with an address pattern, then reads it back and verifies it."
        }
        "ОЗУ · инверсии" => "RAM · inversions",
        "Прямой проход со сверкой и инверсией слов, затем обратный со сверкой инверсии." => {
            "Forward pass with verification and word inversion, then a reverse pass verifying the inversion."
        }
        "ОЗУ · блочное копирование" => "RAM · block copy",
        "Половина буфера отведена под источник, половина — под копию. Скорость учитывает только сверенные байты копии." => {
            "Half the buffer is the source, half is the copy. Speed counts only verified copy bytes."
        }
        "GPU · постоянная нагрузка 4K" => "GPU · steady 4K load",
        "Непрерывный внеэкранный рендеринг D3D11. Учитываются завершённые кадры." => {
            "Continuous offscreen D3D11 rendering. Completed frames are counted."
        }
        "GPU · переменная нагрузка 4K" => "GPU · pulsed 4K load",
        "Рендеринг и пауза чередуются каждые 500 мс. Средняя частота кадров включает паузы." => {
            "Rendering and pauses alternate every 500 ms. Average frame rate includes pauses."
        }
        "GPU · копирование текстур" => "GPU · texture copy",
        "Две текстуры по 64 МиБ копируются в обе стороны на выбранном адаптере. Считаются полезные байты." => {
            "Two 64 MiB textures copy back and forth on the selected adapter. Useful bytes are counted."
        }
        "ЦП + GPU · совместная нагрузка" => "CPU + GPU · combined load",
        "Потоки ЦП считают скалярные произведения одновременно с рендерингом 4K. Скорость ЦП и GPU измеряется отдельно." => {
            "CPU threads compute dot products while 4K renders. CPU and GPU speeds are measured separately."
        }
        "Диск · последовательное чтение" => "Disk · sequential read",
        "Чтение блоками 64 КиБ с проверкой данных, без файлового кэша Windows. Один запрос за раз." => {
            "64 KiB block reads with data verification, bypassing the Windows file cache. One request at a time."
        }
        "Диск · случайное чтение 4 КиБ" => "Disk · random 4 KiB read",
        "Псевдослучайный обход страниц по 4 КиБ со сверкой данных, без файлового кэша Windows. Один запрос за раз." => {
            "Pseudo-random sweep of 4 KiB pages with data verification, bypassing the Windows file cache. One request at a time."
        }
        "Перечисление адаптеров DXGI: {0}" => "DXGI adapter enumeration: {0}",
        "Компиляция шейдера: {0} {1}" => "Shader compilation: {0} {1}",
        "Direct3D 11 (требуется FL 11_0): {0}" => "Direct3D 11 (FL 11_0 required): {0}",
        "Бюджет видеопамяти DXGI: {0}" => "DXGI video memory budget: {0}",
        "Ожидание GPU: {0}" => "Waiting for GPU: {0}",
        "GPU не завершил пакет кадров за 5 секунд." => {
            "GPU did not finish the frame batch within 5 seconds."
        }
        "{0} с · {1} % свободного бюджета после резерва · {2} нагрузка · {3}" => {
            "{0} s · {1}% of the free budget after reserve · {2} load · {3}"
        }
        "интенсивная" => "intensive",
        "умеренная" => "moderate",
        "с окном сцены" => "with scene window",
        "без окна сцены" => "headless",
        "Подготовка вывода сцены: {0}" => "Preparing scene presentation: {0}",
        "Запуск расчёта ЦП: {0}" => "Starting CPU threads: {0}",
        "Вывод сцены на экран: {0}" => "Presenting the scene: {0}",
        "Подготовка проверки VRAM: {0}" => "Preparing VRAM verification: {0}",
        "Выделение блока VRAM: {0}" => "Allocating a VRAM block: {0}",
        "GPU не завершил проверку блока {0}: {1}" => {
            "GPU did not finish verifying block {0}: {1}"
        }
        "Поток окна сцены: {0}" => "Scene window thread: {0}",
        "Создание окна сцены: {0}" => "Creating the scene window: {0}",
        "Нельзя выделить {0} МиБ: выберите буфер не больше четверти доступной ОЗУ." => {
            "Cannot allocate {0} MiB: pick a buffer no larger than a quarter of available RAM."
        }
        "Не удалось запустить поток ЦП: {0}" => {
            "Failed to start a CPU thread: {0}"
        }
        "Создание временного файла {0}: {1}" => {
            "Creating temporary file {0}: {1}"
        }
        "Подготовка файла: {0}" => "Preparing the file: {0}",
        "Сброс тестового файла на диск: {0}" => {
            "Flushing the test file to disk: {0}"
        }
        "Чтение временного файла по смещению {0}: {1}" => {
            "Reading the temporary file at offset {0}: {1}"
        }
        "Содержимое временного файла изменилось по смещению {0}." => {
            "Temporary file contents changed at offset {0}."
        }
        "Целочисленный тест: получено {0}, ожидалось {1}." => {
            "Integer test: got {0}, expected {1}."
        }
        "Скалярное произведение: неверная сумма {0}." => {
            "Dot product: wrong sum {0}."
        }
        "ОЗУ: слово {0}, получено {1}, ожидалось {2}." => {
            "RAM: word {0}, got {1}, expected {2}."
        }
        "Выделение ОЗУ: {0}" => "RAM allocation: {0}",
        "{0} отн. ед." => "{0} rel. units",
        "{0} ч {1} мин" => "{0} h {1} min",
        "Кэш L{0} · всего" => "L{0} cache · total",
        "Занято: {0} · пусто: {1} · без описания: {2}" => {
            "Used: {0} · empty: {1} · undescribed: {2}"
        }
        "Слоты SMBIOS" => "SMBIOS slots",
        "Изменение за {0} с · группировка по имени файла, порядок по приросту выделенной памяти." => {
            "Change over {0} s · grouped by file name, ordered by commit growth."
        }
        "Выделено: {0} · В ОЗУ: {1}" => "Committed: {0} · In RAM: {1}",
        "Новых процессов: {0}" => "New processes: {0}",
        "За {0} с до последнего снимка · {1}" => {
            "At {0} s before the last snapshot · {1}"
        }
        "длительность замера неизвестна" => {
            "measurement duration unknown"
        }
        "интервал {0} с" => "interval {0} s",
        "чтение {0}, запись {1}" => "read {0}, write {1}",
        "Всего: {0}" => "Total: {0}",
        "Сохранено: {0}" => "Saved: {0}",
        "Эпизод не сохранён: {0}" => "Episode not saved: {0}",
        "Слот {0}" => "Slot {0}",
        "Предыдущие слоты" => "Previous slots",
        "Следующие слоты" => "Next slots",
        "Слоты {0}–{1} из {2}" => "Slots {0}–{1} of {2}",
        "Последний снимок службы · {0} с назад (не текущие значения)" => {
            "Last service snapshot · {0} s ago (not current values)"
        }
        "Последний снимок службы · {0} с назад" => {
            "Last service snapshot · {0} s ago"
        }
        "Прошивка опрошена {0} с назад" => "Firmware polled {0} s ago",
        "Описано слотов: {0}, занято: {1}" => {
            "Described slots: {0}, occupied: {1}"
        }
        "Занято слотов: {0} из {1}" => "Occupied slots: {0} of {1}",
        "{0}: по данным SMBIOS модуль не установлен." => {
            "{0}: SMBIOS reports no module installed."
        }
        "Модуль в слоте {0}" => "Module in slot {0}",
        "Процессов в группе: {0}. Замер GPU есть у {1}, выделенной памяти — у {2}, общей — у {3}." => {
            "Processes in group: {0}. GPU readings exist for {1}, dedicated memory for {2}, shared for {3}."
        }
        "{0} по процессам · ёмкость {1}" => "{0} by processes · capacity {1}",
        "{0} из {1} ({2} %)" => "{0} of {1} ({2}%)",
        "Загрузка: —" => "Load: —",
        "Загрузка: {0} · {1}" => "Load: {0} · {1}",
        "Загрузка: 0 %" => "Load: 0%",
        "Выделенная память: {0}" => "Dedicated memory: {0}",
        "Общая память: {0}" => "Shared memory: {0}",
        "Источник выделенной памяти: {0}" => "Dedicated memory source: {0}",
        "Для сравнения: исходный счётчик Windows (PDH) сообщил {0}." => {
            "For comparison: the raw Windows (PDH) counter reported {0}."
        }
        "Неподтверждённое значение выше объёма карты или общего занятого объёма не включено в итог." => {
            "An unconfirmed value above the card size or total usage is excluded from the total."
        }
        "{0} · узел {1}:{2}   {3}" => "{0} · node {1}:{2}   {3}",
        "PID {0} · процессов в выборке: {1}" => {
            "PID {0} · processes in selection: {1}"
        }
        "Группа · {0}" => "Group · {0}",
        "Только PID {0}" => "PID {0} only",
        "Движки ({0})" => "Engines ({0})",
        "Групп: {0} из {1} · процессов: {2}" => {
            "Groups: {0} of {1} · processes: {2}"
        }
        "Удалить запрос «{0}»" => "Delete query \"{0}\"",
        "Найдено: {0}" => "Found: {0}",
        "Характеристики: {0}" => "Specifications: {0}",
        "Датчики: {0}" => "Sensors: {0}",
        "3D-тест: {0}" => "3D test: {0}",
        "Без времени запуска не показано: {0}" => {
            "Hidden for missing start time: {0}"
        }
        "Видеопамять: на GPU {0} · по процессам {1}" => {
            "Video memory: on GPU {0} · by processes {1}"
        }
        "Есть показания у {0} из {1} процессов в списке. Фильтр меняет только сумму по процессам. * — данные неполные." => {
            "Readings exist for {0} of {1} processes in the list. The filter changes only the by-process sum. * means incomplete data."
        }
        "В ветке: {0}" => "In branch: {0}",
        "Процессов: {0}" => "Processes: {0}",
        "Найдено: {0} из {1}" => "Found: {0} of {1}",
        "Ветка: {0} · PID {1}" => "Branch: {0} · PID {1}",
        "Список процессов: {0}, PID {1}." => "Process list: {0}, PID {1}.",
        "Ветвь {0}" => "Branch {0}",
        "Значение: {0}" => "Value: {0}",
        "Ширина: {0}" => "Width: {0}",
        "Нет доступа к трассировке планировщика. Для мониторинга без повышения прав нужна работающая служба из установщика TM. Для переносной копии доступен запуск от администратора." => {
            "No access to scheduler tracing. Unprivileged monitoring needs the running service from the TM installer. The portable copy can run as administrator."
        }
        "Не удалось включить трассировку планировщика: {0}" => {
            "Failed to enable scheduler tracing: {0}"
        }
        "Не удалось открыть события планировщика: {0}" => {
            "Failed to open scheduler events: {0}"
        }
        "Чтение событий ЦП прервано (Windows: {0})." => {
            "CPU event reading interrupted (Windows: {0})."
        }
        "{0} уже завершён." => "{0} has already exited.",
        "Данные Windows о группах и логических ЦП изменились или неполны. Обновите список." => {
            "Windows group/logical CPU data changed or is incomplete. Refresh the list."
        }
        "Windows приняла изменение, но не удалось прочитать результат: {0}" => {
            "Windows accepted the change, but reading the result failed: {0}"
        }
        "Поток {0} · доступ запрещён" => "Thread {0} · access denied",
        "Поток {0} · {1}" => "Thread {0} · {1}",
        "PID {0} · поток {1} ({2})" => "PID {0} · thread {1} ({2})",
        "Windows не предоставила идентификатор экземпляра процесса." => {
            "Windows provided no process instance identifier."
        }
        "Этот экземпляр процесса уже завершён." => {
            "This process instance has already exited."
        }
        "Проводник не смог найти файл ({0})." => {
            "Explorer could not find the file ({0})."
        }
        "Не удалось показать файл в проводнике ({0})." => {
            "Failed to show the file in Explorer ({0})."
        }
        "Проводник не выполнил обычный запуск: {0}" => {
            "Explorer did not perform the normal launch: {0}"
        }
        "Выбранный экземпляр процесса уже завершён." => {
            "The selected process instance has already exited."
        }
        "У этого процесса пакета нет отдельного идентификатора приложения. Выберите основной процесс программы." => {
            "This package process has no separate application identifier. Select the program's main process."
        }
        "Windows не предоставила идентификатор приложения пакета (код {0})." => {
            "Windows provided no package application identifier (code {0})."
        }
        "Не удалось открыть параметры автозагрузки (код {0})." => {
            "Failed to open startup settings (code {0})."
        }
        "Пакеты приложений: {0}" => "Application packages: {0}",
        "Удаление не подтверждено. Копия: {0}" => {
            "Removal not confirmed. Backup: {0}"
        }
        "По выбору Windows" => "Windows-managed",
        "Фиксированный · {0} МиБ" => "Fixed · {0} MiB",
        "От {0} до {1} МиБ" => "{0} to {1} MiB",
        "Нейронный процессор {0}" => "Neural processor {0}",
        "Графический процессор {0}" => "Graphics processor {0}",
        "Термозона ACPI · {0}" => "ACPI thermal zone · {0}",
        "P-ядро {0}" => "P-core {0}",
        "E-ядро {0}" => "E-core {0}",
        "Матрица [{0},{1}]: получено {2}, ожидалось {3}." => {
            "Matrix [{0},{1}]: got {2}, expected {3}."
        }
        "Не удалось прочитать параметр: {0}" => {
            "Failed to read the setting: {0}"
        }
        "{0}: выберите один процесс, для которого доступна эта команда." => {
            "{0}: select one process for which this command is available."
        }
        "Проверьте выражение фильтра «{0}»." => {
            "Check the filter expression \"{0}\"."
        }
        "Датчик температуры {0}" => "Temperature sensor {0}",
        "Инициализация COM: {0}" => "COM initialization: {0}",
        "Диалог выбора файла: {0}" => "File picker dialog: {0}",
        "Ширина столбца «{0}»" => "Column width for \"{0}\"",
        "Ширина столбца «{0}». Перетащите границу или нажмите стрелку влево или вправо." => {
            "Column width for \"{0}\". Drag the border or press the left or right arrow."
        }
        "Текущая маска: {0}" => "Current mask: {0}",
        "Несовпадение данных VRAM: байт {0}, проход {1}." => {
            "VRAM data mismatch: byte {0}, pass {1}."
        }
        "Сводка" => "Dashboard",
        "Общая панель датчиков" => "Overview dashboard",
        "Новичок" => "Basic",
        "Эксперт" => "Expert",
        "Упрощённый вид: ключевые показатели, готовые пресеты и только основные вкладки." => {
            "Simplified view: key metrics, ready-made presets, and essential tabs only."
        }
        "Полный доступ: конструктор дашборда, закрепление датчиков, запись CSV, все вкладки и тесты." => {
            "Full access: dashboard builder, sensor pinning, CSV logging, all tabs, and tests."
        }
        "Базовый" => "Basic",
        "Игры / Нагрузка" => "Gaming / Load",
        "Датчики / Эксперт" => "Sensors / Expert",
        "Свой набор" => "Custom",
        "Настроить" => "Customize",
        "Добавить, убрать или переставить датчики на Сводке." => {
            "Add, remove, or reorder sensors on the Dashboard."
        }
        "Запись CSV" => "Record CSV",
        "Остановить запись" => "Stop recording",
        "Писать выбранные датчики Сводки в CSV-файл с расчётом мин/сред/макс за сессию." => {
            "Log Dashboard sensors to a CSV file with session min/avg/max statistics."
        }
        "Открыть папку" => "Open folder",
        "Показаны основные показатели. Переключитесь в «Эксперт», чтобы собирать свой набор датчиков и записывать CSV." => {
            "Showing key metrics. Switch to Expert mode to build a custom sensor layout and record CSV logs."
        }
        "На Сводке пока нет датчиков" => "No sensors on the Dashboard yet",
        "Откройте «Настроить» или выберите готовый пресет сверху." => {
            "Click Customize or pick a preset above."
        }
        "Выберите один из готовых пресетов сверху." => {
            "Pick one of the presets above."
        }
        "Конструктор Сводки" => "Dashboard builder",
        "Добавляйте графики или компактные плитки с любых устройств." => {
            "Add charts or compact tiles from any device."
        }
        "Сбросить к пресету" => "Reset to preset",
        "Название датчика или устройства" => "Sensor or device name",
        "Все устройства" => "All devices",
        "Убрать" => "Remove",
        "+ График" => "+ Chart",
        "+ Плитка" => "+ Tile",
        "Плитка" => "Tile",
        "График" => "Chart",
        "Убрать со Сводки" => "Remove from Dashboard",
        "Переключить вид: график или компактная плитка" => {
            "Toggle style: chart or compact tile"
        }
        "Сдвинуть позже" => "Move later",
        "Сдвинуть раньше" => "Move earlier",
        "Перейти к устройству" => "Open device",
        "Нет свежего замера" => "No recent reading",
        "Скрывать неактивные устройства" => "Hide inactive devices",
        "Сворачивать отключённые сетевые адаптеры, пустые vSwitch и USB-слоты без диска." => {
            "Collapse disconnected network adapters, idle vSwitches, and empty USB card-reader slots."
        }
        "Закрепить сверху" => "Pin to top",
        "Открепить" => "Unpin",
        "Скрыть из списка" => "Hide from list",
        "Вернуть в список" => "Show in list",
        "✓ На Сводке" => "✓ On Dashboard",
        "На Сводку" => "Pin to Dashboard",
        "Закрепить или убрать датчик на главной Сводке" => {
            "Pin or remove this sensor on the main Dashboard"
        }
        "✓ В Обзоре" => "✓ On Overview",
        "В Обзор" => "Pin to Overview",
        "Закрепить или убрать датчик на вкладке Обзор этого устройства" => {
            "Pin or remove this sensor on this device's Overview tab"
        }
        "✓ Сводка" => "✓ Dash",
        "✓ Обзор" => "✓ Pin",
        "Закреплённые датчики" => "Pinned sensors",
        "+ Закрепить датчик" => "+ Pin sensor",
        "Открепить датчик" => "Unpin sensor",
        "Температура диска" => "Disk temperature",
        "Скрыть подробности" => "Hide details",
        "ОЗУ" => "RAM",
        "{0} секунд" => "{0} seconds",
        "● Запись · {0} · {1}" => "● Recording · {0} · {1}",
        "Журнал сохранён: {0} ({1} записей за {2})" => {
            "Log saved: {0} ({1} samples in {2})"
        }
        "Сессия: мин. {0} · сред. {1} · макс. {2}" => {
            "Session: min {0} · avg {1} · max {2}"
        }
        "мин. {0} · сред. {1} · макс. {2}" => "min {0} · avg {1} · max {2}",
        "Показать ещё ({0})" => "Show more ({0})",
        "Скрыть неактивные ({0})" => "Hide inactive ({0})",
        "▸ Показать ещё ({0})" => "▸ Show more ({0})",
        "▾ Скрыть неактивные ({0})" => "▾ Hide inactive ({0})",
        "Данные не обновляются автоматически." => {
            "Readings are not updating automatically."
        }
        "Показатели и датчики" => "Metrics and sensors",
        "1 замер" => "1 sample",
        "Ожидание замеров" => "Waiting for samples",
        "мин. {0} · макс. {1}" => "min {0} · max {1}",
        "Диски" => "Disks",
        "Обзор и приложения" => "Overview & apps",
        "Приложения ({0})" => "Apps ({0})",
        "Файлы и лимиты" => "Files & limits",
        "? Как это работает" => "? How it works",
        "Показать или скрыть наглядную схему работы файла подкачки" => {
            "Show or hide a visual guide to how the page file works"
        }
        "Норма · Памяти достаточно" => "Healthy · Enough memory",
        "Активный обмен с диском" => "Active disk swapping",
        "Высокая нагрузка · Мало запаса памяти" => {
            "High load · Low memory headroom"
        }
        "Файл подкачки отключён" => "Page file disabled",
        "Система работает только на ОЗУ. При нехватке памяти приложения могут завершаться с ошибкой." => {
            "The system is running on RAM only. Apps may crash if memory runs out."
        }
        "Память почти исчерпана. Закройте ненужные тяжёлые приложения или проверьте список ниже." => {
            "Memory is nearly exhausted. Close unused heavy apps or check the list below."
        }
        "Сейчас идёт заметный обмен с файлом подкачки — проверьте вкладку «Приложения» ниже." => {
            "Noticeable page-file swapping is happening now — check the Apps tab below."
        }
        "Часть данных активно хранится в файле подкачки. При открытии свёрнутых программ возможны краткие паузы." => {
            "Some data is actively kept in the page file. Switching to minimized apps may pause briefly."
        }
        "Свободной оперативной памяти сейчас {0}. Файл подкачки работает как спокойный резерв и не тормозит систему." => {
            "Available RAM is {0}. The page file is sitting as a quiet reserve and is not slowing the system down."
        }
        "Памяти достаточно. Файл подкачки используется как резерв для редко нужных данных." => {
            "Memory is sufficient. The page file is reserved for rarely used data."
        }
        "Как работает файл подкачки — простыми словами" => {
            "How the page file works — in plain words"
        }
        "1. Оперативная память (ОЗУ)" => "1. RAM (fast memory)",
        "Быстрая память для открытых программ" => {
            "Fast workspace for open apps"
        }
        "2. Файл подкачки (SSD/HDD)" => "2. Page file (SSD/HDD)",
        "Запасное место для редких данных" => {
            "Overflow space for idle data"
        }
        "3. Возврат при обращении" => "3. Read back on demand",
        "Windows считывает данные обратно в ОЗУ" => {
            "Windows loads pages back into RAM"
        }
        "Обмен с диском сейчас (ETW):" => "Live disk paging (ETW):",
        "подтверждённое чтение или запись в pagefile.sys в реальном времени." => {
            "confirmed real-time reads and writes to pagefile.sys."
        }
        "Вне ОЗУ (потенц. в подкачке):" => "Outside RAM (possibly paged):",
        "выделенная приложению память минус текущий рабочий набор в ОЗУ — часть может лежать в файле подкачки." => {
            "committed memory minus current resident RAM — part of it may sit in the page file."
        }
        "Занято в подкачке" => "Page file used",
        "Обмен с диском сейчас" => "Live paging I/O",
        "Выделено системой" => "System commit",
        "Приложения вне ОЗУ" => "Apps outside RAM",
        "Открыть →" => "Open →",
        "{0} · Свободно {1}" => "{0} · Free {1}",
        "{0} · Запас {1}" => "{0} · Headroom {1}",
        "↑ Запись {0} · ETW" => "↑ Write {0} · ETW",
        "↑ {0} · общий обмен" => "↑ {0} · system paging",
        "Обмен: {0} · вне ОЗУ: {1}" => "Active: {0} · outside RAM: {1}",
        "Вне ОЗУ: {0} прилож." => "Outside RAM: {0} apps",
        "Резко растущий график указывает на нехватку оперативной памяти." => {
            "A sharply rising curve indicates RAM pressure."
        }
        "Обмен страниц с диском" => "Page I/O with disk",
        "Весь обмен" => "All paging",
        "Только pagefile.sys" => "pagefile.sys only",
        "Технические подробности" => "Technical details",
        "из {0} ({1}) · Пик: {2}" => "of {0} ({1}) · Peak: {2}",
        "из {0} ({1})" => "of {0} ({1})",
        "Все приложения ({0}) →" => "All apps ({0}) →",
        "Какие приложения сейчас вне ОЗУ или в подкачке" => {
            "Apps currently outside RAM or paging"
        }
        "Сгруппировано по программам: сначала те, кто обменивается с диском сейчас, затем по объёму вне ОЗУ." => {
            "Grouped by app: active disk I/O first, then largest memory outside RAM."
        }
        "Приложения и процессы" => "Apps and processes",
        "В файлах занято {0} из {1}" => "Used in files: {0} of {1}",
        "«Вне ОЗУ» показывает разницу между выделенной памятью и текущим рабочим набором: часть может быть в pagefile.sys, часть — ещё не востребована программой. Точный обмен с диском фиксируется через ETW." => {
            "\"Outside RAM\" is committed memory minus current working set: part may sit in pagefile.sys and part may be untouched. Exact disk paging is captured via ETW."
        }
        "↓ Чтение: {0}   ↑ Запись: {1}" => "↓ Read: {0}   ↑ Write: {1}",
        "· Без подтверждённого инициатора (вкл. System): ↓ {0}, ↑ {1}" => {
            "· Unattributed issuer (incl. System): ↓ {0}, ↑ {1}"
        }
        "По приложениям" => "By app",
        "По PID" => "By PID",
        "Сорт.: активность" => "Sort: activity",
        "Сорт.: вне ОЗУ" => "Sort: outside RAM",
        "Сорт.: выделено" => "Sort: commit",
        "Сорт.: в ОЗУ" => "Sort: in RAM",
        "По активности" => "By activity",
        "По объёму вне ОЗУ" => "By outside RAM",
        "По выделенной памяти" => "By committed memory",
        "По памяти в ОЗУ" => "By resident RAM",
        "Обмен с диском" => "Disk paging",
        "Частично вне ОЗУ" => "Partially outside RAM",
        "Крупные (≥ 256 МиБ)" => "Large (≥ 256 MiB)",
        "Можно ли увидеть, какие именно данные лежат в файле подкачки?" => {
            "Can I see the exact data stored in the page file?"
        }
        "В файле находятся обезличенные страницы памяти приложений и ядра. Windows не предоставляет открытого списка объектов внутри страниц и не связывает каждый занятый байт на диске с конкретным PID." => {
            "The file stores anonymous app and kernel memory pages. Windows exposes no public list of objects inside those pages and does not attribute every occupied disk byte to a PID."
        }
        "Поэтому TM показывает два честных показателя отдельно: подтверждённые обращения к pagefile.sys (ETW, сейчас и за последние 60 с) и разницу «Выделено − В ОЗУ» (объём вне оперативной памяти)." => {
            "So TM shows two honest signals separately: confirmed pagefile.sys I/O (ETW, live and last 60s) and Committed minus Resident RAM (outside RAM)."
        }
        "Показано приложений: {0} из {1}. Нажмите на группу, чтобы раскрыть её процессы (PID)." => {
            "Showing {0} of {1} apps. Click a group to expand its processes (PID)."
        }
        "Нет приложений, подходящих под выбранный фильтр." => {
            "No apps match the selected filter."
        }
        "Показано процессов: {0} из {1}." => "Showing {0} of {1} processes.",
        "Статус" => "Status",
        "В ОЗУ / Вне ОЗУ" => "In RAM / Outside",
        "Вне ОЗУ" => "Outside RAM",
        "В ОЗУ" => "In RAM",
        "В ОЗУ (рабочий набор)" => "In RAM (working set)",
        "Вне ОЗУ (потенц. в подкачке)" => "Outside RAM (possibly paged)",
        "⇅ Обмен с диском" => "⇅ Swapping",
        "↑ Выгружается" => "↑ Paging out",
        "↓ Читает с диска" => "↓ Paging in",
        "Недавно выгружался ({0} с)" => "Recently paged out ({0}s)",
        "Недавно читал ({0} с)" => "Recently paged in ({0}s)",
        "⇅ Обмен" => "⇅ Swap",
        "↓ Чтение" => "↓ Read",
        "Недавно ↑" => "Recent ↑",
        "Недавно ↓" => "Recent ↓",
        "Где на самом деле лежит память программ" => {
            "Where app memory actually lives"
        }
        "1. ОЗУ (активно)" => "1. RAM (active)",
        "Рабочий набор открытых программ" => "Working set of open apps",
        "2. Сжато в ОЗУ" => "2. Compressed RAM",
        "Memory Compression · остаётся в ОЗУ" => "Memory Compression · stays in RAM",
        "3. Файл подкачки" => "3. Page file",
        "На диск (pagefile.sys) идёт только остаток" => {
            "Only overflow goes to pagefile.sys"
        }
        "4. Пустой резерв" => "4. Reserved commit",
        "Обещанный Commit без записи на диск" => {
            "Promised commit not written to disk"
        }
        "Поэтому разница «Выделено − В ОЗУ» у браузеров бывает в несколько гигабайт, даже когда сам файл pagefile.sys занимает всего ~100 МБ." => {
            "That is why Committed minus RAM for browsers can be several GiB even when pagefile.sys itself uses only ~100 MiB."
        }
        "На диске (pagefile.sys)" => "On disk (pagefile.sys)",
        "Сжато в ОЗУ" => "Compressed in RAM",
        "Memory Compression · не на диске" => "Memory Compression · stays in RAM",
        "Обмен pagefile сейчас" => "Live pagefile I/O",
        "Ожидание ETW" => "Waiting for ETW",
        "Общий ввод (EXE/DLL): {0}" => "General read (EXE/DLL): {0}",
        "Лимит памяти (Commit)" => "Memory limit (Commit)",
        "Приложения: ОЗУ, выделенный резерв и подкачка" => {
            "Apps: RAM, commit reserve, and paging"
        }
        "На диске в pagefile.sys занято {0}, сжато в ОЗУ — {1}. Ниже — память в ОЗУ и выделенный резерв (Commit), а не объём на диске." => {
            "pagefile.sys uses {0} on disk; {1} is compressed in RAM. Below is resident RAM and committed reserve, not disk bytes."
        }
        "На диске в pagefile.sys занято {0}. Ниже — память в ОЗУ и выделенный резерв (Commit), а не объём на диске." => {
            "pagefile.sys uses {0} on disk. Below is resident RAM and committed reserve, not disk bytes."
        }
        "Ниже — память в ОЗУ и выделенный резерв (Commit), а не объём на диске." => {
            "Below is resident RAM and committed reserve, not disk bytes."
        }
        "pagefile.sys: {0} из {1}" => "pagefile.sys: {0} of {1}",
        "Сжато в ОЗУ: {0}" => "Compressed RAM: {0}",
        "Разница «Выделено − В ОЗУ» объединяет пустой резерв (Commit), сжатые страницы в ОЗУ и возможную выгрузку в pagefile.sys — она НЕ равна объёму на диске. Точный обмен с диском фиксируется через ETW." => {
            "Committed minus RAM combines reserved commit, compressed RAM, and possible pagefile.sys pages — it does NOT equal disk bytes. Exact disk paging comes from ETW."
        }
        "Сорт.: резерв/сжато" => "Sort: reserve/compressed",
        "По активности подкачки" => "By paging activity",
        "По разнице (резерв/сжато)" => "By reserve/compressed diff",
        "Обмен pagefile (ETW)" => "pagefile I/O (ETW)",
        "Большой резерв" => "Large reserve",
        "Почему разница «Выделено − В ОЗУ» больше, чем файл подкачки?" => {
            "Why is Committed minus RAM larger than the page file?"
        }
        "Когда программа запрашивает память (Commit), Windows сначала просто обещает её — без записи на диск. Часть неактивных данных также сжимается прямо в оперативной памяти (Memory Compression) и тоже не попадает в pagefile.sys." => {
            "When an app commits memory, Windows first promises it without writing to disk. Inactive pages are also compressed in RAM (Memory Compression) without touching pagefile.sys."
        }
        "У Windows нет открытого счётчика, который распределял бы каждый занятый байт pagefile.sys по PID. Поэтому TM отдельно показывает реальный объём файла на диске, объём сжатой ОЗУ и подтверждённые обращения к pagefile.sys (ETW)." => {
            "Windows has no public counter attributing every pagefile.sys byte to a PID. So TM shows actual disk bytes, compressed RAM, and confirmed ETW pagefile.sys I/O separately."
        }
        "Разница" => "Diff",
        "Процессов (PID): {0}" => "Processes (PID): {0}",
        "В ОЗУ (рабочий набор): {0}" => "In RAM (working set): {0}",
        "Выделено (Commit): {0}" => "Committed: {0}",
        "Разница (резерв + сжатая ОЗУ + подкачка): {0}" => {
            "Diff (reserve + compressed RAM + paged): {0}"
        }
        "Обмен с pagefile.sys (ETW): {0}" => "pagefile.sys I/O (ETW): {0}",
        "На диске в pagefile.sys у всех программ вместе занято не более {0}." => {
            "Across all apps combined, pagefile.sys uses at most {0} on disk."
        }
        "Доля в ОЗУ" => "RAM share",
        "В ОЗУ / Выделено" => "In RAM / Committed",
        "Обмен pagefile" => "pagefile I/O",
        "В ОЗУ (активно)" => "In RAM (active)",
        "Не в рабочем наборе (резерв, сжатая ОЗУ или подкачка)" => {
            "Outside working set (reserve, compressed RAM, or paged)"
        }
        "↑ Выгружается в подкачку" => "↑ Paging out to disk",
        "↓ Читает из подкачки" => "↓ Reading from pagefile",
        "↓ Читает" => "↓ Reading",
        "Резерв / сжато" => "Reserve / compressed",
        "Сжато в ОЗУ (Memory Compression): {0}" => {
            "Compressed RAM (Memory Compression): {0}"
        }
        "Сжато в ОЗУ (Memory Compression): исходных {0} → в ОЗУ {1} (сжатие {2}, экономия {3})" => {
            "Compressed RAM (Memory Compression): {0} original → {1} in RAM ({2} ratio, saved {3})"
        }
        "Сжатие {0}× · экономия {1}" => "Ratio {0}× · saved {1}",
        "Всего выгружено из раб. наборов: {0}" => {
            "Total moved out of working sets: {0}"
        }
        "Точное разделение: сжато в ОЗУ vs файл подкачки на диске" => {
            "Exact split: compressed RAM vs page file on disk"
        }
        "Сжато в ОЗУ (Memory Compression)" => "Compressed in RAM (Memory Compression)",
        "{0} исходных ({1}) → {2} в ОЗУ · экономия {3}" => {
            "{0} original ({1}) → {2} in RAM · saved {3}"
        }
        "{0} в ОЗУ (остаётся в памяти)" => "{0} in RAM (stays in memory)",
        "В файле подкачки (pagefile.sys)" => "In page file (pagefile.sys)",
        "{0} на диске ({1} от выгруженного)" => {
            "{0} on disk ({1} of offloaded)"
        }
        "Остальной Commit (пустой резерв)" => {
            "Remaining Commit (unused reserve)"
        }
        "~{0} · обещано программам, 0 Б на диске" => {
            "~{0} · promised to apps, 0 B on disk"
        }
        "Windows ведёт учёт сжатия и подкачки только для всей системы (не по отдельным PID). Для каждого приложения ниже показаны точная ОЗУ, выделенный Commit и подтверждённый обмен с pagefile.sys (ETW)." => {
            "Windows tracks compression and page-file bytes system-wide (not per PID). Each app below shows exact RAM, Commit, and confirmed ETW pagefile.sys I/O."
        }
        "На диске в pagefile.sys: {0} · Сжато в ОЗУ: {1} (в {2} ОЗУ). Ниже — память в ОЗУ и выделенный резерв (Commit) каждого приложения." => {
            "On disk in pagefile.sys: {0} · Compressed RAM: {1} (in {2} RAM). Below is resident RAM and committed reserve per app."
        }
        "Сжато в ОЗУ: {0} → {1}" => "Compressed RAM: {0} → {1}",
        "По всей системе: в pagefile.sys {0}; сжато в ОЗУ {1} → {2}." => {
            "System-wide: pagefile.sys {0}; compressed RAM {1} → {2}."
        }
        "ETW · {0} оп/с · pagefile.sys" => "ETW · {0} ops/s · pagefile.sys",
        "Источник: Windows Store Manager (NtQuerySystemInformation 109/22). Показывает объём сжатых страниц, который остаётся в ОЗУ и не записывается на диск." => {
            "Source: Windows Store Manager (NtQuerySystemInformation 109/22). Shows compressed page volume staying in RAM without writing to disk."
        }
        "Источник: EnumPageFilesW (точный занятый объём на диске). Скорость чтения и записи измеряется отдельно через ETW." => {
            "Source: EnumPageFilesW (exact used bytes on disk). Read and write rates are measured separately via ETW."
        }
        "Оценка (~): максимум из системного расчёта (Commit − ОЗУ − экономия сжатия − pagefile.sys) и суммы по процессам без Memory Compression ((Выделено − Частная ОЗУ) − сжатые исходные − pagefile.sys). Это обещанные, но не занятые страницы." => {
            "Estimate (~): max of system-wide (Commit − RAM − compression savings − pagefile.sys) and per-process sum excluding Memory Compression ((Committed − Private WS) − compressed original − pagefile.sys). Promised, untouched pages."
        }
        "В подкачке" => "In page file",
        "Пустой резерв" => "Unused reserve",
        "Сжато" => "Compressed",
        "Подкачка" => "Page file",
        "В ОЗУ (ожидание/измен.): {0}" => "In RAM (standby/modified): {0}",
        "В файле подкачки: {0}" => "In page file: {0}",
        "Всего выгружено (сжато + pagefile.sys): {0}" => {
            "Total paged out (compressed + pagefile.sys): {0}"
        }
        "Пустой резерв (Commit): {0}" => "Unused reserve (Commit): {0}",
        "Карта страниц недоступна для защищённого процесса." => {
            "Page map is unavailable for this protected process."
        }
        "По каждому доступному процессу TM читает карту страниц (QueryWorkingSetEx): отделяет ОЗУ, выгруженные страницы (сжатые и pagefile.sys) и пустой резерв. Когда заполнены и сжатие, и pagefile.sys, их соотношение внутри выгруженного помечается знаком ~." => {
            "For each accessible process, TM reads the page map (QueryWorkingSetEx) to separate RAM, paged-out pages (compressed and pagefile.sys), and unused reserve. When both compression and pagefile.sys are non-zero, the split within paged-out bytes is marked with ~."
        }
        "Показать или скрыть краткую подсказку по диагностике" => {
            "Show or hide a quick guide to memory diagnostics"
        }
        "Дефицит памяти · Возможны тормоза" => {
            "Memory shortage · Slowdowns possible"
        }
        "{0} Закройте тяжёлые вкладки или программы из списка «Куда ушла память?» ниже." => {
            "{0} Close heavy tabs or apps from \"Where did memory go?\" below."
        }
        "Повышенная нагрузка на память" => "Elevated memory pressure",
        "Свободного запаса осталось немного. Понаблюдайте за списком растущих приложений ниже." => {
            "Available headroom is getting low. Watch the growing apps list below."
        }
        "Заметная активность подкачки за последнюю минуту" => {
            "Notable page-file activity in the last minute"
        }
        "Пик обмена с pagefile.sys достиг {0} ({1} всплесков). Нажмите «Наибольший обмен» в журнале ниже." => {
            "Peak pagefile.sys I/O reached {0} ({1} bursts). Click \"Largest transfer\" in the journal below."
        }
        "Одно приложение быстро набирает память" => {
            "One app is rapidly growing in memory"
        }
        "Лидер роста — {0} ({1}). Проверьте, закрываются ли лишние вкладки или не утекает ли память." => {
            "Top grower — {0} ({1}). Check for extra tabs or a possible memory leak."
        }
        "Свободной ОЗУ сейчас {0}, обращений к подкачке за последнюю минуту {1}. Система работает спокойно." => {
            "Free RAM is {0} right now, page-file bursts in the last minute: {1}. System is running smoothly."
        }
        "не было" => "none",
        "почти не было ({0})" => "minimal ({0})",
        "Сборщик анализирует память в фоне. Предупреждение появляется после 10 секунд непрерывного дефицита." => {
            "The collector monitors memory in the background. Alerts appear after 10 seconds of continuous shortage."
        }
        "Память в норме · Утечек и тормозов не видно" => {
            "Memory healthy · No leaks or stalls detected"
        }
        "Как пользоваться диагностикой (простыми словами)" => {
            "How to use diagnostics (in plain terms)"
        }
        "1. Контроль нехватки" => "1. Shortage alerts",
        "Если ОЗУ или лимит Commit заполнены ≥ 95 % дольше 10 с, сверху появится предупреждение." => {
            "If RAM or Commit stays ≥ 95% full for over 10 s, a warning appears at the top."
        }
        "2. Поиск утечек памяти" => "2. Memory leak finder",
        "Сравнивает память программ за 1 мин, 5 мин или весь сбор и выделяет те, кто быстро растёт." => {
            "Compares app memory over 1 min, 5 min, or full capture and highlights fast growers."
        }
        "3. Чёрный ящик (Ctrl+Alt+F9)" => "3. Black box (Ctrl+Alt+F9)",
        "Сохраняет график ЦП, ОЗУ, дисков, GPU и подкачки за 15 с до и 15 с после тормоза." => {
            "Captures CPU, RAM, disks, GPU, and paging for 15 s before and 15 s after a stall."
        }
        "Свободно ОЗУ" => "Free RAM",
        " · сжато {0}" => " · compressed {0}",
        "Запас лимита (Commit)" => "Commit headroom",
        "Выделено {0} · подкачка {1}" => "Committed {0} · pagefile {1}",
        "Пик подкачки (60 с)" => "Paging peak (60 s)",
        "Тишина" => "Quiet",
        "Тишина · 0 Б/с" => "Quiet · 0 B/s",
        "Диск не тормозит из-за подкачки" => "Disk is idle for paging",
        "Всплесков за минуту: {0}" => "Bursts per minute: {0}",
        "Главный рост памяти" => "Top memory growth",
        "Стабильно" => "Stable",
        "За {0} роста нет" => "No growth in {0}",
        "Накапливаем данные…" => "Collecting data…",
        "1 мин" => "1 min",
        "5 мин" => "5 min",
        "Макс." => "Max",
        "За {0} сильнее всего вырос {1}: {2} выделенной памяти (в ОЗУ {3})." => {
            "Over {0}, {1} grew the most: {2} committed ({3} in RAM)."
        }
        "За {0} заметного роста памяти у приложений не обнаружено." => {
            "No notable app memory growth detected over {0}."
        }
        "Поиск приложения" => "Search app",
        "Только рост (+)" => "Growing only (+)",
        "Масштаб" => "Scale",
        "Новые PID" => "New PIDs",
        "↑ Растёт" => "↑ Growing",
        "↓ Освободил" => "↓ Freed",
        "+ Процессы" => "+ Processes",
        "Незначительно" => "Minor",
        "Выделено: {0} · В ОЗУ: {1} · Новых: {2}" => {
            "Committed: {0} · RAM: {1} · New: {2}"
        }
        "Изменение выделенной памяти: {0}" => "Committed delta: {0}",
        "Изменение в ОЗУ: {0}" => "RAM delta: {0}",
        "Текущая выделенная память: {0}" => "Current committed: {0}",
        "Текущая память в ОЗУ: {0}" => "Current RAM: {0}",
        "Новых процессов (PID): {0}" => "New processes (PID): {0}",
        "Журнал подкачки (последние 60 с)" => "Paging journal (last 60 s)",
        "Ожидание" => "Waiting",
        "Пик: {0}" => "Peak: {0}",
        "· Нажмите на график или выберите пик кнопкой ниже" => {
            "· Click the chart or pick a peak below"
        }
        "В этот момент обращений к pagefile.sys не было — память работала напрямую из ОЗУ." => {
            "No pagefile.sys activity at this moment — memory was served straight from RAM."
        }
        "Эпизод «Компьютер тормозит» (Чёрный ящик ±15 с)" => {
            "\"PC feels slow\" episode (Black box ±15 s)"
        }
        "Ctrl+Alt+F9 активна" => "Ctrl+Alt+F9 active",
        "Запись по кнопке" => "Button capture",
        "Нажмите Ctrl+Alt+F9 в любой момент (даже в игре или браузере) — TM сохранит ЦП, ОЗУ, диски, GPU и подкачку за 15 с до и 15 с после нажатия." => {
            "Press Ctrl+Alt+F9 anytime (even in a game or browser) — TM records CPU, RAM, disks, GPU, and paging for 15 s before and after."
        }
        "Записываются ЦП, ОЗУ, диски, GPU и подкачка за 15 секунд до и 15 секунд после нажатия кнопки. Системное сочетание Ctrl+Alt+F9 сейчас недоступно." => {
            "Records CPU, RAM, disks, GPU, and paging for 15 s before and after clicking. Global hotkey Ctrl+Alt+F9 is unavailable."
        }
        "Запись эпизода… ({0} с)" => "Recording episode… ({0} s)",
        "Открыть папку записей" => "Open recordings folder",
        "Сохраняется автоматически в %LOCALAPPDATA%\\TM-TaskManager\\Episodes (в окне показаны последние 8 записей)." => {
            "Auto-saved to %LOCALAPPDATA%\\TM-TaskManager\\Episodes (the window keeps the latest 8)."
        }
        "Пик ЦП" => "CPU peak",
        "Мин. свободно ОЗУ" => "Min free RAM",
        "Макс. отклик диска" => "Max disk latency",
        "Пик подкачки" => "Paging peak",
        "{0} мин {1} с" => "{0} min {1} s",
        "Все характеристики ({0})" => "All details ({0})",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detection_maps_primary_language_ids() {
        assert_eq!(Lang::from_lang_id(0x0419), Lang::Ru);
        assert_eq!(Lang::from_lang_id(0x0c19), Lang::Ru);
        assert_eq!(Lang::from_lang_id(0x0409), Lang::En);
        assert_eq!(Lang::from_lang_id(0x0809), Lang::En);
    }

    #[test]
    fn translation_falls_back_to_the_russian_source() {
        assert_eq!(translate_in(Lang::Ru, "Процессы"), "Процессы");
        assert_eq!(translate_in(Lang::En, "Процессы"), "Processes");
        assert_eq!(translate_in(Lang::En, "Температура"), "Temperature");
        assert_eq!(
            translate_in(Lang::En, "Непереведённая строка"),
            "Непереведённая строка"
        );
        assert_eq!(translate_in(Lang::En, ""), "");
    }

    #[test]
    fn formatted_templates_substitute_once_and_reorder() {
        assert_eq!(fmt_tr("Процессов: {0}", &["12".into()]), "Процессов: 12");
        assert_eq!(
            fmt_tr("Процессов: {0}", &["{1}12".into()]),
            "Процессов: {1}12"
        );
    }

    #[test]
    fn english_units_use_symbols_and_decimal_point() {
        assert_eq!(localize_units_in(Lang::En, "107,7 Вт".into()), "107.7 W");
        assert_eq!(localize_units_in(Lang::En, "5,33 ГГц".into()), "5.33 GHz");
        assert_eq!(localize_units_in(Lang::En, "1,5 МиБ/с".into()), "1.5 MiB/s");
        assert_eq!(localize_units_in(Lang::En, "48,00 Вт·ч".into()), "48.00 Wh");
        assert_eq!(localize_units_in(Lang::En, "12,000 В".into()), "12.000 V");
        assert_eq!(localize_units_in(Lang::Ru, "107,7 Вт".into()), "107,7 Вт");
    }
}
