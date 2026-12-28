//! Shared chat message rendering: selectable text with emoticons and clickable
//! URLs, the boxes of Steam's commands, copy / link context actions, inline
//! Steam/YouTube media previews, click-to-load external images, and an in-app
//! image lightbox.

use super::chat_cards;
use super::emoticons::{self, Kind};
use crate::links;
use crate::sized_images;
use crate::steam::effects;
use client::State;
use egui::cache::{ComputerMut, FrameCache};
use egui::text::{LayoutJob, TextFormat};
use egui::{Align, Align2, Color32, CornerRadius, Key, Layout, Margin, Pos2, Rect, Response, Role, Sense, Shape, Stroke, Ui, WidgetInfo, pos2, vec2};
use i18n::t;
use model::chat::{Card, Part};
use model::{ChatMedia, ChatMediaKind, SteamId};
use std::collections::HashSet;
use std::sync::Arc;
use ui::steam_style as s;
use ui::{Theme, icons, widgets as w};

const IMAGE_PREVIEW_FPS: f32 = 24.0;

#[derive(Clone, Debug, PartialEq, Eq)]
struct ChatLightbox {
    url: String,
    label: Option<String>,
}

fn lightbox_id() -> egui::Id {
    egui::Id::unique("aurora_chat_image_lightbox")
}

fn revealed_id() -> egui::Id {
    egui::Id::unique("aurora_chat_revealed_images")
}

fn short_url_label(url: &str) -> String {
    let trimmed = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"))
        .unwrap_or(url);
    let mut chars = trimmed.chars();
    let head: String = chars.by_ref().take(36).collect();
    if chars.next().is_some() {
        format!("{head}…")
    } else {
        head
    }
}

/// Text placed on the clipboard when copying a chat message.
pub fn copy_text(text: &str, media: &[ChatMedia]) -> String {
    if !text.trim().is_empty() {
        text.to_string()
    } else {
        media
            .iter()
            .map(|m| m.url.as_str())
            .collect::<Vec<_>>()
            .join("\n")
    }
}

/// What "Copy" takes of a message: its words, or else what its box shows. Empty
/// when there is nothing to copy. `who` wrote it.
pub fn copied(parts: &[Part], text: &str, media: &[ChatMedia], who: &str) -> String {
    let words = copy_text(text, media);
    if !words.is_empty() {
        return words;
    }
    let shown = |part: &Part| match part {
        Part::Random { min, max, result } => format!("/random {min}-{max}: {result}"),
        Part::Flip(heads) => format!("/flip: {}", side(*heads)),
        Part::Effect(name) => effects::told(name, who).unwrap_or_default(),
        part => model::chat::plain(std::slice::from_ref(part)),
    };
    parts.iter().map(shown).collect()
}

/// The side of a coin.
fn side(heads: bool) -> &'static str {
    if heads { t!("Heads") } else { t!("Tails") }
}

/// The sentence that stands for a sticker or a room effect, which names who sent it.
fn sentence(part: &Part, who: &str) -> Option<String> {
    match part {
        Part::Sticker(_) => Some(t!("{name} sent a sticker", name = who)),
        Part::Effect(name) => Some(effects::told(name, who).unwrap_or_default()),
        _ => None,
    }
}

/// [`toast_preview`] where the name does not stand over it, as in the notice of a
/// group: it comes in front, unless it is in the sentence already.
pub fn group_preview(raw: &str, text: &str, media: &[ChatMedia], who: &str) -> String {
    let preview = toast_preview(raw, text, media, who);
    if model::chat::rich(raw).iter().any(|part| sentence(part, who).as_ref() == Some(&preview)) { preview } else { format!("{who}: {preview}") }
}

/// Compact preview string for toast notifications or friend sidebar summaries.
/// A spoiler stays hidden in it, as in Steam. `who` wrote the message.
pub fn toast_preview(raw: &str, text: &str, media: &[ChatMedia], who: &str) -> String {
    for part in model::chat::rich(raw).iter().rev() {
        if let Part::Spoiler(_) = part {
            return t!("<spoiler>").to_string();
        }
        if let Some(sentence) = sentence(part, who) {
            return sentence;
        }
    }
    if !text.trim().is_empty() {
        return text.to_string();
    }
    match media.first() {
        Some(m) => match m.kind {
            ChatMediaKind::Image => t!("[Image]").to_string(),
            ChatMediaKind::Video => t!("[Video]").to_string(),
            ChatMediaKind::Link => m.label.clone().unwrap_or_else(|| m.url.clone()),
        },
        None => String::new(),
    }
}

/// Collect up to 4 unique validated `http(s)://` URLs referenced by a message.
pub fn collect_urls(text: &str, media: &[ChatMedia]) -> Vec<String> {
    let mut urls = Vec::new();
    for (_, u) in model::chat::find_http_urls(text) {
        if links::validate_http_url(&u).is_some() && !urls.contains(&u) {
            urls.push(u);
            if urls.len() >= 4 {
                return urls;
            }
        }
    }
    for m in media {
        if links::validate_http_url(&m.url).is_some() && !urls.contains(&m.url) {
            urls.push(m.url.clone());
            if urls.len() >= 4 {
                return urls;
            }
        }
    }
    urls
}

fn open_lightbox(ctx: &egui::Context, url: String, label: Option<String>) {
    ctx.data_mut(|d| d.insert_temp(lightbox_id(), Some(ChatLightbox { url, label })));
}

/// Follows a link of a message. What Aurora has a page for goes to egui, from
/// where the windows and the overlay take it, see [`links::follow`]. Any other
/// site opens in the browser, in the Steam interface behind Steam's page that
/// says one is leaving Steam and stops at addresses it knows to be harmful.
pub(super) fn open_link(ctx: &egui::Context, t: &Theme, url: &str) {
    if links::is_aurora_link(url) {
        ctx.open_url(egui::OpenUrl::new_tab(url));
    } else if ui::steam(t) && !host(url).is_some_and(|h| STEAM_SITES.contains(&h.as_str())) {
        links::open_in_browser(&links::with_query("https://steamcommunity.com/linkfilter/", &[("u", url)]));
    } else {
        links::open_http(url);
    }
}

/// The sites that Steam's client opens without asking.
const STEAM_SITES: [&str; 6] = ["steamcommunity.com", "store.steampowered.com", "help.steampowered.com", "support.steampowered.com", "partner.steamgames.com", "dota2.com"];

/// The site of an address, without "www.". Letters of other alphabets are
/// written in ASCII, as "xn--…".
pub(super) fn host(url: &str) -> Option<String> {
    let host = links::validate_http_url(url)?.host_str()?.to_ascii_lowercase();
    Some(host.strip_prefix("www.").map(str::to_owned).unwrap_or(host))
}

