//! Steam Chat's begin, cloud upload, and commit flow. The commit delivers the
//! image to the conversation, so it must not be followed by a text message.

use std::io::{Cursor, Read};
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use image::{ImageFormat, ImageReader};
use model::{SteamId, steam_id_to_account};
use proto::{CEconGetTradeOfferAccessTokenRequest, CEconGetTradeOfferAccessTokenResponse};
use reqwest::{Response, StatusCode, header, multipart::Form};
use serde::{Deserialize, Deserializer};

use crate::{ChatRecipient, market::Web};

pub(crate) const HOST: &str = "steam-chat.com";
const ORIGIN: &str = "https://steam-chat.com";
const CHAT_REFERER: &str = "https://steam-chat.com/chat/";
const MAX_IMAGE_BYTES: usize = 30 * 1024 * 1024;

/// A picture for a chat, as it goes to Steam.
#[derive(Clone)]
pub struct ChatPicture {
    pub bytes: Arc<[u8]>,
    /// The name of its file.
    pub name: String,
    pub size: (u32, u32),
    pub(crate) mime: &'static str,
}

impl std::fmt::Debug for ChatPicture {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "ChatPicture({:?}, {} bytes)", self.name, self.bytes.len())
    }
}

impl ChatPicture {
    /// One sentence for every way in which a file is no good picture. The cause is
    /// for the log: it comes from the system or a decoder, in English.
    pub fn unreadable(cause: impl std::fmt::Display) -> String {
        tracing::warn!("picture for a chat: {cause}");
        "This picture can't be read.".into()
    }

    /// A picture file. Steam's chat takes four formats, up to 30 MiB.
    pub fn open(path: &Path) -> Result<Self, String> {
        let mut bytes = Vec::new();
        let file = std::fs::File::open(path).map_err(Self::unreadable)?;
        file.take((MAX_IMAGE_BYTES + 1) as u64).read_to_end(&mut bytes).map_err(Self::unreadable)?;
        Self::new(bytes, path.file_name().and_then(|name| name.to_str()).unwrap_or("image"))
    }

    /// The newest screenshot on this computer, of Steam or of Aurora.
    pub fn last_screenshot(steam_root: Option<&Path>, me: SteamId) -> Result<Self, String> {
        let last = crate::ingame::last_screenshot(steam_root, steam_id_to_account(me)).ok_or("No local screenshots found.")?;
        Self::open(&last.path)
    }

    pub fn new(bytes: Vec<u8>, name: &str) -> Result<Self, String> {
        if bytes.len() > MAX_IMAGE_BYTES {
            return Err("Steam Chat images can be up to 30 MiB.".into());
        }
        let reader = ImageReader::new(Cursor::new(&bytes)).with_guessed_format().map_err(Self::unreadable)?;
        let mime = match reader.format() {
            Some(ImageFormat::Png) => "image/png",
            Some(ImageFormat::Jpeg) => "image/jpeg",
            Some(ImageFormat::Gif) => "image/gif",
            Some(ImageFormat::WebP) => "image/webp",
            _ => return Err("Choose a PNG, JPEG, GIF, or WebP image.".into()),
        };
        let size = reader.into_dimensions().map_err(Self::unreadable)?;
        let name = name.chars().filter(|c| !c.is_control()).take(160).collect();
        Ok(Self { bytes: bytes.into(), name, size, mime })
    }
}

/// What stands in both forms of an upload.
struct Upload<'a> {
    picture: &'a ChatPicture,
    file_id: String,
}

impl Upload<'_> {
    fn form(&self, web: &Web, language: &str) -> Form {
        Form::new()
            .text("sessionid", web.session_id.clone())
            .text("l", language.to_owned())
            .text("file_name", format!("{}_{}", self.file_id, self.picture.name))
            .text("file_sha", self.file_id.clone())
            .text("file_type", self.picture.mime)
            .text("file_image_width", self.picture.size.0.to_string())
            .text("file_image_height", self.picture.size.1.to_string())
    }
}

#[derive(Deserialize)]
struct Begin {
    result: UploadTarget,
    timestamp: serde_json::Value,
    hmac: String,
}

