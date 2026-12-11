mod baseline;
#[cfg(test)]
mod hook;
mod identity;
mod index;

use std::fs::File;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant, SystemTime};

use navo_core::paging::{ByteSource, LineIndex};

use crate::FileIdentity;
use baseline::Baseline;
use identity::Stamp;

pub use index::index_lines;

pub type IndexResult = Result<Option<LineIndex>, String>;

pub const PAGE_SIZE: usize = 64 * 1024;
pub const CACHE_PAGES: usize = 32;
pub const INDEX_PROGRESS_EVERY: u64 = 8 * 1024 * 1024;

const PAGE: u64 = PAGE_SIZE as u64;
const END_CHECK_EVERY: Duration = Duration::from_millis(250);
const TAIL_CHECK: u64 = 64;

struct Page {
    number: u64,
    bytes: Vec<u8>,
}

struct Cache {
    applied: u64,
    identity: Option<FileIdentity>,
    modified: Option<SystemTime>,
    pages: Vec<Page>,
    reads: u64,
    end_checked: Option<Instant>,
    read_end: u64,
}

/// Paged random-access reader using ephemeral file handles so idle viewers never pin a file
/// against external atomic renames or log rotation (notably `MoveFileExW` on Windows NTFS).
pub struct PagedFile {
    path: PathBuf,
    len: AtomicU64,
    baseline: Baseline,
    revision: AtomicU64,
    changed: AtomicBool,
    rewritten: AtomicBool,
    path_opens: AtomicU64,
    stats: AtomicU64,
    cache: Mutex<Cache>,
    #[cfg(test)]
    stat_hook: hook::StatHook,
}

struct Stat {
    seq: u64,
    len: u64,
    modified: Option<SystemTime>,
    identity: Option<FileIdentity>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Apply {
    Stale,
    Same,
    Replaced,
}

impl PagedFile {
    pub fn open(path: &Path) -> Result<Self, String> {
        let file = File::open(path).map_err(|error| format!("Cannot open it: {error}"))?;
        let metadata = file
            .metadata()
            .map_err(|error| format!("Cannot open it: {error}"))?;
        if !metadata.is_file() {
            return Err("Only files open here.".to_owned());
        }
        let baseline =
            Baseline::new(&file, &metadata).map_err(|error| format!("Cannot open it: {error}"))?;
        drop(file);
        let cache = Cache {
            applied: 0,
            identity: baseline.identity(),
            modified: metadata.modified().ok(),
            pages: Vec::with_capacity(CACHE_PAGES),
            reads: 0,
            end_checked: None,
            read_end: 0,
        };
        Ok(Self {
            path: path.to_owned(),
            len: AtomicU64::new(metadata.len()),
            baseline,
            revision: AtomicU64::new(0),
            changed: AtomicBool::new(false),
            rewritten: AtomicBool::new(false),
            path_opens: AtomicU64::new(0),
            stats: AtomicU64::new(1),
            cache: Mutex::new(cache),
            #[cfg(test)]
            stat_hook: hook::StatHook::new(),
        })
    }

    fn open_ephemeral(&self) -> Result<File, String> {
        self.path_opens.fetch_add(1, Ordering::Relaxed);
        File::open(&self.path).map_err(|error| format!("Cannot open it: {error}"))
    }

    fn cache(&self) -> MutexGuard<'_, Cache> {
        self.cache.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn bump_revision(&self) {
        self.revision.fetch_add(1, Ordering::AcqRel);
    }

    fn revalidate_now(&self) -> io::Result<bool> {
        let unchanged = self.baseline.check(&self.path, &self.revision)?;
        if unchanged {
            self.cache().pages.clear();
        }
        Ok(unchanged)
    }

    #[must_use]
    pub fn disk_reads(&self) -> u64 {
        self.cache().reads
    }

    #[must_use]
    pub fn path_opens(&self) -> u64 {
        self.path_opens.load(Ordering::Relaxed)
    }

    #[must_use]
    pub fn cached_pages(&self) -> usize {
        self.cache().pages.len()
    }

    fn stat_file(&self, file: &File) -> Option<Stat> {
        let seq = self.stats.fetch_add(1, Ordering::AcqRel);
        let metadata = file.metadata().ok()?;
        if !metadata.is_file() {
            return None;
        }
        let identity = identity::of_file(file).ok().flatten();
        Some(Stat {
            seq,
            len: metadata.len(),
            modified: metadata.modified().ok(),
            identity,
        })
    }

    #[cfg(test)]
    fn stat_path(&self) -> Option<Stat> {
        let file = self.open_ephemeral().ok()?;
        self.stat_file(&file)
    }

    fn read_with(&self, file: Option<&File>, offset: u64, buf: &mut [u8]) -> Result<usize, String> {
        match file {
            Some(file) => read_file(file, offset, buf),
            None => {
                let file = self.open_ephemeral()?;
                read_file(&file, offset, buf)
            }
        }
    }

