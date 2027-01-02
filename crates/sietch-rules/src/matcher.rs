//! Matchers: the `match` of a rule, as written in TOML and compiled.

use std::fmt;

use globset::{GlobBuilder, GlobMatcher};
use regex::Regex;
use serde::de::{self, MapAccess, Visitor};
use serde::{Deserialize, Deserializer, Serialize};
use sietch_types::{Age, ByteSize};

use crate::meta::{EvalContext, FileKind, FileMeta, expand_home, is_within};

/// A matcher as written in config: a string expression (`glob:~/x/**`,
/// `size>4G`, ...) or a combinator table (`{ all = [...] }`, `{ any = [...] }`,
/// `{ not = ... }`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(untagged)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub enum MatcherSpec {
    Expr(String),
    All { all: Vec<MatcherSpec> },
    Any { any: Vec<MatcherSpec> },
    Not { not: Box<MatcherSpec> },
}

impl fmt::Display for MatcherSpec {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let list = |f: &mut fmt::Formatter<'_>, word: &str, items: &[MatcherSpec]| {
            write!(f, "{word}(")?;
            for (idx, item) in items.iter().enumerate() {
                if idx > 0 {
                    f.write_str(", ")?;
                }
                write!(f, "{item}")?;
            }
            f.write_str(")")
        };
        match self {
            Self::Expr(expr) => f.write_str(expr),
            Self::All { all } => list(f, "all", all),
            Self::Any { any } => list(f, "any", any),
            Self::Not { not } => write!(f, "not({not})"),
        }
    }
}

// Hand-written so a typo reports what was expected instead of serde's
// "data did not match any variant of untagged enum".
impl<'de> Deserialize<'de> for MatcherSpec {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct SpecVisitor;

        impl<'de> Visitor<'de> for SpecVisitor {
            type Value = MatcherSpec;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(
                    "a matcher string like \"glob:~/Documents/**\", or a table with one of `all`, `any` or `not`",
                )
            }

            fn visit_str<E: de::Error>(self, value: &str) -> Result<Self::Value, E> {
                Ok(MatcherSpec::Expr(value.to_owned()))
            }

            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
                let Some(key) = map.next_key::<String>()? else {
                    return Err(de::Error::custom(
                        "empty matcher table; use one of `all`, `any` or `not`",
                    ));
                };
                let spec = match key.as_str() {
                    "all" => MatcherSpec::All {
                        all: map.next_value()?,
                    },
                    "any" => MatcherSpec::Any {
                        any: map.next_value()?,
                    },
                    "not" => MatcherSpec::Not {
                        not: map.next_value()?,
                    },
                    other => return Err(de::Error::unknown_field(other, &["all", "any", "not"])),
                };
                if let Some(extra) = map.next_key::<String>()? {
                    return Err(de::Error::custom(format!(
                        "a matcher table has exactly one key; found `{key}` and `{extra}`"
                    )));
                }
                Ok(spec)
            }
        }

        deserializer.deserialize_any(SpecVisitor)
    }
}

/// Why a matcher failed to compile.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("invalid matcher `{expression}`: {reason}")]
pub struct MatcherError {
    pub expression: String,
    pub reason: String,
}

impl MatcherError {
    fn new(expression: &str, reason: impl Into<String>) -> Self {
        Self {
            expression: expression.to_owned(),
            reason: reason.into(),
        }
    }
}

/// Glob on the absolute path, with the literal folder it starts from.
#[derive(Debug, Clone)]
pub struct PathGlob {
    /// Absolute folder before the first wildcard, or empty for globs that
    /// start with `**`.
    prefix: String,
    glob: GlobMatcher,
}

/// A compiled matcher.
#[derive(Debug, Clone)]
pub enum Matcher {
    Glob(PathGlob),
    Literal(String),
    Regex(Regex),
    Name(GlobMatcher),
    SizeAbove(ByteSize),
    SizeBelow(ByteSize),
    OlderThan(Age),
    NewerThan(Age),
    Type(FileKind),
    /// Index into the engine's marker list.
    Marker(usize),
    Gitignored,
    All(Vec<Matcher>),
    Any(Vec<Matcher>),
    Not(Box<Matcher>),
}

