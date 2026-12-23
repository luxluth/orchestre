use std::{
    path::{Path, PathBuf},
    sync::{
        Arc,
        mpsc::{self, Sender},
    },
    time::Instant,
};

use mtk::windowing::WindowHandle;

use crate::orchestra::{
    Orchestra,
    config::Config,
    tags::{self, Edit},
};

pub enum MuCommand {
    /// Replaces the configured music folders, saves them, then re-indexes.
    SetMusicDirs(Vec<PathBuf>),
    /// Re-indexes every configured music folder.
    Reindex,
    /// Changes the tags of these files, then re-indexes; answers with
    /// [`OrchestraMsg::TagsWritten`].
    EditTags(Vec<PathBuf>, Box<Edit>),
    /// Moves this file to the system's trash, then re-indexes; answers with
    /// [`OrchestraMsg::NotTrashed`] if it cannot.
    Trash(PathBuf),
    /// Opens the system folder picker; answers with
    /// [`OrchestraMsg::FolderPicked`] unless cancelled.
    PickFolder,
}

/// Events the library thread sends to the app.
#[derive(Clone)]
pub enum OrchestraMsg {
    /// A (new) library is available. Sent at startup and after every change.
    Ready(Arc<Orchestra>),
    NeedIndexing,
    /// An index run started without the user asking (e.g. at startup).
    IndexingStarted,
    Indexing(PathBuf),
    FolderPicked(PathBuf),
    /// Tags were changed, and the library is up to date. Holds the files that
    /// could not be, and why.
    TagsWritten(Vec<(PathBuf, String)>),
    /// This file could not be moved to the trash, and why.
    NotTrashed(PathBuf, String),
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

    /// Runs the library thread. Its events reach the app as `M`.
    pub fn spawn<M>(self, handle: WindowHandle<M>)
    where
        M: From<OrchestraMsg> + Send + 'static,
    {
        std::thread::Builder::new()
            .name("mumanager".to_string())
            .spawn(move || {
                let send = |msg: OrchestraMsg| {
                    let _ = handle.send(M::from(msg));
                };

                let mut config = Config::load();
                let mut orchestra = Arc::new(Orchestra::new());

                let reindex = |orchestra: &mut Arc<Orchestra>, config: &Config| {
                    let new_orch = orchestra.reindex(&config.music_dirs, |path: &Path| {
                        send(OrchestraMsg::Indexing(path.to_path_buf()))
                    });
                    if let Err(e) = new_orch.save() {
                        log::error!("failed to save the library cache: {e}");
                    }
                    *orchestra = Arc::new(new_orch);
                    send(OrchestraMsg::Ready(orchestra.clone()));
                };

                let mut init_orch = Orchestra::new();
                if init_orch.load_from_cache() {
                    orchestra = Arc::new(init_orch);
                    send(OrchestraMsg::Ready(orchestra.clone()));

                    if !config.music_dirs.is_empty() {
                        // Pick up files added, changed or deleted since the
                        // last run. The cached library is already on screen;
                        // it is only replaced if something actually changed.
                        let started = Instant::now();
                        let rescanned = orchestra.reindex(&config.music_dirs, |_| {});
                        if rescanned.collection.same_library(&orchestra.collection) {
                            log::info!("startup rescan: no changes ({:?})", started.elapsed());
                        } else {
                            log::info!(
                                "startup rescan: library changed, {} -> {} songs ({:?})",
                                orchestra.collection.songs.len(),
                                rescanned.collection.songs.len(),
                                started.elapsed()
                            );
                            if let Err(e) = rescanned.save() {
                                log::error!("failed to save the library cache: {e}");
                            }
                            orchestra = Arc::new(rescanned);
                            send(OrchestraMsg::Ready(orchestra.clone()));
                        }
                    }
                } else if !config.music_dirs.is_empty() {
                    // No usable cache, but we know what to index.
                    orchestra = Arc::new(init_orch);
                    send(OrchestraMsg::IndexingStarted);
                    reindex(&mut orchestra, &config);
                } else {
                    send(OrchestraMsg::NeedIndexing);
                }

                let save_config = |config: &Config| {
                    if let Err(e) = config.save() {
                        log::error!("failed to save {}: {e}", Config::path().display());
                    }
                };

                while let Ok(cmd) = self.rx.recv() {
                    match cmd {
                        MuCommand::SetMusicDirs(dirs) => {
                            // Reload first: other settings may have been
                            // edited since startup; only the folders change.
                            let on_disk = Config::load();
                            let mut new_config = on_disk.clone();
                            new_config.music_dirs.clear();
                            for dir in dirs {
                                new_config.add_music_dir(dir);
                            }
                            if new_config != on_disk {
                                save_config(&new_config);
                            }
                            config = new_config;
                            reindex(&mut orchestra, &config);
                        }
                        MuCommand::Reindex => reindex(&mut orchestra, &config),
                        MuCommand::EditTags(files, edit) => {
                            let count = files.len();
                            let mut failed = Vec::new();
                            for path in files {
                                if let Err(e) = tags::write(&path, &edit) {
                                    let why = tags::reason(&*e);
                                    log::error!("cannot tag {}: {why}", path.display());
                                    failed.push((path, why));
                                }
                            }
                            if failed.len() < count {
                                reindex(&mut orchestra, &config);
                            }
                            send(OrchestraMsg::TagsWritten(failed));
                        }
                        MuCommand::Trash(path) => match trash::delete(&path) {
                            Ok(()) => reindex(&mut orchestra, &config),
                            // It was already gone: the library is behind.
                            Err(_) if !path.exists() => reindex(&mut orchestra, &config),
                            Err(e) => {
                                log::error!("cannot trash {}: {e}", path.display());
                                send(OrchestraMsg::NotTrashed(path, why_not_trashed(e)));
                            }
                        },
                        MuCommand::PickFolder => {
                            let h = handle.clone();
                            std::thread::spawn(move || {
                                if let Some(folder) = rfd::FileDialog::new().pick_folder() {
                                    let _ = h.send(M::from(OrchestraMsg::FolderPicked(folder)));
                                }
                            });
                        }
                    }
                }
            })
            .unwrap();
    }
}

/// What to tell of `error`, which says it for a developer.
fn why_not_trashed(error: trash::Error) -> String {
    match error {
        trash::Error::Unknown { description } | trash::Error::Os { description, .. } => description,
        #[cfg(target_os = "linux")]
        trash::Error::FileSystem { source, .. } => source.to_string(),
        trash::Error::CouldNotAccess { .. } => "it cannot be accessed".into(),
        other => other.to_string(),
    }
}
