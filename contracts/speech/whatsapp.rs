//! WhatsApp media access. Both callers supply an already-authorized phone and credential.
use serde_json::Value;
const GRAPH: &str = "https://graph.facebook.com/v25.0";
pub const LIMIT: usize = 16 * 1024 * 1024;

fn valid(id: &str) -> bool {
    !id.is_empty() && id.len() <= 32 && id.bytes().all(|b| b.is_ascii_digit())
}

fn client() -> Option<reqwest::Client> {
    reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(std::time::Duration::from_secs(45))
        .build()
        .ok()
}

fn media_url(raw: &str) -> Option<reqwest::Url> {
    let url = reqwest::Url::parse(raw).ok()?;
    (url.scheme() == "https"
        && url.host_str() == Some("lookaside.fbsbx.com")
        && url.port().is_none()
        && url.username().is_empty()
        && url.password().is_none()
        && url.path().starts_with("/whatsapp_business/"))
    .then_some(url)
}

pub async fn download(phone: &str, id: &str, token: &str) -> Option<Vec<u8>> {
    if !valid(phone) || !valid(id) {
        return None;
    }
    let client = client()?;
    let meta: Value = client
        .get(format!("{GRAPH}/{id}"))
        .query(&[("phone_number_id", phone)])
        .bearer_auth(token)
        .send()
        .await
        .ok()?
        .error_for_status()
        .ok()?
        .json()
        .await
        .ok()?;
    if meta["id"].as_str()? != id || meta["mime_type"].as_str()?.split(';').next()? != "audio/ogg" {
        return None;
    }
    let mut res = client
        .get(media_url(meta["url"].as_str()?)?)
        .bearer_auth(token)
        .send()
        .await
        .ok()?
        .error_for_status()
        .ok()?;
    let mut bytes = Vec::new();
    while let Some(chunk) = res.chunk().await.ok()? {
        if bytes.len() + chunk.len() > LIMIT {
            return None;
        }
        bytes.extend_from_slice(&chunk);
    }
    bytes.starts_with(b"OggS").then_some(bytes)
}

pub async fn upload(phone: &str, token: &str, clip: &[u8]) -> Option<String> {
    if !valid(phone)
        || clip.len() > LIMIT
        || !clip.starts_with(b"OggS")
        || !clip[..clip.len().min(128)]
            .windows(8)
            .any(|w| w == b"OpusHead")
    {
        return None;
    }
    let b = format!("speech-{}", uuid::Uuid::new_v4().simple());
    let mut multipart = format!("--{b}\r\nContent-Disposition: form-data; name=\"messaging_product\"\r\n\r\nwhatsapp\r\n--{b}\r\nContent-Disposition: form-data; name=\"type\"\r\n\r\naudio/ogg\r\n--{b}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"reply.ogg\"\r\nContent-Type: audio/ogg\r\n\r\n").into_bytes();
    multipart.extend_from_slice(clip);
    multipart.extend_from_slice(format!("\r\n--{b}--\r\n").as_bytes());
    let result: Value = client()?
        .post(format!("{GRAPH}/{phone}/media"))
        .bearer_auth(token)
        .header("Content-Type", format!("multipart/form-data; boundary={b}"))
        .body(multipart)
        .send()
        .await
        .ok()?
        .error_for_status()
        .ok()?
        .json()
        .await
        .ok()?;
    result["id"]
        .as_str()
        .filter(|id| valid(id))
        .map(str::to_owned)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn media_scope() {
        assert!(valid("123456"));
        assert!(!valid("123?other=4"));
        assert!(media_url("https://lookaside.fbsbx.com/whatsapp_business/attachments/a").is_some());
        assert!(
            media_url("https://lookaside.fbsbx.com.attacker.test/whatsapp_business/a").is_none()
        );
        assert!(media_url("http://lookaside.fbsbx.com/whatsapp_business/a").is_none());
    }
}