/// State shared while compiling all matchers of a rule list.
#[derive(Debug, Default)]
pub(crate) struct CompileCtx {
    pub home: String,
    pub markers: Vec<String>,
    pub uses_gitignore: bool,
}

/// At most this many distinct `marker:` files, so a folder's markers fit a
/// [`crate::MarkerSet`].
pub const MAX_MARKERS: usize = 64;

fn build_glob(expression: &str, pattern: &str) -> Result<GlobMatcher, MatcherError> {
    GlobBuilder::new(pattern)
        .literal_separator(true)
        .backslash_escape(true)
        .build()
        .map(|glob| glob.compile_matcher())
        .map_err(|err| MatcherError::new(expression, err.kind().to_string()))
}

fn literal_prefix(pattern: &str) -> String {
    let mut prefix = String::new();
    for component in pattern.split('/').skip(1) {
        if component.contains(['*', '?', '[', '{', '\\']) {
            break;
        }
        prefix.push('/');
        prefix.push_str(component);
    }
    if prefix.is_empty() && pattern.starts_with('/') {
        prefix.push('/');
    }
    prefix
}

impl Matcher {
    /// Compiles a matcher for another device's catalog, which knows paths,
    /// kinds, sizes and times but not that device's disk: `marker:` and
    /// `gitignored` can't be used, and paths are written in full, since
    /// `~` here isn't that device's home.
    pub fn for_catalog(spec: &MatcherSpec) -> Result<Self, MatcherError> {
        fn home_relative(spec: &MatcherSpec) -> Option<&str> {
            match spec {
                MatcherSpec::Expr(expr) => expr
                    .strip_prefix("glob:")
                    .or_else(|| expr.strip_prefix("path:"))
                    .is_some_and(|glob| glob.starts_with('~'))
                    .then_some(expr.as_str()),
                MatcherSpec::All { all: items } | MatcherSpec::Any { any: items } => {
                    items.iter().find_map(home_relative)
                }
                MatcherSpec::Not { not } => home_relative(not),
            }
        }
        if let Some(expr) = home_relative(spec) {
            return Err(MatcherError::new(
                expr,
                "write the other device's paths in full: `~` would be this computer's home",
            ));
        }
        let mut ctx = CompileCtx::default();
        let matcher = Self::compile(spec, &mut ctx)?;
        if !ctx.markers.is_empty() || ctx.uses_gitignore {
            return Err(MatcherError::new(
                &spec.to_string(),
                "`marker:` and `gitignored` need the other device's disk, which only its own \
                 rules can use",
            ));
        }
        Ok(matcher)
    }

    pub(crate) fn compile(spec: &MatcherSpec, ctx: &mut CompileCtx) -> Result<Self, MatcherError> {
        match spec {
            MatcherSpec::Expr(expr) => Self::compile_expr(expr, ctx),
            MatcherSpec::All { all } => Self::compile_list(spec, all, ctx).map(Self::All),
            MatcherSpec::Any { any } => Self::compile_list(spec, any, ctx).map(Self::Any),
            MatcherSpec::Not { not } => Ok(Self::Not(Box::new(Self::compile(not, ctx)?))),
        }
    }

    fn compile_list(
        spec: &MatcherSpec,
        items: &[MatcherSpec],
        ctx: &mut CompileCtx,
    ) -> Result<Vec<Self>, MatcherError> {
        if items.is_empty() {
            return Err(MatcherError::new(
                &spec.to_string(),
                "needs at least one matcher",
            ));
        }
        items.iter().map(|item| Self::compile(item, ctx)).collect()
    }

