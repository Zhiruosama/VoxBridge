use super::*;
use std::sync::atomic::{AtomicU16, AtomicU8};

const INACTIVE: u8 = 0;
const PLAYING: u8 = 1;
const PAUSED: u8 = 2;

#[derive(Default)]
pub(super) struct PlaybackControl {
    state: AtomicU8,
    send_volume: Option<AtomicU16>,
}

impl PlaybackControl {
    pub fn new(send_volume: Option<u16>) -> Self {
        Self {
            send_volume: send_volume.map(AtomicU16::new),
            ..Self::default()
        }
    }

    pub fn set_send_volume(&self, volume: u16) {
        if let Some(current) = &self.send_volume {
            current.store(volume, Ordering::Relaxed);
        }
    }

    pub fn toggle(&self) {
        let state = self.state.load(Ordering::SeqCst);
        let next = match state {
            PLAYING => PAUSED,
            PAUSED => PLAYING,
            _ => return,
        };
        // Toggle calls are serialized by SpeechState. A concurrent finish wins.
        let _ = self
            .state
            .compare_exchange(state, next, Ordering::SeqCst, Ordering::SeqCst);
    }

    pub fn session(&self) -> PlaybackSession<'_> {
        PlaybackSession {
            control: self,
            last_update: Instant::now(),
            applied_volume: default_send_volume(),
            elapsed: Duration::ZERO,
        }
    }
}

pub(super) struct PlaybackSession<'a> {
    control: &'a PlaybackControl,
    applied_volume: u16,
    last_update: Instant,
    elapsed: Duration,
}

impl PlaybackSession<'_> {
    pub fn start(&self, channel: &tauri::ipc::Channel<SpeechProgress>, id: &str) {
        self.control.state.store(PLAYING, Ordering::SeqCst);
        progress(channel, id, "playing");
    }

    pub fn apply_send_volume(&mut self, player: &Player, monitor: &mut monitor::LocalMonitor) {
        let Some(volume) = &self.control.send_volume else {
            return;
        };
        let volume = volume.load(Ordering::Relaxed);
        if volume != self.applied_volume {
            self.applied_volume = volume;
            let gain = f32::from(volume) / f32::from(default_send_volume());
            player.set_volume(gain);
            monitor.set_volume(gain);
        }
    }

    pub fn update(
        &mut self,
        player: &Player,
        monitor: &mut monitor::LocalMonitor,
        channel: &tauri::ipc::Channel<SpeechProgress>,
        id: &str,
    ) -> bool {
        self.apply_send_volume(player, monitor);
        // Charge the interval to the playback state the worker applied last time.
        let now = Instant::now();
        let was_paused = player.is_paused();
        if !was_paused {
            self.elapsed += now.duration_since(self.last_update);
        }
        self.last_update = now;
        let paused = self.control.state.load(Ordering::SeqCst) == PAUSED;
        if paused != was_paused {
            set_paused(player, paused);
            monitor.set_paused(paused);
            progress(
                channel,
                id,
                if paused { "playbackPaused" } else { "playing" },
            );
        }
        paused
    }

    pub fn elapsed(&self) -> Duration {
        self.elapsed
    }
}

impl Drop for PlaybackSession<'_> {
    fn drop(&mut self) {
        self.control.state.store(INACTIVE, Ordering::SeqCst);
    }
}

pub(super) fn set_paused(player: &Player, paused: bool) {
    if paused {
        player.pause();
    } else {
        player.play();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::num::{NonZeroU16, NonZeroU32};

    #[test]
    fn pause_holds_buffered_and_chunked_samples_and_ignores_stale_requests() {
        for block_size in [9_600, 3_200] {
            let state = SpeechState::default();
            let job = state.begin("current").unwrap();
            let (player, mut output) = Player::new();
            let mut monitor =
                monitor::LocalMonitor::new(None, job.active.monitor.clone(), "send".into());
            let channel = tauri::ipc::Channel::new(|_| Ok(()));
            let expected: Vec<_> = (1..=9_600).map(|sample| sample as f32 / 10_000.0).collect();
            for block in expected.chunks(block_size) {
                player.append(SamplesBuffer::new(
                    NonZeroU16::MIN,
                    NonZeroU32::new(32_000).unwrap(),
                    block.to_vec(),
                ));
            }
            let mut session = job.active.playback.session();
            state.toggle_playback(None).unwrap();
            assert!(!session.update(&player, &mut monitor, &channel, "current"));
            session.start(&channel, "current");
            state.toggle_playback(Some("old")).unwrap();
            assert!(!session.update(&player, &mut monitor, &channel, "current"));
            let mut actual = Vec::new();
            for samples in [1_010, 2_500] {
                actual.extend(
                    output
                        .by_ref()
                        .take(samples)
                        .filter(|&sample| sample != 0.0),
                );
                state.toggle_playback(Some("current")).unwrap();
                assert!(session.update(&player, &mut monitor, &channel, "current"));
                actual.extend(output.by_ref().take(320).filter(|&sample| sample != 0.0));
                let position = player.get_pos();
                let elapsed = session.elapsed();
                let silence: Vec<_> = output.by_ref().take(32_000).collect();
                assert_eq!(silence, vec![0.0; 32_000]);
                assert!(session.update(&player, &mut monitor, &channel, "current"));
                assert_eq!(session.elapsed(), elapsed);
                assert_eq!(player.get_pos(), position);
                assert!(!player.empty());
                state.toggle_playback(None).unwrap();
                assert!(!session.update(&player, &mut monitor, &channel, "current"));
            }
            let remaining = expected.len() - actual.len();
            actual.extend(output.filter(|&sample| sample != 0.0).take(remaining));
            assert_eq!(actual, expected);
        }
    }
}