/// The sites that a word names, such as "steamcommunity.com" in
/// "https://steamcommunity.com/id/x" or in "*steamcommunity.com!". What comes after
/// a site and a slash is the path on it.
fn named_hosts(word: &str) -> Vec<String> {
    let word: String = word
        .to_lowercase()
        .chars()
        // Signs that are not seen, and others that look like a dot.
        .filter(|c| !c.is_control() && !matches!(c, '\u{ad}' | '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{2069}' | '\u{feff}'))
        .map(|c| if matches!(c, '\u{2024}' | '\u{3002}' | '\u{ff0e}' | '\u{ff61}') { '.' } else { c })
        .collect();
    let mut hosts = Vec::new();
    // The name of a site has letters, digits, hyphens and dots. Any other sign ends it.
    for piece in word.split_inclusive(|c: char| !(c.is_alphanumeric() || matches!(c, '-' | '.'))) {
        let site = site(piece.trim_end_matches(|c: char| !(c.is_alphanumeric() || matches!(c, '-' | '.'))));
        let found = site.is_some();
        hosts.extend(site);
        if found && piece.ends_with(['/', '\\', '?', '#', ':']) {
            break;
        }
    }
    hosts
}

/// `name` as [`host`] writes it, if it ends like a site: "steamcommunity.com" also
/// for "steamcommunity.com-login".
fn site(name: &str) -> Option<String> {
    let name = name.trim_matches(['.', '-']);
    let name = name.strip_prefix("www.").unwrap_or(name);
    let (_, end) = name.rsplit_once('.')?;
    let letters = if end.starts_with("xn--") { end.len() } else { end.find(|c: char| !c.is_alphabetic()).unwrap_or(end.len()) };
    let name = &name[..name.len() - end.len() + letters];
    (end[..letters].chars().count() >= 2 && name.split('.').all(|part| !part.is_empty())).then(|| name.to_owned())
}

/// The site that a link leads to, where its label names another one.
fn real_host(label: &str, url: &str) -> Option<String> {
    let host = host(url)?;
    let words = label.split(|c: char| c.is_whitespace() || "()[]<>,;\"'".contains(c));
    let other = words.flat_map(named_hosts).any(|named| host != named && !host.ends_with(&format!(".{named}")));
    other.then_some(host)
}

fn media_context_menu(resp: egui::Response, url: &str) {
    let url_owned = url.to_string();
    resp.context_menu(move |ui| {
        if ui.button(format!("{}  {}", icons::LINK, t!("Copy link"))).clicked() {
            ui.ctx().copy_text(url_owned.clone());
            ui.close();
        }
        if ui.button(format!("{}  {}", icons::EXTERNAL, t!("Open in browser"))).clicked() {
            links::open_in_browser(&url_owned);
            ui.close();
        }
    });
}

/// Draws a message with ids that are its own. egui counts the others, so a
/// message that comes in above would hand an open menu over to the one below.
/// `id` is made of the chat, the time and the ordinal.
pub fn with_ids<R>(ui: &mut Ui, id: egui::Id, add: impl FnOnce(&mut Ui) -> R) -> R {
    ui.scope_builder(egui::UiBuilder::new().scope_id(id), add).inner
}

/// The parts of a message for drawing. A message that Steam gave without markup
/// has its plain text.
pub fn parts(raw: &str, text: &str) -> Vec<Part> {
    let mut parts = model::chat::rich(raw);
    // An effect that is not known has nothing to show.
    if effect_of(&parts).is_some_and(|name| effects::told(name, "").is_none()) {
        parts.clear();
    }
    // Steam's servers put a card in the place of such an address.
    if let [Part::Text(said) | Part::Link { url: said, .. }] = &parts[..]
        && let Some(card) = Card::store(said.trim()).filter(|_| !said.trim().contains(char::is_whitespace))
    {
        return vec![Part::Card(Box::new(card))];
    }
    if parts.is_empty() && !text.is_empty() { vec![Part::Text(text.to_owned())] } else { parts }
}

/// [`parts`], kept from one frame to the next: a chat asks for those of all its
/// messages in each.
pub fn kept_parts(ctx: &egui::Context, raw: &str, text: &str) -> Arc<[Part]> {
    #[derive(Default)]
    struct Apart;
    impl ComputerMut<(&str, &str), Arc<[Part]>> for Apart {
        fn compute(&mut self, (raw, text): (&str, &str)) -> Arc<[Part]> {
            parts(raw, text).into()
        }
    }
    ctx.memory_mut(|m| m.caches.cache::<FrameCache<Arc<[Part]>, Apart>>().get((raw, text)).clone())
}

/// An address in a text: where it stands, and the site behind it if the text names
/// another one.
struct Address {
    place: std::ops::Range<usize>,
    url: String,
    real: Option<String>,
}

/// The addresses in `text`, or `url` if that is given and `text` is its label. They
/// are kept like the parts.
fn addresses(ctx: &egui::Context, text: &str, url: Option<&str>) -> Arc<[Address]> {
    #[derive(Default)]
    struct Find;
    impl ComputerMut<(&str, Option<&str>), Arc<[Address]>> for Find {
        fn compute(&mut self, (text, url): (&str, Option<&str>)) -> Arc<[Address]> {
            let found = url.map_or_else(|| model::chat::find_http_urls(text), |url| vec![(0..text.len(), url.to_owned())]);
            let valid = found.into_iter().filter(|(_, url)| links::validate_http_url(url).is_some());
            valid.map(|(place, url)| Address { real: real_host(&text[place.clone()], &url), place, url }).collect()
        }
    }
    ctx.memory_mut(|m| m.caches.cache::<FrameCache<Arc<[Address]>, Find>>().get((text, url)).clone())
}

/// The store pages among the words of a message, which get their cards under it.
fn store_links(ctx: &egui::Context, parts: &[Part]) -> Vec<Card> {
    let mut found: Vec<Card> = Vec::new();
    for part in parts {
        let addresses = match part {
            Part::Text(text) => addresses(ctx, text, None),
            Part::Link { url, text } => addresses(ctx, text, Some(url)),
            _ => continue,
        };
        for card in addresses.iter().filter_map(|address| Card::store(&address.url)) {
            if !found.iter().any(|c| c.of == card.of) {
                found.push(card);
            }
        }
    }
    found.truncate(chat_cards::MOST);
    found
}

/// The room effect that a message is.
fn effect_of(parts: &[Part]) -> Option<&str> {
    if let [Part::Effect(name)] = parts { Some(name) } else { None }
}

