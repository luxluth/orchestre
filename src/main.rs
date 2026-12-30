// A release opens no console behind its window on Windows.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::{
    sync::{Arc, atomic::AtomicU64, mpsc::Sender},
    time::{Duration, Instant},
};

mod fonts;
mod icons;
mod orchestra;
mod pages;
mod platform;
mod widgets;

use mtk_platform::media;

use mtk::{
    Lens, PageTransition, Size, Style, ViewStyleExt,
    command::Command,
    switch,
    ui::{
        BoxedViewExt, OsDraggableExt, Signal, View, ViewAdaptExt, ViewEventExt, router, scope,
        signal,
        widgets::{container, csd_frame},
    },
    windowing::{Window, WindowAttributes},
};

use crate::{
    orchestra::{
        Orchestra,
        audio::{GlobalPlayerCmd, MusicPlayer, PlayerMsg},
        config::{Config, ThemeChoice},
        listening::{Heard, Listening},
        lyrics::Lyrics,
        mu_thread::{Mu, MuCommand, OrchestraMsg},
        track::{Album, Id, Song},
    },
    pages::{
        Theme,
        landing::{LandingMsg, LandingState},
        player::{PlayerState, PlayerUiMsg},
        stage::{
            IsleKind, StageMsg, StageState,
            editor::{Request as EditRequest, pick_cover},
            isles::{Library, StageData},
            settings::SettingsMsg,
        },
    },
    platform::{AudioOutput, NowPlaying, PlatformMessage},
};

#[derive(Clone)]
pub enum AppMsg {
    Orchestra(OrchestraMsg),
    Landing(LandingMsg),
    Player(PlayerMsg),
    PlayerUi(PlayerUiMsg),
    Stage(StageMsg),
    /// The next lyric line is due: from the timer with this number.
    LyricsTick(u64),
    /// Escape, from anywhere: closes the innermost thing open.
    Escape,
    /// The system's light or dark preference, at start and on change.
    SystemTheme(Theme),
    /// Time for lyrics read by hand to follow the song again, unless the
    /// wheel turned since.
    LyricsReturn,
    /// Platform/OS messages
    Platform(PlatformMessage),
}

impl From<OrchestraMsg> for AppMsg {
    fn from(msg: OrchestraMsg) -> Self {
        AppMsg::Orchestra(msg)
    }
}

impl From<PlatformMessage> for AppMsg {
    fn from(msg: PlatformMessage) -> Self {
        AppMsg::Platform(msg)
    }
}

impl From<PlayerMsg> for AppMsg {
    fn from(msg: PlayerMsg) -> Self {
        AppMsg::Player(msg)
    }
}

#[derive(PartialEq, Clone, Copy)]
enum Page {
    Landing,
    Stage,
}

const INITIAL_TITLE: &str = "Orchestre";

#[derive(Lens)]
pub struct Supervisor {
    current_page: Page,
    now_playing: NowPlaying,
    pub mu_sx: Sender<MuCommand>,
    pub mp_sx: Sender<GlobalPlayerCmd>,
    pub progress: Duration,
    pub progress_raw: Arc<AtomicU64>,
    pub landing: LandingState,
    pub library: Signal<Arc<Library>>,
    pub player: PlayerState,
    pub stage: StageState,
    /// The current track's lyrics, loaded when it starts, and the track
    /// they were looked for: it may have none.
    pub lyrics: Signal<Option<Arc<Lyrics>>>,
    pub lyrics_song: Option<Id>,
    /// The lyric line being sung, and the playback position when the lyrics
    /// last changed.
    pub lyric_line: Signal<Option<usize>>,
    pub lyric_pos: Signal<Duration>,
    /// Number of the last timer set for the next lyric line; an older one
    /// that fires does nothing.
    pub lyric_timer: u64,
    /// When `player.elapsed` was last reported, to tell the position
    /// between the player's reports (every 500 ms).
    pub reported_at: Instant,
    /// The theme in effect: the one chosen, or the system's.
    pub theme: Theme,
    /// The system's preference, as last reported.
    pub system_theme: Theme,
    /// `orchestre.conf` as last read or written by the app.
    pub config: Config,
    /// While the folders are read again from the settings: the file being
    /// read.
    pub scanning: Option<String>,
    /// Plays and likes, saved in the data directory.
    pub listening: Signal<Arc<Listening>>,
    /// A timer is on its way to bring lyrics read by hand back.
    pub lyrics_return_pending: bool,
    /// How much of the current track was heard, toward a play.
    pub heard: Option<Heard>,
    /// Platform specific audio output device
    pub output_device: Option<AudioOutput>,
    window_title: String,
}

