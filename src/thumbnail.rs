//! Low-memory thumbnail scheduling for currently visible file cells.
//! Two parallel decoders run at a time; stale requests are dropped when scrolling.

use crate::{filesystem::Entry, preview};
use eframe::egui;
use image::ImageEncoder;
use std::{
    collections::{HashMap, VecDeque},
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
        mpsc::{self, Receiver, Sender, SyncSender, TrySendError},
    },
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

// Keep a working set of decoded thumbnails across visible cells and nearby
// scroll positions while still bounding GPU/CPU memory usage.
const MAX_CACHED: usize = 192;
const MAX_PENDING: usize = 48;
const WORKER_COUNT: usize = 2;
const MAX_DISK_CACHE_PNG_BYTES: u64 = 256 * 1024;
const MAX_DISK_CACHE_DIMENSION: u32 = 512;
const MAX_DISK_CACHE_BYTES: u64 = 64 * 1024 * 1024;
const MAX_DISK_CACHE_FILES: usize = 1500;
const MAX_NETWORK_IMAGE_BYTES: u64 = 50 * 1024 * 1024;
const IDLE_TEXTURE_RETENTION: Duration = Duration::from_secs(5);
// Decoder threads are expensive to create and retain stack address space.
// Reuse bounded workers while browsing images, then release them after idle.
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
        let is_video = preview::video_thumbnail_extension(&ext);
        let is_image = entry.kind() == "Image";
        let supported = is_image || ext == "pdf" || is_video;
        if !supported {
            return None;
        }
        if crate::dir_watch::is_network_mount(&entry.path)
            && (is_video || (is_image && entry.size > MAX_NETWORK_IMAGE_BYTES))
        {
            return None;
        }
        Some(Self {
            path: entry.path.clone(),
            size: entry.size,
            modified: entry.modified,
        })
    }
}

fn fnv1a_update(hash: &mut u64, bytes: &[u8]) {
    const FNV_PRIME: u64 = 0x0000_0100_0000_01b3;
    for &byte in bytes {
        *hash ^= u64::from(byte);
        *hash = hash.wrapping_mul(FNV_PRIME);
    }
}

fn cache_key_hash(key: &Key) -> u64 {
    const FNV_OFFSET_BASIS: u64 = 0xcbf2_9ce4_8422_2325;
    let mut hash = FNV_OFFSET_BASIS;
    let path_bytes = key.path.as_os_str().as_encoded_bytes();
    fnv1a_update(&mut hash, &(path_bytes.len() as u64).to_le_bytes());
    fnv1a_update(&mut hash, path_bytes);
    fnv1a_update(&mut hash, &key.size.to_le_bytes());
    match key.modified {
        None => fnv1a_update(&mut hash, &[0]),
        Some(modified) => match modified.duration_since(UNIX_EPOCH) {
            Ok(duration) => {
                fnv1a_update(&mut hash, &[1]);
                fnv1a_update(&mut hash, &duration.as_secs().to_le_bytes());
                fnv1a_update(&mut hash, &duration.subsec_nanos().to_le_bytes());
            }
            Err(error) => {
                let duration = error.duration();
                fnv1a_update(&mut hash, &[2]);
                fnv1a_update(&mut hash, &duration.as_secs().to_le_bytes());
                fnv1a_update(&mut hash, &duration.subsec_nanos().to_le_bytes());
            }
        },
    }
    hash
}

fn cache_filename(key: &Key) -> String {
    format!("{:016x}.png", cache_key_hash(key))
}

fn disk_cache_dir() -> Option<PathBuf> {
    if cfg!(test) || std::env::var_os("RICEFIELD_DISABLE_DISK_THUMB_CACHE").is_some() {
        return None;
    }
    let base = std::env::var_os("XDG_CACHE_HOME")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .or_else(|| {
            std::env::var_os("HOME")
                .filter(|value| !value.is_empty())
                .map(|home| PathBuf::from(home).join(".cache"))
        })?;
    Some(base.join("ricefield").join("thumbnails"))
}

fn read_disk_cache(cache_dir: &Path, key: &Key) -> Option<preview::Thumbnail> {
    let path = cache_dir.join(cache_filename(key));
    let file = File::open(&path).ok()?;
    if !file.metadata().ok()?.is_file() {
        return None;
    }
    let mut bytes = Vec::new();
    file.take(MAX_DISK_CACHE_PNG_BYTES)
        .read_to_end(&mut bytes)
        .ok()?;
    let decoded = image::load_from_memory_with_format(&bytes, image::ImageFormat::Png).ok()?;
    let (width, height) = (decoded.width(), decoded.height());
    if width == 0
        || height == 0
        || width > MAX_DISK_CACHE_DIMENSION
        || height > MAX_DISK_CACHE_DIMENSION
    {
        return None;
    }
    let rgba = decoded.into_rgba8();
    let (width, height) = rgba.dimensions();
    Some(preview::Thumbnail {
        rgba: rgba.into_raw(),
        width: width as usize,
        height: height as usize,
    })
}

