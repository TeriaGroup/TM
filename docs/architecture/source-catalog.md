# Каталог исходников

Пути относительно корня репозитория. Назначение описано по именам модулей,
внутренним объявлениям и их месту в архитектуре; отдельная функция/ветка может
иметь более узкую семантику. `tests` — тесты, а не production-подсистема.

## Корень

| Путь | Назначение |
|---|---|
| `Cargo.toml` | Workspace, список пакетов, default member, общие версии/path dependencies |
| `Cargo.lock` | Зафиксированный граф Rust-зависимостей |
| `.gitignore` | Исключения Git |

## `crates/tm-core`

| Путь | Назначение |
|---|---|
| `Cargo.toml` | Manifest базовой библиотеки без внешних dependencies |
| `src/lib.rs` | ProcessKey/Reading/Row, sampler CPU, видимая сортировка и фильтр |
| `src/tests.rs` | Тесты базовых расчётов |
| `src/membench.rs` | Модель/реализация теста пропускной способности памяти |
| `src/membench/parallel.rs` | Параллельный вариант memory benchmark |

## `crates/tm-fluent`

| Путь | Назначение |
|---|---|
| `Cargo.toml` | egui и Windows-зависимости системной темы |
| `src/lib.rs` | Публичный фасад UI-ресурсов |
| `src/data.rs` | Утилиты данных/компоновки для UI |
| `src/palette.rs` | Palette и чтение/установка SystemLook |
| `src/search.rs` | Поле поиска |
| `src/typography.rs` | Шрифты и секционные заголовки |
| `src/widgets.rs` | Общие кнопки, переключатели, уведомления и другие controls |

## `crates/tm-ui`

Ресурсы `app.ico`, `app.png`, `app.manifest.in`, `app.rc`, `build.rs` задают
иконку, Windows manifest/resources и сборочные шаги.

### Корневые модули

| Путь | Назначение |
|---|---|
| `Cargo.toml` | Исполняемый пакет `task-manager`, UI/Windows/network dependencies |
| `src/main.rs` | Desktop root, запуск eframe, обработка кадра, маршрутизация действий |
| `src/worker.rs` | Фоновый monitor thread, команды, mailbox, COM lifetime |
| `src/shell.rs` | Shell state, навигация, страницы, общий интерфейс |
| `src/settings.rs` | Settings model, JSON persistence, preferences |
| `src/appearance.rs` | Native caption и appearance integration |
| `src/dialogs.rs` | UI диалогов и диспетчер подтверждённых действий |
| `src/export.rs` | CSV/TSV форматирование для clipboard/export |
| `src/hotspot_cli.rs` | Командный режим hotspot |
| `src/instance.rs` | Single-instance/elevation/relaunch helpers |
| `src/management.rs` | Административные страницы и фоновые задания |
| `src/measures.rs` | Форматирование единиц/категорий измерений |
| `src/performance.rs` | Performance UI, графики, snapshot history и инструментальные панели |
| `src/snapshots.rs` | UI/workbench снимков |
| `src/tray.rs` | Windows tray integration |
| `src/updates.rs` | UI orchestration автоматической/ручной проверки обновлений |

### Подмодули UI