/// Takes the player's latest position toward a play of the current track,
/// and saves the count when it becomes one.
fn hear(state: &mut Supervisor) {
    let Some(song) = state.player.song_id() else {
        return;
    };
    let library = state.library.get();
    let length = library
        .orchestra
        .get_song(&song)
        .map_or(Duration::ZERO, |s| s.duration);
    let playing = state.player.is_playing();
    if let Some(played) = Heard::hear(
        &mut state.heard,
        song,
        state.player.elapsed.get_untracked(),
        playing,
        length,
    ) {
        state
            .listening
            .update(|l| Arc::make_mut(l).count_play(played));
        save_listening(&state.listening.get());
    }
}

fn save_listening(listening: &Listening) {
    if let Err(e) = listening.save() {
        log::error!("failed to save {}: {e}", Listening::path().display());
    }
}

/// Applies a change made in the settings panel, and saves it.
fn change_settings(state: &mut Supervisor, msg: SettingsMsg) {
    match msg {
        SettingsMsg::PickFolder => {
            let _ = state.mu_sx.send(MuCommand::PickFolder);
        }
        SettingsMsg::RemoveFolder(index) => {
            let mut dirs = state.config.music_dirs.clone();
            // The library keeps at least one folder.
            if dirs.len() > 1 && index < dirs.len() {
                dirs.remove(index);
                set_music_dirs(state, dirs);
            }
        }
        SettingsMsg::Rescan => {
            state.scanning = Some(String::new());
            let _ = state.mu_sx.send(MuCommand::Reindex);
        }
        SettingsMsg::SetTuning432(on) => {
            save_config(state, |c| c.tuning_432 = on);
            let _ = state.mp_sx.send(GlobalPlayerCmd::SetTuning432(on));
        }
        SettingsMsg::SetLevelLoudness(on) => {
            save_config(state, |c| c.level_loudness = on);
            let _ = state.mp_sx.send(GlobalPlayerCmd::SetLevelLoudness(on));
        }
        SettingsMsg::SetTheme(choice) => {
            save_config(state, |c| c.theme = choice);
            state.theme = theme_in_effect(&state.config, state.system_theme);
        }
        SettingsMsg::SetAccentFromCover(on) => {
            save_config(state, |c| c.accent_from_cover = on);
            state.player.accent_fixed.set(!on);
        }
    }
}

fn theme_in_effect(config: &Config, system: Theme) -> Theme {
    match config.theme {
        ThemeChoice::System => system,
        ThemeChoice::Light => Theme::Light,
        ThemeChoice::Dark => Theme::Dark,
    }
}

/// The library thread saves the folders and reads them all again.
fn set_music_dirs(state: &mut Supervisor, dirs: Vec<std::path::PathBuf>) {
    let mut config = state.config.clone();
    config.music_dirs.clear();
    for dir in &dirs {
        config.add_music_dir(dir.clone());
    }
    if config.music_dirs == state.config.music_dirs {
        return;
    }
    state.config.music_dirs = config.music_dirs;
    state.scanning = Some(String::new());
    let _ = state.mu_sx.send(MuCommand::SetMusicDirs(dirs));
}

/// Changes one setting in `orchestre.conf`. The file is read again first,
/// as the library thread does for the folders: each changes only its own.
fn save_config(state: &mut Supervisor, change: impl Fn(&mut Config)) {
    let mut on_disk = Config::load();
    change(&mut on_disk);
    change(&mut state.config);
    if let Err(e) = on_disk.save() {
        log::error!("failed to save {}: {e}", Config::path().display());
    }
}

