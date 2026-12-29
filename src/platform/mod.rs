use std::{
    sync::{Arc, mpsc},
    time::Duration,
};

use mtk::{ActionButton, windowing::WindowHandle};

use crate::orchestra::{
    Orchestra,
    audio::{LoopMode, PlayerSnapshot},
};

#[cfg(target_os = "linux")]
mod linux;

#[cfg(target_os = "linux")]
pub type CurrentPlatform = linux::LinuxPlatform;

#[cfg(target_os = "windows")]
mod windows;

#[cfg(target_os = "windows")]
pub type CurrentPlatform = windows::WindowsPlatform;

#[cfg(not(any(target_os = "linux", target_os = "windows")))]
pub type CurrentPlatform = StubPlatform;

#[derive(Clone)]
pub enum PlatformMessage {
    Play,
    Pause,
    PlayPause,
    Next,
    Previous,
    SetVolume(f32),
    Seek(Duration),
    ColorSchemeChanged(ColorScheme),
    Shuffle(bool),
    SetLoopMode(LoopMode),
    ButtonLayoutChanged(HeaderLayout),
    OutputDeviceChanged(AudioOutput),
    OutputDisconnected,
}

#[derive(Debug)]
pub enum PlatformCommand {
    State(PlayerSnapshot),
    LibraryUpdate(Arc<Orchestra>),
    Tick(Duration),
}

/// Represent the glue between some platform specifics and the app
pub trait Platform {
    /// May construct some stuff
    fn init() -> Self;
    /// Start the platform worker
    fn spawn<M>(self, handle: WindowHandle<M>)
    where
        M: From<PlatformMessage> + Send + 'static;

    /// Get a sender to communicate with the platform
    fn sender(&self) -> mpsc::Sender<PlatformCommand>;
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

#[allow(dead_code)]
/// A mocked platform
pub struct StubPlatform {
    sx: mpsc::Sender<PlatformCommand>,
}

impl Platform for StubPlatform {
    fn init() -> Self {
        let (sx, _) = mpsc::channel();
        Self { sx }
    }

    fn spawn<M>(self, _: WindowHandle<M>)
    where
        M: From<PlatformMessage> + Send + 'static,
    {
        eprintln!("[platform]: Unimplemented platform, some features may be unavailable");
        eprintln!("[platform]: stub platform is non spawnable");
    }

    fn sender(&self) -> mpsc::Sender<PlatformCommand> {
        self.sx.clone()
    }
}

/// Create a new platform affairs handler
/// [StubPlatform] is returned if not implemented yet
pub fn init_platform() -> CurrentPlatform {
    CurrentPlatform::init()
}
