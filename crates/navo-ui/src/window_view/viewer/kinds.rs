mod archive;
mod font;
mod hex;
mod image;
mod markdown;
mod pdf;
mod table;
mod text;
mod tree;

use super::syntax::LanguageChoice;
use std::any::Any;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use navo_core::Location;
use navo_core::encoding::Encoding;

use super::FileHooks;
use super::body::{Attach, ViewerBody};
use crate::commands::CommandSpec;
use crate::prelude::*;

pub use crate::compare_diff::EDIT_LIMIT;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Slot {
    Text = 1,
    Hex = 3,
    Rich = 5,
}

impl Slot {
    /// The commands of the plain key and of the Alt key that show this slot.
    pub(super) fn commands(self) -> (&'static str, &'static str) {
        match self {
            Self::Text => ("lister.show_text", "viewer.show_text"),
            Self::Hex => ("lister.show_hex", "viewer.show_hex"),
            Self::Rich => ("lister.show_rich", "viewer.show_rich"),
        }
    }

    pub(super) fn alt_key(self) -> &'static str {
        match self {
            Self::Text => "Alt+1",
            Self::Hex => "Alt+3",
            Self::Rich => "Alt+5",
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct Sniff<'a> {
    pub head: &'a [u8],
    pub name: &'a str,
    pub len: u64,
}

impl Sniff<'_> {
    #[must_use]
    pub fn looks_binary(&self) -> bool {
        navo_core::encoding::looks_binary(self.head)
    }
}

pub(super) use image::{IMAGE_ID, is_image_name};
pub(super) use pdf::PDF_ID;
pub(super) use text::{paged_text, take_later};

pub type Loaded = Box<dyn Any + Send>;

pub struct Declined(pub &'static str);

const CANCELLED: &str = "The viewer closed before the file opened.";

#[derive(Clone, Copy)]
#[non_exhaustive]
pub struct Load<'a> {
    pub hooks: &'a FileHooks,
    pub location: &'a Location,
    pub sniff: &'a Sniff<'a>,
    pub cancel: &'a AtomicBool,
    pub encoding: Option<&'static Encoding>,
    pub(in crate::window_view::viewer) language: &'a LanguageChoice,
}

/// The choice a fresh `Load` carries until `in_language` replaces it.
static AUTO: LanguageChoice = LanguageChoice::Auto;

impl<'a> Load<'a> {
    #[must_use]
    pub fn new(
        hooks: &'a FileHooks,
        location: &'a Location,
        sniff: &'a Sniff<'a>,
        cancel: &'a AtomicBool,
    ) -> Self {
        Self {
            hooks,
            location,
            sniff,
            cancel,
            encoding: None,
            language: &AUTO,
        }
    }

    #[must_use]
    pub fn in_encoding(self, encoding: Option<&'static Encoding>) -> Self {
        Self { encoding, ..self }
    }

    /// Sets the language choice the text kind highlights with.
    #[must_use]
    pub(in crate::window_view::viewer) fn in_language(self, language: &'a LanguageChoice) -> Self {
        Self { language, ..self }
    }

    /// Fails when the viewer has already closed or cancelled this load.
    pub fn ensure_open(&self) -> Result<(), String> {
        if self.cancel.load(Ordering::Relaxed) {
            Err(CANCELLED.to_owned())
        } else {
            Ok(())
        }
    }
}

pub trait ViewerKind: Send + Sync {
    fn id(&self) -> &'static str;
    fn name(&self) -> &'static str;
    fn slot(&self) -> Slot;
    fn score(&self, sniff: &Sniff<'_>) -> u8;
    fn load(&self, load: Load<'_>) -> Result<Loaded, String>;
    fn attach(
        &self,
        attach: Attach,
        window: &mut Window,
        cx: &mut App,
    ) -> Result<Box<dyn ViewerBody>, String>;

    fn editable(&self, _: &Sniff<'_>) -> bool {
        false
    }

    fn reuse(&self, _: &dyn ViewerBody, _: &Sniff<'_>, _: &mut App) -> bool {
        false
    }

    fn declined(&self, _: &Sniff<'_>) -> Option<&'static str> {
        None
    }

    /// The palette commands this kind adds while one of its viewers is open.
    fn commands(&self) -> &'static [CommandSpec] {
        &[]
    }

    /// Action namespaces owned by this kind, bound once per keymap pass by [`Kinds::bind_keys`].
    fn key_namespaces(&self) -> &'static [&'static str] {
        &[]
    }

    /// Binds this kind's action keybindings at start-up and whenever `keymap.toml` reloads.
    fn bind_keys(&self, _cx: &mut App) {}
}

pub type Kind = Arc<dyn ViewerKind>;

#[derive(Clone)]
pub struct Kinds(Vec<Kind>);

impl Kinds {
    #[must_use]
    pub fn builtin() -> Self {
        Self(vec![
            Arc::new(text::Text),
            Arc::new(hex::Hex),
            Arc::new(image::Image),
            Arc::new(tree::TreeKind),
            Arc::new(table::TableKind),
            Arc::new(markdown::MarkdownKind),
            Arc::new(archive::Archive),
            Arc::new(font::Font),
            Arc::new(pdf::Pdf),
        ])
    }

    #[must_use]
    pub fn with(mut self, kind: impl ViewerKind + 'static) -> Self {
        self.0.push(Arc::new(kind));
        self
    }

    #[must_use]
    pub fn choose(&self, sniff: &Sniff<'_>) -> Vec<Kind> {
        let mut scored: Vec<(u8, Kind)> = self
            .0
            .iter()
            .map(|kind| (kind.score(sniff), kind.clone()))
            .filter(|(score, _)| *score > 0)
            .collect();
        scored.sort_by_key(|(score, _)| std::cmp::Reverse(*score));
        scored.into_iter().map(|(_, kind)| kind).collect()
    }

    #[must_use]
    pub fn declined(&self, sniff: &Sniff<'_>) -> Option<&'static str> {
        self.0.iter().find_map(|kind| kind.declined(sniff))
    }

    /// Binds keybindings for every registered viewer kind, binding each declared namespace once.
    pub fn bind_keys(&self, cx: &mut App) {
        let mut bound = std::collections::HashSet::new();
        for kind in &self.0 {
            for &namespace in kind.key_namespaces().iter().filter(|&&ns| bound.insert(ns)) {
                crate::commands::bind_namespace(cx, namespace);
            }
            kind.bind_keys(cx);
        }
    }
}

pub(super) fn extension(name: &str) -> Option<String> {
    let (_, extension) = name.rsplit_once('.')?;
    Some(extension.to_ascii_lowercase())
}

/// Reports whether `name` has an ASCII-lowercased extension in `list`.
#[must_use]
pub fn named(name: &str, list: &[&str]) -> bool {
    extension(name).is_some_and(|extension| list.contains(&extension.as_str()))
}

pub(super) fn first_byte(head: &[u8]) -> Option<u8> {
    let head = head.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(head);
    head.iter()
        .copied()
        .find(|byte| !byte.is_ascii_whitespace())
}

#[cfg(test)]
mod tests;
