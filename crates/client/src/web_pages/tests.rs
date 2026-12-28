use super::*;
use serde_json::json;

/// A page as Steam sends it: the answers as JSON inside a string of JSON.
fn page(queries: Value) -> String {
    let inner = json!({ "mutations": [], "queries": queries }).to_string();
    format!("<html><script>window.SSR={{\"renderContext\":{{\"queryData\":{}}}}};</script></html>", Value::String(inner))
}

fn asked(key: Value, data: Value) -> Value {
    json!({ "queryKey": key, "state": { "data": data } })
}

#[test]
fn reads_the_front_of_a_games_workshop() {
    let item = |id: &str, stars: i64| json!({ "publishedfileid": id, "creator": "76561197960265731", "consumer_appid": 10, "preview_url": "https://images.example/a", "title": "Bridge", "star_rating": stars, "total_votes": 58, "tags": [{ "tag": "Road", "display_name": "Route" }], "subscriptions": 7, "file_size": "144638978" });
    let body = page(json!([
        asked(json!(["apphub", 10]), json!({ "name": "City" })),
        asked(json!(["workshop_config_v9", 10, "french"]), json!({ "workshop_title": "Build!", "workshop_desc": "Roads and houses", "workshop_header": "3f93b4", "instructionsURL": "javascript:alert(1)" })),
        asked(json!(["declared_tags_v6", 766, "french", false]), json!({ "guide_tags": [] })),
        asked(json!(["declared_tags_v6", 10, "french", false]), json!({ "readytouse_tags": [{ "name": "Assets", "htmlelement": "checkbox", "tags": [{ "name": "Road", "display_name": "Route", "admin_only": false }, { "name": "x", "display_name": "x", "admin_only": true }] }] })),
        asked(json!(["workshop_tag_facets", "v5", 10]), json!([{ "value": "road", "count": 56513 }])),
        asked(json!(["workshop_required_dlc_v5", 10]), json!([{ "appid": 20, "count": 13 }, { "appid": 21, "count": 2 }])),
        asked(json!(["PlayerLinkDetails", "76561197960265731"]), json!({ "public_data": { "persona_name": "Ferris" } })),
        asked(json!(["workshop_query", { "query_type": 3, "days": 7 }, 2, 1]), json!([item("1", 4), item("2", -1), { "result": 9 }])),
        asked(json!(["workshop_query", { "query_type": 3, "days": 90 }, 2, 1]), json!([item("3", 5)])),
    ]));
    let home = read_home(&answers(&body).unwrap(), 10).unwrap();
    assert_eq!((home.about.name.as_str(), home.about.title.as_str(), home.about.more.as_str()), ("City", "Build!", ""));
    assert_eq!(home.about.tags, [Tags { name: "Assets".into(), single: false, tags: vec![("Road".into(), "Route".into(), 56513)] }]);
    assert_eq!(home.about.needs, [(20, String::new(), 13), (21, String::new(), 2)]);
    assert_eq!(home.week.iter().map(|s| (s.entry.id, s.stars, s.votes, s.author.as_str())).collect::<Vec<_>>(), [(1, Some(4), 58, "Ferris"), (2, None, 58, "Ferris")]);
    assert_eq!((home.popular[0].entry.id, home.popular[0].entry.size, home.popular[0].entry.tags[0].as_str()), (3, 144638978, "Route"));
    assert!(read_home(&answers(&page(json!([]))).unwrap(), 10).is_err());
    assert!(answers("<html>Oups</html>").is_err());
}

#[test]
fn a_workshop_says_what_its_lists_can_do() {
    let about = |config: Value| read_about(&answers(&page(json!([asked(json!(["workshop_config_v8", 10, "english"]), config)]))).unwrap(), 10);
    let plain = about(json!({ "cansubscribefrombrowseview": true, "showplayeditemsfilter": false }));
    assert_eq!((plain.from_lists, plain.played), (true, false));
    assert!(about(json!({ "showplayeditemsfilter": true })).played);
}

