//! Which files and folders of the notes folder Tickpane leaves alone: the
//! user's ignore patterns, read like a .gitignore, and the folders no one
//! keeps tasks in (Obsidian's settings, its trash and git's store).
//!
//! A pattern is one line: `#` at its start makes it a comment and blank lines
//! are skipped; `*` stands for any characters but `/`, `**` for any
//! characters at all (and `**/` for any folders, none included), `?` for one
//! character but `/`; a trailing `/` matches only folders (and so everything
//! in them); a pattern with no `/` matches a name at any depth, one with a
//! `/` (a leading one too) is anchored at the notes folder. Everything is
//! case-blind, as Windows file names are, and `\` counts as `/`, since that
//! is how Windows users write paths. What a pattern matches is ignored with
//! everything inside it. There is no `!` to take something back, and
//! patterns that leave the folder (`..`, `C:\…`) cannot be read; `new` lists
//! those so that settings can say so.

/// Folder names ignored at any depth whatever the patterns say.
const BUILT_IN: [&str; 3] = [".obsidian", ".trash", ".git"];

#[derive(Clone, Debug, Default)]
pub struct Ignore {
    rules: Vec<Rule>,
}

#[derive(Clone, Debug)]
struct Rule {
    tokens: Vec<Token>,
    /// Matched against the whole relative path rather than one name.
    anchored: bool,
    dir_only: bool,
    /// The literal characters before the first wildcard and after the last,
    /// which every match must start and end with. They answer most names at
    /// once, without the full match.
    prefix: Vec<char>,
    suffix: Vec<char>,
    literal: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Token {
    Char(char),
    /// `*`
    Star,
    /// `**` not followed by `/`
    DeepStar,
    /// `**/`: nothing, or anything that ends with `/`
    DeepDirs,
    /// `?`
    One,
}

impl Ignore {
    /// Reads the patterns (one per line; a string holding several lines is
    /// read line by line). The second value lists, as written, the patterns
    /// that cannot be read; they ignore nothing.
    pub fn new(patterns: &[String]) -> (Ignore, Vec<String>) {
        let mut rules = Vec::new();
        let mut unreadable = Vec::new();
        for pattern in patterns {
            for line in pattern.lines() {
                let written = line.trim();
                if written.is_empty() || written.starts_with('#') {
                    continue;
                }
                match Rule::read(written) {
                    Some(rule) => rules.push(rule),
                    None => unreadable.push(written.to_string()),
                }
            }
        }
        (Ignore { rules }, unreadable)
    }

    /// Whether to leave this file or folder alone. `relative` is its path
    /// inside the notes folder with `/` between names (`\` is read as `/`).
    /// A path inside an ignored folder is ignored too, so the walk may ask
    /// about files without having asked about their folders.
    pub fn ignores(&self, relative: &str, is_dir: bool) -> bool {
        let normal = relative.replace('\\', "/").to_lowercase();
        let path: Vec<char> = normal.trim_start_matches("./").trim_matches('/').chars().collect();
        let mut name_start = 0;
        for end in 0..=path.len() {
            if end < path.len() && path[end] != '/' {
                continue;
            }
            let dir = end < path.len() || is_dir;
            let name = &path[name_start..end];
            if dir && BUILT_IN.iter().any(|built_in| name.iter().copied().eq(built_in.chars())) {
                return true;
            }
            if !name.is_empty() && self.rules.iter().any(|rule| rule.matches(&path[..end], name, dir)) {
                return true;
            }
            name_start = end + 1;
        }
        false
    }
}

impl Rule {
    fn read(written: &str) -> Option<Rule> {
        if written.starts_with('!') || written.contains(':') {
            return None;
        }
        let mut text = written.replace('\\', "/").to_lowercase();
        if let Some(rest) = text.strip_prefix("./") {
            text = format!("/{rest}");
        }
        let dir_only = text.ends_with('/');
        let text = text.trim_end_matches('/');
        let anchored = text.contains('/');
        let mut segments = Vec::new();
        for segment in text.split('/') {
            match segment {
                ".." => return None,
                "" | "." => {}
                _ => segments.push(segment),
            }
        }
        if segments.is_empty() {
            return None;
        }
        let tokens = tokens(&segments.join("/"));
        let literal_run = |tokens: &mut dyn Iterator<Item = &Token>| -> Vec<char> {
            tokens.map_while(|token| if let Token::Char(c) = token { Some(*c) } else { None }).collect()
        };
        let prefix = literal_run(&mut tokens.iter());
        let mut suffix = literal_run(&mut tokens.iter().rev());
        suffix.reverse();
        let literal = prefix.len() == tokens.len();
        Some(Rule { tokens, anchored, dir_only, prefix, suffix, literal })
    }

