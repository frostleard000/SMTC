use crate::config::Config;
use std::sync::mpsc::Sender;
use std::time::{SystemTime, UNIX_EPOCH};
use windows::Foundation::TypedEventHandler;
use windows::Media::Control::{
    GlobalSystemMediaTransportControlsSession,
    GlobalSystemMediaTransportControlsSessionManager,
    GlobalSystemMediaTransportControlsSessionMediaProperties,
    GlobalSystemMediaTransportControlsSessionPlaybackStatus,
};
use windows::Storage::Streams::DataReader;
use windows::core::Result;

const WIN_TO_UNIX_EPOCH_TICKS: i64 = 116_444_736_000_000_000;

#[derive(Debug, Clone, Copy)]
pub enum WorkerMsg {
    SessionChanged,
    MediaUpdated,
    TimelineUpdated,
    AeUpdated,
    RefreshNow,
    LyricsSettingsUpdated,
    RestartRpc,
    Shutdown,
}

#[derive(Debug, Clone)]
pub struct MediaSnapshot {
    pub app_id: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    /// Для Discord RPC (секунды)
    pub timestamps: Option<(i64, i64)>,
    /// Для точной синхронизации текста: (start_unix_ms, duration_ms)
    pub timeline_ms: Option<(i64, i64)>,
    pub thumbnail_bytes: Option<Vec<u8>>,
}

struct SubscribedSession {
    session: GlobalSystemMediaTransportControlsSession,
    media_token: i64,
    playback_token: i64,
    timeline_token: i64,
}

impl SubscribedSession {
    fn unsubscribe(self) {
        let _ = self.session.RemoveMediaPropertiesChanged(self.media_token);
        let _ = self.session.RemovePlaybackInfoChanged(self.playback_token);
        let _ = self
            .session
            .RemoveTimelinePropertiesChanged(self.timeline_token);
    }
}

pub struct SmtcWatcher {
    manager: GlobalSystemMediaTransportControlsSessionManager,
    current_token: i64,
    sessions_token: i64,
    tracked: Option<SubscribedSession>,
    last_thumb_key: String,
    tx: Sender<WorkerMsg>,
}

impl SmtcWatcher {
    pub fn new(tx: Sender<WorkerMsg>) -> Result<Self> {
        let manager = GlobalSystemMediaTransportControlsSessionManager::RequestAsync()?.join()?;

        let tx_cur = tx.clone();
        let current_token = manager.CurrentSessionChanged(&TypedEventHandler::new(move |_, _| {
            let _ = tx_cur.send(WorkerMsg::SessionChanged);
            Ok(())
        }))?;

        let tx_all = tx.clone();
        let sessions_token = manager.SessionsChanged(&TypedEventHandler::new(move |_, _| {
            let _ = tx_all.send(WorkerMsg::SessionChanged);
            Ok(())
        }))?;

        Ok(Self {
            manager,
            current_token,
            sessions_token,
            tracked: None,
            last_thumb_key: String::new(),
            tx,
        })
    }

    pub fn read_current_media(
        &mut self,
        ignored_apps: &[String],
        fallback: bool,
    ) -> (Option<MediaSnapshot>, Option<String>) {
        if let Ok(cur) = self.manager.GetCurrentSession() {
            let app_id = cur
                .SourceAppUserModelId()
                .ok()
                .map(|s| s.to_string_lossy())
                .unwrap_or_default();
            let ignored = Config::is_app_ignored(ignored_apps, &app_id);

            if !ignored
                && let Some(snap) =
                    Self::extract_playing_snapshot(&cur, app_id.clone(), &mut self.last_thumb_key)
            {
                self.subscribe_to(&cur);
                return (Some(snap), None);
            }

            if ignored && !fallback {
                self.subscribe_to(&cur);
                return (None, Some(app_id));
            }
        }

        if fallback && let Ok(list) = self.manager.GetSessions() {
            let count = list.Size().unwrap_or(0);
            for i in 0..count {
                let Ok(sess) = list.GetAt(i) else {
                    continue;
                };
                let app_id = sess
                    .SourceAppUserModelId()
                    .ok()
                    .map(|s| s.to_string_lossy())
                    .unwrap_or_default();

                if Config::is_app_ignored(ignored_apps, &app_id) {
                    continue;
                }

                if let Some(snap) =
                    Self::extract_playing_snapshot(&sess, app_id, &mut self.last_thumb_key)
                {
                    self.subscribe_to(&sess);
                    return (Some(snap), None);
                }
            }
        }

        if let Ok(cur) = self.manager.GetCurrentSession() {
            self.subscribe_to(&cur);
        }
        (None, None)
    }

