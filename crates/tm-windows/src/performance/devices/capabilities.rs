//! API probes create short-lived devices. Run on inventory changes, never per sample/frame.
use super::{Adapter, Fact, Kind, fact};
use crate::performance::thermal::system_library;
use std::{collections::BTreeMap, sync::Arc};
use windows::Win32::{
    Foundation::LUID,
    Graphics::Dxgi::{CreateDXGIFactory1, IDXGIAdapter1, IDXGIFactory4},
};

mod directx;
mod opencl;
mod vulkan;

#[derive(Default)]
pub(in crate::performance) struct Inventory {
    signature: BTreeMap<u64, (Option<[u32; 3]>, Option<String>)>,
    rows: BTreeMap<u64, Vec<Fact>>,
}
impl Inventory {
    pub(in crate::performance) fn apply(&mut self, adapters: &mut [Adapter]) {
        let signature = adapters
            .iter()
            .filter(|a| a.kind == Kind::Gpu && !a.kmt.as_ref().is_some_and(|k| k.linked()))
            .filter_map(|a| Some((a.luid()?, (a.dxgi_pci, a.version.clone()))))
            .collect();
        if self.signature != signature {
            self.rows.clear();
            self.signature = signature;
            let versions = vulkan::versions();
            let cl = opencl::OpenCl::open();
            let factory = unsafe { CreateDXGIFactory1::<IDXGIFactory4>() }.ok();
            for &id in self.signature.keys() {
                let rows = self.rows.entry(id).or_default();
                if let Some(Some(version)) = versions.get(&id) {
                    fact(
                        rows,
                        "Технологии",
                        "Vulkan",
                        version,
                        "Vulkan · физический адаптер",
                    );
                }
                let luid = LUID {
                    HighPart: (id >> 32) as i32,
                    LowPart: id as u32,
                };
                let dxgi = factory
                    .as_ref()
                    .and_then(|f| unsafe { f.EnumAdapterByLuid::<IDXGIAdapter1>(luid) }.ok());
                if let Some(a) = &dxgi {
                    directx::probe(a, rows);
                }
                if let Some(version) = cl.as_ref().and_then(|c| c.version(id, dxgi.as_ref())) {
                    fact(
                        rows,
                        "Технологии",
                        "OpenCL",
                        version,
                        "OpenCL · устройство драйвера",
                    );
                }
            }
        }
        for adapter in adapters {
            if let Some(rows) = adapter.luid().and_then(|id| self.rows.get(&id)) {
                Arc::make_mut(&mut adapter.profile).extend_from_slice(rows);
            }
        }
    }
}