/// Whether `parts` are nothing but emoticons, at most six as in Steam. They are
/// drawn large.
fn only_emoticons(parts: &[Part]) -> bool {
    let emoticons = parts.iter().filter(|p| matches!(p, Part::Emoticon(_))).count();
    let others = parts.iter().filter(|p| !matches!(p, Part::Emoticon(_)) && !matches!(p, Part::Text(s) if s.trim().is_empty())).count();
    (1..=6).contains(&emoticons) && others == 0
}

/// Whether `parts` are nothing but emoji, at most 21 units of UTF-16 as in
/// Steam, which also takes no space between them. They are drawn large.
fn only_emoji(parts: &[Part]) -> bool {
    let [Part::Text(text)] = parts else { return false };
    let mut rest = text.trim_matches('\n');
    if rest.is_empty() || rest.encode_utf16().count() > 21 {
        return false;
    }
    while let Some((len, _)) = ui::steam_text::emoji_at(rest) {
        rest = rest[len..].trim_start_matches('\n');
    }
    rest.is_empty()
}

/// How the words of a message look.
#[derive(Clone, Copy)]
struct Words {
    /// Who wrote them.
    from: SteamId,
    color: Color32,
    italics: bool,
    /// Emoticons that stand alone.
    large: bool,
    /// Emoji that stand alone.
    emoji: bool,
    /// The words under a spoiler are laid out but not painted.
    hidden: bool,
}

/// The line about a room effect, for the themes other than Steam's. A click lets
/// it fly again.
fn effect_line(ui: &mut Ui, t: &Theme, told: &str, name: &str) -> Response {
    let resp = ui.horizontal(|ui| {
        let (rect, icon) = ui.allocate_exact_size(vec2(24.0, 24.0), Sense::click());
        effects::icon(ui, rect, name);
        icon.union(ui.add(egui::Label::new(w::text(told, 14.0, t.text_dim)).sense(Sense::click())))
    });
    let resp = resp.inner.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(t!("Replay effect"));
    if resp.clicked() {
        effects::again(ui, name);
    }
    resp
}

/// [`render_message`] for the themes other than Steam's, which have a place of
/// their own for effects.
pub fn render_said(ui: &mut Ui, t: &Theme, state: &State, parts: &[Part], from: SteamId) -> Option<Response> {
    match effect_of(parts).and_then(|name| Some((name, effects::told(name, &state.persona(from).display_name())?))) {
        Some((name, told)) => Some(effect_line(ui, t, &told, name)),
        None => render_message(ui, t, state, parts, from, t.text),
    }
}

/// Draws what a message says: text that can be selected, emoticons, links, and
/// the boxes of spoilers, code, quotes and the like. `None` if it says nothing.
/// The response is that of all its parts, for a menu.
pub fn render_message(ui: &mut Ui, t: &Theme, state: &State, parts: &[Part], from: SteamId, color: Color32) -> Option<Response> {
    let words = Words { from, color, italics: false, large: only_emoticons(parts), emoji: only_emoji(parts), hidden: false };
    let mut said = blocks(ui, t, state, parts, words);
    for card in store_links(ui.ctx(), parts) {
        if let Some(card) = chat_cards::draw(ui, t, state, from, &card) {
            said = Some(said.map_or(card.clone(), |said| said.union(card)));
        }
    }
    said
}

/// Words, emoticons and links run on like text; the other parts have a place of
/// their own.
fn blocks(ui: &mut Ui, t: &Theme, state: &State, parts: &[Part], words: Words) -> Option<Response> {
    let mut all: Option<Response> = None;
    let mut add = |resp: Option<Response>| {
        if let Some(resp) = resp {
            all = Some(all.take().map_or(resp.clone(), |all| all.union(resp)));
        }
    };
    let runs_on = |p: &Part| matches!(p, Part::Text(_) | Part::Emoticon(_) | Part::Link { .. } | Part::Mention { .. } | Part::Removed(_));
    for run in parts.chunk_by(|a, b| runs_on(a) && runs_on(b)) {
        if runs_on(&run[0]) {
            add(line(ui, t, state, run, words));
        } else {
            add(block(ui, t, state, &run[0], words));
        }
    }
    all
}

/// What stands in a line besides plain text.
enum Inline {
    Link(String),
    /// An address that Steam's filter took out.
    Removed,
    Emoticon(String),
    /// Where the picture of an emoji is. egui draws no font with colors.
    Emoji(String),
}

/// Whether an emoji can begin with `c`: a quick look that spares long texts in
/// other alphabets a closer one at each letter.
fn may_begin_emoji(c: char) -> bool {
    matches!(c, '0'..='9' | '#' | '*' | '\u{a9}' | '\u{ae}' | '\u{203c}'..='\u{3299}' | '\u{1f000}'..)
}

/// Text cut at its emoji, each of which comes with the name of its picture.
pub(super) fn cut_at_emoji(text: &str) -> Vec<(&str, Option<String>)> {
    // Every emoji has at least one letter that is not of ASCII.
    if text.is_ascii() {
        return if text.is_empty() { Vec::new() } else { vec![(text, None)] };
    }
    let mut out = Vec::new();
    let (mut begin, mut at) = (0, 0);
    while let Some(c) = text[at..].chars().next() {
        let Some((len, file)) = may_begin_emoji(c).then(|| ui::steam_text::emoji_at(&text[at..])).flatten() else {
            at += c.len_utf8();
            continue;
        };
        out.push((&text[begin..at], None));
        out.push((&text[at..at + len], Some(file)));
        at += len;
        begin = at;
    }
    out.push((&text[begin..], None));
    out.retain(|(text, _)| !text.is_empty());
    out
}

