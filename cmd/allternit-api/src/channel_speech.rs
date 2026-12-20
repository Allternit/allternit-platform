//! Opt-in speech on the account runtime. Never read chat credentials or use a hosted fallback.
use crate::channel_files::ChannelFile;
use std::{process::Stdio, time::Duration};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

#[derive(PartialEq, Debug, Clone, Copy)]
pub enum Mode {
    Off,
    Text,
    Notes,
    Always,
}

fn select(config: &str, binding: &str) -> Mode {
    if binding.is_empty() {
        return Mode::Off;
    }
    let Ok(serde_json::Value::Object(entries)) = serde_json::from_str(config) else {
        return Mode::Off;
    };
    match entries.get(binding).and_then(|v| v.as_str()) {
        Some("text") => Mode::Text,
        Some("notes") => Mode::Notes,
        Some("always") => Mode::Always,
        _ => Mode::Off,
    }
}

pub fn mode(binding: &crate::channel_gateway::BindingRow) -> Mode {
    let setting = match binding.provider.as_str() {
        "telegram" => "ALLTERNIT_TELEGRAM_SPEECH",
        "discord" => "ALLTERNIT_DISCORD_SPEECH",
        "whatsapp" => "ALLTERNIT_WHATSAPP_SPEECH",
        _ => return Mode::Off,
    };
    select(
        &std::env::var(setting).unwrap_or_default(),
        &binding.id,
    )
}

// Fixed formats and pipe-only input. Never treat compressed media as PCM or open a supplied URL.
async fn convert(input: Vec<u8>, encode: bool) -> Option<Vec<u8>> {
    let valid = if encode {
        input.starts_with(b"RIFF") && input.get(8..12) == Some(b"WAVE".as_slice())
    } else {
        input.starts_with(b"OggS")
            && input[..input.len().min(128)]
                .windows(8)
                .any(|w| w == b"OpusHead")
    };
    if !valid || input.len() > 16 * 1024 * 1024 {
        return None;
    }
    let mut cmd = tokio::process::Command::new("ffmpeg");
    cmd.env_clear();
    if let Some(path) = std::env::var_os("PATH") {
        cmd.env("PATH", path);
    }
    cmd.args([
        "-nostdin",
        "-v",
        "error",
        "-protocol_whitelist",
        "pipe",
        "-f",
        if encode { "wav" } else { "ogg" },
        "-i",
        "pipe:0",
        "-map",
        "0:a:0",
        "-vn",
        "-ac",
        "1",
        "-t",
        "301",
    ]);
    if encode {
        cmd.args([
            "-ar", "24000", "-c:a", "libopus", "-b:a", "32k", "-f", "ogg",
        ]);
    } else {
        cmd.args(["-ar", "16000", "-f", "s16le"]);
    }
    let mut child = cmd
        .arg("pipe:1")
        .kill_on_drop(true)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let mut stdin = child.stdin.take()?;
    let limit = if encode { 4_000_000 } else { 300 * 32000 };
    let mut stdout = child.stdout.take()?.take(limit + 1);
    let mut result = Vec::new();
    tokio::time::timeout(Duration::from_secs(20), async {
        let write = async move { stdin.write_all(&input).await };
        let (_, n) = tokio::try_join!(write, stdout.read_to_end(&mut result)).ok()?;
        if n == 0 || n as u64 > limit || !child.wait().await.ok()?.success() {
            return None;
        }
        Some(result)
    })
    .await
    .ok()?
}

fn client() -> Option<reqwest::Client> {
    reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(90))
        .build()
        .ok()
}

async fn limited(mut res: reqwest::Response, max: usize) -> Option<Vec<u8>> {
    if !res.status().is_success() {
        return None;
    }
    let mut bytes = vec![];
    while let Some(chunk) = res.chunk().await.ok()? {
        if bytes.len() + chunk.len() > max {
            return None;
        }
        bytes.extend_from_slice(&chunk);
    }
    Some(bytes)
}

pub async fn transcribe(ogg: Vec<u8>) -> Option<String> {
    let data = convert(ogg, false).await?;
    let mut rest = data.as_slice();
    let mut parts = Vec::new();
    // Bound each multipart request below the service limit, cutting near a pause.
    while !rest.is_empty() {
        let (chunk, remaining) = split_pcm(rest);
        let words = recognize(chunk.to_vec()).await?;
        if !words.is_empty() {
            parts.push(words);
        }
        rest = remaining;
    }
    (!parts.is_empty()).then(|| parts.join(" "))
}

fn split_pcm(data: &[u8]) -> (&[u8], &[u8]) {
    const SECOND: usize = 32000;
    if data.len() <= 50 * SECOND {
        return data.split_at(data.len());
    }
    // Find the quietest 100 ms in the final five seconds.
    let index = data[45 * SECOND..50 * SECOND]
        .chunks_exact(SECOND / 10)
        .enumerate()
        .min_by_key(|(_, block)| {
            block
                .chunks_exact(2)
                .map(|s| u64::from(i16::from_le_bytes([s[0], s[1]]).unsigned_abs()))
                .sum::<u64>()
        })
        .map(|(i, _)| i)
        .unwrap_or(0);
    data.split_at(45 * SECOND + index * (SECOND / 10) + SECOND / 20)
}

async fn recognize(data: Vec<u8>) -> Option<String> {
    let (mime, body) = crate::channel_files::multipart(
        &[],
        "audio",
        &ChannelFile {
            filename: "note.pcm".into(),
            mime: "application/octet-stream".into(),
            data,
        },
    );
    let res = client()?
        .post("http://127.0.0.1:8001/v1/stt")
        .header("content-type", mime)
        .body(body)
        .send()
        .await
        .ok()?;
    let v: serde_json::Value = serde_json::from_slice(&limited(res, 128 * 1024).await?).ok()?;
    let text = v.get("text")?.as_str()?.trim();
    Some(text.to_owned())
}

pub async fn synthesize(text: &str) -> Option<ChannelFile> {
    if text.trim().is_empty() || text.encode_utf16().count() > 960 {
        return None;
    }
    let res = client()?
        .post("http://127.0.0.1:8001/v1/tts")
        .json(&serde_json::json!({"text":text,"format":"wav"}))
        .send()
        .await
        .ok()?;
    let data = convert(limited(res, 16 * 1024 * 1024).await?, true).await?;
    Some(ChannelFile {
        filename: "reply.ogg".into(),
        mime: "audio/ogg".into(),
        data,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn long_notes_split_at_a_quiet_frame_without_losing_samples() {
        let mut bytes = vec![12; 60 * 32000];
        bytes[46 * 32000..46 * 32000 + 3200].fill(0);
        let (a, b) = split_pcm(&bytes);
        assert_eq!(a.len(), 46 * 32000 + 1600);
        assert_eq!([a, b].concat(), bytes);
    }
    #[test]
    fn modes_require_exact_binding_and_explicit_value() {
        let config = r#"{"one":"notes","two":"always","three":"text","*":"always"}"#;
        assert_eq!(select(config, "one"), Mode::Notes);
        assert_eq!(select(config, "two"), Mode::Always);
        assert_eq!(select(config, "three"), Mode::Text);
        assert_eq!(select(config, "other"), Mode::Off);
        assert_eq!(select("bad", "one"), Mode::Off);
    }
}