    fn tail_changed(&self, cache: &Cache, old_len: u64, new_len: u64, file: Option<&File>) -> bool {
        if new_len < old_len {
            return true;
        }
        let Some(last) = old_len.checked_sub(1) else {
            return false;
        };
        let number = last / PAGE;
        let from = old_len.saturating_sub(TAIL_CHECK).max(number * PAGE);
        let span = |at: u64| usize::try_from(at - number * PAGE).unwrap_or(usize::MAX);
        let kept = cache
            .pages
            .iter()
            .find(|page| page.number == number)
            .and_then(|page| page.bytes.get(span(from)..span(old_len)));
        let Some(kept) = kept else {
            return false;
        };
        let mut now = vec![0u8; kept.len()];
        self.read_with(file, from, &mut now)
            .is_ok_and(|read| now[..read] != *kept)
    }

    fn confirm_read_end(&self, cache: &mut Cache, len: &mut u64, file: Option<&File>) {
        if *len >= cache.read_end {
            return;
        }
        let mut byte = [0];
        if self
            .read_with(file, cache.read_end - 1, &mut byte)
            .is_ok_and(|read| read != 0)
        {
            *len = cache.read_end;
        } else {
            cache.read_end = 0;
        }
    }

    fn apply(&self, cache: &mut Cache, stat: Option<Stat>, file: Option<&File>) -> Apply {
        let Some(mut stat) = stat else {
            return Apply::Same;
        };
        if stat.seq < cache.applied {
            return Apply::Stale;
        }
        cache.applied = stat.seq;
        let same = identity::same_identity(cache.identity, stat.identity);
        if same == Some(false) {
            cache.read_end = 0;
        }
        self.confirm_read_end(cache, &mut stat.len, file);
        let old_len = self.len.load(Ordering::Acquire);
        let previous = Stamp {
            len: old_len,
            modified: cache.modified,
        };
        let current = Stamp {
            len: stat.len,
            modified: stat.modified,
        };
        let is_rewrite = identity::is_live_rewrite(same, previous, current);
        if is_rewrite || stat.len != old_len || stat.modified != cache.modified {
            if is_rewrite || self.tail_changed(cache, old_len, stat.len, file) {
                self.rewritten.store(true, Ordering::Release);
            }
            self.len.store(stat.len, Ordering::Release);
            cache.identity = stat.identity;
            cache.modified = stat.modified;
            cache.pages.clear();
            self.changed.store(true, Ordering::Release);
            self.bump_revision();
        }
        if is_rewrite {
            Apply::Replaced
        } else {
            Apply::Same
        }
    }

    fn probe_end_on(&self, file: &File, stat: Option<Stat>) -> Result<(), String> {
        let mut cache = self.cache();
        let old_end = self.len.load(Ordering::Acquire);
        let outcome = self.apply(&mut cache, stat, Some(file));
        if outcome == Apply::Stale {
            return Ok(());
        }
        cache.end_checked = Some(Instant::now());
        let len = self.len.load(Ordering::Acquire);
        let offset = if outcome == Apply::Replaced {
            len
        } else {
            old_end.min(len)
        };
        let mut bytes = vec![0; PAGE_SIZE];
        let read = read_file(file, offset, &mut bytes)?;
        cache.reads += 1;
        if read != 0 {
            let end = offset + read as u64;
            if self.tail_changed(&cache, offset, end, Some(file)) {
                self.rewritten.store(true, Ordering::Release);
            }
            cache.read_end = end;
            self.len.store(len.max(end), Ordering::Release);
            cache.pages.clear();
            self.changed.store(true, Ordering::Release);
            self.bump_revision();
        }
        Ok(())
    }

    #[cfg(test)]
    fn probe_end_with(&self, stat: Option<Stat>) -> Result<(), String> {
        let file = self.open_ephemeral()?;
        self.probe_end_on(&file, stat)
    }

    fn past_end(&self, offset: u64) -> bool {
        if offset < self.len.load(Ordering::Acquire) {
            return false;
        }
        let due = {
            let mut cache = self.cache();
            let due = cache
                .end_checked
                .is_none_or(|checked| checked.elapsed() >= END_CHECK_EVERY);
            if due {
                cache.end_checked = Some(Instant::now());
            }
            due
        };
        if due && let Ok(file) = self.open_ephemeral() {
            let stat = self.stat_file(&file);
            let _ = self.apply(&mut self.cache(), stat, Some(&file));
        }
        offset >= self.len.load(Ordering::Acquire)
    }

    fn copy_cached(&self, number: u64, within: usize, buf: &mut [u8]) -> Option<usize> {
        let mut cache = self.cache();
        let at = cache
            .pages
            .iter()
            .position(|page| page.number == number && page.bytes.len() > within)?;
        let page = cache.pages.remove(at);
        let count = copy_out(&page.bytes, within, buf);
        cache.pages.insert(0, page);
        Some(count)
    }

