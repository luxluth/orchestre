use mtk::windowing::WindowHandle;

use super::PlatformMessage;

mod pw;

pub fn spawn<M>(handle: WindowHandle<M>)
where
    M: From<PlatformMessage> + Send + 'static,
{
    eprintln!("[platform]: Using linux platform. _Yoshinoya_");
    pw::spawn_pipewire(handle);
}
