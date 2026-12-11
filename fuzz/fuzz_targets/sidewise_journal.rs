#![no_main]

use libfuzzer_sys::fuzz_target;
use sidewise_journal::{JobId, decode, encode};

fuzz_target!(|data: &[u8]| {
    let log = decode(data);
    for record in &log.records {
        let encoded = encode(record);
        let _ = decode(encoded.as_bytes());
    }
    if let Ok(text) = std::str::from_utf8(data) {
        let _ = JobId::try_from(text.to_owned());
    }
});
