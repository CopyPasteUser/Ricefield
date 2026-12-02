//! Low-memory thumbnail scheduling for currently visible file cells.
//! Only one decoder runs at a time; stale requests are dropped when scrolling.

use crate::{filesystem::Entry, preview};
use eframe::egui;
use std::{
    collections::{HashMap, VecDeque},
    path::PathBuf,
    sync::mpsc::{self, Receiver, Sender, SyncSender, TrySendError},
    thread,
    time::{Duration, Instant, SystemTime},
};

// Keep roughly one viewport of decoded thumbnails. Each 108x108 image can
// occupy multiple CPU/GPU copies; a larger LRU provides little scrolling
// benefit but retains textures after leaving an image-heavy directory.
const MAX_CACHED: usize = 48;
const MAX_PENDING: usize = 48;
const IDLE_TEXTURE_RETENTION: Duration = Duration::from_secs(5);
// Decoder threads are expensive to create and retain stack address space.
// Reuse one bounded worker while browsing images, then release it after idle.
const IDLE_WORKER_RETENTION: Duration = Duration::from_secs(15);

#[derive(Clone, Debug, Eq, Hash, PartialEq)]
struct Key {
    path: PathBuf,
    size: u64,
    modified: Option<SystemTime>,
}

impl Key {
    fn from_entry(entry: &Entry) -> Option<Self> {
        if entry.is_dir || entry.is_symlink {
            return None;
        }
        let ext = entry
            .path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        let supported =
            entry.kind() == "Image" || ext == "pdf" || preview::video_thumbnail_extension(&ext);
        if !supported {
            return None;
        }
        Some(Self {
            path: entry.path.clone(),
            size: entry.size,
            modified: entry.modified,
        })
    }
}

struct Cached {
    texture: Option<egui::TextureHandle>,
    touched: u64,
}

struct ResultMessage {
    key: Key,
    result: Option<preview::Thumbnail>,
}

pub struct ThumbnailManager {
    cache: HashMap<Key, Cached>,
    pending: VecDeque<Key>,
    active: Option<Key>,
    tick: u64,
    last_requested: Instant,
    sender: Sender<ResultMessage>,
    receiver: Receiver<ResultMessage>,
    request_sender: Option<SyncSender<Key>>,
}

impl Default for ThumbnailManager {
    fn default() -> Self {
        let (sender, receiver) = mpsc::channel();
        Self {
            cache: HashMap::new(),
            pending: VecDeque::new(),
            active: None,
            tick: 0,
            last_requested: Instant::now(),
            sender,
            receiver,
            request_sender: None,
        }
    }
}

impl ThumbnailManager {
    fn spawn_worker(&self) -> SyncSender<Key> {
        Self::spawn_worker_with_timeout(self.sender.clone(), IDLE_WORKER_RETENTION)
    }

    fn spawn_worker_with_timeout(
        results: Sender<ResultMessage>,
        idle_timeout: Duration,
    ) -> SyncSender<Key> {
        let (requests, incoming) = mpsc::sync_channel::<Key>(1);
        thread::Builder::new()
            .name("ricefield-thumbnail".into())
            .spawn(move || {
                while let Ok(key) = incoming.recv_timeout(idle_timeout) {
                    // Malformed image decoders must never wedge the queue.
                    let result =
                        std::panic::catch_unwind(|| preview::thumbnail(&key.path).ok().flatten())
                            .ok()
                            .flatten();
                    if results.send(ResultMessage { key, result }).is_err() {
                        break;
                    }
                }
            })
            .expect("Cannot start thumbnail decoder");
        requests
    }

