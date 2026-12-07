//! Syntax highlighting for the file view (syntect, pure-Rust regex engine).
//! Runs on a background thread; the result is a list of coloured byte
//! ranges per line.

use std::ops::Range;
use std::sync::OnceLock;
use syntect::highlighting::{Color, Theme, ThemeSet};
use syntect::parsing::{SyntaxReference, SyntaxSet};

/// (byte range, 0xRRGGBB) runs of one line
pub type Spans = Vec<(Range<usize>, u32)>;

/// Bigger files are shown without colours (highlighting would take too long).
const MAX_LINES: usize = 20_000;
const MAX_BYTES: usize = 2 * 1024 * 1024;
/// minified / generated lines aren't worth it either
const MAX_LINE_LEN: usize = 2_000;

fn syntaxes() -> &'static SyntaxSet {
    static S: OnceLock<SyntaxSet> = OnceLock::new();
    S.get_or_init(SyntaxSet::load_defaults_nonewlines)
}

fn theme(dark: bool) -> &'static Theme {
    static T: OnceLock<ThemeSet> = OnceLock::new();
    let set = T.get_or_init(ThemeSet::load_defaults);
    let name = if dark { "base16-eighties.dark" } else { "InspiredGitHub" };
    &set.themes[name]
}

fn syntax_for(file: &str, first_line: Option<&str>) -> Option<&'static SyntaxReference> {
    let ss = syntaxes();
    let name = file.rsplit('/').next().unwrap_or(file);
    let ext = name.rsplit_once('.').map(|(_, e)| e).unwrap_or(name);
    ss.find_syntax_by_extension(ext)
        .or_else(|| ss.find_syntax_by_extension(name))
        .or_else(|| first_line.and_then(|l| ss.find_syntax_by_first_line(l)))
        .filter(|s| s.name != "Plain Text")
}

/// Expand tabs the same way the file view renders them.
pub fn expand_tabs(s: &str) -> String {
    s.replace('\t', "    ")
}

/// Highlight `lines` (tabs already expanded) of `file`. `None` = no grammar
/// or too big.
pub fn highlight(file: &str, lines: &[String], dark: bool) -> Option<Vec<Spans>> {
    if lines.is_empty() || lines.len() > MAX_LINES || lines.iter().map(|l| l.len() + 1).sum::<usize>() > MAX_BYTES {
        return None;
    }
    let syntax = syntax_for(file, lines.first().map(String::as_str))?;
    let mut h = syntect::easy::HighlightLines::new(syntax, theme(dark));
    let ss = syntaxes();
    let rgb = |c: Color| ((c.r as u32) << 16) | ((c.g as u32) << 8) | c.b as u32;
    let mut out = Vec::with_capacity(lines.len());
    for line in lines {
        if line.len() > MAX_LINE_LEN {
            out.push(Vec::new());
            continue;
        }
        let Ok(regions) = h.highlight_line(line, ss) else {
            out.push(Vec::new());
            continue;
        };
        let mut spans = Vec::with_capacity(regions.len());
        let mut at = 0;
        for (style, text) in regions {
            let end = at + text.len();
            if !text.trim().is_empty() {
                spans.push((at..end, rgb(style.foreground)));
            }
            at = end;
        }
        out.push(spans);
    }
    Some(out)
}
