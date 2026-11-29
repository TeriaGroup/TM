use super::{Adl, Handle};
use crate::performance::diagnostics::{Fact, fact};
#[repr(C)]
#[derive(Default)]
struct Core {
    generation: i32,
    units: i32,
    elements: i32,
    simds: i32,
    rops: i32,
    reserved: [i32; 11],
}
#[repr(C)]
struct Memory {
    size: i64,
    kind: [u8; 256],
    bandwidth: i64,
    hyper: i64,
    invisible: i64,
    visible: i64,
    vendor: i64,
}
impl Adl {
    pub(super) fn profile(&self, pci: [u32; 3], out: &mut Vec<Fact>) {
        let Some(index) = self.index(pci) else { return };
        unsafe {
            type ReadCore = unsafe extern "C" fn(Handle, i32, *mut Core) -> i32;
            let mut c = Core::default();
            if let Ok(f) = self
                ._lib
                .get::<ReadCore>(b"ADL2_Adapter_Graphic_Core_Info_Get")
                && f(self.h, index, &mut c) == 0
            {
                if matches!(c.generation, 2 | 3)
                    && c.units > 0
                    && c.elements > 0
                    && let Some(n) = c.units.checked_mul(c.elements)
                {
                    fact(
                        out,
                        "Адаптер",
                        "Ядра GPU",
                        n,
                        "AMD ADL · вычислительные элементы",
                    );
                }
                if matches!(c.generation, 1 | 2) && c.rops > 0 {
                    fact(out, "Кристалл", "Активные ROPs", c.rops, "AMD ADL");
                }
            }
            type ReadMemory = unsafe extern "C" fn(Handle, i32, *mut Memory) -> i32;
            let mut m: Memory = std::mem::zeroed();
            if let Ok(f) = self._lib.get::<ReadMemory>(b"ADL2_Adapter_MemoryInfo3_Get")
                && f(self.h, index, &mut m) == 0
            {
                if m.bandwidth > 0 {
                    fact(
                        out,
                        "Пропускная способность по паспорту",
                        "Пропускная способность VRAM",
                        format!("{} МБ/с", m.bandwidth),
                        "AMD ADL · штатный режим",
                    );
                }
                let maker = match m.vendor {
                    1 => "Samsung",
                    2 => "Infineon",
                    3 => "Elpida",
                    4 => "Etron",
                    5 => "Nanya",
                    6 => "SK hynix",
                    7 => "Mosel",
                    8 => "Winbond",
                    9 => "ESMT",
                    15 => "Micron",
                    _ => "",
                };
                fact(out, "Память", "Производитель видеопамяти", maker, "AMD ADL");
            }
        }
    }
}