| Путь/группа | Назначение |
|---|---|
| `src/appearance/caption.rs` | Native caption implementation; `tests.rs` — проверки |
| `src/dialogs/{gpu,native,placement,regression,worker}.rs` | GPU/native/placement диалоги, регрессии и диалоговая работа |
| `src/dialogs/gpu/tests.rs` | GPU dialog tests |
| `src/dialogs/placement/{editor,thread_table,tests}.rs` | Редактор/таблица affinity placement и тесты |
| `src/management/{history,jobs,pages,startup_page,table,regression}.rs` | История, job queue, страницы, startup UI, таблицы, регрессии |
| `src/management/history/{controls,regression,store}.rs` | Контролы/регрессии/хранилище истории |
| `src/management/startup_page/layout.rs` | Layout startup page |
| `src/management/table/{tests,widths}.rs` | Проверки таблиц и расчёт ширин |
| `src/measures/{category,tests}.rs` | Категоризация и тесты единиц измерения |
| `src/performance/{bench,chart,devices,diagnosis,disk_temperature,graphics_test,help,hotspot,interactions,lab,modules,paging,profile,sample_plot,stress}.rs` | Основные панели performance UI: benchmark, графики, устройства, диагноз, диски, графический тест, справка, hotspot, lab, модули, paging, профили, plot и stress |
| `src/performance/bench/{scenarios,trial,tests}.rs` | Сценарии, trial и тесты CPU/benchmark UI |
| `src/performance/diagnosis/{episode,growth,view,tests}.rs` | Хранение/анализ episode, отображение и тесты |
| `src/performance/graphics_test/soak.rs` | Длительный graphics soak UI |
| `src/performance/help/topics.rs` | Каталог тем справки |
| `src/performance/modules/{board,controller,inventory,tests}.rs` | Модули устройств: платы, управление, inventory и тесты |
| `src/performance/modules/board/tests.rs` | Board module tests |
| `src/performance/paging/processes.rs` | Список/представление paging-процессов |
| `src/settings/page.rs` | UI настроек |
| `src/shell/{analytics,header,icons,library,palette,preferences,process,query,resources,rows,workspace}.rs` | Подсистемы shell: analytics, header, icons, UI library, palette/preferences, процессы, поиск, ресурсы, строки и workspace |
| `src/shell/analytics/tests.rs` | Analytics tests |
| `src/shell/process/placement_test.rs` | Process placement UI test/helpers |
| `src/shell/resources/cpu.rs` | CPU resource view |
| `src/shell/rows/{lineage,tests}.rs` | Родословная/идентификация строк и тесты |
| `src/shell/tests.rs`, `src/shell/tests/*.rs` | Shell-тесты ветвления, диагностики, fluent, регрессий, selection, routes, viewport и workspace |
| `src/snapshots/{model,review,table,tests}.rs` | Модель, review/table UI и тесты снимков |
| `src/updates/{credentials,github,package}.rs` | Креденшелы, GitHub releases API, проверка/скачивание/запуск update package |
| `src/updates/github/tests.rs` | Тесты GitHub release logic |

## `crates/tm-windows`

`src/lib.rs` объявляет API платформы: `details`, `installation`, `management`,
`performance`; `publication` остаётся внутренним. Главные поверхности:

| Путь | Назначение |
|---|---|
| `Cargo.toml` | Windows crate, `rlib` + `cdylib`, native/vendor dependencies |
| `src/lib.rs` | Публичная поверхность, Windows time formatting |
| `src/details.rs` | Process enumeration/identity/memory/actions (рядом есть `details/`) |
| `src/installation.rs` | Состояние/политика установки |
| `src/management.rs` | Публичная поверхность управления системой |
| `src/performance.rs` | Snapshot/resources/monitor и экспорт performance подсистем |
| `src/publication.rs` | Внутренняя публикация данных helper/vendor источников |
| `src/tests.rs` | Базовые crate tests |
| `tests/startup_lifecycle.rs` | Integration-тест жизненного цикла startup |

### `details/`

| Файл/группа | Назначение |
|---|---|
| `details/{actions,activity,affinity,cpu_load,disks,extra,gpu_preference,metadata,network,system,virtualization,waits}.rs` | Детали процессов: действия, активность/ожидания, affinity, CPU load, диски, дополнительная информация, GPU preference, metadata, network, system и virtualization |
| `details/actions/desktop.rs`, `actions/desktop/tests.rs` | Desktop actions и тесты |
| `details/affinity/{threads,topology,tests,live_test}.rs` | Потоки, topology и affinity tests |
| `details/cpu_load/{scheduler,service,trace,tests}.rs` | Scheduler/service/trace и тесты CPU load |
| `details/disks/{page_io,publication}.rs` | Page I/O и публикация disk counters |
| `details/gpu_preference/{app,registry.rs}` | Приложения и registry GPU preference |
| `details/gpu_preference/registry/tests.rs` | Registry tests |

### `management/`

| Файл/группа | Назначение |
|---|---|
| `management/{network_history,services,sessions,startup}.rs` | История сети, службы, пользовательские сеансы и startup entries |
| `management/startup/{changes,impact,packaged,target}.rs` | Изменения startup, оценка воздействия, packaged apps и цели запуска |

