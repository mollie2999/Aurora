//! The pictures of emoji, from a font with colors on this computer. egui draws no
//! such font, and a server that is asked for them would learn which emoji
//! somebody reads in a private chat.

use skrifa::bitmap::BitmapData;
use skrifa::raw::TableProvider;
use skrifa::raw::tables::gsub::SubstitutionSubtables;
use skrifa::{FontRef, GlyphId, MetadataProvider, instance::Size};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};

/// The same pictures on the web, for a computer without such a font.
const TWEMOJI: &str = "https://cdn.jsdelivr.net/gh/jdecked/twemoji@15.1.0/assets/72x72/";
/// How the addresses of the pictures from the font begin.
pub(crate) const FROM_FONT: &str = "bytes://emoji-";

static FONT: LazyLock<Option<EmojiFont<'static>>> = LazyLock::new(|| {
    let found = folders().iter().find_map(|folder| fonts_in(folder, 4).into_iter().find_map(|path| EmojiFont::read(crate::theme::map_font(&path)?)));
    if found.is_none() {
        log::info!("no emoji font with pictures: they come from the web");
    }
    found
});

/// The picture that [`FONT`] has for a name, which takes a long look at its rules.
static FOUND: LazyLock<Mutex<HashMap<String, Option<&'static [u8]>>>> = LazyLock::new(Default::default);

/// Where the picture of an emoji is, by the name that [`crate::steam_text::emoji_at`]
/// gives it. `None` if the font of this computer does not have it: nobody is asked
/// for it then. Call it on each frame, since what was loaded can be dropped.
pub fn address(ctx: &egui::Context, file: &str) -> Option<String> {
    let Some(font) = &*FONT else { return Some(format!("{TWEMOJI}{file}.png")) };
    let mut found = FOUND.lock().unwrap();
    let known = found.get(file).copied();
    let png = known.unwrap_or_else(|| {
        let png = font.picture(letters(file));
        found.insert(file.to_owned(), png);
        png
    })?;
    let uri = format!("{FROM_FONT}{file}.png");
    ctx.include_bytes(uri.clone(), png);
    Some(uri)
}

/// The letters in a name such as "1f44d-1f3fd".
fn letters(file: &str) -> impl Iterator<Item = u32> + '_ {
    file.split('-').filter_map(|letter| u32::from_str_radix(letter, 16).ok())
}

/// Where fonts are, those of the user first.
fn folders() -> Vec<PathBuf> {
    let home = std::env::home_dir().unwrap_or_default();
    let of = |name: &str| std::env::var_os(name).filter(|v| !v.is_empty());
    let mut all = vec![of("XDG_DATA_HOME").map_or_else(|| home.join(".local/share"), PathBuf::from).join("fonts"), home.join(".fonts")];
    let shared = of("XDG_DATA_DIRS").unwrap_or_else(|| "/usr/local/share:/usr/share".into());
    all.extend(std::env::split_paths(&shared).map(|folder| folder.join("fonts")));
    // The computer's own fonts in a Flatpak, and those of macOS.
    all.extend(["/usr/share/fonts", "/run/host/user-fonts", "/run/host/fonts", "/System/Library/Fonts"].map(PathBuf::from));
    all
}

/// The font files with "emoji" in their name, `deep` folders down at most.
fn fonts_in(folder: &Path, deep: u32) -> Vec<PathBuf> {
    let mut found = Vec::new();
    for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().to_lowercase();
        if name.contains("emoji") && [".ttf", ".otf", ".ttc"].iter().any(|end| name.ends_with(end)) {
            found.push(path);
        } else if deep > 0 && entry.file_type().is_ok_and(|kind| kind.is_dir()) {
            found.extend(fonts_in(&path, deep - 1));
        }
    }
    found
}

/// A font that holds a PNG picture for each emoji, as Noto Color Emoji does.
struct EmojiFont<'a>(FontRef<'a>);

impl<'a> EmojiFont<'a> {
    /// `None` for a font that draws its emoji in another way.
    fn read(bytes: &'a [u8]) -> Option<Self> {
        let font = Self(FontRef::from_index(bytes, 0).ok()?);
        font.picture([0x1f600].into_iter()).is_some().then_some(font)
    }