    fn compile_expr(expr: &str, ctx: &mut CompileCtx) -> Result<Self, MatcherError> {
        let err = |reason: &str| MatcherError::new(expr, reason);
        if expr == "gitignored" {
            ctx.uses_gitignore = true;
            return Ok(Self::Gitignored);
        }
        if let Some(rest) = expr.strip_prefix("size>") {
            return rest
                .parse()
                .map(Self::SizeAbove)
                .map_err(|e| err(&e.to_string()));
        }
        if let Some(rest) = expr.strip_prefix("size<") {
            return rest
                .parse()
                .map(Self::SizeBelow)
                .map_err(|e| err(&e.to_string()));
        }
        let Some((kind, arg)) = expr.split_once(':') else {
            return Err(err(
                "expected `kind:argument` (glob, re, name, older, newer, type, marker), `size>N`, `size<N` or `gitignored`",
            ));
        };
        match kind {
            "path" => {
                let path = expand_home(arg, &ctx.home);
                if crate::normalize(&path).as_ref() != Some(&path) {
                    return Err(err("a literal path must be absolute and normalized"));
                }
                Ok(Self::Literal(path))
            }
            "glob" => {
                let pattern = expand_home(arg, &ctx.home);
                let pattern = if pattern.len() > 1 {
                    pattern.trim_end_matches('/').to_owned()
                } else {
                    pattern
                };
                let prefix = if pattern.starts_with('/') {
                    literal_prefix(&pattern)
                } else if pattern.starts_with("**") {
                    String::new()
                } else {
                    return Err(err("a glob must start with `/`, `~/` or `**`"));
                };
                let glob = build_glob(expr, &pattern)?;
                Ok(Self::Glob(PathGlob { prefix, glob }))
            }
            "re" => Regex::new(arg).map(Self::Regex).map_err(|e| {
                // The regex crate draws a caret diagram over several lines;
                // its last line is the reason.
                let text = e.to_string();
                let reason = text.lines().last().unwrap_or_default();
                err(reason.trim_start_matches("error: "))
            }),
            "name" => {
                if arg.is_empty() || arg.contains('/') {
                    return Err(err("a name glob is one path component, without `/`"));
                }
                build_glob(expr, arg).map(Self::Name)
            }
            "older" => arg
                .parse()
                .map(Self::OlderThan)
                .map_err(|e| err(&e.to_string())),
            "newer" => arg
                .parse()
                .map(Self::NewerThan)
                .map_err(|e| err(&e.to_string())),
            "type" => match arg {
                "file" => Ok(Self::Type(FileKind::File)),
                "dir" => Ok(Self::Type(FileKind::Dir)),
                "symlink" => Ok(Self::Type(FileKind::Symlink)),
                _ => Err(err("type is one of file, dir, symlink")),
            },
            "marker" => {
                if arg.is_empty() || arg.contains('/') || arg == "." || arg == ".." {
                    return Err(err("a marker is a file name, without `/`"));
                }
                let index = match ctx.markers.iter().position(|m| m == arg) {
                    Some(index) => index,
                    None if ctx.markers.len() < MAX_MARKERS => {
                        ctx.markers.push(arg.to_owned());
                        ctx.markers.len() - 1
                    }
                    None => return Err(err("too many different marker files (at most 64)")),
                };
                Ok(Self::Marker(index))
            }
            "plugin" => Err(err("plugin matchers aren't supported yet")),
            _ => Err(err(
                "unknown matcher; use glob, re, name, size>, size<, older, newer, type, marker, gitignored, all, any or not",
            )),
        }
    }

    /// Whether this matcher matches the path itself. Size and age only apply to
    /// files and symlinks, and `not` never matches a folder: a rule that
    /// matches a folder covers everything inside it, so these would otherwise
    /// sweep in whole trees by accident.
    pub fn matches(&self, meta: &FileMeta<'_>, ctx: &EvalContext) -> bool {
        let is_dir = meta.kind == FileKind::Dir;
        match self {
            Self::Glob(glob) => {
                (glob.prefix.is_empty() || meta.path.starts_with(&glob.prefix))
                    && glob.glob.is_match(meta.path)
            }
            Self::Literal(path) => path == meta.path,
            Self::Regex(re) => re.is_match(meta.path),
            Self::Name(glob) => glob.is_match(meta.name()),
            Self::SizeAbove(limit) => !is_dir && meta.size > *limit,
            Self::SizeBelow(limit) => !is_dir && meta.size < *limit,
            Self::OlderThan(age) => !is_dir && meta.mtime.is_some_and(|t| t < ctx.now.minus(*age)),
            Self::NewerThan(age) => !is_dir && meta.mtime.is_some_and(|t| t > ctx.now.minus(*age)),
            Self::Type(kind) => meta.kind == *kind,
            Self::Marker(index) => is_dir && meta.markers.contains(*index),
            Self::Gitignored => meta.gitignored,
            Self::All(items) => items.iter().all(|m| m.matches(meta, ctx)),
            Self::Any(items) => items.iter().any(|m| m.matches(meta, ctx)),
            Self::Not(inner) => !is_dir && !inner.matches(meta, ctx),
        }
    }

