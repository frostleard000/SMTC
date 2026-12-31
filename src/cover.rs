use crate::uploader::MediaUploader;
use serde::Deserialize;
use std::collections::HashMap;
use std::fmt::Write as _;
use std::time::Duration;
use ureq::Agent;
use ureq::tls::{TlsConfig, TlsProvider};

const MAX_CACHE_ENTRIES: usize = 512;

#[derive(Deserialize)]
struct ItunesResponse {
    results: Vec<ItunesItem>,
}

#[derive(Deserialize)]
struct ItunesItem {
    #[serde(rename = "artworkUrl100")]
    artwork_url_100: Option<String>,
}

#[derive(Deserialize)]
struct DeezerResponse {
    data: Vec<DeezerTrack>,
}

#[derive(Deserialize)]
struct DeezerTrack {
    album: Option<DeezerAlbum>,
}

#[derive(Deserialize)]
struct DeezerAlbum {
    cover_big: Option<String>,
    cover_xl: Option<String>,
}

pub struct CoverCache {
    agent: Agent,
    cache: HashMap<String, Option<String>>,
}

impl CoverCache {
    pub fn new() -> Self {
        let config = Agent::config_builder()
            .tls_config(TlsConfig::builder().provider(TlsProvider::NativeTls).build())
            .timeout_global(Some(Duration::from_secs(5)))
            .build();

        Self {
            agent: config.into(),
            cache: HashMap::with_capacity(64),
        }
    }

    pub fn get_cover(
        &mut self,
        artist: &str,
        title: &str,
        smtc_thumb: Option<&[u8]>,
        uploader: &MediaUploader,
    ) -> Option<String> {
        let clean_artist = artist.trim();
        let clean_title = title.trim();
        if clean_title.is_empty() {
            return None;
        }

        let key = format!(
            "{}\0{}",
            clean_artist.to_lowercase(),
            clean_title.to_lowercase()
        );

        if let Some(cached) = self.cache.get(&key) {
            if cached.is_some() {
                return cached.clone();
            }
            // Если раньше обложка не нашлась, но сейчас прилетел Thumbnail из SMTC — дозагрузим
            if smtc_thumb.is_none() {
                return None;
            }
        }

        let query = if clean_artist.is_empty() {
            clean_title.to_string()
        } else {
            format!("{clean_artist} {clean_title}")
        };

        let fetched = self
            .fetch_from_itunes(&query)
            .or_else(|| self.fetch_from_deezer(&query))
            .or_else(|| smtc_thumb.and_then(|bytes| uploader.upload_image_bytes(bytes, "12h")));

        if self.cache.len() >= MAX_CACHE_ENTRIES {
            self.cache.clear();
        }
        self.cache.insert(key, fetched.clone());

        fetched
    }

    fn fetch_from_itunes(&self, query: &str) -> Option<String> {
        let encoded = encode_uri_component(query);
        let url = format!("https://itunes.apple.com/search?term={encoded}&entity=song&limit=1");

        let body = self
            .agent
            .get(&url)
            .call()
            .ok()?
            .body_mut()
            .read_to_string()
            .ok()?;

        let parsed: ItunesResponse = serde_json::from_str(&body).ok()?;
        let raw_url = parsed.results.into_iter().next()?.artwork_url_100?;
        Some(raw_url.replace("100x100bb", "512x512bb"))
    }

    fn fetch_from_deezer(&self, query: &str) -> Option<String> {
        let encoded = encode_uri_component(query);
        let url = format!("https://api.deezer.com/search/track?q={encoded}&limit=1");

        let body = self
            .agent
            .get(&url)
            .call()
            .ok()?
            .body_mut()
            .read_to_string()
            .ok()?;

        let parsed: DeezerResponse = serde_json::from_str(&body).ok()?;
        let album = parsed.data.into_iter().next()?.album?;
        album.cover_big.or(album.cover_xl)
    }
}

fn encode_uri_component(input: &str) -> String {
    let mut out = String::with_capacity(input.len() * 2);
    for &b in input.as_bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char);
            }
            b' ' => out.push('+'),
            _ => {
                let _ = write!(out, "%{b:02X}");
            }
        }
    }
    out
}