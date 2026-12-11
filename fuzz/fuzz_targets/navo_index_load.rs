#![no_main]

use std::io::Write;

use libfuzzer_sys::fuzz_target;
use navo_index::file::load_with_ids;

fuzz_target!(|data: &[u8]| {
    if data.is_empty() {
        return;
    }
    let Ok(mut tmp) = tempfile::NamedTempFile::new() else {
        return;
    };
    if tmp.write_all(data).is_err() || tmp.flush().is_err() {
        return;
    }
    let _ = load_with_ids(tmp.path());
});
