//! Tester-only JSONL telemetry for native context menu latency and lazy child fills.
//!
//! Compiled as inline no-ops when the `tester` feature is disabled.

#[cfg(feature = "tester")]
mod imp {
    use std::collections::HashMap;
    use std::fs::{File, OpenOptions};
    use std::io::{BufWriter, Write};
    use std::sync::{Mutex, OnceLock};
    use std::time::Instant;

    pub(crate) type Mark = Instant;

    struct Sink {
        origin: Instant,
        writer: BufWriter<File>,
        opens: HashMap<u64, Instant>,
        children: HashMap<(u64, &'static str), Instant>,
        active_menu: Option<u64>,
    }

    static SINK: OnceLock<Option<Mutex<Sink>>> = OnceLock::new();

    fn sink_at(origin: Instant) -> Option<&'static Mutex<Sink>> {
        SINK.get_or_init(|| {
            let path = std::env::var_os("NAVO_TESTER_CM_TRACE")?;
            if path.is_empty() {
                return None;
            }
            let file = OpenOptions::new()
                .create(true)
                .append(true)
                .open(path)
                .ok()?;
            Some(Mutex::new(Sink {
                origin,
                writer: BufWriter::new(file),
                opens: HashMap::new(),
                children: HashMap::new(),
                active_menu: None,
            }))
        })
        .as_ref()
    }

    fn sink() -> Option<&'static Mutex<Sink>> {
        sink_at(Instant::now())
    }

    fn emit(sink: &mut Sink, line: &str) {
        let _ = writeln!(sink.writer, "{line}");
        let _ = sink.writer.flush();
    }

    fn us_since(origin: Instant, at: Instant) -> u128 {
        at.saturating_duration_since(origin).as_micros()
    }

    pub(crate) fn mark() -> Mark {
        Instant::now()
    }

    pub(crate) fn set_active_menu(id: Option<u64>) {
        let Some(lock) = sink() else {
            return;
        };
        if let Ok(mut guard) = lock.lock() {
            guard.active_menu = id;
        }
    }

    pub(crate) fn open_begin(id: u64, kind: &'static str, extended: bool, started: Mark) {
        let Some(lock) = sink_at(started) else {
            return;
        };
        if let Ok(mut guard) = lock.lock() {
            guard.active_menu = Some(id);
            guard.opens.insert(id, started);
            let t_us = us_since(guard.origin, started);
            let line = format!(
                "{{\"event\":\"open_begin\",\"id\":{id},\"kind\":\"{kind}\",\"extended\":{extended},\"t_us\":{t_us}}}"
            );
            emit(&mut guard, &line);
        }
    }

    pub(crate) fn root_ready(id: u64) {
        let Some(lock) = sink() else {
            return;
        };
        if let Ok(mut guard) = lock.lock() {
            let now = Instant::now();
            let root_ms = guard.opens.get(&id).map_or(0.0, |start| {
                now.saturating_duration_since(*start).as_secs_f64() * 1000.0
            });
            let t_us = us_since(guard.origin, now);
            let line = format!(
                "{{\"event\":\"root_ready\",\"id\":{id},\"root_ms\":{root_ms:.4},\"t_us\":{t_us}}}"
            );
            emit(&mut guard, &line);
        }
    }

    pub(crate) fn first_present(id: u64) {
        let Some(lock) = sink() else {
            return;
        };
        if let Ok(mut guard) = lock.lock() {
            let now = Instant::now();
            let present_ms = guard.opens.get(&id).map_or(0.0, |start| {
                now.saturating_duration_since(*start).as_secs_f64() * 1000.0
            });
            let t_us = us_since(guard.origin, now);
            let line = format!(
                "{{\"event\":\"first_present\",\"id\":{id},\"present_ms\":{present_ms:.4},\"t_us\":{t_us}}}"
            );
            emit(&mut guard, &line);
        }
    }

    pub(crate) fn child_request(id: u64, kind: &'static str) {
        let Some(lock) = sink() else {
            return;
        };
        if let Ok(mut guard) = lock.lock() {
            let now = Instant::now();
            guard.active_menu = Some(id);
            guard.children.insert((id, kind), now);
            let t_us = us_since(guard.origin, now);
            let line = format!(
                "{{\"event\":\"child_request\",\"id\":{id},\"kind\":\"{kind}\",\"t_us\":{t_us}}}"
            );
            emit(&mut guard, &line);
        }
    }

    pub(crate) fn child_complete(id: u64, kind: &'static str, items: usize, ok: bool) {
        let Some(lock) = sink() else {
            return;
        };
        if let Ok(mut guard) = lock.lock() {
            let now = Instant::now();
            let child_ms = guard.children.remove(&(id, kind)).map_or(0.0, |start| {
                now.saturating_duration_since(start).as_secs_f64() * 1000.0
            });
            let t_us = us_since(guard.origin, now);
            let line = format!(
                "{{\"event\":\"child_complete\",\"id\":{id},\"kind\":\"{kind}\",\"items\":{items},\"ok\":{ok},\"child_ms\":{child_ms:.4},\"t_us\":{t_us}}}"
            );
            emit(&mut guard, &line);
        }
    }

    pub fn record_shell_open_call(extended: bool, delay_ms: u64) {
        let Some(lock) = sink() else {
            return;
        };
        if let Ok(mut guard) = lock.lock() {
            let now = Instant::now();
            let t_us = us_since(guard.origin, now);
            let id_field = guard
                .active_menu
                .map_or_else(String::new, |id| format!("\"id\":{id},"));
            let line = format!(
                "{{\"event\":\"shell_open_call\",{id_field}\"kind\":\"open\",\"extended\":{extended},\"delay_ms\":{delay_ms},\"t_us\":{t_us}}}"
            );
            emit(&mut guard, &line);
        }
    }

    pub fn record_shell_call(kind: &'static str, extended: bool) {
        let Some(lock) = sink() else {
            return;
        };
        if let Ok(mut guard) = lock.lock() {
            let now = Instant::now();
            let t_us = us_since(guard.origin, now);
            let id_field = guard
                .active_menu
                .map_or_else(String::new, |id| format!("\"id\":{id},"));
            let line = format!(
                "{{\"event\":\"shell_call\",{id_field}\"kind\":\"{kind}\",\"extended\":{extended},\"t_us\":{t_us}}}"
            );
            emit(&mut guard, &line);
        }
    }
}

#[cfg(feature = "tester")]
pub(super) use imp::{
    child_complete, child_request, first_present, mark, open_begin, root_ready, set_active_menu,
};

#[cfg(feature = "tester")]
pub use imp::{record_shell_call, record_shell_open_call};

#[cfg(not(feature = "tester"))]
#[derive(Clone, Copy)]
pub(super) struct Mark;

#[cfg(not(feature = "tester"))]
#[inline]
pub(super) fn mark() -> Mark {
    Mark
}

#[cfg(not(feature = "tester"))]
#[inline]
pub(super) fn set_active_menu(_id: Option<u64>) {}

#[cfg(not(feature = "tester"))]
#[inline]
pub(super) fn open_begin(_id: u64, _kind: &'static str, _extended: bool, _started: Mark) {}

#[cfg(not(feature = "tester"))]
#[inline]
pub(super) fn root_ready(_id: u64) {}

#[cfg(not(feature = "tester"))]
#[inline]
pub(super) fn child_request(_id: u64, _kind: &'static str) {}

#[cfg(not(feature = "tester"))]
#[inline]
pub(super) fn child_complete(_id: u64, _kind: &'static str, _items: usize, _ok: bool) {}
