use crate::config::LyricsProviderPreset;
use serde_json::Value;
use std::collections::HashMap;
use std::fmt::Write as _;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use ureq::Agent;
use ureq::tls::{TlsConfig, TlsProvider};

const MAX_LYRICS_CACHE: usize = 256;

#[derive(Debug, Clone)]
pub struct LyricWord {
    pub start_ms: i64,
    pub end_ms: i64,
    pub text: String,
}

#[derive(Debug, Clone)]
pub struct LyricLine {
    pub start_ms: i64,
    pub end_ms: i64,
    pub text: String,
    pub words: Vec<LyricWord>,
}

#[derive(Debug, Clone)]
pub struct LyricsData {
    pub source: String,
    pub synced: bool,
    pub word_synced: bool,
    pub lines: Vec<LyricLine>,
}

#[derive(Debug, Clone)]
pub struct LyricsQuery {
    pub artist: String,
    pub title: String,
    pub album: String,
    pub duration_sec: Option<i64>,
    pub preset: LyricsProviderPreset,
    pub betterlyrics_key: String,
}

pub struct LyricsEngine {
    agent: Agent,
    mxm_token: Option<String>,
    cache: HashMap<String, Option<LyricsData>>,
}

impl LyricsEngine {
    pub fn new() -> Self {
        let config = Agent::config_builder()
            .tls_config(TlsConfig::builder().provider(TlsProvider::NativeTls).build())
            .timeout_global(Some(Duration::from_secs(7)))
            .build();

        Self {
            agent: config.into(),
            mxm_token: None,
            cache: HashMap::with_capacity(32),
        }
    }

    pub fn fetch(&mut self, q: &LyricsQuery) -> Option<LyricsData> {
        let artist = clean_meta(&q.artist);
        let title = clean_meta(&q.title);
        if title.is_empty() {
            return None;
        }

        let cache_key = format!(
            "{:?}\0{}\0{}",
            q.preset,
            artist.to_lowercase(),
            title.to_lowercase()
        );

        if let Some(cached) = self.cache.get(&cache_key) {
            return cached.clone();
        }

        let res = match q.preset {
            LyricsProviderPreset::BetterLyricsFirst => self
                .fetch_better_lyrics(&artist, &title, &q.album, q.duration_sec, &q.betterlyrics_key)
                .or_else(|| self.fetch_lrclib(&artist, &title, &q.album, q.duration_sec))
                .or_else(|| self.fetch_musixmatch(&artist, &title, &q.album)),
            LyricsProviderPreset::MusixmatchFirst => self
                .fetch_musixmatch(&artist, &title, &q.album)
                .or_else(|| {
                    self.fetch_better_lyrics(
                        &artist,
                        &title,
                        &q.album,
                        q.duration_sec,
                        &q.betterlyrics_key,
                    )
                })
                .or_else(|| self.fetch_lrclib(&artist, &title, &q.album, q.duration_sec)),
            LyricsProviderPreset::LrclibFirst => self
                .fetch_lrclib(&artist, &title, &q.album, q.duration_sec)
                .or_else(|| {
                    self.fetch_better_lyrics(
                        &artist,
                        &title,
                        &q.album,
                        q.duration_sec,
                        &q.betterlyrics_key,
                    )
                })
                .or_else(|| self.fetch_musixmatch(&artist, &title, &q.album)),
            LyricsProviderPreset::BetterLyricsOnly => self.fetch_better_lyrics(
                &artist,
                &title,
                &q.album,
                q.duration_sec,
                &q.betterlyrics_key,
            ),
            LyricsProviderPreset::MusixmatchOnly => self.fetch_musixmatch(&artist, &title, &q.album),
            LyricsProviderPreset::LrclibOnly => {
                self.fetch_lrclib(&artist, &title, &q.album, q.duration_sec)
            }
        };

        if self.cache.len() >= MAX_LYRICS_CACHE {
            self.cache.clear();
        }
        self.cache.insert(cache_key, res.clone());
        res
    }

