//! The markup of a chat message, taken apart for drawing. Which tags Steam's
//! client knows, and what it does with the others, comes from its files.

use super::attr;

/// A piece of a message, as the chats draw it. Pictures and invitations are
/// not among them: `parse_message` finds those.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Part {
    /// Text as it was typed. Web addresses in it are not split off.
    Text(String),
    /// A Steam emoticon, by its name without colons.
    Emoticon(String),
    Sticker(String),
    /// Where a link goes and what it shows.
    Link { url: String, text: String },
    /// "@name" for the member with this account id, 0 for everybody.
    Mention { account: u32, text: String },
    /// Hidden until the pointer is over it.
    Spoiler(Vec<Part>),
    Code(String),
    /// Text that keeps its spaces and lines.
    Pre(String),
    Quote(Vec<Part>),
    /// What somebody does, told with "/me". It is the whole message.
    Me(Vec<Part>),
    /// A random number that Steam has drawn.
    Random { min: i64, max: i64, result: i64 },
    /// A coin that Steam has tossed: true for heads.
    Flip(bool),
    /// An effect that covers the chat, by its name.
    Effect(String),
    /// What Steam's servers found behind a link.
    Card(Box<Card>),
    /// An address that Steam's filter took out of the message.
    Removed(String),
}

/// A link with its card. Steam sends the texts and the picture, but for a page of
/// the store only the number of the app.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Card {
    pub of: CardOf,
    pub url: String,
    pub title: String,
    pub about: String,
    pub image: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CardOf {
    /// The store page of an app.
    Store(u32),
    /// Any page of the web.
    Page,
    /// A file of the community: a screenshot, a guide or something of a Workshop.
    File,
    /// Where one can offer a trade to the account with this id.
    Trade(u32),
}

impl Card {
    /// The card for the address of a store page.
    pub fn store(url: &str) -> Option<Self> {
        let app = store_app(url)?;
        Some(Self { of: CardOf::Store(app), url: url.to_owned(), title: String::new(), about: String::new(), image: String::new() })
    }
}

/// The app whose store page is at `url`.
pub fn store_app(url: &str) -> Option<u32> {
    if !super::url_host(url)?.eq_ignore_ascii_case("store.steampowered.com") {
        return None;
    }
    let mut path = url.split_once("://")?.1.split(['?', '#']).next()?.split('/').skip(1).filter(|p| !p.is_empty());
    path.next().filter(|p| p.eq_ignore_ascii_case("app"))?;
    path.next()?.parse().ok()
}

/// Whether `url` is the page of Steam where one offers a trade.
fn is_trade_page(url: &str) -> bool {
    let path = url.split_once("://").and_then(|(_, rest)| rest.split_once('/')).map_or("", |(_, path)| path);
    super::url_host(url).is_some_and(|host| host.eq_ignore_ascii_case("steamcommunity.com")) && path.starts_with("tradeoffer/new")
}

/// What stands for an address that Steam's filter took out, as Steam writes it.
pub const REMOVED: &str = "{LINK REMOVED}";

/// The tags of Steam's chats. Any other word in square brackets was typed by
/// somebody and stays as it is.
const TAGS: &[&str] = &[
    "broadcast", "broadcastinvite", "broadcastviewrequest", "code", "econitem", "emoticon", "filteredurl", "flip", "gameinvite", "img", "invite", "inviteurl", "lobbyinvite", "mention", "oembed", "og",
    "playtestinvite", "plusone", "pre", "publishedfile", "quote", "random", "roomeffect", "spoiler", "steamstore", "sticker", "tradeoffer", "tradeofferlink", "tweet", "url", "video", "youtube",
];

/// More tags inside each other than this stay text, so that a message cannot
/// exhaust the stack. Steam has no such limit.
const DEEPEST: usize = 8;

/// A tag that waits for its end, with the parts that came before it.
struct Open<'a> {
    name: String,
    tag: &'a str,
    before: Vec<Part>,
}

/// The parts of a message.
pub fn rich(raw: &str) -> Vec<Part> {
    let raw = raw.trim();
    match raw.strip_prefix("/me").filter(|rest| rest.is_empty() || rest.starts_with(char::is_whitespace)) {
        Some(rest) => vec![Part::Me(tagged(rest.trim_start()))],
        None => tagged(raw),
    }
}