    /// Whether this matcher could match something strictly inside `dir`.
    /// Conservative: only globs can rule it out, from their literal prefix.
    pub fn could_match_below(&self, dir: &str) -> bool {
        match self {
            Self::Glob(glob) => {
                glob.prefix.is_empty()
                    || is_within(&glob.prefix, dir)
                    || is_within(dir, &glob.prefix)
            }
            Self::Literal(path) => is_within(path, dir),
            Self::All(items) => items.iter().all(|m| m.could_match_below(dir)),
            Self::Any(items) => items.iter().any(|m| m.could_match_below(dir)),
            _ => true,
        }
    }

    /// Folders everything this matcher matches lies within, or `None` when it
    /// could match anywhere.
    pub fn scope(&self) -> Option<Vec<String>> {
        match self {
            Self::Literal(path) => Some(vec![path.clone()]),
            Self::Glob(glob) if !glob.prefix.is_empty() => Some(vec![glob.prefix.clone()]),
            Self::All(items) => items
                .iter()
                .filter_map(Self::scope)
                .min_by_key(|roots| roots.len()),
            Self::Any(items) => {
                let mut roots = Vec::new();
                for item in items {
                    roots.extend(item.scope()?);
                }
                Some(roots)
            }
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use sietch_types::UnixTime;

    use super::*;
    use crate::meta::MarkerSet;

    const HOME: &str = "/home/u";
    const NOW: EvalContext = EvalContext {
        now: UnixTime::from_secs(1_000_000_000),
    };

    fn compile(expr: &str) -> Matcher {
        compile_spec(&MatcherSpec::Expr(expr.to_owned()))
    }

    fn compile_spec(spec: &MatcherSpec) -> Matcher {
        let mut ctx = CompileCtx {
            home: HOME.to_owned(),
            ..CompileCtx::default()
        };
        Matcher::compile(spec, &mut ctx).unwrap()
    }

    fn compile_err(expr: &str) -> String {
        let mut ctx = CompileCtx::default();
        Matcher::compile(&MatcherSpec::Expr(expr.to_owned()), &mut ctx)
            .unwrap_err()
            .reason
    }

    fn file(path: &str) -> FileMeta<'_> {
        FileMeta::bare(path, FileKind::File)
    }

    fn dir(path: &str) -> FileMeta<'_> {
        FileMeta::bare(path, FileKind::Dir)
    }

    #[test]
    fn catalog_matchers_use_only_what_the_catalog_knows() {
        let spec = |e: &str| MatcherSpec::Expr(e.to_owned());
        let photos = Matcher::for_catalog(&MatcherSpec::All {
            all: vec![spec("glob:/home/anna/Pictures/**"), spec("name:*.jpg")],
        })
        .unwrap();
        assert_eq!(photos.scope(), Some(vec!["/home/anna/Pictures".to_owned()]));
        let ctx = EvalContext {
            now: UnixTime::from_secs(0),
        };
        assert!(photos.matches(
            &FileMeta::bare("/home/anna/Pictures/a.jpg", FileKind::File),
            &ctx
        ));
        assert!(!photos.matches(
            &FileMeta::bare("/home/anna/Music/a.jpg", FileKind::File),
            &ctx
        ));

        let err = Matcher::for_catalog(&spec("glob:~/Pictures/**")).unwrap_err();
        assert!(err.reason.contains("in full"), "{err:?}");
        let err = Matcher::for_catalog(&MatcherSpec::Any {
            any: vec![spec("glob:/a/**"), spec("marker:.git")],
        })
        .unwrap_err();
        assert!(err.reason.contains("disk"), "{err:?}");
        assert!(Matcher::for_catalog(&spec("gitignored")).is_err());
    }

