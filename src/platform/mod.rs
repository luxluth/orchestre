use mtk::{ActionButton, windowing::WindowHandle};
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
    ColorSchemeChanged(ColorScheme),
    ButtonLayoutChanged(HeaderLayout),
    OutputDeviceChanged(AudioOutput),
    OutputDisconnected,
}

/// Watches the settings and the audio output of the system.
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ColorScheme {
    Dark,
    Light,
    NoPreference,
}

#[derive(Default, Debug, Clone, Copy, PartialEq, Eq)]
pub enum HeaderButton {
    Minimize,
    Maximize,
    Close,
    #[default]
    Empty,
}

//"appmenu:minimize,maximize,close" -> right
//"minimize,maximize,close:appmenu" -> left
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HeaderLayout {
    pub left: [HeaderButton; 3],
    pub right: [HeaderButton; 3],
}

impl HeaderLayout {
    pub fn left_buttons(&self) -> Vec<ActionButton> {
        self.left
            .iter()
            .filter_map(|e| {
                if *e == HeaderButton::Empty {
                    None
                } else {
                    match *e {
                        HeaderButton::Minimize => Some(ActionButton::Hide),
                        HeaderButton::Maximize => Some(ActionButton::Expand),
                        HeaderButton::Close => Some(ActionButton::Close),
                        HeaderButton::Empty => unreachable!(),
                    }
                }
            })
            .collect()
    }

    pub fn right_buttons(&self) -> Vec<ActionButton> {
        self.right
            .iter()
            .filter_map(|e| {
                if *e == HeaderButton::Empty {
                    None
                } else {
                    match *e {
                        HeaderButton::Minimize => Some(ActionButton::Hide),
                        HeaderButton::Maximize => Some(ActionButton::Expand),
                        HeaderButton::Close => Some(ActionButton::Close),
                        HeaderButton::Empty => unreachable!(),
                    }
                }
            })
            .collect()
    }
}

impl Default for HeaderLayout {
    fn default() -> Self {
        #[cfg(target_os = "macos")]
        {
            Self {
                left: [
                    HeaderButton::Close,
                    HeaderButton::Minimize,
                    HeaderButton::Maximize,
                ],
                right: [HeaderButton::Empty; 3],
            }
        }
        #[cfg(not(target_os = "macos"))]
        {
            Self {
                left: [HeaderButton::Empty; 3],
                right: [
                    HeaderButton::Minimize,
                    HeaderButton::Maximize,
                    HeaderButton::Close,
                ],
            }
        }
    }
}

impl HeaderLayout {
    pub fn from_portal_layout(raw: &str) -> Self {
        let (left_str, right_str) = raw.split_once(':').unwrap_or(("", raw));

        let parse_side = |s: &str| {
            let mut out = [HeaderButton::Empty; 3];
            let mut len = 0;
            for token in s.split(',').map(str::trim) {
                if len == 3 {
                    break;
                }
                let btn = match token {
                    "minimize" => HeaderButton::Minimize,
                    "maximize" => HeaderButton::Maximize,
                    "close" => HeaderButton::Close,
                    _ => continue,
                };
                out[len] = btn;
                len += 1;
            }
            out
        };

        Self {
            left: parse_side(left_str),
            right: parse_side(right_str),
        }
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