    /// The largest picture of an emoji, given by its letters.
    fn picture(&self, letters: impl Iterator<Item = u32>) -> Option<&'a [u8]> {
        let map = self.0.charmap();
        // U+FE0F only asks for the picture, which is what we want anyway.
        let glyphs: Option<Vec<GlyphId>> = letters.filter(|letter| *letter != 0xfe0f).map(|letter| map.map(letter)).collect();
        // A glyph for each part would be another emoji.
        let [glyph] = self.joined(glyphs?)[..] else { return None };
        match self.0.bitmap_strikes().glyph_for_size(Size::unscaled(), glyph)?.data {
            BitmapData::Png(png) => Some(png),
            _ => None,
        }
    }

    /// Puts together what the font has as one glyph: a skin tone, a flag, a family.
    fn joined(&self, mut glyphs: Vec<GlyphId>) -> Vec<GlyphId> {
        let Ok(lookups) = self.0.gsub().and_then(|gsub| gsub.lookup_list()) else { return glyphs };
        for lookup in lookups.lookups().iter().flatten() {
            let Ok(SubstitutionSubtables::Ligature(tables)) = lookup.subtables() else { continue };
            for table in tables.iter().flatten() {
                let mut at = 0;
                while at < glyphs.len() {
                    let set = table.coverage().ok().and_then(|coverage| coverage.get(glyphs[at])).and_then(|n| table.ligature_sets().get(n as usize).ok());
                    let whole = set.into_iter().flat_map(|set| set.ligatures().iter().flatten().collect::<Vec<_>>()).find_map(|ligature| {
                        let parts = ligature.component_glyph_ids();
                        let fits = glyphs.len() > at + parts.len() && parts.iter().zip(&glyphs[at + 1..]).all(|(part, glyph)| GlyphId::from(part.get()) == *glyph);
                        fits.then(|| (parts.len(), ligature.ligature_glyph().into()))
                    });
                    if let Some((more, glyph)) = whole {
                        glyphs.splice(at..=at + more, [glyph]);
                    }
                    at += 1;
                }
            }
        }
        glyphs
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A font with a picture for a face, a thumb, a skin tone and the thumb with
    /// that tone. The pictures are their names.
    fn font() -> Vec<u8> {
        fn be(numbers: &[(u32, usize)]) -> Vec<u8> {
            numbers.iter().flat_map(|(n, size)| n.to_be_bytes()[4 - size..].to_vec()).collect()
        }
        let group = |letter: u32, glyph: u32| be(&[(letter, 4), (letter, 4), (glyph, 4)]);
        let mut cmap = be(&[(0, 2), (1, 2), (3, 2), (10, 2), (12, 4), (12, 2), (0, 2), (16 + 3 * 12, 4), (0, 4), (3, 4)]);
        [group(0x1f3fd, 3), group(0x1f44d, 2), group(0x1f600, 1)].iter().for_each(|g| cmap.extend(g));

        let pictures = ["face", "thumb", "tone", "thumb with tone"];
        let mut cbdt = be(&[(3, 2), (0, 2)]);
        let mut ends = vec![(0, 4)];
        for picture in pictures {
            cbdt.extend(be(&[(8, 1), (8, 1), (0, 1), (8, 1), (8, 1), (picture.len() as u32, 4)]));
            cbdt.extend(picture.as_bytes());
            ends.push((cbdt.len() as u32 - 4, 4));
        }
        let mut cblc = be(&[(3, 2), (0, 2), (1, 4), (56, 4), (16 + 4 * ends.len() as u32, 4), (1, 4), (0, 4)]);
        cblc.extend([0; 24]);
        cblc.extend(be(&[(1, 2), (4, 2), (109, 1), (109, 1), (32, 1), (1, 1)]));
        cblc.extend(be(&[(1, 2), (4, 2), (8, 4), (1, 2), (17, 2), (4, 4)]));
        cblc.extend(be(&ends));

        // One rule: glyph 2 and glyph 3 are glyph 4.
        let gsub = be(&[
            (1, 2), (0, 2), (10, 2), (12, 2), (14, 2), (0, 2), (0, 2),
            (1, 2), (4, 2), (4, 2), (0, 2), (1, 2), (8, 2),
            (1, 2), (8, 2), (1, 2), (14, 2), (1, 2), (1, 2), (2, 2),
            (1, 2), (4, 2), (4, 2), (2, 2), (3, 2),
        ]);

        let tables = [(b"CBDT", cbdt), (b"CBLC", cblc), (b"GSUB", gsub), (b"cmap", cmap)];
        let mut out = be(&[(0x10000, 4), (tables.len() as u32, 2), (0, 2), (0, 2), (0, 2)]);
        let mut at = out.len() + 16 * tables.len();
        for (tag, table) in &tables {
            out.extend(*tag);
            out.extend(be(&[(0, 4), (at as u32, 4), (table.len() as u32, 4)]));
            at += table.len();
        }
        tables.iter().for_each(|(_, table)| out.extend(table));
        out
    }

    #[test]
    fn an_emoji_has_its_picture() {
        let bytes = font();
        let font = EmojiFont::read(&bytes).expect("a font with pictures");
        let seen = |file| font.picture(letters(file)).map(|png| std::str::from_utf8(png).unwrap());
        assert_eq!(seen("1f600"), Some("face"));
        assert_eq!(seen("1f600-fe0f"), Some("face"));
        assert_eq!(seen("1f44d"), Some("thumb"));
        assert_eq!(seen("1f44d-1f3fd"), Some("thumb with tone"));
        // The font does not have these as one picture.
        for file in ["1f600-1f3fd", "1f1e7-1f1f7", "2764", ""] {
            assert_eq!(seen(file), None, "{file}");
        }
    }

    #[test]
    fn a_broken_font_does_no_harm() {
        let whole = font();
        let try_all = |bytes: &[u8]| {
            if let Ok(font) = FontRef::from_index(bytes, 0) {
                for file in ["1f600", "1f44d-1f3fd"] {
                    let _ = EmojiFont(font.clone()).picture(letters(file));
                }
            }
            let _ = EmojiFont::read(bytes);
        };
        for end in 0..whole.len() {
            try_all(&whole[..end]);
        }
        for at in 0..whole.len() {
            for wrong in [0, 1, 0x7f, 0x80, 0xff] {
                let mut bytes = whole.clone();
                bytes[at] = wrong;
                try_all(&bytes);
            }
        }
        assert!(EmojiFont::read(b"no font").is_none());
    }

    #[test]
    fn the_font_of_this_computer_has_what_people_type() {
        let Some(font) = &*FONT else { return eprintln!("skipped: no emoji font with pictures here") };
        for typed in ["😀", "❤️", "👍🏽", "👨‍👩‍👧", "🇧🇷", "1️⃣", "🏳️‍🌈", "🏴󠁧󠁢󠁥󠁮󠁧󠁿"] {
            let (len, file) = crate::steam_text::emoji_at(typed).expect(typed);
            assert_eq!(len, typed.len(), "{typed}");
            let png = font.picture(letters(&file)).unwrap_or_else(|| panic!("{typed} ({file})"));
            assert!(png.starts_with(b"\x89PNG"), "{typed}");
        }
        let ctx = egui::Context::default();
        assert_eq!(address(&ctx, "1f600").as_deref(), Some("bytes://emoji-1f600.png"));
        assert!(ctx.try_load_bytes("bytes://emoji-1f600.png").is_ok());
        assert_eq!(address(&ctx, "1f600-1f600"), None);
    }

    #[test]
    fn fonts_are_found_in_folders_under_folders() {
        let root = std::env::temp_dir().join(format!("aurora-emoji-fonts-{}", std::process::id()));
        std::fs::create_dir_all(root.join("a/b")).unwrap();
        for file in ["a/b/NotoColorEmoji.ttf", "a/emoji.txt", "a/Sans.ttf"] {
            std::fs::write(root.join(file), b"").unwrap();
        }
        let found = fonts_in(&root, 4);
        let shallow = fonts_in(&root, 1);
        std::fs::remove_dir_all(&root).unwrap();
        assert_eq!(found, [root.join("a/b/NotoColorEmoji.ttf")]);
        assert!(shallow.is_empty());
    }
}
