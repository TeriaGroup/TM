//! The ETW consumer drains the final buffers before we evaluate the interval.
//! Only scheduler IDs and event times are retained; nothing is written to disk.
use super::scheduler::{Event, Kind};
use std::{
    io, ptr,
    thread::{self, JoinHandle},
};
use windows_sys::Win32::System::Diagnostics::Etw::*;

#[repr(C)]
struct Properties {
    header: EVENT_TRACE_PROPERTIES,
    // Space for the logger name, also required on stop.
    name: [u16; 128],
}
impl Properties {
    fn new() -> Self {
        let mut p = Self {
            header: Default::default(),
            name: [0; 128],
        };
        p.header.Wnode.BufferSize = size_of::<Self>() as u32;
        p.header.Wnode.Flags = WNODE_FLAG_TRACED_GUID;
        p.header.Wnode.ClientContext = 1; // QPC, converted to FILETIME by ProcessTrace
        p.header.LoggerNameOffset = std::mem::offset_of!(Self, name) as u32;
        p.header.LogFileMode = EVENT_TRACE_REAL_TIME_MODE | EVENT_TRACE_SYSTEM_LOGGER_MODE;
        p.header.EnableFlags = EVENT_TRACE_FLAG_CSWITCH | EVENT_TRACE_FLAG_THREAD;
        p.header.FlushTimer = 1;
        p
    }
}
#[derive(Default)]
struct Capture {
    events: Vec<Event>,
    incomplete: bool,
}
unsafe extern "system" fn record(raw: *mut EVENT_RECORD) {
    let r = unsafe { &*raw };
    let h = &r.EventHeader;
    let guid = h.ProviderId;
    if (guid.data1, guid.data2, guid.data3, guid.data4)
        != (
            ThreadGuid.data1,
            ThreadGuid.data2,
            ThreadGuid.data3,
            ThreadGuid.data4,
        )
        || !matches!(h.EventDescriptor.Opcode, 1 | 2 | 36)
    {
        return;
    }
    // ProcessTrace invokes callbacks serially on the consumer thread.
    let capture = unsafe { &mut *r.UserContext.cast::<Capture>() };
    if capture.incomplete {
        return;
    }
    if r.UserData.is_null()
        || r.UserDataLength < 8
        || h.TimeStamp <= 0
        || h.EventDescriptor.Version < 2
        || capture.events.len() >= 1_000_000
    {
        capture.incomplete = true;
        return;
    }
    // Thread_V2/CSwitch: NewThreadId, OldThreadId. Thread_V2/TypeGroup1:
    // ProcessId, TThreadId. Both prefixes use two ULONGs on x86 and x64.
    let [first, second] = unsafe { r.UserData.cast::<[u32; 2]>().read_unaligned() };
    let kind = match h.EventDescriptor.Opcode {
        36 => {
            let ctx = r.BufferContext.Anonymous;
            let cpu = if u32::from(h.Flags) & EVENT_HEADER_FLAG_PROCESSOR_INDEX != 0 {
                unsafe { ctx.ProcessorIndex as usize }
            } else {
                unsafe { ctx.Anonymous.ProcessorNumber as usize }
            };
            Kind::Switch {
                cpu,
                old: second,
                new: first,
            }
        }
        1 => Kind::Start {
            pid: first,
            tid: second,
        },
        _ => Kind::Exit { tid: second },
    };
    capture.events.push(Event {
        time: h.TimeStamp as u64,
        kind,
    });
}