    fn matches(&self, path: &[char], name: &[char], is_dir: bool) -> bool {
        if self.dir_only && !is_dir {
            return false;
        }
        let text = if self.anchored { path } else { name };
        if self.literal {
            return text == self.prefix.as_slice();
        }
        text.starts_with(&self.prefix) && text.ends_with(&self.suffix) && glob(&self.tokens, text)
    }
}

fn tokens(pattern: &str) -> Vec<Token> {
    let chars: Vec<char> = pattern.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        match chars[i] {
            '*' if chars.get(i + 1) == Some(&'*') => {
                while chars.get(i) == Some(&'*') {
                    i += 1;
                }
                if chars.get(i) == Some(&'/') {
                    i += 1;
                    out.push(Token::DeepDirs);
                } else {
                    out.push(Token::DeepStar);
                }
                continue;
            }
            '*' => out.push(Token::Star),
            '?' => out.push(Token::One),
            c => out.push(Token::Char(c)),
        }
        i += 1;
    }
    out
}

/// Whether the whole of `text` matches the tokens. A table over (token,
/// position), filled from the end one position at a time, so that no
/// pattern, however many stars it has, takes more than tokens × characters
/// steps, and nothing recurses.
fn glob(tokens: &[Token], text: &[char]) -> bool {
    let count = tokens.len();
    // `matched[t]`: tokens[t..] match text[s..]; `dirs[t]`: for a `**/` at t,
    // text[s..] starts with some characters ending in `/` after which
    // tokens[t + 1..] match. Both for the current s, with `next_*` for s + 1.
    let mut next_matched = vec![false; count + 1];
    let mut next_dirs = vec![false; count + 1];
    let mut matched = vec![false; count + 1];
    let mut dirs = vec![false; count + 1];
    for s in (0..=text.len()).rev() {
        let here = text.get(s).copied();
        matched[count] = s == text.len();
        for t in (0..count).rev() {
            let not_slash = here.is_some_and(|c| c != '/');
            matched[t] = match tokens[t] {
                Token::Char(c) => here == Some(c) && next_matched[t + 1],
                Token::One => not_slash && next_matched[t + 1],
                Token::Star => matched[t + 1] || (not_slash && next_matched[t]),
                Token::DeepStar => matched[t + 1] || (here.is_some() && next_matched[t]),
                Token::DeepDirs => {
                    dirs[t] = here.is_some() && ((here == Some('/') && next_matched[t + 1]) || next_dirs[t]);
                    matched[t + 1] || dirs[t]
                }
            };
        }
        std::mem::swap(&mut matched, &mut next_matched);
        std::mem::swap(&mut dirs, &mut next_dirs);
    }
    next_matched[0]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ignore(patterns: &[&str]) -> Ignore {
        let (ignore, unreadable) = Ignore::new(&patterns.iter().map(|p| p.to_string()).collect::<Vec<_>>());
        assert!(unreadable.is_empty(), "{unreadable:?}");
        ignore
    }

    fn file(ignore: &Ignore, path: &str) -> bool {
        ignore.ignores(path, false)
    }

    fn folder(ignore: &Ignore, path: &str) -> bool {
        ignore.ignores(path, true)
    }

    #[test]
    fn always_leaves_obsidian_trash_and_git_folders_alone() {
        let none = Ignore::default();
        assert!(folder(&none, ".obsidian"));
        assert!(file(&none, ".obsidian/workspace.json"));
        assert!(file(&none, "notes/.trash/old.md"));
        assert!(file(&none, "a/.GIT/x.md"));
        assert!(folder(&none, "Work/.Obsidian"));
        assert!(file(&none, ".obsidian\\plugins\\x.md"));
        assert!(!file(&none, ".obsidian"));
        assert!(!file(&none, "notes/x.md"));
        assert!(!file(&none, ".obsidianx/x.md"));
        assert!(!file(&none, "trash/x.md"));
        assert!(!folder(&none, ""));
        assert!(!file(&none, "x.md"));
    }

    #[test]
    fn skips_comments_and_blank_lines() {
        let (ignore, unreadable) = Ignore::new(&["# a comment".to_string(), String::new(), "   ".to_string()]);
        assert!(unreadable.is_empty());
        assert!(!file(&ignore, "# a comment"));
        assert!(!file(&ignore, "x.md"));
    }

    #[test]
    fn a_pattern_without_a_slash_matches_a_name_at_any_depth() {
        let drawings = ignore(&["*.excalidraw.md"]);
        assert!(file(&drawings, "Drawing.excalidraw.md"));
        assert!(file(&drawings, "a/b/Drawing.EXCALIDRAW.md"));
        assert!(!file(&drawings, "notes.md"));
        assert!(!file(&drawings, "excalidraw.md"));
        let drafts = ignore(&["draft*"]);
        assert!(file(&drafts, "draft.md"));
        assert!(folder(&drafts, "Work/Drafts"));
        assert!(file(&drafts, "Work/Drafts/x.md"));
        assert!(!file(&drafts, "my-draft.md"));
        assert!(file(&ignore(&["*draft*"]), "my-draft-2.md"));
        let one = ignore(&["?.md"]);
        assert!(file(&one, "a.md"));
        assert!(file(&one, "x/b.md"));
        assert!(!file(&one, "ab.md"));
        assert!(!file(&one, ".md"));
    }

    #[test]
    fn a_trailing_slash_matches_only_folders_and_what_is_in_them() {
        let templates = ignore(&["Templates/"]);
        assert!(folder(&templates, "Templates"));
        assert!(!file(&templates, "Templates"));
        assert!(file(&templates, "Templates/daily.md"));
        assert!(file(&templates, "Work/Templates/x.md"));
        assert!(!file(&templates, "Templates.md"));
        assert!(!file(&ignore(&["notes.md/"]), "notes.md"));
    }

    #[test]
    fn a_slash_anchors_the_pattern_at_the_notes_folder() {
        let archive = ignore(&["/Archive"]);
        assert!(folder(&archive, "Archive"));
        assert!(file(&archive, "Archive"));
        assert!(file(&archive, "Archive/2024/x.md"));
        assert!(!file(&archive, "Work/Archive/x.md"));
        let year = ignore(&["Archive/2024"]);
        assert!(file(&year, "Archive/2024/x.md"));
        assert!(!file(&year, "Work/Archive/2024/x.md"));
        assert!(!file(&year, "Archive/2025/x.md"));
        let daily = ignore(&["Daily/*.md"]);
        assert!(file(&daily, "Daily/2026-11-13.md"));
        assert!(!file(&daily, "Daily/Sub/x.md"));
        assert!(!file(&daily, "Other/Daily/x.md"));
        let inbox = ignore(&["./Inbox"]);
        assert!(folder(&inbox, "Inbox"));
        assert!(!folder(&inbox, "a/Inbox"));
    }

    #[test]
    fn double_stars_cross_folders() {
        let deep = ignore(&["Daily/**/*.md"]);
        assert!(file(&deep, "Daily/x.md"));
        assert!(file(&deep, "Daily/a/b/x.md"));
        assert!(!file(&deep, "Weekly/x.md"));
        let drafts = ignore(&["**/drafts"]);
        assert!(folder(&drafts, "drafts"));
        assert!(file(&drafts, "a/b/drafts/x.md"));
        let projects = ignore(&["Projects/**"]);
        assert!(file(&projects, "Projects/a/b.md"));
        assert!(file(&projects, "Projects/x.md"));
        assert!(!folder(&projects, "Projects"));
        assert!(!file(&projects, "Other/x.md"));
        // Without a slash in the pattern, `**` still matches within one name only.
        assert!(file(&ignore(&["a**b.md"]), "deep/axyzb.md"));
        assert!(!file(&ignore(&["a**b.md"]), "a/x/yb.md"));
        assert!(file(&ignore(&["/a**b.md"]), "a/x/yb.md"));
        assert!(file(&ignore(&["**"]), "x.md"));
        assert!(file(&ignore(&["*"]), "deep/x.md"));
    }

    #[test]
    fn reads_windows_paths_and_case_blind_names() {
        let archive = ignore(&["Archive\\2024\\"]);
        assert!(folder(&archive, "Archive/2024"));
        assert!(file(&archive, "archive/2024/x.md"));
        assert!(file(&ignore(&["/Archive"]), "Archive\\2024\\x.md"));
        assert!(file(&ignore(&["Proiecte Vechi/"]), "proiecte vechi/x.md"));
        assert!(file(&ignore(&["ăla.md"]), "Notes/ĂLA.md"));
        assert!(file(&ignore(&["  *.tmp.md  "]), "x.tmp.md"));
        assert!(file(&ignore(&["a//b"]), "a/b/c.md"));
        assert!(file(&ignore(&["a..b.md"]), "a..b.md"));
        assert!(file(&ignore(&["Archive"]), "./Archive/x.md"));
    }

    #[test]
    fn lists_the_patterns_it_cannot_read() {
        let patterns = ["!keep.md", "../outside", "C:\\Notes", "/", "//", "a/../b", "D:", "  !spaced  ", "ok.md"];
        let (ignore, unreadable) = Ignore::new(&patterns.iter().map(|p| p.to_string()).collect::<Vec<_>>());
        assert_eq!(unreadable, ["!keep.md", "../outside", "C:\\Notes", "/", "//", "a/../b", "D:", "!spaced"]);
        assert!(file(&ignore, "ok.md"));
        assert!(!file(&ignore, "keep.md"));
        let (several, unreadable) = Ignore::new(&["a.md\nb.md\r\n# c\n!d".to_string()]);
        assert_eq!(unreadable, ["!d"]);
        assert!(file(&several, "a.md") && file(&several, "b.md") && !file(&several, "# c"));
    }

    #[test]
    fn many_stars_take_no_time() {
        let stars = ignore(&["*a*a*a*a*a*a*a*a*a*a*a*b", "**a**a**a**a**a**a**b"]);
        let name = "a".repeat(250);
        let path = format!("{}/{name}", ["a"; 60].join("/"));
        assert!(!file(&stars, &name));
        assert!(!file(&stars, &path));
        assert!(file(&stars, &format!("{name}b")));
    }

    #[test]
    fn checks_a_large_folder_quickly() {
        let ignore = ignore(&["*.excalidraw.md", "Templates/", "/Archive", "Daily/**/*.tmp.md", "draft*"]);
        let mut ignored = 0;
        for index in 0..20_000 {
            let path = format!("Area {}/Project {}/Note {index}.md", index % 7, index % 13);
            if file(&ignore, &path) {
                ignored += 1;
            }
        }
        assert_eq!(ignored, 0);
    }

    #[test]
    fn odd_patterns_and_paths_never_panic() {
        let patterns: Vec<String> = ["*", "**", "***", "**/", "/**", "?", "[", "]", "\\", "\u{FE0F}", "ă*", "*ă", "🔥/", "a?b*c**d/"]
            .iter()
            .map(|p| p.to_string())
            .collect();
        let (ignore, _) = Ignore::new(&patterns);
        for path in ["", "/", "//", "\\", ".", "./", "a/", "/a", "ă", "🔥/x.md", "a\u{301}/b", "İstanbul/x.md", "\u{FEFF}x.md"] {
            let _ = ignore.ignores(path, false);
            let _ = ignore.ignores(path, true);
        }
    }
}