    fn fetch_better_lyrics(
        &self,
        artist: &str,
        title: &str,
        album: &str,
        duration_sec: Option<i64>,
        api_key: &str,
    ) -> Option<LyricsData> {
        let mut url = format!(
            "https://lyrics-api.boidu.dev/getLyrics?a={}&s={}",
            encode_uri(artist),
            encode_uri(title)
        );
        if !album.trim().is_empty() {
            let _ = write!(url, "&al={}", encode_uri(album.trim()));
        }
        if let Some(d) = duration_sec.filter(|&d| d > 0) {
            let _ = write!(url, "&d={d}");
        }

        let mut req = self
            .agent
            .get(&url)
            .header("User-Agent", "SmtcDiscordRpc/0.1.0");
        if !api_key.trim().is_empty() {
            req = req.header("X-API-Key", api_key.trim());
        }

        if let Ok(mut resp) = req.call()
            && let Ok(body) = resp.body_mut().read_to_string()
            && let Ok(v) = serde_json::from_str::<Value>(&body)
        {
            let raw = v
                .get("ttml")
                .and_then(Value::as_str)
                .or_else(|| v.get("lyrics").and_then(Value::as_str));
            if let Some(text) = raw
                && let Some(parsed) = parse_auto_lyrics(text, "Better Lyrics")
            {
                return Some(parsed);
            }
        }

        // Резервный краудсорс-эндпоинт Better Lyrics (Unison)
        let unison_url = format!(
            "https://unison.betterlyrics.org/lyrics?artist={}&song={}",
            encode_uri(artist),
            encode_uri(title)
        );
        let body = self
            .agent
            .get(&unison_url)
            .header("User-Agent", "SmtcDiscordRpc/0.1.0")
            .call()
            .ok()?
            .body_mut()
            .read_to_string()
            .ok()?;

        let v: Value = serde_json::from_str(&body).ok()?;
        let raw = v["data"]["lyrics"].as_str()?;
        parse_auto_lyrics(raw, "Better Lyrics · Unison")
    }

    fn fetch_lrclib(
        &self,
        artist: &str,
        title: &str,
        album: &str,
        duration_sec: Option<i64>,
    ) -> Option<LyricsData> {
        if !artist.is_empty() {
            let mut url = format!(
                "https://lrclib.net/api/get?artist_name={}&track_name={}",
                encode_uri(artist),
                encode_uri(title)
            );
            if !album.trim().is_empty() {
                let _ = write!(url, "&album_name={}", encode_uri(album.trim()));
            }
            if let Some(d) = duration_sec.filter(|&d| d > 0) {
                let _ = write!(url, "&duration={d}");
            }

            if let Ok(mut resp) = self
                .agent
                .get(&url)
                .header("User-Agent", "SmtcDiscordRpc/0.1.0 (local-windows-client)")
                .call()
                && let Ok(body) = resp.body_mut().read_to_string()
                && let Ok(v) = serde_json::from_str::<Value>(&body)
                && let Some(parsed) = parse_lrclib_record(&v)
            {
                return Some(parsed);
            }
        }

        let q = if artist.is_empty() {
            title.to_string()
        } else {
            format!("{artist} {title}")
        };
        let search_url = format!("https://lrclib.net/api/search?q={}", encode_uri(&q));
        let body = self
            .agent
            .get(&search_url)
            .header("User-Agent", "SmtcDiscordRpc/0.1.0 (local-windows-client)")
            .call()
            .ok()?
            .body_mut()
            .read_to_string()
            .ok()?;

        let arr = serde_json::from_str::<Vec<Value>>(&body).ok()?;
        for rec in &arr {
            if rec.get("syncedLyrics").and_then(Value::as_str).is_some()
                && let Some(parsed) = parse_lrclib_record(rec)
            {
                return Some(parsed);
            }
        }
        arr.into_iter().find_map(|rec| parse_lrclib_record(&rec))
    }

