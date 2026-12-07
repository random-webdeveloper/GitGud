//! Profile pictures for commit authors, looked up by e-mail address.
//!
//! - GitHub noreply addresses (`12345+name@users.noreply.github.com`, or the
//!   older `name@users.noreply.github.com`) map straight to the GitHub
//!   avatar – no API call, only the picture is downloaded.
//! - Gravatar (opt-in in the settings, since it sends a hash of every
//!   author's e-mail to gravatar.com).
//! - Otherwise the caller shows initials.
//!
//! Pictures are cached in `<cache dir>/gitgud/avatars` (one week; a "no
//! picture" answer for a day) and loaded by a few background workers.

use gpui::{App, Global, Image, ImageFormat};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, SystemTime};

static GRAVATAR: AtomicBool = AtomicBool::new(false);

const WORKERS: usize = 4;
const IMAGE_TTL: Duration = Duration::from_secs(7 * 24 * 3600);
const MISS_TTL: Duration = Duration::from_secs(24 * 3600);

pub fn set_gravatar(on: bool) {
    GRAVATAR.store(on, Ordering::Relaxed);
}

enum Entry {
    Pending,
    Missing,
    Ready(Arc<Image>),
}

#[derive(Default)]
struct Avatars {
    map: HashMap<String, Entry>,
    queue: VecDeque<String>,
    running: usize,
}

impl Global for Avatars {}

/// Forget everything loaded so far (after the Gravatar setting changed).
pub fn reset(cx: &mut App) {
    if cx.has_global::<Avatars>() {
        let a = cx.global_mut::<Avatars>();
        a.map.clear();
        a.queue.clear();
    }
    cx.refresh_windows();
}

/// The picture for `email` if it has been loaded; otherwise starts loading
/// it in the background (windows are refreshed when it arrives).
pub fn get(email: &str, cx: &mut App) -> Option<Arc<Image>> {
    let key = email.trim().to_lowercase();
    if key.is_empty() {
        return None;
    }
    if !cx.has_global::<Avatars>() {
        cx.set_global(Avatars::default());
    }
    let a = cx.global_mut::<Avatars>();
    match a.map.get(&key) {
        Some(Entry::Ready(img)) => return Some(img.clone()),
        Some(_) => return None,
        None => {}
    }
    if source_url(&key).is_none() {
        a.map.insert(key, Entry::Missing);
        return None;
    }
    a.map.insert(key.clone(), Entry::Pending);
    a.queue.push_back(key);
    if a.running < WORKERS {
        a.running += 1;
        spawn_worker(cx);
    }
    None
}

fn spawn_worker(cx: &mut App) {
    cx.spawn(async move |cx| {
        loop {
            let next = cx
                .update(|cx| {
                    let a = cx.global_mut::<Avatars>();
                    let next = a.queue.pop_front();
                    if next.is_none() {
                        a.running -= 1;
                    }
                    next
                })
                .ok()
                .flatten();
            let Some(key) = next else { break };
            let k = key.clone();
            let image = cx.background_executor().spawn(async move { load(&k) }).await;
            let ready = image.is_some();
            let _ = cx.update(|cx| {
                let a = cx.global_mut::<Avatars>();
                // dropped by reset() meanwhile: the answer may be stale
                if matches!(a.map.get(&key), Some(Entry::Pending)) {
                    a.map.insert(key, image.map(Entry::Ready).unwrap_or(Entry::Missing));
                    if ready {
                        cx.refresh_windows();
                    }
                }
            });
        }
    })
    .detach();
}

/// Where the picture for a (lower-case) e-mail address comes from.
fn source_url(email: &str) -> Option<String> {
    if let Some(local) = email.strip_suffix("@users.noreply.github.com") {
        return Some(match local.split_once('+') {
            Some((id, _)) if !id.is_empty() && id.bytes().all(|b| b.is_ascii_digit()) => {
                format!("https://avatars.githubusercontent.com/u/{id}?s=64&v=4")
            }
            _ => format!("https://github.com/{local}.png?size=64"),
        });
    }
    if GRAVATAR.load(Ordering::Relaxed) {
        return Some(format!("https://gravatar.com/avatar/{}?s=64&d=404", hex_sha256(email)));
    }
    None
}

