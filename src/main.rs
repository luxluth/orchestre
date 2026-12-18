use std::{
    collections::HashSet,
    sync::{Arc, atomic::AtomicU64, mpsc::Sender},
    time::{Duration, Instant},
};

mod fonts;
mod icons;
mod orchestra;
mod pages;
mod widgets;

use mtk::{
    Lens, Motion, PageTransition, Size, Style, ViewStyleExt,
    command::Command,
    switch,
    ui::{BoxedViewExt, View, ViewAdaptExt, ViewEventExt, router, widgets::container},
    windowing::{Window, WindowAttributes},
};

use crate::{
    orchestra::{
        Orchestra,
        audio::{GlobalPlayerCmd, MusicPlayer, PlayerMsg},
        config::Config,
        lyrics::Lyrics,
        mu_thread::{Mu, MuCommand, OrchestraMsg},
        track::{Album, Id, IdKey, Song},
    },
    pages::{
        Theme,
        album::{AlbumMsg, AlbumState},
        landing::{LandingMsg, LandingState},
        library::{FilterTag, LibraryMsg, LibraryState, Order, SortMetric},
        player::{PlayerState, PlayerUiMsg},
        stage::{IsleKind, StageMsg, StageState, isles::StageData},
    },
};

#[derive(Clone)]
pub enum AppMsg {
    Orchestra(OrchestraMsg),
    Landing(LandingMsg),
    Library(LibraryMsg),
    AlbumPage(AlbumMsg),
    Player(PlayerMsg),
    PlayerUi(PlayerUiMsg),
    Stage(StageMsg),
    /// The next lyric line is due: from the timer with this number.
    LyricsTick(u64),
    /// Escape, from anywhere: closes the innermost thing open.
    Escape,
}

