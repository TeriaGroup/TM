use super::Reply;
use eframe::egui::Context;
use std::{
    io,
    ptr::{null, null_mut},
    sync::mpsc::{Receiver, Sender, channel, sync_channel},
    thread,
};
use windows_sys::Win32::{
    System::{Com::*, Threading::GetCurrentThreadId},
    UI::WindowsAndMessaging::*,
};

type Work = Box<dyn FnOnce() -> io::Result<Reply> + Send>;
const WAKE: u32 = WM_APP + 147;

pub(super) struct Worker {
    jobs: Sender<(Work, Context)>,
    replies: Receiver<io::Result<Reply>>,
    thread_id: u32,
}

impl Worker {
    pub fn start() -> io::Result<Self> {
        let (jobs, requests) = channel::<(Work, Context)>();
        let (answers, replies) = channel();
        let (started, ready) = sync_channel(1);
        thread::Builder::new()
            .name("task-manager-commands".into())
            .spawn(move || unsafe {
                let hr = CoInitializeEx(
                    null(),
                    (COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) as u32,
                );
                if hr < 0 {
                    let _ =
                        started.send(Err(io::Error::other(format!("Инициализация COM: {hr:#x}"))));
                    return;
                }
                let mut msg = MSG::default();
                // Create the message queue before sharing the ID with PostThreadMessageW.
                PeekMessageW(&mut msg, null_mut(), 0, 0, PM_NOREMOVE);
                let _ = started.send(Ok(GetCurrentThreadId()));
                while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
                    if msg.hwnd.is_null() && msg.message == WAKE {
                        for (work, ctx) in requests.try_iter() {
                            if answers.send(work()).is_err() {
                                break;
                            }
                            ctx.request_repaint();
                        }
                    } else {
                        TranslateMessage(&msg);
                        DispatchMessageW(&msg);
                    }
                }
                CoUninitialize();
            })?;
        let thread_id = ready
            .recv()
            .map_err(|_| io::Error::other("Поток команд недоступен."))??;
        Ok(Self {
            jobs,
            replies,
            thread_id,
        })
    }

    pub fn post(
        &self,
        ctx: &Context,
        work: impl FnOnce() -> io::Result<Reply> + Send + 'static,
    ) -> io::Result<()> {
        self.jobs
            .send((Box::new(work), ctx.clone()))
            .map_err(|_| io::Error::other("Поток команд завершён."))?;
        if unsafe { PostThreadMessageW(self.thread_id, WAKE, 0, 0) } == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }

    pub fn result(&self) -> Option<io::Result<Reply>> {
        use std::sync::mpsc::TryRecvError;
        match self.replies.try_recv() {
            Ok(value) => Some(value),
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => {
                Some(Err(io::Error::other("Поток команд завершён.")))
            }
        }
    }
}
impl Drop for Worker {
    fn drop(&mut self) {
        unsafe { PostThreadMessageW(self.thread_id, WM_QUIT, 0, 0) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn native_worker_runs_off_the_ui_thread_and_returns_the_command_result() {
        let worker = Worker::start().unwrap();
        let caller = unsafe { GetCurrentThreadId() };
        worker
            .post(&Context::default(), move || {
                assert_ne!(unsafe { GetCurrentThreadId() }, caller);
                Ok(Reply::Complete)
            })
            .unwrap();
        assert!(matches!(
            worker.replies.recv_timeout(Duration::from_secs(3)),
            Ok(Ok(Reply::Complete))
        ));
    }
}