fn write_disk_cache(cache_dir: &Path, key: &Key, thumb: &preview::Thumbnail) {
    let Ok(width) = u32::try_from(thumb.width) else {
        return;
    };
    let Ok(height) = u32::try_from(thumb.height) else {
        return;
    };
    if width == 0 || height == 0 {
        return;
    }
    let mut png_bytes = Vec::new();
    let encoder = image::codecs::png::PngEncoder::new(&mut png_bytes);
    if encoder
        .write_image(&thumb.rgba, width, height, image::ExtendedColorType::Rgba8)
        .is_err()
    {
        return;
    }
    if png_bytes.len() as u64 > MAX_DISK_CACHE_PNG_BYTES {
        return;
    }
    if fs::create_dir_all(cache_dir).is_err() {
        return;
    }
    static TMP_SEQ: AtomicU64 = AtomicU64::new(0);
    let hex = format!("{:016x}", cache_key_hash(key));
    let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp_path = cache_dir.join(format!("{hex}.{}.{seq}.tmp", std::process::id()));
    let final_path = cache_dir.join(format!("{hex}.png"));
    let Ok(mut file) = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&tmp_path)
    else {
        return;
    };
    if file.write_all(&png_bytes).is_err() {
        drop(file);
        let _ = fs::remove_file(&tmp_path);
        return;
    }
    drop(file);
    if fs::rename(&tmp_path, &final_path).is_err() {
        let _ = fs::remove_file(&tmp_path);
    }
}

fn prune_disk_cache(dir: &Path, max_bytes: u64, max_files: usize) {
    let Ok(read_dir) = fs::read_dir(dir) else {
        return;
    };
    let mut files: Vec<(PathBuf, u64, SystemTime)> = Vec::new();
    let mut total_bytes: u64 = 0;
    for entry in read_dir.flatten() {
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some("png") {
            continue;
        }
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        if !meta.is_file() {
            continue;
        }
        let size = meta.len();
        let modified = meta.modified().unwrap_or(UNIX_EPOCH);
        total_bytes = total_bytes.saturating_add(size);
        files.push((path, size, modified));
    }
    if files.len() <= max_files && total_bytes <= max_bytes {
        return;
    }
    files.sort_by_key(|(_, _, modified)| *modified);
    let mut remaining = files.len();
    for (path, size, _) in files {
        if remaining <= max_files && total_bytes <= max_bytes {
            break;
        }
        if fs::remove_file(&path).is_ok() {
            remaining = remaining.saturating_sub(1);
            total_bytes = total_bytes.saturating_sub(size);
        }
    }
}

fn spawn_disk_cache_prune_once() {
    static PRUNE_ONCE: std::sync::Once = std::sync::Once::new();
    PRUNE_ONCE.call_once(|| {
        if let Some(dir) = disk_cache_dir() {
            let _ = thread::Builder::new()
                .name("ricefield-thumb-prune".into())
                .spawn(move || {
                    prune_disk_cache(&dir, MAX_DISK_CACHE_BYTES, MAX_DISK_CACHE_FILES);
                });
        }
    });
}

