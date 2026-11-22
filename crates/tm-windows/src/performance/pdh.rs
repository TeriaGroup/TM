use std::collections::BTreeMap;
use std::ptr::{null, null_mut};
use windows_sys::Win32::System::Performance::*;

pub type Values = BTreeMap<String, f64>;

pub struct Query {
    handle: PDH_HQUERY,
    counters: BTreeMap<&'static str, PDH_HCOUNTER>,
}

impl Query {
    pub fn new(paths: &[(&'static str, &str)]) -> Self {
        unsafe {
            let mut handle = null_mut();
            let mut counters = BTreeMap::new();
            if PdhOpenQueryW(null(), 0, &mut handle) == 0 {
                for &(id, path) in paths {
                    let path: Vec<_> = path.encode_utf16().chain(Some(0)).collect();
                    let mut counter = null_mut();
                    if PdhAddEnglishCounterW(handle, path.as_ptr(), 0, &mut counter) == 0 {
                        counters.insert(id, counter);
                    }
                }
            }
            Self { handle, counters }
        }
    }

    pub fn collect(&self) -> bool {
        !self.handle.is_null() && unsafe { PdhCollectQueryData(self.handle) == 0 }
    }

    pub fn values(&self, id: &str) -> Values {
        let Some(&counter) = self.counters.get(id) else {
            return Values::new();
        };
        let mut values = Values::new();
        unsafe {
            // The required buffer size may change when a device/process appears.
            for _ in 0..2 {
                let mut bytes = 0;
                let mut count = 0;
                const FORMAT: u32 = PDH_FMT_DOUBLE | 0x8000; // PDH_FMT_NOCAP100
                if PdhGetFormattedCounterArrayW(counter, FORMAT, &mut bytes, &mut count, null_mut())
                    != PDH_MORE_DATA
                    || bytes == 0
                {
                    break;
                }
                // Both the array of structures and its embedded UTF-16 strings live in this buffer.
                let mut buffer = vec![0u64; (bytes as usize).div_ceil(size_of::<u64>())];
                let items = buffer.as_mut_ptr().cast::<PDH_FMT_COUNTERVALUE_ITEM_W>();
                let status =
                    PdhGetFormattedCounterArrayW(counter, FORMAT, &mut bytes, &mut count, items);
                if status == PDH_MORE_DATA {
                    continue;
                }
                if status != 0
                    || count as usize
                        > buffer.len() * size_of::<u64>() / size_of::<PDH_FMT_COUNTERVALUE_ITEM_W>()
                {
                    break;
                }
                for item in std::slice::from_raw_parts(items, count as usize) {
                    if item.FmtValue.CStatus > 1 || item.szName.is_null() {
                        continue;
                    }
                    let value = item.FmtValue.Anonymous.doubleValue;
                    if !value.is_finite() || value < 0.0 {
                        continue;
                    }
                    let start = item.szName as usize;
                    let end = buffer.as_ptr() as usize + buffer.len() * size_of::<u64>();
                    if start < buffer.as_ptr() as usize || start >= end || !start.is_multiple_of(2)
                    {
                        continue;
                    }
                    let name = std::slice::from_raw_parts(item.szName, (end - start) / 2);
                    values.insert(super::wide_text(name), value);
                }
                break;
            }
        }
        values
    }

    pub fn scalar(&self, id: &str) -> Option<f64> {
        let counter = *self.counters.get(id)?;
        let mut value = PDH_FMT_COUNTERVALUE::default();
        unsafe {
            if PdhGetFormattedCounterValue(counter, PDH_FMT_DOUBLE, null_mut(), &mut value) != 0
                || value.CStatus > 1
            {
                return None;
            }
            let v = value.Anonymous.doubleValue;
            (v.is_finite() && v >= 0.0).then_some(v)
        }
    }
}

impl Drop for Query {
    fn drop(&mut self) {
        if !self.handle.is_null() {
            unsafe {
                PdhCloseQuery(self.handle);
            }
        }
    }
}
