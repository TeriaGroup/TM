use super::diagnostics::{Fact, fact};
use super::{Kind, Resource, Series, Unit, pdh::Values, storage, wide_text};
use std::sync::Arc;
pub(super) mod capabilities;
mod identity;
pub(super) use identity::Raster;
use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    net::{Ipv4Addr, Ipv6Addr},
    ptr::null_mut,
    time::Instant,
};
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory1, DXGI_ADAPTER_FLAG_SOFTWARE, IDXGIFactory1,
};
use windows_sys::Win32::{
    NetworkManagement::{IpHelper::*, Ndis::IfOperStatusUp},
    Networking::WinSock::{AF_INET, AF_INET6, AF_UNSPEC},
};

pub(super) fn disks(
    resources: &mut Vec<Resource>,
    inventory: &storage::Inventory,
    roles: &super::extra::DiskRoles,
    paging: &super::paging::Paging,
    idle: Values,
    read: Values,
    write: Values,
    latency: Values,
) {
    let mut disks = BTreeMap::<u32, (Option<&str>, Option<&storage::Disk>)>::new();
    for key in idle
        .keys()
        .chain(read.keys())
        .chain(write.keys())
        .chain(latency.keys())
    {
        if let Some(index) = key
            .split_whitespace()
            .next()
            .and_then(|n| n.parse::<u32>().ok())
        {
            disks.entry(index).or_default().0 = Some(key);
        }
    }
    for disk in inventory.disks() {
        // Even before PDH warms up, a present drive with media has useful telemetry.
        if disk.capacity.is_some() || disks.contains_key(&disk.index) {
            disks.entry(disk.index).or_default().1 = Some(disk);
        }
    }
    for (index, (name, disk)) in disks {
        let title = name.map_or_else(
            || crate::i18n::fmt_tr("Диск {0}", &[index.to_string()]),
            |n| crate::i18n::fmt_tr("Диск {0}", &[n.to_string()]),
        );
        let name = name.unwrap_or("");
        let mut r = Resource::new(
            disk.map_or_else(|| format!("disk-{index}"), |d| d.key.clone()),
            title,
            disk.map_or("", |d| d.model.as_str()),
            Kind::Disk,
        );
        r.disk_index = Some(index);
        r.series.push(Series::new(
            "busy",
            "Активность",
            Unit::Percent,
            idle.get(name).map(|v| (100.0 - v).clamp(0.0, 100.0)),
            Some(100.0),
        ));
        r.series.push(Series::new(
            "read",
            "Чтение",
            Unit::BytesPerSecond,
            read.get(name).copied(),
            None,
        ));
        r.series.push(Series::new(
            "write",
            "Запись",
            Unit::BytesPerSecond,
            write.get(name).copied(),
            None,
        ));
        r.diagnostics.disk_latency_ms = latency.get(name).map(|v| v * 1000.0);
        r.add(
            "Среднее время ответа",
            Unit::Milliseconds.format(r.diagnostics.disk_latency_ms),
        );
        if let Some(disk) = disk {
            disk.describe(&mut r);
        } else {
            r.add("Интерфейс", "—");
        }
        for (label, value) in [
            (
                "Системный диск",
                roles.system.as_ref().map(|s| s.contains(&index)),
            ),
            ("Файл подкачки", paging.on_disk(index)),
        ] {
            r.add(
                label,
                match value {
                    Some(true) => "Да",
                    Some(false) => "Нет",
                    None => "—",
                },
            );
        }
        resources.push(r);
    }
}