fn tagged(raw: &str) -> Vec<Part> {
    let mut stack: Vec<Open> = Vec::new();
    let mut out = Vec::new();
    let mut rest = raw;
    while let Some(at) = rest.find(['[', '\\']) {
        push(&mut out, Part::Text(rest[..at].to_owned()));
        rest = &rest[at..];
        if rest.starts_with("\\[") || rest.starts_with("\\\\") {
            push(&mut out, Part::Text(rest[1..2].to_owned()));
            rest = &rest[2..];
            continue;
        }
        if let Some((name, tag)) = tag_at(rest) {
            let after = &rest[tag.len() + 2..];
            if !tag.starts_with('/') && stack.len() < DEEPEST {
                stack.push(Open { name, tag, before: std::mem::take(&mut out) });
                rest = after;
                continue;
            }
            if tag.starts_with('/') {
                // An end without a beginning is dropped, as in Steam.
                if let Some(level) = stack.iter().rposition(|open| open.name == name) {
                    while stack.len() > level + 1 {
                        never_closed(&mut stack, &mut out);
                    }
                    if let Some(open) = stack.pop() {
                        let inside = std::mem::replace(&mut out, open.before);
                        part(&open.name, open.tag, inside, !stack.is_empty(), &mut out);
                    }
                }
                rest = after;
                continue;
            }
        }
        push(&mut out, Part::Text(rest[..1].to_owned()));
        rest = &rest[1..];
    }
    push(&mut out, Part::Text(rest.to_owned()));
    while !stack.is_empty() {
        never_closed(&mut stack, &mut out);
    }
    out
}

/// The known tag that begins `s`: its name, and what is between the brackets.
pub(super) fn tag_at(s: &str) -> Option<(String, &str)> {
    let mut escaped = false;
    let end = s.char_indices().skip(1).find_map(|(at, c)| {
        let ends = !escaped && matches!(c, '[' | ']');
        escaped = c == '\\' && !escaped;
        ends.then_some(at)
    })?;
    let tag = &s[1..end];
    let name = tag.trim_start_matches('/').split(|c: char| c.is_whitespace() || c == '=').next()?.to_ascii_lowercase();
    (s[end..].starts_with(']') && TAGS.contains(&name.as_str())).then_some((name, tag))
}

/// Puts the innermost open tag back as text, with what followed it.
fn never_closed(stack: &mut Vec<Open>, out: &mut Vec<Part>) {
    if let Some(open) = stack.pop() {
        let inside = std::mem::replace(out, open.before);
        push(out, Part::Text(format!("[{}]", open.tag)));
        inside.into_iter().for_each(|p| push(out, p));
    }
}

/// Texts that touch become one.
fn push(out: &mut Vec<Part>, part: Part) {
    match (out.last_mut(), part) {
        (_, Part::Text(text)) if text.is_empty() => {}
        (Some(Part::Text(before)), Part::Text(text)) => before.push_str(&text),
        (_, part) => out.push(part),
    }
}