/// Lists the library's songs and albums in the order the stage starts from.
fn list_library(orch: Arc<Orchestra>) -> Library {
    let mut songs: Vec<&Song> = orch.collection.songs.values().collect();
    songs.sort_by(|a, b| {
        b.created_at
            .cmp(&a.created_at)
            .then_with(|| a.title.cmp(&b.title))
    });
    let mut albums: Vec<&Album> = orch.collection.albums.values().collect();
    albums.sort_by_cached_key(|a| a.name.to_lowercase());
    let total_duration: Duration = songs.iter().map(|s| s.duration).sum();
    let mut seen_artists: std::collections::HashSet<Id> = std::collections::HashSet::new();
    for song in &songs {
        for &a in &song.artists {
            if orch.get_artist(&a).is_some() {
                seen_artists.insert(a);
            }
        }
    }
    let totals = [
        pages::stage::isles::plural(songs.len(), "track"),
        pages::stage::isles::plural(albums.len(), "album"),
        pages::stage::isles::plural(orch.collection.artists.len(), "artist"),
        pages::stage::isles::minutes(total_duration),
    ]
    .join(" · ");
    Library {
        songs: songs.iter().map(|s| s.id).collect(),
        albums: albums.iter().map(|a| a.id).collect(),
        totals,
        artist_count: seen_artists.len(),
        orchestra: orch,
    }
}

/// `msg`, once `wait` has passed.
fn after(wait: Duration, msg: AppMsg) -> Command<AppMsg> {
    Command::perform_async(async move { std::thread::sleep(wait) }, move |()| msg)
}

/// How long a notice stays.
const NOTICE_FOR: Duration = Duration::from_secs(8);

/// How long lyrics moved by hand stay where they were left.
const READ_FOR: Duration = Duration::from_secs(3);

/// Whether what `msg` changes is all in signals, or not shown: the views that
/// read it follow, and the rest of the app need not be built again.
fn only_signals(msg: &AppMsg) -> bool {
    match msg {
        AppMsg::Player(_) | AppMsg::LyricsTick(_) | AppMsg::LyricsReturn => true,
        AppMsg::PlayerUi(msg) | AppMsg::Stage(StageMsg::Player(msg)) => {
            !matches!(msg, PlayerUiMsg::Expand | PlayerUiMsg::MiniHover(_))
        }
        AppMsg::Stage(msg) => matches!(
            msg,
            StageMsg::ToggleLike(_)
                | StageMsg::PlaySongs { .. }
                | StageMsg::LyricsWheel { .. }
                | StageMsg::LyricsFollow
                | StageMsg::LyricHeight(..)
        ),
        AppMsg::Platform(msg) => !matches!(
            msg,
            PlatformMessage::ColorSchemeChanged(_) | PlatformMessage::ButtonLayoutChanged(_)
        ),
        _ => false,
    }
}

fn update(state: &mut Supervisor, msg: AppMsg) -> Option<Command<AppMsg>> {
    let only_signals = only_signals(&msg);
    let command = handle(state, msg);
    let command = match sync_title(state) {
        Some(title) => Some(Command::batch(command.into_iter().chain([title]))),
        None => command,
    };
    if only_signals {
        return Some(command.unwrap_or_default().with_recompose_only());
    }
    command
}

fn sync_title(state: &mut Supervisor) -> Option<Command<AppMsg>> {
    let library = state.library.get_untracked();
    let song = state
        .player
        .song_id()
        .and_then(|id| library.orchestra.get_song(&id));

    let title = match song {
        Some(song) => {
            let artists: Vec<_> = song
                .artists
                .iter()
                .filter_map(|artist| library.orchestra.get_artist(artist))
                .map(|z| z.name.clone())
                .collect();
            let artists = artists.join(", ");
            if artists.is_empty() {
                song.title.clone()
            } else {
                format!("{artists} - {}", song.title)
            }
        }
        None => INITIAL_TITLE.into(),
    };

    if title == state.window_title {
        return None;
    }

    state.window_title = title.clone();
    Some(Command::set_title(title))
}