fn addresses() -> HashMap<u64, Vec<(&'static str, String)>> {
    let mut result = HashMap::<_, Vec<_>>::new();
    unsafe {
        let mut table = null_mut();
        if GetUnicastIpAddressTable(AF_UNSPEC, &mut table) != 0 || table.is_null() {
            return result;
        }
        let rows =
            std::slice::from_raw_parts((*table).Table.as_ptr(), (*table).NumEntries as usize);
        for row in rows {
            let address = match row.Address.si_family {
                AF_INET => (
                    "IPv4",
                    Ipv4Addr::from(row.Address.Ipv4.sin_addr.S_un.S_addr.to_ne_bytes()).to_string(),
                ),
                AF_INET6 => (
                    "IPv6",
                    Ipv6Addr::from(row.Address.Ipv6.sin6_addr.u.Byte).to_string(),
                ),
                _ => continue,
            };
            result
                .entry(row.InterfaceLuid.Value)
                .or_default()
                .push(address);
        }
        FreeMibTable(table.cast());
    }
    result
}
pub(super) fn networks(
    resources: &mut Vec<Resource>,
    last: &mut HashMap<u64, (Instant, u64, u64)>,
    now: Instant,
    wifi: &super::extra::Wifi,
) -> Option<f32> {
    let mut next = HashMap::new();
    let mut busiest: Option<f32> = None;
    let ips = addresses();
    unsafe {
        let mut table = null_mut();
        if GetIfTable2(&mut table) != 0 || table.is_null() {
            return None;
        }
        let rows =
            std::slice::from_raw_parts((*table).Table.as_ptr(), (*table).NumEntries as usize);
        for row in rows {
            let flags = row.InterfaceAndOperStatusFlags._bitfield;
            let hardware = flags & 1 != 0;
            // Filter layers and endpoints can repeat the parent adapter's byte counters.
            if flags & (0x02 | 0x80) != 0 {
                continue;
            }
            if row.Type == IF_TYPE_SOFTWARE_LOOPBACK
                || (!hardware && row.OperStatus != IfOperStatusUp)
            {
                continue;
            }
            let id = row.InterfaceLuid.Value;
            let mut r = Resource::new(
                format!("net-{id}"),
                wide_text(&row.Alias),
                wide_text(&row.Description),
                Kind::Network,
            );
            let rates = last.get(&id).and_then(|(at, recv, sent)| {
                let secs = now.checked_duration_since(*at)?.as_secs_f64();
                let recv = row.InOctets.checked_sub(*recv)?;
                let sent = row.OutOctets.checked_sub(*sent)?;
                (secs > 0.0).then(|| (recv as f64 * 8.0 / secs, sent as f64 * 8.0 / secs))
            });
            next.insert(id, (now, row.InOctets, row.OutOctets));
            if row.OperStatus == IfOperStatusUp
                && let Some((rx, tx)) = rates
                && let Some(load) =
                    link_utilization(rx, tx, row.ReceiveLinkSpeed, row.TransmitLinkSpeed)
            {
                busiest = Some(busiest.map_or(load, |v| v.max(load)));
            }
            r.series.push(Series::new(
                "receive",
                "Получение",
                Unit::BitsPerSecond,
                rates.map(|r| r.0),
                None,
            ));
            r.series.push(Series::new(
                "send",
                "Отправка",
                Unit::BitsPerSecond,
                rates.map(|r| r.1),
                None,
            ));
            r.add(
                "Состояние",
                if row.OperStatus == IfOperStatusUp {
                    "Подключено"
                } else {
                    "Отключено"
                },
            );
            r.add(
                "Скорость соединения",
                Unit::BitsPerSecond.format(
                    (row.ReceiveLinkSpeed > 0 && row.ReceiveLinkSpeed < u64::MAX)
                        .then_some(row.ReceiveLinkSpeed as f64),
                ),
            );
            if let Some(addrs) = ips.get(&id) {
                for (family, addr) in addrs {
                    r.add(family, addr);
                }
            }
            if row.Type == IF_TYPE_IEEE80211 && row.OperStatus == IfOperStatusUp {
                wifi.describe(&row.InterfaceGuid, &mut r);
            }
            resources.push(r);
        }
        FreeMibTable(table.cast());
    }
    *last = next;
    busiest
}

