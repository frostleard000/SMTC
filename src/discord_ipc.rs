use serde_json::{Value, json};
use std::fs::{File, OpenOptions};
use std::io::{self, Read, Write};

const OP_HANDSHAKE: u32 = 0;
const OP_FRAME: u32 = 1;
const OP_CLOSE: u32 = 2;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActivityKind {
    Listening,
    Playing,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PresencePayload {
    pub kind: ActivityKind,
    pub status_display_type: u8,
    pub details: String,
    pub state: String,
    pub large_image: Option<String>,
    pub large_text: String,
    pub small_image: Option<String>,
    pub small_text: String,
    pub timestamps: Option<(i64, Option<i64>)>,
}

impl PresencePayload {
    pub fn visually_matches(&self, other: &Self) -> bool {
        if self.kind != other.kind
            || self.status_display_type != other.status_display_type
            || self.details != other.details
            || self.state != other.state
            || self.large_image != other.large_image
            || self.large_text != other.large_text
            || self.small_image != other.small_image
            || self.small_text != other.small_text
        {
            return false;
        }

        match (self.timestamps, other.timestamps) {
            (None, None) => true,
            (Some((s1, None)), Some((s2, None))) => (s1 - s2).abs() <= 2,
            (Some((s1, Some(e1))), Some((s2, Some(e2)))) => {
                (s1 - s2).abs() <= 2 && (e1 - e2).abs() <= 2
            }
            _ => false,
        }
    }
}

pub enum ConnectOutcome {
    Connected,
    NotRunning,
    Rejected(String),
}

pub struct DiscordIpc {
    client_id: String,
    pipe: Option<File>,
    nonce: u64,
}

impl DiscordIpc {
    pub fn new(client_id: String) -> Self {
        Self {
            client_id,
            pipe: None,
            nonce: 0,
        }
    }

    pub fn client_id(&self) -> &str {
        &self.client_id
    }

    pub fn switch_client_id(&mut self, new_id: &str) {
        if self.client_id != new_id {
            let _ = self.clear_activity();
            self.close();
            self.client_id = new_id.to_string();
        }
    }

    pub fn is_connected(&self) -> bool {
        self.pipe.is_some()
    }

    pub fn ensure_connected(&mut self) -> ConnectOutcome {
        if self.pipe.is_some() {
            return ConnectOutcome::Connected;
        }
        if self.client_id.trim().is_empty() {
            return ConnectOutcome::Rejected("Пустой Client ID".to_string());
        }

        let mut last_rejection = None;

        for i in 0..10 {
            let path = format!(r"\\.\pipe\discord-ipc-{i}");
            let Ok(mut file) = OpenOptions::new().read(true).write(true).open(&path) else {
                continue;
            };

            let handshake = json!({
                "v": 1,
                "client_id": self.client_id.trim(),
            });

            if Self::write_frame(&mut file, OP_HANDSHAKE, &handshake).is_err() {
                continue;
            }

            match Self::read_checked_frame(&mut file) {
                Ok(()) => {
                    self.pipe = Some(file);
                    return ConnectOutcome::Connected;
                }
                Err(msg) => {
                    last_rejection = Some(msg);
                    continue;
                }
            }
        }

        match last_rejection {
            Some(err) => ConnectOutcome::Rejected(err),
            None => ConnectOutcome::NotRunning,
        }
    }

    pub fn set_activity(&mut self, data: &PresencePayload) -> Result<(), String> {
        let activity_type = match data.kind {
            ActivityKind::Listening => 2,
            ActivityKind::Playing => 0,
        };

        let mut activity = json!({
            "type": activity_type,
            "status_display_type": data.status_display_type,
            "details": fit_discord_str(&data.details, 128),
        });

        if let Some(obj) = activity.as_object_mut() {
            if !data.state.trim().is_empty() {
                obj.insert("state".into(), json!(fit_discord_str(&data.state, 128)));
            }

            if let Some((start, end_opt)) = data.timestamps {
                let mut ts = serde_json::Map::new();
                ts.insert("start".into(), json!(start));
                if let Some(end) = end_opt {
                    ts.insert("end".into(), json!(end));
                }
                obj.insert("timestamps".into(), Value::Object(ts));
            }

            let mut assets = serde_json::Map::new();
            if let Some(url) = &data.large_image {
                assets.insert("large_image".into(), json!(url));
                if !data.large_text.trim().is_empty() {
                    assets.insert(
                        "large_text".into(),
                        json!(fit_discord_str(&data.large_text, 128)),
                    );
                }
            }
            if let Some(url) = &data.small_image {
                assets.insert("small_image".into(), json!(url));
                if !data.small_text.trim().is_empty() {
                    assets.insert(
                        "small_text".into(),
                        json!(fit_discord_str(&data.small_text, 128)),
                    );
                }
            }
            if !assets.is_empty() {
                obj.insert("assets".into(), Value::Object(assets));
            }
        }

        self.send_activity_command(Some(activity))
    }

    pub fn clear_activity(&mut self) -> Result<(), String> {
        if self.pipe.is_none() {
            return Ok(());
        }
        self.send_activity_command(None)
    }

    pub fn close(&mut self) {
        if let Some(mut pipe) = self.pipe.take() {
            let _ = Self::write_frame(&mut pipe, OP_CLOSE, &json!({}));
        }
    }

    fn send_activity_command(&mut self, activity: Option<Value>) -> Result<(), String> {
        let Some(pipe) = self.pipe.as_mut() else {
            return Err("Нет подключения к Discord".to_string());
        };

        self.nonce = self.nonce.wrapping_add(1);
        let payload = json!({
            "cmd": "SET_ACTIVITY",
            "args": {
                "pid": std::process::id(),
                "activity": activity,
            },
            "nonce": self.nonce.to_string(),
        });

        if let Err(e) = Self::write_frame(pipe, OP_FRAME, &payload) {
            self.pipe = None;
            return Err(format!("Потеряно соединение: {e}"));
        }

        match Self::read_checked_frame(pipe) {
            Ok(()) => Ok(()),
            Err(msg) => {
                self.pipe = None;
                Err(msg)
            }
        }
    }

    fn read_checked_frame(file: &mut File) -> Result<(), String> {
        let (op, body) = Self::read_frame(file).map_err(|e| format!("Ошибка чтения IPC: {e}"))?;
        let parsed = serde_json::from_slice::<Value>(&body).ok();

        if op == OP_CLOSE {
            let msg = parsed
                .as_ref()
                .and_then(|v| v["message"].as_str())
                .unwrap_or("Discord отклонил подключение");
            return Err(msg.to_string());
        }

        if let Some(v) = parsed
            && v.get("evt").and_then(Value::as_str) == Some("ERROR")
        {
            let msg = v["data"]["message"]
                .as_str()
                .unwrap_or("Discord отклонил обновление статуса");
            return Err(msg.to_string());
        }

        Ok(())
    }

    fn write_frame(file: &mut File, opcode: u32, payload: &Value) -> io::Result<()> {
        let body = serde_json::to_vec(payload)
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;

        let mut packet = Vec::with_capacity(8 + body.len());
        packet.extend_from_slice(&opcode.to_le_bytes());
        packet.extend_from_slice(&(body.len() as u32).to_le_bytes());
        packet.extend_from_slice(&body);

        file.write_all(&packet)?;
        file.flush()
    }

    fn read_frame(file: &mut File) -> io::Result<(u32, Vec<u8>)> {
        let mut header = [0u8; 8];
        file.read_exact(&mut header)?;

        let opcode = u32::from_le_bytes([header[0], header[1], header[2], header[3]]);
        let len = u32::from_le_bytes([header[4], header[5], header[6], header[7]]);

        if len > 1024 * 1024 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "IPC frame too large",
            ));
        }

        let mut body = vec![0u8; len as usize];
        if len > 0 {
            file.read_exact(&mut body)?;
        }

        Ok((opcode, body))
    }
}

impl Drop for DiscordIpc {
    fn drop(&mut self) {
        self.close();
    }
}

fn fit_discord_str(s: &str, max_chars: usize) -> String {
    let trimmed = s.trim();
    let count = trimmed.chars().count();
    if count == 0 {
        return "  ".to_string();
    }
    if count == 1 {
        return format!("{trimmed} ");
    }
    if count <= max_chars {
        return trimmed.to_string();
    }
    let mut out: String = trimmed.chars().take(max_chars - 1).collect();
    out.push('…');
    out
}