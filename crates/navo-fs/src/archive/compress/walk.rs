//! Destination validation, recursion refusal, safe directory walking (no symlinks/reparse/special
//! files), and no-follow regular-file opening for ZIP creation.

use std::collections::HashSet;
use std::fs::{self, File, Metadata, OpenOptions};
use std::path::{Path, PathBuf};

use navo_core::{Location, ProviderPath, check_name};

use super::{CompressError, CompressLimits, CompressRequest};
use crate::CancelToken;
use crate::archive::unsafe_name;
use crate::local::{local_io_error, mutation_location, os_path, refuse_reserved};

pub(super) struct ValidatedTarget {
    pub path: PathBuf,
    pub parent: PathBuf,
    pub canonical: PathBuf,
}

pub(super) enum WalkItemKind {
    File { size: u64 },
    Dir,
}

pub(super) struct WalkItem {
    pub path: PathBuf,
    pub location: Location,
    pub zip_name: String,
    pub kind: WalkItemKind,
}

pub(super) struct WalkedPlan {
    pub items: Vec<WalkItem>,
    pub total_files: u64,
    pub total_bytes: u64,
}

struct WalkCtx<'a> {
    dest: &'a ValidatedTarget,
    target: &'a Location,
    limits: CompressLimits,
    cancel: &'a CancelToken,
    seen: HashSet<String>,
    items: Vec<WalkItem>,
    total_files: u64,
    total_bytes: u64,
}

struct WalkNode<'a> {
    path: &'a Path,
    location: &'a Location,
    zip_name: &'a str,
    meta: &'a Metadata,
}

pub(super) fn validate_destination(target: &Location) -> Result<ValidatedTarget, CompressError> {
    if !target.is_local() {
        return Err(CompressError::NotLocal(target.clone()));
    }
    refuse_reserved(target).map_err(CompressError::fs)?;
    let _ = mutation_location(target).map_err(CompressError::fs)?;
    let path = os_path(target).map_err(CompressError::fs)?;
    let has_parent_segment = target
        .as_str()
        .split(['/', '\\'])
        .any(|segment| segment == "..");
    if has_parent_segment
        || path
            .components()
            .any(|component| matches!(component, std::path::Component::ParentDir))
    {
        return Err(CompressError::UnsafeName {
            name: target.as_str().to_owned(),
            reason: crate::archive::UnsafeReason::Parent,
        });
    }
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| CompressError::InvalidDestination("missing output name".to_owned()))?;
    validate_name_component(name)?;
    if navo_core::brand::is_reserved_name(name) {
        return Err(CompressError::InvalidDestination(name.to_owned()));
    }
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .ok_or_else(|| CompressError::InvalidDestination("missing parent folder".to_owned()))?;
    let canon_parent =
        fs::canonicalize(parent).map_err(|e| CompressError::fs(local_io_error(&e, target)))?;
    if !fs::metadata(&canon_parent)
        .map_err(|e| CompressError::fs(local_io_error(&e, target)))?
        .is_dir()
    {
        return Err(CompressError::InvalidDestination(
            "destination parent is not a folder".to_owned(),
        ));
    }
    if fs::symlink_metadata(&path).is_ok() {
        return Err(CompressError::AlreadyExists(target.clone()));
    }
    let parent_buf = parent.to_path_buf();
    let canonical = canon_parent.join(name);
    Ok(ValidatedTarget {
        path,
        parent: parent_buf,
        canonical,
    })
}

pub(super) fn walk_all(
    dest: &ValidatedTarget,
    request: &CompressRequest,
    cancel: &CancelToken,
) -> Result<WalkedPlan, CompressError> {
    let mut ctx = WalkCtx {
        dest,
        target: &request.target,
        limits: request.limits,
        cancel,
        seen: HashSet::new(),
        items: Vec::new(),
        total_files: 0,
        total_bytes: 0,
    };
    for source in &request.sources {
        walk_root(&mut ctx, source)?;
    }
    Ok(WalkedPlan {
        items: ctx.items,
        total_files: ctx.total_files,
        total_bytes: ctx.total_bytes,
    })
}

fn walk_root(ctx: &mut WalkCtx<'_>, source: &Location) -> Result<(), CompressError> {
    if ctx.cancel.is_cancelled() {
        return Err(CompressError::Cancelled);
    }
    if !source.is_local() {
        return Err(CompressError::NotLocal(source.clone()));
    }
    let path = os_path(source).map_err(CompressError::fs)?;
    let meta = inspect_safe_entry(&path, source)?;
    let canon =
        fs::canonicalize(&path).map_err(|e| CompressError::fs(local_io_error(&e, source)))?;
    if is_inside_or_same(&ctx.dest.canonical, &canon) || is_inside_or_same(&ctx.dest.path, &path) {
        return Err(CompressError::OutputInsideInput {
            source: Box::new(source.clone()),
            target: Box::new(ctx.target.clone()),
        });
    }
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| CompressError::InvalidDestination("source has no name".to_owned()))?;
    validate_name_component(name)?;
    push_walk_node(
        ctx,
        WalkNode {
            path: &path,
            location: source,
            zip_name: name,
            meta: &meta,
        },
    )
}