fn hex_sha256(s: &str) -> String {
    Sha256::digest(s.as_bytes()).iter().map(|b| format!("{b:02x}")).collect()
}

fn cache_dir() -> Option<PathBuf> {
    dirs::cache_dir().map(|d| d.join("gitgud").join("avatars"))
}

fn age(path: &PathBuf) -> Option<Duration> {
    let modified = std::fs::metadata(path).ok()?.modified().ok()?;
    Some(SystemTime::now().duration_since(modified).unwrap_or_default())
}

/// Blocking: cache, then network.
fn load(email: &str) -> Option<Arc<Image>> {
    let url = source_url(email)?;
    let name = hex_sha256(&url);
    let dir = cache_dir();
    let file = dir.as_ref().map(|d| d.join(&name));
    let miss = dir.as_ref().map(|d| d.join(format!("{name}.none")));

    let cached = file.as_ref().and_then(|f| Some((std::fs::read(f).ok()?, age(f)?)));
    if let Some((bytes, age)) = &cached {
        if *age < IMAGE_TTL {
            return to_image(bytes.clone());
        }
    }
    if miss.as_ref().and_then(age).is_some_and(|a| a < MISS_TTL) {
        return None;
    }
    match crate::accounts::fetch_image(&url) {
        Ok(Some(bytes)) if image_format_of(&bytes).is_some() => {
            if let (Some(d), Some(f)) = (&dir, &file) {
                let _ = std::fs::create_dir_all(d);
                let _ = std::fs::write(f, &bytes);
                if let Some(m) = &miss {
                    let _ = std::fs::remove_file(m);
                }
            }
            to_image(bytes)
        }
        Ok(_) => {
            // the address has no picture there
            if let (Some(d), Some(m)) = (&dir, &miss) {
                let _ = std::fs::create_dir_all(d);
                let _ = std::fs::write(m, b"");
                if let Some(f) = &file {
                    let _ = std::fs::remove_file(f);
                }
            }
            None
        }
        // offline: an old picture is better than none
        Err(_) => cached.and_then(|(bytes, _)| to_image(bytes)),
    }
}

fn to_image(bytes: Vec<u8>) -> Option<Arc<Image>> {
    let format = image_format_of(&bytes)?;
    Some(Arc::new(Image::from_bytes(format, bytes)))
}

pub fn image_format_of(bytes: &[u8]) -> Option<ImageFormat> {
    use ImageFormat::*;
    Some(match bytes {
        [0x89, b'P', b'N', b'G', ..] => Png,
        [0xFF, 0xD8, ..] => Jpeg,
        [b'G', b'I', b'F', ..] => Gif,
        [b'R', b'I', b'F', b'F', _, _, _, _, b'W', b'E', b'B', b'P', ..] => Webp,
        _ if bytes.starts_with(b"<svg") || bytes.starts_with(b"<?xml") => Svg,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn noreply_addresses() {
        set_gravatar(false);
        assert_eq!(
            source_url("12345+octo@users.noreply.github.com").as_deref(),
            Some("https://avatars.githubusercontent.com/u/12345?s=64&v=4")
        );
        assert_eq!(source_url("octo@users.noreply.github.com").as_deref(), Some("https://github.com/octo.png?size=64"));
        assert_eq!(source_url("someone@example.com"), None);
    }

    #[test]
    fn gravatar_hash() {
        // example from the Gravatar documentation
        assert_eq!(hex_sha256("myemailaddress@example.com"), "84059b07d4be67b806386c0aad8070a23f18836bbaae342275dc0a83414c32ee");
    }
}
