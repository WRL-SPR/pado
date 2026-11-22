//! Every language a file can be told apart as, by its name, and the grammar that colours it. The
//! code languages are [`Lang`]'s, the ones symbols are read from; the rest (settings, documents,
//! web pages, shell scripts) are only coloured, so the index never parses them for symbols.
//!
//! One table says what a file is: the editor's colours, a language server's `languageId` and a
//! comment mark all ask it, so a `Dockerfile.dev` or `.env.local` is the same thing everywhere.
use crate::Lang;
use std::borrow::Cow;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Grammar {
    Code(Lang),
    Json,
    Yaml,
    Toml,
    Markdown,
    /// What is inside a Markdown paragraph (emphasis, code, links): a grammar of its own that
    /// the block grammar hands its text to.
    MarkdownInline,
    Html,
    Css,
    Bash,
    Dockerfile,
    Sql,
}

/// The file's name without its folders, as written.
fn base(path: &str) -> &str {
    path.rsplit(['/', '\\']).next().unwrap_or(path)
}

/// What a file is, as language servers name it (VS Code's identifiers: "rust", "shellscript",
/// "dockerfile"). Some have no grammar here ("makefile", "ignore") and are drawn plain; None for
/// a file not known at all.
pub fn language_id(path: &str) -> Option<&'static str> {
    let name = base(path).to_ascii_lowercase();
    // Files known by their whole name, before the extension is looked at.
    let by_name = match name.as_str() {
        "dockerfile" | "containerfile" => Some("dockerfile"),
        "makefile" | "gnumakefile" | "bsdmakefile" => Some("makefile"),
        "cmakelists.txt" => Some("cmake"),
        ".gitignore" | ".dockerignore" | ".npmignore" | ".prettierignore" | ".eslintignore" | ".vscodeignore" => Some("ignore"),
        ".env" => Some("dotenv"),
        ".bashrc" | ".bash_profile" | ".bash_aliases" | ".bash_logout" | ".profile" | ".zshrc" | ".zprofile" | ".zshenv" | "pkgbuild" => Some("shellscript"),
        "cargo.lock" | "poetry.lock" | "uv.lock" | "pipfile" => Some("toml"),
        "tsconfig.json" | "jsconfig.json" | ".babelrc" | ".eslintrc" | ".swcrc" => Some("jsonc"),
        _ => None,
    };
    if by_name.is_some() {
        return by_name;
    }
    // `Dockerfile.dev`, `api.dockerfile`, `.env.local`.
    if name.starts_with("dockerfile.") || name.starts_with("containerfile.") || name.ends_with(".dockerfile") || name.ends_with(".containerfile") {
        return Some("dockerfile");
    }
    if name.starts_with(".env.") {
        return Some("dotenv");
    }
    let (stem, ext) = name.rsplit_once('.')?;
    if stem.is_empty() {
        return None;
    }
    Some(match ext {
        "rs" => "rust",
        "ts" | "mts" | "cts" => "typescript",
        "tsx" => "typescriptreact",
        "js" | "mjs" | "cjs" => "javascript",
        "jsx" => "javascriptreact",
        "py" | "pyi" => "python",
        "go" => "go",
        "java" => "java",
        "cs" => "csharp",
        "c" | "h" => "c",
        "cpp" | "cc" | "cxx" | "hpp" | "hh" | "hxx" => "cpp",
        "rb" => "ruby",
        "php" => "php",
        "kt" | "kts" => "kotlin",
        "swift" => "swift",
        "json" | "jsonl" | "geojson" | "webmanifest" => "json",
        "jsonc" | "code-workspace" => "jsonc",
        "yaml" | "yml" => "yaml",
        "toml" => "toml",
        "md" | "markdown" | "mdown" | "mkd" => "markdown",
        "html" | "htm" | "xhtml" => "html",
        "css" => "css",
        "sh" | "bash" | "zsh" | "ksh" => "shellscript",
        "sql" => "sql",
        "dockerfile" => "dockerfile",
        "mk" => "makefile",
        "env" => "dotenv",
        _ => return None,
    })
}

impl Grammar {
    /// The grammar a file is coloured with; None for one drawn plain.
    pub fn of(path: &str) -> Option<Grammar> {
        Grammar::of_id(language_id(path)?)
    }