/// Words with the emoticons, emoji and links among them, in one selectable text.
///
/// shortcut: an emoticon or emoji is a wide space with the picture over it, so
/// words that are selected with the pointer are copied without it. "Copy" in
/// the menu has it. When egui can put pictures into text, use that.
fn line(ui: &mut Ui, t: &Theme, state: &State, parts: &[Part], words: Words) -> Option<Response> {
    let font = w::font(if words.emoji { 28.0 } else { 14.0 });
    let size = if words.large { 32.0 } else { 20.0 };
    let high = if words.large || words.emoji { 32.0 } else { ui.fonts_mut(|f| f.row_height(&font)) };
    let color = if words.hidden { Color32::TRANSPARENT } else { words.color };
    let plain = TextFormat { font_id: font, color, italics: words.italics, line_height: Some(high), ..Default::default() };
    let accent = if words.hidden { Color32::TRANSPARENT } else { t.accent };
    let linked = TextFormat { color: accent, underline: Stroke::new(1.0, accent), ..plain.clone() };
    let aside = TextFormat { color: color.gamma_multiply(0.6), ..plain.clone() };
    // An emoji is as large as the letters of its font.
    let emoji_size = if words.emoji { 32.0 } else { 17.0 };
    let [slot, emoji_slot] = [size, emoji_size].map(|size| TextFormat { font_id: slot_font(ui, size), ..plain.clone() });
    let wide = WIDE_SPACE.to_string();

    let mut job = LayoutJob::default();
    job.wrap.max_width = ui.available_width().max(1.0);
    let mut spans: Vec<(std::ops::Range<usize>, Inline)> = Vec::new();
    let mut put = |job: &mut LayoutJob, text: &str, format: &TextFormat, what: Option<Inline>| {
        let start = job.text.len();
        job.append(text, 0.0, format.clone());
        spans.extend(what.map(|what| (start..job.text.len(), what)));
    };
    let put_words = |job: &mut LayoutJob, put: &mut dyn FnMut(&mut LayoutJob, &str, &TextFormat, Option<Inline>), text: &str| {
        for (text, emoji) in cut_at_emoji(text) {
            match emoji.and_then(|file| ui::emoji::address(ui.ctx(), &file)).filter(|url| w::image_state(ui, url) != w::ImageState::Missing) {
                Some(url) => put(job, &wide, &emoji_slot, Some(Inline::Emoji(url))),
                None => put(job, text, &plain, None),
            }
        }
    };
    for (n, part) in parts.iter().enumerate() {
        match part {
            Part::Text(text) => {
                // The line breaks next to a box are its edges.
                let text = if n == 0 { text.trim_start_matches('\n') } else { text };
                let text = if n + 1 == parts.len() { text.trim_end_matches('\n') } else { text };
                let mut cursor = 0;
                for Address { place, url, real } in addresses(ui.ctx(), text, None).iter() {
                    put_words(&mut job, &mut put, &text[cursor..place.start]);
                    put(&mut job, &text[place.clone()], &linked, Some(Inline::Link(url.clone())));
                    if let Some(real) = real {
                        put(&mut job, &format!(" ({real})"), &aside, None);
                    }
                    cursor = place.end;
                }
                put_words(&mut job, &mut put, &text[cursor..]);
            }
            Part::Link { url, text } => match &addresses(ui.ctx(), text, Some(url))[..] {
                [Address { real, .. }] => {
                    put(&mut job, text, &linked, Some(Inline::Link(url.clone())));
                    if let Some(real) = real {
                        put(&mut job, &format!(" ({real})"), &aside, None);
                    }
                }
                _ => put(&mut job, text, &plain, None),
            },
            Part::Mention { text, .. } => {
                let (color, background) = if ui::steam(t) { (s::hex(0x8d8d8d), s::hex(0x313236)) } else { (t.accent, Color32::TRANSPARENT) };
                put(&mut job, text, &if words.hidden { plain.clone() } else { TextFormat { color, background, ..plain.clone() } }, None);
            }
            Part::Removed(address) => {
                let red = |color, font_id| if words.hidden { plain.clone() } else { TextFormat { color, font_id, background: Color32::BLACK, ..plain.clone() } };
                let size = plain.font_id.size;
                put(&mut job, &format!(" {} ", t!("WARNING: Suspicious URL:").to_uppercase()), &red(s::hex(0xc91616), w::font(size)), Some(Inline::Removed));
                put(&mut job, &format!("{address} "), &red(Color32::RED, w::font_bold(size)), Some(Inline::Removed));
            }
            Part::Emoticon(name) => {
                // A picture that cannot be had is read by its name.
                let found = emoticons::texture(ui.ctx(), Kind::Emoticon, name, vec2(size, size), words.large, false);
                if found == (None, false) {
                    put(&mut job, &Kind::Emoticon.label(name), &plain, None);
                } else {
                    put(&mut job, &wide, &slot, Some(Inline::Emoticon(name.clone())));
                }
            }
            _ => {}
        }
    }
    if job.text.trim_matches('\n').is_empty() {
        return None;
    }

    let (at, galley, resp) = egui::Label::new(job).wrap().selectable(true).layout_in_ui(ui);
    resp.widget_info(|| WidgetInfo::labeled(Role::Label, ui.is_enabled(), model::chat::plain(parts)));
    if words.hidden || !ui.is_rect_visible(resp.rect) {
        return Some(resp);
    }
    egui::text_selection::LabelSelectionState::label_text_selection(ui, &resp, at, galley.clone(), words.color, Stroke::NONE);
    let text = &galley.job.text;
    let under = resp.hover_pos().and_then(|pos| text.char_indices().nth(galley.cursor_from_pos(pos - at).index.0)).map(|(byte, _)| byte);
    let (mut link, mut removed) = (None, false);
    let slots = spans.iter().map(|(range, what)| (range.start, if let Inline::Emoji(_) = what { emoji_size } else { size }));
    let places = slots_at(&galley, at, slots);
    for (n, ((range, what), place)) in spans.iter().zip(places).enumerate() {
        match what {
            Inline::Link(url) => link = link.or(under.filter(|byte| range.contains(byte)).map(|_| url)),
            Inline::Removed => removed |= under.is_some_and(|byte| range.contains(&byte)),
            Inline::Emoji(url) => _ = w::paint_contain(ui, place, url, Align2::CENTER_CENTER),
            Inline::Emoticon(name) => {
                emoticons::cell(ui, place, Kind::Emoticon, name, words.large, words.color);
                emoticons::card(ui.interact(place, resp.id.with(("emoticon", n)), Sense::hover()), state, Kind::Emoticon, name);
            }
        }
    }
    if removed {
        return Some(resp.on_hover_text(t!("Steam's filters have taken out the link that was here, usually as a protection against phishing and malware.")));
    }
    let Some(url) = link else { return Some(resp) };
    let no_drag = ui.input(|i| match (i.pointer.press_origin(), i.pointer.interact_pos()) {
        (Some(a), Some(b)) => a.distance(b) <= 4.0,
        _ => true,
    });
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(url);
    if no_drag && resp.clicked() && let Some(url) = links::validate_http_url(url) {
        open_link(ui.ctx(), t, url.as_str());
    }
    Some(resp)
}

/// As wide as the letters are high, in most fonts. It keeps the place of a picture.
pub(super) const WIDE_SPACE: char = '\u{2003}';

/// The font in which [`WIDE_SPACE`] is `size` wide.
pub(super) fn slot_font(ui: &Ui, size: f32) -> egui::FontId {
    ui.fonts_mut(|f| w::font(size * size / f.glyph_width(&w::font(size), WIDE_SPACE).max(1.0)))
}

