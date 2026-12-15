use std::{
    path::{Path, PathBuf},
    time::Instant,
    sync::{
        Arc,
        mpsc::{self, Sender},
    },
};

use arc_swap::ArcSwap;
use mtk::windowing::WindowHandle;

use crate::{
    orchestra::{Orchestra, audio::PlayerMsg, config::Config},
    pages::{album::AlbumMsg, landing::LandingMsg, library::LibraryMsg},
};

pub enum MuCommand {
    /// Replaces the configured music folders, saves them, then re-indexes.
    SetMusicDirs(Vec<PathBuf>),
    /// Re-indexes every configured music folder.
    #[allow(dead_code)] // no UI for it yet
    Reindex,
    PickFolder(fn(PathBuf) -> AppMsg),
}

#[derive(Clone)]
pub enum OrchestraMsg {
    Ready(Arc<ArcSwap<Orchestra>>),
    NeedIndexing,
    /// An index run started without the user asking (e.g. at startup).
    IndexingStarted,
    Indexing(PathBuf),
}

#[derive(Clone)]
pub enum AppMsg {
    Orchestra(OrchestraMsg),
    Landing(LandingMsg),
    Library(LibraryMsg),
    AlbumPage(AlbumMsg),
    Player(PlayerMsg),
}

pub struct Mu {
    sx: mpsc::Sender<MuCommand>,
    rx: mpsc::Receiver<MuCommand>,
}

impl Mu {
    pub fn new() -> Self {
        let (sx, rx) = mpsc::channel();
        Mu { sx, rx }
    }

    pub fn sender(&self) -> Sender<MuCommand> {
        self.sx.clone()
    }

    pub fn spawn(self, handle: WindowHandle<AppMsg>) {
        std::thread::Builder::new()
            .name("mumanager".to_string())
            .spawn(move || {
                let orchestra = Arc::new(ArcSwap::from_pointee(Orchestra::new()));
                let mut config = Config::load();

                let report_progress = |path: &Path| {
                    let _ = handle.send(AppMsg::Orchestra(OrchestraMsg::Indexing(path.to_path_buf())));
                };

                let reindex = |config: &Config| {
                    let new_orch = orchestra.load().reindex(&config.music_dirs, report_progress);
                    if let Err(e) = new_orch.save() {
                        log::error!("failed to save the library cache: {e}");
                    }
                    orchestra.store(Arc::new(new_orch));
                    let _ = handle.send(AppMsg::Orchestra(OrchestraMsg::Ready(orchestra.clone())));
                };

                let mut init_orch = Orchestra::new();
                if init_orch.load_from_cache() {
                    orchestra.store(Arc::new(init_orch));
                    let _ = handle.send(AppMsg::Orchestra(OrchestraMsg::Ready(orchestra.clone())));

                    if !config.music_dirs.is_empty() {
                        // Pick up files added, changed or deleted since the
                        // last run. The cached library is already on screen;
                        // it is only replaced if something actually changed.
                        let started = Instant::now();
                        let current = orchestra.load_full();
                        let rescanned = current.reindex(&config.music_dirs, |_| {});
                        if rescanned.collection.same_library(&current.collection) {
                            log::info!("startup rescan: no changes ({:?})", started.elapsed());
                        } else {
                            log::info!(
                                "startup rescan: library changed, {} -> {} songs ({:?})",
                                current.collection.songs.len(),
                                rescanned.collection.songs.len(),
                                started.elapsed()
                            );
                            if let Err(e) = rescanned.save() {
                                log::error!("failed to save the library cache: {e}");
                            }
                            orchestra.store(Arc::new(rescanned));
                            let _ = handle
                                .send(AppMsg::Orchestra(OrchestraMsg::Ready(orchestra.clone())));
                        }
                    }
                } else if !config.music_dirs.is_empty() {
                    // No usable cache, but we know what to index.
                    orchestra.store(Arc::new(init_orch));
                    let _ = handle.send(AppMsg::Orchestra(OrchestraMsg::IndexingStarted));
                    reindex(&config);
                } else {
                    let _ = handle.send(AppMsg::Orchestra(OrchestraMsg::NeedIndexing));
                }

                let save_config = |config: &Config| {
                    if let Err(e) = config.save() {
                        log::error!("failed to save {}: {e}", Config::path().display());
                    }
                };

                while let Ok(cmd) = self.rx.recv() {
                    match cmd {
                        MuCommand::SetMusicDirs(dirs) => {
                            let mut new_config = config.clone();
                            new_config.music_dirs.clear();
                            for dir in dirs {
                                new_config.add_music_dir(dir);
                            }
                            if new_config != config {
                                config = new_config;
                                save_config(&config);
                            }
                            reindex(&config);
                        }
                        MuCommand::Reindex => reindex(&config),
                        MuCommand::PickFolder(to_msg) => {
                            let h = handle.clone();
                            std::thread::spawn(move || {
                                if let Some(folder) = rfd::FileDialog::new().pick_folder() {
                                    let _ = h.send(to_msg(folder));
                                }
                            });
                        }
                    }
                }
            })
            .unwrap();
    }
}
