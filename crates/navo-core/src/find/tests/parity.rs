use std::io::{self, Read};
use std::sync::atomic::AtomicBool;

use aho_corasick::AhoCorasick;
use encoding_rs::WINDOWS_1252;
use memchr::memmem;
use regex::RegexBuilder;

use crate::find::{Compiled, FileHits, FindQuery, LineHit, Skip, TextEncoding, scan};

type TestResult = Result<(), Box<dyn std::error::Error>>;

/// Reader that yields at most `chunk_size` bytes per `read()` call.
struct ChunkedReader<'a> {
    data: &'a [u8],
    pos: usize,
    chunk_size: usize,
}

impl<'a> ChunkedReader<'a> {
    fn new(data: &'a [u8], chunk_size: usize) -> Self {
        Self {
            data,
            pos: 0,
            chunk_size,
        }
    }
}

impl Read for ChunkedReader<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.pos >= self.data.len() {
            return Ok(0);
        }
        let take = (self.data.len() - self.pos)
            .min(self.chunk_size)
            .min(buf.len());
        buf[..take].copy_from_slice(&self.data[self.pos..self.pos + take]);
        self.pos += take;
        Ok(take)
    }
}

/// Independent unoptimized line-by-line reference scanner for narrow files.
fn reference_scan(data: &[u8], query: &FindQuery) -> Result<FileHits, Box<dyn std::error::Error>> {
    let head = &data[..data.len().min(8192)];
    if head.contains(&0) {
        return Ok(FileHits {
            skipped: Some(Skip::Binary),
            ..FileHits::default()
        });
    }
    if query.text.is_empty() {
        return Ok(FileHits::default());
    }
    let ref_matcher = RefMatcher::new(query)?;
    let mut found = FileHits::default();
    let mut line_no = 1u64;
    let mut start = 0;
    for at in 0..data.len() {
        if data[at] == b'\n' {
            reference_line(&data[start..at], line_no, query, &ref_matcher, &mut found);
            line_no += 1;
            start = at + 1;
        }
    }
    if start < data.len() {
        reference_line(&data[start..], line_no, query, &ref_matcher, &mut found);
    }
    Ok(found)
}

enum RefMatcher {
    Regex(regex::Regex),
    Literal(Vec<u8>),
    Fold(AhoCorasick),
}

impl RefMatcher {
    fn new(query: &FindQuery) -> Result<Self, Box<dyn std::error::Error>> {
        if query.word || query.regex {
            let pat = match (query.word, query.regex) {
                (false, _) => query.text.clone(),
                (true, true) => format!(r"\b(?:{})\b", query.text),
                (true, false) => format!(r"\b(?:{})\b", regex::escape(&query.text)),
            };
            let re = RegexBuilder::new(&pat)
                .case_insensitive(!query.case)
                .build()?;
            return Ok(Self::Regex(re));
        }
        if query.case {
            return Ok(Self::Literal(query.text.as_bytes().to_vec()));
        }
        Ok(Self::Fold(AhoCorasick::new([query.text.to_lowercase()])?))
    }

    fn matches(&self, text: &str) -> Vec<usize> {
        match self {
            Self::Regex(re) => re.find_iter(text).map(|m| m.start()).collect(),
            Self::Literal(needle) => memmem::find_iter(text.as_bytes(), needle).collect(),
            Self::Fold(ac) => fold_matches(ac, text),
        }
    }
}

fn fold_matches(ac: &AhoCorasick, text: &str) -> Vec<usize> {
    let mut folded = String::new();
    let mut offsets = Vec::new();
    for (off, ch) in text.char_indices() {
        for lc in ch.to_lowercase() {
            folded.push(lc);
            offsets.resize(folded.len(), off);
        }
    }
    ac.find_iter(&folded).map(|m| offsets[m.start()]).collect()
}