fn handle(state: &mut Supervisor, msg: AppMsg) -> Option<Command<AppMsg>> {
    match msg {
        AppMsg::Stage(StageMsg::Player(msg)) => return handle(state, AppMsg::PlayerUi(msg)),
        AppMsg::Stage(StageMsg::Pick(msg)) => {
            state.stage.update(StageMsg::CloseMenu);
            return handle(state, AppMsg::Stage(*msg));
        }
        AppMsg::Stage(StageMsg::EditTags(of)) => {
            let library = state.library.get();
            let request = EditRequest::new(of, &library.orchestra)?;
            return Some(Command::perform_async(
                async move { request.read() },
                |editor| AppMsg::Stage(StageMsg::OpenEditor(Box::new(editor))),
            ));
        }
        AppMsg::Stage(StageMsg::Trash(song)) => {
            let library = state.library.get();
            let song = library.orchestra.get_song(&song)?;
            let _ = state.mu_sx.send(MuCommand::Trash(song.file_path.clone()));
            return None;
        }
        AppMsg::Orchestra(OrchestraMsg::NotTrashed(file, why)) => {
            let name = file.file_name().unwrap_or_default().to_string_lossy();
            let text = format!("“{name}” could not be moved to the trash: {why}");
            state.stage.update(StageMsg::Notice(text));
            let hide = StageMsg::HideNotice(state.stage.notice.nth);
            return Some(after(NOTICE_FOR, AppMsg::Stage(hide)));
        }
        AppMsg::Stage(StageMsg::PickCover) => {
            let id = state.stage.editor.as_mut()?.pick()?;
            return Some(Command::perform_async(
                async { pick_cover() },
                move |cover| AppMsg::Stage(StageMsg::CoverPicked(id, cover)),
            ));
        }
        AppMsg::Stage(StageMsg::SaveTags) => {
            if let Some((files, edit)) = state.stage.editor.as_mut().and_then(|e| e.save()) {
                let _ = state.mu_sx.send(MuCommand::EditTags(files, Box::new(edit)));
            }
            return None;
        }
        AppMsg::Stage(StageMsg::ToggleLike(song)) => {
            state
                .listening
                .update(|l| Arc::make_mut(l).toggle_like(song));
            save_listening(&state.listening.get());
            return None;
        }
        AppMsg::Stage(StageMsg::Settings(msg)) => {
            change_settings(state, msg);
            return None;
        }
        AppMsg::Stage(StageMsg::PlaySongs {
            songs,
            start,
            shuffle,
        }) => {
            let ids = if shuffle {
                songs.to_vec()
            } else {
                songs.get(start..).unwrap_or_default().to_vec()
            };
            if ids.is_empty() {
                return None;
            }
            let _ = state.mp_sx.send(GlobalPlayerCmd::ClearQueue);
            let _ = state.mp_sx.send(GlobalPlayerCmd::EnqueueMany(ids));
            // Only turns shuffle on: playing from a track keeps the mode the
            // listener chose.
            if shuffle {
                let _ = state.mp_sx.send(GlobalPlayerCmd::SetShuffle(true));
            }
            let _ = state.mp_sx.send(GlobalPlayerCmd::Play);
            return None;
        }
        _ => {}
    }
    if let AppMsg::Stage(wheel @ StageMsg::LyricsWheel { .. }) = msg {
        state.stage.update(wheel);
        // One timer at a time: it waits again for as long as the wheel kept
        // turning.
        let timer = (!state.lyrics_return_pending).then(|| after(READ_FOR, AppMsg::LyricsReturn));
        state.lyrics_return_pending = true;
        return timer;
    }
    if let AppMsg::LyricsReturn = msg {
        let since = state
            .stage
            .lyric_turned_at
            .map_or(READ_FOR, |at| at.elapsed());
        if state.stage.reading_song.get().is_some() && since < READ_FOR {
            return Some(after(READ_FOR - since, AppMsg::LyricsReturn));
        }
        state.lyrics_return_pending = false;
        state.stage.update(StageMsg::LyricsFollow);
        return None;
    }
    if let AppMsg::PlayerUi(PlayerUiMsg::Seek(_)) = msg {
        // A seek, from a lyric line or the timeline, goes back to following.
        state.stage.lyric_reading.set(None);
    }
    if let AppMsg::LyricsTick(timer) = msg {
        return (timer == state.lyric_timer)
            .then(|| sync_lyrics(state, true))
            .flatten();
    }
    if let AppMsg::Player(_) | AppMsg::PlayerUi(PlayerUiMsg::Seek(_)) = msg {
        // A play, a pause or a jump moves the lyrics' timer; a report of what
        // was known only corrects the line.
        const DRIFT: Duration = Duration::from_millis(100);
        let was_playing = state.player.is_playing();
        let jumped = match &msg {
            AppMsg::Player(PlayerMsg::Tick(_)) => false,
            AppMsg::Player(PlayerMsg::State(new)) => new.elapsed.abs_diff(position(state)) >= DRIFT,
            _ => true,
        };
        apply(state, msg);
        state.reported_at = Instant::now();
        let replan = jumped || state.player.is_playing() != was_playing;
        return sync_lyrics(state, replan);
    }
    if let AppMsg::Orchestra(OrchestraMsg::TagsWritten(_)) = msg {
        apply(state, msg);
        // The lyrics can be among what was changed.
        state.lyrics_song = None;
        return sync_lyrics(state, false);
    }
    if let AppMsg::Escape = msg {
        if state.current_page == Page::Stage && state.stage.can_dismiss() {
            state.stage.update(StageMsg::Dismiss);
        }
        return None;
    }
    apply(state, msg);
    None
}