    #[test]
    fn glob_expands_home_and_respects_separators() {
        let m = compile("glob:~/Documents/*.txt");
        assert!(m.matches(&file("/home/u/Documents/a.txt"), &NOW));
        assert!(!m.matches(&file("/home/u/Documents/sub/a.txt"), &NOW));

        let m = compile("glob:~/Documents/**");
        assert!(m.matches(&file("/home/u/Documents/sub/a.txt"), &NOW));
        assert!(!m.matches(&file("/home/u/Documents2/a.txt"), &NOW));

        let m = compile("glob:~/Pictures/**/*.{jpg,heic}");
        assert!(m.matches(&file("/home/u/Pictures/2024/x.heic"), &NOW));
        assert!(m.matches(&file("/home/u/Pictures/x.jpg"), &NOW));
        assert!(!m.matches(&file("/home/u/Pictures/x.png"), &NOW));

        let m = compile("glob:**/node_modules");
        assert!(m.matches(&dir("/home/u/p/node_modules"), &NOW));
    }

    #[test]
    fn literal_paths_do_not_expand_wildcards() {
        let m = compile("path:~/[a]*?.txt");
        assert!(m.matches(&file("/home/u/[a]*?.txt"), &NOW));
        assert!(!m.matches(&file("/home/u/abc.txt"), &NOW));
        assert_eq!(m.scope(), Some(vec!["/home/u/[a]*?.txt".to_owned()]));
    }

    #[test]
    fn glob_without_wildcards_matches_the_path_itself() {
        let m = compile("glob:~/Documents/");
        assert!(m.matches(&dir("/home/u/Documents"), &NOW));
        assert!(!m.matches(&file("/home/u/Documents/a"), &NOW));
    }

    #[test]
    fn glob_rejects_relative_and_bad_patterns() {
        assert!(compile_err("glob:Documents/**").contains("must start"));
        assert!(compile_err("glob:/a/[b").contains("unclosed"));
    }

    #[test]
    fn regex_matches_the_absolute_path() {
        let m = compile(r"re:/(node_modules|target)(/|$)");
        assert!(m.matches(&dir("/home/u/p/target"), &NOW));
        assert!(m.matches(&file("/home/u/p/target/x.o"), &NOW));
        assert!(!m.matches(&file("/home/u/p/targets"), &NOW));
        assert!(!compile_err("re:(").is_empty());
    }

    #[test]
    fn name_matches_the_last_component() {
        let m = compile("name:*.log");
        assert!(m.matches(&file("/var/x/app.log"), &NOW));
        assert!(!m.matches(&file("/var/x.log/app"), &NOW));
        assert!(compile_err("name:a/b").contains("one path component"));
    }

    #[test]
    fn size_applies_to_files_only() {
        let big = FileMeta {
            size: ByteSize::from_bytes(5 << 30),
            ..file("/x")
        };
        let m = compile("size>4G");
        assert!(m.matches(&big, &NOW));
        assert!(!m.matches(&file("/x"), &NOW));
        let m = compile("size<1k");
        assert!(m.matches(&file("/x"), &NOW));
        assert!(!m.matches(&dir("/x"), &NOW));
        assert!(compile_err("size>lots").contains("number"));
    }

    #[test]
    fn age_uses_the_context_clock() {
        let day = 86_400;
        let old = FileMeta {
            mtime: Some(UnixTime::from_secs(NOW.now.as_secs() - 40 * day)),
            ..file("/x")
        };
        let fresh = FileMeta {
            mtime: Some(UnixTime::from_secs(NOW.now.as_secs() - day)),
            ..file("/x")
        };
        let older = compile("older:30d");
        let newer = compile("newer:30d");
        assert!(older.matches(&old, &NOW));
        assert!(!older.matches(&fresh, &NOW));
        assert!(newer.matches(&fresh, &NOW));
        assert!(!newer.matches(&old, &NOW));
        assert!(!older.matches(&file("/unknown"), &NOW));
        assert!(!older.matches(
            &FileMeta {
                kind: FileKind::Dir,
                ..old
            },
            &NOW
        ));
    }

