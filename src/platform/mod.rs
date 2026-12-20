use std::{
    sync::{Arc, mpsc},
    time::Duration,
};

use mtk::windowing::WindowHandle;

use crate::orchestra::{
    Orchestra,
    audio::{LoopMode, PlayerSnapshot},
};

#[cfg(target_os = "linux")]
mod linux;

#[cfg(target_os = "linux")]
pub type CurrentPlatform = linux::LinuxPlatform;

#[cfg(not(target_os = "linux"))]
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

#[allow(dead_code)]
/// A mocked platform
struct StubPlatform {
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
