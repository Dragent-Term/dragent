//! Speech models on this computer: downloaded once, checked, deleted.

use std::collections::HashMap;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use sha2::{Digest, Sha256};

use crate::catalog::{Model, SILENCE};

#[derive(Clone, Debug, PartialEq)]
pub enum State {
    Missing,
    Downloading { done: u64, total: u64 },
    Ready,
    Failed(Problem),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Problem {
    /// The download could not finish; what came is kept for the next try.
    Network(String),
    /// What came is not the model.
    Damaged,
    NoSpace,
    Disk(String),
}

struct Download {
    cancel: Arc<AtomicBool>,
    done: u64,
}

#[derive(Default)]
struct Store {
    ready: HashMap<&'static str, bool>,
    downloads: HashMap<&'static str, Download>,
    failed: HashMap<&'static str, Problem>,
}

static STORE: LazyLock<Mutex<Store>> = LazyLock::new(Mutex::default);

fn store() -> MutexGuard<'static, Store> {
    STORE.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn folder() -> PathBuf {
    dragent_paths::home().join("speech").join("models")
}

fn path(model: &Model) -> PathBuf {
    folder().join(model.file_name())
}

/// The model's file, when it is here. A file has its name only once checked.
pub fn installed(model: &Model) -> Option<PathBuf> {
    let path = path(model);
    let whole = fs::metadata(&path).is_ok_and(|file| file.len() == model.size);
    whole.then_some(path)
}

pub(crate) fn silence() -> Option<PathBuf> {
    installed(&SILENCE)
}

/// Cheap enough to ask while drawing: the disk is looked at once a model.
pub fn state(model: &'static Model) -> State {
    let mut store = store();
    if let Some(download) = store.downloads.get(model.id) {
        return State::Downloading { done: download.done, total: model.size };
    }
    if let Some(problem) = store.failed.get(model.id) {
        return State::Failed(problem.clone());
    }
    let ready = *store.ready.entry(model.id).or_insert_with(|| installed(model).is_some());
    if ready { State::Ready } else { State::Missing }
}

/// Starts the download unless it runs already.
pub fn download(model: &'static Model) {
    let cancel = Arc::new(AtomicBool::new(false));
    {
        let mut store = store();
        if store.downloads.contains_key(model.id) {
            return;
        }
        store.failed.remove(model.id);
        store.downloads.insert(model.id, Download { cancel: cancel.clone(), done: 0 });
    }
    let spawned = std::thread::Builder::new()
        .name("speech-download".into())
        .spawn(move || {
            let result = fetch(&SILENCE, &folder(), &cancel, |_| {}).and_then(|()| {
                fetch(model, &folder(), &cancel, |done| {
                    if let Some(download) = store().downloads.get_mut(model.id) {
                        download.done = done;
                    }
                })
            });
            let mut store = store();
            store.downloads.remove(model.id);
            store.ready.remove(model.id);
            match result {
                Ok(()) => {}
                Err(_) if cancel.load(Ordering::Relaxed) => {}
                Err(problem) => {
                    log::warn!("[speech] {} download failed: {problem:?}", model.id);
                    store.failed.insert(model.id, problem);
                }
            }
        });
    if let Err(error) = spawned {
        let mut store = self::store();
        store.downloads.remove(model.id);
        store.failed.insert(model.id, Problem::Disk(error.to_string()));
    }
}

/// Stops the download and keeps what came, for later.
pub fn cancel(model: &Model) {
    if let Some(download) = store().downloads.get(model.id) {
        download.cancel.store(true, Ordering::Relaxed);
    }
}

pub fn forget_failure(model: &Model) {
    store().failed.remove(model.id);
}

/// Reads and writes the disk; not for the thread that draws.
pub fn delete(model: &Model) -> io::Result<()> {
    cancel(model);
    let path = path(model);
    let result = [partial(&path), path].iter().try_for_each(|path| match fs::remove_file(path) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    });
    let mut store = store();
    store.ready.remove(model.id);
    store.failed.remove(model.id);
    result
}

fn partial(path: &Path) -> PathBuf {
    path.with_extension("part")
}

const TRIES: u32 = 5;
const STALLED: Duration = Duration::from_secs(30);

