use std::sync::{Arc, mpsc};

use mtk::windowing::WindowHandle;
use windows::{
    Win32::{
        System::Com::{COINIT_MULTITHREADED, CoInitializeEx},
        UI::Shell::SetCurrentProcessExplicitAppUserModelID,
    },
    core::{PCWSTR, w},
};

use crate::orchestra::Orchestra;

use super::{Platform, PlatformCommand, PlatformMessage};

mod endpoint;
mod media;

/// Who the app is to Windows, which finds its name and icon by the shortcut
/// that has the same id: see `packaging/windows/orchestre.wxs`.
const APP_ID: PCWSTR = w!("luxluth.Orchestre");

pub struct WindowsPlatform {
    sx: mpsc::Sender<PlatformCommand>,
    rx: mpsc::Receiver<PlatformCommand>,
}

impl Platform for WindowsPlatform {
    fn init() -> Self {
        // Before any window: it goes on the taskbar under this id.
        // SAFETY: the id is a static string that ends with a nul.
        if let Err(e) = unsafe { SetCurrentProcessExplicitAppUserModelID(APP_ID) } {
            log::warn!("cannot tell Windows who the app is: {e}");
        }
        let (sx, rx) = mpsc::channel();
        Self { sx, rx }
    }

    fn spawn<M>(self, handle: WindowHandle<M>)
    where
        M: From<PlatformMessage> + Send + 'static,
    {
        endpoint::spawn(handle.clone());

        std::thread::Builder::new()
            .name("orchplatform".to_string())
            .spawn(move || {
                init_com();
                if let Err(e) = run(self.rx, handle) {
                    eprintln!("[platform]: windows platform exited with error: {e}");
                }
            })
            .unwrap();
    }

    fn sender(&self) -> mpsc::Sender<PlatformCommand> {
        self.sx.clone()
    }
}

/// Lets this thread use COM, for as long as it lives.
fn init_com() {
    // SAFETY: nothing to uphold; it fails if the thread already has another
    // model, and COM works all the same.
    let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
}

fn run<M>(
    commands: mpsc::Receiver<PlatformCommand>,
    handle: WindowHandle<M>,
) -> windows::core::Result<()>
where
    M: From<PlatformMessage> + Send + 'static,
{
    let mut media = media::MediaControls::new(handle)?;
    let mut orchestra: Option<Arc<Orchestra>> = None;

    while let Ok(command) = commands.recv() {
        let shown = match command {
            PlatformCommand::State(snapshot) => media.set_state(&snapshot, orchestra.as_deref()),
            PlatformCommand::LibraryUpdate(orch) => {
                let shown = media.set_library(&orch);
                orchestra = Some(orch);
                shown
            }
            PlatformCommand::Tick(elapsed) => media.tick(elapsed),
        };
        if let Err(e) = shown {
            log::warn!("cannot update the media controls: {e}");
        }
    }
    Ok(())
}