/// Where the track is now: its last reported position, plus the time since
/// while it plays.
fn position(state: &Supervisor) -> Duration {
    let since = if state.player.is_playing() {
        state.reported_at.elapsed()
    } else {
        Duration::ZERO
    };
    state.player.elapsed.get_untracked() + since
}

/// Loads the lyrics of a new track, sets the line being sung, and sets a
/// timer for the next one when the line changed or `replan` asks for it.
fn sync_lyrics(state: &mut Supervisor, replan: bool) -> Option<Command<AppMsg>> {
    let song = state.player.song_id();
    let mut replan = replan;
    if state.lyrics_song != song {
        state.lyrics_song = song;
        let library = state.library.get();
        let lyrics = song
            .and_then(|id| library.orchestra.get_song(&id))
            .and_then(Lyrics::load)
            .map(Arc::new);
        // Set again, the same ones would lose their place.
        if lyrics != state.lyrics.get() {
            state.lyrics.set(lyrics);
        }
        replan = true;
    }
    let Some(lyrics) = state.lyrics.get() else {
        state.lyric_line.set(None);
        return None;
    };
    let now = position(state);
    let line = lyrics.line_at(now);
    if line != state.lyric_line.get() {
        state.lyric_line.set(line);
        state.stage.lyric_line_moved();
        replan = true;
    }
    if !replan {
        return None;
    }
    // Words are lit from here to the next change on their own: moved at every
    // tick, they would start over each time.
    state.lyric_pos.set(now);
    if !state.player.is_playing() {
        return None;
    }
    let next = lyrics.next_change(now)?;
    state.lyric_timer += 1;
    let timer = state.lyric_timer;
    // A little late rather than early, so the word, dot or line has started.
    let wait = next.saturating_sub(now) + Duration::from_millis(10);
    Some(Command::perform_async(
        async move { std::thread::sleep(wait) },
        move |()| AppMsg::LyricsTick(timer),
    ))
}

