//! What only the front page of the store itself tells: the artwork it wears
//! during a sale and the lists under its tabs. Steam's other answers name no
//! artwork, and their lists of new and coming games are other ones.

use crate::{Result, StoreClient, search};
use model::AppId;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct FrontPage {
    pub art: Option<SaleArt>,
    /// The games under each tab in Steam's order, by the name that the same
    /// kind of list has in [`StoreClient::front`]; "free" has none there.
    pub tabs: Vec<(&'static str, Vec<AppId>)>,
}

impl FrontPage {
    fn read(html: &str) -> Self {
        let list = |tab: &str| {
            let rest = &html[html.find(&format!("id=\"tab_{tab}_content\""))?..];
            Some(search::row_ids(&rest[..rest.find("see_more_link")?]))
        };
        let tabs = [("new_releases", "newreleases"), ("top_sellers", "topsellers"), ("coming_soon", "upcoming"), ("free", "trendingfree")];
        Self {
            art: SaleArt::from_page(html),
            tabs: tabs.into_iter().filter_map(|(id, tab)| Some((id, list(tab)?))).filter(|t| !t.1.is_empty()).collect(),
        }
    }

    /// The games under the tab `id`, none if the page has no such tab.
    pub fn tab(&self, id: &str) -> &[AppId] {
        self.tabs.iter().find(|t| t.0 == id).map_or(&[], |t| &t.1)
    }
}

/// The front page's artwork during a sale: the picture behind the top of the
/// page and the pattern that repeats under all of it.
#[derive(Debug, Clone, PartialEq)]
pub struct SaleArt {
    pub banner: String,
    pub pattern: Option<String>,
}

impl SaleArt {
    fn from_page(html: &str) -> Option<Self> {
        // The address in the `url(…)` between `mark` and the next `end`.
        let url_after = |mark: &str, end: char| {
            let rest = &html[html.find(mark)? + mark.len()..];
            let rest = &rest[..rest.find(end)?];
            let url = rest[rest.find("url(")? + 4..].split(')').next()?.trim().trim_matches(['\'', '"']);
            from_steam(url).then(|| url.to_string())
        };
        Some(Self { banner: url_after("class=\"page_background_holder\"", '>')?, pattern: url_after("body.v7.seasonal_sale", '}') })
    }
}

/// Steam's own picture servers only.
fn from_steam(url: &str) -> bool {
    reqwest::Url::parse(url).is_ok_and(|u| u.scheme() == "https" && u.host_str().is_some_and(|h| h.ends_with(".steamstatic.com")))
}

impl StoreClient {
    /// What the front page tells. It is large (1.4 MB): ask once, not for each visit.
    pub async fn front_page(&self) -> Result<FrontPage> {
        let q = [("cc", &self.country), ("l", &self.language)];
        let html = self.http.get("https://store.steampowered.com/").query(&q).send().await?.error_for_status()?.text().await?;
        Ok(FrontPage::read(&html))
    }
}

#[cfg(test)]
mod tests {
    use super::{FrontPage, SaleArt};

    #[test]
    fn the_lists_stand_under_their_tabs() {
        let row = |id: &str| format!("<a class=\"tab_row_item\" data-ds-appid=\"{id}\"><div class=\"tab_item_title\">Game</div></a>");
        let list = |tab: &str, rows: &str| format!("<div class=\"home_tab_content\" id=\"tab_{tab}_content\">{rows}<div class=\"see_more_link\">{}</div></div>", row("99"));
        let html = format!(
            "<a id=\"tab_newreleases_content_trigger\" href=\"#tab_newreleases_content_trigger\">{}</a>{}{}{}",
            row("98"),
            list("newreleases", &(row("30") + &row("10") + &row("30"))),
            list("topsellers", &(row("20,21") + &row("10"))),
            list("upcoming", ""),
        );
        let page = FrontPage::read(&html);
        // Each game once, a bundle by its first one, and nothing that stands outside of the list.
        assert_eq!(page.tab("new_releases"), [30, 10]);
        assert_eq!(page.tab("top_sellers"), [20, 10]);
        assert!(page.tab("coming_soon").is_empty() && page.tab("free").is_empty());
        assert_eq!(FrontPage::read("<html></html>"), FrontPage::default());
    }

    #[test]
    fn sale_art_comes_from_the_front_page() {
        let page = |at: &str| {
            format!(
                "<style> body.v7.seasonal_sale {{ background: url('{at}/sale/tiled_bg_english.webp?t=1') repeat center top, #1f2a35; }} </style>\
                 <div class=\"page_background_holder\" style=\"max-height: 600px; background-image: url( '{at}/sale/page_bg_english.webp?t=1' )\" > </div>"
            )
        };
        let art = SaleArt::from_page(&page("https://shared.fastly.steamstatic.com")).unwrap();
        assert_eq!(art.banner, "https://shared.fastly.steamstatic.com/sale/page_bg_english.webp?t=1");
        assert_eq!(art.pattern.as_deref(), Some("https://shared.fastly.steamstatic.com/sale/tiled_bg_english.webp?t=1"));
        // Not from anywhere else.
        for other in ["http://shared.fastly.steamstatic.com", "https://steamstatic.com.example.org", "https://example.org#.steamstatic.com", "https://a.steamstatic.com@example.org", "file://a.steamstatic.com"] {
            assert_eq!(SaleArt::from_page(&page(other)), None, "{other}");
        }
    }

    #[test]
    fn an_ordinary_day_has_no_art() {
        assert_eq!(SaleArt::from_page("<div class=\"home_page_body_ctn\"></div>"), None);
        // A holder without a picture does not take the next one of the page.
        let next = "<div class=\"page_background_holder\"></div><div style=\"background: url('https://shared.fastly.steamstatic.com/a.jpg')\"></div>";
        assert_eq!(SaleArt::from_page(next), None);
        // A picture alone is enough.
        let alone = "<div class=\"page_background_holder\" style=\"background-image: url('https://shared.fastly.steamstatic.com/a.jpg')\"></div>";
        assert_eq!(SaleArt::from_page(alone).unwrap().pattern, None);
    }
}