/// Adds what a tag means. `nested`: it stands in another one.
fn part(name: &str, tag: &str, inside: Vec<Part>, nested: bool, out: &mut Vec<Part>) {
    let words = plain(&inside).trim().to_owned();
    let number = |key: &str| attr(tag, key).and_then(|v| v.trim().parse::<i64>().ok());
    let value = || attr(tag, tag.get(..name.len())?).filter(|v| !v.is_empty());
    // Something with a card in Steam, which Aurora shows by its address.
    let address = || attr(tag, "url").filter(|u| words.is_empty() && u.starts_with("http")).map(|url| Part::Link { text: url.clone(), url });
    let part = match name {
        "emoticon" => emoticon_name(&words).map(|n| Part::Emoticon(n.to_owned())),
        "sticker" => attr(tag, "type").filter(|n| !n.is_empty()).map(Part::Sticker),
        "roomeffect" => attr(tag, "type").filter(|n| !n.is_empty()).map(Part::Effect),
        "url" => value().or_else(|| attr(tag, "href")).or_else(|| Some(words.clone())).filter(|u| !u.is_empty()).map(|url| Part::Link { text: if words.is_empty() { url.clone() } else { words.clone() }, url }),
        "mention" => Some(Part::Mention { account: value().and_then(|v| v.parse().ok()).unwrap_or(0), text: words.clone() }),
        "spoiler" => return out.push(Part::Spoiler(inside)),
        "quote" => return out.push(Part::Quote(inside)),
        "code" => Some(Part::Code(plain(&inside).trim_matches('\n').to_owned())),
        "pre" => Some(Part::Pre(plain(&inside).trim_matches('\n').to_owned())),
        "random" => number("min").zip(number("max")).zip(number("result")).map(|((min, max), result)| Part::Random { min, max, result }),
        "flip" => match attr(tag, "result").as_deref() {
            Some("heads") => Some(Part::Flip(true)),
            Some("tails") => Some(Part::Flip(false)),
            _ => None,
        },
        // In a message it is a picture under the words, in a spoiler or quote a link.
        "img" => attr(tag, "src").or_else(value).or(Some(words.clone())).filter(|u| nested && !u.is_empty()).map(|url| Part::Link { text: url.clone(), url }),
        "filteredurl" => Some(Part::Removed(value().unwrap_or(words.clone()))).filter(|p| *p != Part::Removed(String::new())),
        "steamstore" | "og" | "publishedfile" | "tradeofferlink" if !nested => match card(name, tag, &words) {
            Some(card) => return out.push(Part::Card(Box::new(card))),
            None => address(),
        },
        _ => address(),
    };
    match part {
        Some(part) => out.push(part),
        None if name == "img" => {}
        None => inside.into_iter().for_each(|p| push(out, p)),
    }
}

/// The card of a link that Steam's servers looked at. `words`: what the tag holds.
fn card(name: &str, tag: &str, words: &str) -> Option<Card> {
    let text = |key: &str| if key.is_empty() { String::new() } else { attr(tag, key).unwrap_or_default().trim().to_owned() };
    let number = |key: &str| attr(tag, key).and_then(|v| v.trim().parse().ok());
    let url = Some(text("url")).filter(|u| !u.is_empty()).unwrap_or_else(|| words.to_owned());
    let (of, about, image) = match name {
        "steamstore" => {
            let app = number("app").or_else(|| store_app(&url))?;
            let url = Some(url).filter(|u| store_app(u) == Some(app)).unwrap_or_else(|| format!("https://store.steampowered.com/app/{app}/"));
            return Card::store(&url);
        }
        "publishedfile" => (CardOf::File, "description", "preview_url"),
        // The card looks like Steam's own, so its address has to be Steam's.
        "tradeofferlink" => (CardOf::Trade(number("partner").filter(|_| is_trade_page(&url))?), "", ""),
        _ => (CardOf::Page, "desc", "img"),
    };
    super::url_host(&url)?;
    Some(Card { of, url, title: text("title"), about: text(about), image: text(image) })
}

/// The addresses that a message hides in its spoilers.
pub(super) fn hidden_links(parts: &[Part], hidden: bool) -> Vec<String> {
    let of = |part: &Part| match part {
        Part::Link { url, .. } if hidden => vec![url.clone()],
        Part::Text(text) if hidden => super::extract_http_urls(text),
        Part::Spoiler(inside) => hidden_links(inside, true),
        Part::Quote(inside) | Part::Me(inside) => hidden_links(inside, hidden),
        _ => Vec::new(),
    };
    parts.iter().flat_map(of).collect()
}

/// What parts say in plain text.
pub fn plain(parts: &[Part]) -> String {
    parts
        .iter()
        .map(|p| match p {
            Part::Text(s) | Part::Code(s) | Part::Pre(s) => s.clone(),
            Part::Emoticon(name) => format!(":{name}:"),
            Part::Sticker(name) | Part::Effect(name) => format!("[{name}]"),
            Part::Link { text, .. } | Part::Mention { text, .. } => text.clone(),
            Part::Spoiler(inside) | Part::Quote(inside) | Part::Me(inside) => plain(inside),
            Part::Random { result, .. } => result.to_string(),
            Part::Flip(heads) => if *heads { "heads" } else { "tails" }.to_owned(),
            Part::Card(card) => card.url.clone(),
            Part::Removed(_) => REMOVED.to_owned(),
        })
        .collect()
}

/// Typed text as markup that shows the same: Steam's client puts a backslash
/// before each "[" and "\". The rest is up to Steam, which turns the ":name:"
/// of an emoticon that one owns, "/me" and the other commands into markup.
pub fn escape(typed: &str) -> String {
    typed.replace('\\', "\\\\").replace('[', "\\[")
}