    /// The grammar for a language by its identifier ([`language_id`]).
    fn of_id(id: &str) -> Option<Grammar> {
        Some(match id {
            "rust" => Grammar::Code(Lang::Rust),
            "typescript" | "javascript" => Grammar::Code(Lang::TypeScript),
            "typescriptreact" | "javascriptreact" => Grammar::Code(Lang::Tsx),
            "python" => Grammar::Code(Lang::Python),
            "go" => Grammar::Code(Lang::Go),
            "java" => Grammar::Code(Lang::Java),
            "csharp" => Grammar::Code(Lang::CSharp),
            "c" => Grammar::Code(Lang::C),
            "cpp" => Grammar::Code(Lang::Cpp),
            "ruby" => Grammar::Code(Lang::Ruby),
            "php" => Grammar::Code(Lang::Php),
            "kotlin" => Grammar::Code(Lang::Kotlin),
            "swift" => Grammar::Code(Lang::Swift),
            "json" | "jsonc" => Grammar::Json,
            "yaml" => Grammar::Yaml,
            "toml" => Grammar::Toml,
            "markdown" => Grammar::Markdown,
            "html" => Grammar::Html,
            "css" => Grammar::Css,
            "shellscript" | "dotenv" => Grammar::Bash,
            "dockerfile" => Grammar::Dockerfile,
            "sql" => Grammar::Sql,
            _ => return None,
        })
    }

    /// The grammar a piece of one file says another is written in: a Markdown code block's
    /// "```ts", an HTML page's script, a Dockerfile's RUN line. Takes identifiers, extensions
    /// and the usual short names.
    pub fn named(name: &str) -> Option<Grammar> {
        let name = name.trim().to_ascii_lowercase();
        match name.as_str() {
            "markdown_inline" => return Some(Grammar::MarkdownInline),
            "shell" | "console" | "zsh" => return Some(Grammar::Bash),
            "c++" => return Some(Grammar::Code(Lang::Cpp)),
            "c#" => return Some(Grammar::Code(Lang::CSharp)),
            "golang" => return Some(Grammar::Code(Lang::Go)),
            "docker" => return Some(Grammar::Dockerfile),
            _ => {}
        }
        Grammar::of_id(&name).or_else(|| Grammar::of(&format!("x.{name}")))
    }

    /// The grammar itself.
    pub fn language(self) -> tree_sitter::Language {
        match self {
            Grammar::Code(lang) => lang.grammar(),
            Grammar::Json => tree_sitter_json::LANGUAGE.into(),
            Grammar::Yaml => tree_sitter_yaml::LANGUAGE.into(),
            Grammar::Toml => tree_sitter_toml_ng::LANGUAGE.into(),
            Grammar::Markdown => tree_sitter_md::LANGUAGE.into(),
            Grammar::MarkdownInline => tree_sitter_md::INLINE_LANGUAGE.into(),
            Grammar::Html => tree_sitter_html::LANGUAGE.into(),
            Grammar::Css => tree_sitter_css::LANGUAGE.into(),
            Grammar::Bash => tree_sitter_bash::LANGUAGE.into(),
            Grammar::Dockerfile => tree_sitter_containerfile::LANGUAGE.into(),
            Grammar::Sql => tree_sitter_sequel::LANGUAGE.into(),
        }
    }

