//! Markdown (CommonMark + GitHub tables, task lists, strikethrough) as gpui
//! elements, for pull request descriptions and comments.
//!
//! `parse` turns the text into a small block tree once (cheap, can run on
//! any thread); `render` draws it. Embedded HTML is reduced to its text,
//! HTML comments (PR templates) are dropped, images become links.

use gpui::{
    AnyElement, FontStyle, FontWeight, HighlightStyle, InteractiveText, IntoElement, ParentElement,
    StrikethroughStyle, Styled, StyledText, UnderlineStyle, div, prelude::*, px,
};
use pulldown_cmark::{Event, HeadingLevel, Options, Parser, Tag, TagEnd};
use std::ops::Range;

use crate::theme::{self, theme};

#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
struct Style {
    bold: bool,
    italic: bool,
    strike: bool,
    code: bool,
    link: bool,
}

/// A run of text with inline styles and links.
#[derive(Clone, Default, Debug)]
pub struct Inline {
    pub text: String,
    runs: Vec<(Range<usize>, Style)>,
    links: Vec<(Range<usize>, String)>,
}

impl Inline {
    fn push(&mut self, s: &str, style: Style, link: Option<&str>) {
        if s.is_empty() {
            return;
        }
        let start = self.text.len();
        self.text.push_str(s);
        let end = self.text.len();
        match self.runs.last_mut() {
            Some((r, st)) if *st == style && r.end == start => r.end = end,
            _ => self.runs.push((start..end, style)),
        }
        if let Some(url) = link {
            match self.links.last_mut() {
                Some((r, u)) if u == url && r.end == start => r.end = end,
                _ => self.links.push((start..end, url.to_string())),
            }
        }
    }

    fn is_blank(&self) -> bool {
        self.text.trim().is_empty()
    }

    fn trim_end(&mut self) {
        let len = self.text.trim_end().len();
        self.text.truncate(len);
        self.runs.retain_mut(|(r, _)| {
            r.end = r.end.min(len);
            r.start < r.end
        });
        self.links.retain_mut(|(r, _)| {
            r.end = r.end.min(len);
            r.start < r.end
        });
    }
}

#[derive(Clone, Debug)]
pub struct Item {
    pub checked: Option<bool>,
    pub blocks: Vec<Block>,
}

#[derive(Clone, Debug)]
pub enum Block {
    Para(Inline),
    Heading(u8, Inline),
    Code(String),
    Quote(Vec<Block>),
    List { start: Option<u64>, items: Vec<Item> },
    Table { head: Vec<Inline>, rows: Vec<Vec<Inline>> },
    Rule,
}

enum Frame {
    Root(Vec<Block>),
    Quote(Vec<Block>),
    List { start: Option<u64>, items: Vec<Item> },
    Item { checked: Option<bool>, blocks: Vec<Block> },
    Table { head: Vec<Inline>, rows: Vec<Vec<Inline>>, row: Vec<Inline> },
}

#[derive(Clone, Copy, PartialEq)]
enum InlineKind {
    Para,
    Heading(u8),
    Cell,
}

struct Builder {
    stack: Vec<Frame>,
    inline: Option<(InlineKind, Inline)>,
    code: Option<String>,
    html: Option<String>,
    bold: u32,
    italic: u32,
    strike: u32,
    links: Vec<String>,
}

impl Builder {
    fn style(&self, code: bool) -> Style {
        Style { bold: self.bold > 0, italic: self.italic > 0, strike: self.strike > 0, code, link: !self.links.is_empty() }
    }

    fn add_block(&mut self, b: Block) {
        match self.stack.last_mut() {
            Some(Frame::Root(v) | Frame::Quote(v) | Frame::Item { blocks: v, .. }) => v.push(b),
            // stray content directly in a list or table: keep it at the top
            _ => {
                if let Some(Frame::Root(v)) = self.stack.first_mut() {
                    v.push(b)
                }
            }
        }
    }