#[tokio::test]
async fn a_list_of_the_account_needs_the_account() {
    let of = |mine: &str| Request::WorkshopItems(ItemQuery { app_id: 10, mine: mine.into(), ..Default::default() });
    assert!(of("mysubscriptions").of_account() && !of("").of_account());
    assert!(Request::GameForums { list: "recent", text: String::new(), language: String::new() }.of_account());
    let shops = ShopSort::ALL.map(|sort| Request::Workshops { sort, page: 1, language: String::new() }.of_account());
    assert_eq!(shops, [false, false, true, true, true]);
    // Refused before anything is sent.
    assert!(handle(Web::anonymous().into(), of("myfavorites")).await.result.is_err());
}

#[test]
fn reads_a_page_of_workshop_items() {
    let list = json!({ "eresult": 1, "current_page": 1, "total_pages": 1000, "total_count": 375052, "results": [{ "publishedfileid": "5", "title": "Pack", "content_descriptorids": [4] }, { "publishedfileid": "6", "title": "Mod" }] });
    let got = read_items(&answers(&page(json!([asked(json!(["workshop_browse", { "appid": 10 }, 1]), list)]))).unwrap(), 10).unwrap();
    assert_eq!((got.total, got.pages), (375052, 1000));
    // Steam has already left out what the account does not want to see.
    assert_eq!(got.items.iter().map(|i| (i.entry.title.as_str(), i.entry.mature)).collect::<Vec<_>>(), [("Pack", true), ("Mod", false)]);
}

#[test]
fn reads_the_head_of_a_hub() {
    let html = r#"<div class="apphub_AppName ellipsis">City</div><span class="apphub_NumInApp">5,797 en jeu</span><span class="apphub_Chat x"> 7,666 dans le <a href="x">chat</a></span>
<img class="apphub_StoreAppLogo" src="https://shared.example/header.jpg"><div class="apphub_StoreAppText">Build &amp; run</div>
<div class="discount_pct">-70&#37;</div><div class="discount_original_price">27,99€</div><div class="discount_final_price">8,39€</div>"#;
    let head = parse_hub_head(html);
    assert_eq!((head.name.as_str(), head.playing.as_str(), head.chatting.as_str(), head.text.as_str()), ("City", "5,797", "7,666", "Build & run"));
    assert_eq!((head.discount.as_str(), head.before.as_str(), head.price.as_str()), ("-70%", "27,99€", "8,39€"));
    assert!(head.posts.is_empty() && parse_hub_head("<html></html>").price.is_empty());
}