fn reference_decode(bytes: &[u8], enc: TextEncoding) -> String {
    match enc {
        TextEncoding::Auto => match std::str::from_utf8(bytes) {
            Ok(s) => s.to_owned(),
            Err(_) => WINDOWS_1252
                .decode_without_bom_handling(bytes)
                .0
                .into_owned(),
        },
        TextEncoding::Utf8 => String::from_utf8_lossy(bytes).into_owned(),
        TextEncoding::Ansi => WINDOWS_1252
            .decode_without_bom_handling(bytes)
            .0
            .into_owned(),
        TextEncoding::Dos => {
            const CP437: [char; 128] = [
                'Ç', 'ü', 'é', 'â', 'ä', 'à', 'å', 'ç', 'ê', 'ë', 'è', 'ï', 'î', 'ì', 'Ä', 'Å',
                'É', 'æ', 'Æ', 'ô', 'ö', 'ò', 'û', 'ù', 'ÿ', 'Ö', 'Ü', '¢', '£', '¥', '₧', 'ƒ',
                'á', 'í', 'ó', 'ú', 'ñ', 'Ñ', 'ª', 'º', '¿', '⌐', '¬', '½', '¼', '¡', '«', '»',
                '░', '▒', '▓', '│', '┤', '╡', '╢', '╖', '╕', '╣', '║', '╗', '╝', '╜', '╛', '┐',
                '└', '┴', '┬', '├', '─', '┼', '╞', '╟', '╚', '╔', '╩', '╦', '╠', '═', '╬', '╧',
                '╨', '╤', '╥', '╙', '╘', '╒', '╓', '╫', '╪', '┘', '┌', '█', '▄', '▌', '▐', '▀',
                'α', 'ß', 'Γ', 'π', 'Σ', 'σ', 'µ', 'τ', 'Φ', 'Θ', 'Ω', 'δ', '∞', 'φ', 'ε', '∩',
                '≡', '±', '≥', '≤', '⌠', '⌡', '÷', '≈', '°', '∙', '·', '√', 'ⁿ', '²', '■',
                '\u{a0}',
            ];
            bytes
                .iter()
                .map(|&b| {
                    if b < 0x80 {
                        char::from(b)
                    } else {
                        CP437[usize::from(b - 0x80)]
                    }
                })
                .collect()
        }
        TextEncoding::Utf16 => String::new(),
    }
}

fn reference_line(
    bytes: &[u8],
    line_no: u64,
    query: &FindQuery,
    matcher: &RefMatcher,
    found: &mut FileHits,
) {
    let mut encs: Vec<TextEncoding> = Vec::new();
    for &e in &query.encodings {
        if e != TextEncoding::Utf16 && !encs.contains(&e) {
            encs.push(e);
        }
    }
    if encs.is_empty() {
        encs.push(TextEncoding::Auto);
    }
    let mut seen = Vec::new();
    for enc in encs {
        let decoded = reference_decode(bytes, enc);
        let text = decoded.strip_suffix('\r').unwrap_or(&decoded);
        for start in matcher.matches(text) {
            let column = text[..start].chars().count();
            let at = u32::try_from(column + 1).unwrap_or(u32::MAX);
            if seen.contains(&at) {
                continue;
            }
            seen.push(at);
            found.total = found.total.saturating_add(1);
            if found.hits.len() < 1000 {
                let len = text.chars().count();
                let snip_start = column.saturating_sub(100).min(len.saturating_sub(200));
                found.hits.push(LineHit {
                    line: line_no,
                    column: at,
                    text: text.chars().skip(snip_start).take(200).collect(),
                });
            }
        }
    }
}

fn adversarial_corpus() -> Vec<u8> {
    let mut out = Vec::new();
    let lines: &[&[u8]] = &[
        b"first foo line\n",
        b"\r\n",
        b"NEEDLE needle NeEdLe nEeDlE\r\n",
        b"aaaa ababa a\n",
        b"err42 err99 ERR001 not_an_err\r\n",
        b"bare\rcr mid line foo\rbar\n",
        b"foo\r\n",
        b"\n",
        "oK OK ok OK hİ HI hi İSTANBUL İstanbul".as_bytes(),
        b"\n",
        "is IS iſ ſ ſmith foo bar foobar".as_bytes(),
        b"\r\n",
        "Die Größe zählt, größe auch, GRÖSSE, hello é, HELLO É, 😀".as_bytes(),
        b"\n",
        b"win1252: \xe9 Gr\xf6\xdfe end\n",
        b"cp437: Gr\x94\xe1e end\r\n",
        b"invalid utf8: \xff\x80 needle \xfe foo\n",
        b"trailing line without newline NeEdLe foo\r",
    ];
    for piece in lines {
        out.extend_from_slice(piece);
    }
    out
}