    /// Close the paragraph / heading being written.
    fn flush(&mut self) {
        let Some((kind, mut inline)) = self.inline.take() else { return };
        inline.trim_end();
        match kind {
            InlineKind::Para if !inline.is_blank() => self.add_block(Block::Para(inline)),
            InlineKind::Heading(l) => self.add_block(Block::Heading(l, inline)),
            InlineKind::Cell => {
                if let Some(Frame::Table { row, .. }) = self.stack.last_mut() {
                    row.push(inline);
                }
            }
            _ => {}
        }
    }

    fn text(&mut self, s: &str, code: bool) {
        if let Some(c) = self.code.as_mut() {
            c.push_str(s);
            return;
        }
        let style = self.style(code);
        let link = self.links.last().cloned();
        // text straight in a tight list item: an implicit paragraph
        let (_, inline) = self.inline.get_or_insert_with(|| (InlineKind::Para, Inline::default()));
        inline.push(s, style, link.as_deref());
    }

    fn pop(&mut self) -> Option<Frame> {
        if self.stack.len() > 1 { self.stack.pop() } else { None }
    }
}

/// The visible text of an HTML snippet: comments and tags removed.
fn html_text(html: &str) -> String {
    let mut out = String::new();
    let mut rest = html;
    while !rest.is_empty() {
        if let Some(r) = rest.strip_prefix("<!--") {
            rest = r.split_once("-->").map(|(_, r)| r).unwrap_or("");
        } else if rest.starts_with('<') {
            let (tag, r) = rest.split_once('>').unwrap_or((rest, ""));
            let name = tag.trim_start_matches(['<', '/']).split(|c: char| !c.is_ascii_alphanumeric()).next().unwrap_or("");
            if matches!(name.to_ascii_lowercase().as_str(), "br" | "p" | "div" | "li" | "tr" | "summary" | "details") {
                out.push('\n');
            }
            rest = r;
        } else {
            let end = rest.find('<').unwrap_or(rest.len());
            out.push_str(&rest[..end]);
            rest = &rest[end..];
        }
    }
    out.replace("&nbsp;", " ").replace("&amp;", "&").replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"")
}

