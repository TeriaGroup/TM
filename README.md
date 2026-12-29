**🇬🇧 English** | [🇷🇺 Русский](README.ru.md)

# TM

A task manager and hardware monitor for Windows x64, written in Rust.

TM shows processes and devices in one window. Per process it reports CPU, memory, disk, network and GPU load. For devices it draws charts with history and shows specifications and sensors: temperatures, power draw, voltages, frequencies and fans. The `TMHardwareSensors` service collects hardware sensors through the PawnIO driver. If a sensor stops responding, TM shows a dash instead of a stale value.

## Features

- **Processes.** Search, grouping and details for the selected process. Before terminating a process, TM rechecks its PID and creation time.
- **Devices.** Cards for the CPU, memory, graphics cards, disks, network adapters and batteries, with charts and measurement history.
- **Storage and memory.** SMART data, disk temperatures, RAM modules and SPD profiles, page files, and a log of memory shortage episodes.
- **Battery.** Remaining energy, full-charge capacity, design capacity, wear, charge cycles, manufacture date, serial number and temperature.
- **Tests.** Memory and cache speed, the TM 3D v1 benchmark, a 4K load with VRAM verification and a visible scene, and 13 stress tests for the CPU, RAM, GPU and disk. Tests run one at a time or as a series. Progress, results and a copyable report stay in the window.
- **Updates.** The installed copy checks GitHub releases and can update itself when TM closes.
- **Languages.** Bilingual interface (English & Russian) with automatic detection from Windows language settings or manual switching in Settings.

## Installation

Download `TM-Setup.exe` from the [GitHub releases page](https://github.com/TeriaGroup/TM/releases/latest/download/TM-Setup.exe).

The installer sets up TM for all users, the `TMHardwareSensors` service and the PawnIO driver. The service collects hardware sensors and also precise per-process CPU, network and paging measurements.

On a clean install, the "Make TM the system task manager for all users" checkbox comes pre-checked when the system launch slot is free. You can clear it. On upgrade, TM keeps the previous choice.

PawnIO talks to hardware directly. A driver and hardware mismatch can end in a blue screen (BSOD).

Settings live in `%LOCALAPPDATA%\TM-TaskManager\settings.json`.

## Building

You need Windows x64, Rust with edition 2024 support, MSVC, Python 3.11 or newer, the .NET SDK for building, and .NET Framework.

```powershell
cargo run -p tm-ui
cargo test --workspace --locked
python packaging/build.py --offline
```

The script writes the installer to `target/release/TM-Setup.exe`. The `--offline` flag takes resources from a ready cache and verifies their SHA-256 checksums. Without it, the script downloads missing resources itself.

## Project layout

| Package | Role |
|---|---|
| `tm-ui` | The `task-manager` application: interface, pages, charts and commands |
| `tm-windows` | Windows data collection: processes, devices, sensors, service and diagnostics |
| `tm-core` | Process models, CPU load sampling and the memory test |
| `tm-fluent` | Shared widgets, interface theme and palette |
| `packaging/start-menu/guard` | Installer DLL with Start menu shortcut checks |
| `hardware/*.cs` | C# sources of the sensor service |