fn apply(state: &mut Supervisor, msg: AppMsg) {
    match msg {
        AppMsg::Orchestra(omsg) => match omsg {
            OrchestraMsg::Ready(orch) => {
                let _ = state
                    .mp_sx
                    .send(GlobalPlayerCmd::SetOrchestra(orch.clone()));
                state.now_playing.set_library(&orch);

                state.landing.log = None;
                state.landing.is_indexing = true;

                state.scanning = None;
                let before = state.library.get_untracked();
                state.stage.follow_albums(&before.orchestra, &orch);
                state
                    .library
                    .set_unconditional(Arc::new(list_library(orch)));
                state.current_page = Page::Stage;
            }
            OrchestraMsg::NeedIndexing => {
                state.landing.is_indexing = false;
            }
            OrchestraMsg::IndexingStarted => {
                state.landing.is_indexing = true;
                state.landing.error = None;
            }
            OrchestraMsg::Indexing(file_path) => {
                if state.scanning.is_some() {
                    state.scanning = file_path
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned());
                }
                state.landing.log = Some(format!("+ {}", file_path.as_os_str().to_string_lossy()))
            }
            // From the settings, on the stage: the folder joins the library.
            OrchestraMsg::FolderPicked(folder) if state.current_page == Page::Stage => {
                let mut dirs = state.config.music_dirs.clone();
                dirs.push(folder);
                set_music_dirs(state, dirs);
            }
            // It is told of by `handle`, which can time it.
            OrchestraMsg::NotTrashed(..) => {}
            OrchestraMsg::TagsWritten(failed) => {
                state.stage.update(StageMsg::TagsSaved(failed));
            }
            OrchestraMsg::FolderPicked(folder) => {
                if !state.landing.music_dirs.contains(&folder) {
                    state.landing.music_dirs.push(folder);
                }
                state.landing.error = None;
            }
        },
        AppMsg::Landing(lmsg) => match lmsg {
            LandingMsg::StartIndexing => {
                let dirs = &state.landing.music_dirs;
                if dirs.is_empty() {
                    state.landing.error = Some("Add at least one folder to index".into());
                } else if let Some(missing) = dirs.iter().find(|d| !d.is_dir()) {
                    state.landing.error =
                        Some(format!("Folder not found: {}", missing.to_string_lossy()));
                } else {
                    state.landing.is_indexing = true;
                    state.landing.error = None;
                    let _ = state.mu_sx.send(MuCommand::SetMusicDirs(dirs.clone()));
                }
            }
            LandingMsg::RemoveFolder(index) => {
                if index < state.landing.music_dirs.len() {
                    state.landing.music_dirs.remove(index);
                }
                // Rows below shifted up; the next hover event sets it again.
                state.landing.hovered_folder = None;
                state.landing.error = None;
            }
            LandingMsg::HoverFolder(index) => {
                state.landing.hovered_folder = Some(index);
            }
            LandingMsg::HoverFolderQuit(index) => {
                // Moving between rows may deliver the new row's HoverIn
                // first: only clear if this row is still the hovered one.
                if state.landing.hovered_folder == Some(index) {
                    state.landing.hovered_folder = None;
                }
            }
            LandingMsg::PickFolder => {
                let _ = state.mu_sx.send(MuCommand::PickFolder);
            }
        },
        AppMsg::Player(player_msg) => match player_msg {
            PlayerMsg::Tick(duration) => {
                state.now_playing.tick(duration);
                state.progress = duration;
                state.player.elapsed.set(duration);
                hear(state);
            }
            PlayerMsg::State(snapshot) => {
                let library = state.library.get_untracked();
                state.now_playing.set_state(&snapshot, &library.orchestra);

                state.progress = snapshot.elapsed;
                state.player.elapsed.set(snapshot.elapsed);
                state.player.volume.set(snapshot.volume);
                state.player.snapshot.set(Some(snapshot));
                hear(state);
            }
        },
        // Handled in `update`.
        AppMsg::SystemTheme(theme) => {
            state.system_theme = theme;
            state.theme = theme_in_effect(&state.config, theme);
        }
        AppMsg::Escape | AppMsg::LyricsTick(_) | AppMsg::LyricsReturn => {}
        AppMsg::Stage(msg) => {
            state.stage.update(msg);
            state.stage.persist();
        }
        AppMsg::PlayerUi(msg) => {
            let send = |cmd| {
                let _ = state.mp_sx.send(cmd);
            };
            match msg {
                // The pill brings the Now playing isle back, grown.
                PlayerUiMsg::Expand => {
                    state.player.mini_hover = false;
                    state.stage.update(StageMsg::Summon(IsleKind::NowPlaying));
                }
                PlayerUiMsg::TogglePlay => send(GlobalPlayerCmd::TogglePlayPause),
                PlayerUiMsg::Next => send(GlobalPlayerCmd::Next),
                PlayerUiMsg::Previous => send(GlobalPlayerCmd::Previous),
                PlayerUiMsg::Scrub(secs) => {
                    state
                        .player
                        .scrub
                        .set(Some(Duration::from_secs_f32(secs.max(0.0))));
                }
                PlayerUiMsg::Seek(secs) => {
                    let position = Duration::from_secs_f32(secs.max(0.0));
                    send(GlobalPlayerCmd::Seek(position));
                    // Move the timeline now rather than on the next tick.
                    state.player.elapsed.set(position);
                    state.player.scrub.set(None);
                }
                PlayerUiMsg::MiniHover(hovered) => state.player.mini_hover = hovered,
                PlayerUiMsg::SetVolume(volume) => {
                    send(GlobalPlayerCmd::SetVolume(volume));
                    state.player.volume.set(volume);
                }
                PlayerUiMsg::PlayQueued(queue_id, kind) => {
                    send(GlobalPlayerCmd::PlayQueued { queue_id, kind })
                }
                PlayerUiMsg::MoveToNext(queue_id, kind) => {
                    send(GlobalPlayerCmd::MoveToNext { queue_id, kind })
                }
                PlayerUiMsg::Dequeue(queue_id, kind) => {
                    send(GlobalPlayerCmd::Dequeue { queue_id, kind })
                }
                PlayerUiMsg::PlayNext(songs) => send(GlobalPlayerCmd::EnqueueNext(songs)),
                PlayerUiMsg::Enqueue(songs) => send(GlobalPlayerCmd::EnqueueMany(songs)),
                PlayerUiMsg::ClearUpNext => send(GlobalPlayerCmd::ClearUpNext),
                // Shown now rather than once the player has answered.
                PlayerUiMsg::ToggleShuffle => state.player.snapshot.update(|snapshot| {
                    if let Some(snapshot) = snapshot {
                        snapshot.is_shuffled = !snapshot.is_shuffled;
                        send(GlobalPlayerCmd::SetShuffle(snapshot.is_shuffled));
                    }
                }),
                PlayerUiMsg::CycleLoop => state.player.snapshot.update(|snapshot| {
                    if let Some(snapshot) = snapshot {
                        snapshot.loop_mode = snapshot.loop_mode.cycle();
                        send(GlobalPlayerCmd::SetLoopMode(snapshot.loop_mode));
                    }
                }),
            }
        }
        AppMsg::Platform(platform_message) => {
            let send = |cmd| {
                let _ = state.mp_sx.send(cmd);
            };

            match platform_message {
                PlatformMessage::Media(event) => match event {
                    media::Event::Play => send(GlobalPlayerCmd::Play),
                    media::Event::Pause => send(GlobalPlayerCmd::Pause),
                    media::Event::PlayPause => send(GlobalPlayerCmd::TogglePlayPause),
                    media::Event::Next => send(GlobalPlayerCmd::Next),
                    media::Event::Previous => send(GlobalPlayerCmd::Previous),
                    media::Event::Seek(position) => send(GlobalPlayerCmd::Seek(position)),
                    media::Event::SetVolume(volume) => {
                        send(GlobalPlayerCmd::SetVolume(volume));
                        state.player.volume.set(volume);
                    }
                    media::Event::SetShuffle(shuffle) => send(GlobalPlayerCmd::SetShuffle(shuffle)),
                    media::Event::SetRepeat(repeat) => {
                        send(GlobalPlayerCmd::SetLoopMode(repeat.into()))
                    }
                    // Not offered: see `NowPlaying`.
                    media::Event::Stop
                    | media::Event::SetRate(_)
                    | media::Event::Raise
                    | media::Event::Quit => {}
                },
                PlatformMessage::ColorSchemeChanged(color_scheme) => {
                    let theme = match color_scheme {
                        platform::ColorScheme::Dark => Theme::Dark,
                        platform::ColorScheme::Light | platform::ColorScheme::NoPreference => {
                            Theme::Light
                        }
                    };

                    state.system_theme = theme;
                    state.theme = theme_in_effect(&state.config, theme);
                }
                PlatformMessage::ButtonLayoutChanged(hl) => {
                    state.stage.os_header_layout = hl;
                }
                PlatformMessage::OutputDeviceChanged(device) => {
                    state.output_device = Some(device);
                }
                PlatformMessage::OutputDisconnected => {
                    let _ = state.mp_sx.send(GlobalPlayerCmd::Pause);
                }
            }
        }
    }
}