pub fn parse(md: &str) -> Vec<Block> {
    let opts = Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS;
    let mut b = Builder { stack: vec![Frame::Root(Vec::new())], inline: None, code: None, html: None, bold: 0, italic: 0, strike: 0, links: Vec::new() };
    for ev in Parser::new_ext(md, opts) {
        match ev {
            Event::Start(tag) => match tag {
                Tag::Paragraph => {
                    b.flush();
                    b.inline = Some((InlineKind::Para, Inline::default()));
                }
                Tag::Heading { level, .. } => {
                    b.flush();
                    let l = match level {
                        HeadingLevel::H1 => 1,
                        HeadingLevel::H2 => 2,
                        HeadingLevel::H3 => 3,
                        _ => 4,
                    };
                    b.inline = Some((InlineKind::Heading(l), Inline::default()));
                }
                Tag::BlockQuote(_) => {
                    b.flush();
                    b.stack.push(Frame::Quote(Vec::new()));
                }
                Tag::CodeBlock(_) => {
                    b.flush();
                    b.code = Some(String::new());
                }
                Tag::HtmlBlock => {
                    b.flush();
                    b.html = Some(String::new());
                }
                Tag::List(start) => {
                    b.flush();
                    b.stack.push(Frame::List { start, items: Vec::new() });
                }
                Tag::Item => {
                    b.flush();
                    b.stack.push(Frame::Item { checked: None, blocks: Vec::new() });
                }
                Tag::Table(_) => {
                    b.flush();
                    b.stack.push(Frame::Table { head: Vec::new(), rows: Vec::new(), row: Vec::new() });
                }
                Tag::TableHead | Tag::TableRow => {
                    if let Some(Frame::Table { row, .. }) = b.stack.last_mut() {
                        row.clear();
                    }
                }
                Tag::TableCell => b.inline = Some((InlineKind::Cell, Inline::default())),
                Tag::Emphasis => b.italic += 1,
                Tag::Strong => b.bold += 1,
                Tag::Strikethrough => b.strike += 1,
                Tag::Link { dest_url, .. } => b.links.push(dest_url.to_string()),
                Tag::Image { dest_url, .. } => {
                    b.links.push(dest_url.to_string());
                    b.text("Image: ", false);
                }
                _ => {}
            },
            Event::End(tag) => match tag {
                TagEnd::Paragraph | TagEnd::Heading(_) => b.flush(),
                TagEnd::BlockQuote(_) => {
                    b.flush();
                    if let Some(Frame::Quote(v)) = b.pop() {
                        b.add_block(Block::Quote(v));
                    }
                }
                TagEnd::CodeBlock => {
                    let mut code = b.code.take().unwrap_or_default();
                    while code.ends_with('\n') {
                        code.pop();
                    }
                    b.add_block(Block::Code(code));
                }
                TagEnd::HtmlBlock => {
                    let text = html_text(&b.html.take().unwrap_or_default());
                    for para in text.split("\n\n").map(str::trim).filter(|p| !p.is_empty()) {
                        let mut i = Inline::default();
                        i.push(para, Style::default(), None);
                        b.add_block(Block::Para(i));
                    }
                }
                TagEnd::List(_) => {
                    b.flush();
                    if let Some(Frame::List { start, items }) = b.pop() {
                        b.add_block(Block::List { start, items });
                    }
                }
                TagEnd::Item => {
                    b.flush();
                    if let Some(Frame::Item { checked, blocks }) = b.pop() {
                        if let Some(Frame::List { items, .. }) = b.stack.last_mut() {
                            items.push(Item { checked, blocks });
                        }
                    }
                }
                TagEnd::TableCell => b.flush(),
                TagEnd::TableHead => {
                    if let Some(Frame::Table { head, row, .. }) = b.stack.last_mut() {
                        *head = std::mem::take(row);
                    }
                }
                TagEnd::TableRow => {
                    if let Some(Frame::Table { rows, row, .. }) = b.stack.last_mut() {
                        rows.push(std::mem::take(row));
                    }
                }
                TagEnd::Table => {
                    if let Some(Frame::Table { head, rows, .. }) = b.pop() {
                        b.add_block(Block::Table { head, rows });
                    }
                }
                TagEnd::Emphasis => b.italic = b.italic.saturating_sub(1),
                TagEnd::Strong => b.bold = b.bold.saturating_sub(1),
                TagEnd::Strikethrough => b.strike = b.strike.saturating_sub(1),
                TagEnd::Link | TagEnd::Image => {
                    b.links.pop();
                }
                _ => {}
            },
            Event::Text(t) => b.text(&t, false),
            Event::Code(t) => b.text(&t, true),
            Event::SoftBreak => b.text(" ", false),
            Event::HardBreak => b.text("\n", false),
            Event::Html(t) => {
                if let Some(h) = b.html.as_mut() {
                    h.push_str(&t);
                }
            }
            Event::InlineHtml(t) => {
                let lower = t.to_ascii_lowercase();
                if lower.starts_with("<br") {
                    b.text("\n", false);
                }
            }
            Event::TaskListMarker(on) => {
                if let Some(Frame::Item { checked, .. }) = b.stack.last_mut() {
                    *checked = Some(on);
                }
            }
            Event::Rule => {
                b.flush();
                b.add_block(Block::Rule);
            }
            _ => {}
        }
    }
    b.flush();
    while b.stack.len() > 1 {
        // unbalanced input: fold whatever is open into its parent
        match b.stack.pop() {
            Some(Frame::Quote(v) | Frame::Item { blocks: v, .. }) => v.into_iter().for_each(|x| b.add_block(x)),
            Some(Frame::List { start, items }) => b.add_block(Block::List { start, items }),
            Some(Frame::Table { head, rows, .. }) => b.add_block(Block::Table { head, rows }),
            _ => {}
        }
    }
    match b.stack.pop() {
        Some(Frame::Root(v)) => v,
        _ => Vec::new(),
    }
}

