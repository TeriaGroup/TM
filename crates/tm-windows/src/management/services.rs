use super::{check, from_pcwstr, wide};
use std::{
    io, ptr,
    time::{Duration, Instant},
};
use windows_sys::Win32::{Foundation::ERROR_MORE_DATA, System::Services::*};

#[derive(Clone, Debug)]
pub struct Service {
    pub name: String,
    pub display: String,
    pub pid: u32,
    pub state: u32,
    pub accepts_stop: bool,
}

impl Service {
    pub fn state_name(&self) -> &'static str {
        match self.state {
            SERVICE_STOPPED => "Остановлена",
            SERVICE_RUNNING => "Работает",
            SERVICE_START_PENDING => "Запускается",
            SERVICE_STOP_PENDING => "Останавливается",
            SERVICE_PAUSED => "Приостановлена",
            SERVICE_PAUSE_PENDING => "Приостанавливается",
            SERVICE_CONTINUE_PENDING => "Возобновляется",
            _ => "Неизвестно",
        }
    }
    pub fn can_start(&self) -> bool {
        self.state == SERVICE_STOPPED
    }
    pub fn can_stop(&self) -> bool {
        self.accepts_stop && matches!(self.state, SERVICE_RUNNING | SERVICE_PAUSED)
    }
}

struct Handle(SC_HANDLE);
impl Handle {
    fn new(raw: SC_HANDLE) -> io::Result<Self> {
        if raw.is_null() {
            Err(io::Error::last_os_error())
        } else {
            Ok(Self(raw))
        }
    }
}
impl Drop for Handle {
    fn drop(&mut self) {
        unsafe {
            CloseServiceHandle(self.0);
        }
    }
}
fn scm(access: u32) -> io::Result<Handle> {
    Handle::new(unsafe { OpenSCManagerW(ptr::null(), ptr::null(), access) })
}
fn open(name: &str, access: u32) -> io::Result<Handle> {
    let manager = scm(SC_MANAGER_CONNECT)?;
    Handle::new(unsafe { OpenServiceW(manager.0, wide(name).as_ptr(), access) })
}
pub(crate) fn query_state(name: &str) -> io::Result<u32> {
    let service = open(name, SERVICE_QUERY_STATUS)?;
    let mut status = SERVICE_STATUS::default();
    check(unsafe { QueryServiceStatus(service.0, &mut status) })?;
    Ok(status.dwCurrentState)
}

pub fn list() -> io::Result<Vec<Service>> {
    let manager = scm(SC_MANAGER_ENUMERATE_SERVICE)?;
    let mut rows = Vec::new();
    // SCM returns an array of structures followed by UTF-16 strings in a shared buffer.
    // Use naturally aligned storage and copy both strings before the next page.
    let mut storage = vec![0usize; 256 * 1024 / size_of::<usize>()];
    let mut resume = 0;
    loop {
        let mut needed = 0;
        let mut count = 0;
        let ok = unsafe {
            EnumServicesStatusExW(
                manager.0,
                SC_ENUM_PROCESS_INFO,
                SERVICE_WIN32,
                SERVICE_STATE_ALL,
                storage.as_mut_ptr().cast(),
                size_of_val(&*storage) as u32,
                &mut needed,
                &mut count,
                &mut resume,
                ptr::null(),
            )
        };
        let error = io::Error::last_os_error();
        if ok == 0 && error.raw_os_error() != Some(ERROR_MORE_DATA as i32) {
            return Err(error);
        }
        let entries = unsafe {
            std::slice::from_raw_parts(
                storage.as_ptr().cast::<ENUM_SERVICE_STATUS_PROCESSW>(),
                count as usize,
            )
        };
        for entry in entries {
            let status = &entry.ServiceStatusProcess;
            rows.push(Service {
                name: unsafe { from_pcwstr(entry.lpServiceName) },
                display: unsafe { from_pcwstr(entry.lpDisplayName) },
                state: status.dwCurrentState,
                pid: status.dwProcessId,
                accepts_stop: status.dwControlsAccepted & SERVICE_ACCEPT_STOP != 0,
            });
        }
        if ok != 0 {
            break;
        }
        if count == 0 {
            return Err(error);
        }
    }
    rows.sort_by_cached_key(|row| row.name.to_lowercase());
    Ok(rows)
}

pub fn description(name: &str) -> io::Result<String> {
    let service = open(name, SERVICE_QUERY_CONFIG)?;
    let mut size = 0;
    // QueryServiceConfig2 caps the response at 8 KiB.
    let mut storage = vec![0usize; 8192 / size_of::<usize>()];
    check(unsafe {
        QueryServiceConfig2W(
            service.0,
            SERVICE_CONFIG_DESCRIPTION,
            storage.as_mut_ptr().cast(),
            8192,
            &mut size,
        )
    })?;
    let description = unsafe { &*storage.as_ptr().cast::<SERVICE_DESCRIPTIONW>() };
    if description.lpDescription.is_null() {
        return Ok(String::new());
    }
    let raw = unsafe { from_pcwstr(description.lpDescription) };
    if raw.starts_with('@') {
        let mut text = vec![0u16; 8192];
        if unsafe {
            windows_sys::Win32::UI::Shell::SHLoadIndirectString(
                description.lpDescription,
                text.as_mut_ptr(),
                text.len() as u32,
                ptr::null_mut(),
            )
        } >= 0
        {
            return Ok(unsafe { from_pcwstr(text.as_ptr()) });
        }
    }
    Ok(raw)
}

#[derive(Clone, Copy, Debug)]
pub enum Action {
    Start,
    Stop,
    Restart,
}

pub fn change(name: &str, action: Action) -> io::Result<()> {
    let access = match action {
        Action::Start => SERVICE_START,
        Action::Stop => SERVICE_STOP,
        Action::Restart => SERVICE_START | SERVICE_STOP | SERVICE_QUERY_STATUS,
    };
    let service = open(name, access)?;
    if matches!(action, Action::Stop | Action::Restart) {
        let mut status = SERVICE_STATUS::default();
        check(unsafe { ControlService(service.0, SERVICE_CONTROL_STOP, &mut status) })?;
        if matches!(action, Action::Stop) {
            return Ok(());
        }
        // A service may take several seconds to accept a new StartService call.
        let deadline = Instant::now() + Duration::from_secs(60);
        while status.dwCurrentState != SERVICE_STOPPED {
            if Instant::now() >= deadline {
                return Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    "Служба не остановилась за 60 секунд. Проверьте её состояние.",
                ));
            }
            std::thread::sleep(Duration::from_millis(250));
            check(unsafe { QueryServiceStatus(service.0, &mut status) })?;
        }
    }
    check(unsafe { StartServiceW(service.0, 0, ptr::null()) })
}

pub fn open_console() -> io::Result<()> {
    let system =
        std::env::var_os("SystemRoot").ok_or_else(|| io::Error::other("SystemRoot недоступен"))?;
    let dir = std::path::Path::new(&system).join("System32");
    std::process::Command::new(dir.join("mmc.exe"))
        .arg(dir.join("services.msc"))
        .spawn()
        .map(|_| ())
}

#[cfg(test)]
mod tests {
    #[test]
    fn reads_local_service_manager() {
        let rows = super::list().unwrap();
        assert!(
            rows.iter()
                .any(|s| s.name.eq_ignore_ascii_case("RpcSs") && s.pid != 0)
        );
    }
}
