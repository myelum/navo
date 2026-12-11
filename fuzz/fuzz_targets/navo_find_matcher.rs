#![no_main]

use std::io::Cursor;
use std::sync::atomic::AtomicBool;

use libfuzzer_sys::fuzz_target;
use navo_core::find::{Compiled, FindQuery, scan};

fuzz_target!(|data: &[u8]| {
    let (query_bytes, haystack) = match data.iter().position(|&byte| byte == 0) {
        Some(split) => (&data[..split], &data[split + 1..]),
        None => {
            let split = data.len().min(64);
            (&data[..split], &data[split..])
        }
    };
    let query_text = String::from_utf8_lossy(query_bytes);
    let query = FindQuery::parse(&query_text);
    if let Ok(compiled) = Compiled::new(&query) {
        if let Some(filter) = compiled.name_filter() {
            let _ = filter.matches(&query_text);
        }
        if let Ok(text) = std::str::from_utf8(haystack) {
            let _ = compiled.first_span(text);
            let mut spans = Vec::new();
            compiled.spans(text, &mut spans);
        }
        let cancel = AtomicBool::new(false);
        let _ = scan(Cursor::new(haystack), &compiled, &cancel);
    }
});