fn link_utilization(rx: f64, tx: f64, rx_link: u64, tx_link: u64) -> Option<f32> {
    [(rx, rx_link), (tx, tx_link)]
        .into_iter()
        .filter(|(_, link)| *link != 0 && *link != u64::MAX)
        .map(|(bits, link)| (100.0 * bits / link as f64).clamp(0.0, 100.0) as f32)
        .reduce(f32::max)
}

pub(super) struct Adapter {
    pub(super) profile: Arc<Vec<Fact>>,
    pub(super) vendor: Option<u32>,
    dxgi_pci: Option<[u32; 3]>,
    id: String,
    name: String,
    dedicated: u64,
    dedicated_system: Option<u64>,
    integrated: Option<bool>,
    shared: u64,
    kind: Kind,
    version: Option<String>,
    driver: super::driver::Driver,
    kmt: Option<super::extra::Kmt>,
}
impl Adapter {
    pub(super) fn board_profile(&mut self, raster: Raster) {
        if let Some(ids) = self.dxgi_pci {
            let out = Arc::make_mut(&mut self.profile);
            identity::board(out, ids);
            let spec = identity::reference(out, ids[0], ids[1]);
            raster.fillrates(out, spec);
        }
    }
    pub(super) fn luid(&self) -> Option<u64> {
        let (high, low) = self.id.strip_prefix("0x")?.split_once("_0x")?;
        Some(
            (u64::from(u32::from_str_radix(high, 16).ok()?) << 32)
                | u64::from(u32::from_str_radix(low, 16).ok()?),
        )
    }
    pub(super) fn physical(&self) -> Option<(&super::extra::Kmt, u32)> {
        let kmt = self.kmt.as_ref()?;
        (self.kind == Kind::Gpu && !kmt.linked()).then_some((kmt, self.vendor?))
    }
    pub fn graphics_memory(&self) -> Option<super::paging::GpuMemory> {
        (self.kind == Kind::Gpu).then(|| super::paging::GpuMemory {
            name: self.name.clone(),
            integrated: self.integrated,
            dedicated_system: self.dedicated_system,
            dedicated_video: self.dedicated,
        })
    }
}
pub(super) fn adapters() -> Vec<Adapter> {
    let mut adapters = Vec::new();
    unsafe {
        let Ok(factory) = CreateDXGIFactory1::<IDXGIFactory1>() else {
            return adapters;
        };
        for index in 0.. {
            let Ok(adapter) = factory.EnumAdapters1(index) else {
                break;
            };
            let Ok(desc) = adapter.GetDesc1() else {
                continue;
            };
            if desc.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 != 0 {
                continue;
            }
            let mut profile = Vec::new();
            identity::ids(
                &mut profile,
                [desc.VendorId, desc.DeviceId, desc.SubSysId, desc.Revision],
                "DXGI",
            );
            identity::memory(
                &mut profile,
                [
                    desc.DedicatedVideoMemory,
                    desc.DedicatedSystemMemory,
                    desc.SharedSystemMemory,
                ]
                .map(|n| Some(n as u64)),
                "DXGI",
            );
            adapters.push(Adapter {
                profile: Arc::new(profile),
                vendor: Some(desc.VendorId),
                dxgi_pci: Some([desc.VendorId, desc.DeviceId, desc.SubSysId]),
                id: format!(
                    "0x{:08x}_0x{:08x}",
                    desc.AdapterLuid.HighPart as u32, desc.AdapterLuid.LowPart
                ),
                name: wide_text(&desc.Description),
                dedicated: desc.DedicatedVideoMemory as u64,
                dedicated_system: Some(desc.DedicatedSystemMemory as u64),
                integrated: None,
                shared: desc.SharedSystemMemory as u64,
                kind: Kind::Gpu,
                version: None,
                driver: Default::default(),
                kmt: None,
            });
        }
    }
    extend_dxcore(&mut adapters);
    for a in &mut adapters {
        a.kmt = super::extra::Kmt::open(&a.id);
        a.driver = super::driver::Driver::read(
            a.kmt.as_ref().and_then(super::extra::Kmt::devnode),
            a.version.as_deref(),
        );
        if a.integrated.is_none() {
            a.integrated = a
                .kmt
                .as_ref()
                .and_then(super::extra::Kmt::hybrid_integrated);
        }
        let profile = Arc::make_mut(&mut a.profile);
        if let Some(integrated) = a.integrated {
            fact(
                profile,
                "Адаптер",
                "Тип графики",
                if integrated {
                    "Встроенная"
                } else {
                    "Дискретная"
                },
                "DXCore / WDDM",
            );
        }
        if let Some(kmt) = &a.kmt {
            kmt.profile(profile);
        }
    }
    adapters.retain(|a| {
        a.kind != Kind::Gpu
            || !a
                .kmt
                .as_ref()
                .is_some_and(super::extra::Kmt::indirect_display_only)
    });
    adapters
}

