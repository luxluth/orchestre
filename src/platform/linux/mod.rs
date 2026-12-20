use std::collections::HashMap;
use std::sync::{Arc, mpsc};
use std::time::Instant;

use futures_util::StreamExt;
use mtk::windowing::WindowHandle;
use tokio::runtime::Builder;
use tokio::sync::mpsc as tokio_mpsc;

use crate::orchestra::Orchestra;
use crate::orchestra::audio::LoopMode;

use super::{Platform, PlatformCommand, PlatformMessage};

mod mpris;
mod pw;
mod settings;

use mpris::{MprisPlayer, MprisRoot};
use settings::SettingsProxy;

pub struct LinuxPlatform {
    sx: mpsc::Sender<PlatformCommand>,
    rx: mpsc::Receiver<PlatformCommand>,
}

impl Platform for LinuxPlatform {
    fn init() -> Self {
        let (sx, rx) = mpsc::channel();
        Self { sx, rx }
    }

    fn spawn<M>(self, handle: WindowHandle<M>)
    where
        M: From<PlatformMessage> + Send + 'static,
    {
        pw::spawn_pipewire(handle.clone());

        eprintln!("[platform]: Using linux platform. _Yoshinoya_");
        std::thread::Builder::new()
            .name("orchplatform".to_string())
            .spawn(move || {
                let rt = Builder::new_current_thread()
                    .enable_all()
                    .build()
                    .expect("failed to build tokio runtime");

                rt.block_on(async move {
                    if let Err(e) = run(self.rx, handle).await {
                        eprintln!("[platform]: linux platform exited with error: {e}");
                    }
                });
            })
            .unwrap();
    }

    fn sender(&self) -> mpsc::Sender<PlatformCommand> {
        self.sx.clone()
    }
}

async fn run<M>(
    std_rx: mpsc::Receiver<PlatformCommand>,
    handle: WindowHandle<M>,
) -> zbus::Result<()>
where
    M: From<PlatformMessage> + Send + 'static,
{
    let send = |msg: PlatformMessage| {
        let _ = handle.send(M::from(msg));
    };

    let mut orchestra: Option<Arc<Orchestra>> = None;

    let (cmd_tx, mut cmd_rx) = tokio_mpsc::unbounded_channel();
    tokio::task::spawn_blocking(move || {
        while let Ok(cmd) = std_rx.recv() {
            if cmd_tx.send(cmd).is_err() {
                break;
            }
        }
    });

    let (mpris_tx, mut mpris_rx) = tokio_mpsc::unbounded_channel();
    let root = MprisRoot {
        identity: "Orchestre".to_string(),
        desktop_entry: "orchestre".to_string(),
    };

    let player = MprisPlayer {
        tx: mpris_tx,
        playback_status: "Stopped",
        metadata: HashMap::new(),
        song_id: None,
        position_us: 0,
        position_updated_at: Instant::now(),
        volume: 1.0,
        shuffle: false,
        loop_status: "None",
    };

    let conn = zbus::conn::Builder::session()
        .name("org.mpris.MediaPlayer2.orchestre")
        .serve_at("/org/mpris/MediaPlayer2", root)
        .serve_at("/org/mpris/MediaPlayer2", player)
        .build()
        .await?;

    let settings_proxy = SettingsProxy::new(&conn).await?;
    let mut settings_changes = settings_proxy.receive_setting_changed().await?;

    if let Ok(val) = settings_proxy
        .read_one("org.freedesktop.appearance", "color-scheme")
        .await
        && let Some(scheme) = settings::parse_color_scheme(val)
    {
        send(PlatformMessage::ColorSchemeChanged(scheme));
    }

    if let Ok(val) = settings_proxy
        .read_one("org.gnome.desktop.wm.preferences", "button-layout")
        .await
        && let Some(layout) = settings::parse_button_layout(val)
    {
        send(PlatformMessage::ButtonLayoutChanged(layout));
    }

    let player_iface = conn
        .object_server()
        .interface::<_, MprisPlayer>("/org/mpris/MediaPlayer2")
        .await?;

    loop {
        tokio::select! {
            Some(msg) = mpris_rx.recv() => {
                send(msg);
            },
            Some(cmd) = cmd_rx.recv() => {
                let mut iface = player_iface.get_mut().await;
                let emitter = player_iface.signal_emitter();

                match cmd {
                    PlatformCommand::State(snap) => {
                        let next_status = if snap.is_playing && !snap.is_paused {
                            "Playing"
                        } else if snap.is_paused {
                            "Paused"
                        } else {
                            "Stopped"
                        };

                        if iface.playback_status != next_status {
                            iface.playback_status = next_status;
                            let _ = iface.playback_status_changed(emitter).await;
                        }

                        let next_volume = snap.volume as f64;
                        if (iface.volume - next_volume).abs() > f64::EPSILON {
                            iface.volume = next_volume;
                            let _ = iface.volume_changed(emitter).await;
                        }

                        if iface.shuffle != snap.is_shuffled {
                            iface.shuffle = snap.is_shuffled;
                            let _ = iface.shuffle_changed(emitter).await;
                        }

                        let next_loop = match snap.loop_mode {
                            LoopMode::Off => "None",
                            LoopMode::Track => "Track",
                            LoopMode::Queue => "Playlist",
                        };
                        if iface.loop_status != next_loop {
                            iface.loop_status = next_loop;
                            let _ = iface.loop_status_changed(emitter).await;
                        }

                        let same_song = iface.song_id == snap.song_id;
                        if let Some(pos) = iface.sync_position(snap.elapsed, same_song) {
                            let _ = MprisPlayer::seeked(emitter, pos).await;
                        }

                        if iface.song_id != snap.song_id {
                            iface.song_id = snap.song_id;
                            iface.metadata = mpris::build_metadata(iface.song_id, orchestra.as_deref());
                            let _ = iface.metadata_changed(emitter).await;
                        }
                    }
                    PlatformCommand::LibraryUpdate(orch) => {
                        orchestra = Some(orch);
                        if iface.song_id.is_some() {
                            iface.metadata = mpris::build_metadata(iface.song_id, orchestra.as_deref());
                            let _ = iface.metadata_changed(emitter).await;
                        }
                    }
                    PlatformCommand::Tick(elapsed) => {
                        if let Some(pos) = iface.sync_position(elapsed, true) {
                            let _ = MprisPlayer::seeked(emitter, pos).await;
                        }
                    }
                    // _ => {
                    //     eprintln!("[platform]: Unhandled command {cmd:?}");
                    // }
                }
            }
            Some(signal) = settings_changes.next() => {
                if let Ok(args) = signal.args() {
                    match (args.namespace, args.key) {
                        ("org.freedesktop.appearance", "color-scheme") => {
                            if let Some(scheme) = settings::parse_color_scheme(args.value) {
                                send(PlatformMessage::ColorSchemeChanged(scheme));
                            }
                        }
                        ("org.gnome.desktop.wm.preferences", "button-layout") => {
                            if let Some(layout) = settings::parse_button_layout(args.value) {
                                send(PlatformMessage::ButtonLayoutChanged(layout));
                            }
                        }
                        _ => {}
                    }
                }
            }
        }
    }
}
