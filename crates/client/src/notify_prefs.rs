//! Where the account wants its notifications: the choices of Steam's settings
//! for the bell, the pop-ups, the mobile app and email. They live on the
//! account, so the official client follows them too.

use model::{EmailKind, EmailOptOut, NotifyPrefs};
use net::Connection;
use proto::webui::*;

/// The places of every kind that Steam knows for this account.
pub(crate) async fn list(conn: &Connection) -> Result<NotifyPrefs, String> {
    let r: CSteamNotificationGetPreferencesResponse =
        conn.call("SteamNotification.GetPreferences#1", &CSteamNotificationGetPreferencesRequest {}).await.map_err(|e| e.to_string())?;
    Ok(read(&r.preferences))
}

/// Steam takes the whole list, as its own client sends it.
pub(crate) async fn set(conn: &Connection, prefs: &NotifyPrefs) -> Result<(), String> {
    let preferences = prefs.0.iter().map(|p| SteamNotificationPreference { notification_type: Some(p.0), notification_targets: Some(p.1) }).collect();
    let _: CSteamNotificationSetPreferencesResponse =
        conn.call("SteamNotification.SetPreferences#1", &CSteamNotificationSetPreferencesRequest { preferences }).await.map_err(|e| e.to_string())?;
    Ok(())
}

pub(crate) fn read(preferences: &[SteamNotificationPreference]) -> NotifyPrefs {
    NotifyPrefs(preferences.iter().map(|p| (p.notification_type(), p.notification_targets())).collect())
}

/// Reads and writes the same fields of two messages.
macro_rules! emails {
    ($($field:ident = $kind:ident),+ $(,)?) => {
        fn read_emails(r: &CUserAccountGetOptOutEmailOptionsResponse) -> EmailOptOut {
            let kinds = [$((r.$field.unwrap_or_default(), EmailKind::$kind)),+];
            EmailOptOut { all: r.opt_out_all(), kinds: kinds.into_iter().filter(|k| k.0).map(|k| k.1).collect() }
        }

        fn write_emails(out: &EmailOptOut) -> CUserAccountSetOptOutEmailOptionsRequest {
            CUserAccountSetOptOutEmailOptionsRequest {
                opt_out_token: None,
                opt_out_all: Some(out.all),
                $($field: Some(out.kinds.contains(&EmailKind::$kind)),)+
                // Steam's client offers no choice for these three and always sends them so.
                opt_out_greenlight_releases: Some(true),
                opt_out_next_fest_starts: Some(true),
                opt_out_theme_sale_starts: Some(true),
            }
        }
    };
}

emails! {
    opt_out_wishlist_sales = WishlistSale,
    opt_out_seasonal_promo = SeasonalPromo,
    opt_out_wishlist_releases = WishlistRelease,
    opt_out_curator_connect = CuratorConnect,
    opt_out_creator_home_releases = CreatorRelease,
    opt_out_in_library_events = LibraryEvent,
    opt_out_loyalty_awards_received = Award,
    opt_out_partner_messages = PartnerMessage,
    opt_out_year_in_review = YearInReview,
    opt_out_wishlist_demo_releases = WishlistDemo,
    opt_out_creator_home_demo_releases = CreatorDemo,
    opt_out_season_pass_ship = SeasonPass,
    opt_out_roadmap_ship = Roadmap,
}

pub(crate) async fn emails(conn: &Connection) -> Result<EmailOptOut, String> {
    conn.call("UserAccount.GetOptOutEmailOptions#1", &CUserAccountGetOptOutEmailOptionsRequest::default()).await.map(|r| read_emails(&r)).map_err(|e| e.to_string())
}

pub(crate) async fn set_emails(conn: &Connection, out: &EmailOptOut) -> Result<(), String> {
    let _: CUserAccountSetOptOutEmailOptionsResponse = conn.call("UserAccount.SetOptOutEmailOptions#1", &write_emails(out)).await.map_err(|e| e.to_string())?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use proto::Message;

    #[test]
    fn a_place_is_turned_on_with_the_feed_and_off_alone() {
        let mut prefs = NotifyPrefs(vec![(2, 0), (4, 1), (99, 5)]);
        assert!(prefs.toggle(2, NotifyPrefs::TOAST));
        assert_eq!(prefs.targets(2), Some(9), "a pop-up is in the feed too");
        assert!(prefs.toggle(2, NotifyPrefs::FEED));
        assert_eq!(prefs.targets(2), Some(9), "and stays there");
        assert!(prefs.toggle(4, NotifyPrefs::FEED));
        assert_eq!(prefs.targets(4), Some(0));
        assert!(!prefs.toggle(3, NotifyPrefs::FEED), "Steam did not name it");
        // A kind Aurora does not know goes back as it came.
        assert_eq!(prefs.0.last(), Some(&(99, 5)));
    }

    // Built by hand from the field numbers in the interface files of the Steam client.
    #[test]
    fn choices_are_read_and_written_as_steam_does() {
        let r = CSteamNotificationGetPreferencesResponse::decode(&[0x0a, 0x04, 0x08, 0x02, 0x10, 0x0b, 0x0a, 0x04, 0x08, 0x04, 0x10, 0x00][..]).unwrap();
        assert_eq!(read(&r.preferences), NotifyPrefs(vec![(2, 11), (4, 0)]));

        // Field 4 is the seasonal sale, 20 the roadmap.
        let r = CUserAccountGetOptOutEmailOptionsResponse::decode(&[0x20, 0x01, 0xa0, 0x01, 0x01][..]).unwrap();
        let out = read_emails(&r);
        assert_eq!(out, EmailOptOut { all: false, kinds: [EmailKind::SeasonalPromo, EmailKind::Roadmap].into() });
        let sent = write_emails(&out);
        assert_eq!((sent.opt_out_seasonal_promo, sent.opt_out_roadmap_ship, sent.opt_out_wishlist_sales), (Some(true), Some(true), Some(false)));
        assert_eq!((sent.opt_out_all, sent.opt_out_next_fest_starts), (Some(false), Some(true)));
    }
}