// ---- rendering -------------------------------------------------------------------------

/// Element ids for the clickable texts of one rendered document.
struct Ids {
    prefix: String,
    n: usize,
}

impl Ids {
    fn next(&mut self) -> gpui::ElementId {
        self.n += 1;
        gpui::ElementId::Name(format!("{}-{}", self.prefix, self.n).into())
    }
}

fn inline(i: &Inline, ids: &mut Ids) -> AnyElement {
    let t = theme();
    let highlights: Vec<(Range<usize>, HighlightStyle)> = i
        .runs
        .iter()
        .filter(|(_, s)| *s != Style::default())
        .map(|(r, s)| {
            let mut h = HighlightStyle::default();
            if s.bold {
                h.font_weight = Some(FontWeight::BOLD);
            }
            if s.italic {
                h.font_style = Some(FontStyle::Italic);
            }
            if s.strike {
                h.strikethrough = Some(StrikethroughStyle { thickness: px(1.), color: None });
            }
            if s.code {
                h.background_color = Some(t.surface_highest);
                h.color = Some(t.on_surface);
            }
            if s.link {
                h.color = Some(t.primary);
                h.underline = Some(UnderlineStyle { thickness: px(1.), color: Some(t.primary.opacity(0.5)), wavy: false });
            }
            (r.clone(), h)
        })
        .collect();
    let styled = StyledText::new(i.text.clone()).with_highlights(highlights);
    if i.links.is_empty() {
        return div().w_full().child(styled).into_any_element();
    }
    let ranges: Vec<Range<usize>> = i.links.iter().map(|(r, _)| r.clone()).collect();
    let urls: Vec<String> = i.links.iter().map(|(_, u)| u.clone()).collect();
    let tips = urls.clone();
    let ranges_for_tip = ranges.clone();
    div()
        .w_full()
        .child(
            InteractiveText::new(ids.next(), styled)
                .on_click(ranges, move |ix, _, cx| {
                    if let Some(u) = urls.get(ix).filter(|u| u.starts_with("http://") || u.starts_with("https://") || u.starts_with("mailto:")) {
                        cx.open_url(u);
                    }
                })
                .tooltip(move |ix, window, cx| {
                    let n = ranges_for_tip.iter().position(|r| r.contains(&ix))?;
                    Some(super::overlay::tooltip(tips[n].clone())(window, cx))
                }),
        )
        .into_any_element()
}

fn blocks(list: &[Block], ids: &mut Ids) -> Vec<AnyElement> {
    list.iter().map(|b| block(b, ids)).collect()
}

