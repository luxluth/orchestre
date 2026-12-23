use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;
use std::{
    collections::{HashMap, HashSet},
    sync::mpsc,
};

use mtk::windowing::WindowHandle;
use rand::seq::SliceRandom;
use rodio::source::EmptyCallback;
use uuid::Uuid;

use crate::orchestra::Orchestra;
use crate::orchestra::track::{Id, MusicCollection};

use super::session::{Current, Session};
use super::source::{Output, playback_speed, track_source};

/// The next track is appended to the output this long before the current one
/// ends, so it starts without a gap. Must exceed the heartbeat period.
const PRELOAD_WINDOW: Duration = Duration::from_secs(3);
/// While playing, the player thread wakes up this often (progress ticks and
/// preloading).
const HEARTBEAT: Duration = Duration::from_millis(500);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct QueueItem {
    pub queue_id: Uuid,
    pub song_id: Id,
}

impl QueueItem {
    pub fn new(song_id: Id) -> Self {
        Self {
            queue_id: Uuid::new_v4(),
            song_id,
        }
    }
}

/// The track the output is playing.
pub struct PlayingSong {
    pub queue_id: Uuid,
    pub song_id: Id,
    pub qorigin: QueueKind,
    pub duration: Duration,
    /// Identifies this track's end-of-track event.
    token: u64,
}

/// A track appended to the output after the current one, not started yet.
struct Preloaded {
    next: Next,
    token: u64,
}

/// What plays after the current track, and how the queue moves to it.
#[derive(Clone, Copy)]
struct Next {
    item: QueueItem,
    kind: QueueKind,
    step: Step,
}

#[derive(Clone, Copy)]
enum Step {
    /// Play the current track again (loop track).
    Repeat,
    /// Take the front of the override queue.
    Override,
    /// Move the cursor in the normal queue.
    Cursor(usize),
}

pub struct MusicPlayer {
    pub playback_queue: Vec<QueueItem>,
    pub override_queue: Vec<QueueItem>,
    pub order: Vec<usize>,
    /// Position in `order` of the current normal-queue track, or of the
    /// next one to play when `cursor_played` is false.
    pub cursor: usize,
    /// Whether the track at `cursor` has started playing. Override tracks
    /// do not move the cursor, so after one the queue resumes past it.
    cursor_played: bool,

    pub playing_song: Option<PlayingSong>,
    preloaded: Option<Preloaded>,
    pub history: Vec<QueueItem>,

    pub loop_mode: LoopMode,
    pub is_shuffled: bool,
    volume: f32,

    rx: mpsc::Receiver<GlobalPlayerCmd>,
    /// Lets end-of-track callbacks on the audio thread reach this thread.
    tx: mpsc::Sender<GlobalPlayerCmd>,
    output: Option<Output>,
    next_token: u64,
    tuning_432: bool,
    agc_enabled: Arc<AtomicBool>,
    orchestra: Option<Arc<Orchestra>>,
    progress_ref: Arc<AtomicU64>,
    /// The last session written to disk; `None` until the one from the last
    /// run is restored, so an empty player never overwrites it.
    saved: Option<Session>,
}

/// How much playing time may go unsaved: a crash loses at most this much.
const SAVE_EVERY_MS: u64 = 2000;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum QueueKind {
    Normal,
    Override,
}

#[derive(Default, Clone, Copy, PartialEq, Eq, Debug)]
pub enum LoopMode {
    #[default]
    Off,
    Track,
    Queue,
}

impl LoopMode {
    pub fn cycle(self) -> Self {
        match self {
            LoopMode::Off => LoopMode::Track,
            LoopMode::Track => LoopMode::Queue,
            LoopMode::Queue => LoopMode::Off,
        }
    }
}

#[derive(Hash, PartialEq, Eq, Clone, Copy, Debug)]
enum ClusterKey {
    Artist(Id),
    Album(Id),
    Track(Id),
}