fn fetch(
    model: &Model,
    folder: &Path,
    cancel: &AtomicBool,
    mut progress: impl FnMut(u64),
) -> Result<(), Problem> {
    let path = folder.join(model.file_name());
    if fs::metadata(&path).is_ok_and(|file| file.len() == model.size) {
        return Ok(());
    }
    fs::create_dir_all(folder).map_err(disk)?;
    let part = partial(&path);
    let mut hash = Sha256::new();
    let mut done = resume(&part, model.size, &mut hash).map_err(disk)?;
    let mut file = OpenOptions::new().create(true).append(true).open(&part).map_err(disk)?;
    let agent = ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(20))
        .timeout_read(STALLED)
        .build();
    let mut failures = 0;
    while done < model.size {
        progress(done);
        let before = done;
        let result = receive(&agent, model, &mut file, &mut hash, &mut done, cancel, &mut progress);
        if cancel.load(Ordering::Relaxed) {
            return Err(Problem::Network("cancelled".into()));
        }
        match result {
            Ok(()) => {}
            Err(Problem::Network(error)) => {
                failures = if done > before { 1 } else { failures + 1 };
                if failures >= TRIES {
                    return Err(Problem::Network(error));
                }
                let until = Instant::now() + Duration::from_secs(1 << failures);
                while Instant::now() < until && !cancel.load(Ordering::Relaxed) {
                    std::thread::sleep(Duration::from_millis(100));
                }
            }
            Err(problem) => return Err(problem),
        }
    }
    file.sync_all().map_err(disk)?;
    drop(file);
    if format!("{:x}", hash.finalize()) != model.sha256 {
        let _ = fs::remove_file(&part);
        return Err(Problem::Damaged);
    }
    fs::rename(&part, &path).map_err(disk)
}

/// Bytes a cancelled or cut download left, already counted into `hash`.
fn resume(part: &Path, size: u64, hash: &mut Sha256) -> io::Result<u64> {
    let Ok(mut file) = File::open(part) else {
        return Ok(0);
    };
    if file.metadata()?.len() > size {
        fs::remove_file(part)?;
        return Ok(0);
    }
    io::copy(&mut file, hash)
}

fn receive(
    agent: &ureq::Agent,
    model: &Model,
    file: &mut File,
    hash: &mut Sha256,
    done: &mut u64,
    cancel: &AtomicBool,
    progress: &mut impl FnMut(u64),
) -> Result<(), Problem> {
    let mut request = agent.get(&model.url());
    if *done > 0 {
        request = request.set("Range", &format!("bytes={done}-"));
    }
    let response = request.call().map_err(|error| Problem::Network(error.to_string()))?;
    if *done > 0 && response.status() != 206 {
        // The whole file came again; start over with it.
        file.set_len(0).map_err(disk)?;
        *hash = Sha256::new();
        *done = 0;
    }
    let mut body = response.into_reader();
    let mut buffer = vec![0u8; 256 * 1024];
    while !cancel.load(Ordering::Relaxed) {
        let count = body
            .read(&mut buffer)
            .map_err(|error| Problem::Network(error.to_string()))?;
        if count == 0 {
            if *done < model.size {
                return Err(Problem::Network("the connection closed early".into()));
            }
            return Ok(());
        }
        if *done + count as u64 > model.size {
            return Err(Problem::Damaged);
        }
        file.write_all(&buffer[..count]).map_err(disk)?;
        hash.update(&buffer[..count]);
        *done += count as u64;
        progress(*done);
    }
    Ok(())
}

fn disk(error: io::Error) -> Problem {
    if error.kind() == io::ErrorKind::StorageFull {
        Problem::NoSpace
    } else {
        Problem::Disk(error.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let folder = std::env::temp_dir().join(format!("dragent-speech-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir_all(&folder).unwrap();
        folder
    }

    #[test]
    fn a_cut_download_goes_on_where_it_stopped() {
        let folder = temp("resume");
        let part = folder.join("m.part");
        fs::write(&part, b"abc").unwrap();
        let mut hash = Sha256::new();
        assert_eq!(resume(&part, 6, &mut hash).unwrap(), 3);
        hash.update(b"def");
        assert_eq!(hash.finalize(), Sha256::digest(b"abcdef"));
        // Longer than the model: not its beginning.
        assert_eq!(resume(&part, 2, &mut Sha256::new()).unwrap(), 0);
        assert!(!part.exists());
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    #[ignore = "downloads from the internet"]
    fn a_model_downloads_resumes_and_is_checked() {
        let folder = temp("real");
        let name = SILENCE.file_name();
        let whole = AtomicBool::new(false);
        fetch(&SILENCE, &folder, &whole, |_| {}).unwrap();
        let bytes = fs::read(folder.join(&name)).unwrap();
        assert_eq!(bytes.len() as u64, SILENCE.size);
        fs::remove_file(folder.join(&name)).unwrap();
        let part = partial(&folder.join(&name));
        fs::write(&part, &bytes[..500_000]).unwrap();
        fetch(&SILENCE, &folder, &whole, |_| {}).unwrap();
        assert_eq!(fs::read(folder.join(&name)).unwrap(), bytes);
        fs::remove_file(folder.join(&name)).unwrap();
        fs::write(&part, vec![0u8; 500_000]).unwrap();
        assert_eq!(fetch(&SILENCE, &folder, &whole, |_| {}), Err(Problem::Damaged));
        assert!(!part.exists());
        fs::remove_dir_all(folder).unwrap();
    }
}
