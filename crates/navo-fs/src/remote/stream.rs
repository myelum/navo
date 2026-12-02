//! SFTP directory listing, metadata mapping, and bounded streaming read/write I/O.
//! Reads run on a background Tokio task with drop-cancellation; writes read outside `block_on`.

use std::io::{self, Read};
use std::ops::ControlFlow;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use navo_core::{FsError, FsErrorKind, Location, ProviderPath};
use russh_sftp::client::SftpSession;
use russh_sftp::client::error::Error as SftpError;
use russh_sftp::client::fs::{File as SftpFile, ReadDir};
use russh_sftp::protocol::{FileAttributes, FilePermissions, FileType, OpenFlags, StatusCode};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::{mpsc, oneshot};

use crate::{
    Attributes, CancelToken, CopyControl, DetailAttributes, EntryBatch, EntryKind, FileDetails,
    FsEntry, ListSink, StreamWrite,
};

use super::diagnostics::{OpError, SftpProblem, fs_err};
use super::sftp::{Engine, run_bounded, wait_for_cancel};
use super::uri::{SftpUri, is_safe_entry_name};

const LIST_BATCH_SIZE: usize = 256;
const MAX_LIST_ENTRIES: usize = 100_000;
const STREAM_CHUNK_BYTES: usize = 64 * 1024;
const STREAM_CHANNEL_CAPACITY: usize = 4;
const CLOSE_TIMEOUT: Duration = Duration::from_secs(2);

static NEXT_TEMP_SEQ: AtomicU64 = AtomicU64::new(1);

impl Engine {
    /// Lists a remote directory in 256-entry batches, dropping hostile filenames.
    pub(super) fn list(
        &self,
        uri: &SftpUri,
        folder: &Location,
        sink: &mut dyn ListSink,
        cancel: &CancelToken,
    ) -> Result<(), FsError> {
        let (items, truncated) = self.run_op(&uri.endpoint, folder, cancel, |sftp| async move {
            self.check_jail(&sftp, &uri.path, true).await?;
            let dir = sftp.read_dir(&uri.path).await.map_err(OpError::Sftp)?;
            Ok(collect_dir_entries(dir))
        })?;
        self.emit_listing(folder, items, truncated, sink, cancel)
    }

    fn emit_listing(
        &self,
        folder: &Location,
        items: Vec<(String, FileAttributes)>,
        truncated: bool,
        sink: &mut dyn ListSink,
        cancel: &CancelToken,
    ) -> Result<(), FsError> {
        if truncated {
            self.problems.record(
                folder,
                SftpProblem::Truncated {
                    limit: MAX_LIST_ENTRIES,
                },
            );
        }
        let mut batch = Vec::with_capacity(LIST_BATCH_SIZE);
        for (name, attrs) in items {
            if cancel.is_cancelled() {
                return Err(fs_err(FsErrorKind::Cancelled, folder));
            }
            if !is_safe_entry_name(&name) {
                self.problems
                    .record(folder, SftpProblem::UnsafeEntrySkipped { name });
                continue;
            }
            batch.push(attrs_to_entry(&name, &attrs));
            if batch.len() >= LIST_BATCH_SIZE && flush_batch(sink, &mut batch).is_break() {
                return Ok(());
            }
        }
        let _ = sink.batch(EntryBatch {
            entries: batch,
            last: true,
        });
        Ok(())
    }

    /// Queries remote `lstat` metadata, enforcing `root_jail`.
    pub(super) fn stat(
        &self,
        uri: &SftpUri,
        location: &Location,
        cancel: &CancelToken,
    ) -> Result<FileAttributes, FsError> {
        self.run_op(&uri.endpoint, location, cancel, |sftp| async move {
            self.check_jail(&sftp, &uri.path, true).await?;
            sftp.symlink_metadata(&uri.path)
                .await
                .map_err(OpError::Sftp)
        })
    }

