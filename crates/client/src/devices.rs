//! The devices signed in to the account: each has a refresh token of its own,
//! which Steam lists with the place and the time it was used. Taking a token
//! back signs that device out.
//!
//! Nobody has tried this with a real account yet. The definition of
//! `RevokeRefreshToken` has a field for a signature, which only the Steam
//! Mobile authenticator could make: Steam may refuse without one.

use model::{DeviceKind, DeviceUse, SignedInDevice};
use net::Connection;
use proto::c_authentication_refresh_token_enumerate_response::TokenUsageEvent;
use proto::*;

/// This device first, then the one that was used last.
pub(crate) async fn list(conn: &Connection) -> Result<Vec<SignedInDevice>, String> {
    conn.call("Authentication.EnumerateTokens#1", &CAuthenticationRefreshTokenEnumerateRequest::default()).await.map(devices).map_err(|e| e.to_string())
}

pub(crate) async fn sign_out(conn: &Connection, id: u64) -> Result<(), String> {
    let _: CAuthenticationRefreshTokenRevokeResponse = conn.call("Authentication.RevokeRefreshToken#1", &revoke(id)).await.map_err(|e| e.to_string())?;
    Ok(())
}

fn revoke(id: u64) -> CAuthenticationRefreshTokenRevokeRequest {
    let action = EAuthTokenRevokeAction::KEAuthTokenRevokePermanent as i32;
    CAuthenticationRefreshTokenRevokeRequest { token_id: Some(id), revoke_action: Some(action), ..Default::default() }
}

fn devices(r: CAuthenticationRefreshTokenEnumerateResponse) -> Vec<SignedInDevice> {
    let this = r.requesting_token.filter(|id| *id != 0);
    let mut list: Vec<_> = r
        .refresh_tokens
        .iter()
        .map(|t| SignedInDevice {
            id: t.token_id(),
            name: t.token_description().trim().to_string(),
            kind: match t.platform_type() {
                EAuthTokenPlatformType::KEAuthTokenPlatformTypeSteamClient => DeviceKind::Client,
                EAuthTokenPlatformType::KEAuthTokenPlatformTypeWebBrowser => DeviceKind::Browser,
                EAuthTokenPlatformType::KEAuthTokenPlatformTypeMobileApp => DeviceKind::Mobile,
                EAuthTokenPlatformType::KEAuthTokenPlatformTypeUnknown => DeviceKind::Unknown,
            },
            this: Some(t.token_id()) == this,
            first_seen: t.first_seen.as_ref().and_then(used),
            // Without a use of its own there is the day the token was renewed.
            last_seen: t.last_seen.as_ref().and_then(used).or_else(|| at(t.time_updated(), String::new())),
        })
        .collect();
    list.sort_by_key(|d| (!d.this, std::cmp::Reverse(d.last_seen.as_ref().map(|u| u.time))));
    list
}

/// The network address that comes with it stays out: the list does not show it.
fn used(event: &TokenUsageEvent) -> Option<DeviceUse> {
    let place: Vec<_> = [event.city(), event.state(), event.country()].into_iter().map(str::trim).filter(|s| !s.is_empty()).collect();
    at(event.time(), place.join(", "))
}

fn at(time: u32, place: String) -> Option<DeviceUse> {
    (time != 0).then(|| DeviceUse { time: time.into(), place })
}

#[cfg(test)]
mod tests {
    use super::*;
    use proto::c_authentication_refresh_token_enumerate_response::RefreshTokenDescription;

    #[test]
    fn this_device_comes_first_and_then_the_latest() {
        let use_of = |time, city: &str, country: &str| Some(TokenUsageEvent { time: Some(time), city: Some(city.into()), country: Some(country.into()), ..Default::default() });
        let token = |id, name: &str, platform: i32, last_seen| RefreshTokenDescription {
            token_id: Some(id),
            token_description: Some(name.into()),
            platform_type: Some(platform),
            last_seen,
            time_updated: Some(50),
            ..Default::default()
        };
        let mut answer = CAuthenticationRefreshTokenEnumerateResponse {
            refresh_tokens: vec![token(1, "Phone", 3, use_of(100, "Lyon", "FR")), token(2, " Aurora ", 1, use_of(70, "", "FR")), token(3, "Firefox", 2, None), token(4, "", 9, use_of(200, "", ""))],
            requesting_token: Some(2),
        };
        let list = devices(answer.clone());
        assert_eq!(list.iter().map(|d| (d.id, d.this)).collect::<Vec<_>>(), [(2, true), (4, false), (1, false), (3, false)]);
        assert_eq!((list[0].name.as_str(), list[0].kind, list[1].kind, list[3].kind), ("Aurora", DeviceKind::Client, DeviceKind::Unknown, DeviceKind::Browser));
        assert_eq!(list[2].last_seen, Some(DeviceUse { time: 100, place: "Lyon, FR".into() }));
        assert_eq!(list[0].last_seen.as_ref().unwrap().place, "FR");
        assert_eq!(list[3].last_seen.as_ref().unwrap().time, 50, "never seen in use");
        // Steam does not say which one asks: then none is marked.
        for unknown in [None, Some(0)] {
            answer.requesting_token = unknown;
            assert!(devices(answer.clone()).iter().all(|d| !d.this));
        }
    }

    #[test]
    fn a_device_is_signed_out_for_good_by_its_number() {
        // Field 1 is fixed64, field 3 the action.
        assert_eq!(revoke(0x0102030405060708).encode_to_vec(), [0x09, 8, 7, 6, 5, 4, 3, 2, 1, 0x18, 1]);
    }
}