pub(super) struct Session {
    handle: Option<CONTROLTRACE_HANDLE>,
    reader: Option<PROCESSTRACE_HANDLE>,
    consumer: Option<JoinHandle<Result<Capture, String>>>,
}
impl Session {
    pub fn start() -> Result<Self, String> {
        use std::sync::atomic::{AtomicU64, Ordering};
        static ID: AtomicU64 = AtomicU64::new(0);
        let mut name: Vec<u16> = format!(
            "TM-AppCPU-{}-{}-{}",
            std::process::id(),
            super::clock(),
            ID.fetch_add(1, Ordering::Relaxed)
        )
        .encode_utf16()
        .chain(Some(0))
        .collect();
        let mut handle = CONTROLTRACE_HANDLE::default();
        let mut p = Properties::new();
        if unsafe { windows_sys::Win32::System::Com::CoCreateGuid(&mut p.header.Wnode.Guid) } < 0 {
            return Err("Не удалось создать идентификатор трассировки ЦП.".into());
        }
        let rc = unsafe { StartTraceW(&mut handle, name.as_ptr(), &mut p.header) };
        if rc == 5 || rc == 1314 {
            return Err(crate::i18n::tr("Нет доступа к трассировке планировщика. Для мониторинга без повышения прав нужна работающая служба из установщика TM. Для переносной копии доступен запуск от администратора.").into());
        }
        if rc != 0 {
            return Err(crate::i18n::fmt_tr(
                "Не удалось включить трассировку планировщика: {0}",
                &[io::Error::from_raw_os_error(rc as i32).to_string()],
            ));
        }
        let mut session = Self {
            handle: Some(handle),
            reader: None,
            consumer: None,
        };
        let mut capture = Box::<Capture>::default();
        let mut log = EVENT_TRACE_LOGFILEW {
            LoggerName: name.as_mut_ptr(),
            Context: (&mut *capture as *mut Capture).cast(),
            ..Default::default()
        };
        log.Anonymous1.ProcessTraceMode =
            PROCESS_TRACE_MODE_EVENT_RECORD | PROCESS_TRACE_MODE_REAL_TIME;
        log.Anonymous2.EventRecordCallback = Some(record);
        let reader = unsafe { OpenTraceW(&mut log) };
        if reader.Value == u64::MAX {
            return Err(crate::i18n::fmt_tr(
                "Не удалось открыть события планировщика: {0}",
                &[io::Error::last_os_error().to_string()],
            ));
        }
        let consumer = thread::Builder::new()
            .name("cpu-switches".into())
            .spawn(move || {
                let rc = unsafe { ProcessTrace(&reader, 1, ptr::null(), ptr::null()) };
                drop(name);
                if rc != 0 {
                    return Err(crate::i18n::fmt_tr(
                        "Чтение событий ЦП прервано (Windows: {0}).",
                        &[rc.to_string()],
                    ));
                }
                Ok(*capture)
            });
        match consumer {
            Ok(worker) => {
                session.consumer = Some(worker);
                session.reader = Some(reader);
            }
            Err(e) => {
                unsafe { CloseTrace(reader) };
                return Err(e.to_string());
            }
        }
        Ok(session)
    }
    fn stop(&mut self) -> Result<(), String> {
        let Some(handle) = self.handle.take() else {
            return Ok(());
        };
        let mut p = Properties::new();
        let rc =
            unsafe { ControlTraceW(handle, ptr::null(), &mut p.header, EVENT_TRACE_CONTROL_STOP) };
        if rc != 0
            && let Some(reader) = self.reader.take()
        {
            unsafe { CloseTrace(reader) };
        }
        if rc != 0 || p.header.EventsLost != 0 || p.header.RealTimeBuffersLost != 0 {
            return Err("Замер неполный: трассировка была прервана или Windows потеряла события. Повторите замер.".into());
        }
        Ok(())
    }
    pub fn finish(mut self) -> Result<Vec<Event>, String> {
        self.stop()?;
        let capture = self
            .consumer
            .take()
            .unwrap()
            .join()
            .map_err(|_| "Сбор событий ЦП прерван.")??;
        if capture.incomplete {
            return Err("Замер неполный: не удалось обработать все события ЦП.".into());
        }
        Ok(capture.events)
    }
}
impl Drop for Session {
    fn drop(&mut self) {
        let _ = self.stop();
        if let Some(worker) = self.consumer.take() {
            let _ = worker.join();
        }
        if let Some(reader) = self.reader.take() {
            unsafe { CloseTrace(reader) };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cswitch_uses_payload_tids_and_the_full_processor_index() {
        let mut capture = Capture::default();
        let mut ids = [111u32, 222];
        let mut r = EVENT_RECORD {
            UserContext: (&mut capture as *mut Capture).cast(),
            UserData: ids.as_mut_ptr().cast(),
            UserDataLength: 8,
            ..Default::default()
        };
        r.EventHeader.ProviderId = ThreadGuid;
        r.EventHeader.EventDescriptor.Opcode = 36;
        r.EventHeader.EventDescriptor.Version = 4;
        r.EventHeader.TimeStamp = 123;
        r.EventHeader.ThreadId = u32::MAX;
        r.EventHeader.Flags = EVENT_HEADER_FLAG_PROCESSOR_INDEX as u16;
        r.BufferContext.Anonymous.ProcessorIndex = 275;
        unsafe { record(&mut r) };
        assert!(matches!(
            capture.events.as_slice(),
            [Event {
                time: 123,
                kind: Kind::Switch {
                    cpu: 275,
                    old: 222,
                    new: 111
                }
            }]
        ));
        r.UserDataLength = 4;
        unsafe { record(&mut r) };
        assert!(capture.incomplete);
    }
}