    fn fetch_musixmatch(&mut self, artist: &str, title: &str, album: &str) -> Option<LyricsData> {
        for attempt in 0..2 {
            let token = self.get_mxm_token(attempt > 0)?;
            let mut url = format!(
                "https://apic.musixmatch.com/ws/1.1/macro.subtitles.get?format=json&namespace=lyrics_richsynched&subtitle_format=lrc&app_id=android-player-v1.0&usertoken={}&q_artist={}&q_track={}",
                encode_uri(&token),
                encode_uri(artist),
                encode_uri(title)
            );
            if !album.trim().is_empty() {
                let _ = write!(url, "&q_album={}", encode_uri(album.trim()));
            }

            let Ok(mut resp) = self
                .agent
                .get(&url)
                .header("User-Agent", "Dalvik/2.1.0 (Linux; U; Android 13)")
                .call()
            else {
                self.mxm_token = None;
                continue;
            };

            let Ok(body) = resp.body_mut().read_to_string() else {
                continue;
            };
            let Ok(v) = serde_json::from_str::<Value>(&body) else {
                continue;
            };

            let code = v["message"]["header"]["status_code"].as_i64().unwrap_or(0);
            if code == 401 || code == 402 || code == 403 {
                self.mxm_token = None;
                continue;
            }
            if code != 200 {
                return None;
            }

            // Отбрасываем известный поддельный ответ "NOKIA" если искали не его
            let matched_name = v["message"]["body"]["macro_calls"]["matcher.track.get"]["message"]
                ["body"]["track"]["track_name"]
                .as_str()
                .unwrap_or("");
            if matched_name.eq_ignore_ascii_case("NOKIA") && !title.eq_ignore_ascii_case("NOKIA") {
                self.mxm_token = None;
                continue;
            }

            let sub_body = v["message"]["body"]["macro_calls"]["track.subtitles.get"]["message"]
                ["body"]["subtitle_list"]
                .as_array()
                .and_then(|arr| arr.first())
                .and_then(|item| item["subtitle"]["subtitle_body"].as_str());

            if let Some(lrc) = sub_body
                && let Some(parsed) = parse_lrc(lrc, "Musixmatch")
            {
                return Some(parsed);
            }

            let plain = v["message"]["body"]["macro_calls"]["track.lyrics.get"]["message"]["body"]
                ["lyrics"]["lyrics_body"]
                .as_str();
            if let Some(txt) = plain {
                let cleaned = strip_mxm_footer(txt);
                if let Some(parsed) = parse_plain(&cleaned, "Musixmatch") {
                    return Some(parsed);
                }
            }
            return None;
        }
        None
    }

    fn get_mxm_token(&mut self, force_refresh: bool) -> Option<String> {
        if !force_refresh && let Some(tok) = &self.mxm_token {
            return Some(tok.clone());
        }

        let t = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis())
            .unwrap_or(123456);
        let url = format!(
            "https://apic.musixmatch.com/ws/1.1/token.get?app_id=android-player-v1.0&t={t}"
        );

        let body = self
            .agent
            .get(&url)
            .header("User-Agent", "Dalvik/2.1.0 (Linux; U; Android 13)")
            .call()
            .ok()?
            .body_mut()
            .read_to_string()
            .ok()?;

        let v: Value = serde_json::from_str(&body).ok()?;
        let tok = v["message"]["body"]["user_token"].as_str()?.trim();
        if tok.is_empty() || tok.chars().all(|c| c == '0') {
            return None;
        }

        let owned = tok.to_string();
        self.mxm_token = Some(owned.clone());
        Some(owned)
    }
}

fn parse_lrclib_record(v: &Value) -> Option<LyricsData> {
    if let Some(synced) = v.get("syncedLyrics").and_then(Value::as_str)
        && let Some(parsed) = parse_lrc(synced, "LRCLIB")
    {
        return Some(parsed);
    }
    if let Some(plain) = v.get("plainLyrics").and_then(Value::as_str) {
        return parse_plain(plain, "LRCLIB");
    }
    None
}

fn parse_auto_lyrics(raw: &str, source: &str) -> Option<LyricsData> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    if trimmed.contains("<tt") || trimmed.contains("<p ") {
        if let Some(ttml) = parse_ttml(trimmed, source) {
            return Some(ttml);
        }
    }
    parse_lrc(trimmed, source).or_else(|| parse_plain(trimmed, source))
}