fn app(state: &Supervisor) -> impl View<Supervisor, Message = AppMsg> + use<> {
    // The player layer is stacked above the pages; it lets the pointer
    // through except over the player itself.
    // On the stage, the Now playing isle stands for the mini player.
    let mini_shown =
        state.current_page != Page::Stage || !state.stage.on_stage(IsleKind::NowPlaying);
    let (player, library, theme) = (state.player.clone(), state.library.clone(), state.theme);
    let player =
        scope(move || pages::player::render(&player, &library.get().orchestra, theme, mini_shown))
            .adapt(Supervisor::player, AppMsg::PlayerUi);

    let content = container((pages(state), player))
        .style(
            Style::new()
                .width(Size::percent(1.))
                .height(Size::percent(1.)),
        )
        // The one Escape handler: pages and the player each had their own,
        // and one press reached both.
        .on_global_key_down(|_, k| k.is_escape().then_some(AppMsg::Escape))
        .on_theme_changed(|_, theme| {
            Some(AppMsg::SystemTheme(match theme {
                mtk::winit::window::Theme::Dark => Theme::Dark,
                mtk::winit::window::Theme::Light => Theme::Light,
            }))
        });

    // The window draws its own frame: rounded, with a hairline edge, and
    // resizable from every side. The stage's top bar is its title bar.
    csd_frame(content)
        .corner_radius(12.)
        .border(1., state.theme.slot_edge())
        .bg_color(state.theme.stage())
}