#[test]
fn chunk_size_and_reference_parity_across_all_query_modes() -> TestResult {
    let corpus = adversarial_corpus();
    let queries = [
        "needle",
        "a",
        "aa",
        "ok",
        "hi",
        "k",
        "i",
        "K",
        "é",
        "größe",
        "İstanbul",
        "hello é",
        "ſ",
        "case:on needle",
        "case:on NeEdLe",
        "case:on aa",
        "case:on é",
        "case:on Größe",
        "case:on hello é",
        "needle word:on",
        "case:on needle word:on",
        "ok word:on",
        "is word:on",
        "é word:on",
        "K word:on",
        "ſ word:on",
        "re:err[0-9]+",
        "re:^foo",
        "re:foo$",
        "re:^$",
        "re:(?:foo|bar)",
        "re:(?i)needle",
        r"re:\Afoo",
        r"re:foo\z",
        "re:a.b",
        "re:foo|bar word:on",
        "re:foo$ case:on",
        "Größe enc:dos",
        "Größe enc:ansi",
        "é enc:utf8",
        "foo enc:utf8,dos",
        "re:foo$ enc:ansi",
        "",
        "ext:rs",
    ];
    let chunk_sizes = [1, 7, 64, 4096, 1024 * 1024];
    let cancel = AtomicBool::new(false);

    for query_text in queries {
        let query = FindQuery::parse(query_text);
        let expected = reference_scan(&corpus, &query)?;
        let compiled = Compiled::new(&query)?;
        for &chunk_size in &chunk_sizes {
            let actual = scan(ChunkedReader::new(&corpus, chunk_size), &compiled, &cancel)?;
            assert_eq!(
                actual, expected,
                "parity mismatch for query={query_text:?} chunk_size={chunk_size}"
            );
        }
    }
    Ok(())
}

#[test]
fn multi_megabyte_boundary_spanning_matches_preserve_exact_line_numbers() -> TestResult {
    // Craft >2 MiB text with matches straddling 8 KiB PROBE, 1 MiB CHUNK, and 2 MiB boundaries.
    let mut data = Vec::with_capacity(2 * 1024 * 1024 + 4096);
    let filler = b"0123456789 alpha beta gamma delta epsilon zeta eta theta\n";
    while data.len() < 8192 - 3 {
        data.extend_from_slice(filler);
    }
    data.truncate(8192 - 4);
    data.extend_from_slice(b" NeEdLe\n");
    while data.len() < 8192 + 1024 * 1024 - 4 {
        data.extend_from_slice(filler);
    }
    data.truncate(8192 + 1024 * 1024 - 4);
    data.extend_from_slice(b" NEEDLE\r\n");
    while data.len() < 8192 + 2 * 1024 * 1024 - 3 {
        data.extend_from_slice(filler);
    }
    data.truncate(8192 + 2 * 1024 * 1024 - 3);
    data.extend_from_slice(b" needle err42 Gr\xc3\xb6\xc3\x9fe");

    let cancel = AtomicBool::new(false);
    for query_text in [
        "needle",
        "case:on NEEDLE",
        "needle word:on",
        "re:err[0-9]+",
        "größe",
    ] {
        let query = FindQuery::parse(query_text);
        let expected = reference_scan(&data, &query)?;
        let compiled = Compiled::new(&query)?;
        let actual = scan(&data[..], &compiled, &cancel)?;
        assert_eq!(actual, expected, "multi-MiB mismatch for {query_text:?}");
        assert!(actual.total >= 1, "expected hit for {query_text:?}");
    }
    Ok(())
}

