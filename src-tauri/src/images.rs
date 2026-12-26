//! Image bytes for the images the renderer copies to the clipboard.

use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64;

/// Raw image bytes from a data URL or an HTTP(S) URL.
pub async fn image_bytes(client: &reqwest::Client, source: &str) -> Result<Vec<u8>, String> {
    let source = source.trim();
    if source.is_empty() {
        return Err("image URL is required".into());
    }
    if source.len() > 11 && source[..11].eq_ignore_ascii_case("data:image/") {
        let (_, payload) = source.split_once(',').ok_or("image data is empty")?;
        return BASE64
            .decode(payload.trim())
            .map_err(|_| "image data is empty".to_owned());
    }
    let response = client
        .get(source)
        .send()
        .await
        .map_err(|error| error.to_string())?;
    if !response.status().is_success() {
        return Err(format!(
            "image download failed: {}",
            response.status().as_u16()
        ));
    }
    response
        .bytes()
        .await
        .map(|bytes| bytes.to_vec())
        .map_err(|error| error.to_string())
}
