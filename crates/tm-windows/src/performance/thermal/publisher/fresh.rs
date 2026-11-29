use super::{Frame, GLOBAL, Kind, Reader, Resource, now, parse, request, snapshot};
use crate::performance::hotspot::{DieSample, DieState, ServiceState};
use crate::publication::wide;
use std::{
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    time::{Duration, Instant},
};
use windows_sys::Win32::System::Threading::{
    OpenEventW, SYNCHRONIZATION_SYNCHRONIZE, WaitForSingleObject,
};
#[cfg(test)]
mod tests;

// Only for an explicit measurement (worker/CLI), never the UI thread or normal sample loop.
fn fresh_frame(name: &str, deadline: Instant) -> Result<Frame, DieState> {
    let mut seen = snapshot(name).map(|(seq, _)| seq);
    let requested = now();
    let ping = || {
        request(name).map_err(|e| {
            if e.kind() == std::io::ErrorKind::PermissionDenied {
                DieState::AccessDenied
            } else {
                DieState::Offline
            }
        })
    };
    ping()?;
    let mut retried = false;
    let raw = unsafe {
        OpenEventW(
            SYNCHRONIZATION_SYNCHRONIZE,
            0,
            wide(&format!("{name}.Published")).as_ptr(),
        )
    };
    let signal = (!raw.is_null()).then(|| unsafe { OwnedHandle::from_raw_handle(raw) });
    loop {
        if Instant::now() >= deadline {
            return Err(DieState::Timeout);
        }
        if let Some((seq, bytes)) = snapshot(name)
            && Some(seq) != seen
        {
            seen = Some(seq);
            if let Some(mut frame) = parse(&bytes, now())
                && frame.mode != "user"
                && frame.stamp >= requested
            {
                match &mut frame.hotspots {
                    Some(boards) if boards.iter().all(|p| p.sampled_ms > requested) => {
                        return Ok(frame);
                    }
                    // An old publisher only timestamps the *end* of a poll. A second
                    // publication after the first observed commit must have started later.
                    None if retried => return Ok(frame),
                    Some(boards) if retried => {
                        // A persistently stale board must not suppress a fresh one.
                        for p in boards.iter_mut().filter(|p| p.sampled_ms <= requested) {
                            p.sampled_ms = 0;
                        }
                        return Ok(frame);
                    }
                    _ => (),
                }
                retried = true;
            }
            // A poll that started before the button press can finish after it. Ask again.
            ping()?;
        }
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Err(DieState::Timeout);
        }
        let delay = remaining.min(Duration::from_millis(80));
        if let Some(ev) = &signal {
            unsafe {
                WaitForSingleObject(ev.as_raw_handle(), delay.as_millis().max(1) as u32);
            }
        } else {
            std::thread::sleep(delay);
        }
    }
}
fn fresh_service(name: &str, budget: Duration, starting: bool) -> Result<Frame, DieState> {
    let deadline = Instant::now() + budget;
    let die = format!("{name}.Hotspot");
    loop {
        match fresh_frame(&die, deadline) {
            Err(DieState::Offline) => (),
            result => return result,
        }
        match fresh_frame(name, deadline) {
            Err(DieState::Offline) if starting && Instant::now() < deadline => {
                std::thread::sleep(
                    deadline
                        .saturating_duration_since(Instant::now())
                        .min(Duration::from_millis(80)),
                );
            }
            result => return result,
        }
    }
}
impl Reader {
    pub(in crate::performance) fn fresh_gpu_frame(
        rs: &mut [Resource],
        service: ServiceState,
        budget: Duration,
    ) {
        let result = match service {
            ServiceState::NotInstalled => Err(DieState::ServiceMissing),
            ServiceState::Stopped => Err(DieState::ServiceStopped),
            s => fresh_service(
                GLOBAL,
                budget,
                matches!(s, ServiceState::Starting | ServiceState::Running),
            ),
        };
        match result {
            Ok(f) => Self::default().service_frame(rs, f, now()),
            Err(state) => {
                for r in rs.iter_mut().filter(|r| {
                    r.kind == Kind::Gpu
                        && r.diagnostics.vendor == Some(0x10de)
                        && !r.diagnostics.linked_gpu
                }) {
                    r.diagnostics.die_probe = Some(DieSample::empty(state));
                    r.diagnostics.gpu_thermal_note = state.label();
                }
            }
        }
    }
}