/// The places of the pictures in a text that was painted at `at`. `slots`: the byte
/// where the space of each begins, in their order, and its size.
pub(super) fn slots_at(galley: &egui::Galley, at: Pos2, slots: impl Iterator<Item = (usize, f32)>) -> Vec<Rect> {
    let (mut byte, mut letters) = (0, 0);
    let place = |(start, size): (usize, f32)| {
        letters += galley.job.text[byte..start].chars().count();
        byte = start;
        let mut cursor = egui::text::CCursor::new(letters);
        cursor.prefer_next_row = true;
        let place = galley.pos_from_cursor(cursor).translate(at.to_vec2());
        Rect::from_center_size(pos2(place.left() + size / 2.0, place.center().y), vec2(size, size))
    };
    slots.map(place).collect()
}

/// Puts `ground` behind what `add` draws, with `pad` around it.
fn boxed(ui: &mut Ui, pad: i8, ground: impl FnOnce(Rect) -> Vec<Shape>, add: impl FnOnce(&mut Ui) -> Option<Response>) -> Option<Response> {
    let below = ui.painter().add(Shape::Noop);
    let inside = egui::Frame::new().inner_margin(pad).show(ui, add);
    ui.painter().set(below, Shape::Vec(ground(inside.response.rect)));
    Some(inside.inner.map_or(inside.response.clone(), |resp| inside.response.union(resp)))
}

/// A part with a place of its own.
fn block(ui: &mut Ui, t: &Theme, state: &State, part: &Part, words: Words) -> Option<Response> {
    let steam = ui::steam(t);
    let edge = |rect: Rect, color| Shape::rect_filled(rect.with_max_x(rect.left() + 1.0), CornerRadius::ZERO, color);
    let own = |rect: Rect| vec![Shape::rect_filled(rect, t.corner_small(), t.surface), Shape::rect_stroke(rect, t.corner_small(), Stroke::new(1.0, t.border), egui::StrokeKind::Inside)];
    match part {
        Part::Spoiler(inside) => {
            // Steam blurs the words until the pointer is over them. Here they are
            // not painted, and a haze stands in their place.
            let id = ui.next_auto_id().with("spoiler");
            let open = ui.ctx().read_response(id).is_some_and(|r| r.contains_pointer());
            let ground = |rect: Rect| {
                let mut shapes = vec![Shape::rect_filled(rect, 3, Color32::from_black_alpha(51)), Shape::rect_stroke(rect, 3, Stroke::new(1.0, Color32::BLACK), egui::StrokeKind::Inside)];
                if !open {
                    shapes.push(Shape::rect_filled(rect.shrink(6.0), 6, words.color.gamma_multiply(0.18)));
                }
                shapes
            };
            let resp = boxed(ui, 6, ground, |ui| blocks(ui, t, state, inside, Words { hidden: words.hidden || !open, large: false, ..words }))?;
            ui.interact(resp.rect, id, Sense::hover());
            Some(resp)
        }
        Part::Quote(inside) => {
            ui.add_space(4.0);
            let ground = |rect: Rect| {
                if !steam {
                    return vec![Shape::rect_filled(rect, t.corner_small(), t.surface), edge(rect, t.accent)];
                }
                // 80 % at the top, half in the middle, 20 % at the foot.
                let fades = |p: Pos2| {
                    let k = (p.y - rect.top()) / rect.height().max(1.0);
                    s::hex(0x404853).gamma_multiply(if k < 0.4 { 0.8 - 0.75 * k } else { 0.5 - 0.5 * (k - 0.4) })
                };
                vec![Shape::mesh(s::shaded(rect, 1, 10, 0.0, fades)), edge(rect, s::hex(0x737a86))]
            };
            let color = if words.hidden || !steam { words.color } else { s::hex(0xbcc3cf) };
            let resp = boxed(ui, 14, ground, |ui| blocks(ui, t, state, inside, Words { color, italics: true, large: false, ..words }));
            ui.add_space(4.0);
            resp
        }
        Part::Code(text) | Part::Pre(text) => {
            let ground = |rect: Rect| {
                if !steam {
                    return own(rect);
                }
                let fades = |p: Pos2| {
                    let k = (p.x - rect.left()) / rect.width().max(1.0);
                    s::hex(0x070a0e).gamma_multiply(if k < 0.3 { 0.4 } else { (0.4 - 0.8 * (k - 0.3)).max(0.0) })
                };
                let color = if matches!(part, Part::Code(_)) { s::hex(0x008800) } else { s::hex(0x006688) };
                let mut shapes = vec![Shape::mesh(s::shaded(rect, 10, 1, 0.0, fades))];
                shapes.extend(Shape::dashed_line(&[rect.left_top(), rect.left_bottom()], Stroke::new(1.0, color), 3.0, 3.0));
                shapes
            };
            let color = if words.hidden { Color32::TRANSPARENT } else if steam { Color32::WHITE } else { t.text };
            let resp = boxed(ui, 14, ground, |ui| {
                ui.set_width(ui.available_width());
                Some(ui.add(egui::Label::new(egui::RichText::new(text).monospace().size(13.0).color(color)).wrap().selectable(!words.hidden)))
            });
            ui.add_space(if steam { 16.0 } else { 4.0 });
            resp
        }
        Part::Random { min, max, result } => {
            let wide = max.to_string().len();
            let digits = format!("{result:0>wide$}");
            let shown = digits.trim_start_matches('0').len().max(1);
            Some(result_row(ui, words, &format!("/random {min}-{max} : "), &result.to_string(), |ui, mut at| {
                for (n, digit) in digits.chars().enumerate() {
                    let place = Rect::from_center_size(at + vec2(7.0, 0.0), vec2(14.0, 18.0));
                    ui.painter().rect(place, 4, Color32::from_rgba_unmultiplied(0x53, 0x53, 0x53, 0x80), Stroke::new(1.0, s::hex(0x1c1c1d)), egui::StrokeKind::Inside);
                    // The zeros in front of the number are faint.
                    let color = Color32::WHITE.gamma_multiply(if n + shown < digits.len() { 0.3 } else { 1.0 });
                    ui.painter().text(place.center(), Align2::CENTER_CENTER, digit, w::font(14.0), color);
                    at.x += 14.0;
                }
                at.x
            }))
        }
        Part::Flip(heads) => {
            let side = side(*heads);
            Some(result_row(ui, words, "/flip:", side, |ui, at| {
                // A coin that lies there, with the edge under it.
                let coin = at + vec2(20.0, 0.0);
                ui.painter().add(egui::epaint::EllipseShape::filled(coin + vec2(0.0, 3.0), vec2(12.0, 6.0), s::hex(0x6b6b6b)));
                ui.painter().add(egui::epaint::EllipseShape::filled(coin, vec2(12.0, 6.0), s::hex(0xb3b3b3)));
                let words = ui.painter().text(coin + vec2(18.0, 0.0), Align2::LEFT_CENTER, side.to_uppercase(), w::font(14.0), if ui::steam(t) { Color32::WHITE } else { t.text });
                words.right()
            }))
        }
        Part::Sticker(_) if words.hidden => None,
        Part::Sticker(name) => Some(emoticons::sticker(ui, state, name)),
        Part::Card(card) => chat_cards::draw(ui, t, state, words.from, card).or_else(|| line(ui, t, state, &[Part::Link { url: card.url.clone(), text: card.url.clone() }], words)),
        // Who does it stands in front, which the chats draw.
        Part::Me(inside) => blocks(ui, t, state, inside, Words { italics: !steam, ..words }),
        Part::Effect(_) | Part::Text(_) | Part::Emoticon(_) | Part::Link { .. } | Part::Mention { .. } | Part::Removed(_) => None,
    }
}