    /// Opens a remote file for bounded-channel streaming read with drop-cancellation.
    pub(super) fn open_read(
        &self,
        uri: &SftpUri,
        location: &Location,
        cancel: &CancelToken,
    ) -> Result<Box<dyn Read + Send>, FsError> {
        let stream_timeout = self.config.stream_timeout;
        let (session, permit, file) = self
            .runtime
            .block_on(self.open_remote_file(uri, cancel))
            .map_err(OpError::Io)
            .and_then(|res| res)
            .map_err(|err| self.map_error(location, err))?;

        let (tx, rx) = mpsc::channel(STREAM_CHANNEL_CAPACITY);
        let (abort_tx, abort_rx) = oneshot::channel();
        let cancel_bg = cancel.clone();
        self.runtime
            .handle()
            .map_err(|err| self.map_error(location, OpError::Io(err)))?
            .spawn(async move {
                let _keep_session = session;
                let _keep_permit = permit;
                stream_reader_loop(file, tx, abort_rx, cancel_bg, stream_timeout).await;
            });
        Ok(Box::new(SftpReader {
            rx,
            current: Vec::new(),
            offset: 0,
            done: false,
            _abort_tx: Some(abort_tx),
        }))
    }

    /// Streams `request.bytes` into a sibling `.navo-part-*` temp file and renames if absent.
    pub(super) fn write_new(
        &self,
        uri: &SftpUri,
        request: StreamWrite<'_>,
        control: CopyControl<'_>,
    ) -> Result<u64, FsError> {
        if request.created.is_some() {
            return Err(fs_err(FsErrorKind::IdentityUnavailable, request.target));
        }
        let target = request.target;
        let temp_path = make_temp_path(uri.parent_path());
        let (key, session, _permit, mut file) = self
            .runtime
            .block_on(self.open_temp_write(uri, &temp_path, control.cancel))
            .map_err(OpError::Io)
            .and_then(|res| res)
            .map_err(|err| self.map_error(target, err))?;

        let pumped =
            self.pump_write_chunks(&mut file, request.bytes, control.progress, control.cancel);
        let written = match pumped {
            Ok(total) => total,
            Err(err) => {
                let _ = self
                    .runtime
                    .block_on(cleanup_temp(&session.sftp, Some(file), &temp_path));
                self.maybe_evict(&key, session.id, &err);
                return Err(self.map_error(target, err));
            }
        };
        let committed = self
            .runtime
            .block_on(self.finish_temp_write(
                &session.sftp,
                file,
                (&temp_path, &uri.path),
                request.modified,
                control.cancel,
            ))
            .map_err(OpError::Io)
            .and_then(|res| res);
        if let Err(err) = committed {
            self.maybe_evict(&key, session.id, &err);
            return Err(self.map_error(target, err));
        }
        Ok(written)
    }

    /// Reads synchronously on the caller's thread so `bytes` may itself be an `SftpReader`.
    fn pump_write_chunks(
        &self,
        file: &mut SftpFile,
        bytes: &mut dyn Read,
        progress: &mut dyn FnMut(u64),
        cancel: &CancelToken,
    ) -> Result<u64, OpError> {
        let mut buf = vec![0u8; STREAM_CHUNK_BYTES];
        let mut total = 0u64;
        let timeout = self.config.stream_timeout;
        loop {
            if cancel.is_cancelled() {
                return Err(OpError::Cancelled);
            }
            let read = bytes.read(&mut buf).map_err(OpError::Io)?;
            if read == 0 {
                return Ok(total);
            }
            self.runtime
                .block_on(run_bounded(
                    async { file.write_all(&buf[..read]).await.map_err(OpError::Io) },
                    timeout,
                    cancel,
                ))
                .map_err(OpError::Io)??;
            total = total.saturating_add(read as u64);
            progress(read as u64);
        }
    }

    async fn finish_temp_write(
        &self,
        sftp: &SftpSession,
        file: SftpFile,
        (temp_path, final_path): (&str, &str),
        modified: Option<SystemTime>,
        cancel: &CancelToken,
    ) -> Result<(), OpError> {
        let closed = run_bounded(
            async { file.close().await.map_err(OpError::Io) },
            self.config.stream_timeout,
            cancel,
        )
        .await;
        if let Err(err) = closed {
            cleanup_temp(sftp, None, temp_path).await;
            return Err(err);
        }
        if let Some(mtime) = modified.and_then(system_time_to_unix_secs) {
            let attrs = FileAttributes {
                mtime: Some(mtime),
                ..FileAttributes::empty()
            };
            let _ = run_bounded(
                async {
                    sftp.set_metadata(temp_path, attrs)
                        .await
                        .map_err(OpError::Sftp)
                },
                self.config.op_timeout,
                cancel,
            )
            .await;
        }
        let renamed = run_bounded(
            rename_if_absent(sftp, temp_path, final_path),
            self.config.op_timeout,
            cancel,
        )
        .await;
        if let Err(err) = renamed {
            cleanup_temp(sftp, None, temp_path).await;
            return Err(err);
        }
        Ok(())
    }