impl From<OrchestraMsg> for AppMsg {
    fn from(msg: OrchestraMsg) -> Self {
        AppMsg::Orchestra(msg)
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
    Library,
    Album,
    Stage,
}

#[derive(Lens)]
pub struct Supervisor {
    current_page: Page,
    pub mu_sx: Sender<MuCommand>,
    pub mp_sx: Sender<GlobalPlayerCmd>,
    pub progress: Duration,
    pub progress_raw: Arc<AtomicU64>,
    pub landing: LandingState,
    pub library: LibraryState,
    pub album_page: AlbumState,
    pub player: PlayerState,
    pub stage: StageState,
    /// The current track's lyrics, loaded when it starts, and the track
    /// they were looked for: it may have none.
    pub lyrics: Option<Arc<Lyrics>>,
    pub lyrics_song: Option<Id>,
    /// The lyric line being sung.
    pub lyric_line: Option<usize>,
    /// Number of the last timer set for the next lyric line; an older one
    /// that fires does nothing.
    pub lyric_timer: u64,
    /// When `player.elapsed` was last reported, to tell the position
    /// between the player's reports (every 500 ms).
    pub reported_at: Instant,
    pub theme: Theme,
    pub orchestra: Option<Arc<Orchestra>>,
}

fn sort_albums(state: &mut Supervisor) {
    let Some(orch) = state.orchestra.as_ref() else {
        return;
    };
    let filter = state.library.active_filter;

    let mut albums: Vec<&Album> = orch.collection.albums.values().collect();
    albums.sort_by(|a, b| {
        let ordering = match filter.metric {
            SortMetric::ByDate => a.date.cmp(&b.date),
            SortMetric::ByTitle => a
                .name
                .chars()
                .map(|c| c.to_ascii_lowercase())
                .cmp(b.name.chars().map(|c| c.to_ascii_lowercase())),
        };

        match filter.order {
            Order::Asc => ordering,
            Order::Desc => ordering.reverse(),
        }
    });

    state.library.sorted_albums = Arc::new(albums.iter().map(|a| a.id).collect::<Vec<Id>>());
}

fn sort_songs(state: &mut Supervisor) {
    let Some(orch) = state.orchestra.as_ref() else {
        return;
    };
    let filter = state.library.active_filter;

    let mut songs: Vec<&Song> = orch.collection.songs.values().collect();
    songs.sort_by(|a, b| {
        let ordering = match filter.metric {
            SortMetric::ByDate => a
                .created_at
                .cmp(&b.created_at)
                .then_with(|| a.title.cmp(&b.title)),
            SortMetric::ByTitle => a
                .title
                .chars()
                .map(|c| c.to_ascii_lowercase())
                .cmp(b.title.chars().map(|c| c.to_ascii_lowercase())),
        };

        match filter.order {
            Order::Asc => ordering,
            Order::Desc => ordering.reverse(),
        }
    });

    state.library.sorted_songs = Arc::new(songs.iter().map(|s| s.id).collect::<Vec<Id>>());
}

/// How long the cursor must rest on an album before the side panel shows
/// it. Rows crossed on the way to the panel never get there.
const HOVER_DELAY: Duration = Duration::from_millis(120);

fn update(state: &mut Supervisor, msg: AppMsg) -> Option<Command<AppMsg>> {
    match msg {
        AppMsg::Stage(StageMsg::Player(msg)) => return update(state, AppMsg::PlayerUi(msg)),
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
    if let AppMsg::LyricsTick(timer) = msg {
        return (timer == state.lyric_timer)
            .then(|| sync_lyrics(state, true))
            .flatten();
    }
    if let AppMsg::Player(_) | AppMsg::PlayerUi(PlayerUiMsg::Seek(_)) = msg {
        // A new state (play, pause, seek, another track) moves the
        // lyrics' timer; a tick only corrects the line.
        let replan = !matches!(msg, AppMsg::Player(PlayerMsg::Tick(_)));
        apply(state, msg);
        state.reported_at = Instant::now();
        return sync_lyrics(state, replan);
    }
    if let AppMsg::Escape = msg {
        if state.player.expanded {
            return update(state, AppMsg::PlayerUi(PlayerUiMsg::Collapse));
        }
        match state.current_page {
            Page::Stage if state.stage.can_dismiss() => state.stage.update(StageMsg::Dismiss),
            Page::Album => state.current_page = Page::Library,
            Page::Library if !state.library.search.is_empty() => {
                state.library.search.clear();
                run_search(state);
            }
            Page::Landing | Page::Library | Page::Stage => {}
        }
        return None;
    }
    if let AppMsg::Library(LibraryMsg::HoverAlbum(id)) = msg {
        if state.library.hovered_album == Some(id) {
            state.library.pending_album = None;
            return None;
        }
        state.library.pending_album = Some(id);
        return Some(Command::perform_async(
            async { std::thread::sleep(HOVER_DELAY) },
            move |()| AppMsg::Library(LibraryMsg::SettleAlbumHover(id)),
        ));
    }
    if let AppMsg::PlayerUi(PlayerUiMsg::Collapse) = msg {
        if !state.player.expanded || state.player.closing {
            return None;
        }
        state.player.closing = true;
        return Some(Command::perform_async(
            async { std::thread::sleep(pages::player::CLOSE_FADE) },
            |()| AppMsg::PlayerUi(PlayerUiMsg::Collapsed),
        ));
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
    state.player.elapsed + since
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
    let line = lyrics.line_at(now);
    if line != state.lyric_line {
        state.lyric_line = line;
        replan = true;
    }
    if !replan || !state.player.is_playing() {
        return None;
    }
    let next = lyrics.next_change(now)?;
    state.lyric_timer += 1;
    let timer = state.lyric_timer;
    // A little late rather than early, so the line has started.
    let wait = next - now + Duration::from_millis(15);
    Some(Command::perform_async(
        async move { std::thread::sleep(wait) },
        move |()| AppMsg::LyricsTick(timer),
    ))
}

/// Fills the library's search results from its query, best match first:
/// a song for its title, its album or its artist; an album for its name, an
/// artist on it, or one of its song titles. Artists' songs and albums follow
/// the current sort.
fn run_search(state: &mut Supervisor) {
    let Some(orch) = state.orchestra.as_ref() else {
        return;
    };
    let library = &mut state.library;
    let query = library.search.trim();
    if query.is_empty() {
        library.found_songs = None;
        library.found_albums = None;
        return;
    }

    let mut songs = Vec::new();
    let mut albums = Vec::new();
    let mut seen_songs = HashSet::new();
    let mut seen_albums = HashSet::new();
    let mut add_song = |id: Id| {
        if seen_songs.insert(id) {
            songs.push(id);
        }
    };
    let mut add_album = |id: Id| {
        if seen_albums.insert(id) {
            albums.push(id);
        }
    };

    for (keys, _) in orch.search_index().search(query, 50) {
        for key in keys {
            match *key {
                IdKey::SongTitle(id) => {
                    add_song(id);
                    if let Some(album) = orch.get_song(&id).and_then(|s| s.album) {
                        add_album(album);
                    }
                }
                IdKey::AlbumName(id) => {
                    add_album(id);
                    if let Some(album) = orch.get_album(&id) {
                        album.songs.iter().copied().for_each(&mut add_song);
                    }
                }
                IdKey::ArtistName(id) => {
                    for song_id in library.sorted_songs.iter().copied() {
                        let Some(song) = orch.get_song(&song_id) else {
                            continue;
                        };
                        if song.artists.contains(&id) {
                            add_song(song_id);
                        }
                    }
                    for album_id in library.sorted_albums.iter().copied() {
                        let Some(album) = orch.get_album(&album_id) else {
                            continue;
                        };
                        let by_artist = album.artist == Some(id)
                            || album
                                .songs
                                .iter()
                                .any(|s| orch.get_song(s).is_some_and(|s| s.artists.contains(&id)));
                        if by_artist {
                            add_album(album_id);
                        }
                    }
                }
                IdKey::Unknown => {}
            }
        }
    }

    library.found_songs = Some(Arc::new(songs));
    library.found_albums = Some(Arc::new(albums));
}

/// Replaces the playback queue with `ids` and starts playback.
fn play_queue(mp_sx: &Sender<GlobalPlayerCmd>, ids: Vec<Id>) {
    if ids.is_empty() {
        return;
    }
    let _ = mp_sx.send(GlobalPlayerCmd::ClearQueue);
    let _ = mp_sx.send(GlobalPlayerCmd::EnqueueMany(ids));
    let _ = mp_sx.send(GlobalPlayerCmd::Play);
}

fn apply(state: &mut Supervisor, msg: AppMsg) {
    match msg {
        AppMsg::Orchestra(omsg) => match omsg {
            OrchestraMsg::Ready(orch) => {
                let _ = state
                    .mp_sx
                    .send(GlobalPlayerCmd::SetOrchestra(orch.clone()));
                state.landing.log = None;
                state.landing.is_indexing = true;
                state.orchestra = Some(orch.clone());
                sort_songs(state);
                sort_albums(state);
                run_search(state);

                // `Ready` also arrives when the library changes under a
                // running UI (startup rescan): drop ids that no longer exist
                // and only leave the current page if it has to.
                let library = &mut state.library;
                if library
                    .hovered_song
                    .is_some_and(|id| orch.get_song(&id).is_none())
                {
                    library.hovered_song = None;
                }
                if library
                    .hovered_album
                    .is_some_and(|id| orch.get_album(&id).is_none())
                {
                    library.hovered_album = None;
                }
                let album_gone = orch.get_album(&state.album_page.album_id).is_none();
                match state.current_page {
                    Page::Landing => state.current_page = Page::Stage,
                    Page::Album if album_gone => state.current_page = Page::Library,
                    Page::Library | Page::Album | Page::Stage => {}
                }
            }
            OrchestraMsg::NeedIndexing => {
                state.landing.is_indexing = false;
            }
            OrchestraMsg::IndexingStarted => {
                state.landing.is_indexing = true;
                state.landing.error = None;
            }
            OrchestraMsg::Indexing(file_path) => {
                state.landing.log = Some(format!("+ {}", file_path.as_os_str().to_string_lossy()))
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
        AppMsg::Library(msg) => match msg {
            LibraryMsg::Search(query) => {
                state.library.search = query;
                state.library.list_run_offset = 0.0;
                run_search(state);
            }
            LibraryMsg::HoverSong(id) => {
                state.library.hovered_song = Some(id);
            }
            // Goes through `update()` for the hover delay.
            LibraryMsg::HoverAlbum(_) => {}
            LibraryMsg::HoverAlbumQuit(id) => {
                // Left before the delay ran out: never show it. A row entered
                // meanwhile has already replaced `pending_album`.
                if state.library.pending_album == Some(id) {
                    state.library.pending_album = None;
                }
            }
            LibraryMsg::SettleAlbumHover(id) => {
                if state.library.pending_album == Some(id) {
                    state.library.pending_album = None;
                    state.library.hovered_album = Some(id);
                }
            }
            LibraryMsg::SetFilterTag(filter_tag) => {
                state.library.active_filter.tag = filter_tag;
                state.library.list_run_offset = 0.0;
                match filter_tag {
                    FilterTag::Songs => sort_songs(state),
                    FilterTag::Albums => sort_albums(state),
                    FilterTag::Artists => {}
                }
            }
            LibraryMsg::SetFilterOrder(order) => {
                state.library.active_filter.order = order;
                match state.library.active_filter.tag {
                    FilterTag::Songs => sort_songs(state),
                    FilterTag::Albums => sort_albums(state),
                    FilterTag::Artists => {}
                }
            }
            LibraryMsg::SetSortMetric(sort_metric) => {
                state.library.active_filter.metric = sort_metric;
                match state.library.active_filter.tag {
                    FilterTag::Songs => sort_songs(state),
                    FilterTag::Albums => sort_albums(state),
                    FilterTag::Artists => {}
                }
            }
            LibraryMsg::ClickArtist(artist_id, _) | LibraryMsg::OpenArtist(artist_id) => {
                if let Some(orch) = &state.orchestra {
                    println!("{:?}", orch.get_artist(&artist_id));
                }
            }
            LibraryMsg::ClickAlbum(album_id) => {
                state.album_page = AlbumState {
                    album_id,
                    hovered_song_id: None,
                };
                state.current_page = Page::Album;
            }
            LibraryMsg::SetListRunOffset(offset) => {
                state.library.list_run_offset = offset;
            }
            LibraryMsg::Play(id) => {
                play_queue(&state.mp_sx, vec![id]);
            }
        },

        AppMsg::AlbumPage(msg) => match msg {
            AlbumMsg::GotoLibrary => {
                state.current_page = Page::Library;
            }
            AlbumMsg::ClickArtist(artist_id, _) => {
                if let Some(orch) = &state.orchestra {
                    println!("{:?}", orch.get_artist(&artist_id));
                }
            }
            AlbumMsg::HoverSong(id) => {
                state.album_page.hovered_song_id = Some(id);
            }
            AlbumMsg::HoverSongQuit => {
                state.album_page.hovered_song_id = None;
            }
            AlbumMsg::PlaySong(id) => {
                let ids = state
                    .orchestra
                    .as_ref()
                    .and_then(|orch| {
                        orch.get_album(&state.album_page.album_id)
                            .map(|a| (orch, a))
                    })
                    .map(|(orch, album)| {
                        let songs = pages::album::sorted_songs(album, orch);
                        let start = songs.iter().position(|s| s.id == id).unwrap_or(0);
                        songs[start..].iter().map(|s| s.id).collect::<Vec<_>>()
                    })
                    .unwrap_or_else(|| vec![id]);
                play_queue(&state.mp_sx, ids);
            }
            AlbumMsg::PlayAlbum => {
                if let Some(orch) = &state.orchestra
                    && let Some(album) = orch.get_album(&state.album_page.album_id)
                {
                    let ids = pages::album::sorted_songs(album, orch)
                        .into_iter()
                        .map(|s| s.id)
                        .collect();
                    play_queue(&state.mp_sx, ids);
                }
            }
        },
        AppMsg::Player(player_msg) => match player_msg {
            PlayerMsg::Tick(duration) => {
                state.progress = duration;
                state.player.elapsed = duration;
            }
            PlayerMsg::State(snapshot) => {
                state.progress = snapshot.elapsed;
                state.player.elapsed = snapshot.elapsed;
                if snapshot.song_id.is_none() {
                    state.player.expanded = false;
                    state.player.closing = false;
                }
                state.player.snapshot = Some(snapshot);
            }
        },
        // Handled in `update`.
        AppMsg::Escape | AppMsg::LyricsTick(_) => {}
        AppMsg::Stage(msg) => state.stage.update(msg),
        AppMsg::PlayerUi(msg) => {
            let send = |cmd| {
                let _ = state.mp_sx.send(cmd);
            };
            match msg {
                // On the stage, the pill brings back the Now playing isle,
                // grown, instead of the full view.
                PlayerUiMsg::Expand if state.current_page == Page::Stage => {
                    state.player.mini_hover = false;
                    state.stage.update(StageMsg::Summon(IsleKind::NowPlaying));
                }
                PlayerUiMsg::Expand => {
                    state.player.expanded = true;
                    // The pointer is on the full view now; the pill comes
                    // back closed.
                    state.player.mini_hover = false;
                    state.player.closing = false;
                }
                // Starts the fade in `update`; `Collapsed` ends it.
                PlayerUiMsg::Collapse => {}
                PlayerUiMsg::Collapsed => {
                    state.player.expanded = false;
                    state.player.closing = false;
                }
                PlayerUiMsg::TogglePlay => send(GlobalPlayerCmd::TogglePlayPause),
                PlayerUiMsg::Next => send(GlobalPlayerCmd::Next),
                PlayerUiMsg::Previous => send(GlobalPlayerCmd::Previous),
                PlayerUiMsg::Scrub(secs) => {
                    state.player.scrub = Some(Duration::from_secs_f32(secs.max(0.0)));
                }
                PlayerUiMsg::Seek(secs) => {
                    let position = Duration::from_secs_f32(secs.max(0.0));
                    send(GlobalPlayerCmd::Seek(position));
                    // Move the timeline now rather than on the next tick.
                    state.player.elapsed = position;
                    state.player.scrub = None;
                }
                PlayerUiMsg::MiniHover(hovered) => state.player.mini_hover = hovered,
                PlayerUiMsg::SetVolume(volume) => {
                    send(GlobalPlayerCmd::SetVolume(volume));
                    if let Some(snapshot) = state.player.snapshot.as_mut() {
                        snapshot.volume = volume;
                    }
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

    container((pages(state), player))
        .style(
            Style::new()
                .width(Size::percent(1.))
                .height(Size::percent(1.)),
        )
        // The one Escape handler: pages and the player each had their own,
        // and one press reached both.
        .on_global_key_down(|_, k| k.is_escape().then_some(AppMsg::Escape))
}

fn pages(state: &Supervisor) -> impl View<Supervisor, Message = AppMsg> + use<> {
    router(state.current_page, render_page(state)).transition_spec(|from, to| match from {
        Page::Landing => PageTransition::fade().duration_ms(220.0),
        Page::Library => match to {
            Page::Album => {
                PageTransition::asymmetric(Motion::slide_in_bottom(), Motion::stationary())
                    .duration_ms(220.0)
            }
            _ => PageTransition::fade().duration_ms(220.0),
        },
        Page::Album => PageTransition::asymmetric(Motion::fade_in(), Motion::slide_out_bottom())
            .duration_ms(220.0),
        Page::Stage => PageTransition::fade().duration_ms(220.0),
    })
}

fn render_page(state: &Supervisor) -> impl View<Supervisor, Message = AppMsg> + use<> {
    // Library and album pages need a library; without one, show the landing.
    // Each page is boxed: inline, their view types are so large that a debug
    // build overflows the main thread's stack moving them around.
    switch! {
        match (state.current_page, state.orchestra.as_ref()) {
            (Page::Library, Some(orch)) => pages::library::render(&state.library, orch, state.theme)
                .adapt(Supervisor::library, AppMsg::Library).boxed(),

            (Page::Album, Some(orch)) => pages::album::render(&state.album_page, orch, state.theme)
                .adapt(Supervisor::album_page, AppMsg::AlbumPage).boxed(),

            (Page::Stage, Some(orch)) => pages::stage::render(
                &state.stage,
                &StageData {
                    orchestra: orch,
                    player: &state.player,
                    lyrics: state.lyrics.as_deref(),
                    lyric_line: state.lyric_line,
                    songs: state.library.sorted_songs.clone(),
                    albums: state.library.sorted_albums.clone(),
                },
                state.theme,
            )
            .adapt(Supervisor::stage, AppMsg::Stage).boxed(),

            _ => pages::landing::render(&state.landing, state.theme)
                .adapt(Supervisor::landing, AppMsg::Landing).boxed(),
        }
    }
}

fn main() {
    let _ = env_logger::try_init();

    let (width, height) = (600, 600);

    let mu = Mu::new();
    let (music_player, mp_sx) = MusicPlayer::new();
    let mu_sx = mu.sender();

    let orchestra_mgr = Supervisor {
        mu_sx,
        mp_sx,
        progress: Duration::from_secs(0),
        progress_raw: Arc::new(AtomicU64::new(0)),
        current_page: Page::Landing,
        landing: LandingState::default(),
        library: LibraryState::default(),
        album_page: AlbumState::default(),
        player: PlayerState::default(),
        stage: StageState::default(),
        lyrics: None,
        lyrics_song: None,
        lyric_line: None,
        lyric_timer: 0,
        reported_at: Instant::now(),
        theme: Theme::Dark,
        orchestra: None,
    };

    let progress_ref = orchestra_mgr.progress_raw.clone();
    let _ = orchestra_mgr
        .mp_sx
        .send(GlobalPlayerCmd::SetTuning432(Config::load().tuning_432));

    let mut window = Window::with(orchestra_mgr, update, app);
    window = fonts::Font::Iosevka.load(window);
    window = fonts::Font::InterVariable.load(window);
    window = fonts::Font::NotoSansCJK.load(window);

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
            .with_resizable(true),
    );
}
