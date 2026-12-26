//! Only the TM publisher can produce these data. A reader requests a refresh by setting an event;
//! neither the shared section nor the refresh event accepts a device command or address.
use super::{Kind, Resource, Unit};
use crate::i18n::tr;
use crate::performance::{
    hotspot::{ServiceState, millis as now},
    memory::spd,
};
use crate::publication::request;
use serde::Deserialize;
use std::{
    os::windows::process::CommandExt,
    process::{Child, Command, Stdio},
    sync::Arc,
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::ERROR_ACCESS_DENIED, System::Threading::CREATE_NO_WINDOW, UI::Shell::IsUserAnAdmin,
};
const CAP: usize = 128 * 1024;
const GLOBAL: &str = r"Global\Dufa.TM.Sensors.v1";
mod die;
mod fresh;
mod ram;
#[derive(Deserialize, Clone, PartialEq)]
struct Dump {
    slot: String,
    hex: String,
}
#[derive(Deserialize)]
struct Channel {
    owner: String,
    key: String,
    device: String,
    name: String,
    unit: String,
    value: f64,
}
#[derive(Deserialize)]
struct Frame {
    version: u32,
    stamp: u64,
    mode: String,
    memory: String,
    #[serde(default)]
    nvidia: Option<String>,
    #[serde(default)]
    nvidia_error: i32,
    #[serde(default)]
    hotspots: Option<Vec<die::Packet>>,
    #[serde(default)]
    nvidia_probed: Vec<String>,
    channels: Vec<Channel>,
    spd: Vec<Dump>,
    #[serde(default)]
    inventory_stamp: u64,
    #[serde(default)]
    memory_sample_ms: Option<u64>,
}
fn parse(bytes: &[u8], at: u64) -> Option<Frame> {
    decode(bytes, at).filter(|f| at - f.stamp <= 10_000)
}
fn decode(bytes: &[u8], at: u64) -> Option<Frame> {
    if bytes.len() > CAP - 8 {
        return None;
    }
    let f: Frame = serde_json::from_slice(bytes).ok()?;
    (f.version == 1
        && f.stamp != 0
        && f.stamp <= at
        && f.channels.len() <= 384
        && f.spd.len() <= 32
        && f.nvidia_probed.len() <= 32
        && f.hotspots.as_ref().is_none_or(|v| v.len() <= 32)
        && matches!(
            f.mode.as_str(),
            "driver" | "user" | "driver-missing" | "unavailable"
        ))
    .then_some(f)
}
fn snapshot(name: &str) -> Option<(u32, Vec<u8>)> {
    crate::publication::snapshot(name, CAP)
}
#[derive(Default)]
pub(in crate::performance) struct Reader {
    child: Option<Child>,
    retry: Option<Instant>,
    service_state: Option<(Instant, ServiceState)>,
    last: Vec<Dump>,
    modules: Arc<[spd::Module]>,
}
impl Reader {
    fn stop_child(&mut self) {
        if let Some(mut c) = self.child.take() {
            let _ = c.kill();
            let _ = c.wait();
        }
    }
    fn portable(&mut self) -> &'static str {
        if let Some(c) = &mut self.child {
            if matches!(c.try_wait(), Ok(None)) {
                return "Встроенный сборщик запускается.";
            }
            self.child = None;
        }
        if self
            .retry
            .is_some_and(|t| t.elapsed() < Duration::from_secs(12))
        {
            return "Ожидание встроенного сборщика TM.";
        }
        self.retry = Some(Instant::now());
        let Some(dir) = std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(|p| p.join("sensors")))
        else {
            return "Не найден компонент датчиков TM.";
        };
        let exe = dir.join("TM.Hardware.exe");
        if !exe.is_file() {
            return "Компонент датчиков входит в установщик TM.";
        }
        if unsafe { IsUserAnAdmin() } != 0 {
            let installed = super::program_files()
                .and_then(|p| p.canonicalize().ok())
                .map(|p| p.join(r"TM Task Manager\sensors\TM.Hardware.exe"));
            if installed.is_none() || exe.canonicalize().ok() != installed {
                return "Для повышенного режима требуется установленный компонент TM.";
            }
        }
        self.child = Command::new(exe)
            .current_dir(dir)
            .arg("--user")
            .arg(std::process::id().to_string())
            .creation_flags(CREATE_NO_WINDOW)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .ok();
        "Запускается компонент датчиков TM."
    }
    fn unavailable(&mut self, error: &std::io::Error) -> &'static str {
        if error.raw_os_error() == Some(ERROR_ACCESS_DENIED as i32) {
            return "Windows отказала в доступе к каналу службы датчиков TM.";
        }
        let at = Instant::now();
        let state = match self.service_state {
            Some((prior, state)) if at.duration_since(prior) < Duration::from_secs(5) => state,
            _ => {
                let state = ServiceState::read("TMHardwareSensors");
                self.service_state = Some((at, state));
                state
            }
        };
        match state {
            ServiceState::Running => {
                "Служба датчиков TM запущена, но канал аппаратных датчиков не отвечает."
            }
            ServiceState::Stopped => "Служба датчиков TM остановлена.",
            ServiceState::Starting => "Служба датчиков TM запускается.",
            ServiceState::NotInstalled => {
                "Служба датчиков не установлена. Показания ЦП и SPD доступны через TM-Setup.exe."
            }
            _ => "Нет связи со службой датчиков TM.",
        }
    }
    pub(super) fn sample(&mut self, resources: &mut [Resource]) {
        let local = format!(r"Local\Dufa.TM.Sensors.v1.{}", std::process::id());
        let refresh = request(GLOBAL);
        let global = refresh.is_ok();
        let collector = match refresh {
            Ok(()) => "Ожидание снимка службы датчиков TM.",
            Err(error) => self.unavailable(&error),
        };
        let t = now();
        let (desktop, gpu_status) = if request(&local).is_ok() {
            (
                snapshot(&local).and_then(|(_, b)| parse(&b, t)),
                "Ожидание снимка GPU.",
            )
        } else {
            (None, self.portable())
        };
        let desktop = desktop.filter(|f| f.mode == "user");
        let gpu_status = if desktop.is_some() {
            "Встроенный сборщик TM · драйвер GPU"
        } else {
            gpu_status
        };
        for r in resources.iter_mut() {
            if die::eligible(r) {
                r.diagnostics.gpu_thermal_note = if global {
                    "Расширенные термодатчики NVIDIA: ожидается свежий снимок службы."
                } else {
                    "Нет связи со службой TM. Для автономного чтения hotspot на поддерживаемых NVIDIA установите TM с драйвером PawnIO из TM-Setup.exe."
                };
            }
            r.diagnostics.collector = if r.kind == Kind::Gpu {
                gpu_status
            } else {
                collector
            };
            if r.kind == Kind::Memory && !global {
                r.diagnostics.spd_state = collector;
            }
        }
        self.service_publications(resources, GLOBAL, global);
        if let Some(f) = desktop {
            for c in f.channels.into_iter().filter(|c| c.owner == "gpu") {
                apply(resources, c, 0, t);
            }
        }
    }
    fn service_publications(
        &mut self,
        resources: &mut [Resource],
        name: &str,
        general_online: bool,
    ) {
        if let Some((_, bytes)) = general_online.then(|| snapshot(name)).flatten() {
            self.general_publication(resources, &bytes, now());
        }
        // The general poll can stall while the dedicated GPU endpoint is still
        // measuring. Request its next sample without waiting on the monitor thread.
        if resources.iter().any(die::needs_sample) {
            let hotspot = format!("{name}.Hotspot");
            if request(&hotspot).is_ok()
                && let Some((_, bytes)) = snapshot(&hotspot)
            {
                let at = now();
                if let Some(f) = parse(&bytes, at).filter(|f| f.mode != "user") {
                    die::apply_to(resources, &f, at, die::needs_sample);
                }
            }
        }
        let controller = format!("{name}.Controller");
        if request(&controller).is_ok()
            && let Some((_, bytes)) = snapshot(&controller)
            && let Some(f) = parse(&bytes, now()).filter(|f| f.mode == "driver")
        {
            ram::controller(resources, &f, now());
        }
    }
    fn general_publication(&mut self, resources: &mut [Resource], bytes: &[u8], t: u64) {
        let Some(f) = decode(bytes, t).filter(|f| f.mode != "user") else {
            return;
        };
        if t - f.stamp <= 10_000 {
            self.service_frame(resources, f, t);
        } else {
            ram::publish(resources, &f, t);
            self.inventory(&f);
            for r in resources
                .iter_mut()
                .filter(|r| matches!(r.kind, Kind::Cpu | Kind::Memory))
            {
                r.diagnostics.collector =
                    "Общий опрос датчиков не обновляется. Проверьте службу TMHardwareSensors.";
                if r.kind == Kind::Cpu {
                    continue;
                }
                r.diagnostics.spd = self.modules.clone();
                r.diagnostics.spd_state = "Служба не вернула свежую инвентаризацию SPD.";
                r.diagnostics.firmware_at_ms = (f.inventory_stamp > 0
                    && f.inventory_stamp <= f.stamp)
                    .then_some(f.inventory_stamp);
            }
        }
    }
    fn inventory(&mut self, f: &Frame) {
        if f.spd != self.last {
            self.modules = f
                .spd
                .iter()
                .filter_map(|d| {
                    if d.slot.len() > 80 || !matches!(d.hex.len(), 1024 | 2048) || !d.hex.is_ascii()
                    {
                        return None;
                    }
                    let b = d
                        .hex
                        .as_bytes()
                        .as_chunks::<2>()
                        .0
                        .iter()
                        .map(|v| u8::from_str_radix(std::str::from_utf8(v).ok()?, 16).ok())
                        .collect::<Option<Vec<_>>>()?;
                    spd::decode(&d.slot, &b)
                })
                .collect();
            self.last.clone_from(&f.spd);
        }
    }
    fn service_frame(&mut self, resources: &mut [Resource], f: Frame, t: u64) {
        // Opening the CPU/SPD Computer may fail while the independent NVIDIA module works.
        let nvidia = matches!(f.mode.as_str(), "driver" | "unavailable")
            && f.nvidia.as_deref() == Some("ready");
        die::apply_to(resources, &f, t, die::eligible);
        ram::publish(resources, &f, t);
        self.inventory(&f);
        for r in resources
            .iter_mut()
            .filter(|r| matches!(r.kind, Kind::Memory | Kind::Cpu))
        {
            r.diagnostics.collector = match f.mode.as_str() {
                "driver" => "Служба датчиков TM",
                "driver-missing" => {
                    "Драйвер датчиков пока не готов. Если Windows попросила перезагрузку после установки, перезагрузите компьютер."
                }
                _ => "Компонент датчиков TM не смог открыть оборудование.",
            };
            if r.kind == Kind::Memory {
                r.diagnostics.spd = self.modules.clone();
                r.diagnostics.spd_state = match f.memory.as_str() {
                    "reading" => "Считываются профили с модулей памяти…",
                    "ready" if self.modules.is_empty() => "Не удалось подтвердить содержимое SPD.",
                    _ if self.modules.is_empty() => {
                        "Контроллер не предоставил проверенные данные SPD."
                    }
                    _ => "SPD · прочитано встроенным сборщиком",
                };
                r.diagnostics.firmware_at_ms =
                    (f.inventory_stamp > 0 && f.inventory_stamp <= t).then_some(f.inventory_stamp);
            }
        }
        for c in f.channels.into_iter().filter(|c| {
            c.owner != "gpu"
                && !ram::native(&c.owner)
                && (c.owner != "nvidia-thermal" || nvidia && c.key.starts_with("chip-"))
        }) {
            apply(resources, c, f.inventory_stamp, t);
        }
    }
}
impl Drop for Reader {
    fn drop(&mut self) {
        self.stop_child();
    }
}
fn apply(rs: &mut [Resource], c: Channel, inventory: u64, now: u64) {
    if c.key.len() > 48 || c.name.len() > 200 || c.device.len() > 512 {
        return;
    }
    let u = match c.unit.as_str() {
        "C" => Unit::Celsius,
        "W" => Unit::Watts,
        "V" => Unit::Volts,
        "A" => Unit::Amps,
        "MHz" => Unit::Mhz,
        "RPM" => Unit::Rpm,
        "cycles" => Unit::Cycles,
        _ => return,
    };
    let number = |prefix, max| {
        c.key
            .strip_prefix(prefix)?
            .parse::<u8>()
            .ok()
            .filter(|n| (1..=max).contains(n))
    };
    let (kind, key, label, source) = match c.owner.as_str() {
        "cpu" => {
            let Some(socket) = c.device.parse::<u8>().ok().filter(|n| *n < 64) else {
                return;
            };
            let label = match (c.key.as_str(), u) {
                ("power", Unit::Watts) => tr("Мощность пакета").into(),
                ("cores-power", Unit::Watts) => tr("Мощность ядер (RAPL)").into(),
                ("dram-power", Unit::Watts) => tr("Мощность DRAM (RAPL)").into(),
                ("core-max", Unit::Celsius) => tr("Самое горячее ядро").into(),
                (_, Unit::Celsius) if number("p-core-", 255).is_some() => {
                    format!("P-ядро {}", &c.key[7..])
                }
                (_, Unit::Celsius) if number("e-core-", 255).is_some() => {
                    format!("E-ядро {}", &c.key[7..])
                }
                ("temp", Unit::Celsius) => tr("Температура пакета").into(),
                ("tdie", Unit::Celsius) => tr("Температура кристалла (Tdie)").into(),
                ("tctl", Unit::Celsius) => tr("Управляющая температура (Tctl)").into(),
                (s, Unit::Celsius)
                    if s.strip_prefix("ccd-")
                        .and_then(|x| x.parse::<u8>().ok())
                        .is_some() =>
                {
                    format!("CCD {} (Tdie)", &s[4..])
                }
                (s, Unit::Celsius)
                    if s.strip_prefix("core-")
                        .and_then(|x| x.parse::<u8>().ok())
                        .is_some() =>
                {
                    format!("Ядро {}", &s[5..])
                }
                _ => return,
            };
            (
                Kind::Cpu,
                format!("cpu-{socket}-{}", c.key),
                format!("CPU {socket} · {label}"),
                "TM · датчики CPU",
            )
        }
        "gpu" => {
            let (k, l) = match (c.key.as_str(), u) {
                ("hotspot", Unit::Celsius) => ("gpu-hotspot".into(), "Hotspot".into()),
                ("vram", Unit::Celsius) => ("gpu-vram-temp".into(), "Температура VRAM".into()),
                ("temp", Unit::Celsius) => ("gpu-temp".into(), "Температура GPU".into()),
                ("board-temp", Unit::Celsius) => {
                    ("gpu-board-temp".into(), "Температура платы".into())
                }
                ("vrm-temp", Unit::Celsius) => {
                    ("gpu-vrm-temp".into(), "Температура цепей питания".into())
                }
                ("core-voltage", Unit::Volts) => ("gpu-core-v".into(), "Напряжение ядра".into()),
                ("memory-voltage", Unit::Volts) => {
                    ("gpu-memory-v".into(), "Напряжение видеопамяти".into())
                }
                ("soc-voltage", Unit::Volts) => ("gpu-soc-v".into(), "Напряжение SoC".into()),
                ("memory-vrm-temp", Unit::Celsius) => (
                    "gpu-memory-vrm-temp".into(),
                    "Температура VRM памяти".into(),
                ),
                ("liquid-temp", Unit::Celsius) => {
                    ("gpu-liquid-temp".into(), "Температура жидкости".into())
                }
                ("core-clock", Unit::Mhz) => ("gpu-clock".into(), "Частота ядра".into()),
                ("memory-clock", Unit::Mhz) => {
                    ("gpu-mem-clock".into(), "Частота видеопамяти".into())
                }
                ("soc-clock", Unit::Mhz) => ("gpu-soc-clock".into(), "Частота SoC".into()),
                ("shader-clock", Unit::Mhz) => {
                    ("gpu-shader-clock".into(), "Частота шейдеров".into())
                }
                ("video-clock", Unit::Mhz) => {
                    ("gpu-video-clock".into(), "Частота видеоблока".into())
                }
                ("fan", Unit::Rpm) => ("gpu-fan".into(), "Вентилятор".into()),
                (_, Unit::Rpm) if let Some(i) = number("fan-", 32) => {
                    (format!("gpu-fan-{i}"), format!("Вентилятор {i}"))
                }
                ("board-power", Unit::Watts) => ("gpu-power".into(), "Мощность видеокарты".into()),
                (k, Unit::Volts | Unit::Amps | Unit::Watts)
                    if k.strip_prefix("connector-pin-")
                        .and_then(|n| n.parse::<u8>().ok())
                        .is_some_and(|n| (1..=6).contains(&n)) =>
                {
                    (
                        format!("rail-{k}-{}", c.unit),
                        format!(
                            "12VHPWR · контакт {} · {}",
                            &k[14..],
                            match u {
                                Unit::Volts => "напряжение",
                                Unit::Amps => "ток",
                                _ => "мощность",
                            }
                        ),
                    )
                }
                ("connector", Unit::Amps | Unit::Watts) => (
                    format!("rail-connector-{}", c.unit),
                    format!(
                        "12VHPWR · {}",
                        if u == Unit::Watts {
                            "мощность"
                        } else {
                            "ток"
                        }
                    ),
                ),
                _ => return,
            };
            (Kind::Gpu, k, l, "TM · драйвер GPU")
        }
        "nvidia-thermal" if u == Unit::Celsius => {
            let Some(i) = number("chip-", 48) else { return };
            let (key, label) = (
                format!("gpu-vram-chip-{i}"),
                format!("VRAM · термодатчик {i}"),
            );
            (Kind::Gpu, key, label, "TM · NVIDIA / PawnIO")
        }
        "firmware" | "timing"
            if u == Unit::Cycles
                && now.checked_sub(inventory).is_some_and(|age| age <= 310_000)
                && [
                    "CL", "tRCDRD", "tRCDWR", "tRCD", "tRP", "tRAS", "tRC", "tRFC", "tCWL",
                ]
                .contains(&c.key.as_str()) =>
        {
            (
                Kind::Memory,
                format!(
                    "{}-{}",
                    if c.owner == "timing" {
                        "timing"
                    } else {
                        "bios"
                    },
                    c.key
                ),
                c.key.clone(),
                "TM · AMD UEFI",
            )
        }
        _ => return,
    };
    let exact = |r: &Resource| {
        !c.device.is_empty()
            && r.diagnostics
                .pnp
                .as_deref()
                .is_some_and(|p| p.eq_ignore_ascii_case(&c.device))
    };
    let by_id = kind == Kind::Gpu && rs.iter().any(|r| r.kind == kind && exact(r));
    let mut matches = rs
        .iter()
        .enumerate()
        .filter(|(_, r)| {
            r.kind == kind
                && match kind {
                    Kind::Gpu if r.diagnostics.linked_gpu => false,
                    Kind::Gpu if c.owner == "nvidia-thermal" => {
                        r.diagnostics.vendor == Some(0x10de) && exact(r)
                    }
                    Kind::Gpu if by_id => exact(r),
                    Kind::Gpu => {
                        (c.device.is_empty() || r.diagnostics.pnp.is_none())
                            && !c.name.is_empty()
                            && r.model.eq_ignore_ascii_case(&c.name)
                    }
                    _ => true,
                }
        })
        .map(|(i, _)| i);
    if let Some(i) = matches.next()
        && matches.next().is_none()
    {
        rs[i].diagnostics.sensor(&key, &label, u, c.value, source);
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn stale_future_and_truncated_messages_are_not_measurements() {
        let b=br#"{"version":1,"stamp":100000,"mode":"user","memory":"unavailable","channels":[],"spd":[]}"#;
        assert!(parse(b, 100001).is_some());
        assert!(parse(b, 110001).is_none());
        assert!(parse(b, 99999).is_none());
        assert!(parse(&b[..b.len() - 1], 100000).is_none());
    }
    #[test]
    fn hybrid_core_temperature_and_rapl_keys_keep_their_socket_and_domain() {
        let mut resources = [Resource::new("cpu", "", "", Kind::Cpu)];
        for (socket, key, unit, value) in [
            ("0", "p-core-1", "C", 71.),
            ("0", "e-core-1", "C", 53.),
            ("1", "p-core-1", "C", 59.),
            ("0", "core-max", "C", 75.),
            ("0", "dram-power", "W", 0.),
            ("0", "cores-power", "W", 12.),
            ("0", "p-core-2", "W", 15.),
            ("0", "e-core-0", "C", 70.),
        ] {
            apply(
                &mut resources,
                Channel {
                    owner: "cpu".into(),
                    name: String::new(),
                    device: socket.into(),
                    key: key.into(),
                    unit: unit.into(),
                    value,
                },
                0,
                0,
            );
        }
        let d = &resources[0].diagnostics;
        assert_eq!(d.sensors.len(), 6);
        assert_eq!(
            d.get("cpu-0-p-core-1").unwrap().series.label,
            "CPU 0 · P-ядро 1"
        );
        assert_eq!(d.get("cpu-1-p-core-1").unwrap().series.value, Some(59.));
        assert_eq!(d.get("cpu-0-e-core-1").unwrap().series.value, Some(53.));
        assert_eq!(d.get("cpu-0-dram-power").unwrap().series.value, Some(0.));
        assert!(d.get("cpu-0-power").is_none());
    }
    #[test]
    fn identical_gpus_and_rails_have_distinct_owners_and_units() {
        let mut r = [
            Resource::new("a", "", "RTX", Kind::Gpu),
            Resource::new("b", "", "RTX", Kind::Gpu),
        ];
        r[0].diagnostics.pnp = Some("pci\\a".into());
        r[1].diagnostics.pnp = Some("pci\\b".into());
        let c = |p: &str, k: &str, u: &str, v| Channel {
            owner: "gpu".into(),
            device: p.into(),
            name: "RTX".into(),
            key: k.into(),
            unit: u.into(),
            value: v,
        };
        apply(&mut r, c("", "vram", "C", 50.), 0, 0);
        apply(&mut r, c("PCI\\B", "connector-pin-2", "V", 12.14), 0, 0);
        apply(&mut r, c("PCI\\B", "connector-pin-2", "A", 2.3), 0, 0);
        assert!(r[0].diagnostics.sensors.is_empty());
        assert_eq!(r[1].diagnostics.sensors.len(), 2);
        assert!(r[1].diagnostics.get("gpu-vram-temp").is_none());
    }
    #[test]
    fn service_thermals_require_driver_and_exact_nvidia_instance() {
        let mut rs = [
            Resource::new("a", "", "GPU", Kind::Gpu),
            Resource::new("b", "", "GPU", Kind::Gpu),
            Resource::new("c", "", "GPU", Kind::Gpu),
        ];
        for (index, r) in rs.iter_mut().enumerate() {
            r.diagnostics.pnp = Some(format!(r"PCI\{index}"));
            r.diagnostics.vendor = Some(if index == 1 { 0x1002 } else { 0x10de });
        }
        let frame = |mode: &str| Frame {
            version: 1,
            stamp: 100,
            mode: mode.into(),
            nvidia: Some("ready".into()),
            nvidia_error: 0,
            hotspots: None,
            nvidia_probed: vec!["PCI\\0".into(), "PCI\\2".into()],
            memory: "unavailable".into(),
            spd: vec![],
            inventory_stamp: 0,
            memory_sample_ms: None,
            channels: [
                ("PCI\\0", "hotspot", "C", 62.),
                ("PCI\\0", "die-1", "C", 60.),
                ("PCI\\0", "chip-48", "C", 57.),
                ("PCI\\0", "chip-49", "C", 100.),
                ("PCI\\0", "die-1", "V", 1.),
                ("PCI\\1", "hotspot", "C", 90.),
                ("", "die-1", "C", 80.),
            ]
            .map(|(id, k, u, v)| Channel {
                owner: "nvidia-thermal".into(),
                device: id.into(),
                name: "GPU".into(),
                key: k.into(),
                unit: u.into(),
                value: v,
            })
            .into(),
        };
        let mut reader = Reader::default();
        reader.service_frame(&mut rs, frame("driver-missing"), 100);
        assert!(rs.iter().all(|r| r.diagnostics.sensors.is_empty()));
        reader.service_frame(&mut rs, frame("driver"), 100);
        assert!(rs[1].diagnostics.sensors.is_empty());
        assert!(
            rs[2].diagnostics.sensors.is_empty()
                && rs[2]
                    .diagnostics
                    .die_probe
                    .as_ref()
                    .unwrap()
                    .maximum()
                    .is_none()
        );
        assert_eq!(rs[0].diagnostics.sensors.len(), 4);
        assert_eq!(
            rs[0]
                .diagnostics
                .get("gpu-vram-chip-48")
                .unwrap()
                .series
                .value,
            Some(57.)
        );
        let hot = rs[0].diagnostics.get("gpu-hotspot").unwrap();
        assert_eq!(
            (hot.series.value, hot.source),
            (Some(60.), "TM · NVIDIA / PawnIO")
        );
    }
    #[test]
    fn trained_channels_and_firmware_settings_remain_separate_when_inventory_is_old() {
        let mut r = [Resource::new("ram", "", "", Kind::Memory)];
        let c = |owner: &str, dev: &str, v| Channel {
            owner: owner.into(),
            device: dev.into(),
            name: "".into(),
            key: "CL".into(),
            unit: "cycles".into(),
            value: v,
        };
        let mut legacy = parse(br#"{"version":1,"stamp":400000,"mode":"driver","memory":"unavailable","channels":[],"spd":[]}"#, 400_000).unwrap();
        legacy.channels = vec![c("umc", "A", 30.), c("umc", "B", 32.)];
        Reader::default().service_frame(&mut r, legacy, 400_000);
        apply(&mut r, c("firmware", "", 38.), 2, 400_000);
        assert!(r[0].diagnostics.get("bios-CL").is_none());
        apply(&mut r, c("firmware", "", 38.), 399_900, 400_000);
        assert_eq!(
            r[0].diagnostics.get("bios-CL").unwrap().series.value,
            Some(38.)
        );
        assert_eq!(
            r[0].diagnostics
                .get("timing-umc-A-CL")
                .unwrap()
                .series
                .value,
            Some(30.)
        );
        assert_eq!(
            r[0].diagnostics
                .get("timing-umc-B-CL")
                .unwrap()
                .series
                .value,
            Some(32.)
        );
    }
}
