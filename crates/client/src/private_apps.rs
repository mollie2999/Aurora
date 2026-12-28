//! Games marked as private: Steam hides them, and playing them, from
//! everybody else. The list lives on the account, not on this computer.

use model::AppId;
use net::Connection;
use proto::webui::*;

/// The games marked as private.
pub(crate) async fn list(conn: &Connection) -> Result<Vec<AppId>, String> {
    let r: CAccountPrivateAppsGetPrivateAppListResponse =
        conn.call("AccountPrivateApps.GetPrivateAppList#1", &CAccountPrivateAppsGetPrivateAppListRequest {}).await.map_err(|e| e.to_string())?;
    Ok(ids(r.private_apps))
}

/// Mark games as private, or take the mark off.
pub(crate) async fn set(conn: &Connection, apps: &[AppId], private: bool) -> Result<(), String> {
    let _: CAccountPrivateAppsToggleAppPrivacyResponse =
        conn.call("AccountPrivateApps.ToggleAppPrivacy#1", &request(apps, private)).await.map_err(|e| e.to_string())?;
    Ok(())
}

fn request(apps: &[AppId], private: bool) -> CAccountPrivateAppsToggleAppPrivacyRequest {
    CAccountPrivateAppsToggleAppPrivacyRequest { appids: apps.iter().map(|id| *id as i32).collect(), private: Some(private) }
}

/// Steam sends app ids as signed numbers here.
pub(crate) fn ids(list: Option<CAccountPrivateAppList>) -> Vec<AppId> {
    list.map(|l| l.appids.into_iter().map(|id| id as AppId).collect()).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use proto::Message;

    // Built by hand from the field numbers and types in Steam's own interface.
    #[test]
    fn change_is_written_the_way_steam_writes_it() {
        assert_eq!(request(&[620, 1145360], true).encode_to_vec(), [0x08, 0xec, 0x04, 0x08, 0x90, 0xf4, 0x45, 0x10, 0x01]);
        // Taking the mark off says so: a missing field would not.
        assert_eq!(request(&[620], false).encode_to_vec(), [0x08, 0xec, 0x04, 0x10, 0x00]);
    }

    #[test]
    fn list_is_read_packed_or_not() {
        let read = |bytes: &[u8]| ids(CAccountPrivateAppsGetPrivateAppListResponse::decode(bytes).unwrap().private_apps);
        assert_eq!(read(&[0x0a, 0x07, 0x08, 0xec, 0x04, 0x08, 0x90, 0xf4, 0x45]), [620, 1145360]);
        assert_eq!(read(&[0x0a, 0x07, 0x0a, 0x05, 0xec, 0x04, 0x90, 0xf4, 0x45]), [620, 1145360]);
        // No game is private: Steam may leave the list out.
        assert_eq!(read(&[]), [0; 0]);
        assert_eq!(read(&[0x0a, 0x00]), [0; 0]);
        // Above 2^31, a non-Steam id would come back as the same number.
        assert_eq!(ids(Some(CAccountPrivateAppList { appids: request(&[4_000_000_000], true).appids })), [4_000_000_000]);
    }

    #[test]
    fn change_notice_carries_the_whole_list() {
        let n = CAccountPrivateAppsClientNotifyPrivateAppListChangedNotification::decode(&[0x0a, 0x03, 0x08, 0xec, 0x04][..]).unwrap();
        assert_eq!(ids(n.private_apps), [620]);
    }
}