### `performance/`

| Файл/группа | Назначение |
|---|---|
| `performance/{battery,benchmark,devices,diagnostics,driver,extra,graphics,hardware,hotspot,memory,paging,pcie,pdh,pnp,scene_bench,storage,stress,thermal,usb}.rs` | Сбор батареи, benchmark, устройств, диагностики, драйверов, GPU/thermal/hardware, memory/paging, PCIe/PDH/PnP, storage/stress/USB |
| `performance/battery/{driver,tests}.rs` | Battery driver и тесты |
| `performance/devices/{capabilities,identity}.rs` | Идентификация устройств и возможности |
| `performance/devices/capabilities/{directx,opencl,vulkan}.rs` | Проверка DirectX/OpenCL/Vulkan возможностей |
| `performance/extra/wddm.rs` | Дополнительные WDDM данные |
| `performance/hardware/identity.rs` | Hardware identity |
| `performance/memory/{cpuz,spd}.rs` | Источники CPU-Z и SPD memory info |
| `performance/scene_bench/{renderer,soak}.rs`, `scene_bench/{scene,vram}.hlsl` | Scene renderer/soak и GPU shaders |
| `performance/scene_bench/soak/{display,memory,window}.rs` | Подсистемы длительного scene test |
| `performance/storage/{inventory,sensors,smart,temperature}.rs` | Инвентаризация, сенсоры, SMART, температура накопителей |
| `performance/storage/sensors/tests.rs` | Storage sensor tests |
| `performance/stress/{disk,host}.rs` | Disk/host stress routines |
| `performance/thermal/{hwinfo,publisher,vendors}.rs` | HWiNFO mapping, публикация thermal данных и vendor adapters |
| `performance/thermal/hwinfo/{mapping,tests}.rs` | HWiNFO mapping и тесты |
| `performance/thermal/publisher/{die,fresh,ram}.rs` | Публикация die/freshness/RAM значений |
| `performance/thermal/publisher/fresh/tests.rs` | Freshness tests |
| `performance/thermal/vendors/{adl_profile,adlx,igcl,intel,nvapi,odn}.rs` | AMD/Intel/NVIDIA vendor integrations |
| `performance/thermal/vendors/adlx/sam.rs` | ADLX SAM |
| `performance/thermal/vendors/igcl/tests.rs` | IGCL tests |
| `performance/thermal/vendors/nvapi/{power,profile,sensors}.rs` | NVAPI power/profile/sensors |

## `hardware/` — C# helper

| Путь | Назначение |
|---|---|
| `Collector.cs` | Жизненный цикл/сбор helper |
| `Host.cs` | Контекст host/сенсоров |
| `CpuEndpoint.cs`, `PagingEndpoint.cs`, `SensorEndpoint.cs` | Named endpoints для CPU, paging и сенсорных данных |
| `SensorWire.cs` | Wire/serialization contract сенсоров |
| `MemoryInventory.cs`, `DimmVoltage.cs` | Инвентаризация памяти и DIMM voltage |
| `NvidiaModule.cs`, `NvidiaThermals.cs` | Nvidia module и thermal readings |
| `PawnSensorModule.cs` | PawnIO sensor module integration |
| `RyzenClocks.cs`, `RyzenTimings.cs` | Ryzen clocks и timings |
| `tests/Contract.cs`, `tests/HotspotFixture.cs` | Helper protocol contract и hotspot fixture |

## `packaging/` и start menu

| Путь | Назначение |
|---|---|
| `packaging/build.py` | Оркестрация Windows release/installer, hash-проверка assets, C#/WiX builds |
| `packaging/product.wxs`, `bundle.wxs` | MSI product и bootstrapper bundle |
| `packaging/setup-theme.xml`, `setup.ru.wxl`, `notice.ru.rtf.in` | Installer appearance, русские строки и notice template |
| `packaging/THIRD-PARTY.txt` | Сторонние компоненты/лицензии |
| `packaging/start-menu/product.wxs` | MSI для start-menu launcher |
| `packaging/start-menu/Launcher.cs` | Launcher |
| `packaging/start-menu/Configure.cs` | UI выбора конфигурации меню |
| `packaging/start-menu/Contract.cs` | Контрактные тесты C# |
| `packaging/start-menu/guard/Cargo.toml` | Manifest MSI guard DLL |
| `guard/src/lib.rs` | Exported MSI action и проверка shortcut ownership |
| `guard/src/system_route.rs` | Выбор безопасного системного маршрута |
| `guard/src/tests.rs` | Guard tests |