/// A command with what Steam made of it, in one row. `add` draws the result from
/// the place it is given, and returns where it ends.
fn result_row(ui: &mut Ui, words: Words, command: &str, result: &str, add: impl FnOnce(&Ui, Pos2) -> f32) -> Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 20.0), Sense::click());
    resp.widget_info(|| WidgetInfo::labeled(Role::Label, ui.is_enabled(), format!("{command} {result}")));
    if !words.hidden {
        let command = ui.painter().text(rect.left_center(), Align2::LEFT_CENTER, command, w::font(14.0), words.color);
        add(ui, pos2(command.right(), rect.center().y));
    }
    resp
}

/// Add `Copy message`, `Copy link`, and `Open in browser` entries to a context menu.
/// `copy_val`: see [`copied`].
pub fn context_menu_items(ui: &mut Ui, copy_val: String, text: &str, media: &[ChatMedia]) {
    if !copy_val.is_empty()
        && ui
            .button(format!("{}  {}", icons::COPY, t!("Copy message")))
            .clicked()
    {
        ui.ctx().copy_text(copy_val);
        ui.close();
    }
    let urls = collect_urls(text, media);
    let many = urls.len() > 1;
    for url in urls {
        let suffix = if many {
            format!(" ({})", short_url_label(&url))
        } else {
            String::new()
        };
        if ui
            .button(format!("{}  {}{}", icons::LINK, t!("Copy link"), suffix))
            .clicked()
        {
            ui.ctx().copy_text(url.clone());
            ui.close();
        }
        if ui
            .button(format!("{}  {}{}", icons::EXTERNAL, t!("Open in browser"), suffix))
            .clicked()
        {
            links::open_in_browser(&url);
            ui.close();
        }
    }
}

/// Render inline media previews (trusted images, click-to-load external images,
/// and YouTube video cards) below message text.
pub fn render_media(ui: &mut Ui, t: &Theme, media: &[ChatMedia]) {
    if media.is_empty() {
        return;
    }
    let revealed = ui
        .ctx()
        .data(|d| d.get_temp::<HashSet<String>>(revealed_id()))
        .unwrap_or_default();
    let ppp = ui.ctx().pixels_per_point();

    for m in media {
        if links::validate_http_url(&m.url).is_none() {
            continue;
        }
        match m.kind {
            ChatMediaKind::Image => {
                ui.add_space(4.0);
                // What was asked of Giphy stands over what it found.
                if let Some(asked) = m.label.as_deref().filter(|label| label.starts_with("/giphy ")) {
                    ui.add(egui::Label::new(w::text(asked, 14.0, t.text)).wrap());
                }
                if m.trusted || revealed.contains(&m.url) {
                    let width = ui.available_width().clamp(1.0, 320.0);
                    let sized = sized_images::inline_url(&m.url, width, 240.0, ppp);
                    let r = w::picture_fit_width(ui, t, &sized, width, 240.0, IMAGE_PREVIEW_FPS);
                    let clicked = r
                        .clone()
                        .on_hover_cursor(egui::CursorIcon::ZoomIn)
                        .on_hover_text(&m.url)
                        .clicked();
                    if clicked {
                        open_lightbox(ui.ctx(), m.url.clone(), m.label.clone());
                    }
                    media_context_menu(r, &m.url);
                } else {
                    let host = model::chat::url_host(&m.url).unwrap_or("external");
                    egui::Frame::new()
                        .fill(t.surface)
                        .stroke(Stroke::new(1.0, t.border))
                        .corner_radius(t.corner_small())
                        .inner_margin(Margin::symmetric(10, 8))
                        .show(ui, |ui| {
                            ui.set_max_width(320.0);
                            ui.horizontal(|ui| {
                                ui.label(w::text(icons::IMAGE, 16.0, t.text_dim));
                                ui.vertical(|ui| {
                                    ui.spacing_mut().item_spacing.y = 2.0;
                                    ui.add(egui::Label::new(w::text_medium(host, 13.0, t.text)).truncate());
                                    ui.horizontal(|ui| {
                                        if w::button(ui, t, None, t!("Load image"), w::Kind::Secondary, w::Size::Sm).clicked() {
                                            ui.ctx().data_mut(|d| {
                                                let mut set = d.get_temp::<HashSet<String>>(revealed_id()).unwrap_or_default();
                                                set.insert(m.url.clone());
                                                d.insert_temp(revealed_id(), set);
                                            });
                                        }
                                        if w::button(ui, t, Some(icons::EXTERNAL), t!("Open in browser"), w::Kind::Ghost, w::Size::Sm).clicked() {
                                            links::open_in_browser(&m.url);
                                        }
                                    });
                                });
                            });
                        });
                }
            }
            ChatMediaKind::Video => {
                if let Some(id) = model::chat::youtube_id_from_url(&m.url) {
                    if links::valid_youtube_id(&id).is_some() {
                        ui.add_space(4.0);
                        let thumb = format!("https://i.ytimg.com/vi/{id}/hqdefault.jpg");
                        let wdt = ui.available_width().min(320.0);
                        let hgt = (wdt * 9.0 / 16.0).round();
                        let (rect, resp) = ui.allocate_exact_size(vec2(wdt, hgt), Sense::click());
                        w::image_or_skeleton(ui, t, rect, &thumb, t.corner_small());
                        let hover = resp.hovered();
                        ui.painter().circle_filled(
                            rect.center(),
                            22.0,
                            if hover { t.accent } else { Color32::from_black_alpha(180) },
                        );
                        ui.painter().text(
                            rect.center(),
                            Align2::CENTER_CENTER,
                            icons::PLAY,
                            w::font(18.0),
                            Color32::WHITE,
                        );
                        if resp
                            .clone()
                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                            .on_hover_text(&m.url)
                            .clicked()
                        {
                            links::open_youtube(&id);
                        }
                        media_context_menu(resp, &m.url);
                    }
                }
            }
            // The message has it among its words.
            ChatMediaKind::Link => {}
        }
    }
}