    fn subscribe_to(&mut self, session: &GlobalSystemMediaTransportControlsSession) {
        if self.tracked.as_ref().is_some_and(|t| &t.session == session) {
            return;
        }

        if let Some(old) = self.tracked.take() {
            old.unsubscribe();
        }

        let tx_media = self.tx.clone();
        let Ok(media_token) = session.MediaPropertiesChanged(&TypedEventHandler::new(move |_, _| {
            let _ = tx_media.send(WorkerMsg::MediaUpdated);
            Ok(())
        })) else {
            return;
        };

        let tx_play = self.tx.clone();
        let Ok(playback_token) =
            session.PlaybackInfoChanged(&TypedEventHandler::new(move |_, _| {
                let _ = tx_play.send(WorkerMsg::MediaUpdated);
                Ok(())
            }))
        else {
            let _ = session.RemoveMediaPropertiesChanged(media_token);
            return;
        };

        let tx_tl = self.tx.clone();
        let Ok(timeline_token) =
            session.TimelinePropertiesChanged(&TypedEventHandler::new(move |_, _| {
                let _ = tx_tl.send(WorkerMsg::TimelineUpdated);
                Ok(())
            }))
        else {
            let _ = session.RemoveMediaPropertiesChanged(media_token);
            let _ = session.RemovePlaybackInfoChanged(playback_token);
            return;
        };

        self.tracked = Some(SubscribedSession {
            session: session.clone(),
            media_token,
            playback_token,
            timeline_token,
        });
    }

    fn extract_playing_snapshot(
        session: &GlobalSystemMediaTransportControlsSession,
        app_id: String,
        last_thumb_key: &mut String,
    ) -> Option<MediaSnapshot> {
        let playback = session.GetPlaybackInfo().ok()?;
        let status = playback.PlaybackStatus().ok()?;
        if status != GlobalSystemMediaTransportControlsSessionPlaybackStatus::Playing {
            return None;
        }

        let props = session.TryGetMediaPropertiesAsync().ok()?.join().ok()?;
        let title = props.Title().ok()?.to_string_lossy();
        if title.trim().is_empty() {
            return None;
        }

        let artist = props
            .Artist()
            .ok()
            .map(|s| s.to_string_lossy())
            .unwrap_or_default();

        let album = props
            .AlbumTitle()
            .ok()
            .map(|s| s.to_string_lossy())
            .unwrap_or_default();

        let track_key = format!(
            "{}\0{}\0{}",
            app_id.to_lowercase(),
            artist.trim().to_lowercase(),
            title.trim().to_lowercase()
        );
        let thumbnail_bytes = if *last_thumb_key != track_key {
            *last_thumb_key = track_key;
            read_thumbnail_bytes(&props)
        } else {
            None
        };

        let timeline_ms = session.GetTimelineProperties().ok().and_then(|tl| {
            let end_ms = tl.EndTime().ok()?.whole_millis();
            let pos_ms = tl.Position().ok()?.whole_millis();
            if end_ms <= 0 || pos_ms < 0 || pos_ms > end_ms {
                return None;
            }

            let now_ms = now_unix_ms();
            let updated_ms = tl
                .LastUpdatedTime()
                .ok()
                .map(|dt| (dt.universal_time - WIN_TO_UNIX_EPOCH_TICKS) / 10_000)
                .filter(|&ms| ms > 0 && ms <= now_ms + 5_000)
                .unwrap_or(now_ms);

            let effective_pos_ms = pos_ms + (now_ms - updated_ms).max(0);
            let start_ms = if effective_pos_ms <= end_ms {
                updated_ms - pos_ms
            } else {
                now_ms - pos_ms
            };

            Some((start_ms, end_ms))
        });

        let timestamps = timeline_ms.map(|(start_ms, dur_ms)| (start_ms / 1000, (start_ms + dur_ms) / 1000));

        Some(MediaSnapshot {
            app_id,
            title,
            artist,
            album,
            timestamps,
            timeline_ms,
            thumbnail_bytes,
        })
    }
}

fn read_thumbnail_bytes(
    props: &GlobalSystemMediaTransportControlsSessionMediaProperties,
) -> Option<Vec<u8>> {
    let thumb_ref = props.Thumbnail().ok()?;
    let stream = thumb_ref.OpenReadAsync().ok()?.join().ok()?;
    let size = stream.Size().ok()? as usize;
    if size == 0 || size > 5 * 1024 * 1024 {
        return None;
    }
    let input = stream.GetInputStreamAt(0).ok()?;
    let reader = DataReader::CreateDataReader(&input).ok()?;
    let loaded = reader.LoadAsync(size as u32).ok()?.join().ok()? as usize;
    if loaded == 0 {
        return None;
    }
    let mut buf = vec![0u8; loaded];
    reader.ReadBytes(&mut buf).ok()?;
    Some(buf)
}

impl Drop for SmtcWatcher {
    fn drop(&mut self) {
        if let Some(old) = self.tracked.take() {
            old.unsubscribe();
        }
        let _ = self.manager.RemoveCurrentSessionChanged(self.current_token);
        let _ = self.manager.RemoveSessionsChanged(self.sessions_token);
    }
}

pub fn now_unix_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}