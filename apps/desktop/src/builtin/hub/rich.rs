//! Steam's BBCode and HTML (Workshop descriptions, guides, forum posts,
//! news) laid out natively: text with clickable links, headings, quotes,
//! lists, tables, code, spoilers, images and video thumbnails.
//!
//! Plain inline text styling follows `ui::widgets::markup`; this adds the
//! block parts (pictures, quotes) and links, which a single label can't do.

use egui::text::{LayoutJob, TextFormat};
use crate::builtin::chat_render;
use crate::builtin::emoticons;
use egui::{Color32, CornerRadius, Pos2, Rect, Sense, Stroke, Ui, vec2};
use std::collections::HashMap;
use ui::{Theme, icons, widgets as w};

#[derive(Debug, Clone, PartialEq)]
pub enum Block {
    Para(Vec<Span>),
    Image(String),
    /// A YouTube video id.
    Video(String),
    Film(Film),
    Quote(Vec<Block>),
    Code(String),
    Hr,
}

/// A short film of a store page, which plays by itself: its first picture and
/// the files that hold it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Film {
    pub poster: String,
    pub files: Vec<String>,
    pub size: [f32; 2],
}

/// What the user clicked inside rendered rich content.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Click {
    Link(String),
    Image(String),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Span {
    pub text: String,
    pub style: Style,
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Style {
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub strike: bool,
    /// 1–3 for headings.
    pub heading: u8,
    pub spoiler: bool,
    pub dim: bool,
    pub color: Option<Color32>,
    /// The text is the name of a Steam emoticon, between colons.
    pub emoticon: bool,
    /// The dot or the number before an entry of a list.
    pub mark: bool,
    /// Index into [`Doc::links`].
    pub link: Option<usize>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Doc {
    pub blocks: Vec<Block>,
    pub links: Vec<String>,
    /// The sizes that pictures have in the text, by their address.
    pub sizes: Vec<(String, [f32; 2])>,
}

/// The empty line between two paragraphs of HTML. The mark in it is never
/// drawn: it tells this line from one that somebody typed.
const GAP: &str = "\u{2029}\n";

/// Between the paragraphs in a list, where Steam leaves half of that.
const HALF: &str = "\u{2028}\n";

/// What an opened tag changed, so its closing tag can undo it.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Kind {
    Inline,
    Quote,
    List { ordered: bool, n: u32 },
    /// A `[url]x[/url]` whose target is its text.
    BareUrl(usize),
}

struct Open {
    name: String,
    prev: Style,
    kind: Kind,
}

struct Parser {
    html: bool,
    /// Finished blocks, one list per open quote (root first).
    frames: Vec<Vec<Block>>,
    para: Vec<Span>,
    style: Style,
    open: Vec<Open>,
    links: Vec<String>,
    sizes: Vec<(String, [f32; 2])>,
}

impl Parser {
    /// An emoticon, in a span of its own.
    fn emoticon(&mut self, name: &str) {
        match model::chat::emoticon_name(name) {
            Some(name) => self.para.push(Span { text: format!(":{name}:"), style: Style { emoticon: true, ..self.style } }),
            None => self.text(name),
        }
    }

    fn text(&mut self, s: &str) {
        if s.is_empty() {
            return;
        }
        let mut s = decode(s);
        if self.html {
            // HTML ignores source line breaks; `<br>` makes them.
            s = s.replace(['\r', '\n', '\t'], " ");
            while s.contains("  ") {
                s = s.replace("  ", " ");
            }
            let at_line_start = self.para.last().map(|p| p.style.mark || p.text.ends_with('\n')).unwrap_or(true);
            if at_line_start {
                s = s.trim_start().to_string();
            }
            if s.is_empty() {
                return;
            }
        }
        match self.para.last_mut() {
            Some(last) if last.style == self.style => last.text.push_str(&s),
            _ => self.para.push(Span { text: s, style: self.style }),
        }
    }

    fn newline(&mut self) {
        if !self.para.is_empty() {
            let style = Style { link: None, spoiler: false, ..self.style };
            match self.para.last_mut() {
                Some(last) if last.style == style => last.text.push('\n'),
                _ => self.para.push(Span { text: "\n".into(), style }),
            }
        }
    }

    /// A line break unless we're already at the start of a line.
    fn line(&mut self) {
        if self.para.last().is_some_and(|p| !p.text.ends_with('\n')) {
            self.newline();
        }
    }

    /// Room after a paragraph. An empty one leaves it too.
    fn gap(&mut self) {
        self.gap_of(GAP);
    }

    fn gap_of(&mut self, mark: &str) {
        self.line();
        if let Some(last) = self.para.last_mut() {
            last.text.push_str(mark);
        }
    }

    /// The end of a BBCode paragraph.
    fn paragraph(&mut self) {
        self.gap_of(if self.open.iter().any(|o| matches!(o.kind, Kind::List { .. })) { HALF } else { GAP });
    }

    fn flush(&mut self) {
        let mut spans = std::mem::take(&mut self.para);
        // Trim blank lines around the paragraph.
        while spans.last().is_some_and(|s| s.text.trim().is_empty()) {
            spans.pop();
        }
        if let Some(last) = spans.last_mut() {
            last.text = last.text.trim_end().to_string();
        }
        while spans.first().is_some_and(|s| s.text.trim().is_empty()) {
            spans.remove(0);
        }
        if let Some(first) = spans.first_mut() {
            first.text = first.text.trim_start_matches(['\n', ' ']).to_string();
        }
        if !spans.is_empty() {
            self.block(Block::Para(spans));
        }
    }

    fn block(&mut self, b: Block) {
        if let Some(f) = self.frames.last_mut() {
            f.push(b);
        }
    }

    fn push_block(&mut self, b: Block) {
        self.flush();
        self.block(b);
    }

    fn link(&mut self, url: &str) -> usize {
        self.links.push(unwrap_link(url));
        self.links.len() - 1
    }

    fn opened(&mut self, name: &str, kind: Kind) {
        self.open.push(Open { name: name.to_string(), prev: self.style, kind });
    }

    fn close(&mut self, name: &str) {
        let Some(at) = self.open.iter().rposition(|o| o.name == name) else { return };
        // Close anything left open inside it too.
        while self.open.len() > at {
            let o = self.open.pop().unwrap();
            match o.kind {
                Kind::Quote => {
                    self.flush();
                    if self.frames.len() > 1 {
                        let inner = self.frames.pop().unwrap();
                        self.block(Block::Quote(inner));
                    }
                }
                Kind::List { .. } => self.line(),
                Kind::BareUrl(i) => {
                    // `[url]https://…[/url]`: the text is the address.
                    let text: String = self.para.iter().rev().take_while(|s| s.style.link == Some(i)).map(|s| s.text.as_str()).collect::<Vec<_>>().into_iter().rev().collect();
                    if let Some(l) = self.links.get_mut(i) {
                        *l = unwrap_link(text.trim());
                    }
                }
                Kind::Inline => {}
            }
            self.style = o.prev;
        }
    }

    fn list_item(&mut self) {
        self.line();
        let bullet = match self.open.iter_mut().rev().find_map(|o| if let Kind::List { ordered, n } = &mut o.kind { Some((ordered, n)) } else { None }) {
            Some((true, n)) => {
                *n += 1;
                format!("{n}. ")
            }
            _ => "•  ".to_string(),
        };
        let style = self.style;
        self.style = Style { link: None, mark: true, ..style };
        self.text_raw(&bullet);
        self.style = style;
    }

    fn text_raw(&mut self, s: &str) {
        match self.para.last_mut() {
            Some(last) if last.style == self.style => last.text.push_str(s),
            _ => self.para.push(Span { text: s.to_string(), style: self.style }),
        }
    }
}

/// Undo Steam's link filter (`/linkfilter/?u=…`) so links show their target.
pub fn unwrap_link(url: &str) -> String {
    let url = decode(url.trim());
    for key in ["linkfilter/?u=", "linkfilter/?url="] {
        if let Some(i) = url.find(key) {
            let target = &url[i + key.len()..];
            return percent_decode(target.split('&').next().unwrap_or(target));
        }
    }
    url
}

fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Some(b) = std::str::from_utf8(&bytes[i + 1..i + 3]).ok().and_then(|h| u8::from_str_radix(h, 16).ok()) {
                out.push(b);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn decode(s: &str) -> String {
    client::hub::decode(s)
}

/// An HTML attribute's value.
fn attr(tag: &str, name: &str) -> Option<String> {
    let lower = tag.to_ascii_lowercase();
    let mut from = 0;
    while let Some(i) = lower[from..].find(name).map(|i| i + from) {
        let before_ok = i == 0 || lower.as_bytes()[i - 1].is_ascii_whitespace();
        let rest = &tag[i + name.len()..];
        let rest_trim = rest.trim_start();
        if before_ok && rest_trim.starts_with('=') {
            let v = rest_trim[1..].trim_start();
            let (q, body) = match v.chars().next() {
                Some(c @ ('"' | '\'')) => (Some(c), &v[1..]),
                _ => (None, v),
            };
            let end = match q {
                Some(q) => body.find(q).unwrap_or(body.len()),
                None => body.find([' ', '>']).unwrap_or(body.len()),
            };
            return Some(body[..end].to_string());
        }
        from = i + name.len();
    }
    None
}

/// The width and height that a tag gives.
fn size_of(tag: &str) -> Option<[f32; 2]> {
    let side = |name| attr(tag, name)?.trim_end_matches('/').parse::<f32>().ok().filter(|n| (1.0..=8192.0).contains(n));
    Some([side("width")?, side("height")?])
}

fn youtube_id(s: &str) -> Option<String> {
    for key in ["youtube.com/embed/", "youtube.com/watch?v=", "youtu.be/", "youtube-nocookie.com/embed/"] {
        if let Some(i) = s.find(key) {
            let id: String = s[i + key.len()..].chars().take_while(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_').collect();
            if crate::links::valid_youtube_id(&id).is_some() && id.len() >= 6 {
                return Some(id);
            }
        }
    }
    None
}

fn parse_color(v: &str) -> Option<Color32> {
    let v = v.trim().trim_matches(|c| c == '"' || c == '\'').trim_start_matches('#');
    let n = u32::from_str_radix(v.get(..6)?, 16).ok()?;
    Some(Color32::from_rgb((n >> 16) as u8, (n >> 8) as u8, n as u8))
}

/// Parse Steam markup: BBCode (`[b]`, `[url=…]`, `[img]`, `[quote]`, `[list]`,
/// `[table]`, `[previewyoutube]`) and the HTML Steam renders it to.
pub fn parse(src: &str) -> Doc {
    let lower_src = src.to_ascii_lowercase();
    let html = ["<br", "<div", "<p>", "<p ", "<a ", "<img", "<video", "<span", "<blockquote", "<ul", "<h2 "].iter().any(|t| lower_src.contains(t));
    let mut p = Parser { html, frames: vec![Vec::new()], para: Vec::new(), style: Style::default(), open: Vec::new(), links: Vec::new(), sizes: Vec::new() };
    let mut rest = src;
    while !rest.is_empty() {
        let Some(at) = rest.find(['[', '<']) else {
            p.text(rest);
            break;
        };
        p.text(&rest[..at]);
        let bracket = rest.as_bytes()[at] == b'[';
        let close_ch = if bracket { ']' } else { '>' };
        let Some(end) = rest[at..].find(close_ch).map(|e| e + at) else {
            p.text(&rest[at..]);
            break;
        };
        let tag = &rest[at + 1..end];
        let after = &rest[end + 1..];
        let lower = tag.to_ascii_lowercase();
        let closing = lower.starts_with('/');
        let name: String = lower.trim_start_matches('/').chars().take_while(|c| c.is_ascii_alphanumeric() || *c == '*').collect();
        if bracket {
            match handle_bbcode(&mut p, &name, tag, closing, after) {
                Some(skip) => rest = &after[skip..],
                None => {
                    // Not a tag: keep the bracket as text.
                    p.text(&rest[at..at + 1]);
                    rest = &rest[at + 1..];
                }
            }
        } else {
            if name.is_empty() && !lower.starts_with("!--") {
                p.text(&rest[at..at + 1]);
                rest = &rest[at + 1..];
                continue;
            }
            rest = &after[handle_html(&mut p, &name, tag, closing, after)..];
        }
    }
    p.flush();
    // Close quotes left open.
    while p.frames.len() > 1 {
        let inner = p.frames.pop().unwrap();
        p.block(Block::Quote(inner));
    }
    Doc { blocks: p.frames.pop().unwrap_or_default(), links: p.links, sizes: p.sizes }
}

/// The paragraph of an entry begins beside its mark: how long the tag is that
/// opens it. The texts of the store have the two languages mixed.
fn beside_mark(after: &str) -> usize {
    let opens = ["[p]", "<p>", "<p "].iter().any(|tag| after.starts_with(tag));
    if opens { after.find([']', '>']).map_or(0, |end| end + 1) } else { 0 }
}

/// Handles one BBCode tag; returns how much of `after` it used, or `None`
/// if it isn't a tag.
fn handle_bbcode(p: &mut Parser, name: &str, tag: &str, closing: bool, after: &str) -> Option<usize> {
    let value = tag.split_once('=').map(|(_, v)| v.trim().trim_matches(['"', '\'']).to_string());
    // Tags whose content is taken as is.
    let raw = |end: &str| -> (String, usize) {
        let lower = after.to_ascii_lowercase();
        match lower.find(end) {
            Some(i) => (after[..i].to_string(), i + end.len()),
            None => (after.to_string(), after.len()),
        }
    };
    if closing {
        match name {
            "b" | "i" | "u" | "s" | "strike" | "url" | "color" | "spoiler" | "quote" | "list" | "olist" | "h1" | "h2" | "h3" | "th" => {
                if matches!(name, "h1" | "h2" | "h3") {
                    p.close(name);
                    p.newline();
                } else {
                    p.close(name);
                }
                // The room after the last paragraph of a list is that of the list.
                if name.ends_with("list") && p.para.last().is_some_and(|s| s.text.ends_with(HALF)) {
                    p.gap();
                }
            }
            "p" => p.paragraph(),
            "tr" => p.line(),
            "td" | "table" | "previewimg" | "previewyoutube" | "img" | "code" | "noparse" | "hr" | "*" => {
                if name == "table" {
                    p.line();
                }
            }
            _ => return None,
        }
        return Some(0);
    }
    match name {
        "b" | "i" | "u" | "s" | "strike" | "spoiler" | "h1" | "h2" | "h3" | "th" => {
            if matches!(name, "h1" | "h2" | "h3") {
                p.line();
            }
            p.opened(name, Kind::Inline);
            match name {
                "b" | "th" => p.style.bold = true,
                "i" => p.style.italic = true,
                "u" => p.style.underline = true,
                "s" | "strike" => p.style.strike = true,
                "spoiler" => p.style.spoiler = true,
                h => p.style.heading = h[1..].parse().unwrap_or(1),
            }
        }
        "color" => {
            p.opened(name, Kind::Inline);
            p.style.color = value.as_deref().and_then(parse_color).or(p.style.color);
        }
        "url" => match value.filter(|v| !v.is_empty()) {
            Some(v) => {
                let i = p.link(&v);
                p.opened(name, Kind::Inline);
                p.style.link = Some(i);
            }
            None => {
                let i = p.link("");
                p.opened(name, Kind::BareUrl(i));
                p.style.link = Some(i);
            }
        },
        // An empty paragraph is an empty line.
        "p" if after.starts_with("[/p]") => {
            p.newline();
            return Some("[/p]".len());
        }
        "p" => p.line(),
        "img" => {
            let (url, used) = raw("[/img]");
            // Newer posts have the address in the tag: `[img src="…"][/img]`.
            let url = attr(tag, "src").unwrap_or_else(|| url.trim().to_string());
            if crate::links::validate_http_url(&url).is_some() {
                p.push_block(Block::Image(url));
            }
            return Some(used);
        }
        "previewyoutube" => {
            let id = value.unwrap_or_default().split(';').next().unwrap_or_default().to_string();
            if let Some(id) = crate::links::valid_youtube_id(&id) {
                p.push_block(Block::Video(id.to_string()));
            }
        }
        // Inline pictures by preview id: the item's pictures show above instead.
        "previewimg" => {
            let (_, used) = raw("[/previewimg]");
            return Some(used);
        }
        "code" => {
            let (code, used) = raw("[/code]");
            p.push_block(Block::Code(decode(code.trim_matches('\n'))));
            return Some(used);
        }
        "emoticon" => {
            let (name, used) = raw("[/emoticon]");
            p.emoticon(name.trim());
            return Some(used);
        }
        "noparse" => {
            let (text, used) = raw("[/noparse]");
            p.text(&text);
            return Some(used);
        }
        "quote" => {
            p.flush();
            p.frames.push(Vec::new());
            p.opened(name, Kind::Quote);
            if let Some(author) = value.as_deref().map(|v| v.split(';').next().unwrap_or(v).trim()).filter(|a| !a.is_empty()) {
                let prev = p.style;
                p.style = Style { italic: true, dim: true, ..Style::default() };
                p.text_raw(&i18n::t!("Originally posted by {name}:", name = author));
                p.newline();
                p.style = prev;
            }
        }
        "list" | "olist" => {
            p.line();
            p.opened(name, Kind::List { ordered: name == "olist", n: 0 });
        }
        "*" => {
            p.list_item();
            return Some(beside_mark(after));
        }
        "hr" => p.push_block(Block::Hr),
        "table" => p.line(),
        "tr" => p.line(),
        "td" => {
            if p.para.last().is_some_and(|s| !s.text.ends_with('\n')) {
                p.text_raw("   ·   ");
            }
        }
        "br" => p.newline(),
        _ => return None,
    }
    Some(0)
}

/// Handles one HTML tag; returns how much of `after` it used.
fn handle_html(p: &mut Parser, name: &str, tag: &str, closing: bool, after: &str) -> usize {
    let class = attr(tag, "class").unwrap_or_default();
    let has = |c: &str| class.split_whitespace().any(|x| x == c);
    if closing {
        match name {
            "div" | "span" | "blockquote" | "a" | "b" | "strong" | "i" | "em" | "u" | "s" | "strike" | "del" | "font" | "ul" | "ol" | "h1" | "h2" | "h3" | "h4" | "th" => {
                let heading = p.style.heading > 0;
                p.close(name);
                if name == "div" || heading || matches!(name, "h1" | "h2" | "h3" | "h4") {
                    p.line();
                }
            }
            "p" => p.gap(),
            "tr" | "table" => p.line(),
            _ => {}
        }
        return 0;
    }
    match name {
        "br" => p.newline(),
        "p" => p.line(),
        "hr" => p.push_block(Block::Hr),
        "script" | "style" => {
            let end = format!("</{name}>");
            return after.to_ascii_lowercase().find(&end).map(|i| i + end.len()).unwrap_or(after.len());
        }
        "img" => {
            let src = attr(tag, "src").unwrap_or_default();
            if has("emoticon") || src.contains("/emoticon/") || src.contains("/emoticonlarge/") {
                let of_file = || src.split(['?', '#']).next()?.rsplit_once('/').map(|(_, name)| name.to_owned());
                if let Some(name) = attr(tag, "alt").filter(|alt| !alt.is_empty()).or_else(of_file) {
                    p.emoticon(&name);
                }
            } else if crate::links::validate_http_url(&src).is_some() {
                p.sizes.extend(size_of(tag).map(|size| (src.clone(), size)));
                p.push_block(Block::Image(src));
            }
        }
        "video" => {
            let poster = attr(tag, "poster").filter(|url| crate::links::validate_http_url(url).is_some());
            p.push_block(Block::Film(Film { poster: poster.unwrap_or_default(), files: Vec::new(), size: size_of(tag).unwrap_or_default() }));
        }
        "source" => {
            if let Some(Block::Film(film)) = p.frames.last_mut().and_then(|f| f.last_mut()) {
                film.files.extend(attr(tag, "src").filter(|url| crate::links::validate_http_url(url).is_some()));
            }
        }
        "iframe" => {
            if let Some(id) = attr(tag, "src").as_deref().and_then(youtube_id) {
                p.push_block(Block::Video(id));
            }
            return after.to_ascii_lowercase().find("</iframe>").map(|i| i + 9).unwrap_or(0);
        }
        "a" => {
            let href = attr(tag, "href").unwrap_or_default();
            // Steam wraps every picture in a link to itself; the picture is enough.
            let wraps_image = has("modalContentLink") || after.trim_start().to_ascii_lowercase().starts_with("<img");
            p.opened(name, Kind::Inline);
            if !href.is_empty() && !href.starts_with("javascript") && !wraps_image {
                let i = p.link(&href);
                p.style.link = Some(i);
            }
        }
        "b" | "strong" | "th" => {
            p.opened(name, Kind::Inline);
            p.style.bold = true;
        }
        "i" | "em" => {
            p.opened(name, Kind::Inline);
            p.style.italic = true;
        }
        "u" => {
            p.opened(name, Kind::Inline);
            p.style.underline = true;
        }
        "s" | "strike" | "del" => {
            p.opened(name, Kind::Inline);
            p.style.strike = true;
        }
        "font" => {
            p.opened(name, Kind::Inline);
            p.style.color = attr(tag, "color").as_deref().and_then(parse_color).or(p.style.color);
        }
        "h1" | "h2" | "h3" | "h4" => {
            p.line();
            p.opened(name, Kind::Inline);
            p.style.heading = name[1..].parse::<u8>().unwrap_or(1).min(3);
        }
        "blockquote" => {
            p.flush();
            p.frames.push(Vec::new());
            p.opened(name, Kind::Quote);
        }
        "ul" | "ol" => {
            p.line();
            p.opened(name, Kind::List { ordered: name == "ol", n: 0 });
        }
        "li" => {
            p.list_item();
            return beside_mark(after);
        }
        "tr" => p.line(),
        "td" => {
            if p.para.last().is_some_and(|s| !s.text.ends_with('\n')) {
                p.text_raw("   ·   ");
            }
        }
        "div" | "span" => {
            if has("bb_code") || has("codeblock") {
                // Code keeps its own lines.
                let end = after.to_ascii_lowercase().find("</div>").unwrap_or(after.len());
                let code = after[..end].replace("<br>", "\n").replace("<br/>", "\n");
                p.push_block(Block::Code(client::hub::decode(&strip(&code))));
                return (end + 6).min(after.len());
            }
            if class.contains("YouTubeVideo") || class.contains("youtube") {
                if let Some(id) = attr(tag, "data-youtube")
                    .or_else(|| attr(tag, "id").map(|i| i.trim_start_matches("youtubeEmbed_").to_string()))
                    .and_then(|i| crate::links::valid_youtube_id(&i).map(str::to_string))
                    .filter(|i| i.len() >= 6)
                {
                    p.push_block(Block::Video(id));
                }
            }
            if name == "div" {
                p.line();
            }
            if has("bb_blockquote") || has("quote") {
                p.flush();
                p.frames.push(Vec::new());
                p.opened(name, Kind::Quote);
                return 0;
            }
            p.opened(name, Kind::Inline);
            if let Some(h) = ["bb_h1", "bb_h2", "bb_h3", "subSectionTitle"].iter().position(|c| has(c)) {
                p.style.heading = (h as u8 + 1).min(3);
            }
            if has("bb_spoiler") {
                p.style.spoiler = true;
            }
            if has("bb_quoteauthor") {
                p.style.italic = true;
                p.style.dim = true;
            }
            if has("bb_strike") {
                p.style.strike = true;
            }
            if let Some(c) = attr(tag, "style").and_then(|s| s.split(';').find_map(|r| r.trim().strip_prefix("color:").map(|v| v.trim().to_string()))) {
                p.style.color = parse_color(&c).or(p.style.color);
            }
            if has("bb_hr") {
                p.push_block(Block::Hr);
            }
        }
        _ => {}
    }
    0
}

fn strip(html: &str) -> String {
    let mut out = String::new();
    let mut in_tag = false;
    for c in html.chars() {
        match c {
            '<' => in_tag = true,
            '>' if in_tag => in_tag = false,
            _ if !in_tag => out.push(c),
            _ => {}
        }
    }
    out
}

// ---------- layout ----------

/// A picture that stands among the words, where it begins and how large it is.
struct Inline {
    at: usize,
    size: f32,
    what: Picture,
}

#[derive(Clone)]
enum Picture {
    Emoticon(String),
    /// Where the picture of an emoji is.
    Emoji(String),
}

/// The text with its links and pictures. Without `ui` there are no pictures: the
/// names of emoticons stand in their place.
#[allow(clippy::type_complexity)]
fn job(ui: Option<&Ui>, t: &Theme, spans: &[Span], (size, line, gap): Type, color: Color32, width: f32, reveal: bool) -> (LayoutJob, Vec<(std::ops::Range<usize>, usize)>, Vec<Inline>) {
    let mut job = LayoutJob::default();
    job.wrap.max_width = width;
    let mut pictures = Vec::new();
    // Where the text of each link stands. egui joins sections of one format, so
    // two links side by side have no border there.
    let mut links = Vec::new();
    // Steam's pages: titles are blue and thin, links have a line under them.
    let web = ui::steam(t);
    // The last text was a title; the room under it comes after its line ends.
    let (mut after_title, mut room_due) = (false, false);
    // Long texts use the same few pictures again and again.
    let mut emoticons_there: HashMap<&str, bool> = HashMap::new();
    let mut emoji_there: HashMap<String, Option<String>> = HashMap::new();
    for s in spans {
        let st = s.style;
        let fs = match st.heading {
            1 => size * 1.45,
            2 => size * 1.25,
            3 => size * 1.12,
            _ => size,
        };
        let mut c = st.color.unwrap_or(if st.dim { t.text_dim } else { color });
        if st.link.is_some() {
            c = t.accent;
        }
        if web && st.heading > 0 && st.link.is_none() {
            c = crate::steam::web_parts::TITLE;
        }
        let bold = if web { st.bold } else { st.bold || st.heading > 0 };
        let mut f = TextFormat { font_id: if bold { w::font_semibold(fs) } else { w::font(fs) }, color: c, italics: st.italic, ..Default::default() };
        if st.underline || web && st.link.is_some() {
            f.underline = Stroke::new(1.0, c);
        }
        if st.strike {
            f.strikethrough = Stroke::new(1.0, c);
        }
        if st.spoiler && !reveal {
            f.color = t.text_faint.gamma_multiply(0.0);
            f.background = t.raised;
        } else if st.spoiler {
            f.background = t.raised;
        }
        if st.heading > 0 {
            f.line_height = Some(fs * if web { 1.2 } else { 1.6 });
        } else if web {
            f.line_height = Some(line);
        }
        let empty = |high: f32| TextFormat { font_id: w::font(1.0), line_height: Some(high), ..Default::default() };
        // Steam leaves a little room over and under a title.
        let title = web && st.heading > 0;
        if web && title != after_title && !job.text.is_empty() {
            let newline = !job.text.ends_with('\n') && s.text.starts_with('\n');
            if job.text.ends_with('\n') && !s.text.starts_with('\n') {
                job.append("\n", 0.0, empty(if title { 8.0 } else { 6.0 }));
            } else if newline && !title {
                room_due = true;
            }
        }
        after_title = title;
        let from = job.text.len();
        // Steam's emoticons are 18 points large in a text of 14.
        let large = (fs * 18.0 / 14.0).round();
        let mut put = |job: &mut LayoutJob, ui: &Ui, size: f32, what: Picture| {
            pictures.push(Inline { at: job.text.len(), size, what });
            // The line stays as high as its words, so that the picture stands beside them.
            let line_height = f.line_height.or_else(|| Some(ui.fonts_mut(|fonts| fonts.row_height(&f.font_id))));
            job.append(chat_render::WIDE_SPACE.encode_utf8(&mut [0; 4]), 0.0, TextFormat { font_id: chat_render::slot_font(ui, size), line_height, ..f.clone() });
        };
        if let Some(ui) = ui.filter(|_| st.emoticon) {
            let name = s.text.trim_matches(':');
            // One that cannot be had is read by its name.
            if *emoticons_there.entry(name).or_insert_with(|| emoticons::texture(ui.ctx(), emoticons::Kind::Emoticon, name, vec2(large, large), false, false) != (None, false)) {
                put(&mut job, ui, large, Picture::Emoticon(name.to_owned()));
                links.extend(st.link.map(|link| (from..job.text.len(), link)));
                continue;
            }
        }
        for (room, text) in paragraphs(&s.text) {
            if room == 1.0 || web && room > 0.0 {
                // Steam leaves half a line free, not a whole one.
                let room = if web { empty(gap * room) } else { TextFormat { underline: Stroke::NONE, strikethrough: Stroke::NONE, ..f.clone() } };
                job.append("\n", 0.0, room);
            }
            for line in lines(text, web) {
                // An entry of a list stands a little to the right.
                let mut stands_in = if web && line.starts_with("•  ") { 14.0 } else { 0.0 };
                for (text, emoji) in chat_render::cut_at_emoji(line) {
                    let find = |ui: &Ui, file: &str| ui::emoji::address(ui.ctx(), file).filter(|address| w::image_state(ui, address) != w::ImageState::Missing);
                    let address = ui.zip(emoji).and_then(|(ui, file)| Some((ui, emoji_there.entry(file).or_insert_with_key(|file| find(ui, file)).clone()?)));
                    match address {
                        Some((ui, address)) => put(&mut job, ui, (fs * 1.2).round(), Picture::Emoji(address)),
                        None => job.append(text, std::mem::take(&mut stands_in), f.clone()),
                    }
                }
                if std::mem::take(&mut room_due) {
                    job.append("\n", 0.0, empty(6.0));
                }
            }
        }
        links.extend(st.link.map(|link| (from..job.text.len(), link)));
    }
    (job, links, pictures)
}

/// The text between the marks for room, each with how much of a whole gap comes before it.
fn paragraphs(text: &str) -> Vec<(f32, &str)> {
    let (mut out, mut room, mut rest) = (Vec::new(), 0.0, text);
    while let Some(at) = rest.find(['\u{2028}', '\u{2029}']) {
        out.push((room, &rest[..at]));
        room = if rest[at..].starts_with('\u{2028}') { 0.5 } else { 1.0 };
        rest = &rest[at + '\u{2028}'.len_utf8()..];
        rest = rest.strip_prefix('\n').unwrap_or(rest);
    }
    out.push((room, rest));
    out
}

/// The text itself, or on Steam's pages line by line.
fn lines(text: &str, web: bool) -> Vec<&str> {
    match text {
        "" => vec![],
        _ if web => text.split_inclusive('\n').collect(),
        _ => vec![text],
    }
}

/// Draw a document. Returns a link the user clicked (to open natively when
/// it's a Steam page, in the browser otherwise) or a picture to enlarge.
pub fn show(ui: &mut Ui, t: &Theme, doc: &Doc, size: f32) -> Option<Click> {
    show_as(ui, t, doc, of(size))
}

/// [`show`] where Steam has lines of another height.
pub fn show_as(ui: &mut Ui, t: &Theme, doc: &Doc, how: Type) -> Option<Click> {
    let mut clicked = None;
    show_blocks(ui, t, &doc.blocks, &doc.links, how, &mut clicked, 0);
    clicked
}

/// The size of the text, the height of its lines and the room after a
/// paragraph. The last two count for the Steam theme only.
pub type Type = (f32, f32, f32);

/// Lines 20 apart at 14 points and 18 at 13, with half a line after a paragraph.
fn of(size: f32) -> Type {
    (size, (size * 1.4).round(), (size * 0.714).round())
}

fn show_blocks(ui: &mut Ui, t: &Theme, blocks: &[Block], links: &[String], how: Type, clicked: &mut Option<Click>, depth: usize) {
    let size = how.0;
    for (i, b) in blocks.iter().enumerate() {
        if i > 0 {
            ui.add_space(size * 0.55);
        }
        match b {
            Block::Para(spans) => {
                let width = ui.available_width();
                let id = ui.next_auto_id();
                let reveal = ui.ctx().data(|d| d.get_temp::<bool>(id)).unwrap_or(false);
                let (job, link_at, pictures) = job(Some(ui), t, spans, how, t.text, width, reveal);
                let text = job.text.clone();
                let galley = ui.painter().layout_job(job);
                let has_spoiler = spans.iter().any(|s| s.style.spoiler);
                // What a spoiler hides, it hides with its pictures.
                let sections = &galley.job.sections;
                let hides = |at: usize| sections.get(sections.partition_point(|s| s.byte_range.end.0 <= at)).is_some_and(|s| s.format.color == Color32::TRANSPARENT);
                let places = chat_render::slots_at(&galley, Pos2::ZERO, pictures.iter().map(|p| (p.at, p.size)));
                let pictures: Vec<(Rect, Picture)> = places.into_iter().zip(pictures).filter(|(_, p)| !hides(p.at)).map(|(place, p)| (place, p.what)).collect();
                // Text with nothing to click in it leaves the click to what is under it.
                let live = has_spoiler || link_at.iter().any(|(_, l)| links.get(*l).is_some_and(|url| !url.is_empty()));
                let (rect, resp) = ui.allocate_exact_size(vec2(width, galley.size().y), if live { Sense::click() } else { Sense::hover() });
                // Which link (if any) is under the pointer.
                let hovered_link = resp.hover_pos().and_then(|pos| {
                    let c = galley.cursor_from_pos(pos - rect.min);
                    let byte = text.char_indices().nth(c.index.0).map(|(b, _)| b)?;
                    link_at.iter().find(|(r, _)| r.contains(&byte)).and_then(|(_, l)| links.get(*l)).filter(|url| !url.is_empty())
                });
                ui.painter().galley(rect.min, galley, t.text);
                for (n, (place, picture)) in pictures.into_iter().enumerate() {
                    let place = place.translate(rect.min.to_vec2());
                    if !ui.is_rect_visible(place) {
                        continue;
                    }
                    match picture {
                        Picture::Emoji(address) => _ = w::paint_contain(ui, place, &address, egui::Align2::CENTER_CENTER),
                        Picture::Emoticon(name) => {
                            emoticons::cell(ui, place, emoticons::Kind::Emoticon, &name, false, t.text);
                            ui.interact(place, resp.id.with(("emoticon", n)), Sense::hover()).on_hover_text(emoticons::Kind::Emoticon.label(&name));
                        }
                    }
                }
                if let Some(url) = hovered_link {
                    if resp.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(url).clicked() {
                        *clicked = Some(Click::Link(url.clone()));
                    }
                } else if has_spoiler && resp.clicked() {
                    ui.ctx().data_mut(|d| d.insert_temp(id, !reveal));
                } else if has_spoiler {
                    resp.on_hover_text(i18n::t!("Spoiler: click to show"));
                }
            }
            Block::Image(url) => {
                let max = ui.available_width().min(900.0);
                let sized = crate::sized_images::inline_url(url, max, 700.0, ui.ctx().pixels_per_point());
                let img = egui::Image::new(sized).max_width(max).max_height(700.0).fit_to_original_size(1.0).corner_radius(CornerRadius::same(4)).sense(Sense::click());
                let r = ui.add(img);
                if r.rect.height() < 4.0 {
                    let (rect, _) = ui.allocate_exact_size(vec2(max.min(480.0), 220.0), Sense::hover());
                    w::image_or_skeleton(ui, t, rect, url, CornerRadius::same(4));
                }
                if r.on_hover_cursor(egui::CursorIcon::ZoomIn).clicked() {
                    *clicked = Some(Click::Image(url.clone()));
                }
            }
            Block::Video(id) => {
                let Some(id) = crate::links::valid_youtube_id(id) else { continue };
                let wdt = ui.available_width().min(640.0);
                let (rect, resp) = ui.allocate_exact_size(vec2(wdt, wdt * 9.0 / 16.0), Sense::click());
                w::image_or_skeleton(ui, t, rect, &format!("https://img.youtube.com/vi/{id}/hqdefault.jpg"), CornerRadius::same(4));
                let hover = resp.hovered();
                ui.painter().circle_filled(rect.center(), 30.0, if hover { t.accent } else { Color32::from_black_alpha(170) });
                ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, icons::PLAY, w::font(26.0), Color32::WHITE);
                if resp.on_hover_text(i18n::t!("Watch on YouTube")).on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                    *clicked = Some(Click::Link(format!("https://www.youtube.com/watch?v={id}")));
                }
            }
            Block::Film(film) => {
                let wide = film.size[0].min(ui.available_width());
                let (rect, _) = ui.allocate_exact_size(vec2(wide, wide * film.size[1] / film.size[0].max(1.0)), Sense::hover());
                w::image_or_skeleton(ui, t, rect, &film.poster, CornerRadius::same(4));
            }
            Block::Quote(inner) if ui::steam(t) => {
                let frame = egui::Frame::new().stroke(Stroke::new(1.0, Color32::from_rgb(0x56, 0x70, 0x7f))).corner_radius(CornerRadius::same(3));
                frame.inner_margin(egui::Margin::same(12)).outer_margin(egui::Margin::symmetric(8, 4)).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    if depth < 6 {
                        show_blocks(ui, t, inner, links, of(size * 0.92), clicked, depth + 1);
                    }
                });
            }
            Block::Quote(inner) => {
                egui::Frame::new().fill(t.raised.gamma_multiply(0.7)).corner_radius(CornerRadius::same(4)).inner_margin(egui::Margin { left: 14, right: 10, top: 8, bottom: 8 }).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    let top = ui.min_rect().top();
                    if depth < 6 {
                        show_blocks(ui, t, inner, links, of(size * 0.95), clicked, depth + 1);
                    }
                    let left = ui.min_rect().left() - 10.0;
                    ui.painter().vline(left, top..=ui.min_rect().bottom(), Stroke::new(3.0, t.border));
                });
            }
            Block::Code(code) => {
                let frame = if ui::steam(t) {
                    egui::Frame::new().stroke(Stroke::new(1.0, Color32::from_rgb(0x53, 0x53, 0x54))).corner_radius(CornerRadius::same(3)).inner_margin(egui::Margin::same(12)).outer_margin(egui::Margin::symmetric(8, 4))
                } else {
                    egui::Frame::new().fill(t.raised).corner_radius(CornerRadius::same(4)).inner_margin(egui::Margin::same(10))
                };
                frame.show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.add(egui::Label::new(egui::RichText::new(code).monospace().size(size * 0.9).color(t.text)).wrap());
                });
            }
            Block::Hr => {
                let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 9.0), Sense::hover());
                ui.painter().hline(r.x_range(), r.center().y, Stroke::new(1.0, t.border));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(doc: &Doc) -> String {
        doc.blocks
            .iter()
            .map(|b| match b {
                Block::Para(s) => s.iter().map(|s| s.text.as_str()).collect::<String>(),
                Block::Image(u) => format!("[img {u}]"),
                Block::Video(v) => format!("[video {v}]"),
                Block::Film(f) => format!("[film {}]", f.files.join(" ")),
                Block::Quote(q) => format!("[quote {}]", text(&Doc { blocks: q.clone(), ..Default::default() })),
                Block::Code(c) => format!("[code {c}]"),
                Block::Hr => "[hr]".into(),
            })
            .collect::<Vec<_>>()
            .join(" | ")
    }

    #[test]
    fn bbcode() {
        let d = parse("[h1]Install[/h1]Put it in [b]Mods[/b].\n[img]https://i/1.png[/img]\n[list][*]one[*]two[/list][url=https://example.com]site[/url] [url]https://x.y[/url]\n[quote=Ferris;123]hi[/quote][previewyoutube=abcdefgh;full][/previewyoutube]");
        assert_eq!(text(&d), "Install\nPut it in Mods. | [img https://i/1.png] | •  one\n•  two\nsite https://x.y | [quote Originally posted by Ferris:\nhi] | [video abcdefgh]");
        assert_eq!(d.links, vec!["https://example.com".to_string(), "https://x.y".to_string()]);
        let Block::Para(s) = &d.blocks[0] else { panic!() };
        assert_eq!(s[0].style.heading, 1);
        assert!(s.iter().any(|s| s.text == "Mods" && s.style.bold));
        // Brackets that aren't tags stay.
        assert_eq!(text(&parse("[x] and [y]")), "[x] and [y]");
    }

    #[test]
    fn html() {
        let d = parse(r#"Hello <b>there</b><br>Line two<div class="bb_h1">Title</div><blockquote class="bb_blockquote"><div class="bb_quoteauthor">Originally posted by <b>A</b>:</div>quoted</blockquote>after <a href="https://steamcommunity.com/linkfilter/?u=https%3A%2F%2Fwiki.example%2Fa" class="bb_link">wiki</a><a href="https://img/full.png" class="modalContentLink"><img src="https://img/full.png" class="sharedFilePreviewImage"></a><ul class="bb_ul"><li>a</li><li>b</li></ul><span class="bb_spoiler"><span>secret</span></span>"#);
        assert_eq!(text(&d), "Hello there\nLine two\nTitle | [quote Originally posted by A:\nquoted] | after wiki | [img https://img/full.png] | •  a\n•  b\nsecret");
        assert_eq!(d.links, vec!["https://wiki.example/a".to_string()]);
        let Block::Para(s) = d.blocks.last().unwrap() else { panic!() };
        assert!(s.iter().any(|s| s.text == "secret" && s.style.spoiler));
    }

    #[test]
    fn every_paragraph_leaves_a_gap() {
        let d = parse(r#"<p class="bb_paragraph">One</p><p class="bb_paragraph"></p><p class="bb_paragraph"></p><p class="bb_paragraph">Two</p><p></p>"#);
        assert_eq!(text(&d), format!("One\n{GAP}{GAP}{GAP}Two"));
        let list = parse(r#"<ul class="bb_ul"><li><p class="bb_paragraph">One</p></li><li>Two</li></ul>"#);
        assert_eq!(text(&list), format!("•  One\n{GAP}•  Two"));
        let Block::Para(spans) = &d.blocks[0] else { panic!() };
        let (job, ..) = job(None, &Theme::nevko(), spans, of(14.0), Color32::WHITE, 300.0, false);
        assert_eq!(job.text, "One\n\n\n\nTwo");
    }

    #[test]
    fn paragraphs_of_an_announcement_stand_as_on_steams_page() {
        let d = parse(r#"[p]Changed:[/p][p][/p][p][b]General[/b][/p][list][*][p]One[/p][/*][*][p]Two[/p][/*][/list][p][/p][p]End[/p][img src="https://i/2.png"][/img]"#);
        assert_eq!(text(&d), format!("Changed:\n{GAP}\nGeneral\n{GAP}•  One\n{HALF}•  Two\n{HALF}{GAP}\nEnd | [img https://i/2.png]"));
        let Block::Para(spans) = &d.blocks[0] else { panic!() };
        let steam = Theme { widget_style: ui::WidgetStyle::Steam, ..Theme::nevko() };
        let tall = |theme: &Theme| {
            let (job, ..) = job(None, theme, spans, (14.0, 21.0, 14.0), Color32::WHITE, 600.0, false);
            (job.text.lines().count(), job.sections.iter().filter_map(|s| s.format.line_height).filter(|h| [7.0, 14.0].contains(h)).sum::<f32>())
        };
        // Seven lines of 21 and gaps of 14, 14, 7, 7 and 14, as measured there.
        assert_eq!(tall(&steam), (12, 56.0));
        assert_eq!(tall(&Theme::nevko()).0, 10, "the other themes have no half lines");
    }

    #[test]
    fn on_steams_pages_titles_have_room_and_lists_stand_in() {
        let d = parse("[h1]Install[/h1]\nPut it in.\n[list][*]one[*]two[/list]");
        let Block::Para(spans) = &d.blocks[0] else { panic!() };
        let steam = Theme { widget_style: ui::WidgetStyle::Steam, ..Theme::nevko() };
        let (job, ..) = job(None, &steam, spans, of(14.0), Color32::WHITE, 300.0, false);
        assert_eq!(job.sections.iter().filter(|s| s.leading_space > 0.0).count(), 2);
        assert!(job.sections.iter().any(|s| s.format.line_height == Some(6.0)), "room under the title");
    }

    #[test]
    fn links_side_by_side_keep_their_own_text() {
        let d = parse("Get [url=https://a.example]First[/url][url=https://b.example]Second[/url] now");
        let Block::Para(spans) = &d.blocks[0] else { panic!() };
        for theme in [Theme::nevko(), Theme { widget_style: ui::WidgetStyle::Steam, ..Theme::nevko() }] {
            let (job, links, _) = job(None, &theme, spans, of(14.0), Color32::WHITE, 300.0, false);
            let texts: Vec<_> = links.iter().map(|(r, l)| (&job.text[r.clone()], d.links[*l].as_str())).collect();
            assert_eq!(texts, [("First", "https://a.example"), ("Second", "https://b.example")]);
        }
    }

    #[test]
    fn emoticons_stand_among_the_words() {
        let html = r#"Hi <img src="https://community.fastly.steamstatic.com/economy/emoticon/thehorse" alt=":thehorse:" class="emoticon"><img src="https://community.fastly.steamstatic.com/economy/emoticonlarge/luv?x=1"> <b>[b]</b> there"#;
        let d = parse(&format!("<p>{html}</p>"));
        assert_eq!(d.blocks.len(), 1, "no emoticon has a place of its own: {d:?}");
        assert!(text(&d).starts_with("Hi :thehorse::luv: "), "{}", text(&d));
        let d = parse("so [b][emoticon]steamhappy[/emoticon][/b] [emoticon]../x[/emoticon] 12:30:45");
        assert_eq!(text(&d), "so :steamhappy: ../x 12:30:45");
        let Block::Para(spans) = &d.blocks[0] else { panic!() };
        assert_eq!(spans.iter().filter(|s| s.style.emoticon).map(|s| (&s.text[..], s.style.bold)).collect::<Vec<_>>(), [(":steamhappy:", true)]);
    }

    #[test]
    fn the_picture_of_an_emoticon_takes_the_place_of_its_name() {
        let ctx = egui::Context::default();
        egui_extras::install_image_loaders(&ctx);
        let mut png = std::io::Cursor::new(Vec::new());
        image::RgbaImage::from_pixel(18, 18, image::Rgba([10, 200, 120, 255])).write_to(&mut png, image::ImageFormat::Png).unwrap();
        ctx.include_bytes(model::chat::emoticon_urls("thehorse", false).remove(0), png.into_inner());
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            for (raw, seen, count) in [("a [emoticon]thehorse[/emoticon] b", "a \u{2003} b", 1), ("a [emoticon]unknown[/emoticon] b", "a :unknown: b", 0)] {
                let d = parse(raw);
                let Block::Para(spans) = &d.blocks[0] else { panic!() };
                let (job, _, pictures) = job(Some(ui), &Theme::nevko(), spans, of(14.0), Color32::WHITE, 300.0, false);
                assert_eq!((&job.text[..], pictures.len()), (seen, count));
                assert!(pictures.iter().all(|p| (p.at, p.size) == (2, 18.0)));
            }
        });
        out.textures_delta.clear();
    }

    #[test]
    fn code_and_entities() {
        let d = parse("[code]let x = 1;\nlet y = &amp;x;[/code]Tom&#39;s");
        assert_eq!(text(&d), "[code let x = 1;\nlet y = &x;] | Tom's");
    }

    #[test]
    fn rejects_unsafe_image_and_video_tags() {
        let d = parse("[img]file://attacker/share/a.png[/img][img]http:file://attacker/share/a.png[/img][previewyoutube=abc&list=evil][/previewyoutube][url=image:file://attacker/share/a.png]click[/url]");
        assert_eq!(text(&d), "click");
        assert_eq!(d.links, vec!["image:file://attacker/share/a.png".to_string()]);

        let html_doc = parse(r#"<img src="file://attacker/share/a.png"><img src="https://ok.example/a.png"><div class="YouTubeVideo" data-youtube="bad&list=evil"></div>"#);
        assert_eq!(text(&html_doc), "[img https://ok.example/a.png]");
    }
}
