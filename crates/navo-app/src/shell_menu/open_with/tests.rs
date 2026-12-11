use std::collections::{HashMap, HashSet};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use navo_ui::window_view::{OpenWithProvider, Reply};

use super::{
    AssociationBackend, OpenWithService, RawAssociation, normalize_extension, resolve_associations,
};

#[derive(Default)]
struct FakeBackend {
    records: Mutex<HashMap<String, Vec<RawAssociation>>>,
    files: Mutex<HashSet<String>>,
    env: Mutex<HashMap<String, String>>,
    lookups: Mutex<Vec<String>>,
    on_enter_lookup: Mutex<Option<std::sync::mpsc::SyncSender<()>>>,
    block_lookup: Mutex<Option<std::sync::mpsc::Receiver<()>>>,
}

impl FakeBackend {
    fn add_file(&self, path: &str) {
        self.files.lock().unwrap().insert(path.to_ascii_lowercase());
    }

    fn remove_file(&self, path: &str) {
        self.files
            .lock()
            .unwrap()
            .remove(&path.to_ascii_lowercase());
    }

    fn set_env(&self, key: &str, value: &str) {
        self.env
            .lock()
            .unwrap()
            .insert(key.to_ascii_uppercase(), value.to_owned());
    }

    fn set_records(&self, ext: &str, items: Vec<RawAssociation>) {
        self.records.lock().unwrap().insert(ext.to_owned(), items);
    }
}

impl AssociationBackend for FakeBackend {
    fn enumerate(&self, ext: &str) -> Vec<RawAssociation> {
        self.lookups.lock().unwrap().push(ext.to_owned());
        if let Some(entered) = self.on_enter_lookup.lock().unwrap().take() {
            let _ = entered.send(());
        }
        if let Some(rx) = self.block_lookup.lock().unwrap().take() {
            let _ = rx.recv_timeout(Duration::from_secs(5));
        }
        self.records
            .lock()
            .unwrap()
            .get(ext)
            .cloned()
            .unwrap_or_default()
    }

    fn env_var(&self, name: &str) -> Option<String> {
        self.env
            .lock()
            .unwrap()
            .get(&name.to_ascii_uppercase())
            .cloned()
    }

    fn file_exists(&self, path: &Path) -> bool {
        self.files
            .lock()
            .unwrap()
            .contains(&path.to_string_lossy().to_ascii_lowercase())
    }

    fn search_path(&self, exe_name: &str) -> Option<PathBuf> {
        let candidate = PathBuf::from(format!(r"C:\Windows\System32\{exe_name}"));
        self.file_exists(&candidate).then_some(candidate)
    }
}

fn wait_reply<T>(reply: &Reply<T>) -> Result<T, String> {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        if let Some(answer) = reply() {
            return answer;
        }
        assert!(Instant::now() < deadline, "open_with reply timed out");
        std::thread::yield_now();
    }
}

fn raw_cmd(name: Option<&str>, command: &str) -> RawAssociation {
    RawAssociation {
        name: name.map(str::to_owned),
        command: Some(command.to_owned()),
        app_path: None,
        has_delegate_execute: false,
    }
}