/// The name in ":name:", if it can stand in an address.
pub fn emoticon_name(code: &str) -> Option<&str> {
    let name = code.trim_matches(':');
    let fits = |c: u8| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-');
    (!name.is_empty() && name.len() <= 128 && name.bytes().all(fits)).then_some(name)
}

/// The name of a sticker, if it can stand in an address.
fn sticker_name(name: &str) -> Option<&str> {
    let fits = |c: u8| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-' | b'.');
    (!name.is_empty() && name.len() <= 128 && !name.contains("..") && name.bytes().all(fits)).then_some(name)
}

/// The same pictures on two servers, for when one does not answer.
const SERVERS: [&str; 2] = ["https://community.akamai.steamstatic.com/economy", "https://community.fastly.steamstatic.com/economy"];

/// Where the picture of an emoticon is. Some old ones have no large picture.
pub fn emoticon_urls(code: &str, large: bool) -> Vec<String> {
    let Some(name) = emoticon_name(code) else { return Vec::new() };
    let sizes: &[&str] = if large { &["emoticonlarge", "emoticon"] } else { &["emoticon"] };
    SERVERS.iter().flat_map(|server| sizes.iter().map(move |size| format!("{server}/{size}/{name}"))).collect()
}

pub fn sticker_urls(name: &str) -> Vec<String> {
    sticker_name(name).map_or(Vec::new(), |name| SERVERS.map(|server| format!("{server}/sticker/{name}")).to_vec())
}

/// Where Steam says of which game an emoticon or sticker is, in `language`.
pub fn about_url(name: &str, sticker: bool, language: &str) -> Option<String> {
    let (what, name) = if sticker { ("stickerjson", sticker_name(name)?) } else { ("emoticonhoverjson", emoticon_name(name)?) };
    Some(format!("{}/{what}/{name}?l={language}", SERVERS[0]))
}

#[cfg(test)]
mod tests {
    use super::*;
    use Part::*;

    fn text(s: &str) -> Part {
        Text(s.into())
    }