/// Render the active chat image lightbox, if one was opened in this viewport context.
pub fn show_lightbox(ctx: &egui::Context, t: &Theme) {
    let Some(lb) = ctx
        .data(|d| d.get_temp::<Option<ChatLightbox>>(lightbox_id()))
        .flatten()
    else {
        return;
    };
    if links::validate_http_url(&lb.url).is_none() || ctx.input(|i| i.key_pressed(Key::Escape)) {
        ctx.data_mut(|d| d.insert_temp(lightbox_id(), Option::<ChatLightbox>::None));
        return;
    }

    let screen = ctx.content_rect();
    let mut close = false;
    egui::Area::new(egui::Id::unique("aurora_chat_image_lightbox_area"))
        .order(egui::Order::Foreground)
        .fixed_pos(screen.min)
        .show(ctx, |ui| {
            let bg = ui.allocate_rect(screen, Sense::click());
            ui.painter()
                .rect_filled(screen, CornerRadius::ZERO, Color32::from_black_alpha(210));
            if bg.clicked() {
                close = true;
            }

            let card_w = (screen.width() - 64.0).clamp(280.0, 1100.0);
            let card_h = (screen.height() - 64.0).clamp(220.0, 860.0);
            let card_rect = Rect::from_center_size(screen.center(), vec2(card_w, card_h));
            let card_resp = ui
                .scope_builder(egui::UiBuilder::new().max_rect(card_rect), |ui| {
                    egui::Frame::new()
                        .fill(t.chrome)
                        .stroke(Stroke::new(1.0, t.border))
                        .corner_radius(t.corner())
                        .inner_margin(Margin::same(14))
                        .show(ui, |ui| {
                            ui.set_width(card_w - 28.0);
                            ui.horizontal(|ui| {
                                if let Some(label) = &lb.label {
                                    ui.add(egui::Label::new(w::text_semibold(label, 14.0, t.text)).truncate());
                                } else {
                                    ui.add(
                                        egui::Label::new(w::text_medium(short_url_label(&lb.url), 13.5, t.text_dim))
                                            .truncate(),
                                    );
                                }
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    if w::button(ui, t, Some(icons::X), t!("Close"), w::Kind::Secondary, w::Size::Sm).clicked() {
                                        close = true;
                                    }
                                    if w::button(ui, t, Some(icons::COPY), t!("Copy link"), w::Kind::Secondary, w::Size::Sm).clicked() {
                                        ui.ctx().copy_text(lb.url.clone());
                                    }
                                    if w::button(ui, t, Some(icons::EXTERNAL), t!("Open in browser"), w::Kind::Primary, w::Size::Sm).clicked() {
                                        links::open_in_browser(&lb.url);
                                    }
                                });
                            });
                            ui.add_space(10.0);
                            let avail = vec2(ui.available_width(), (card_h - 84.0).max(120.0));
                            let (img_rect, _) = ui.allocate_exact_size(avail, Sense::hover());
                            if !w::paint_contain_animated(ui, img_rect, &lb.url, Align2::CENTER_CENTER, IMAGE_PREVIEW_FPS) {
                                ui.put(
                                    Rect::from_center_size(img_rect.center(), vec2(32.0, 32.0)),
                                    egui::Spinner::new().size(28.0).color(t.accent),
                                );
                            }
                        });
                })
                .response;

            if card_resp.hovered() || card_resp.clicked() {
                close = false;
            }
        });

    if close {
        ctx.data_mut(|d| d.insert_temp(lightbox_id(), Option::<ChatLightbox>::None));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn copy_and_preview_fall_back_to_media() {
        let img = ChatMedia {
            kind: ChatMediaKind::Image,
            url: "https://images.steamusercontent.com/ugc/1/shot.png".into(),
            label: None,
            trusted: true,
        };
        assert_eq!(copy_text("hello", std::slice::from_ref(&img)), "hello");
        assert_eq!(
            copy_text("", std::slice::from_ref(&img)),
            "https://images.steamusercontent.com/ugc/1/shot.png"
        );
        assert_eq!(toast_preview("", "", &[img], "Wren"), "[Image]");
        for (raw, seen) in [
            ("hi [emoticon]steamhappy[/emoticon]", "hi :steamhappy:"),
            ("he [spoiler]dies[/spoiler]", "<spoiler>"),
            (r#"[sticker type="Dog"][/sticker]"#, "Wren sent a sticker"),
            (r#"[roomeffect type="snow"][/roomeffect]"#, "Wren made it snow!"),
            // The end of the tag is not the first bracket in its values.
            (r#"[og url="https://x.y/z\[1\]" title="\[PC\] Sale" desc="C:\\Games" img=""][/og]"#, "https://x.y/z[1]"),
            (r#"[publishedfile url="https://x.y/z" title="\[PC\] Map"][/publishedfile]"#, "https://x.y/z"),
        ] {
            assert_eq!(toast_preview(raw, &model::chat::parse(raw).0, &[], "Wren"), seen);
            // The name stands in the notice of a group once.
            let named = if seen.starts_with("Wren") { seen.to_owned() } else { format!("Wren: {seen}") };
            assert_eq!(group_preview(raw, &model::chat::parse(raw).0, &[], "Wren"), named);
        }
    }

    #[test]
    fn a_box_is_copied_as_what_it_shows() {
        for (raw, seen) in [
            ("hi [emoticon]steamhappy[/emoticon]", "hi :steamhappy:"),
            (r#"[random min="1" max="100" result="39"][/random]"#, "/random 1-100: 39"),
            (r#"[flip result="heads"][/flip]"#, "/flip: Heads"),
            (r#"[roomeffect type="snow"][/roomeffect]"#, "Wren made it snow!"),
            (r#"[roomeffect type="later"][/roomeffect]"#, ""),
        ] {
            let text = model::chat::parse(raw).0;
            assert_eq!(copied(&parts(raw, &text), &text, &[], "Wren"), seen, "{raw}");
        }
    }

    #[test]
    fn a_label_that_names_another_site_shows_the_real_one() {
        let steam = "https://store.steampowered.com/app/620/";
        for (label, url) in [
            ("store.steampowered.com/app/620", steam),
            ("https://STORE.SteamPowered.com/app/620/Portal_2/", steam),
            ("see steampowered.com for it", steam),
            ("www.example.org", "http://example.org/a?b#c"),
            ("the page", "https://example.org/"),
            ("version 1.2.3, at 12:30", "https://example.org/"),
            ("https://example.org/a/index.html?b=c.html#d.html", "https://example.org/a/index.html?b=c.html#d.html"),
            ("https://xn--e1afmkfd.xn--p1ai/", "https://xn--e1afmkfd.xn--p1ai/"),
            ("*store.steampowered.com*", steam),
            ("...", "https://example.org/"),
        ] {
            assert_eq!(real_host(label, url), None, "{label}");
        }
        for (label, url, real) in [
            ("steamcommunity.com/id/you", "https://steamcommunity.com.evil.example/id/you", "steamcommunity.com.evil.example"),
            ("https://store.steampowered.com", "https://store-steampowered.example/", "store-steampowered.example"),
            ("free skins (steamcommunity.com)", "https://evil.example/", "evil.example"),
            ("steamcommunity.com", "https://steamcommunity.com@evil.example/", "evil.example"),
            ("https://steamcommunity.com@evil.example/", "https://steamcommunity.com@evil.example/", "evil.example"),
            // Signs that are not seen, a dot that is none, and a Cyrillic letter.
            ("steam\u{200b}community.com\u{202e}", "https://evil.example/", "evil.example"),
            ("steamcommunity\u{2024}com", "https://evil.example/", "evil.example"),
            ("https://ste\u{430}mcommunity.com/", "https://ste\u{430}mcommunity.com/", "xn--stemcommunity-y1k.com"),
        ] {
            assert_eq!(real_host(label, url).as_deref(), Some(real), "{label}");
        }
        // No sign next to the name hides it.
        for label in [
            "steamcommunity.com!", "steamcommunity.com->login", "steamcommunity.com|trade", "*steamcommunity.com*", "steamcommunity.com…", "{steamcommunity.com}", "`steamcommunity.com`",
            "steamcommunity.com_login", "steamcommunity.com%2Flogin", "steamcommunity.com∕id∕x", "steamcommunity.com／id", "steamcommunity.com♥", "steamcommunity.com-login", "steamcommunity.com2", "->steamcommunity.com",
        ] {
            assert_eq!(real_host(label, "https://evil.example/login").as_deref(), Some("evil.example"), "{label}");
        }
    }

    #[test]
    fn the_real_site_stands_behind_a_disguised_link() {
        let ctx = egui::Context::default();
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            let raw = "[url=https://evil.example/login]https://steamcommunity.com/login[/url] [filteredurl=http://worse.example/a]{LINK REMOVED}[/filteredurl]";
            render_message(ui, &Theme::default(), &State::default(), &parts(raw, ""), 1, Color32::WHITE);
        });
        out.textures_delta.clear();
        let shown: String = out.shapes.iter().filter_map(|s| if let Shape::Text(text) = &s.shape { Some(text.galley.text().to_owned()) } else { None }).collect();
        assert!(shown.starts_with("https://steamcommunity.com/login (evil.example)") && shown.contains("http://worse.example/a"), "{shown}");
    }

    #[test]
    fn store_pages_get_a_card() {
        let card = |app: u32| Card::store(&format!("https://store.steampowered.com/app/{app}/")).unwrap();
        assert_eq!(parts("https://store.steampowered.com/app/620/", ""), [Part::Card(Box::new(card(620)))]);
        let said = parts("a https://store.steampowered.com/app/620/ b https://store.steampowered.com/app/620/ https://store.steampowered.com/app/440/ [spoiler]https://store.steampowered.com/app/570/[/spoiler]", "");
        assert_eq!(store_links(&egui::Context::default(), &said), [card(620), card(440)]);
        assert!(store_links(&egui::Context::default(), &parts("https://store.steampowered.com/app/620/", "")).is_empty(), "it has its card already");
    }

    #[test]
    fn emoji_are_cut_out_of_the_words() {
        let cut = |text| cut_at_emoji(text).into_iter().map(|(text, url)| (text, url.is_some())).collect::<Vec<_>>();
        assert_eq!(cut("hé 😀👍🏽 at 12"), [("hé ", false), ("😀", true), ("👍🏽", true), (" at 12", false)]);
        assert_eq!(cut("plain"), [("plain", false)]);
        assert_eq!(cut(""), []);
        assert!(cut_at_emoji("😀")[0].1.as_ref().unwrap().ends_with("1f600"));
    }

    #[test]
    fn emoji_alone_are_large() {
        for (raw, large) in [("😀", true), ("😀😀", true), ("👍🏽❤️", true), ("😀\n😀", true), ("😀 😀", false), ("😀 hello", false), ("7", false), ("", false), ("😀😀😀😀😀😀😀😀😀😀", true), ("😀😀😀😀😀😀😀😀😀😀😀", false)] {
            assert_eq!(only_emoji(&parts(raw, raw)), large, "{raw}");
        }
        let ctx = egui::Context::default();
        let mut high = Vec::new();
        for raw in ["😀", "hello"] {
            let mut out = ctx.run_ui(egui::RawInput::default(), |ui| high.push(render_message(ui, &Theme::default(), &State::default(), &parts(raw, raw), 1, Color32::WHITE).unwrap().rect.height()));
            out.textures_delta.clear();
        }
        assert_eq!(high[0], 32.0);
        assert!(high[high.len() - 1] < 24.0);
    }

    #[test]
    fn collect_urls_deduplicates_and_filters_schemes() {
        let text = "check https://store.steampowered.com/app/620 and javascript:alert(1)";
        let media = vec![
            ChatMedia {
                kind: ChatMediaKind::Link,
                url: "https://store.steampowered.com/app/620".into(),
                label: Some("Portal 2".into()),
                trusted: false,
            },
            ChatMedia {
                kind: ChatMediaKind::Image,
                url: "file:///etc/passwd".into(),
                label: None,
                trusted: false,
            },
            ChatMedia {
                kind: ChatMediaKind::Video,
                url: "https://youtu.be/dQw4w9WgXcQ".into(),
                label: None,
                trusted: true,
            },
        ];
        assert_eq!(
            collect_urls(text, &media),
            vec![
                "https://store.steampowered.com/app/620".to_string(),
                "https://youtu.be/dQw4w9WgXcQ".to_string(),
            ]
        );
    }

    #[test]
    fn chat_render_draws_selectable_links_and_lightbox() {
        let ctx = egui::Context::default();
        let t = Theme::default();
        let media = vec![ChatMedia {
            kind: ChatMediaKind::Link,
            url: "https://store.steampowered.com/app/620".into(),
            label: Some("Store page".into()),
            trusted: true,
        }];
        open_lightbox(&ctx, "https://images.steamusercontent.com/ugc/1/shot.png".into(), None);
        let raw = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(800.0, 600.0))),
            ..Default::default()
        };
        let mut out = ctx.run_ui(raw, |ui| {
            let parts = parts("", "see https://example.com/a for info");
            let r = render_message(ui, &t, &State::default(), &parts, 1, t.text).unwrap();
            r.context_menu(|ui| context_menu_items(ui, String::new(), "see https://example.com/a for info", &media));
            render_media(ui, &t, &media);
            show_lightbox(ui.ctx(), &t);
        });
        out.textures_delta.clear();
    }
}
