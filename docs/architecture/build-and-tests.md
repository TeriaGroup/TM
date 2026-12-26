# Сборка, проверка и упаковка

## Требования, видимые в проекте

- Rust toolchain, поддерживающий edition 2024 и lockfile.
- Основной продукт рассчитан на Windows x64; зависимости используют Windows
  APIs.
- Для полного установщика требуются .NET Framework 4.x `csc.exe`, `dotnet`,
  WiX 5.0.2 и перечисленные в `packaging/build.py` ресурсы.
- Packaging извлекает release-read token только из env var или DPAPI-файла,
  если он присутствует; не помещайте секрет в документацию/логи.

## Cargo

```powershell
cargo check --workspace --locked
cargo test --workspace --locked
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --locked
```

Команды выше — стандартные Cargo-проверки workspace; некоторые пакеты или
интеграционные тесты требуют Windows target/runtime. Для обычной разработки
`cargo run -p tm-ui` использует default member. Запуск и проверка полного
установщика требуют Windows x64.

## Установочный пакет

```powershell
python packaging/build.py
python packaging/build.py --offline
```

Offline вариант требует уже закешированные, проверенные по hash assets и WiX.
Сборочный скрипт пишет результат в `target/release/TM-Setup.exe`, а промежуточные
Cargo-артефакты — в `target/` (либо каталог из `CARGO_TARGET_DIR`).

## Что проверяет тестовая структура

- `tm-core/src/tests.rs`, `membench` tests: вычисления/табличная логика.
- `tm-windows/src/**/tests.rs` и `tests/startup_lifecycle.rs`: контракты
  платформенных функций и lifecycle.
- `tm-ui/src/**/tests.rs`: shell, таблицы, настройки/страницы, регрессии UI
  и вспомогательные алгоритмы.
- `hardware/tests`: contract для C# helper и hotspot fixture.
- `packaging/start-menu/Contract.cs`: контракт инсталляционных действий.
- `packaging/start-menu/guard/src/tests.rs`: проверка registry/shortcut routing.

Успешная компиляция не означает, что физическое устройство предоставляет
датчики или что vendor SDK присутствует. Эти сценарии следует проверять на
подходящем Windows-хосте отдельно.