/// Same numbering as the performance panel. A preference identifies a physical renderer
/// by VEN/DEV/SUBSYS, not by its display name, the enumeration index or a boot-local LUID.
pub(crate) fn render_adapters() -> Vec<(usize, String, [u32; 3])> {
    adapters()
        .into_iter()
        .filter(|a| a.kind == Kind::Gpu)
        .enumerate()
        .filter_map(|(index, a)| {
            let pci = a.dxgi_pci?;
            a.kmt
                .as_ref()?
                .selectable_renderer()
                .then_some((index, a.name, pci))
        })
        .collect()
}

fn extend_dxcore(adapters: &mut Vec<Adapter>) {
    use windows::Win32::Graphics::DXCore::*;
    use windows::core::GUID;
    // Runtime-agnostic hardware type attributes from dxcore_interface.h.
    const GPU: GUID = GUID::from_u128(0xb69eb219_3ded_4464_979f_a00bd4687006);
    const NPU: GUID = GUID::from_u128(0xd46140c4_add7_451b_9e56_06fe8c3b58ed);
    unsafe {
        let Ok(factory) = DXCoreCreateAdapterFactory::<IDXCoreAdapterFactory>() else {
            return;
        };
        for (attr, kind) in [(GPU, Kind::Gpu), (NPU, Kind::Npu)] {
            let Ok(list) = factory.CreateAdapterList::<IDXCoreAdapterList>(&[attr]) else {
                continue;
            };
            for i in 0..list.GetAdapterCount() {
                let Ok(adapter) = list.GetAdapter::<IDXCoreAdapter>(i) else {
                    continue;
                };
                let mut hardware = 0u8;
                if adapter
                    .GetProperty(IsHardware, 1, std::ptr::from_mut(&mut hardware).cast())
                    .is_err()
                    || hardware == 0
                {
                    continue;
                }
                let property = |p| {
                    let mut value = 0u64;
                    adapter
                        .GetProperty(p, 8, std::ptr::from_mut(&mut value).cast())
                        .ok()
                        .map(|_| value)
                };
                let Some(luid) = property(InstanceLuid) else {
                    continue;
                };
                let id = format!("0x{:08x}_0x{:08x}", luid >> 32, luid as u32);
                let version = property(DriverVersion).map(|v| {
                    format!(
                        "{}.{}.{}.{}",
                        v >> 48,
                        (v >> 32) & 0xffff,
                        (v >> 16) & 0xffff,
                        v & 0xffff
                    )
                });
                let mut flag = 0u8;
                let integrated = adapter
                    .GetProperty(IsIntegrated, 1, std::ptr::from_mut(&mut flag).cast())
                    .ok()
                    .map(|_| flag != 0);
                if let Some(existing) = adapters.iter_mut().find(|a| a.id == id) {
                    identity::apis(Arc::make_mut(&mut existing.profile), &adapter);
                    existing.version = version;
                    existing.integrated = integrated.or(existing.integrated);
                    continue;
                }
                let mut name = String::new();
                if let Ok(bytes) = adapter.GetPropertySize(DriverDescription)
                    && (1..65536).contains(&bytes)
                {
                    let mut buffer = vec![0u8; bytes];
                    if adapter
                        .GetProperty(DriverDescription, bytes, buffer.as_mut_ptr().cast())
                        .is_ok()
                    {
                        name = String::from_utf8_lossy(
                            buffer.split(|b| *b == 0).next().unwrap_or_default(),
                        )
                        .into();
                    }
                }
                let mut hwid = DXCoreHardwareID::default();
                let vendor = adapter
                    .GetProperty(
                        HardwareID,
                        size_of::<DXCoreHardwareID>(),
                        (&raw mut hwid).cast(),
                    )
                    .ok()
                    .map(|_| hwid.vendorID);
                let capacities = [
                    property(DedicatedAdapterMemory),
                    property(DedicatedSystemMemory),
                    property(SharedSystemMemory),
                ];
                let mut profile = Vec::new();
                if vendor.is_some() {
                    identity::ids(
                        &mut profile,
                        [hwid.vendorID, hwid.deviceID, hwid.subSysID, hwid.revision],
                        "DXCore",
                    );
                }
                identity::apis(&mut profile, &adapter);
                identity::memory(&mut profile, capacities, "DXCore");
                adapters.push(Adapter {
                    profile: Arc::new(profile),
                    vendor,
                    dxgi_pci: None,
                    id,
                    name,
                    dedicated: capacities[0].unwrap_or(0),
                    dedicated_system: capacities[1],
                    integrated,
                    shared: capacities[2].unwrap_or(0),
                    kind,
                    version,
                    driver: Default::default(),
                    kmt: None,
                });
            }
        }
    }
}