fn parse_ttml(xml: &str, source: &str) -> Option<LyricsData> {
    let mut lines = Vec::new();
    let mut any_word_sync = false;
    let mut rest = xml;

    while let Some(p_start) = rest.find("<p ") {
        rest = &rest[p_start + 3..];
        let Some(tag_end) = rest.find('>') else {
            break;
        };
        let attrs = &rest[..tag_end];
        rest = &rest[tag_end + 1..];

        let Some(p_close) = rest.find("</p>") else {
            break;
        };
        let inner = &rest[..p_close];
        rest = &rest[p_close + 4..];

        let p_begin = extract_attr(attrs, "begin").and_then(parse_time_str);
        let p_end = extract_attr(attrs, "end").and_then(parse_time_str);

        let mut words = Vec::new();
        let mut line_text = String::new();
        let mut scan = inner;

        while let Some(sp_start) = scan.find("<span") {
            let before = &scan[..sp_start];
            let has_leading_space = before.chars().any(|c| c.is_whitespace());
            scan = &scan[sp_start + 5..];

            let Some(sp_tag_end) = scan.find('>') else {
                break;
            };
            let sp_attrs = &scan[..sp_tag_end];
            scan = &scan[sp_tag_end + 1..];

            let Some(sp_close) = scan.find("</span>") else {
                break;
            };
            let word_raw = decode_xml_entities(&scan[..sp_close]);
            scan = &scan[sp_close + 7..];

            if word_raw.is_empty() {
                continue;
            }

            if has_leading_space && !line_text.is_empty() && !line_text.ends_with(' ') {
                line_text.push(' ');
                if let Some(last) = words.last_mut() {
                    let w: &mut LyricWord = last;
                    w.text.push(' ');
                }
            }

            line_text.push_str(&word_raw);

            if let (Some(wb), Some(we)) = (
                extract_attr(sp_attrs, "begin").and_then(parse_time_str),
                extract_attr(sp_attrs, "end").and_then(parse_time_str),
            ) {
                any_word_sync = true;
                words.push(LyricWord {
                    start_ms: wb,
                    end_ms: we.max(wb + 1),
                    text: word_raw,
                });
            }
        }

        if line_text.trim().is_empty() {
            line_text = decode_xml_entities(&strip_xml_tags(inner)).trim().to_string();
        }
        let clean_text = line_text.trim().to_string();
        if clean_text.is_empty() {
            continue;
        }

        let start_ms = p_begin
            .or_else(|| words.first().map(|w| w.start_ms))
            .unwrap_or(0);
        let end_ms = p_end
            .or_else(|| words.last().map(|w| w.end_ms))
            .unwrap_or(start_ms + 5000);

        lines.push(LyricLine {
            start_ms,
            end_ms: end_ms.max(start_ms + 100),
            text: clean_text,
            words,
        });
    }

    if lines.is_empty() {
        return None;
    }

    lines.sort_by_key(|l| l.start_ms);
    Some(LyricsData {
        source: source.to_string(),
        synced: true,
        word_synced: any_word_sync,
        lines,
    })
}

fn parse_lrc(raw: &str, source: &str) -> Option<LyricsData> {
    let mut lines = Vec::new();

    for line in raw.lines() {
        let mut s = line.trim();
        let mut timestamps = Vec::new();

        while s.starts_with('[') {
            let Some(close) = s.find(']') else {
                break;
            };
            let tag = &s[1..close];
            if let Some(ms) = parse_lrc_tag(tag) {
                timestamps.push(ms);
                s = &s[close + 1..];
            } else {
                break;
            }
        }

        if timestamps.is_empty() {
            continue;
        }

        let text = strip_inline_lrc_tags(s).trim().to_string();
        if text.is_empty() {
            continue;
        }

        for ts in timestamps {
            lines.push(LyricLine {
                start_ms: ts,
                end_ms: ts + 5000,
                text: text.clone(),
                words: Vec::new(),
            });
        }
    }

    if lines.is_empty() {
        return None;
    }

    lines.sort_by_key(|l| l.start_ms);
    for i in 0..lines.len().saturating_sub(1) {
        let next_start = lines[i + 1].start_ms;
        if next_start > lines[i].start_ms {
            lines[i].end_ms = next_start;
        }
    }

    Some(LyricsData {
        source: source.to_string(),
        synced: true,
        word_synced: false,
        lines,
    })
}