    fn copy_from_page(
        &self,
        offset: u64,
        buf: &mut [u8],
        opened: &mut Option<(File, Option<u64>)>,
    ) -> Result<(usize, PageSync), String> {
        if self.past_end(offset) {
            return Ok((0, PageSync::Existing));
        }
        let number = offset / PAGE;
        let within = usize::try_from(offset % PAGE).unwrap_or(0);
        if let Some(count) = self.copy_cached(number, within, buf) {
            return Ok((count, PageSync::Existing));
        }
        let mut fresh_stat = None;
        if opened.is_none() {
            let file = self.open_ephemeral()?;
            let stat = self.stat_file(&file);
            #[cfg(test)]
            self.stat_hook.run();
            let seq = stat.as_ref().map(|item| item.seq);
            fresh_stat = Some(stat);
            *opened = Some((file, seq));
        }
        let Some((file, handle_seq)) = opened.as_ref() else {
            return Ok((0, PageSync::Existing));
        };
        let mut bytes = vec![0u8; PAGE_SIZE];
        let read = read_file(file, number * PAGE, &mut bytes)?;
        bytes.truncate(read);
        let count = copy_out(&bytes, within, buf);
        let mut cache = self.cache();
        cache.reads += 1;
        let mut applied_stale = false;
        let mut applied_fresh = false;
        if let Some(stat) = fresh_stat {
            let outcome = self.apply(&mut cache, stat, Some(file));
            applied_stale = outcome == Apply::Stale;
            applied_fresh = !applied_stale;
        }
        if applied_stale || handle_seq.is_some_and(|seq| seq < cache.applied) {
            return Ok((count, PageSync::StaleHandle));
        }
        if !bytes.is_empty() {
            cache.pages.retain(|page| page.number != number);
            if cache.pages.len() >= CACHE_PAGES {
                cache.pages.pop();
            }
            cache.pages.insert(0, Page { number, bytes });
        }
        let sync = if applied_fresh {
            PageSync::FreshHandle
        } else {
            PageSync::Existing
        };
        Ok((count, sync))
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum PageSync {
    Existing,
    FreshHandle,
    StaleHandle,
}

fn copy_out(page: &[u8], within: usize, buf: &mut [u8]) -> usize {
    let available = page.get(within..).unwrap_or_default();
    let count = available.len().min(buf.len());
    buf[..count].copy_from_slice(&available[..count]);
    count
}

impl ByteSource for PagedFile {
    fn probe_end(&self) -> Result<(), String> {
        let file = self.open_ephemeral()?;
        let stat = self.stat_file(&file);
        self.probe_end_on(&file, stat)
    }

    fn len(&self) -> u64 {
        self.len.load(Ordering::Acquire)
    }

    fn take_changed(&self) -> bool {
        self.changed.swap(false, Ordering::AcqRel)
    }

    fn take_rewritten(&self) -> bool {
        self.rewritten.swap(false, Ordering::AcqRel)
    }

    fn revision(&self) -> u64 {
        self.revision.load(Ordering::Acquire)
    }

    fn revalidate(&self) -> io::Result<bool> {
        self.revalidate_now()
    }

    fn read_at(&self, offset: u64, buf: &mut [u8]) -> Result<usize, String> {
        let mut start_rev = self.revision();
        let mut retried = false;
        let mut opened = None;
        let mut filled = 0;
        while filled < buf.len() {
            let (count, sync) =
                self.copy_from_page(offset + filled as u64, &mut buf[filled..], &mut opened)?;
            let rev = self.revision();
            let drop_handle = matches!(sync, PageSync::StaleHandle)
                || (matches!(sync, PageSync::Existing) && rev != start_rev);
            if drop_handle {
                opened = None;
            }
            let retry_needed = drop_handle || (rev != start_rev && filled > 0);
            if retry_needed && !retried {
                filled = 0;
                start_rev = rev;
                retried = true;
                continue;
            }
            if rev != start_rev {
                start_rev = rev;
            }
            if count == 0 {
                break;
            }
            filled += count;
        }
        Ok(filled)
    }
}

fn read_file(file: &File, offset: u64, buf: &mut [u8]) -> Result<usize, String> {
    let mut filled = 0;
    while filled < buf.len() {
        let count = read_once(file, offset + filled as u64, &mut buf[filled..])
            .map_err(|error| format!("Cannot read it: {error}"))?;
        if count == 0 {
            break;
        }
        filled += count;
    }
    Ok(filled)
}

#[cfg(unix)]
fn read_once(file: &File, offset: u64, buf: &mut [u8]) -> std::io::Result<usize> {
    std::os::unix::fs::FileExt::read_at(file, buf, offset)
}

#[cfg(windows)]
fn read_once(file: &File, offset: u64, buf: &mut [u8]) -> std::io::Result<usize> {
    std::os::windows::fs::FileExt::seek_read(file, buf, offset)
}

#[cfg(test)]
mod tests;
#[cfg(test)]
mod tests_index;