#[test]
fn utf16_chunk_size_parity_across_odd_splits() -> TestResult {
    let mut le = vec![0xff, 0xfe];
    let mut be = vec![0xfe, 0xff];
    for unit in "alpha\r\nNeEdLe 😀\nlast".encode_utf16() {
        le.extend_from_slice(&unit.to_le_bytes());
        be.extend_from_slice(&unit.to_be_bytes());
    }
    let cancel = AtomicBool::new(false);
    for query_text in ["needle", "😀", "case:on NeEdLe"] {
        let compiled = Compiled::new(&FindQuery::parse(query_text))?;
        for bytes in [&le, &be] {
            let expected = scan(&bytes[..], &compiled, &cancel)?;
            for chunk_size in [1, 3, 7, 64] {
                let actual = scan(ChunkedReader::new(bytes, chunk_size), &compiled, &cancel)?;
                assert_eq!(actual, expected);
            }
        }
    }
    Ok(())
}

#[test]
fn ascii_fast_path_spans_match_unicode_folding() -> TestResult {
    let compiled = Compiled::new(&FindQuery::parse("aa"))?;
    let mut out = Vec::new();
    compiled.spans("aAaAa", &mut out);
    assert_eq!(out, [0..2, 2..4]);
    assert_eq!(compiled.first_span("xAaAy"), Some(1..3));

    let kelvin = Compiled::new(&FindQuery::parse("ok"))?;
    kelvin.spans("oK OK ok", &mut out);
    assert_eq!(out.len(), 3);
    assert_eq!(&"oK OK ok"[out[0].clone()], "oK");
    Ok(())
}

#[test]
fn unicode_lowercase_ascii_fold_set_is_complete() {
    let mut non_ascii_to_ascii = Vec::new();
    for ch in '\u{80}'..=char::MAX {
        if ch.to_lowercase().any(|lc| lc.is_ascii()) {
            non_ascii_to_ascii.push(ch);
        }
    }
    assert_eq!(non_ascii_to_ascii, ['\u{0130}', '\u{212A}']);
}

#[test]
fn regex_unicode_ascii_fold_set_is_complete() -> TestResult {
    let re = RegexBuilder::new("^[a-z]$")
        .case_insensitive(true)
        .build()?;
    let mut buf = [0u8; 4];
    let mut matches = Vec::new();
    for ch in '\u{80}'..=char::MAX {
        let s = ch.encode_utf8(&mut buf);
        if re.is_match(s) {
            matches.push(ch);
        }
    }
    assert_eq!(matches, ['\u{017F}', '\u{212A}']);
    Ok(())
}

#[test]
fn single_byte_encodings_never_emit_ascii_or_special_folds() {
    for byte in 0x80u8..=0xFF {
        let win = reference_decode(&[byte], TextEncoding::Ansi);
        let dos = reference_decode(&[byte], TextEncoding::Dos);
        for decoded in [&win, &dos] {
            for ch in decoded.chars() {
                assert!(!ch.is_ascii(), "byte {byte:#x} decoded to ASCII {ch:?}");
                assert!(
                    !matches!(ch, '\u{0130}' | '\u{017F}' | '\u{212A}'),
                    "byte {byte:#x} decoded to special fold char {ch:?}"
                );
            }
        }
    }
}

#[test]
fn compiled_is_send_and_sync() {
    fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<Compiled>();
}

#[test]
fn folded_spans_do_not_truncate_trailing_dotted_capital_i() -> TestResult {
    let compiled = Compiled::new(&FindQuery::parse("hi"))?;
    let text = "h\u{0130}";
    assert_eq!(compiled.first_span(text), Some(0..text.len()));
    let mut out = Vec::new();
    compiled.spans(text, &mut out);
    assert_eq!(out, vec![0..text.len()]);

    let embedded = "xxh\u{0130}yy";
    assert_eq!(compiled.first_span(embedded), Some(2..5));
    out.clear();
    compiled.spans(embedded, &mut out);
    assert_eq!(out, vec![2..5]);

    // Adjacent folded matches inside multi-char lowercase expansions must merge instead of overlap.
    let overlap_query = Compiled::new(&FindQuery::parse("\u{0307}i"))?;
    let dotted = "\u{0130}\u{0130}\u{0130}";
    out.clear();
    overlap_query.spans(dotted, &mut out);
    assert_eq!(out, vec![0..dotted.len()]);
    for pair in out.windows(2) {
        assert!(pair[0].end <= pair[1].start, "overlapping spans: {out:?}");
    }
    Ok(())
}