    #[test]
    fn markup_becomes_parts() {
        assert_eq!(rich("hi [emoticon]steamhappy[/emoticon]!"), [text("hi "), Emoticon("steamhappy".into()), text("!")]);
        assert_eq!(rich("[spoiler]he [emoticon]steamsad[/emoticon] dies[/spoiler]"), [Spoiler(vec![text("he "), Emoticon("steamsad".into()), text(" dies")])]);
        assert_eq!(rich(r"[code]let a = x\[0];[/code]"), [Code("let a = x[0];".into())]);
        assert_eq!(rich("[pre]a\n  b[/pre]"), [Pre("a\n  b".into())]);
        assert_eq!(rich("[quote]see this[/quote] ok"), [Quote(vec![text("see this")]), text(" ok")]);
        assert_eq!(rich(r#"[random min="1" max="100" result="39"][/random]"#), [Random { min: 1, max: 100, result: 39 }]);
        assert_eq!(rich(r#"[flip result="tails"][/flip]"#), [Flip(false)]);
        assert_eq!(rich(r#"[sticker type="Sticker_Hello" limit="0"][/sticker]"#), [Sticker("Sticker_Hello".into())]);
        assert_eq!(rich("[mention=22202]@Ferris[/mention] hi"), [Mention { account: 22202, text: "@Ferris".into() }, text(" hi")]);
        assert_eq!(rich("[mention=all]@all[/mention]"), [Mention { account: 0, text: "@all".into() }]);
        assert_eq!(rich(r#"[roomeffect type="confetti"][/roomeffect]"#), [Effect("confetti".into())]);
        assert_eq!(rich("/me waves [emoticon]steamhappy[/emoticon]"), [Me(vec![text("waves "), Emoticon("steamhappy".into())])]);
        assert_eq!(rich("/mean"), [text("/mean")]);
        assert_eq!(rich("[url=https://x.y/z]this[/url]"), [Link { url: "https://x.y/z".into(), text: "this".into() }]);
        assert_eq!(rich("[url]https://x.y/z[/url]"), [Link { url: "https://x.y/z".into(), text: "https://x.y/z".into() }]);
        assert_eq!(rich(r#"[oembed url="https://x.y/z" title="Z"][/oembed]"#), [Link { url: "https://x.y/z".into(), text: "https://x.y/z".into() }]);
        // `parse_message` has the picture.
        assert_eq!(rich("look [img]https://x.y/a.png[/img]"), [text("look ")]);
    }

    #[test]
    fn links_that_steam_looked_at_have_a_card() {
        let of = |raw: &str| match &rich(raw)[..] {
            [Card(card)] => super::Card::clone(card),
            other => panic!("{raw}: {other:?}"),
        };
        let store = of("[steamstore app=620]https://store.steampowered.com/app/620/Portal_2/[/steamstore]");
        assert_eq!((store.of, &store.url[..]), (CardOf::Store(620), "https://store.steampowered.com/app/620/Portal_2/"));
        // The card and its link go to the same place, whatever the tag says.
        assert_eq!(of("[steamstore app=620]https://evil.example/app/620[/steamstore]").url, "https://store.steampowered.com/app/620/");
        assert_eq!(of(r#"[steamstore app="620"][/steamstore]"#).url, "https://store.steampowered.com/app/620/");
        let page = of(r#"[og url="https://x.y/z" img="https://i.y/a.png" title="A \"b\"" desc="About it"][/og]"#);
        assert_eq!((page.of, &page.title[..], &page.about[..], &page.image[..]), (CardOf::Page, r#"A "b""#, "About it", "https://i.y/a.png"));
        let file = of(r#"[publishedfile url="https://steamcommunity.com/sharedfiles/filedetails/?id=5" title="Shot" preview_url="https://i.y/b.png"][/publishedfile]"#);
        assert_eq!((file.of, &file.image[..]), (CardOf::File, "https://i.y/b.png"));
        let trade = of(r#"[tradeofferlink url="https://steamcommunity.com/tradeoffer/new/?partner=22202&token=a" partner="22202"][/tradeofferlink]"#);
        assert_eq!(trade.of, CardOf::Trade(22202));
        for url in ["https://steamcommunity.com.evil.example/tradeoffer/new/?partner=2", "https://steamcommunity.com@evil.example/tradeoffer/new/", "https://steamcommunity.com/linkfilter/?u=evil.example/tradeoffer/new"] {
            let raw = format!(r#"[tradeofferlink url="{url}" partner="2"][/tradeofferlink]"#);
            assert_eq!(rich(&raw), [Link { url: url.into(), text: url.into() }]);
        }
        assert_eq!(super::super::parse_message(r#"[og url="https://x.y/z" title="Z"][/og]"#).text, "https://x.y/z");
        // Steam puts a backslash before each bracket and backslash of a value.
        let raw = r#"[og url="https://x.y/z\[1\]" title="\[PC\] Sale url=https://evil.example" desc="C:\\Games \"now\"" img=""][/og]"#;
        let page = of(raw);
        assert_eq!((&page.url[..], &page.title[..], &page.about[..]), ("https://x.y/z[1]", "[PC] Sale url=https://evil.example", r#"C:\Games "now""#));
        assert_eq!(super::super::parse_message(raw).text, "https://x.y/z[1]");
        let link = rich(r"[url=https://x.y/z\[1\]]\[here][/url]");
        assert_eq!(link, [Link { url: "https://x.y/z[1]".into(), text: "[here]".into() }]);
        assert_eq!(super::super::parse_message(r"[url=https://x.y/z\[1\]]\[here][/url]").media[0].url, "https://x.y/z[1]");
        // In a spoiler, or without an address, it is no card.
        assert_eq!(rich("[spoiler][steamstore app=620]https://store.steampowered.com/app/620/[/steamstore][/spoiler]"), [Spoiler(vec![text("https://store.steampowered.com/app/620/")])]);
        assert_eq!(rich(r#"[og url="javascript:x" title="Z"]words[/og]"#), [text("words")]);
    }

    #[test]
    fn a_removed_address_is_no_link() {
        let raw = "[filteredurl=http://steamcommunlty.example/login]{LINK REMOVED}[/filteredurl]";
        assert_eq!(rich(raw), [Removed("http://steamcommunlty.example/login".into())]);
        for raw in [raw, "[filteredurl]http://steamcommunlty.example/login[/filteredurl]"] {
            let parsed = super::super::parse_message(&format!("look {raw} now"));
            assert_eq!((&parsed.text[..], parsed.media), ("look {LINK REMOVED} now", vec![]));
        }
    }

    #[test]
    fn a_store_page_is_known_by_its_address() {
        assert_eq!(store_app("https://store.steampowered.com/app/620/Portal_2/"), Some(620));
        assert_eq!(store_app("http://Store.SteamPowered.com//App/1145360?snr=1"), Some(1145360));
        for other in ["https://store.steampowered.com/sub/1/", "https://store.steampowered.com.evil.example/app/620", "https://evil.example/?https://store.steampowered.com/app/620", "store.steampowered.com/app/620", "https://store.steampowered.com/app/x"] {
            assert_eq!(store_app(other), None, "{other}");
        }
    }

    #[test]
    fn a_spoiler_hides_its_pictures_too() {
        let raw = "[img]https://x.y/a.png[/img] [spoiler]https://x.y/b.png [img src=https://x.y/c.png][/img][/spoiler]";
        assert_eq!(super::super::parse_message(raw).media.iter().map(|m| &m.url[..]).collect::<Vec<_>>(), ["https://x.y/a.png"]);
        let link = |url: &str| Link { url: url.into(), text: url.into() };
        assert_eq!(rich(raw), [text(" "), Spoiler(vec![text("https://x.y/b.png "), link("https://x.y/c.png")])]);
    }

    #[test]
    fn what_somebody_typed_stays() {
        for typed in ["a word [in brackets] and [b]bold[/b]", "1 [ 2", "[]", "[/]", "at 12:30:45 or :not_mine:", "C:\\games", "[spoiler never closed", "[spoiler]never closed"] {
            assert_eq!(rich(typed), [text(typed)]);
        }
        // The end of a tag that nobody opened is dropped, as in Steam.
        assert_eq!(rich("a [/spoiler]b"), [text("a b")]);
        assert_eq!(rich("[quote]a [spoiler]b[/quote]"), [Quote(vec![text("a [spoiler]b")])]);
        // Names that could leave the folder of the pictures.
        assert_eq!(rich("[emoticon]../unsafe[/emoticon]"), [text("../unsafe")]);
        assert!(emoticon_urls("../unsafe", true).is_empty() && sticker_urls("../unsafe").is_empty() && sticker_urls("a/b").is_empty());
    }

    #[test]
    fn typed_text_comes_back_unchanged() {
        for typed in ["plain", "[b]x[/b]", "[spoiler]no[/spoiler]", r"C:\[dir]\new", r"\\server", r"\[", "[[]]\\", "😀 [emoticon]x[/emoticon]", ":steamhappy: at 1:2:3"] {
            assert_eq!(rich(&escape(typed)), [text(typed)], "{typed}");
            assert_eq!(super::super::parse_message(&escape(typed)).text, typed);
        }
    }

    #[test]
    fn a_message_cannot_nest_without_end() {
        let deep = rich(&format!("{}x{}", "[spoiler]".repeat(5_000), "[/spoiler]".repeat(5_000)));
        let mut depth = 0;
        let mut at = &deep;
        while let Some(Spoiler(inside)) = at.first() {
            depth += 1;
            at = inside;
        }
        assert_eq!(depth, DEEPEST);
        // A long line of openings takes no more than one look at each.
        assert_eq!(rich(&"[a".repeat(6_000)), [text(&"[a".repeat(6_000))]);
    }

    #[test]
    fn pictures_have_two_servers() {
        let urls = emoticon_urls(":steamhappy:", true);
        assert_eq!(urls.len(), 4);
        assert!(urls[0].ends_with("/emoticonlarge/steamhappy") && urls[1].ends_with("/emoticon/steamhappy"));
        assert_eq!(emoticon_urls("steamhappy", false).len(), 2);
        assert!(sticker_urls("Sticker_Hi")[1].starts_with("https://community.fastly."));
        assert_eq!(about_url("steamhappy", false, "french").unwrap(), "https://community.akamai.steamstatic.com/economy/emoticonhoverjson/steamhappy?l=french");
        assert!(about_url("Sticker_Hi", true, "english").unwrap().contains("/stickerjson/Sticker_Hi?") && about_url("a/b", true, "english").is_none());
    }
}