    fn submit(&mut self, key: Key) {
        if self.request_sender.is_none() {
            self.request_sender = Some(self.spawn_worker());
        }
        // The decoder may have retired after being idle. Reopen the bounded
        // channel once; never block the egui event loop on a worker.
        for attempt in 0..2 {
            let result = self
                .request_sender
                .as_ref()
                .expect("thumbnail request sender")
                .try_send(key.clone());
            match result {
                Ok(()) => {
                    self.active = Some(key);
                    return;
                }
                Err(TrySendError::Full(_)) => {
                    self.pending.push_front(key);
                    return;
                }
                Err(TrySendError::Disconnected(_)) if attempt == 0 => {
                    self.request_sender = Some(self.spawn_worker());
                }
                Err(TrySendError::Disconnected(_)) => {
                    // Keep the existing negative cache semantics if a worker
                    // cannot receive after a restart, rather than spin.
                    self.tick = self.tick.wrapping_add(1);
                    self.cache.insert(
                        key,
                        Cached {
                            texture: None,
                            touched: self.tick,
                        },
                    );
                    return;
                }
            }
        }
    }
    /// Cached negative results prevent a corrupt image being decoded every frame.
    pub fn request(&mut self, entry: &Entry) -> Option<(egui::TextureId, egui::Vec2)> {
        let key = Key::from_entry(entry)?;
        self.last_requested = Instant::now();
        self.tick = self.tick.wrapping_add(1);
        if let Some(cached) = self.cache.get_mut(&key) {
            cached.touched = self.tick;
            return cached
                .texture
                .as_ref()
                .map(|texture| (texture.id(), texture.size_vec2()));
        }
        if self.active.as_ref() == Some(&key) {
            return None;
        }
        if let Some(index) = self.pending.iter().position(|pending| pending == &key) {
            self.pending.remove(index);
        }
        self.pending.push_front(key);
        self.pending.truncate(MAX_PENDING);
        None
    }

    pub fn clear_pending(&mut self) {
        self.pending.clear();
    }

    /// Release GPU/CPU image textures after the user leaves image-heavy views.
    /// A short grace period keeps quick navigation and view toggles responsive.
    pub fn release_idle_cache(&mut self) {
        self.release_idle_cache_at(Instant::now());
    }

    fn release_idle_cache_at(&mut self, now: Instant) {
        if now.duration_since(self.last_requested) >= IDLE_TEXTURE_RETENTION {
            self.cache.clear();
            self.pending.clear();
        }
    }

    pub fn has_pending(&self) -> bool {
        self.active.is_some() || !self.pending.is_empty()
    }

    pub fn poll(&mut self, context: &egui::Context) {
        while let Ok(message) = self.receiver.try_recv() {
            if self.active.as_ref() != Some(&message.key) {
                continue;
            }
            self.active = None;
            self.tick = self.tick.wrapping_add(1);
            let texture = message.result.map(|image| {
                let pixels = egui::ColorImage::from_rgba_unmultiplied(
                    [image.width, image.height],
                    &image.rgba,
                );
                context.load_texture("rice-thumbnail", pixels, egui::TextureOptions::LINEAR)
            });
            if self.cache.len() >= MAX_CACHED
                && let Some(oldest) = self.cache.iter().min_by_key(|(_, value)| value.touched)
            {
                let key = oldest.0.clone();
                self.cache.remove(&key);
            }
            self.cache.insert(
                message.key,
                Cached {
                    texture,
                    touched: self.tick,
                },
            );
        }
    }