#[derive(Deserialize)]
struct UploadTarget {
    #[serde(deserialize_with = "upload_https")]
    use_https: bool,
    url_host: String,
    url_path: String,
    ugcid: serde_json::Value,
    request_headers: Vec<UploadHeader>,
}

#[derive(Deserialize)]
struct UploadHeader {
    name: String,
    value: String,
}

fn upload_https<'de, D: Deserializer<'de>>(deserializer: D) -> Result<bool, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Flag {
        Bool(bool),
        Number(u8),
    }

    match Flag::deserialize(deserializer)? {
        Flag::Bool(flag) => Ok(flag),
        Flag::Number(0) => Ok(false),
        Flag::Number(1) => Ok(true),
        Flag::Number(_) => Err(serde::de::Error::custom("invalid Steam HTTPS flag")),
    }
}

fn decimal(value: &serde_json::Value) -> Result<String, String> {
    let number = match value {
        serde_json::Value::String(s) => s.parse::<u64>().ok(),
        serde_json::Value::Number(n) => n.as_u64(),
        _ => None,
    };
    number
        .map(|n| n.to_string())
        .ok_or("Invalid upload metadata from Steam.".into())
}

/// `spoiler`: it stays hidden until the pointer is over it.
pub(crate) async fn upload(
    web: &Web,
    recipient: ChatRecipient,
    picture: &ChatPicture,
    spoiler: bool,
) -> Result<(), String> {
    let image = Upload { picture, file_id: auth::random_hex(20) };
    let size = picture.bytes.len();
    let response = web
        .http
        .post(format!("{ORIGIN}/chat/beginfileupload/"))
        .header(header::ORIGIN, ORIGIN)
        .header(header::REFERER, CHAT_REFERER)
        .query(&[("l", "english")])
        .multipart(
            image
                .form(web, "english")
                .text("file_size", size.to_string()),
        )
        .send()
        .await
        .map_err(|_| "Couldn't contact Steam Chat.")?;
    let begin = begin_details(response).await?;

    let ugcid = decimal(&begin.result.ugcid)?;
    let timestamp = decimal(&begin.timestamp)?;
    let sent = put_image(&begin.result, picture.bytes.to_vec()).await;
    let commit = image
        .form(web, "english")
        .text("success", if sent.is_ok() { "1" } else { "0" })
        .text("ugcid", ugcid)
        .text("timestamp", timestamp)
        .text("hmac", begin.hmac)
        .text("spoiler", if spoiler { "1" } else { "0" });
    let commit = match recipient {
        ChatRecipient::Friend(to) => commit.text("friend_steamid", to.to_string()),
        ChatRecipient::Group { group_id, chat_id } => commit
            .text("chat_group_id", group_id.to_string())
            .text("chat_id", chat_id.to_string()),
    };
    let response = web
        .http
        .post(format!("{ORIGIN}/chat/commitfileupload/"))
        .header(header::ORIGIN, ORIGIN)
        .header(header::REFERER, CHAT_REFERER)
        .multipart(commit)
        .send()
        .await;
    sent?;
    let response = response.map_err(|_| "Couldn't confirm the attachment with Steam Chat.")?;
    if !response.status().is_success() {
        return Err(format!("Steam Chat couldn't deliver the attachment ({}).", response.status()));
    }
    if let Ok(body) = response.json::<serde_json::Value>().await {
        if matches!(body.get("success"), Some(result) if result == false || result == 0) {
            return Err("Steam Chat rejected the attachment.".into());
        }
    }
    Ok(())
}

async fn begin_details(response: Response) -> Result<Begin, String> {
    let status = response.status();
    if matches!(status, StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN) {
        return Err(format!(
            "Steam Chat rejected the upload session ({status})."
        ));
    }
    if !status.is_success() {
        return Err(format!("Steam Chat couldn't start the upload ({status})."));
    }
    response
        .json()
        .await
        .map_err(|_| "Steam Chat returned an invalid upload response.".into())
}

