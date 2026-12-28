//! The license agreements of a game: which of them the player still has to
//! accept, and their text. As in Steam an answer holds for one version of an
//! agreement. What was accepted in the official client counts too.

use model::{Agreement, OwnedApp, SteamId};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// The text of an agreement, in Steam's markup.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Text {
    pub content: String,
    /// The language it is in, as Steam writes it ("french").
    pub eula_lang: String,
    /// The languages there are.
    pub rg_languages: Vec<String>,
}

fn file(me: SteamId) -> PathBuf {
    crate::store::config_dir().join(format!("agreements-{me}.json"))
}

fn read(file: &Path) -> HashMap<String, u32> {
    std::fs::read_to_string(file).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
}

/// The agreements of `app` that this account has to accept before it can play
/// from `country` (two letters; empty while it is not known).
pub(crate) fn waiting(app: &OwnedApp, me: SteamId, steam_root: Option<&Path>, country: &str) -> Vec<Agreement> {
    if app.agreements.is_empty() {
        return Vec::new();
    }
    let steams = steam_root.map(|root| local::accepted_agreements(root, model::account_id(me))).unwrap_or_default();
    left(&app.agreements, country, &[read(&file(me)), steams])
}

fn left(all: &[Agreement], country: &str, accepted: &[HashMap<String, u32>]) -> Vec<Agreement> {
    let here = |a: &Agreement| a.countries.is_empty() || country.is_empty() || a.countries.iter().any(|c| c.eq_ignore_ascii_case(country));
    let done = |a: &Agreement| accepted.iter().any(|list| list.get(&a.id).is_some_and(|version| *version >= a.version));
    all.iter().filter(|a| here(a) && !done(a)).cloned().collect()
}

pub(crate) fn accept(me: SteamId, id: String, version: u32) {
    let file = file(me);
    let mut accepted = read(&file);
    accepted.insert(id, version);
    let text = serde_json::to_string_pretty(&accepted).unwrap_or_default();
    if let Err(e) = std::fs::create_dir_all(crate::store::config_dir()).and_then(|()| std::fs::write(&file, text)) {
        tracing::warn!("an accepted agreement was not saved: {e}");
    }
}

/// `language` as Steam writes it. Without a translation Steam answers in English.
pub(crate) async fn text(url: &str, language: &str) -> Result<Text, String> {
    let mut url = reqwest::Url::parse(url).map_err(|e| e.to_string())?;
    if url.host_str() != Some("store.steampowered.com") || url.set_scheme("https").is_err() {
        return Err("not an agreement of Steam".into());
    }
    url.query_pairs_mut().append_pair("eulaLang", language).append_pair("json", "1");
    let answer = crate::http().get(url).timeout(std::time::Duration::from_secs(20)).send().await.and_then(|r| r.error_for_status()).map_err(|e| e.to_string())?;
    let text: Text = answer.json().await.map_err(|e| e.to_string())?;
    if text.content.trim().is_empty() { Err("Steam sent no text".into()) } else { Ok(text) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_agreement_is_asked_for_once_per_version_and_only_where_it_holds() {
        let agreement = |id: &str, version, countries: &[&str]| Agreement { id: id.into(), url: String::new(), version, countries: countries.iter().map(|c| c.to_string()).collect() };
        let all = [agreement("1_eula_0", 0, &[]), agreement("1_eula_1", 2, &["US", "CA"]), agreement("1_eula_2", 3, &["JP"])];
        let ids = |country: &str, accepted: &[(&str, u32)]| {
            let accepted = accepted.iter().map(|(id, version)| (id.to_string(), *version)).collect();
            left(&all, country, &[HashMap::new(), accepted]).into_iter().map(|a| a.id).collect::<Vec<_>>()
        };
        assert_eq!(ids("FR", &[]), ["1_eula_0"]);
        assert_eq!(ids("ca", &[]), ["1_eula_0", "1_eula_1"]);
        assert_eq!(ids("US", &[("1_eula_0", 0), ("1_eula_1", 1)]), ["1_eula_1"], "a newer version");
        assert_eq!(ids("US", &[("1_eula_0", 0), ("1_eula_1", 2)]), [""; 0]);
        assert_eq!(ids("", &[]).len(), 3);
    }

    #[test]
    fn an_answer_is_kept_for_the_account() {
        let me = 76561190000000000 + u64::from(std::process::id());
        let app = OwnedApp { agreements: vec![Agreement { id: "7_eula_0".into(), version: 4, ..Default::default() }], ..Default::default() };
        assert_eq!(waiting(&app, me, None, "FR").len(), 1);
        accept(me, "7_eula_0".into(), 4);
        assert!(waiting(&app, me, None, "FR").is_empty());
        assert_eq!(waiting(&app, me + 1, None, "FR").len(), 1);
        let _ = std::fs::remove_file(file(me));
    }

    #[test]
    fn the_answer_of_the_store_is_read() {
        let text: Text = serde_json::from_str(r#"{"title": "CLUF", "content": "[b]Premier[/b]", "eulaLang": "french", "rgLanguages": ["english", "french"]}"#).unwrap();
        assert_eq!((text.eula_lang.as_str(), text.rg_languages.len(), text.content.as_str()), ("french", 2, "[b]Premier[/b]"));
    }
}