    async fn open_temp_write(
        &self,
        uri: &SftpUri,
        temp_path: &str,
        cancel: &CancelToken,
    ) -> Result<
        (
            super::sftp::PoolKey,
            Arc<super::sftp::PooledSession>,
            tokio::sync::OwnedSemaphorePermit,
            SftpFile,
        ),
        OpError,
    > {
        let (key, session, permit) = self.acquire_session(&uri.endpoint, cancel).await?;
        let flags = OpenFlags::CREATE | OpenFlags::EXCLUDE | OpenFlags::WRITE;
        let opened = run_bounded(
            async {
                self.check_jail(&session.sftp, &uri.path, false).await?;
                ensure_target_absent(&session.sftp, &uri.path).await?;
                session
                    .sftp
                    .open_with_flags(temp_path, flags)
                    .await
                    .map_err(OpError::Sftp)
            },
            self.config.op_timeout,
            cancel,
        )
        .await;
        match opened {
            Ok(file) => Ok((key, session, permit, file)),
            Err(err) => {
                self.maybe_evict(&key, session.id, &err);
                Err(err)
            }
        }
    }
}

fn collect_dir_entries(dir: ReadDir) -> (Vec<(String, FileAttributes)>, bool) {
    let mut items = Vec::new();
    for entry in dir {
        if items.len() >= MAX_LIST_ENTRIES {
            return (items, true);
        }
        items.push((entry.file_name(), entry.metadata()));
    }
    (items, false)
}

fn flush_batch(sink: &mut dyn ListSink, batch: &mut Vec<FsEntry>) -> ControlFlow<()> {
    let entries = std::mem::replace(batch, Vec::with_capacity(LIST_BATCH_SIZE));
    sink.batch(EntryBatch {
        entries,
        last: false,
    })
}

async fn ensure_target_absent(sftp: &SftpSession, path: &str) -> Result<(), OpError> {
    match sftp.symlink_metadata(path).await {
        Ok(_) => Err(OpError::AlreadyExists),
        Err(SftpError::Status(status)) if status.status_code == StatusCode::NoSuchFile => Ok(()),
        Err(err) => Err(OpError::Sftp(err)),
    }
}

async fn rename_if_absent(sftp: &SftpSession, from: &str, to: &str) -> Result<(), OpError> {
    match sftp.rename(from, to).await {
        Ok(()) => Ok(()),
        Err(SftpError::Status(status)) if status.status_code == StatusCode::Failure => {
            if sftp.symlink_metadata(to).await.is_ok() {
                Err(OpError::AlreadyExists)
            } else {
                Err(OpError::Sftp(SftpError::Status(status)))
            }
        }
        Err(err) => Err(OpError::Sftp(err)),
    }
}

async fn cleanup_temp(sftp: &SftpSession, file: Option<SftpFile>, temp_path: &str) {
    if let Some(file) = file {
        let _ = tokio::time::timeout(CLOSE_TIMEOUT, file.close()).await;
    }
    let _ = tokio::time::timeout(CLOSE_TIMEOUT, sftp.remove_file(temp_path)).await;
}