    #[test]
    fn type_marker_and_gitignored() {
        assert!(compile("type:dir").matches(&dir("/x"), &NOW));
        assert!(!compile("type:file").matches(&dir("/x"), &NOW));
        assert!(compile_err("type:pipe").contains("file, dir, symlink"));

        let mut ctx = CompileCtx::default();
        let a = Matcher::compile(&MatcherSpec::Expr("marker:.nobackup".into()), &mut ctx).unwrap();
        let b =
            Matcher::compile(&MatcherSpec::Expr("marker:CACHEDIR.TAG".into()), &mut ctx).unwrap();
        assert_eq!(ctx.markers, [".nobackup", "CACHEDIR.TAG"]);
        let mut markers = MarkerSet::EMPTY;
        markers.insert(1);
        let tagged = FileMeta {
            markers,
            ..dir("/cache")
        };
        assert!(!a.matches(&tagged, &NOW));
        assert!(b.matches(&tagged, &NOW));

        let ignored = FileMeta {
            gitignored: true,
            ..file("/x")
        };
        assert!(compile("gitignored").matches(&ignored, &NOW));
        assert!(!compile("gitignored").matches(&file("/x"), &NOW));
    }

    #[test]
    fn combinators() {
        let spec: MatcherSpec = toml::from_str::<toml::Table>(
            r#"m = { all = ["glob:~/Downloads/**", { not = "name:*.pdf" }] }"#,
        )
        .unwrap()["m"]
            .clone()
            .try_into()
            .unwrap();
        let m = compile_spec(&spec);
        assert!(m.matches(&file("/home/u/Downloads/a.zip"), &NOW));
        assert!(!m.matches(&file("/home/u/Downloads/a.pdf"), &NOW));
        // `not` never matches a folder, so the folder doesn't sweep in its PDFs.
        assert!(!m.matches(&dir("/home/u/Downloads/sub"), &NOW));
        assert_eq!(
            spec.to_string(),
            "all(glob:~/Downloads/**, not(name:*.pdf))"
        );

        let any = compile_spec(&MatcherSpec::Any {
            any: vec![
                MatcherSpec::Expr("name:a".into()),
                MatcherSpec::Expr("name:b".into()),
            ],
        });
        assert!(any.matches(&file("/b"), &NOW));
        assert!(!any.matches(&file("/c"), &NOW));
    }

    #[test]
    fn spec_errors_are_readable() {
        let err = toml::from_str::<toml::Table>(r#"m = { every = [] }"#).unwrap()["m"]
            .clone()
            .try_into::<MatcherSpec>()
            .unwrap_err()
            .to_string();
        assert!(err.contains("expected one of `all`, `any`, `not`"), "{err}");
        assert!(compile_err("plugin:x/y").contains("aren't supported"));
        assert!(compile_err("frob").contains("expected `kind:argument`"));
    }

    #[test]
    fn reachability_from_glob_prefix() {
        let m = compile("glob:~/Documents/keep/**");
        assert!(m.could_match_below("/home/u"));
        assert!(m.could_match_below("/home/u/Documents/keep/sub"));
        assert!(!m.could_match_below("/home/u/Downloads"));
        assert!(!m.could_match_below("/home/u/Documents/other"));
        assert!(compile("name:x").could_match_below("/anything"));
        assert_eq!(
            compile("glob:~/Documents/**").scope(),
            Some(vec!["/home/u/Documents".to_owned()])
        );
        assert_eq!(compile("glob:/**").scope(), Some(vec!["/".to_owned()]));
        assert_eq!(compile("glob:**/x").scope(), None);
        assert_eq!(compile("re:x").scope(), None);
    }
}