fn decode_thumbnail(key: &Key, cache_dir: Option<&Path>) -> Option<preview::Thumbnail> {
    if let Some(dir) = cache_dir
        && let Some(cached) = read_disk_cache(dir, key)
    {
        return Some(cached);
    }
    // Malformed image decoders must never wedge the queue.
    let result = std::panic::catch_unwind(|| preview::thumbnail(&key.path).ok().flatten())
        .ok()
        .flatten();
    if let (Some(thumb), Some(dir)) = (&result, cache_dir) {
        write_disk_cache(dir, key, thumb);
    }
    result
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
    active: Vec<Key>,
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
            active: Vec::new(),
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
        spawn_disk_cache_prune_once();
        Self::spawn_worker_with_timeout(self.sender.clone(), IDLE_WORKER_RETENTION)
    }

    fn spawn_worker_with_timeout(
        results: Sender<ResultMessage>,
        idle_timeout: Duration,
    ) -> SyncSender<Key> {
        let (requests, incoming) = mpsc::sync_channel::<Key>(WORKER_COUNT);
        let incoming = Arc::new(Mutex::new(incoming));
        for index in 0..WORKER_COUNT {
            let incoming = Arc::clone(&incoming);
            let results = results.clone();
            thread::Builder::new()
                .name(format!("ricefield-thumbnail-{index}"))
                .spawn(move || {
                    loop {
                        let received = {
                            let Ok(guard) = incoming.lock() else {
                                break;
                            };
                            guard.recv_timeout(idle_timeout)
                        };
                        let Ok(key) = received else {
                            break;
                        };
                        let cache_dir = disk_cache_dir();
                        let result = decode_thumbnail(&key, cache_dir.as_deref());
                        if results.send(ResultMessage { key, result }).is_err() {
                            break;
                        }
                    }
                })
                .expect("Cannot start thumbnail decoder");
        }
        requests
    }

    fn submit(&mut self, key: Key) -> bool {
        if self.request_sender.is_none() {
            self.request_sender = Some(self.spawn_worker());
        }
        // The decoders may have retired after being idle. Reopen the bounded
        // channel once; never block the egui event loop on a worker.
        for attempt in 0..2 {
            let result = self
                .request_sender
                .as_ref()
                .expect("thumbnail request sender")
                .try_send(key.clone());
            match result {
                Ok(()) => {
                    self.active.push(key);
                    return true;
                }
                Err(TrySendError::Full(_)) => {
                    self.pending.push_front(key);
                    return false;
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
                    return false;
                }
            }
        }
        false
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
        if self.active.contains(&key) {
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
        !self.active.is_empty() || !self.pending.is_empty()
    }

    pub fn poll(&mut self, context: &egui::Context) {
        while let Ok(message) = self.receiver.try_recv() {
            let Some(pos) = self.active.iter().position(|active| active == &message.key) else {
                continue;
            };
            self.active.swap_remove(pos);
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
        while self.active.len() < WORKER_COUNT {
            let Some(key) = self.pending.pop_front() else {
                break;
            };
            if !self.submit(key) {
                break;
            }
        }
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
            manager.active.push(key.clone());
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
        assert!(!manager.active.is_empty());

        let context = egui::Context::default();
        let deadline = Instant::now() + Duration::from_secs(3);
        while !manager.active.is_empty() && Instant::now() < deadline {
            manager.poll(&context);
            thread::sleep(Duration::from_millis(5));
        }
        assert!(manager.active.is_empty(), "worker must send a completion");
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

    #[test]
    fn disk_cache_roundtrip_serves_cached_png_without_redecoding() {
        assert!(disk_cache_dir().is_none());

        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "ricefield-thumb-cache-test-{}-{nonce}",
            std::process::id()
        ));
        let cache_dir = root.join("cache");
        fs::create_dir_all(&root).unwrap();

        let source_path = root.join("sample.png");
        fs::write(&source_path, include_bytes!("../assets/ricefield.png")).unwrap();
        let meta = fs::metadata(&source_path).unwrap();
        let key = Key {
            path: source_path.clone(),
            size: meta.len(),
            modified: meta.modified().ok(),
        };

        let first = decode_thumbnail(&key, Some(&cache_dir)).expect("decode source image");
        assert!(first.width > 0 && first.width <= 108);
        assert!(first.height > 0 && first.height <= 108);

        let cached_file = cache_dir.join(cache_filename(&key));
        assert!(cached_file.is_file(), "cached PNG must be written");
        let entries: Vec<_> = fs::read_dir(&cache_dir)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(entries, vec![cache_filename(&key)]);

        // Remove the original file so only the disk cache can satisfy the request.
        fs::remove_file(&source_path).unwrap();
        let second = decode_thumbnail(&key, Some(&cache_dir)).expect("load from disk cache");
        assert_eq!(second.width, first.width);
        assert_eq!(second.height, first.height);
        assert_eq!(second.rgba, first.rgba);

        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn prune_disk_cache_evicts_oldest_files_to_stay_within_budget() {
        let root =
            std::env::temp_dir().join(format!("ricefield-thumb-prune-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        for i in 0..4 {
            fs::write(root.join(format!("t{i}.png")), vec![i as u8; 100]).unwrap();
            std::thread::sleep(Duration::from_millis(15));
        }
        prune_disk_cache(&root, 250, 10);
        let mut names: Vec<_> = fs::read_dir(&root)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        assert_eq!(names, vec!["t2.png", "t3.png"]);

        prune_disk_cache(&root, 10_000, 1);
        let remaining: Vec<_> = fs::read_dir(&root)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(remaining, vec!["t3.png"]);
        let _ = fs::remove_dir_all(&root);
    }
}
