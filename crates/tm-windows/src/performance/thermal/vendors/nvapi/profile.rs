use super::{Handle, Nvapi};
use crate::performance::devices::Raster;
use crate::performance::diagnostics::{Fact, fact};
use std::mem::transmute;

#[repr(C)]
#[derive(Default)]
struct Clocks {
    version: u32,
    clock_type: u32,
    domains: [[u32; 2]; 32],
}
fn mhz([flags, khz]: [u32; 2]) -> Option<String> {
    (flags & 1 != 0 && khz != 0 && khz != u32::MAX).then(|| {
        format!(
            "{} МГц",
            (f64::from(khz) / 1000.).to_string().replace('.', ",")
        )
    })
}
impl Nvapi {
    pub(in super::super) fn profile(&self, luid: u64, out: &mut Vec<Fact>) -> Raster {
        let mut raster = Raster::default();
        let Some(h) = self.physical(luid) else {
            return raster;
        };
        type Clock = unsafe extern "C" fn(Handle, *mut Clocks) -> i32;
        type Read = unsafe extern "C" fn(Handle, *mut u32) -> i32;
        unsafe {
            let entry = (self.query)(0xdcb616c3);
            if !entry.is_null() {
                let get = transmute::<Handle, Clock>(entry);
                for kind in [1, 2] {
                    let mut clocks = Clocks {
                        version: 3 << 16 | size_of::<Clocks>() as u32,
                        clock_type: kind,
                        ..Default::default()
                    };
                    if get(h, &mut clocks) != 0 {
                        continue;
                    }
                    if let Some(value) = mhz(clocks.domains[0]) {
                        if kind == 2 {
                            raster.boost_khz = Some(clocks.domains[0][1]);
                        }
                        fact(
                            out,
                            "Штатные частоты",
                            if kind == 1 {
                                "Default Clock"
                            } else {
                                "Boost Clock"
                            },
                            value,
                            "NVIDIA NVAPI",
                        );
                    }
                    if kind == 1
                        && let Some(value) = mhz(clocks.domains[4])
                    {
                        fact(
                            out,
                            "Штатные частоты",
                            "Частота домена памяти",
                            value,
                            "NVIDIA NVAPI · домен памяти",
                        );
                    }
                }
            }
            let read = |id| {
                let ptr = (self.query)(id);
                let mut n = 0;
                (!ptr.is_null()
                    && transmute::<Handle, Read>(ptr)(h, &mut n) == 0
                    && n != 0
                    && n != u32::MAX)
                    .then_some(n)
            };
            if let Some(n) = read(0x46fbeb03) {
                fact(
                    out,
                    "Память",
                    "Объём видеопамяти",
                    crate::performance::Unit::Bytes.format(Some(f64::from(n) * 1024.)),
                    "NVIDIA NVAPI · физическая память",
                );
            }
            // Optional interfaces and enum values as published in NvAPIWrapper's Native/GPU.
            if let Some(n) = read(0xfdc129fa) {
                raster.rops = Some(n);
                fact(out, "Кристалл", "Активные ROPs", n, "NVIDIA NVAPI");
            }
            let makers = [
                "", "Samsung", "Qimonda", "Elpida", "Etron", "Nanya", "SK hynix", "Mosel",
                "Winbond", "ESMT", "Micron",
            ];
            if let Some(name) = read(0x42aea16a).and_then(|n| makers.get(n as usize)) {
                fact(
                    out,
                    "Память",
                    "Производитель видеопамяти",
                    name,
                    "NVIDIA NVAPI",
                );
            }
        }
        raster
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn clock_is_driver_khz_only_when_the_domain_is_present() {
        assert_eq!(mhz([1, 2_617_500]).as_deref(), Some("2617,5 МГц"));
        assert_eq!(mhz([2, 2_617_500]), None);
        assert_eq!(mhz([1, u32::MAX]), None);
        assert_eq!(size_of::<Clocks>(), 264);
    }
}
