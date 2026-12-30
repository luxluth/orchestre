use mtk::windowing::WindowHandle;
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};

use super::PlatformMessage;

mod endpoint;

pub fn spawn<M>(handle: WindowHandle<M>)
where
    M: From<PlatformMessage> + Send + 'static,
{
    endpoint::spawn(handle);
}

/// Lets this thread use COM, for as long as it lives.
fn init_com() {
    // SAFETY: nothing to uphold; it fails if the thread already has another
    // model, and COM works all the same.
    let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
}
