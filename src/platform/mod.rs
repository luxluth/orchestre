use mtk::windowing::WindowHandle;
use mtk_platform::{App, media};

#[cfg(target_os = "linux")]
mod linux;
mod now_playing;
#[cfg(target_os = "windows")]
mod windows;

pub use now_playing::NowPlaying;

/// Who the app is to the system. The id for Windows is also the one of the
/// shortcut in `packaging/windows/orchestre.wxs`.
pub const APP: App = App {
    name: "Orchestre",
    desktop_entry: "orchestre",
    windows_id: "luxluth.Orchestre",
};

#[derive(Clone)]
pub enum PlatformMessage {
    Media(media::Event),
    OutputDeviceChanged(AudioOutput),
    OutputDisconnected,
}

/// Watches the audio output of the system.
pub fn spawn<M>(handle: WindowHandle<M>)
where
    M: From<PlatformMessage> + Send + 'static,
{
    #[cfg(target_os = "linux")]
    linux::spawn(handle);
    #[cfg(target_os = "windows")]
    windows::spawn(handle);
    #[cfg(not(any(target_os = "linux", target_os = "windows")))]
    {
        let _ = handle;
        eprintln!("[platform]: Unimplemented platform, some features may be unavailable");
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OutputKind {
    Speaker,
    Headphones,
    Headset,
    Bluetooth,
    Hdmi,
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AudioOutput {
    pub name: String,
    pub description: String,
    pub kind: OutputKind,
}