fn parse_plain(raw: &str, source: &str) -> Option<LyricsData> {
    let lines: Vec<LyricLine> = raw
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(|l| LyricLine {
            start_ms: -1,
            end_ms: -1,
            text: l.to_string(),
            words: Vec::new(),
        })
        .collect();

    if lines.is_empty() {
        return None;
    }

    Some(LyricsData {
        source: source.to_string(),
        synced: false,
        word_synced: false,
        lines,
    })
}

fn parse_lrc_tag(tag: &str) -> Option<i64> {
    let (mins_str, sec_str) = tag.split_once(':')?;
    let mins: i64 = mins_str.trim().parse().ok()?;
    let (sec_part, frac_part) = match sec_str.split_once('.') {
        Some((s, f)) => (s, f),
        None => match sec_str.split_once(':') {
            Some((s, f)) => (s, f),
            None => (sec_str, "0"),
        },
    };
    let secs: i64 = sec_part.trim().parse().ok()?;
    let frac_ms: i64 = match frac_part.len() {
        0 => 0,
        1 => frac_part.parse::<i64>().ok()? * 100,
        2 => frac_part.parse::<i64>().ok()? * 10,
        _ => frac_part[..3].parse::<i64>().ok()?,
    };
    Some((mins * 60 + secs) * 1000 + frac_ms)
}

fn parse_time_str(s: &str) -> Option<i64> {
    let t = s.trim();
    if let Some(ms_str) = t.strip_suffix("ms") {
        return ms_str.trim().parse::<f64>().ok().map(|v| v as i64);
    }
    if let Some(sec_str) = t.strip_suffix('s') {
        return sec_str
            .trim()
            .parse::<f64>()
            .ok()
            .map(|v| (v * 1000.0) as i64);
    }
    let parts: Vec<&str> = t.split(':').collect();
    match parts.len() {
        1 => t.parse::<f64>().ok().map(|v| (v * 1000.0) as i64),
        2 => parse_lrc_tag(t),
        3 => {
            let h: i64 = parts[0].parse().ok()?;
            let m: i64 = parts[1].parse().ok()?;
            let s: f64 = parts[2].parse().ok()?;
            Some((h * 3600 + m * 60) * 1000 + (s * 1000.0) as i64)
        }
        _ => None,
    }
}

fn extract_attr<'a>(attrs: &'a str, name: &str) -> Option<&'a str> {
    let pat_dq = format!("{name}=\"");
    if let Some(i) = attrs.find(&pat_dq) {
        let rest = &attrs[i + pat_dq.len()..];
        if let Some(end) = rest.find('"') {
            return Some(&rest[..end]);
        }
    }
    let pat_sq = format!("{name}='");
    if let Some(i) = attrs.find(&pat_sq) {
        let rest = &attrs[i + pat_sq.len()..];
        if let Some(end) = rest.find('\'') {
            return Some(&rest[..end]);
        }
    }
    None
}

fn strip_inline_lrc_tags(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut in_angle = false;
    for ch in s.chars() {
        if ch == '<' {
            in_angle = true;
        } else if ch == '>' {
            in_angle = false;
        } else if !in_angle {
            out.push(ch);
        }
    }
    out
}

fn strip_xml_tags(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut in_tag = false;
    for ch in s.chars() {
        if ch == '<' {
            in_tag = true;
        } else if ch == '>' {
            in_tag = false;
        } else if !in_tag {
            out.push(ch);
        }
    }
    out
}

fn decode_xml_entities(s: &str) -> String {
    s.replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&apos;", "'")
}

fn strip_mxm_footer(s: &str) -> String {
    if let Some(idx) = s.find("******* This Lyrics is NOT for Commercial use") {
        s[..idx].trim().to_string()
    } else {
        s.trim().to_string()
    }
}

fn clean_meta(s: &str) -> String {
    let mut t = s.trim().to_string();
    for suffix in [" - Topic", " - topic"] {
        if t.ends_with(suffix) {
            t.truncate(t.len() - suffix.len());
        }
    }
    t.trim().to_string()
}

fn encode_uri(input: &str) -> String {
    let mut out = String::with_capacity(input.len() * 2);
    for &b in input.as_bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char);
            }
            b' ' => out.push_str("%20"),
            _ => {
                let _ = write!(out, "%{b:02X}");
            }
        }
    }
    out
}