## Полный перечень файлов первого уровня исходников

Ниже — полный инвентарный снимок (262 файлов в crates/, hardware/, packaging/). Описание роли каждой группы и модулей дано выше; тестовые файлы проверяют соответствующий соседний модуль. Этот список позволяет обнаружить файл, даже если его подмодуль подключён условно.

- `crates/tm-core/Cargo.toml`
- `crates/tm-core/src/lib.rs`
- `crates/tm-core/src/membench.rs`
- `crates/tm-core/src/membench/parallel.rs`
- `crates/tm-core/src/tests.rs`
- `crates/tm-fluent/Cargo.toml`
- `crates/tm-fluent/src/data.rs`
- `crates/tm-fluent/src/lib.rs`
- `crates/tm-fluent/src/palette.rs`
- `crates/tm-fluent/src/search.rs`
- `crates/tm-fluent/src/typography.rs`
- `crates/tm-fluent/src/widgets.rs`
- `crates/tm-ui/app.ico`
- `crates/tm-ui/app.manifest.in`
- `crates/tm-ui/app.png`
- `crates/tm-ui/app.rc`
- `crates/tm-ui/build.rs`
- `crates/tm-ui/Cargo.toml`
- `crates/tm-ui/src/appearance.rs`
- `crates/tm-ui/src/appearance/caption.rs`
- `crates/tm-ui/src/appearance/caption/tests.rs`
- `crates/tm-ui/src/dialogs.rs`
- `crates/tm-ui/src/dialogs/gpu.rs`
- `crates/tm-ui/src/dialogs/gpu/tests.rs`
- `crates/tm-ui/src/dialogs/native.rs`
- `crates/tm-ui/src/dialogs/placement.rs`
- `crates/tm-ui/src/dialogs/placement/editor.rs`
- `crates/tm-ui/src/dialogs/placement/tests.rs`
- `crates/tm-ui/src/dialogs/placement/thread_table.rs`
- `crates/tm-ui/src/dialogs/regression.rs`
- `crates/tm-ui/src/dialogs/worker.rs`
- `crates/tm-ui/src/export.rs`
- `crates/tm-ui/src/hotspot_cli.rs`
- `crates/tm-ui/src/instance.rs`
- `crates/tm-ui/src/main.rs`
- `crates/tm-ui/src/management.rs`
- `crates/tm-ui/src/management/history.rs`
- `crates/tm-ui/src/management/history/controls.rs`
- `crates/tm-ui/src/management/history/regression.rs`
- `crates/tm-ui/src/management/history/store.rs`
- `crates/tm-ui/src/management/jobs.rs`
- `crates/tm-ui/src/management/pages.rs`
- `crates/tm-ui/src/management/regression.rs`
- `crates/tm-ui/src/management/startup_page.rs`
- `crates/tm-ui/src/management/startup_page/layout.rs`
- `crates/tm-ui/src/management/table.rs`
- `crates/tm-ui/src/management/table/tests.rs`
- `crates/tm-ui/src/management/table/widths.rs`
- `crates/tm-ui/src/measures.rs`
- `crates/tm-ui/src/measures/category.rs`
- `crates/tm-ui/src/measures/tests.rs`
- `crates/tm-ui/src/performance.rs`
- `crates/tm-ui/src/performance/bench.rs`
- `crates/tm-ui/src/performance/bench/scenarios.rs`
- `crates/tm-ui/src/performance/bench/tests.rs`
- `crates/tm-ui/src/performance/bench/trial.rs`
- `crates/tm-ui/src/performance/chart.rs`
- `crates/tm-ui/src/performance/devices.rs`
- `crates/tm-ui/src/performance/diagnosis.rs`
- `crates/tm-ui/src/performance/diagnosis/episode.rs`
- `crates/tm-ui/src/performance/diagnosis/growth.rs`
- `crates/tm-ui/src/performance/diagnosis/tests.rs`
- `crates/tm-ui/src/performance/diagnosis/view.rs`
- `crates/tm-ui/src/performance/disk_temperature.rs`
- `crates/tm-ui/src/performance/graphics_test.rs`
- `crates/tm-ui/src/performance/graphics_test/soak.rs`
- `crates/tm-ui/src/performance/help.rs`
- `crates/tm-ui/src/performance/help/topics.rs`
- `crates/tm-ui/src/performance/hotspot.rs`
- `crates/tm-ui/src/performance/interactions.rs`
- `crates/tm-ui/src/performance/lab.rs`
- `crates/tm-ui/src/performance/modules.rs`
- `crates/tm-ui/src/performance/modules/board.rs`
- `crates/tm-ui/src/performance/modules/board/tests.rs`
- `crates/tm-ui/src/performance/modules/controller.rs`
- `crates/tm-ui/src/performance/modules/inventory.rs`
- `crates/tm-ui/src/performance/modules/tests.rs`
- `crates/tm-ui/src/performance/paging.rs`
- `crates/tm-ui/src/performance/paging/processes.rs`
- `crates/tm-ui/src/performance/profile.rs`
- `crates/tm-ui/src/performance/regression.rs`
- `crates/tm-ui/src/performance/sample_plot.rs`
- `crates/tm-ui/src/performance/stress.rs`
- `crates/tm-ui/src/settings.rs`
- `crates/tm-ui/src/settings/page.rs`
- `crates/tm-ui/src/shell.rs`
- `crates/tm-ui/src/shell/analytics.rs`
- `crates/tm-ui/src/shell/analytics/tests.rs`
- `crates/tm-ui/src/shell/header.rs`
- `crates/tm-ui/src/shell/icons.rs`
- `crates/tm-ui/src/shell/library.rs`
- `crates/tm-ui/src/shell/palette.rs`
- `crates/tm-ui/src/shell/preferences.rs`
- `crates/tm-ui/src/shell/process.rs`
- `crates/tm-ui/src/shell/process/placement_test.rs`
- `crates/tm-ui/src/shell/query.rs`
- `crates/tm-ui/src/shell/resources.rs`
- `crates/tm-ui/src/shell/resources/cpu.rs`
- `crates/tm-ui/src/shell/rows.rs`
- `crates/tm-ui/src/shell/rows/lineage.rs`
- `crates/tm-ui/src/shell/rows/tests.rs`
- `crates/tm-ui/src/shell/tests.rs`
- `crates/tm-ui/src/shell/tests/branches.rs`
- `crates/tm-ui/src/shell/tests/diagnostics.rs`
- `crates/tm-ui/src/shell/tests/fluent.rs`
- `crates/tm-ui/src/shell/tests/regression.rs`
- `crates/tm-ui/src/shell/tests/selection_clip.rs`
- `crates/tm-ui/src/shell/tests/snapshot_routes.rs`
- `crates/tm-ui/src/shell/tests/viewport_matrix.rs`
- `crates/tm-ui/src/shell/tests/workspace.rs`
- `crates/tm-ui/src/shell/workspace.rs`
- `crates/tm-ui/src/snapshots.rs`
- `crates/tm-ui/src/snapshots/model.rs`
- `crates/tm-ui/src/snapshots/review.rs`
- `crates/tm-ui/src/snapshots/table.rs`
- `crates/tm-ui/src/snapshots/tests.rs`
- `crates/tm-ui/src/tray.rs`
- `crates/tm-ui/src/updates.rs`
- `crates/tm-ui/src/updates/credentials.rs`
- `crates/tm-ui/src/updates/github.rs`
- `crates/tm-ui/src/updates/github/tests.rs`
- `crates/tm-ui/src/updates/package.rs`
- `crates/tm-ui/src/worker.rs`
- `crates/tm-windows/Cargo.toml`
- `crates/tm-windows/src/details.rs`
- `crates/tm-windows/src/details/actions.rs`
- `crates/tm-windows/src/details/actions/desktop.rs`
- `crates/tm-windows/src/details/actions/desktop/tests.rs`
- `crates/tm-windows/src/details/activity.rs`
- `crates/tm-windows/src/details/affinity.rs`
- `crates/tm-windows/src/details/affinity/live_test.rs`
- `crates/tm-windows/src/details/affinity/tests.rs`
- `crates/tm-windows/src/details/affinity/threads.rs`
- `crates/tm-windows/src/details/affinity/topology.rs`
- `crates/tm-windows/src/details/cpu_load.rs`
- `crates/tm-windows/src/details/cpu_load/scheduler.rs`
- `crates/tm-windows/src/details/cpu_load/service.rs`
- `crates/tm-windows/src/details/cpu_load/tests.rs`
- `crates/tm-windows/src/details/cpu_load/trace.rs`
- `crates/tm-windows/src/details/disks.rs`
- `crates/tm-windows/src/details/disks/page_io.rs`
- `crates/tm-windows/src/details/disks/publication.rs`
- `crates/tm-windows/src/details/extra.rs`
- `crates/tm-windows/src/details/gpu_preference.rs`
- `crates/tm-windows/src/details/gpu_preference/app.rs`
- `crates/tm-windows/src/details/gpu_preference/registry.rs`
- `crates/tm-windows/src/details/gpu_preference/registry/tests.rs`
- `crates/tm-windows/src/details/metadata.rs`
- `crates/tm-windows/src/details/network.rs`
- `crates/tm-windows/src/details/system.rs`
- `crates/tm-windows/src/details/virtualization.rs`
- `crates/tm-windows/src/details/waits.rs`
- `crates/tm-windows/src/installation.rs`
- `crates/tm-windows/src/lib.rs`
- `crates/tm-windows/src/management.rs`
- `crates/tm-windows/src/management/network_history.rs`
- `crates/tm-windows/src/management/services.rs`
- `crates/tm-windows/src/management/sessions.rs`
- `crates/tm-windows/src/management/startup.rs`
- `crates/tm-windows/src/management/startup/changes.rs`
- `crates/tm-windows/src/management/startup/impact.rs`
- `crates/tm-windows/src/management/startup/packaged.rs`
- `crates/tm-windows/src/management/startup/target.rs`
- `crates/tm-windows/src/performance.rs`
- `crates/tm-windows/src/performance/battery.rs`
- `crates/tm-windows/src/performance/battery/driver.rs`
- `crates/tm-windows/src/performance/battery/tests.rs`
- `crates/tm-windows/src/performance/benchmark.rs`
- `crates/tm-windows/src/performance/devices.rs`
- `crates/tm-windows/src/performance/devices/capabilities.rs`
- `crates/tm-windows/src/performance/devices/capabilities/directx.rs`
- `crates/tm-windows/src/performance/devices/capabilities/opencl.rs`
- `crates/tm-windows/src/performance/devices/capabilities/vulkan.rs`
- `crates/tm-windows/src/performance/devices/identity.rs`
- `crates/tm-windows/src/performance/diagnostics.rs`
- `crates/tm-windows/src/performance/driver.rs`
- `crates/tm-windows/src/performance/extra.rs`
- `crates/tm-windows/src/performance/extra/wddm.rs`
- `crates/tm-windows/src/performance/graphics.rs`
- `crates/tm-windows/src/performance/hardware.rs`
- `crates/tm-windows/src/performance/hardware/identity.rs`
- `crates/tm-windows/src/performance/hotspot.rs`
- `crates/tm-windows/src/performance/memory.rs`
- `crates/tm-windows/src/performance/memory/cpuz.rs`
- `crates/tm-windows/src/performance/memory/spd.rs`
- `crates/tm-windows/src/performance/paging.rs`
- `crates/tm-windows/src/performance/pcie.rs`
- `crates/tm-windows/src/performance/pdh.rs`
- `crates/tm-windows/src/performance/pnp.rs`
- `crates/tm-windows/src/performance/scene_bench.rs`
- `crates/tm-windows/src/performance/scene_bench/renderer.rs`
- `crates/tm-windows/src/performance/scene_bench/scene.hlsl`
- `crates/tm-windows/src/performance/scene_bench/soak.rs`
- `crates/tm-windows/src/performance/scene_bench/soak/display.rs`
- `crates/tm-windows/src/performance/scene_bench/soak/memory.rs`
- `crates/tm-windows/src/performance/scene_bench/soak/window.rs`
- `crates/tm-windows/src/performance/scene_bench/vram.hlsl`
- `crates/tm-windows/src/performance/storage.rs`
- `crates/tm-windows/src/performance/storage/inventory.rs`
- `crates/tm-windows/src/performance/storage/sensors.rs`
- `crates/tm-windows/src/performance/storage/sensors/tests.rs`
- `crates/tm-windows/src/performance/storage/smart.rs`
- `crates/tm-windows/src/performance/storage/temperature.rs`
- `crates/tm-windows/src/performance/stress.rs`
- `crates/tm-windows/src/performance/stress/disk.rs`
- `crates/tm-windows/src/performance/stress/host.rs`
- `crates/tm-windows/src/performance/thermal.rs`
- `crates/tm-windows/src/performance/thermal/hwinfo.rs`
- `crates/tm-windows/src/performance/thermal/hwinfo/mapping.rs`
- `crates/tm-windows/src/performance/thermal/hwinfo/tests.rs`
- `crates/tm-windows/src/performance/thermal/publisher.rs`
- `crates/tm-windows/src/performance/thermal/publisher/die.rs`
- `crates/tm-windows/src/performance/thermal/publisher/fresh.rs`
- `crates/tm-windows/src/performance/thermal/publisher/fresh/tests.rs`
- `crates/tm-windows/src/performance/thermal/publisher/ram.rs`
- `crates/tm-windows/src/performance/thermal/vendors.rs`
- `crates/tm-windows/src/performance/thermal/vendors/adl_profile.rs`
- `crates/tm-windows/src/performance/thermal/vendors/adlx.rs`
- `crates/tm-windows/src/performance/thermal/vendors/adlx/sam.rs`
- `crates/tm-windows/src/performance/thermal/vendors/igcl.rs`
- `crates/tm-windows/src/performance/thermal/vendors/igcl/tests.rs`
- `crates/tm-windows/src/performance/thermal/vendors/intel.rs`
- `crates/tm-windows/src/performance/thermal/vendors/nvapi.rs`
- `crates/tm-windows/src/performance/thermal/vendors/nvapi/power.rs`
- `crates/tm-windows/src/performance/thermal/vendors/nvapi/profile.rs`
- `crates/tm-windows/src/performance/thermal/vendors/nvapi/sensors.rs`
- `crates/tm-windows/src/performance/thermal/vendors/odn.rs`
- `crates/tm-windows/src/performance/usb.rs`
- `crates/tm-windows/src/publication.rs`
- `crates/tm-windows/src/tests.rs`
- `crates/tm-windows/tests/fixtures/DesktopChild.cs`
- `crates/tm-windows/tests/startup_lifecycle.rs`
- `hardware/Collector.cs`
- `hardware/CpuEndpoint.cs`
- `hardware/DimmVoltage.cs`
- `hardware/Host.cs`
- `hardware/MemoryInventory.cs`
- `hardware/NvidiaModule.cs`
- `hardware/NvidiaThermals.cs`
- `hardware/PagingEndpoint.cs`
- `hardware/PawnSensorModule.cs`
- `hardware/RyzenClocks.cs`
- `hardware/RyzenTimings.cs`
- `hardware/SensorEndpoint.cs`
- `hardware/SensorWire.cs`
- `hardware/tests/Contract.cs`
- `hardware/tests/HotspotFixture.cs`
- `packaging/build.py`
- `packaging/bundle.wxs`
- `packaging/notice.ru.rtf.in`
- `packaging/product.wxs`
- `packaging/setup-theme.xml`
- `packaging/setup.ru.wxl`
- `packaging/start-menu/Configure.cs`
- `packaging/start-menu/Contract.cs`
- `packaging/start-menu/guard/Cargo.toml`
- `packaging/start-menu/guard/src/lib.rs`
- `packaging/start-menu/guard/src/system_route.rs`
- `packaging/start-menu/guard/src/tests.rs`
- `packaging/start-menu/Launcher.cs`
- `packaging/start-menu/product.wxs`
- `packaging/THIRD-PARTY.txt`