#[test]
fn rejects_missing_malformed_delegate_only_and_shell_interpreters() {
    let backend = FakeBackend::default();
    backend.set_env("SystemRoot", r"C:\Windows");
    backend.add_file(r"C:\Program Files\My Editor\editor.exe");
    backend.add_file(r"C:\Windows\System32\cmd.exe");
    backend.add_file(r"C:\Windows\System32\WindowsPowerShell\v1.0\powershell.exe");
    backend.add_file(r"C:\Program Files\PowerShell\7\pwsh.exe");
    backend.add_file(r"C:\Windows\System32\wscript.exe");
    backend.add_file(r"C:\Windows\System32\cscript.exe");
    backend.add_file(r"C:\Windows\System32\mshta.exe");
    backend.add_file(r"C:\Windows\System32\rundll32.exe");
    backend.add_file(r"C:\Tools\helper.bat");
    backend.add_file(r"C:\Tools\script.ps1");

    let raw = vec![
        // Missing on disk
        raw_cmd(Some("Ghost"), r#""C:\Missing\ghost.exe" "%1""#),
        // Malformed: empty / unterminated quote / unresolved env / non-exe / UNC
        raw_cmd(Some("Empty"), "   "),
        raw_cmd(
            Some("BrokenQuote"),
            r#""C:\Program Files\My Editor\editor.exe"#,
        ),
        raw_cmd(Some("BadEnv"), r#""%NO_SUCH_DIR%\app.exe" "%1""#),
        raw_cmd(Some("Batch"), r#""C:\Tools\helper.bat" "%1""#),
        raw_cmd(Some("Ps1"), r#""C:\Tools\script.ps1" "%1""#),
        raw_cmd(Some("Unc"), r#""\\server\share\editor.exe" "%1""#),
        // DelegateExecute-only with no .exe command
        RawAssociation {
            name: Some("StoreOnly".to_owned()),
            command: None,
            app_path: None,
            has_delegate_execute: true,
        },
        // Blocked shell/script interpreters
        raw_cmd(Some("Cmd"), r#""%SystemRoot%\System32\cmd.exe" /c "%1""#),
        raw_cmd(
            Some("PS"),
            r#""%SystemRoot%\System32\WindowsPowerShell\v1.0\powershell.exe" -File "%1""#,
        ),
        raw_cmd(
            Some("Pwsh"),
            r#""C:\Program Files\PowerShell\7\pwsh.exe" "%1""#,
        ),
        raw_cmd(
            Some("WScript"),
            r#""%SystemRoot%\System32\wscript.exe" "%1""#,
        ),
        raw_cmd(
            Some("CScript"),
            r#""%SystemRoot%\System32\cscript.exe" "%1""#,
        ),
        raw_cmd(Some("Mshta"), r#""%SystemRoot%\System32\mshta.exe" "%1""#),
        raw_cmd(
            Some("Rundll"),
            r#""%SystemRoot%\System32\rundll32.exe" shell32.dll,%1"#,
        ),
        // Valid quoted path with spaces
        raw_cmd(
            Some("My Editor"),
            r#""C:\Program Files\My Editor\editor.exe" --reuse "%1""#,
        ),
    ];

    let resolved = resolve_associations(&raw, &backend);
    assert_eq!(
        resolved.len(),
        1,
        "only the valid app must survive: {resolved:?}"
    );
    assert_eq!(resolved[0].name, "My Editor");
    assert_eq!(
        resolved[0].exe,
        PathBuf::from(r"C:\Program Files\My Editor\editor.exe")
    );
}

#[test]
fn deduplicates_case_variants_and_resolves_unquoted_paths_with_spaces_and_env() {
    let backend = FakeBackend::default();
    backend.set_env("SystemRoot", r"C:\Windows");
    backend.add_file(r"C:\Windows\System32\notepad.exe");
    backend.add_file(r"C:\Program Files\Fast View\viewer.exe");

    let raw = vec![
        // Indirect MUI string should fall back to clean file stem
        raw_cmd(
            Some(r"@%SystemRoot%\system32\notepad.exe,-469"),
            r"%SystemRoot%\system32\NOTEPAD.EXE %1",
        ),
        // Duplicate lowercase variant via bare filename
        raw_cmd(Some("Duplicate Notepad"), "notepad.exe %1"),
        // Unquoted path containing spaces
        raw_cmd(
            Some("Fast View"),
            r"C:\Program Files\Fast View\viewer.exe /open %1",
        ),
    ];

    let resolved = resolve_associations(&raw, &backend);
    assert_eq!(resolved.len(), 2, "{resolved:?}");
    assert_eq!(resolved[0].name, "NOTEPAD");
    assert_eq!(resolved[1].name, "Fast View");
    assert_eq!(
        resolved[1].exe,
        PathBuf::from(r"C:\Program Files\Fast View\viewer.exe")
    );
}

#[test]
fn launches_registered_exe_with_raw_osstr_argv_and_rejects_stale_or_unknown_ids() {
    let backend = Arc::new(FakeBackend::default());
    backend.add_file(r"C:\Program Files\My Editor\editor.exe");
    backend.set_records(
        ".txt",
        vec![raw_cmd(
            Some("My Editor"),
            r#""C:\Program Files\My Editor\editor.exe" --ignore-me "%1""#,
        )],
    );

    type LaunchLog = Arc<Mutex<Vec<(PathBuf, Vec<OsString>)>>>;
    let launched: LaunchLog = Arc::default();
    let sink = launched.clone();
    let service = OpenWithService::with_backend(
        backend.clone(),
        Arc::new(move |exe, args| {
            sink.lock()
                .unwrap()
                .push((exe.to_path_buf(), args.to_vec()));
            Ok(())
        }),
        16,
    );

    let apps = wait_reply(&service.lookup_open_with(".txt")).expect("lookup ok");
    assert_eq!(apps.len(), 1);
    let app_id = apps[0].id.clone();

    // Launch single target with spaces and shell metacharacters; verbatim prefix stripped.
    let target = vec![PathBuf::from(r"\\?\C:\Users\admin\My Notes & Plan (1).txt")];
    wait_reply(&service.launch_open_with(&app_id, &target)).expect("launch ok");
    let calls = launched.lock().unwrap();
    assert_eq!(calls.len(), 1);
    assert_eq!(
        calls[0].0,
        PathBuf::from(r"C:\Program Files\My Editor\editor.exe")
    );
    assert_eq!(
        calls[0].1,
        vec![OsString::from(r"C:\Users\admin\My Notes & Plan (1).txt")]
    );
    drop(calls);

    // Multi-file and empty launches are refused defensively without invoking the launcher.
    let multi = vec![
        PathBuf::from(r"\\?\C:\Users\admin\My Notes & Plan (1).txt"),
        PathBuf::from(r"C:\work\second file.txt"),
    ];
    let err = wait_reply(&service.launch_open_with(&app_id, &multi)).unwrap_err();
    assert!(!err.is_empty());
    let err = wait_reply(&service.launch_open_with(&app_id, &[])).unwrap_err();
    assert!(!err.is_empty());
    assert_eq!(launched.lock().unwrap().len(), 1);

    // Background cache invalidation clears cached extension lists without breaking an already-open
    // menu item's launch authorization (disk existence is still re-checked at launch).
    service.invalidate_open_with();
    assert!(service.cached_open_with(".txt").is_none());
    wait_reply(&service.launch_open_with(&app_id, &target)).expect("still launchable after tick");
    assert_eq!(launched.lock().unwrap().len(), 2);

    // Unknown / arbitrary app_id is refused.
    let err =
        wait_reply(&service.launch_open_with(r"c:\windows\system32\cmd.exe", &target)).unwrap_err();
    assert!(!err.is_empty());

    // Stale exe removed from disk after lookup is refused on launch.
    backend.remove_file(r"C:\Program Files\My Editor\editor.exe");
    let err = wait_reply(&service.launch_open_with(&app_id, &target)).unwrap_err();
    assert!(!err.is_empty());
}

#[test]
fn handles_no_association_bounded_lru_eviction_and_cache_invalidation() {
    let backend = Arc::new(FakeBackend::default());
    backend.add_file(r"C:\Apps\a.exe");
    backend.add_file(r"C:\Apps\b.exe");
    backend.add_file(r"C:\Apps\c.exe");
    backend.set_records(
        ".a",
        vec![raw_cmd(Some("App A"), r#""C:\Apps\a.exe" "%1""#)],
    );
    backend.set_records(
        ".b",
        vec![raw_cmd(Some("App B"), r#""C:\Apps\b.exe" "%1""#)],
    );
    backend.set_records(
        ".c",
        vec![raw_cmd(Some("App C"), r#""C:\Apps\c.exe" "%1""#)],
    );

    let service = OpenWithService::with_backend(backend.clone(), Arc::new(|_, _| Ok(())), 2);

    // Unassociated extension caches cleanly as empty.
    assert!(service.cached_open_with(".unknown").is_none());
    let empty = wait_reply(&service.lookup_open_with(".unknown")).expect("empty ok");
    assert!(empty.is_empty());
    assert_eq!(service.cached_open_with(".unknown"), Some(Vec::new()));

    // Fill capacity=2 with .a and .b, touch .a so .b is LRU, then insert .c -> evicts .b.
    assert_eq!(
        wait_reply(&service.lookup_open_with(".a")).unwrap().len(),
        1
    );
    assert_eq!(
        wait_reply(&service.lookup_open_with(".b")).unwrap().len(),
        1
    );
    assert!(service.cached_open_with(".a").is_some());
    assert_eq!(
        wait_reply(&service.lookup_open_with(".c")).unwrap().len(),
        1
    );
    assert!(service.cached_open_with(".a").is_some(), ".a was MRU");
    assert!(
        service.cached_open_with(".c").is_some(),
        ".c was just inserted"
    );
    assert!(
        service.cached_open_with(".b").is_none(),
        ".b must be evicted by LRU"
    );

    // Invalidation clears cache and prevents stale in-flight lookup from repopulating it.
    let (entered_tx, entered_rx) = std::sync::mpsc::sync_channel(1);
    let (tx, rx) = std::sync::mpsc::sync_channel(1);
    *backend.on_enter_lookup.lock().unwrap() = Some(entered_tx);
    *backend.block_lookup.lock().unwrap() = Some(rx);
    let inflight = service.lookup_open_with(".b");
    entered_rx
        .recv_timeout(Duration::from_secs(2))
        .expect("worker entered enumerate");
    service.invalidate_open_with();
    assert!(service.cached_open_with(".a").is_none());
    assert!(service.cached_open_with(".c").is_none());
    let _ = tx.send(());
    let _ = wait_reply(&inflight);
    assert!(
        service.cached_open_with(".b").is_none(),
        "stale lookup from before invalidation must not repopulate cache"
    );
    assert_eq!(normalize_extension("TXT"), Some(".txt".to_owned()));
    assert_eq!(normalize_extension(""), None);
    assert_eq!(normalize_extension(".."), None);
}