#[test]
fn reads_the_guides_of_a_game() {
    let guide = r#"<a class="workshopItemCollection ugc" href="x" data-appid="10" data-publishedfileid="28"><img class="workshopItemPreviewImage" src="https://images.example/a?imw=200&amp;x=1"><img class="fileRating" src="https://c.example/sharedfiles/4-star.png?v=2" /><div class="workshopItemTitle"> Roads </div><div class="workshopItemAuthorLine">par <span class="workshopItemAuthorName">vsvg</span></div><div class="workshopItemShortDesc">All about them</div></a>"#;
    let front = format!(r#"<div class="guides_home_view_all_link" id="ViewAllGuideCategoriesLink"><a href="x">Tout voir (17)</a></div><a class="guide_home_category_selection" href="https://x/?browsefilter=trend&requiredtags[]=Gameplay Basics&requiredtags[]=french"><div class="guide_home_category_name">Bases</div><div class="guide_home_category_count">1,326 guides</div></a><div class="guides_home_view_all_link"><a href="x">Tout voir (748)</a></div>{guide}"#);
    let got = parse_guides(&front, 10);
    assert_eq!(got.categories, [("Gameplay Basics".into(), "Bases".into(), 1326)]);
    assert_eq!((got.total, got.guides.len()), (748, 1));
    let g = &got.guides[0];
    assert_eq!((g.entry.id, g.entry.title.as_str(), g.author.as_str(), g.stars, g.entry.description.as_str()), (28, "Roads", "vsvg", Some(4), "All about them"));
    assert_eq!(g.entry.preview.as_deref(), Some("https://images.example/a?imw=200&x=1"));
    let list = format!(r#"<div class="workshopBrowsePagingInfo">Affichage des entrées 1-30 sur 1,748</div>{}"#, guide.replace("4-star", "not-yet"));
    assert_eq!((parse_guides(&list, 10).total, parse_guides(&list, 10).guides[0].stars), (1748, None));
}

#[test]
fn reads_the_list_of_workshops() {
    let html = r#"<div class="workshopAppsRow"><div class="app" onClick="top.location.href='https://steamcommunity.com/app/5522710/workshop/'">
<div class="appItem"><div class="itemPreviewHolder" style="background: url('https://images.example/x/?imw=200&&ima=fit') center"></div></div>
<div class="appCover"><div class="appInfo"><img class="appLogo" src="https://shared.example/capsule.jpg?t=1" alt="Tom &amp; Jerry"><div class="appNumItems">1,204 article(s)</div></div></div>
<div class="appNew"><img src="new.png"></div></div>
<div class="app" onClick="top.location.href='https://steamcommunity.com/app/10/workshop/'"><div class="appItem"><div class="itemPreviewHolder" style="background: url('') center"></div></div>
<div class="appCover"><img class="appLogo" src="https://shared.example/b.jpg" alt="City"><div class="appNumItems">0 article(s)</div></div></div></div>"#;
    let shops = parse_shops(html);
    assert_eq!(shops.len(), 2);
    assert_eq!((shops[0].app_id, shops[0].name.as_str(), shops[0].items, shops[0].new), (5522710, "Tom & Jerry", 1204, true));
    assert_eq!(shops[0].item.as_deref(), Some("https://images.example/x/?imw=200&&ima=fit"));
    assert_eq!((shops[1].item.as_deref(), shops[1].logo.as_deref(), shops[1].new), (None, Some("https://shared.example/b.jpg"), false));
}

#[test]
fn reads_steams_news_about_the_workshop() {
    let html = r#"<div class="announcement detailBox"><div class="headline"><a href="https://steamcommunity.com/games/SteamWorkshop/announcements/detail/69">New browser</a></div>
<div class="byline">27 mai - <a href="https://steamcommunity.com/id/a">Alden</a></div><div class="bodytext"><p class="bb_paragraph">Hello</p></div>
<div class="commentsLink"><a href="x"><img src="c.png"> Voir les 1,579 commentaires</a></div></div>"#;
    let news = parse_announcements(html);
    assert_eq!(news.len(), 1);
    assert_eq!((news[0].title.as_str(), news[0].when.as_str(), news[0].author.as_str(), news[0].comments), ("New browser", "27 mai", "Alden", 1579));
    assert_eq!(news[0].html, "<p class=\"bb_paragraph\">Hello</p>");
}

#[test]
fn reads_the_forums() {
    let row = |n: u32, name: &str| format!(r#"<div class="discussions_forum_row "><div class="discussions_forumlist_linkoverlay"><a href="https://steamcommunity.com/discussions/forum/{n}/"></a></div><div class="discussions_forumlist_topiccount"> 199,414 </div><div class="discussions_forumlist_lastpost"><span data-timestamp="1798335465">x</span></div><div class="discussions_forumlist_forumname no_description ellipsis"> {name} </div></div>"#);
    let html = format!(
        r#"<div class="forum_list_ctn"><h2>Steam Forums</h2>{}{}<a class="recent_game_discussion quasi_official_group" href="https://steamcommunity.com/app/250820/discussions/"><div class="playerAvatar offline"><img src="https://avatars.example/a.jpg"></div><div class="recent_game_discussion_name ellipsis"> SteamVR </div><div class="recent_game_discussion_count ellipsis"> 41,101 topics </div></a><div class="forum_list_ctn"><h2>Tools</h2>{}"#,
        row(0, "New to Steam"),
        row(1, "Help and Tips"),
        row(14, "Linux")
    );
    let index = parse_forums(&html).unwrap();
    assert_eq!(index.steam.iter().map(|f| (f.name.as_str(), f.topics, f.last_post)).collect::<Vec<_>>(), [("New to Steam", 199414, 1798335465), ("Help and Tips", 199414, 1798335465)]);
    assert_eq!(index.steam[1].url, "https://steamcommunity.com/discussions/forum/1/");
    assert_eq!(index.tools[0].name, "Linux");
    assert_eq!((index.features[0].name.as_str(), index.features[0].topics, index.features[0].picture.as_deref()), ("SteamVR", 41101, Some("https://avatars.example/a.jpg")));
    assert!(parse_forums("<html></html>").is_err());

    let games = r#"<div class="discussions_game_header"><div class="discussions_game_logo"><img src="https://shared.example/730.jpg?t=1"></div><div class="discussions_game_discussioncount"><span class="discussions_total_count">2,129,075</span><br>threads</div><div class="ellipsis"><a class="whiteLink" href="https://steamcommunity.com/app/730/discussions/"> Counter-Strike 2 </a></div></div>
<div class="discussions_game_topics"><div class="forum_topic unread" data-gidforumtopic="41" data-tooltip-forum=""><a class="forum_topic_overlay" href="https://steamcommunity.com/app/730/discussions/0/41/"></a><div class="forum_topic_details "><div class="forum_topic_reply_count"><img src="c.png"> 2 </div><div class="forum_topic_award_count"><img src="a.png"> 36 </div></div><div class="forum_topic_name "> <img class="forum_topic_answer" src="t.png"> Hello </div><div class="forum_topic_op"> Pixel </div></div></div>"#;
    let forums = parse_game_forums(games);
    assert_eq!((forums[0].app_id, forums[0].name.as_str(), forums[0].topics), (730, "Counter-Strike 2", 2129075));
    assert_eq!((forums[0].picture.as_deref(), forums[0].newest[0].answered), (Some("https://shared.example/730.jpg?t=1"), true));
    assert_eq!((forums[0].newest[0].title.as_str(), forums[0].newest[0].replies, forums[0].newest[0].awards), ("Hello", 2, 36));
}

fn good(hash: &str, price: &str) -> Value {
    json!({ "strHash": hash, "cSellOrders": 7, "strMinSellSubtotal": price, "app": { "appid": 440, "strName": "TF2", "strIcon": "https://x.example/i.jpg" }, "asset_description": { "name": "Hat ", "market_name": "", "type": "Level 5", "name_color": "7D6D00", "icon_url": "abc" } })
}

#[test]
fn reads_the_front_of_the_market() {
    let body = page(json!([
        asked(json!(["market_search", { "appid": 753, "sort": 5, "filters": { "item_class": ["item_class_3"] } }]), json!({ "pages": [{ "results": [good("Sky", "0,03 €")] }] })),
        asked(json!(["StoreItem", "app_440", "include_assets"]), json!({ "asset_url_format": "steam/apps/440/${FILENAME}?t=1", "library_capsule": "38/library_capsule.jpg", "community_icon": "48eb" })),
        asked(json!(["StoreItem", "app_440", "default_info"]), json!({ "name": "Team Fortress 2" })),
        asked(json!(["market_search", { "appid": 440, "sort": 5 }]), json!({ "pages": [{ "results": [good("Hat", "0,09 €")] }] })),
    ]));
    let front = market::read_front(&answers(&body).unwrap()).unwrap();
    assert_eq!((front.games[0].app_id, front.games[0].name.as_str(), front.games.len()), (440, "Team Fortress 2", 1));
    assert_eq!(front.games[0].cover.as_deref(), Some("https://shared.fastly.steamstatic.com/store_item_assets/steam/apps/440/38/library_capsule.jpg?t=1"));
    assert_eq!(front.games[0].icon.as_deref(), Some("https://shared.fastly.steamstatic.com/community_assets/images/apps/440/48eb.jpg"));
    assert_eq!((front.community[0].hash_name.as_str(), front.shelves.len()), ("Sky", 1));
    let hat = &front.shelves[0][0];
    assert_eq!((hat.name.as_str(), hat.price.as_str(), hat.for_sale, hat.color.as_str()), ("Hat", "0,09 €", 7, "7D6D00"));
}

#[test]
fn a_search_asks_only_for_what_was_chosen() {
    assert_eq!(market::args_of(&Query::default()), json!({ "filters": {}, "price": { "eCurrency": 1 }, "accessoryFilters": {}, "sort": 5, "direction": 2, "start": 0 }));
    let q = Query { app_id: 730, text: " case ".into(), sort: 3, up: true, tags: [("Type".to_owned(), vec!["Case".to_owned()])].into(), price: (0, 500), currency: 3, start: 30, ..Default::default() };
    assert_eq!(market::args_of(&q), json!({ "appid": 730, "strQuery": "case", "bSearchDescriptions": false, "filters": { "Type": ["Case"] }, "price": { "eCurrency": 3, "unMax": 500 }, "accessoryFilters": {}, "sort": 3, "direction": 1, "start": 30 }));
    assert!(market::args_of(&Query { app_id: 730, ..Default::default() }).get("sort").is_none(), "Steam's own order");
}

#[test]
fn reads_the_page_of_an_item_of_the_market() {
    let d = |name: &str, commodity: bool| json!({ "market_name": name, "type": "Rifle", "market_bucket_group_id": "G18", "name_color": "d32ce6", "icon_url": "small", "icon_url_large": "", "commodity": commodity, "descriptions": [{ "type": "html", "value": "[container_item index=\"0\"]Phoenix[/container_item] [old]", "color": "9da1a9" }], "tags": [{ "localized_category_name": "Weapon", "localized_tag_name": "AK-47" }] });
    let offer = json!({ "listingid": "34", "strSubtotal": "20,49 €", "description": { "market_name": "Red", "icon_url": "i" }, "asset": { "asset_properties": [{ "propertyid": 1, "int_value": "141" }, { "propertyid": 9, "int_value": "1" }] } });
    let queries = json!([
        asked(json!(["market_item_search", { "appid": 730, "strItemName": "G18" }]), json!({ "pages": [{ "total_count": 1448, "listings": [offer, { "listingid": "0" }] }] })),
        asked(json!(["AssetPropertySchema", 730, "french"]), json!({ "property_schemas": [{ "id": 1, "localized_label": "Pattern" }] })),
        asked(json!(["market", "app_facets", 730]), json!({ "Exterior": { "name": "Exterior", "localized_name": "Apparence", "tags": { "WearCategory0": { "localized_name": "Neuve", "matches": "4" }, "WearCategory4": { "localized_name": "Usée", "matches": "9" }, "WearCategoryNA": { "localized_name": "Aucune", "matches": "9" } } } })),
        asked(json!(["market", "description", 730, "Red (Worn)"]), d("Red (usée)", false)),
        asked(json!(["market", "description", 730, "Red (New)"]), d("Red (neuve)", false)),
        asked(json!(["market", "pricehistory", 730, "Red (New)"]), json!({ "ecurrency": 3, "prices": [{ "time": 100, "price_median": 1.5, "purchases": 4 }] })),
        asked(json!(["market", "orderbook", 730, "Red (New)"]), json!({ "eCurrency": 3, "cBuyOrders": 9, "cSellOrders": 8, "rgCompactBuyOrders": [193, 5], "rgCompactSellOrders": [196, 1, 197, 2] })),
    ]);
    let body = format!("{}<script>x=\"[{{\\\"bucket_id\\\":\\\"Red (New)\\\",\\\"localized_name_inside_group\\\":\\\"Neuve\\\",\\\"strPrice\\\":\\\"€2,00\\\",\\\"filters\\\":[[\\\"Quality\\\",\\\"normal\\\"],[\\\"Exterior\\\",\\\"WearCategory0\\\"]]}}]\"</script>", page(queries));
    let all = answers(&body).unwrap();
    // The address of a group shows its first item.
    let group = market::read_item(&body, &all, 730, "G18").unwrap();
    assert_eq!((group.good.hash_name.as_str(), group.book.is_none(), group.variants.len()), ("Red (Worn)", true, 2));
    let item = market::read_item(&body, &all, 730, "Red (New)").unwrap();
    assert_eq!((item.good.name.as_str(), item.currency, item.history.as_slice()), ("Red (neuve)", 3, [(100, 1.5, 4)].as_slice()));
    assert_eq!(item.lines[0].0, "Phoenix [old]");
    assert_eq!(item.book.unwrap().sell, [(196, 1), (197, 2)]);
    assert_eq!((item.listing.total, item.listing.offers.len()), (1448, 1));
    assert_eq!(item.listing.offers[0].notes, [("Pattern".to_owned(), "141".to_owned())]);
    assert_eq!(item.variants[0], Variant { hash_name: "Red (New)".into(), label: "Neuve".into(), price: "€2,00".into(), quality: "normal".into(), wear: "WearCategory0".into(), filters: vec![("Quality".into(), "normal".into()), ("Exterior".into(), "WearCategory0".into())] });
    // A state that nobody sells has its tab, but leads nowhere.
    assert_eq!((item.variants[1].label.as_str(), item.variants[1].wear.as_str(), item.variants[1].hash_name.as_str()), ("Usée", "WearCategory4", ""));
    // Its offers are asked for under the group, for this state only.
    assert_eq!((item.stall.name.as_str(), item.stall.filters.len(), item.stall.notes.as_slice()), ("G18", 2, [(1, "Pattern".to_owned())].as_slice()));
    let busy: Answers = all.iter().filter(|a| a.0[0] != "market_item_search").cloned().collect();
    assert_eq!(market::read_item(&body, &busy, 730, "Red (New)").unwrap().stall.name, "G18");
    assert!(market::read_item("", &Answers::new(), 730, "x").is_err());
}

/// `WEB_HTML=<folder> cargo test -p client saved_web_pages -- --ignored --nocapture`:
/// what comes out of pages saved from the site under the names used here.
#[test]
#[ignore]
fn saved_web_pages() {
    let dir = std::env::var("WEB_HTML").expect("WEB_HTML");
    let read = |f: &str| std::fs::read_to_string(format!("{dir}/{f}.html")).unwrap();
    let home = read_home(&answers(&read("wsapp")).unwrap(), 255710).unwrap();
    println!("{} | {} | {:?} tags {:?} needs {} | {} {} {} {} {} {}", home.about.name, home.about.title, home.about.picture, home.about.tags.iter().map(|t| (&t.name, t.tags.len(), &t.tags[0])).collect::<Vec<_>>(), home.about.needs.len(), home.week.len(), home.popular.len(), home.subscribed.len(), home.updated.len(), home.newest.len(), home.required.len());
    println!("  {:?}", home.week.iter().take(3).map(|s| (&s.entry.title, &s.author, s.stars, s.votes)).collect::<Vec<_>>());
    let items = read_items(&answers(&read("wsbrowse")).unwrap(), 255710).unwrap();
    for f in ["guides", "guides2"] {
        let g = parse_guides(&read(f), 255710);
        println!("{f}: {} of {} categories {:?} {:?}", g.guides.len(), g.total, g.categories.len(), g.guides.first().map(|g| (&g.entry.title, &g.author, g.stars)));
    }
    println!("{:?}", parse_hub_head(&read("hubpage")));
    println!("browse {} of {} pages {} tags {}", items.items.len(), items.total, items.pages, items.about.tags.len());
    println!("shops {:?}", parse_shops(&read("workshop")).iter().map(|s| (&s.name, s.items, s.new, s.item.is_some())).collect::<Vec<_>>());
    println!("news {:?}", parse_announcements(&read("workshop")).iter().map(|n| (&n.title, &n.when, &n.author, n.comments, n.html.len())).collect::<Vec<_>>());
    let f = parse_forums(&read("disc")).unwrap();
    println!("forums {} {:?} features {} tools {:?}", f.steam.len(), f.steam[0], f.features.len(), f.tools.iter().map(|t| &t.name).collect::<Vec<_>>());
    println!("games {:?}", parse_game_forums(&read("disc2")).iter().map(|g| (&g.name, g.topics, g.newest.len())).collect::<Vec<_>>());
    let front = market::read_front(&answers(&read("market")).unwrap()).unwrap();
    println!("market {:?} shelves {:?} community {}", front.games.iter().map(|g| &g.name).collect::<Vec<_>>(), front.shelves.iter().map(|s| (&s[0].game, s.len(), &s[0].name, &s[0].price)).collect::<Vec<_>>(), front.community.len());
    for (file, app, name) in [("commodity", 440, "Mann Co. Supply Crate Key"), ("listing", 730, "G1807209A023004"), ("ak", 730, "AK-47 | Redline (Field-Tested)")] {
        let body = read(file);
        let i = market::read_item(&body, &answers(&body).unwrap(), app, name).unwrap();
        println!("{} ({}) commodity {} history {} book {:?} offers {} of {} variants {:?} lines {:?}", i.good.name, i.good.game, i.commodity, i.history.len(), i.book.map(|b| (b.sellers, b.buyers, b.sell[0], b.buy[0])), i.listing.offers.len(), i.listing.total, i.variants, i.lines);
        println!("  {:?}", i.listing.offers.first());
        println!("  {:?}", i.stall);
    }
}