fn block(b: &Block, ids: &mut Ids) -> AnyElement {
    let t = theme();
    match b {
        Block::Para(i) => inline(i, ids),
        Block::Heading(level, i) => {
            let size = match level {
                1 => theme::text() * 1.5,
                2 => theme::text() * 1.3,
                3 => theme::text() * 1.15,
                _ => theme::text(),
            };
            div()
                .w_full()
                .mt(px(4.))
                .text_size(size)
                .font_weight(FontWeight::BOLD)
                .text_color(t.on_surface)
                .when(*level <= 2, |s| s.pb(px(4.)).border_b_1().border_color(t.outline_variant.opacity(0.6)))
                .child(inline(i, ids))
                .into_any_element()
        }
        Block::Code(code) => div()
            .id(ids.next())
            .w_full()
            .p(px(10.))
            .rounded(theme::RADIUS)
            .bg(t.surface_high)
            .overflow_x_scroll()
            .font_family(t.font_mono.clone())
            .text_size(theme::text_code())
            .text_color(t.on_surface)
            .children(code.lines().map(|l| div().whitespace_nowrap().child(if l.is_empty() { " ".to_string() } else { crate::highlight::expand_tabs(l) })))
            .into_any_element(),
        Block::Quote(inner) => div()
            .w_full()
            .pl(px(12.))
            .border_l_2()
            .border_color(t.outline_variant)
            .text_color(t.on_surface_variant)
            .flex()
            .flex_col()
            .gap(px(8.))
            .children(blocks(inner, ids))
            .into_any_element(),
        Block::List { start, items } => div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(3.))
            .children(items.iter().enumerate().map(|(n, item)| {
                let marker: AnyElement = match (item.checked, start) {
                    (Some(on), _) => div().pt(px(1.)).child(super::overlay::checkbox(on)).into_any_element(),
                    (None, Some(s)) => div().text_color(t.outline).child(format!("{}.", s + n as u64)).into_any_element(),
                    (None, None) => div().text_color(t.outline).child("•").into_any_element(),
                };
                div()
                    .w_full()
                    .flex()
                    .gap(px(6.))
                    .child(div().w(px(22.)).flex_none().flex().justify_end().child(marker))
                    .child(div().flex_1().min_w_0().flex().flex_col().gap(px(4.)).children(blocks(&item.blocks, ids)))
            }))
            .into_any_element(),
        Block::Table { head, rows } => {
            let cell = |i: &Inline, head: bool, ids: &mut Ids| {
                div()
                    .flex_1()
                    .min_w_0()
                    .px(px(8.))
                    .py(px(4.))
                    .border_r_1()
                    .border_color(t.outline_variant.opacity(0.6))
                    .when(head, |s| s.font_weight(FontWeight::BOLD))
                    .child(inline(i, ids))
            };
            let row = |cells: &[Inline], head: bool, ids: &mut Ids| {
                div()
                    .w_full()
                    .flex()
                    .border_b_1()
                    .border_color(t.outline_variant.opacity(0.6))
                    .when(head, |s| s.bg(t.surface_high))
                    .children(cells.iter().map(|c| cell(c, head, ids)).collect::<Vec<_>>())
            };
            let mut out = vec![row(head, true, ids)];
            for r in rows {
                out.push(row(r, false, ids));
            }
            div()
                .w_full()
                .rounded(theme::RADIUS_SM)
                .overflow_hidden()
                .border_1()
                .border_color(t.outline_variant.opacity(0.6))
                .children(out)
                .into_any_element()
        }
        Block::Rule => div().w_full().h(px(1.)).my(px(2.)).bg(t.outline_variant).into_any_element(),
    }
}

/// The document as a column. `id` keeps the element ids of several
/// documents on one page apart.
pub fn render(doc: &[Block], id: &str) -> AnyElement {
    let mut ids = Ids { prefix: format!("md-{id}"), n: 0 };
    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(8.))
        .line_height(gpui::relative(1.45))
        .children(blocks(doc, &mut ids))
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn structure() {
        let doc = parse(
            "# Title\n\nSome **bold** and `code` with a [link](https://x.y).\n\n- [x] done\n- open\n\n```rust\nfn a() {}\n```\n\n<!-- template comment -->\n\n| a | b |\n|---|---|\n| 1 | 2 |\n",
        );
        assert!(matches!(&doc[0], Block::Heading(1, i) if i.text == "Title"));
        let Block::Para(p) = &doc[1] else { panic!("{doc:?}") };
        assert_eq!(p.text, "Some bold and code with a link.");
        assert_eq!(p.links.len(), 1);
        assert_eq!(&p.text[p.links[0].0.clone()], "link");
        let Block::List { start: None, items } = &doc[2] else { panic!("{doc:?}") };
        assert_eq!(items[0].checked, Some(true));
        assert!(matches!(&items[1].blocks[0], Block::Para(i) if i.text == "open"));
        assert!(matches!(&doc[3], Block::Code(c) if c == "fn a() {}"));
        // the HTML comment leaves nothing behind
        let Block::Table { head, rows } = &doc[4] else { panic!("{doc:?}") };
        assert_eq!((head.len(), rows.len()), (2, 1));
        assert_eq!(doc.len(), 5);
    }
}