#[derive(Clone)]
pub enum GlobalPlayerCmd {
    SetOrchestra(Arc<Orchestra>),
    Enqueue(Id),
    EnqueueMany(Vec<Id>),
    /// Plays these after the current track, and after those already asked for
    /// so.
    EnqueueNext(Vec<Id>),
    /// Puts a track of the queue before all the others.
    MoveToNext {
        queue_id: Uuid,
        kind: QueueKind,
    },
    /// Takes a track out of the queue.
    Dequeue {
        queue_id: Uuid,
        kind: QueueKind,
    },
    ClearQueue,
    /// Takes out what is still to play, and nothing else.
    ClearUpNext,
    Play,
    Pause,
    TogglePlayPause,
    Next,
    Previous,
    Seek(Duration),
    SetVolume(f32),
    SetLoopMode(LoopMode),
    SetShuffle(bool),
    /// Turns the 432 Hz retuning on or off, also for the playing track.
    SetTuning432(bool),
    /// Turns the loudness leveling on or off, also for the playing track.
    SetLevelLoudness(bool),
    /// Jumps to a track of the queue, skipping those before it.
    PlayQueued {
        queue_id: Uuid,
        kind: QueueKind,
    },
    /// Sent by the audio thread when the track with this token finished.
    TrackEnded {
        token: u64,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub struct PlayerSnapshot {
    pub song_id: Option<Id>,
    pub is_playing: bool,
    pub is_paused: bool,
    pub elapsed: Duration,
    pub volume: f32,
    pub is_shuffled: bool,
    pub loop_mode: LoopMode,
    /// What plays after the current track, in order: the tracks queued to
    /// play next first, then the rest of the queue.
    pub up_next: Arc<Vec<(QueueItem, QueueKind)>>,
}

#[derive(Clone)]
pub enum PlayerMsg {
    Tick(Duration),
    State(PlayerSnapshot),
}

impl MusicPlayer {
    pub fn new() -> (Self, mpsc::Sender<GlobalPlayerCmd>) {
        let (sx, rx) = mpsc::channel();
        (
            Self {
                playback_queue: Vec::new(),
                override_queue: Vec::new(),
                order: Vec::new(),
                cursor: 0,
                cursor_played: false,

                playing_song: None,
                preloaded: None,
                history: Vec::new(),

                loop_mode: LoopMode::default(),
                is_shuffled: false,
                volume: 1.0,

                rx,
                tx: sx.clone(),
                output: None,
                next_token: 0,
                tuning_432: true,
                agc_enabled: Arc::new(AtomicBool::new(true)),
                orchestra: None,
                progress_ref: Arc::new(AtomicU64::new(0)),
                saved: None,
            },
            sx,
        )
    }

    pub fn snapshot(&self) -> PlayerSnapshot {
        PlayerSnapshot {
            song_id: self.playing_song.as_ref().map(|ps| ps.song_id),
            is_playing: self.is_playing(),
            is_paused: self.is_paused(),
            elapsed: self.elapsed(),
            volume: self.volume,
            is_shuffled: self.is_shuffled,
            loop_mode: self.loop_mode,
            up_next: Arc::new(
                self.queue(QueueKind::Override)
                    .map(|item| (*item, QueueKind::Override))
                    .chain(
                        self.queue(QueueKind::Normal)
                            .map(|item| (*item, QueueKind::Normal)),
                    )
                    .collect(),
            ),
        }
    }

    fn handle_cmd(&mut self, cmd: GlobalPlayerCmd) {
        match cmd {
            GlobalPlayerCmd::SetOrchestra(orch) => {
                let first = self.orchestra.is_none();
                self.orchestra = Some(orch);
                // The library is needed to play anything: the last session
                // comes back with the first one.
                if first {
                    let session = Session::load();
                    if let Some(at) = session.as_ref().and_then(|s| self.restore(s)) {
                        // Loaded, but paused where it stopped.
                        self.start_current();
                        self.pause();
                        self.seek(at);
                    }
                    self.saved = Some(session.unwrap_or_else(|| self.session()));
                } else if self.forget_missing() {
                    let paused = self.is_paused();
                    match self.peek_next(false) {
                        Some(next) => {
                            self.advance(next, false);
                            self.start_current();
                            if paused {
                                self.pause();
                            }
                        }
                        None => self.stop(),
                    }
                }
            }
            GlobalPlayerCmd::Enqueue(song_id) => {
                self.enqueue(song_id);
            }
            GlobalPlayerCmd::EnqueueMany(ids) => {
                for song_id in ids {
                    self.enqueue(song_id);
                }
            }
            GlobalPlayerCmd::EnqueueNext(ids) => {
                for song_id in ids {
                    self.enqueue_next(song_id);
                }
            }
            GlobalPlayerCmd::MoveToNext { queue_id, kind } => self.move_to_next(queue_id, kind),
            GlobalPlayerCmd::Dequeue { queue_id, kind } => {
                self.dequeue(queue_id, kind);
            }
            GlobalPlayerCmd::ClearUpNext => self.clear_up_next(),
            GlobalPlayerCmd::Play => {
                if self.is_paused() {
                    self.resume();
                    return;
                }
                // Start the track at the cursor, replacing whatever plays.
                if self.cursor < self.order.len() {
                    let item = self.playback_queue[self.order[self.cursor]];
                    let next = Next {
                        item,
                        kind: QueueKind::Normal,
                        step: Step::Cursor(self.cursor),
                    };
                    self.advance(next, false);
                    self.start_current();
                }
            }
            GlobalPlayerCmd::Pause => self.pause(),
            GlobalPlayerCmd::TogglePlayPause => {
                if self.is_paused() {
                    self.resume();
                } else if self.is_playing() {
                    self.pause();
                } else if !self.override_queue.is_empty() {
                    self.skip_to_next();
                } else if self.cursor < self.order.len() {
                    self.handle_cmd(GlobalPlayerCmd::Play);
                }
            }
            GlobalPlayerCmd::Next => {
                self.skip_to_next();
            }
            GlobalPlayerCmd::Previous => {
                self.previous();
            }
            GlobalPlayerCmd::Seek(position) => {
                self.seek(position);
            }
            GlobalPlayerCmd::SetVolume(volume) => {
                self.set_volume(volume);
            }
            GlobalPlayerCmd::SetLoopMode(mode) => {
                self.set_loop_mode(mode);
            }
            GlobalPlayerCmd::SetShuffle(enabled) => {
                if let Some(orch) = self.orchestra.clone() {
                    self.set_shuffle(enabled, &orch.collection);
                }
            }
            GlobalPlayerCmd::ClearQueue => {
                self.clear_queue();
            }
            GlobalPlayerCmd::SetLevelLoudness(enabled) => self.set_agc_enabled(enabled),
            GlobalPlayerCmd::SetTuning432(enabled) => {
                self.tuning_432 = enabled;
                if let Some(output) = self.output.as_ref() {
                    output.player.set_speed(playback_speed(enabled));
                }
            }
            GlobalPlayerCmd::PlayQueued { queue_id, kind } => {
                self.play_by_id(queue_id, kind);
            }
            GlobalPlayerCmd::TrackEnded { token } => self.on_track_ended(token),
        }
    }

    /// Runs the player thread. Its events reach the app as `M`.
    pub fn spawn<M>(mut self, handle: WindowHandle<M>, progress_ref: Arc<AtomicU64>)
    where
        M: From<PlayerMsg> + Send + 'static,
    {
        self.progress_ref = progress_ref;
        std::thread::Builder::new()
            .name("musicplayer".to_string())
            .spawn(move || {
                loop {
                    let cmd = if self.is_playing() {
                        match self.rx.recv_timeout(HEARTBEAT) {
                            Ok(cmd) => Some(cmd),
                            Err(mpsc::RecvTimeoutError::Timeout) => None,
                            Err(mpsc::RecvTimeoutError::Disconnected) => break,
                        }
                    } else {
                        match self.rx.recv() {
                            Ok(cmd) => Some(cmd),
                            Err(_) => break,
                        }
                    };

                    match cmd {
                        Some(cmd) => {
                            self.handle_cmd(cmd);
                            let _ = handle.send(M::from(PlayerMsg::State(self.snapshot())));
                        }
                        None => {
                            let _ = handle.send(M::from(PlayerMsg::Tick(self.elapsed())));
                        }
                    }

                    self.preload_if_due();
                    self.save_session();
                }
            })
            .unwrap();
    }

    /// The listening session as it stands.
    pub fn session(&self) -> Session {
        let current = self.playing_song.as_ref().map(|ps| Current {
            song: ps.song_id,
            from_queue: ps.qorigin == QueueKind::Normal,
            elapsed_ms: self.elapsed().as_millis() as u64,
        });
        Session {
            volume: self.volume,
            loop_mode: match self.loop_mode {
                LoopMode::Off => 0,
                LoopMode::Track => 1,
                LoopMode::Queue => 2,
            },
            shuffled: self.is_shuffled,
            queue: self.playback_queue.iter().map(|i| i.song_id).collect(),
            order: self.order.iter().map(|&i| i as u32).collect(),
            cursor: self.cursor as u32,
            cursor_played: self.cursor_played,
            play_next: self.override_queue.iter().map(|i| i.song_id).collect(),
            history: self.history.iter().map(|i| i.song_id).collect(),
            current,
        }
    }

    /// Writes the session when it changed, or when the track went on by
    /// [`SAVE_EVERY_MS`] since the last write.
    fn save_session(&mut self) {
        let Some(saved) = self.saved.as_ref() else {
            return;
        };
        let now = self.session();
        let elapsed = |s: &Session| s.current.as_ref().map_or(0, |c| c.elapsed_ms);
        if now.same_but_time(saved) && elapsed(&now).abs_diff(elapsed(saved)) < SAVE_EVERY_MS {
            return;
        }
        if let Err(e) = now.save() {
            log::warn!("cannot save the session: {e}");
        }
        self.saved = Some(now);
    }

    /// Puts back a session from the last run, leaving out the tracks no
    /// longer in the library. Returns how far the current track got, for the
    /// caller to load it there: nothing plays yet.
    fn restore(&mut self, session: &Session) -> Option<Duration> {
        let orch = self.orchestra.clone()?;
        let known = |id: &Id| orch.collection.songs.contains_key(id);

        self.set_volume(session.volume);
        self.loop_mode = match session.loop_mode {
            1 => LoopMode::Track,
            2 => LoopMode::Queue,
            _ => LoopMode::Off,
        };
        self.is_shuffled = session.shuffled;

        // Queue positions, old to new, for the tracks still there.
        let mut moved = Vec::with_capacity(session.queue.len());
        for id in &session.queue {
            if known(id) {
                moved.push(Some(self.playback_queue.len()));
                self.playback_queue.push(QueueItem::new(*id));
            } else {
                moved.push(None);
            }
        }
        let order = session.order.iter().map(|&i| i as usize);
        let mut kept_cursor = self.set_order(order, session.cursor as usize, &moved);
        // A play order that does not cover the queue is from a damaged file:
        // fall back to the queue's own order.
        if self.order.len() != self.playback_queue.len() {
            self.order = (0..self.playback_queue.len()).collect();
            self.cursor = 0;
            kept_cursor = false;
        }
        self.cursor_played = session.cursor_played && kept_cursor;
        self.override_queue = session
            .play_next
            .iter()
            .filter(|id| known(id))
            .map(|id| QueueItem::new(*id))
            .collect();
        self.history = session
            .history
            .iter()
            .filter(|id| known(id))
            .map(|id| QueueItem::new(*id))
            .collect();

        let Some(current) = session.current.as_ref().filter(|c| known(&c.song)) else {
            self.cursor_played = false;
            return None;
        };
        let at_cursor = (current.from_queue && self.cursor_played)
            .then(|| self.order.get(self.cursor).map(|&i| self.playback_queue[i]))
            .flatten()
            .filter(|item| item.song_id == current.song);
        if current.from_queue && at_cursor.is_none() {
            self.cursor_played = false;
        }
        let (item, kind) = match at_cursor {
            Some(item) => (item, QueueKind::Normal),
            None => (QueueItem::new(current.song), QueueKind::Override),
        };
        self.playing_song = Some(PlayingSong {
            queue_id: item.queue_id,
            song_id: item.song_id,
            qorigin: kind,
            duration: self.song_duration(item.song_id),
            token: 0,
        });
        Some(Duration::from_millis(current.elapsed_ms))
    }

    /// Leaves the tracks no longer in the library out of the queues and the
    /// history, as [`Self::restore`] does. Returns whether the current track is
    /// one of them, for the caller to move on from it.
    fn forget_missing(&mut self) -> bool {
        let Some(orch) = self.orchestra.clone() else {
            return false;
        };
        let known = |item: &QueueItem| orch.collection.songs.contains_key(&item.song_id);

        self.retain_playback(known);
        self.override_queue.retain(known);
        self.history.retain(known);

        self.playing_song
            .as_ref()
            .is_some_and(|ps| !orch.collection.songs.contains_key(&ps.song_id))
    }

    /// Leaves out of the normal queue, and of its play order, the tracks `keep`
    /// refuses.
    fn retain_playback(&mut self, keep: impl Fn(&QueueItem) -> bool) {
        let mut kept = 0;
        let moved: Vec<Option<usize>> = self
            .playback_queue
            .iter()
            .map(|item| {
                keep(item).then(|| {
                    kept += 1;
                    kept - 1
                })
            })
            .collect();
        let order = std::mem::take(&mut self.order);
        let kept_cursor = self.set_order(order.into_iter(), self.cursor, &moved);
        self.cursor_played &= kept_cursor;
        self.playback_queue.retain(keep);
    }

    /// Sets the play order to `order`, whose queue positions became those in
    /// `moved`, or none for the tracks gone. The cursor stays on the track it
    /// was on, or goes to the one after it. Returns whether that track is still
    /// there.
    fn set_order(
        &mut self,
        order: impl Iterator<Item = usize>,
        cursor: usize,
        moved: &[Option<usize>],
    ) -> bool {
        self.order.clear();
        self.cursor = 0;
        let mut kept_cursor = false;
        for (pos, old) in order.enumerate() {
            if let Some(&Some(new)) = moved.get(old) {
                if pos == cursor {
                    kept_cursor = true;
                    self.cursor = self.order.len();
                } else if pos < cursor {
                    self.cursor = self.order.len() + 1;
                }
                self.order.push(new);
            }
        }
        kept_cursor
    }

    /// Appends a track to the end of the playback queue
    pub fn enqueue(&mut self, song_id: Id) {
        let idx = self.playback_queue.len();
        self.playback_queue.push(QueueItem::new(song_id));
        self.order.push(idx);
    }

    /// Plays a track after the current one, and after those already asked for
    /// so: they play in the order they were asked for.
    pub fn enqueue_next(&mut self, song_id: Id) {
        self.override_queue.push(QueueItem::new(song_id));
    }

    /// Puts a track of the queue before all the others.
    pub fn move_to_next(&mut self, queue_id: Uuid, kind: QueueKind) {
        if let Some(item) = self.dequeue(queue_id, kind) {
            self.override_queue.insert(0, item);
        }
    }

    /// Takes a track out of the queue. It is found by its own id: its place
    /// may have changed since it was picked.
    pub fn dequeue(&mut self, queue_id: Uuid, kind: QueueKind) -> Option<QueueItem> {
        let queue = match kind {
            QueueKind::Normal => &self.playback_queue,
            QueueKind::Override => &self.override_queue,
        };
        let item = *queue.iter().find(|i| i.queue_id == queue_id)?;
        let others = |i: &QueueItem| i.queue_id != queue_id;
        match kind {
            QueueKind::Normal => self.retain_playback(others),
            QueueKind::Override => self.override_queue.retain(others),
        }
        Some(item)
    }

    /// Takes out what is still to play. What was played stays, to go back to.
    pub fn clear_up_next(&mut self) {
        self.override_queue.clear();
        let coming: HashSet<Uuid> = self.queue(QueueKind::Normal).map(|i| i.queue_id).collect();
        self.retain_playback(|i| !coming.contains(&i.queue_id));
    }

    pub fn set_shuffle(&mut self, enabled: bool, collection: &MusicCollection) {
        if self.is_shuffled == enabled {
            return;
        }

        self.is_shuffled = enabled;

        if self.playback_queue.is_empty() {
            self.order.clear();
            self.cursor = 0;
            self.cursor_played = false;
            return;
        }

        if enabled {
            let key_extractor = |&idx: &usize| -> ClusterKey {
                let song_id = self.playback_queue[idx].song_id;
                let Some(song) = collection.songs.get(&song_id) else {
                    return ClusterKey::Track(song_id);
                };

                if let Some(&artist_id) = song.artists.first() {
                    ClusterKey::Artist(artist_id)
                } else if let Some(album_id) = song.album {
                    ClusterKey::Album(album_id)
                } else {
                    ClusterKey::Track(song_id)
                }
            };

            let is_normal_playing = self
                .playing_song
                .as_ref()
                .is_some_and(|ps| ps.qorigin == QueueKind::Normal);

            if is_normal_playing && self.cursor < self.order.len() {
                let current_actual_idx = self.order[self.cursor];

                let remaining: Vec<usize> = (0..self.playback_queue.len())
                    .filter(|&i| i != current_actual_idx)
                    .collect();

                let shuffled_remaining = balanced_shuffle(&remaining, key_extractor);

                let mut new_order = Vec::with_capacity(self.playback_queue.len());
                new_order.push(current_actual_idx);
                new_order.extend(shuffled_remaining);

                self.order = new_order;
                self.cursor = 0;
            } else {
                let all_indices: Vec<usize> = (0..self.playback_queue.len()).collect();
                self.order = balanced_shuffle(&all_indices, key_extractor);
                self.cursor = 0;
                self.cursor_played = false;
            }
        } else {
            // Restore chronological order and reposition cursor to the active track
            if let Some(current_actual_idx) = self.order.get(self.cursor).copied() {
                self.order = (0..self.playback_queue.len()).collect();
                self.cursor = current_actual_idx;
            } else {
                self.order = (0..self.playback_queue.len()).collect();
                self.cursor = 0;
            }
        }
    }

    /// Clears upcoming tracks without stopping the active song
    pub fn clear_queue(&mut self) {
        self.override_queue.clear();
        self.playback_queue.clear();
        self.order.clear();
        self.history.clear();
        self.cursor = 0;
        self.cursor_played = false;
    }

    /// What comes after the current track. `auto` is true when the current
    /// track ended by itself: only then does "loop track" repeat it.
    fn peek_next(&self, auto: bool) -> Option<Next> {
        if auto
            && self.loop_mode == LoopMode::Track
            && let Some(ps) = self.playing_song.as_ref()
        {
            return Some(Next {
                item: QueueItem {
                    queue_id: ps.queue_id,
                    song_id: ps.song_id,
                },
                kind: ps.qorigin,
                step: Step::Repeat,
            });
        }

        if let Some(&item) = self.override_queue.first() {
            return Some(Next {
                item,
                kind: QueueKind::Override,
                step: Step::Override,
            });
        }

        let next_cursor = self.cursor + self.cursor_played as usize;
        let cursor = if next_cursor < self.order.len() {
            next_cursor
        } else if self.loop_mode == LoopMode::Queue && !self.order.is_empty() {
            0
        } else {
            return None;
        };

        Some(Next {
            item: self.playback_queue[self.order[cursor]],
            kind: QueueKind::Normal,
            step: Step::Cursor(cursor),
        })
    }

    /// Moves the queue to `next` and makes it the current track (without
    /// touching the output). The previous track goes to the history if it
    /// came from the normal queue and `record_history` is set.
    fn advance(&mut self, next: Next, record_history: bool) {
        if let Some(ps) = self.playing_song.as_ref() {
            let repeat = matches!(next.step, Step::Repeat);
            if record_history && !repeat && ps.qorigin == QueueKind::Normal {
                self.history.push(QueueItem {
                    queue_id: ps.queue_id,
                    song_id: ps.song_id,
                });
            }
        }

        match next.step {
            Step::Repeat => {}
            Step::Override => {
                if self.override_queue.first().map(|i| i.queue_id) == Some(next.item.queue_id) {
                    self.override_queue.remove(0);
                }
            }
            Step::Cursor(cursor) => {
                self.cursor = cursor;
                self.cursor_played = true;
            }
        }

        let duration = self.song_duration(next.item.song_id);
        self.playing_song = Some(PlayingSong {
            queue_id: next.item.queue_id,
            song_id: next.item.song_id,
            qorigin: next.kind,
            duration,
            token: 0,
        });
    }

    fn song_duration(&self, song_id: Id) -> Duration {
        self.orchestra
            .as_ref()
            .and_then(|o| o.get_song(&song_id))
            .map_or(Duration::ZERO, |s| s.duration)
    }

    fn output(&mut self) -> Option<&Output> {
        if self.output.is_none() {
            match Output::open(playback_speed(self.tuning_432)) {
                Ok(output) => {
                    output.player.set_volume(self.volume);
                    self.output = Some(output);
                }
                Err(e) => log::error!("cannot open the audio output: {e}"),
            }
        }
        self.output.as_ref()
    }

    /// Appends `song_id` to the output, followed by an end-of-track callback.
    /// Returns the callback's token.
    fn append_track(&mut self, song_id: Id) -> Option<u64> {
        let path = self
            .orchestra
            .as_ref()?
            .get_song(&song_id)?
            .file_path
            .clone();
        let source = match track_source(&path, self.agc_enabled.clone(), self.progress_ref.clone())
        {
            Ok(source) => source,
            Err(e) => {
                log::error!("cannot play {}: {e}", path.display());
                return None;
            }
        };

        self.next_token += 1;
        let token = self.next_token;
        let tx = self.tx.clone();
        let on_end = EmptyCallback::new(Box::new(move || {
            let _ = tx.send(GlobalPlayerCmd::TrackEnded { token });
        }));

        let output = self.output()?;
        output.player.append(source);
        output.player.append(on_end);
        log::debug!("queued {} (token {token})", path.display());
        Some(token)
    }

    /// Replaces whatever the output plays with the current track.
    fn start_current(&mut self) {
        self.preloaded = None;
        if let Some(output) = self.output() {
            output.player.clear();
        }
        self.progress_ref.store(0, Ordering::Relaxed);

        let Some(song_id) = self.playing_song.as_ref().map(|ps| ps.song_id) else {
            return;
        };
        match self.append_track(song_id) {
            Some(token) => {
                if let Some(ps) = self.playing_song.as_mut() {
                    ps.token = token;
                }
                if let Some(output) = self.output() {
                    output.player.play();
                }
            }
            None => self.playing_song = None,
        }
    }

    fn stop(&mut self) {
        self.playing_song = None;
        self.preloaded = None;
        if let Some(output) = self.output.as_ref() {
            output.player.clear();
        }
        self.progress_ref.store(0, Ordering::Relaxed);
    }

    /// Appends the next track once the current one is about to end.
    fn preload_if_due(&mut self) {
        if self.preloaded.is_some() || !self.is_playing() {
            return;
        }
        let Some(ps) = self.playing_song.as_ref() else {
            return;
        };
        let left = ps.duration.saturating_sub(self.elapsed());
        if left.div_f32(playback_speed(self.tuning_432)) > PRELOAD_WINDOW {
            return;
        }
        let Some(next) = self.peek_next(true) else {
            return;
        };
        if let Some(token) = self.append_track(next.item.song_id) {
            self.preloaded = Some(Preloaded { next, token });
        }
    }

    /// The track with `token` finished on its own.
    fn on_track_ended(&mut self, token: u64) {
        if self.playing_song.as_ref().map(|ps| ps.token) != Some(token) {
            return; // stale: that track was skipped or cleared
        }

        let preloaded = self.preloaded.take();
        let Some(next) = self.peek_next(true) else {
            self.stop();
            return;
        };

        self.advance(next, true);
        match preloaded {
            // Already playing, gaplessly.
            Some(p) if p.next.item.queue_id == next.item.queue_id => {
                if let Some(ps) = self.playing_song.as_mut() {
                    ps.token = p.token;
                }
            }
            // Nothing preloaded, or the queue changed after preloading.
            _ => self.start_current(),
        }
    }

    /// Skips to the next track now.
    pub fn skip_to_next(&mut self) -> bool {
        match self.peek_next(false) {
            Some(next) => {
                self.advance(next, true);
                self.start_current();
                true
            }
            None => {
                self.stop();
                false
            }
        }
    }

    pub fn previous(&mut self) {
        if self.elapsed() > Duration::from_secs(5) {
            self.seek(Duration::ZERO);
            return;
        }

        if let Some(ps) = self.playing_song.as_ref()
            && ps.qorigin == QueueKind::Override
        {
            if self.cursor < self.order.len() {
                let item = self.playback_queue[self.order[self.cursor]];
                let next = Next {
                    item,
                    kind: QueueKind::Normal,
                    step: Step::Cursor(self.cursor),
                };
                self.advance(next, false);
                self.start_current();
            }
            return;
        }

        let Some(prev_item) = self.history.pop() else {
            self.seek(Duration::ZERO);
            return;
        };

        let next = Next {
            item: prev_item,
            kind: QueueKind::Normal,
            step: Step::Cursor(self.cursor.saturating_sub(1)),
        };
        self.advance(next, false);
        self.start_current();
    }

    pub fn elapsed(&self) -> Duration {
        Duration::from_micros(self.progress_ref.load(Ordering::Relaxed))
    }

    pub fn is_playing(&self) -> bool {
        self.playing_song.is_some() && self.output.as_ref().is_some_and(|o| !o.player.is_paused())
    }

    pub fn is_paused(&self) -> bool {
        self.playing_song.is_some() && self.output.as_ref().is_some_and(|o| o.player.is_paused())
    }

    pub fn pause(&self) {
        if let Some(output) = self.output.as_ref() {
            output.player.pause();
        }
    }

    pub fn resume(&self) {
        if let Some(output) = self.output.as_ref() {
            output.player.play();
        }
    }

    /// Seeks within the current track. A preloaded next track is unaffected.
    pub fn seek(&self, position: Duration) {
        if let Some(output) = self.output.as_ref() {
            match output.player.try_seek(position) {
                Ok(()) => self
                    .progress_ref
                    .store(position.as_micros() as u64, Ordering::Relaxed),
                Err(e) => log::warn!("seek failed: {e}"),
            }
        }
    }

    pub fn set_volume(&mut self, volume: f32) {
        self.volume = volume.clamp(0.0, 1.0);
        if let Some(output) = self.output.as_ref() {
            output.player.set_volume(self.volume);
        }
    }

    pub fn set_agc_enabled(&self, enabled: bool) {
        self.agc_enabled.store(enabled, Ordering::Relaxed);
    }

    pub fn queue<'a>(&'a self, qkind: QueueKind) -> Box<dyn Iterator<Item = &'a QueueItem> + 'a> {
        match qkind {
            QueueKind::Normal => {
                let start = (self.cursor + self.cursor_played as usize).min(self.order.len());

                Box::new(
                    self.order[start..]
                        .iter()
                        .map(|&idx| &self.playback_queue[idx]),
                )
            }
            QueueKind::Override => Box::new(self.override_queue.iter()),
        }
    }

    pub fn set_loop_mode(&mut self, mode: LoopMode) {
        self.loop_mode = mode;
    }
}

impl MusicPlayer {
    pub fn play_by_id(&mut self, queue_id: Uuid, qkind: QueueKind) -> bool {
        match qkind {
            QueueKind::Normal => {
                let found_pos = self
                    .order
                    .iter()
                    .position(|&actual_idx| self.playback_queue[actual_idx].queue_id == queue_id);

                let Some(target_pos) = found_pos else {
                    return false;
                };

                if let Some(ps) = self.playing_song.as_ref()
                    && ps.qorigin == QueueKind::Normal
                    && target_pos > self.cursor
                {
                    for pos in self.cursor..target_pos {
                        let idx = self.order[pos];
                        self.history.push(self.playback_queue[idx]);
                    }
                }

                let next = Next {
                    item: self.playback_queue[self.order[target_pos]],
                    kind: QueueKind::Normal,
                    step: Step::Cursor(target_pos),
                };
                self.advance(next, false);
                self.start_current();
                true
            }
            QueueKind::Override => {
                let Some(idx) = self
                    .override_queue
                    .iter()
                    .position(|item| item.queue_id == queue_id)
                else {
                    return false;
                };

                let item = self.override_queue.remove(idx);
                let next = Next {
                    item,
                    kind: QueueKind::Override,
                    step: Step::Repeat, // already removed from the queue
                };
                self.advance(next, false);
                self.start_current();
                true
            }
        }
    }
}

impl MusicPlayer {
    // Applies global gain scaling across all active and future players
    // pub fn set_master_volume(&mut self, volume: f32) {}