fn push_walk_node(ctx: &mut WalkCtx<'_>, node: WalkNode<'_>) -> Result<(), CompressError> {
    if let Some(reason) = unsafe_name(node.zip_name) {
        return Err(CompressError::UnsafeName {
            name: node.zip_name.to_owned(),
            reason,
        });
    }
    if !ctx.seen.insert(node.zip_name.to_owned()) {
        return Err(CompressError::DuplicateEntry(node.zip_name.to_owned()));
    }
    if ctx.items.len() >= ctx.limits.max_entries {
        return Err(CompressError::TooManyEntries {
            limit: ctx.limits.max_entries,
        });
    }
    if node.meta.is_dir() {
        ctx.items.push(WalkItem {
            path: node.path.to_path_buf(),
            location: node.location.clone(),
            zip_name: format!("{}/", node.zip_name),
            kind: WalkItemKind::Dir,
        });
        return walk_children(ctx, node.path, node.location, node.zip_name);
    }
    let size = node.meta.len();
    ctx.total_bytes = ctx
        .total_bytes
        .checked_add(size)
        .filter(|total| *total <= ctx.limits.max_bytes)
        .ok_or(CompressError::OverBudget {
            limit: ctx.limits.max_bytes,
        })?;
    ctx.total_files = ctx.total_files.saturating_add(1);
    ctx.items.push(WalkItem {
        path: node.path.to_path_buf(),
        location: node.location.clone(),
        zip_name: node.zip_name.to_owned(),
        kind: WalkItemKind::File { size },
    });
    Ok(())
}

fn walk_children(
    ctx: &mut WalkCtx<'_>,
    dir_path: &Path,
    dir_loc: &Location,
    prefix: &str,
) -> Result<(), CompressError> {
    let mut entries = sorted_children(dir_path, dir_loc, ctx.cancel)?;
    entries.sort_by(|a, b| a.0.cmp(&b.0));
    for (name, child_path) in entries {
        if ctx.cancel.is_cancelled() {
            return Err(CompressError::Cancelled);
        }
        let child_loc = dir_loc
            .join(&ProviderPath::from_text(&name))
            .map_err(|_| CompressError::InvalidDestination(name.clone()))?;
        let meta = inspect_safe_entry(&child_path, &child_loc)?;
        let zip_name = format!("{prefix}/{name}");
        push_walk_node(
            ctx,
            WalkNode {
                path: &child_path,
                location: &child_loc,
                zip_name: &zip_name,
                meta: &meta,
            },
        )?;
    }
    Ok(())
}

fn sorted_children(
    dir_path: &Path,
    dir_loc: &Location,
    cancel: &CancelToken,
) -> Result<Vec<(String, PathBuf)>, CompressError> {
    let mut entries = Vec::new();
    let reader =
        fs::read_dir(dir_path).map_err(|e| CompressError::fs(local_io_error(&e, dir_loc)))?;
    for entry in reader {
        if cancel.is_cancelled() {
            return Err(CompressError::Cancelled);
        }
        let entry = entry.map_err(|e| CompressError::fs(local_io_error(&e, dir_loc)))?;
        let raw_name = entry.file_name();
        let name = raw_name
            .to_str()
            .ok_or_else(|| CompressError::InvalidDestination("non-UTF-8 entry name".to_owned()))?;
        validate_name_component(name)?;
        entries.push((name.to_owned(), entry.path()));
    }
    Ok(entries)
}

pub(super) fn open_regular_nofollow(
    path: &Path,
    location: &Location,
) -> Result<File, CompressError> {
    let mut opts = OpenOptions::new();
    opts.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        let flags = (rustix::fs::OFlags::NOFOLLOW | rustix::fs::OFlags::CLOEXEC)
            .bits()
            .cast_signed();
        opts.custom_flags(flags);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        use windows_sys::Win32::Storage::FileSystem::FILE_FLAG_OPEN_REPARSE_POINT;
        opts.custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);
    }
    let file = opts.open(path).map_err(|err| {
        #[cfg(unix)]
        if err.raw_os_error() == Some(rustix::io::Errno::LOOP.raw_os_error()) {
            return CompressError::SymlinkRefused(location.clone());
        }
        CompressError::fs(local_io_error(&err, location))
    })?;
    let meta = file
        .metadata()
        .map_err(|e| CompressError::fs(local_io_error(&e, location)))?;
    if is_symlink_or_reparse(&meta) {
        return Err(CompressError::SymlinkRefused(location.clone()));
    }
    if is_special_file(&meta) || !meta.is_file() {
        return Err(CompressError::SpecialFileRefused(location.clone()));
    }
    Ok(file)
}

pub(super) fn is_symlink_or_reparse(meta: &Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;
        meta.file_type().is_symlink()
            || (meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0)
    }
    #[cfg(not(windows))]
    {
        meta.file_type().is_symlink()
    }
}

fn inspect_safe_entry(path: &Path, location: &Location) -> Result<Metadata, CompressError> {
    let meta =
        fs::symlink_metadata(path).map_err(|e| CompressError::fs(local_io_error(&e, location)))?;
    if is_symlink_or_reparse(&meta) {
        return Err(CompressError::SymlinkRefused(location.clone()));
    }
    if is_special_file(&meta) {
        return Err(CompressError::SpecialFileRefused(location.clone()));
    }
    Ok(meta)
}

fn is_special_file(meta: &Metadata) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::FileTypeExt;
        let ft = meta.file_type();
        if ft.is_fifo() || ft.is_socket() || ft.is_block_device() || ft.is_char_device() {
            return true;
        }
    }
    !meta.is_file() && !meta.is_dir()
}

fn validate_name_component(name: &str) -> Result<(), CompressError> {
    if let Some(reason) = unsafe_name(name) {
        return Err(CompressError::UnsafeName {
            name: name.to_owned(),
            reason,
        });
    }
    check_name(name).map_err(|err| CompressError::InvalidDestination(err.to_string()))
}

fn is_inside_or_same(dest: &Path, source: &Path) -> bool {
    dest == source || dest.starts_with(source)
}