    /// The rules that say how its code is coloured (tree-sitter's highlights query), as the
    /// grammar ships them; Kotlin's are Pado's own, its grammar shipping none.
    pub fn highlights(self) -> Cow<'static, str> {
        match self {
            Grammar::Code(lang) => lang.highlights(),
            // JSON's rules are written for the first of two on one piece to win, and here the
            // later one does: its strings go first, so a key keeps its own colour.
            Grammar::Json => format!("(string) @string
{}", tree_sitter_json::HIGHLIGHTS_QUERY.replace("(string) @string
", "")).into(),
            Grammar::Yaml => tree_sitter_yaml::HIGHLIGHTS_QUERY.into(),
            // Its rules colour a whole key-value pair as a property, under the key's own type
            // colour; the key is the property, and a table's name stays a type.
            Grammar::Toml => format!("{}
(pair (bare_key) @property)
", tree_sitter_toml_ng::HIGHLIGHTS_QUERY).into(),
            Grammar::Markdown => tree_sitter_md::HIGHLIGHT_QUERY_BLOCK.into(),
            Grammar::MarkdownInline => tree_sitter_md::HIGHLIGHT_QUERY_INLINE.into(),
            // An attribute's quotes are its value's, as they read.
            Grammar::Html => format!("{}
(quoted_attribute_value) @string
", tree_sitter_html::HIGHLIGHTS_QUERY).into(),
            Grammar::Css => tree_sitter_css::HIGHLIGHTS_QUERY.into(),
            Grammar::Bash => tree_sitter_bash::HIGHLIGHT_QUERY.into(),
            Grammar::Dockerfile => tree_sitter_containerfile::HIGHLIGHTS_QUERY.into(),
            Grammar::Sql => tree_sitter_sequel::HIGHLIGHTS_QUERY.into(),
        }
    }

    /// The rules that say which pieces are written in another language (tree-sitter's
    /// injections query); None for a grammar whose files are all of one language.
    pub fn injections(self) -> Option<&'static str> {
        match self {
            Grammar::Markdown => Some(tree_sitter_md::INJECTION_QUERY_BLOCK),
            Grammar::Html => Some(tree_sitter_html::INJECTIONS_QUERY),
            Grammar::Dockerfile => Some(tree_sitter_containerfile::INJECTIONS_QUERY),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_is_known_by_its_name_before_its_extension() {
        for (path, id) in [
            ("Dockerfile", "dockerfile"),
            ("deploy/Dockerfile.dev", "dockerfile"),
            ("C:\\app\\api.dockerfile", "dockerfile"),
            ("Containerfile", "dockerfile"),
            ("Makefile", "makefile"),
            ("rules.mk", "makefile"),
            (".gitignore", "ignore"),
            ("web/.dockerignore", "ignore"),
            (".env", "dotenv"),
            (".env.local", "dotenv"),
            ("~/.bashrc", "shellscript"),
            ("Cargo.lock", "toml"),
            ("tsconfig.json", "jsonc"),
            ("package.json", "json"),
            ("README.MD", "markdown"),
            ("a.HPP", "cpp"),
            ("ci.yml", "yaml"),
        ] {
            assert_eq!(language_id(path), Some(id), "{path}");
        }
        // A dot file is not its own extension, and a folder's dot is not the file's.
        assert_eq!(language_id(".json"), None);
        assert_eq!(language_id("v1.2/LICENSE"), None);
    }

    #[test]
    fn every_language_has_a_grammar_but_those_drawn_plain() {
        for (path, grammar) in [
            ("a.json", Grammar::Json),
            ("a.yaml", Grammar::Yaml),
            ("pyproject.toml", Grammar::Toml),
            ("a.md", Grammar::Markdown),
            ("index.html", Grammar::Html),
            ("a.css", Grammar::Css),
            ("run.sh", Grammar::Bash),
            (".env", Grammar::Bash),
            ("Dockerfile", Grammar::Dockerfile),
            ("q.sql", Grammar::Sql),
            ("a.kt", Grammar::Code(Lang::Kotlin)),
            ("a.jsx", Grammar::Code(Lang::Tsx)),
        ] {
            assert_eq!(Grammar::of(path), Some(grammar), "{path}");
        }
        assert_eq!(Grammar::of("Makefile"), None);
        assert_eq!(Grammar::of(".gitignore"), None);
        // Only code is read for symbols.
        assert!(Lang::of("a.json").is_none() && Lang::of("Dockerfile").is_none());
    }

    #[test]
    fn a_language_named_inside_a_file_is_found_by_its_usual_names() {
        assert_eq!(Grammar::named("ts"), Some(Grammar::Code(Lang::TypeScript)));
        assert_eq!(Grammar::named("JavaScript"), Some(Grammar::Code(Lang::TypeScript)));
        assert_eq!(Grammar::named("rust"), Some(Grammar::Code(Lang::Rust)));
        assert_eq!(Grammar::named("bash"), Some(Grammar::Bash));
        assert_eq!(Grammar::named("shell"), Some(Grammar::Bash));
        assert_eq!(Grammar::named("yml"), Some(Grammar::Yaml));
        assert_eq!(Grammar::named("c++"), Some(Grammar::Code(Lang::Cpp)));
        assert_eq!(Grammar::named("markdown_inline"), Some(Grammar::MarkdownInline));
        assert_eq!(Grammar::named("comment"), None);
    }
}