    // Toggles output mute while caching previous gain settings
    // pub fn toggle_mute(&mut self) {}

    // Fades down the active track while initializing and fading up the next track concurrently
    // pub fn crossfade(&mut self, duration: Duration) {}

    // Smoothly lowers gain before halting playback.
    // pub fn fade_out_and_pause(&mut self, duration: Duration) {}

    // Returns the active audio device name
    // pub fn current_output_device(&self) -> String {}
}

fn balanced_shuffle<T: Clone, K: std::hash::Hash + Eq>(
    items: &[T],
    key_extractor: impl Fn(&T) -> K,
) -> Vec<T> {
    if items.len() <= 2 {
        let mut res = items.to_vec();
        res.shuffle(&mut rand::rng());
        return res;
    }

    let mut buckets: HashMap<K, Vec<T>> = HashMap::new();
    for item in items {
        buckets
            .entry(key_extractor(item))
            .or_default()
            .push(item.clone());
    }

    let mut rng = rand::rng();
    for bucket in buckets.values_mut() {
        bucket.shuffle(&mut rng);
    }

    let mut bucket_list: Vec<Vec<T>> = buckets.into_values().collect();
    let mut result = Vec::with_capacity(items.len());

    while !bucket_list.is_empty() {
        // Sort descending by remaining tracks to prevent starvation at the end
        bucket_list.sort_by_key(|b| std::cmp::Reverse(b.len()));

        let mut i = 0;
        while i < bucket_list.len() {
            if let Some(item) = bucket_list[i].pop() {
                result.push(item);
            }
            if bucket_list[i].is_empty() {
                bucket_list.swap_remove(i);
            } else {
                i += 1;
            }
        }
    }

    // Add mild localized jitter to soften round-robin rhythm
    for i in 0..result.len().saturating_sub(2) {
        if rand::random::<f32>() < 0.35 {
            result.swap(i + 1, i + 2);
        }
    }

    result
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;
    use crate::orchestra::track::Song;

    fn player_with(songs: &[&str]) -> (MusicPlayer, Vec<Id>) {
        let mut orchestra = Orchestra::new();
        let ids: Vec<Id> = songs
            .iter()
            .map(|name| {
                let id = Id::from_bytes(name);
                let mut song = Song::new(id, PathBuf::from(name));
                song.duration = Duration::from_secs(60);
                orchestra.collection.songs.insert(id, song);
                id
            })
            .collect();
        let (mut player, _tx) = MusicPlayer::new();
        player.orchestra = Some(Arc::new(orchestra));
        for &id in &ids {
            player.enqueue(id);
        }
        (player, ids)
    }

    /// Makes `next` current without touching any audio output.
    fn go(player: &mut MusicPlayer, auto: bool) -> Option<Id> {
        let next = player.peek_next(auto)?;
        player.advance(next, true);
        Some(next.item.song_id)
    }

    fn start(player: &mut MusicPlayer) {
        let next = Next {
            item: player.playback_queue[player.order[0]],
            kind: QueueKind::Normal,
            step: Step::Cursor(0),
        };
        player.advance(next, false);
    }

    #[test]
    fn a_session_comes_back_without_the_tracks_gone() {
        let (mut player, ids) = player_with(&["a", "b", "c", "d"]);
        start(&mut player);
        go(&mut player, false); // on "b"
        player.override_queue.push(QueueItem::new(ids[3]));
        player.set_volume(0.4);
        player.loop_mode = LoopMode::Queue;
        let session = player.session();
        assert_eq!(session.current.as_ref().map(|c| c.song), Some(ids[1]));

        // "a" left the library meanwhile.
        let (mut back, _) = player_with(&["b", "c", "d"]);
        back.clear_queue();
        let at = back.restore(&session);
        assert_eq!(at, Some(Duration::ZERO));
        assert_eq!(back.volume, 0.4);
        assert_eq!(back.loop_mode, LoopMode::Queue);
        let queue: Vec<Id> = back.playback_queue.iter().map(|i| i.song_id).collect();
        assert_eq!(queue, vec![ids[1], ids[2], ids[3]]);
        // Still on "b", from the queue, with "c" then "d" to come.
        let ps = back.playing_song.as_ref().unwrap();
        assert_eq!((ps.song_id, ps.qorigin), (ids[1], QueueKind::Normal));
        assert_eq!(back.cursor, 0);
        assert!(back.cursor_played);
        assert_eq!(back.override_queue[0].song_id, ids[3]);
        assert_eq!(go(&mut back, false), Some(ids[3])); // play next first
        assert_eq!(go(&mut back, false), Some(ids[2]));
    }

    /// The library after a rescan that did not find `gone`.
    fn rescan_without(player: &mut MusicPlayer, gone: &[Id]) -> bool {
        let mut orchestra = Orchestra::new();
        orchestra.collection = player.orchestra.as_ref().unwrap().collection.clone();
        for id in gone {
            orchestra.collection.songs.remove(id);
        }
        player.orchestra = Some(Arc::new(orchestra));
        player.forget_missing()
    }

    fn coming(player: &MusicPlayer) -> Vec<Id> {
        let queue = player.snapshot().up_next;
        queue.iter().map(|(item, _)| item.song_id).collect()
    }

    #[test]
    fn a_rescan_takes_the_tracks_gone_out_of_the_queue() {
        let (mut p, ids) = player_with(&["a", "b", "c", "d", "e"]);
        p.order = vec![4, 0, 2, 1, 3]; // shuffled: e, a, c, b, d
        start(&mut p);
        go(&mut p, false);
        go(&mut p, false); // on "c"
        p.enqueue_next(ids[1]);
        p.enqueue_next(ids[3]);

        assert!(!rescan_without(&mut p, &[ids[4], ids[1]]));
        assert_eq!(coming(&p), [ids[3], ids[3]], "play next, then the queue");
        assert_eq!(p.playback_queue[p.order[p.cursor]].song_id, ids[2]);
        assert_eq!(p.history.len(), 1, "only \"a\" is left of it");
        assert_eq!(p.playing_song.as_ref().unwrap().song_id, ids[2]);
    }

    /// The queue id and kind of what comes at this place.
    fn coming_at(player: &MusicPlayer, i: usize) -> (Uuid, QueueKind) {
        let (item, kind) = player.snapshot().up_next[i];
        (item.queue_id, kind)
    }

    #[test]
    fn a_track_taken_out_of_the_queue_leaves_the_others_in_order() {
        let (mut p, ids) = player_with(&["a", "b", "c", "d", "e"]);
        p.order = vec![4, 0, 2, 1, 3]; // shuffled: e, a, c, b, d
        start(&mut p);
        go(&mut p, false); // on "a"
        let (c, kind) = coming_at(&p, 0);
        assert_eq!(p.dequeue(c, kind).map(|i| i.song_id), Some(ids[2]));
        assert_eq!(coming(&p), [ids[1], ids[3]]);
        assert!(p.dequeue(c, kind).is_none(), "already out");
        assert_eq!(go(&mut p, false), Some(ids[1]));
        assert_eq!(go(&mut p, false), Some(ids[3]));
        assert_eq!(go(&mut p, false), None);
    }

    #[test]
    fn a_track_to_play_next_is_taken_out_of_its_own_queue() {
        let (mut p, ids) = player_with(&["a", "b", "c"]);
        start(&mut p);
        p.enqueue_next(ids[2]);
        p.enqueue_next(ids[1]);
        assert_eq!(coming(&p), [ids[2], ids[1], ids[1], ids[2]]);
        let (id, kind) = coming_at(&p, 0);
        p.dequeue(id, kind);
        assert_eq!(coming(&p), [ids[1], ids[1], ids[2]]);
        assert_eq!(p.playback_queue.len(), 3);
    }

    #[test]
    fn the_current_track_taken_out_plays_on() {
        let (mut p, ids) = player_with(&["a", "b", "c"]);
        let (a, kind) = coming_at(&p, 0);
        start(&mut p); // it began while its menu was open
        p.dequeue(a, kind);
        assert_eq!(p.playing_song.as_ref().unwrap().song_id, ids[0]);
        assert_eq!(coming(&p), [ids[1], ids[2]]);
        assert_eq!(go(&mut p, false), Some(ids[1]));
    }

    #[test]
    fn a_track_moved_to_next_comes_before_all_others() {
        let (mut p, ids) = player_with(&["a", "b", "c", "d"]);
        start(&mut p);
        p.enqueue_next(ids[1]);
        let (d, kind) = coming_at(&p, 3);
        p.move_to_next(d, kind);
        assert_eq!(coming(&p), [ids[3], ids[1], ids[1], ids[2]]);
        let (b, kind) = coming_at(&p, 1);
        p.move_to_next(b, kind);
        assert_eq!(coming(&p), [ids[1], ids[3], ids[1], ids[2]]);
    }

    #[test]
    fn clearing_what_comes_next_keeps_what_was_played() {
        let (mut p, ids) = player_with(&["a", "b", "c"]);
        start(&mut p);
        go(&mut p, false); // on "b"
        p.enqueue_next(ids[0]);
        p.clear_up_next();
        assert_eq!(coming(&p), []);
        assert_eq!(p.playing_song.as_ref().unwrap().song_id, ids[1]);
        assert_eq!(p.history.len(), 1);
        p.enqueue(ids[2]);
        assert_eq!(go(&mut p, false), Some(ids[2]));
    }

    #[test]
    fn a_rescan_without_the_current_track_goes_on_to_the_next() {
        let (mut p, ids) = player_with(&["a", "b", "c"]);
        start(&mut p);
        go(&mut p, false); // on "b"
        assert!(rescan_without(&mut p, &[ids[1]]));
        assert_eq!(go(&mut p, false), Some(ids[2]));

        // It was the last one: nothing comes next.
        assert!(rescan_without(&mut p, &[ids[2]]));
        assert_eq!(go(&mut p, false), None);
        assert_eq!(coming(&p), []);
    }

    #[test]
    fn a_session_survives_its_file() {
        let (mut player, _) = player_with(&["a", "b"]);
        start(&mut player);
        let session = player.session();
        let mut bytes = Vec::new();
        bincode::encode_into_std_write(&session, &mut bytes, bincode::config::standard()).unwrap();
        let (back, _): (Session, _) =
            bincode::decode_from_slice(&bytes, bincode::config::standard()).unwrap();
        assert_eq!(back, session);
    }

    #[test]
    fn plays_through_the_queue_in_order() {
        let (mut p, ids) = player_with(&["a", "b", "c"]);
        start(&mut p);
        assert_eq!(go(&mut p, true), Some(ids[1]));
        assert_eq!(go(&mut p, true), Some(ids[2]));
        assert_eq!(go(&mut p, true), None);
        assert_eq!(
            p.history.iter().map(|i| i.song_id).collect::<Vec<_>>(),
            [ids[0], ids[1]]
        );
    }

    #[test]
    fn override_queue_comes_first_and_keeps_the_cursor() {
        let (mut p, ids) = player_with(&["a", "b"]);
        start(&mut p);
        let extra = Id::from_bytes("x");
        p.enqueue_next(extra);
        assert_eq!(go(&mut p, true), Some(extra));
        assert!(p.override_queue.is_empty());
        // Back to the normal queue where it left off.
        assert_eq!(go(&mut p, true), Some(ids[1]));
    }

    #[test]
    fn upcoming_queue_skips_played_tracks() {
        let (mut p, ids) = player_with(&["a", "b", "c"]);
        let upcoming = |p: &MusicPlayer| {
            p.queue(QueueKind::Normal)
                .map(|i| i.song_id)
                .collect::<Vec<_>>()
        };
        assert_eq!(upcoming(&p), ids, "nothing played yet");
        start(&mut p);
        assert_eq!(upcoming(&p), [ids[1], ids[2]]);
        p.enqueue_next(Id::from_bytes("x"));
        go(&mut p, true); // override playing
        assert_eq!(upcoming(&p), [ids[1], ids[2]]);
    }

    #[test]
    fn loop_track_repeats_only_when_the_track_ends_by_itself() {
        let (mut p, ids) = player_with(&["a", "b"]);
        p.set_loop_mode(LoopMode::Track);
        start(&mut p);
        assert_eq!(go(&mut p, true), Some(ids[0]));
        assert!(p.history.is_empty(), "a repeat is not history");
        assert_eq!(
            go(&mut p, false),
            Some(ids[1]),
            "manual next skips the loop"
        );
    }

    #[test]
    fn loop_queue_wraps_around() {
        let (mut p, ids) = player_with(&["a", "b"]);
        p.set_loop_mode(LoopMode::Queue);
        start(&mut p);
        assert_eq!(go(&mut p, true), Some(ids[1]));
        assert_eq!(go(&mut p, true), Some(ids[0]));
    }

    #[test]
    fn stale_track_end_is_ignored() {
        let (mut p, ids) = player_with(&["a", "b"]);
        start(&mut p);
        p.playing_song.as_mut().unwrap().token = 7;
        p.on_track_ended(3);
        assert_eq!(p.playing_song.as_ref().unwrap().song_id, ids[0]);
    }

    /// Plays real files through the real output, muted: seeks near the end
    /// of a track and checks the next one takes over through the preload.
    ///
    /// `cargo test -- --ignored gapless_handoff --nocapture`
    #[test]
    #[ignore]
    fn gapless_handoff() {
        let _env = crate::orchestra::indexer::cache_env_lock();
        let cache = std::env::temp_dir().join(format!("orchestre-audio-{}", std::process::id()));
        // SAFETY: set before anything reads the environment.
        unsafe { std::env::set_var("XDG_CACHE_HOME", &cache) };
        let root = dirs::home_dir().unwrap().join("Music");
        let collection =
            crate::orchestra::indexer::build_collection(&[root], &MusicCollection::new(), |_| {});
        let mut songs: Vec<&Song> = collection
            .songs
            .values()
            .filter(|s| s.duration > Duration::from_secs(10))
            .collect();
        songs.sort_by_key(|s| s.file_path.clone());
        let (first, second) = (songs[0].clone(), songs[1].clone());

        let mut orchestra = Orchestra::new();
        orchestra.collection = collection.clone();
        let (mut p, _tx) = MusicPlayer::new();
        p.orchestra = Some(Arc::new(orchestra));
        p.enqueue(first.id);
        p.enqueue(second.id);

        p.handle_cmd(GlobalPlayerCmd::Play);
        p.set_volume(0.0);
        assert_eq!(p.playing_song.as_ref().unwrap().song_id, first.id);
        p.seek(first.duration - Duration::from_secs(2));

        let deadline = std::time::Instant::now() + Duration::from_secs(8);
        let mut handed_off = false;
        while std::time::Instant::now() < deadline {
            if let Ok(cmd) = p.rx.recv_timeout(HEARTBEAT) {
                let ended = matches!(cmd, GlobalPlayerCmd::TrackEnded { .. });
                p.handle_cmd(cmd);
                if ended {
                    handed_off = true;
                    break;
                }
            }
            p.preload_if_due();
        }

        assert!(handed_off, "first track never ended");
        let ps = p.playing_song.as_ref().expect("second track playing");
        assert_eq!(ps.song_id, second.id);
        assert!(p.preloaded.is_none(), "preload was consumed");
        std::thread::sleep(Duration::from_millis(600));
        let pos = p.elapsed();
        eprintln!("second track position 600ms after handoff: {pos:?}");
        assert!(pos > Duration::from_millis(300) && pos < Duration::from_secs(2));
        assert!(p.is_playing());

        p.stop();
        let _ = std::fs::remove_dir_all(&cache);
    }
}
