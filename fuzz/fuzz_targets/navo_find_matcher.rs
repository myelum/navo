#![no_main]

use std::io::Cursor;
use std::sync::atomic::AtomicBool;

use libfuzzer_sys::fuzz_target;
use navo_core::find::{Compiled, FindQuery, scan};

fuzz_target!(|data: &[u8]| {
    let split = data
        .iter()
        .position(|&byte| byte == 0)
        .unwrap_or(data.len().min(64));
    let (query_bytes, haystack) = if split < data.len() {
        (&data[..split], &data[split + 1..])
    } else {
        (data, &[][..])
    };
    let query_text = String::from_utf8_lossy(query_bytes);
    let query = FindQuery::parse(&query_text);
    if let Ok(compiled) = Compiled::new(&query) {
        if let Some(filter) = compiled.name_filter() {
            let _ = filter.matches(&query_text);
        }
        let cancel = AtomicBool::new(false);
        let _ = scan(Cursor::new(haystack), &compiled, &cancel);
    }
});