fn pages(state: &Supervisor) -> impl View<Supervisor, Message = AppMsg> + use<> {
    router(state.current_page, render_page(state))
        .transition_spec(|_, _| PageTransition::fade().duration_ms(220.0))
}

fn render_page(state: &Supervisor) -> impl View<Supervisor, Message = AppMsg> + use<> {
    // Each page is boxed: inline, their view types are so large that a debug
    // build overflows the main thread's stack moving them around.
    switch! {
        match state.current_page {
            Page::Stage => pages::stage::render(
                &state.stage,
                &StageData {
                    player: state.player.clone(),
                    library: state.library.clone(),
                    listening: state.listening.clone(),
                    lyrics: state.lyrics.clone(),
                    lyric_line: state.lyric_line.clone(),
                    lyric_pos: state.lyric_pos.clone(),
                },
                &state.config,
                state.scanning.as_deref(),
                state.theme,
            )
            .adapt(Supervisor::stage, AppMsg::Stage).boxed(),

            // No title bar there: the whole page moves the window.
            _ => pages::landing::render(&state.landing, state.theme)
                .adapt(Supervisor::landing, AppMsg::Landing)
                .os_draggable()
                .boxed(),
        }
    }
}

fn main() {
    let _ = env_logger::try_init();

    let (width, height) = (1200, 780);

    let mu = Mu::new();
    // Before any window: it goes on the taskbar as this app.
    platform::APP.register();
    let (media_session, media_events) = media::session(platform::APP);
    let (music_player, mp_sx) = MusicPlayer::new();
    let mu_sx = mu.sender();

    let config = Config::load();
    let orchestra_mgr = Supervisor {
        mu_sx,
        mp_sx,
        now_playing: NowPlaying::new(media_session),
        window_title: INITIAL_TITLE.to_string(),
        progress: Duration::from_secs(0),
        progress_raw: Arc::new(AtomicU64::new(0)),
        current_page: Page::Landing,
        landing: LandingState::default(),
        library: signal(Arc::new(list_library(Arc::new(Orchestra::new())))),
        player: PlayerState::default(),
        stage: StageState::default(),
        lyrics: Signal::default(),
        lyrics_song: None,
        lyric_line: Signal::default(),
        lyric_pos: Signal::default(),
        lyric_timer: 0,
        reported_at: Instant::now(),
        theme: theme_in_effect(&config, Theme::Dark),
        system_theme: Theme::Dark,
        config: config.clone(),
        scanning: None,
        listening: signal(Arc::new(Listening::load())),
        lyrics_return_pending: false,
        heard: None,
        output_device: None,
    };

    orchestra_mgr
        .player
        .accent_fixed
        .set(!config.accent_from_cover);

    let progress_ref = orchestra_mgr.progress_raw.clone();
    let _ = orchestra_mgr
        .mp_sx
        .send(GlobalPlayerCmd::SetTuning432(config.tuning_432));
    let _ = orchestra_mgr
        .mp_sx
        .send(GlobalPlayerCmd::SetLevelLoudness(config.level_loudness));

    let mut window = Window::with(orchestra_mgr, update, app);
    window = fonts::Font::Iosevka.load(window);
    window = fonts::Font::InterVariable.load(window);
    window = fonts::Font::NotoSansCJK.load(window);

    platform::spawn(window.handle());
    let handle = window.handle();
    media_events.listen(move |event| {
        let _ = handle.send(PlatformMessage::Media(event).into());
    });
    mu.spawn(window.handle());
    music_player.spawn(window.handle(), progress_ref);

    #[cfg(feature = "debug")]
    window.enable_terminal_debugger();

    window.present_with(
        WindowAttributes::default()
            .with_title(INITIAL_TITLE)
            .with_size((width, height).into())
            .with_app_id("orchestre")
            .with_min_size(Some((970, 630).into()))
            .with_resizable(true)
            .with_csd(true),
    );
}