fn gpu_instance(name: &str) -> Option<(&str, &str)> {
    let key = name.split_once("luid_")?.1;
    key.split_once("_phys_")
}

pub(super) fn process_accelerators(
    adapters: &[Adapter],
    engines: &Values,
    dedicated: Values,
    shared: Values,
    adapter_local: &Values,
    cutoff: u64,
) -> super::graphics::Sample {
    use super::graphics::{DeviceInfo, Sample, Slot, sum};
    use std::sync::Arc;
    // Keep one check per (PID, adapter, physical node), not per engine. Even if
    // GPU Process Memory is missing, an engine instance identifies a context.
    let mut pending = BTreeMap::new();
    let occupied: BTreeMap<_, _> = adapter_local
        .iter()
        .filter_map(|(name, v)| {
            let (id, phys) = gpu_instance(name)?;
            Some((
                (id.to_ascii_lowercase(), phys.parse::<u32>().ok()?),
                *v as u64,
            ))
        })
        .collect();
    let mut result = HashMap::<u32, super::ProcessAccelerators>::new();
    let mut gpu = 0;
    let mut npu = 0;
    let mut devices = BTreeMap::new();
    for adapter in adapters {
        let counter = if adapter.kind == Kind::Npu {
            &mut npu
        } else {
            &mut gpu
        };
        let slot = if adapter.kind == Kind::Npu {
            Slot::Npu(*counter)
        } else {
            Slot::Gpu(*counter)
        };
        devices.insert(
            adapter.id.as_str(),
            (
                adapter,
                Arc::new(DeviceInfo {
                    slot,
                    model: adapter.name.clone(),
                    dedicated_capacity: (adapter.dedicated > 0).then_some(adapter.dedicated),
                    shared_capacity: (adapter.shared > 0).then_some(adapter.shared),
                }),
            ),
        );
        *counter += 1;
    }
    let identity = |name: &str| {
        let pid = name
            .strip_prefix("pid_")?
            .split('_')
            .next()?
            .parse::<u32>()
            .ok()?;
        let (id, tail) = gpu_instance(name)?;
        let (a, info) = devices.get(id.to_ascii_lowercase().as_str())?;
        let physical = tail.split('_').next()?.parse::<u32>().ok()?;
        Some((pid, *a, info, physical))
    };
    for (name, pct) in engines {
        let Some((pid, a, info, phys)) = identity(name) else {
            continue;
        };
        let Some((eng, label)) = name
            .split_once("_eng_")
            .and_then(|(_, s)| s.split_once("_engtype_"))
        else {
            continue;
        };
        let Ok(engine) = eng.parse::<u32>() else {
            continue;
        };
        pending
            .entry((pid, info.slot, phys))
            .or_insert((a, info, None));
        result
            .entry(pid)
            .or_default()
            .device(info)
            .add_engine((phys, engine), label, *pct as f32);
    }
    for (is_shared, values) in [(false, dedicated), (true, shared)] {
        for (name, bytes) in values {
            let Some((pid, adapter, info, phys)) = identity(&name) else {
                continue;
            };
            let d = result.entry(pid).or_default().device(info);
            let bytes = bytes as u64;
            let pending = pending
                .entry((pid, info.slot, phys))
                .or_insert((adapter, info, None));
            if is_shared {
                sum(&mut d.shared, Some(bytes));
            } else {
                sum(&mut pending.2, Some(bytes));
            }
        }
    }
    for ((pid, _, phys), (a, info, reported)) in pending {
        let current = if a.kind == Kind::Gpu && a.integrated == Some(false) {
            a.kmt
                .as_ref()
                .and_then(|k| k.process_local_bytes(pid, phys, cutoff))
        } else {
            None
        };
        let (value, source) = local_charge(
            reported,
            current,
            info.dedicated_capacity,
            occupied.get(&(a.id.clone(), phys)).copied(),
        );
        let d = result.entry(pid).or_default().device(info);
        sum(&mut d.dedicated, value);
        sum(&mut d.pdh_dedicated, reported);
        d.memory_source = d.memory_source.joined(source);
        d.corrected |= source == super::graphics::MemorySource::Driver
            && reported.is_some()
            && value != reported;
        d.rejected |= reported.is_some() && value.is_none();
    }
    Sample {
        cutoff,
        rows: result
            .into_iter()
            .map(|(pid, mut r)| {
                r.summarize();
                (pid, Arc::new(r))
            })
            .collect(),
    }
}
fn local_charge(
    pdh: Option<u64>,
    driver: Option<u64>,
    capacity: Option<u64>,
    occupied: Option<u64>,
) -> (Option<u64>, super::graphics::MemorySource) {
    use super::graphics::MemorySource::*;
    if let Some(v) = driver.filter(|v| capacity.is_none_or(|cap| *v <= cap)) {
        return (Some(v), Driver);
    }
    if let Some(v) = pdh.filter(|v| {
        capacity.is_none_or(|cap| *v <= cap) && occupied.is_none_or(|total| *v <= total)
    }) {
        return (Some(v), Counter);
    }
    (None, Missing)
}
pub(super) fn gpus(
    resources: &mut Vec<Resource>,
    adapters: &[Adapter],
    engine: Values,
    local: Values,
    shared: Values,
) {
    let mut engines = BTreeMap::<String, BTreeMap<(String, String, String), f64>>::new();
    for (name, value) in engine {
        let Some((luid, tail)) = gpu_instance(&name) else {
            continue;
        };
        let Some((physical, tail)) = tail.split_once("_eng_") else {
            continue;
        };
        let Some((index, kind)) = tail.split_once("_engtype_") else {
            continue;
        };
        *engines
            .entry(luid.to_ascii_lowercase())
            .or_default()
            .entry((physical.into(), index.into(), kind.into()))
            .or_default() += value;
    }
    let memory = |values: Values| {
        let mut by_gpu = BTreeMap::<String, f64>::new();
        for (name, v) in values {
            if let Some((luid, _)) = gpu_instance(&name) {
                *by_gpu.entry(luid.to_ascii_lowercase()).or_default() += v;
            }
        }
        by_gpu
    };
    let local = memory(local);
    let shared = memory(shared);
    let mut ids: Vec<_> = adapters.iter().map(|a| a.id.clone()).collect();
    let detected: BTreeSet<_> = engines
        .keys()
        .chain(local.keys())
        .chain(shared.keys())
        .cloned()
        .collect();
    for id in detected {
        if adapters.is_empty() && !ids.contains(&id) {
            ids.push(id);
        }
    }
    let mut npu_number = 0;
    let mut gpu_number = 0;
    for id in ids {
        let adapter = adapters.iter().find(|a| a.id == id);
        let kind = adapter.map_or(Kind::Gpu, |a| a.kind);
        let title = if kind == Kind::Npu {
            let label = crate::i18n::fmt_tr("Нейронный процессор {0}", &[npu_number.to_string()]);
            npu_number += 1;
            label
        } else {
            let label = crate::i18n::fmt_tr("Графический процессор {0}", &[gpu_number.to_string()]);
            gpu_number += 1;
            label
        };
        let mut r = Resource::new(
            format!("gpu-{id}"),
            title,
            adapter.map_or("", |a| a.name.as_str()),
            kind,
        );
        let engines = engines.get(&id);
        // A GPU's reported utilization is the busiest individual engine. Engine time is shared across processes.
        let busy = engines
            .and_then(|es| es.values().copied().reduce(f64::max))
            .map(|p| p.min(100.0));
        r.series.push(Series::new(
            "busy",
            "Загрузка",
            Unit::Percent,
            busy,
            Some(100.0),
        ));
        if let Some(entries) = engines {
            for ((phys, eng, kind), p) in entries {
                r.series.push(Series::new(
                    format!("engine-{phys}-{eng}"),
                    format!("{kind} · {eng}"),
                    Unit::Percent,
                    Some(p.min(100.0)),
                    Some(100.0),
                ));
            }
        }
        r.series.push(Series::new(
            "vram",
            "Выделенная память",
            Unit::Bytes,
            local.get(&id).copied(),
            adapter.map(|a| a.dedicated as f64).filter(|c| *c > 0.0),
        ));
        r.series.push(Series::new(
            "shared",
            "Общая память",
            Unit::Bytes,
            shared.get(&id).copied(),
            adapter.map(|a| a.shared as f64).filter(|c| *c > 0.0),
        ));
        if let Some(a) = adapter {
            r.diagnostics.profile = a.profile.clone();
            r.diagnostics.vendor = a.vendor;
            r.diagnostics.integrated_gpu = a.integrated;
            a.driver.describe(&mut r);
            if let Some(kmt) = &a.kmt {
                kmt.describe(&mut r);
            } else {
                r.add("Температура", Unit::Celsius.format(None));
            }
            r.add(
                "Выделено видеопамяти",
                Unit::Bytes.format(Some(a.dedicated as f64)),
            );
            r.add(
                "Доступно общей памяти",
                Unit::Bytes.format(Some(a.shared as f64)),
            );
        }
        resources.push(r);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn dedicated_memory_prefers_driver_even_when_pdh_is_below_installed_capacity() {
        use super::super::graphics::MemorySource::*;
        let cap = Some(16 << 30);
        let used = Some(5 << 30);
        let suspect = Some(6_902_894_592);
        assert_eq!(
            local_charge(suspect, Some(71_921_664), cap, used),
            (Some(71_921_664), Driver)
        );
        assert_eq!(local_charge(suspect, Some(0), cap, used), (Some(0), Driver));
        assert_eq!(local_charge(suspect, None, cap, used), (None, Missing));
        assert_eq!(
            local_charge(Some(2 << 30), None, cap, used),
            (Some(2 << 30), Counter)
        );
        assert_eq!(local_charge(None, None, cap, used), (None, Missing));
    }
    #[test]
    fn full_duplex_load_uses_each_direction_and_skips_unknown_link_rates() {
        assert_eq!(link_utilization(60., 40., 100, 50), Some(80.));
        assert_eq!(link_utilization(60., 40., 0, 50), Some(80.));
        assert_eq!(link_utilization(60., 40., 0, u64::MAX), None);
        assert_eq!(link_utilization(110., 0., 100, 100), Some(100.));
    }
    #[test]
    fn process_columns_keep_distinct_accelerators_and_sum_device_memory() {
        let device = |id: &str, kind| Adapter {
            profile: Default::default(),
            vendor: None,
            dxgi_pci: None,
            id: id.into(),
            name: id.into(),
            dedicated: 0,
            dedicated_system: None,
            integrated: None,
            shared: 0,
            kind,
            version: None,
            driver: Default::default(),
            kmt: None,
        };
        let mut adapters = vec![
            device("a", Kind::Gpu),
            device("b", Kind::Gpu),
            device("c", Kind::Npu),
        ];
        let engines = [
            ("pid_7_luid_a_phys_0_eng_0_engtype_3D", 16.0),
            ("pid_7_luid_b_phys_0_eng_4_engtype_Copy", 23.0),
            ("pid_7_luid_c_phys_0_eng_1_engtype_Compute", 31.0),
        ]
        .into_iter()
        .map(|(k, v)| (k.into(), v))
        .collect();
        let memory = [("pid_7_luid_a_phys_0", 32.0), ("pid_7_luid_b_phys_0", 64.0)]
            .into_iter()
            .map(|(k, v)| (k.into(), v))
            .collect();
        let result = process_accelerators(
            &adapters,
            &engines,
            memory,
            Values::new(),
            &Values::new(),
            100,
        );
        let key = |t| tm_core::ProcessKey {
            pid: 7,
            created_at: t,
        };
        assert!(result.process(key(None)).is_none() && result.process(key(Some(101))).is_none());
        let row = result.process(key(Some(50))).unwrap();
        assert_eq!(row.gpu.engine.as_deref(), Some("GPU 1 · Copy"));
        assert_eq!(row.gpu.percent, Some(23.0));
        assert_eq!(row.npu.percent, Some(31.0));
        assert_eq!(row.gpu.dedicated, Some(96));
        assert_eq!(row.npu.dedicated, None);
        // The same "Copy" engine label on different cards/physical nodes never
        // allows their timelines to be summed. A suspect per-PID memory counter
        // is neither silently capped nor allowed to dominate the table.
        adapters[0].dedicated = 64;
        let engines = [
            ("pid_8_luid_a_phys_0_eng_0_engtype_3D", 5.),
            ("pid_8_luid_b_phys_1_eng_4_engtype_Copy", 8.),
        ]
        .into_iter()
        .map(|(k, v)| (k.into(), v))
        .collect();
        let memory = [("pid_8_luid_a_phys_0".to_owned(), 128.)]
            .into_iter()
            .collect();
        let b = process_accelerators(
            &adapters,
            &engines,
            memory,
            Values::new(),
            &Values::new(),
            100,
        );
        let b = b
            .process(tm_core::ProcessKey {
                pid: 8,
                created_at: Some(50),
            })
            .unwrap();
        assert!(
            b.gpu.dedicated.is_none() && b.devices[&super::super::graphics::Slot::Gpu(0)].rejected
        );
        let app = super::super::ProcessAccelerators::combined([row.as_ref(), b.as_ref()]);
        assert_eq!(app.gpu.percent, Some(23.));
        assert_eq!(app.gpu.dedicated, Some(96));
        assert!(app.gpu.partial[1]);
        assert_eq!(app.npu.percent, Some(31.));
    }
    #[test]
    fn gpu_utilization_uses_busiest_engine_across_processes() {
        let perf = [
            (
                "pid_1_luid_0x00000000_0x00000001_phys_0_eng_3_engtype_3D",
                30.0,
            ),
            (
                "pid_2_luid_0x00000000_0x00000001_phys_0_eng_3_engtype_3D",
                18.0,
            ),
            (
                "pid_1_luid_0x00000000_0x00000001_phys_0_eng_4_engtype_Copy",
                25.0,
            ),
        ];
        let mut out = Vec::new();
        gpus(
            &mut out,
            &[],
            perf.into_iter().map(|(k, v)| (k.into(), v)).collect(),
            Values::new(),
            Values::new(),
        );
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].series[0].value, Some(48.0));
    }
}