async fn stream_reader_loop(
    mut file: SftpFile,
    tx: mpsc::Sender<io::Result<Vec<u8>>>,
    mut abort_rx: oneshot::Receiver<()>,
    cancel: CancelToken,
    stream_timeout: Duration,
) {
    loop {
        if cancel.is_cancelled() {
            let _ = tx.try_send(Err(io::Error::new(io::ErrorKind::Interrupted, "cancelled")));
            break;
        }
        let mut buf = vec![0u8; STREAM_CHUNK_BYTES];
        let step = tokio::select! {
            biased;
            _ = &mut abort_rx => break,
            () = wait_for_cancel(cancel.clone()) => {
                let _ = tx.try_send(Err(io::Error::new(io::ErrorKind::Interrupted, "cancelled")));
                break;
            }
            res = tokio::time::timeout(stream_timeout, file.read(&mut buf)) => res,
        };
        let chunk = match step {
            Ok(Ok(0)) => break,
            Ok(Ok(n)) => {
                buf.truncate(n);
                Ok(buf)
            }
            Ok(Err(err)) => Err(err),
            Err(_) => Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "sftp read timed out",
            )),
        };
        let is_err = chunk.is_err();
        let sent = tokio::select! {
            biased;
            _ = &mut abort_rx => false,
            () = wait_for_cancel(cancel.clone()) => false,
            res = tx.send(chunk) => res.is_ok(),
        };
        if !sent || is_err {
            break;
        }
    }
    let _ = tokio::time::timeout(CLOSE_TIMEOUT, file.close()).await;
}

struct SftpReader {
    rx: mpsc::Receiver<io::Result<Vec<u8>>>,
    current: Vec<u8>,
    offset: usize,
    done: bool,
    _abort_tx: Option<oneshot::Sender<()>>,
}

impl Read for SftpReader {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        if out.is_empty() || self.done {
            return Ok(0);
        }
        if self.offset >= self.current.len() {
            match self.rx.blocking_recv() {
                Some(Ok(chunk)) => {
                    self.current = chunk;
                    self.offset = 0;
                }
                Some(Err(err)) => {
                    self.done = true;
                    return Err(err);
                }
                None => {
                    self.done = true;
                    return Ok(0);
                }
            }
        }
        let available = self.current.len() - self.offset;
        let take = available.min(out.len());
        out[..take].copy_from_slice(&self.current[self.offset..self.offset + take]);
        self.offset += take;
        Ok(take)
    }
}

fn make_temp_path(parent: &str) -> String {
    let seq = NEXT_TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let pid = std::process::id();
    if parent == "/" {
        format!("/.navo-part-{pid}-{seq}")
    } else {
        format!("{parent}/.navo-part-{pid}-{seq}")
    }
}

pub(super) fn attrs_to_entry(name: &str, attrs: &FileAttributes) -> FsEntry {
    let kind = match attrs.file_type() {
        FileType::Dir => EntryKind::Folder,
        FileType::Symlink => EntryKind::Link,
        FileType::File | FileType::Other => EntryKind::File,
    };
    let size = if kind == EntryKind::Folder {
        0
    } else {
        attrs.size.unwrap_or(0)
    };
    let readonly = attrs
        .permissions
        .is_some_and(|mode| FilePermissions::from(mode).is_readonly());
    FsEntry {
        name: ProviderPath::from_text(name),
        kind,
        size,
        modified_ms: attrs.mtime.map(|secs| i64::from(secs) * 1000),
        attributes: Attributes {
            hidden: name.starts_with('.'),
            system: false,
            readonly,
            link_to_folder: false,
            cloud_placeholder: false,
        },
    }
}

pub(super) fn attrs_to_details(name: &str, attrs: &FileAttributes) -> FileDetails {
    let entry = attrs_to_entry(name, attrs);
    FileDetails {
        kind: entry.kind,
        size: entry.size,
        on_disk: None,
        created_ms: None,
        modified_ms: entry.modified_ms,
        accessed_ms: attrs.atime.map(|secs| i64::from(secs) * 1000),
        attributes: DetailAttributes {
            readonly: entry.attributes.readonly,
            hidden: entry.attributes.hidden,
            system: false,
            archive: false,
        },
        owner: attrs
            .user
            .clone()
            .or_else(|| attrs.uid.map(|uid| uid.to_string())),
        acl: Vec::new(),
        inherited_from: None,
        security_note: None,
    }
}

pub(super) fn unix_secs_to_system_time(secs: u32) -> Option<SystemTime> {
    UNIX_EPOCH.checked_add(Duration::from_secs(u64::from(secs)))
}

fn system_time_to_unix_secs(time: SystemTime) -> Option<u32> {
    let secs = time.duration_since(UNIX_EPOCH).ok()?.as_secs();
    u32::try_from(secs).ok()
}