    pub fn dispatch(&mut self) {
        if self.active.is_some() {
            return;
        }
        let Some(key) = self.pending.pop_front() else {
            return;
        };
        self.submit(key);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn image(name: &str) -> Entry {
        Entry {
            path: PathBuf::from(name),
            is_dir: false,
            is_symlink: false,
            size: 1,
            modified: None,
        }
    }

    #[test]
    fn pending_is_bounded_and_newly_visible_images_take_priority() {
        let mut manager = ThumbnailManager::default();
        for index in 0..500 {
            manager.request(&image(&format!("{index}.png")));
        }
        assert_eq!(manager.pending.len(), MAX_PENDING);
        assert_eq!(
            manager.pending.front().unwrap().path,
            PathBuf::from("499.png")
        );
        assert_eq!(
            manager.pending.back().unwrap().path,
            PathBuf::from("452.png")
        );
        manager.request(&image("485.png"));
        assert_eq!(manager.pending.len(), MAX_PENDING);
        assert_eq!(
            manager.pending.front().unwrap().path,
            PathBuf::from("485.png")
        );
        manager.clear_pending();
        assert!(!manager.has_pending());
    }

    #[test]
    fn folder_and_links_do_not_request_image_decoding() {
        let mut manager = ThumbnailManager::default();
        let mut entry = image("file.png");
        entry.is_dir = true;
        manager.request(&entry);
        entry.is_dir = false;
        entry.is_symlink = true;
        manager.request(&entry);
        assert!(!manager.has_pending());
    }

    #[test]
    fn completed_thumbnails_evict_old_entries_at_the_memory_budget() {
        let mut manager = ThumbnailManager::default();
        let context = egui::Context::default();
        for index in 0..MAX_CACHED + 10 {
            let key = Key::from_entry(&image(&format!("{index}.png"))).unwrap();
            manager.active = Some(key.clone());
            manager
                .sender
                .send(ResultMessage { key, result: None })
                .unwrap();
            manager.poll(&context);
            assert!(manager.cache.len() <= MAX_CACHED);
        }
        assert_eq!(manager.cache.len(), MAX_CACHED);
        assert!(
            !manager
                .cache
                .contains_key(&Key::from_entry(&image("0.png")).unwrap())
        );
        assert!(
            manager.cache.contains_key(
                &Key::from_entry(&image(&format!("{}.png", MAX_CACHED + 9))).unwrap()
            )
        );
    }

    #[test]
    fn lazy_worker_uses_one_bounded_channel_and_retires_after_idle() {
        let mut manager = ThumbnailManager::default();
        assert!(
            manager.request_sender.is_none(),
            "idle UI must not create a decoder"
        );

        let missing = image("/tmp/ricefield-thumbnail-worker-no-such-file.png");
        manager.request(&missing);
        manager.dispatch();
        assert!(manager.active.is_some());

        let context = egui::Context::default();
        let deadline = Instant::now() + Duration::from_secs(3);
        while manager.active.is_some() && Instant::now() < deadline {
            manager.poll(&context);
            thread::sleep(Duration::from_millis(5));
        }
        assert!(manager.active.is_none(), "worker must send a completion");
        assert!(
            manager
                .cache
                .contains_key(&Key::from_entry(&missing).unwrap())
        );
    }

    #[test]
    fn expired_worker_channel_disconnects_cleanly() {
        let (sender, receiver) = mpsc::channel();
        let requests =
            ThumbnailManager::spawn_worker_with_timeout(sender, Duration::from_millis(10));
        let deadline = Instant::now() + Duration::from_secs(2);
        while Instant::now() < deadline {
            match requests.try_send(Key {
                path: PathBuf::from("/tmp/not-a-file.png"),
                size: 1,
                modified: None,
            }) {
                Err(TrySendError::Disconnected(_)) => return,
                Ok(()) => {
                    let _ = receiver.recv_timeout(Duration::from_millis(100));
                }
                Err(TrySendError::Full(_)) => {}
            }
            thread::sleep(Duration::from_millis(15));
        }
        panic!("worker did not release its channel after idle");
    }

    #[test]
    fn thumbnail_textures_are_released_after_inactivity() {
        let mut manager = ThumbnailManager::default();
        let key = Key::from_entry(&image("old.png")).unwrap();
        manager.cache.insert(
            key,
            Cached {
                texture: None,
                touched: 1,
            },
        );
        let now = manager.last_requested;
        manager.release_idle_cache_at(now + IDLE_TEXTURE_RETENTION - Duration::from_millis(1));
        assert_eq!(manager.cache.len(), 1);
        manager.release_idle_cache_at(now + IDLE_TEXTURE_RETENTION);
        assert!(manager.cache.is_empty());
    }
}
