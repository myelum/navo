job-journal-unavailable = The job journal is unavailable. Restart Navo after resolving the database recovery notice. { retention-safe-mode-help }
job-profile-unavailable = A writable profile is required before changing files. Restart Navo with a valid profile. { retention-safe-mode-help }
job-wait-cancelled = The operation was cancelled while it waited for another operation.
job-profile-busy = Another file operation is still using this profile. Try again when it finishes.
job-waiting = Waiting for another operation…
job-settings-read = Deletes and overwrites are paused: cannot read { $file }: { $error }
job-settings-invalid = Deletes and overwrites are paused until { $file } is fixed. Error at line { $line }: { $error }
job-settings-unknown = Deletes and overwrites are paused until the unknown retention keys in { $file } are fixed.
job-profile-protected = Navo profile files cannot be changed by file operations.
job-retained-protected = Retained files are protected. Restore them through retention before changing them.
job-retained-parent-protected = This operation would move or change retained files. Restore or purge them first.
job-retention-unsupported = This provider cannot safely preserve overwritten files. Use a supported local volume.
job-retention-probe-failed = Retention could not be checked. Nothing was changed. Try again.
job-retention-unknown-title = Navo cannot keep old versions on this drive right now; run without them?
job-retention-unknown-label = Run without
job-retention-unknown-help = Nothing was changed yet. Without old versions, this cannot be undone.
job-retention-failed = Previous versions were kept for recovery because retention could not be completed: { $error }
job-recovery-attention = Navo could not put back an interrupted delete and will not try again. Any copy it kept stays in Recently deleted and is not removed while it needs attention.
job-recovery-kept-title = Navo finished undoing an interrupted move.
job-recovery-kept = { $count ->
    [one] Navo kept one moved file at its new place, because it could not prove the original is unchanged. The file may now be in both places: check both, then delete the copy you do not need.
   *[other] Navo kept { $count } moved files at their new places, because it could not prove the originals are unchanged. These files may now be in both places: check both, then delete the copies you do not need.
}
job-recovery-kept-more = …and { $count } more.
job-delete-too-large-title = Too large to keep. Delete permanently?
job-delete-too-large-help = More than { $limit } items; deletion cannot be undone.

job-delete-over-capacity-help = This selection is beyond the retention capacity of { $limit }; deletion cannot be undone.
job-delete-retained-title = Delete { $items }?
job-delete-retained-label = Delete
job-delete-retained-help = Kept in Recently deleted for { $days ->
    [one] 1 day
   *[other] { $days } days
}
job-retention-changed = This delete can no longer run as you confirmed it. Nothing was deleted. Check the retention settings, then delete again.
job-queued = Queued
job-verify-switch = Verify after copy
job-sheet-copy-one = Copy “{ $name }”
job-sheet-copy-many = Copy { $items }
job-sheet-move-one = Move “{ $name }”
job-sheet-move-many = Move { $items }
job-sheet-to = To
job-verifying = Verifying…
job-verified = Done · Verified { $count ->
    [one] { $files } file
   *[other] { $files } files
}
job-verified-some = Done · Verified { $verified } of { $count ->
    [one] { $files } file
   *[other] { $files } files
}
job-kept-status = Completed with problems
job-kept-unlisted = Navo kept some files in place
job-kept-all = Show all
job-kept-all-count = Show all ({ $count })
job-pill-kept = With problems
job-kept-source = Kept the original of { $name }: { $reason }
job-kept-copy = Kept the copy of { $name } after rollback: { $reason }
job-kept-reason-changed = it changed while Navo copied it
job-kept-reason-unconfirmed = this drive cannot confirm the copy matches it
job-kept-reason-resumed = the move resumed, so Navo did not check the copy against it
job-kept-reason-rollback = Navo could not confirm the original is still in place
job-same-file = “{ $path }” is the same file as its source under another name. Nothing was changed.
conflict-choice-label = Names already there
conflict-skip = Skip
conflict-overwrite-older = Overwrite older
conflict-keep-both = Keep both
conflict-overwrite-all = Overwrite all
conflict-no-undo = Overwritten files cannot be undone.
conflict-all-skipped = { $count ->
    [one] { $shown } item already there will be skipped
   *[other] { $shown } items already there will be skipped
}
conflict-outcome = { $count ->
    [one] { $shown } item already there: { $outcome }
   *[other] { $shown } items already there: { $outcome }
}
conflict-skipped = { $shown } skipped
conflict-renamed = { $count ->
    [one] { $shown } gets a new name
   *[other] { $shown } get new names
}
conflict-overwritten = { $shown } overwritten
conflict-show = Show conflicts
conflict-list-heading = { $count ->
    [one] { $shown } item already there
   *[other] { $shown } items already there
}
conflict-column-copied = Being copied
conflict-column-moved = Being moved
conflict-column-there = Already there
conflict-list-more = { $shown } more not listed
conflict-back = Back
conflict-folder = Folder
conflict-unreadable = Not readable
paste-virtual-refused = { $count ->
    [one] Not pasted because its name was refused: { $names }
   *[other] Not pasted because their names were refused: { $names }
}
paste-virtual-reading = Reading the pasted files…
paste-virtual-stalled = The remote session stopped sending data for “{ $name }”.
paste-virtual-failed = “{ $name }” could not be read from the other program: { $error }
paste-virtual-short = “{ $name }” ended before all of it arrived, so it was not saved.
paste-virtual-mark-failed = “{ $name }” was not saved because Navo could not mark it as a file from the internet: { $error }
paste-virtual-damaged = The file list on the clipboard is damaged.
paste-virtual-same-name = Another pasted item has the same name
paste-name-not-unicode = The name is not valid Unicode
paste-name-empty = The name is empty
paste-name-absolute = The name is an absolute path
paste-name-drive = The name points to a drive
paste-name-stream = The name points to an alternate data stream
paste-name-traversal = The name leaves the target folder
paste-name-empty-part = The name has an empty folder part
paste-name-character = The name contains { $char }
paste-name-dot = A name cannot be . or ..
paste-name-trailing = The name ends with a space or a dot
paste-name-reserved = Windows reserves this name
paste-name-too-long = The name is too long
paste-virtual-list-stalled = The other program stopped sending the list of pasted files.
paste-virtual-list-failed = Navo could not read the list of pasted files: { $error }
results-changed = “{ $path }” changed since the search, so nothing was copied or moved.
results-partial-path = “{ $path }” is not a full path, so nothing was copied or moved.
results-link-loop = “{ $path }” has too many links to follow, so nothing was copied or moved.
results-link-unreadable = “{ $path }” is a link Navo could not follow, so nothing was copied or moved.
results-into-source = “{ $path }” is inside the selected folder “{ $inside }”, so nothing was copied or moved.
results-overwrites-source = “{ $path }” is a selected source or holds one, so nothing was copied or moved.
results-identity-unreadable = Navo could not tell which file “{ $path }” is, so nothing was copied or moved.
results-volume-changed = “{ $path }” now leads to another drive, so nothing was copied or moved.
