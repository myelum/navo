//! Line-comment tokens for languages recognised by `sidewise-kit`.

use super::canonical;

/// How a language comments out a single line: a prefix (`//`, `#`, `--`) or inline delimiters
/// (`/*` / `*/`, `<!--` / `-->`) when the language has no line-comment syntax.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommentToken {
    Line(&'static str),
    Wrap(&'static str, &'static str),
}

/// Returns the comment token for `language` (canonical name or alias), or `None` for formats
/// without comments (plain text, JSON, diff, or unknown languages).
#[must_use]
pub fn line_comment(language: &str) -> Option<CommentToken> {
    let name = canonical(language)?;
    match name {
        "c" | "cpp" | "csharp" | "go" | "java" | "javascript" | "json5" | "kotlin" | "objc"
        | "php" | "proto" | "rust" | "scala" | "swift" | "tsx" | "typescript" | "zig" => {
            Some(CommentToken::Line("//"))
        }
        "bash" | "cmake" | "dockerfile" | "elixir" | "graphql" | "make" | "perl" | "powershell"
        | "properties" | "python" | "r" | "ruby" | "toml" | "yaml" => Some(CommentToken::Line("#")),
        "lua" | "sql" => Some(CommentToken::Line("--")),
        "asm" | "ini" => Some(CommentToken::Line(";")),
        "latex" => Some(CommentToken::Line("%")),
        "batch" => Some(CommentToken::Line("REM")),
        "css" => Some(CommentToken::Wrap("/*", "*/")),
        "astro" | "html" | "markdown" | "svelte" | "xml" => Some(CommentToken::Wrap("<!--", "-->")),
        "ejs" | "erb" => Some(CommentToken::Wrap("<%#", "%>")),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::{CommentToken, line_comment};

    #[test]
    fn common_languages_resolve_expected_comment_tokens() {
        assert_eq!(line_comment("rust"), Some(CommentToken::Line("//")));
        assert_eq!(line_comment("c++"), Some(CommentToken::Line("//")));
        assert_eq!(line_comment("python"), Some(CommentToken::Line("#")));
        assert_eq!(line_comment("shell"), Some(CommentToken::Line("#")));
        assert_eq!(line_comment("sql"), Some(CommentToken::Line("--")));
        assert_eq!(line_comment("css"), Some(CommentToken::Wrap("/*", "*/")));
        assert_eq!(
            line_comment("html"),
            Some(CommentToken::Wrap("<!--", "-->"))
        );
        assert_eq!(line_comment("json"), None);
        assert_eq!(line_comment("text"), None);
        assert_eq!(line_comment("unknown"), None);
    }
}
