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

use mtk::{
    Lens, PageTransition, Size, Style, ViewStyleExt,
    command::Command,
    switch,
    ui::{
        BoxedViewExt, OsDraggableExt, View, ViewAdaptExt, ViewEventExt, router,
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
        stage::{IsleKind, StageMsg, StageState, isles::StageData, settings::SettingsMsg},
    },
    platform::{AudioOutput, Platform, PlatformCommand, PlatformMessage, init_platform},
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

#[derive(Lens)]
pub struct Supervisor {
    current_page: Page,
    pub platform_sx: Sender<platform::PlatformCommand>,
    pub mu_sx: Sender<MuCommand>,
    pub mp_sx: Sender<GlobalPlayerCmd>,
    pub progress: Duration,
    pub progress_raw: Arc<AtomicU64>,
    pub landing: LandingState,
    /// Every song, newest first, and every album, by name: the order the
    /// stage's lenses start from.
    pub songs: Arc<Vec<Id>>,
    pub albums: Arc<Vec<Id>>,
    pub library_rev: u64,
    pub library_totals: String,
    pub artist_count: usize,
    pub player: PlayerState,
    pub stage: StageState,
    /// The current track's lyrics, loaded when it starts, and the track
    /// they were looked for: it may have none.
    pub lyrics: Option<Arc<Lyrics>>,
    pub lyrics_song: Option<Id>,
    /// The lyric line being sung, and the playback position it was synced at.
    pub lyric_line: Option<usize>,
    pub lyric_pos: Duration,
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
    pub orchestra: Option<Arc<Orchestra>>,
    /// `orchestre.conf` as last read or written by the app.
    pub config: Config,
    /// While the folders are read again from the settings: the file being
    /// read.
    pub scanning: Option<String>,
    /// Plays and likes, saved in the data directory.
    pub listening: Arc<Listening>,
    pub listening_rev: u64,
    /// A timer is on its way to bring lyrics read by hand back.
    pub lyrics_return_pending: bool,
    /// How much of the current track was heard, toward a play.
    pub heard: Option<Heard>,
    /// Platform specific audio output device
    pub output_device: Option<AudioOutput>,
}

/// Takes the player's latest position toward a play of the current track,
/// and saves the count when it becomes one.
fn hear(state: &mut Supervisor) {
    let (Some(song), Some(orch)) = (state.player.song_id(), state.orchestra.as_ref()) else {
        return;
    };
    let length = orch.get_song(&song).map_or(Duration::ZERO, |s| s.duration);
    let playing = state.player.is_playing();
    if let Some(played) = Heard::hear(
        &mut state.heard,
        song,
        state.player.elapsed.get_untracked(),
        playing,
        length,
    ) {
        Arc::make_mut(&mut state.listening).count_play(played);
        state.listening_rev += 1;
        save_listening(&state.listening);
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
            state.player.accent_fixed = !on;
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
fn list_library(state: &mut Supervisor) {
    let Some(orch) = state.orchestra.as_ref() else {
        return;
    };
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
    state.artist_count = seen_artists.len();
    state.library_totals = [
        pages::stage::isles::plural(songs.len(), "track"),
        pages::stage::isles::plural(albums.len(), "album"),
        pages::stage::isles::plural(orch.collection.artists.len(), "artist"),
        pages::stage::isles::minutes(total_duration),
    ]
    .join(" · ");
    state.songs = Arc::new(songs.iter().map(|s| s.id).collect());
    state.albums = Arc::new(albums.iter().map(|a| a.id).collect());
    state.library_rev += 1;
}

/// `msg`, once `wait` has passed.
fn after(wait: Duration, msg: AppMsg) -> Command<AppMsg> {
    Command::perform_async(async move { std::thread::sleep(wait) }, move |()| msg)
}

/// How long lyrics moved by hand stay where they were left.
const READ_FOR: Duration = Duration::from_secs(3);

fn update(state: &mut Supervisor, msg: AppMsg) -> Option<Command<AppMsg>> {
    match msg {
        AppMsg::Stage(StageMsg::Player(msg)) => return update(state, AppMsg::PlayerUi(msg)),
        AppMsg::Stage(StageMsg::ToggleLike(song)) => {
            Arc::make_mut(&mut state.listening).toggle_like(song);
            state.listening_rev += 1;
            save_listening(&state.listening);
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
        let before = state.stage.reading_song();
        state.stage.update(wheel);
        // One timer at a time: it waits again for as long as the wheel kept
        // turning.
        let timer = (!state.lyrics_return_pending).then(|| after(READ_FOR, AppMsg::LyricsReturn));
        state.lyrics_return_pending = true;
        // Starting to read changes how the lines look; going on only moves
        // them, which their column follows.
        if state.stage.reading_song() == before {
            return Some(timer.unwrap_or_default().with_recompose_only());
        }
        return timer;
    }
    if let AppMsg::LyricsReturn = msg {
        let since = state
            .stage
            .lyric_turned_at
            .map_or(READ_FOR, |at| at.elapsed());
        if state.stage.reading_song().is_some() && since < READ_FOR {
            return Some(after(READ_FOR - since, AppMsg::LyricsReturn).with_recompose_only());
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
        // A new state (play, pause, seek, another track) moves the
        // lyrics' timer; a tick, or a state that only answers a volume
        // change, just corrects the line.
        let tick = match &msg {
            AppMsg::Player(PlayerMsg::Tick(_)) => true,
            AppMsg::Player(PlayerMsg::State(new)) => state.player.is_echo(new, position(state)),
            _ => false,
        };
        let before = shown_by_tick(state);
        apply(state, msg);
        state.reported_at = Instant::now();
        let next_line = sync_lyrics(state, !tick);
        // Most ticks only move the position, which its scopes follow.
        if tick && shown_by_tick(state) == before {
            return Some(next_line.unwrap_or_default().with_recompose_only());
        }
        return next_line;
    }
    // Only signals change.
    if let AppMsg::PlayerUi(PlayerUiMsg::Scrub(_) | PlayerUiMsg::SetVolume(_))
    | AppMsg::Platform(PlatformMessage::SetVolume(_)) = msg
    {
        apply(state, msg);
        return Some(Command::recompose_only());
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

/// What a tick can change besides the position: the views read these from the
/// state, so a change needs them all rebuilt.
fn shown_by_tick(state: &Supervisor) -> (u64, Option<Id>, Option<usize>) {
    (state.listening_rev, state.lyrics_song, state.lyric_line)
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
        state.lyrics = song
            .and_then(|id| state.orchestra.as_ref()?.get_song(&id))
            .and_then(Lyrics::load)
            .map(Arc::new);
        replan = true;
    }
    let Some(lyrics) = state.lyrics.clone() else {
        state.lyric_line = None;
        return None;
    };
    let now = position(state);
    state.lyric_pos = now;
    let line = lyrics.line_at(now);
    if line != state.lyric_line {
        state.lyric_line = line;
        state.stage.lyric_line_moved();
        replan = true;
    }
    if !replan || !state.player.is_playing() {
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
                let _ = state
                    .platform_sx
                    .send(PlatformCommand::LibraryUpdate(orch.clone()));

                state.landing.log = None;
                state.landing.is_indexing = true;

                state.orchestra = Some(orch.clone());
                state.scanning = None;
                list_library(state);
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
                let _ = state.platform_sx.send(PlatformCommand::Tick(duration));
                state.progress = duration;
                state.player.elapsed.set(duration);
                hear(state);
            }
            PlayerMsg::State(mut snapshot) => {
                let _ = state
                    .platform_sx
                    .send(PlatformCommand::State(snapshot.clone()));

                state.progress = snapshot.elapsed;
                state.player.elapsed.set(snapshot.elapsed);
                state.player.volume.set(snapshot.volume);
                // The player lists the queue anew each time: the same list
                // stays the same `Arc`, which the Queue isle's key compares.
                if let Some(old) = &state.player.snapshot
                    && old.up_next == snapshot.up_next
                {
                    snapshot.up_next = old.up_next.clone();
                }
                state.player.snapshot = Some(snapshot);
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
                PlayerUiMsg::ToggleShuffle => {
                    if let Some(snapshot) = state.player.snapshot.as_mut() {
                        snapshot.is_shuffled = !snapshot.is_shuffled;
                        send(GlobalPlayerCmd::SetShuffle(snapshot.is_shuffled));
                    }
                }
                PlayerUiMsg::CycleLoop => {
                    if let Some(snapshot) = state.player.snapshot.as_mut() {
                        snapshot.loop_mode = snapshot.loop_mode.cycle();
                        send(GlobalPlayerCmd::SetLoopMode(snapshot.loop_mode));
                    }
                }
            }
        }
        AppMsg::Platform(platform_message) => {
            let send = |cmd| {
                let _ = state.mp_sx.send(cmd);
            };

            match platform_message {
                PlatformMessage::Play => send(GlobalPlayerCmd::Play),
                PlatformMessage::Pause => send(GlobalPlayerCmd::Pause),
                PlatformMessage::PlayPause => send(GlobalPlayerCmd::TogglePlayPause),
                PlatformMessage::Next => send(GlobalPlayerCmd::Next),
                PlatformMessage::Previous => send(GlobalPlayerCmd::Previous),
                PlatformMessage::Seek(position) => send(GlobalPlayerCmd::Seek(position)),
                PlatformMessage::SetVolume(volume) => {
                    send(GlobalPlayerCmd::SetVolume(volume));
                    state.player.volume.set(volume);
                }
                PlatformMessage::Shuffle(shuffle_enabled) => {
                    send(GlobalPlayerCmd::SetShuffle(shuffle_enabled))
                }
                PlatformMessage::SetLoopMode(mode) => send(GlobalPlayerCmd::SetLoopMode(mode)),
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
    let player = state.orchestra.as_ref().map(|orch| {
        // On the stage, the Now playing isle stands for the mini player.
        let mini_shown =
            state.current_page != Page::Stage || !state.stage.on_stage(IsleKind::NowPlaying);
        pages::player::render(&state.player, orch, state.theme, mini_shown)
            .adapt(Supervisor::player, AppMsg::PlayerUi)
    });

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
    // The stage needs a library; without one, show the landing.
    // Each page is boxed: inline, their view types are so large that a debug
    // build overflows the main thread's stack moving them around.
    switch! {
        match (state.current_page, state.orchestra.as_ref()) {
            (Page::Stage, Some(orch)) => pages::stage::render(
                &state.stage,
                &StageData {
                    orchestra: orch,
                    player: &state.player,
                    lyrics: state.lyrics.as_ref(),
                    lyric_line: state.lyric_line,
                    lyric_pos: state.lyric_pos,
                    songs: state.songs.clone(),
                    albums: state.albums.clone(),
                    library_rev: state.library_rev,
                    library_totals: &state.library_totals,
                    artist_count: state.artist_count,
                    config: &state.config,
                    listening: &state.listening,
                    listening_rev: state.listening_rev,
                    scanning: state.scanning.as_deref(),
                },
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
    let platform = init_platform();
    let (music_player, mp_sx) = MusicPlayer::new();
    let mu_sx = mu.sender();
    let platform_sx = platform.sender();

    let config = Config::load();
    let orchestra_mgr = Supervisor {
        mu_sx,
        mp_sx,
        platform_sx,
        progress: Duration::from_secs(0),
        progress_raw: Arc::new(AtomicU64::new(0)),
        current_page: Page::Landing,
        landing: LandingState::default(),
        songs: Arc::default(),
        albums: Arc::default(),
        library_rev: 0,
        library_totals: String::new(),
        artist_count: 0,
        player: PlayerState {
            accent_fixed: !config.accent_from_cover,
            ..PlayerState::default()
        },
        stage: StageState::default(),
        lyrics: None,
        lyrics_song: None,
        lyric_line: None,
        lyric_pos: Duration::ZERO,
        lyric_timer: 0,
        reported_at: Instant::now(),
        theme: theme_in_effect(&config, Theme::Dark),
        system_theme: Theme::Dark,
        orchestra: None,
        config: config.clone(),
        scanning: None,
        listening: Arc::new(Listening::load()),
        listening_rev: 0,
        lyrics_return_pending: false,
        heard: None,
        output_device: None,
    };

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

    platform.spawn(window.handle());
    mu.spawn(window.handle());
    music_player.spawn(window.handle(), progress_ref);

    #[cfg(feature = "debug")]
    window.enable_terminal_debugger();

    window.present_with(
        WindowAttributes::default()
            .with_title("Orchestre")
            .with_size((width, height).into())
            .with_app_id("orchestre")
            .with_min_size(Some((970, 630).into()))
            .with_resizable(true)
            .with_csd(true),
    );
}