async fn put_image(target: &UploadTarget, bytes: Vec<u8>) -> Result<(), String> {
    if !target.use_https
        || target.url_host.contains(['/', '\\', '?', '#', '@'])
        || !target.url_path.starts_with('/')
    {
        return Err("Steam Chat returned an invalid storage URL.".into());
    }
    let url = reqwest::Url::parse(&format!("https://{}{}", target.url_host, target.url_path))
        .map_err(|_| "Steam Chat returned an invalid storage URL.")?;
    // Storage uses its own signed headers. Keep it separate from the Steam login session.
    let storage = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(120))
        .build()
        .map_err(|_| "Couldn't upload the image to Steam storage.")?;
    let mut request = storage.put(url).body(bytes);
    for h in &target.request_headers {
        if !h.name.eq_ignore_ascii_case("host") && !h.name.eq_ignore_ascii_case("content-length") {
            request = request.header(h.name.as_str(), h.value.as_str());
        }
    }
    let response = request
        .send()
        .await
        .map_err(|_| "Couldn't upload the image to Steam storage.")?;
    if !response.status().is_success() {
        return Err(format!(
            "Steam storage rejected the upload ({}).",
            response.status()
        ));
    }
    Ok(())
}

pub(crate) async fn trade_offer_url(conn: &net::Connection, me: SteamId) -> Result<String, String> {
    let response: CEconGetTradeOfferAccessTokenResponse = conn
        .call(
            "Econ.GetTradeOfferAccessToken#1",
            &CEconGetTradeOfferAccessTokenRequest::default(),
        )
        .await
        .map_err(|e| e.to_string())?;
    let token = response.trade_offer_access_token();
    if token.is_empty() {
        return Err("Steam didn't return a trade offer token.".into());
    }
    Ok(format!(
        "https://steamcommunity.com/tradeoffer/new/?partner={}&token={}",
        steam_id_to_account(me),
        crate::market::encode(token),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_large_steam_upload_ids_exact() {
        assert_eq!(
            decimal(&serde_json::json!("18446744073709551615")).unwrap(),
            "18446744073709551615"
        );
        assert_eq!(
            decimal(&serde_json::json!(u64::MAX)).unwrap(),
            "18446744073709551615"
        );
        assert!(decimal(&serde_json::json!(1.5)).is_err());
    }

    #[test]
    fn accepts_boolean_and_numeric_upload_https_flags() {
        for flag in [serde_json::json!(true), serde_json::json!(1)] {
            let begin: Begin = serde_json::from_value(serde_json::json!({
                "result": {
                    "use_https": flag,
                    "url_host": "storage.example",
                    "url_path": "/image",
                    "ugcid": "18446744073709551615",
                    "request_headers": [{"name": "content-type", "value": "image/png"}]
                },
                "timestamp": 123,
                "hmac": "signature"
            }))
            .unwrap();

            assert!(begin.result.use_https);
            assert_eq!(decimal(&begin.result.ugcid).unwrap(), u64::MAX.to_string());
        }
    }

    #[test]
    fn detects_gif_from_bytes_regardless_of_name() {
        let mut encoded = Vec::new();
        image::codecs::gif::GifEncoder::new(&mut encoded)
            .encode(&[0, 0, 0, 255], 1, 1, image::ExtendedColorType::Rgba8)
            .unwrap();
        let image = ChatPicture::new(encoded.clone(), "te\nst.png").unwrap();
        assert_eq!((image.mime, image.size, &image.name[..]), ("image/gif", (1, 1), "test.png"));
        assert_eq!(image.bytes[..], encoded);
        assert!(ChatPicture::new(b"not an image".to_vec(), "test.png").is_err());
        assert!(ChatPicture::new(vec![0; MAX_IMAGE_BYTES + 1], "test.png").is_err());
        // What the system or a decoder says is not shown.
        let error = |picture: Result<ChatPicture, String>| picture.unwrap_err();
        assert_eq!(error(ChatPicture::open(Path::new("/nonexistent/a.png"))), "This picture can't be read.");
        assert_eq!(error(ChatPicture::new(b"\x89PNG\r\n\x1a\n\0\0".to_vec(), "cut.png")), "This picture can't be read.");
    }
}
