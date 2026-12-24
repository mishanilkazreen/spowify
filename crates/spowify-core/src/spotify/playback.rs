//! Controls Spotify Connect devices.

use std::time::{SystemTime, UNIX_EPOCH};

use reqwest::{Method, StatusCode};
use serde_json::{Value, json};

use crate::error::Result;
use crate::model::RepeatMode;

use super::views::{self, ConnectDevice, Device, PlayRequest, Playback};
use super::{SpotifyClient, http, ids, invalid, wire};

/// The most tracks to send in one play request.
const MAX_PLAY_URIS: usize = 100;

/// Controls playback on another device.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RemoteCommand {
    Resume,
    Pause,
    Next,
    Previous,
    /// Goes to a position in milliseconds.
    Seek(u64),
    Shuffle(bool),
    Repeat(RepeatMode),
}

impl RemoteCommand {
    /// Returns the method, the path and the parameter that Spotify expects.
    fn request(self) -> (Method, &'static str, Option<(&'static str, String)>) {
        match self {
            Self::Resume => (Method::PUT, "/me/player/play", None),
            Self::Pause => (Method::PUT, "/me/player/pause", None),
            Self::Next => (Method::POST, "/me/player/next", None),
            Self::Previous => (Method::POST, "/me/player/previous", None),
            Self::Seek(position) => (
                Method::PUT,
                "/me/player/seek",
                Some(("position_ms", position.to_string())),
            ),
            Self::Shuffle(on) => (
                Method::PUT,
                "/me/player/shuffle",
                Some(("state", on.to_string())),
            ),
            Self::Repeat(mode) => {
                let mode = match mode {
                    RepeatMode::Off => "off",
                    RepeatMode::Context => "context",
                    RepeatMode::Track => "track",
                };
                (
                    Method::PUT,
                    "/me/player/repeat",
                    Some(("state", mode.to_owned())),
                )
            }
        }
    }
}

impl SpotifyClient {
    /// Loads the devices and marks those called `this_device_name`.
    pub async fn devices(&self, this_device_name: Option<&str>) -> Result<Vec<Device>> {
        let devices = self.connect_devices().await?;
        Ok(devices
            .into_iter()
            .map(|device| Device {
                is_this_app: this_device_name == Some(device.name.as_str()),
                id: device.id,
                name: device.name,
                kind: device.kind,
                active: device.active,
                restricted: device.restricted,
            })
            .collect())
    }

    /// Loads the devices with all their details.
    pub async fn connect_devices(&self) -> Result<Vec<ConnectDevice>> {
        let response: wire::Devices = self.get("/me/player/devices", &[]).await?;
        Ok(views::present(response.devices, views::connect_device))
    }

    /// Loads what plays on any device. Returns `None` if nothing does.
    pub async fn playback(&self) -> Result<Option<Playback>> {
        let query = [("additional_types", "track,episode")];
        let response = self.send(Method::GET, "/me/player", &query, None).await?;
        if response.status() == StatusCode::NO_CONTENT {
            return Ok(None);
        }
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |elapsed| elapsed.as_millis());
        let now = u64::try_from(now).unwrap_or(u64::MAX);
        Ok(views::playback(http::read_json(response).await?, now))
    }

    /// Sets a device's volume from 0 to 100. Fails for devices without `supports_volume`.
    pub async fn set_device_volume(&self, device_id: &str, volume: u8) -> Result<()> {
        if volume > 100 {
            return Err(invalid("The volume goes from 0 to 100."));
        }
        let query = [
            ("volume_percent", &*volume.to_string()),
            ("device_id", device(device_id)?),
        ];
        self.send(Method::PUT, "/me/player/volume", &query, None)
            .await?;
        Ok(())
    }

    /// Finds the device with this name. Returns `None` if several devices have it.
    pub async fn find_device_by_name(&self, name: &str) -> Result<Option<Device>> {
        let devices = self.devices(Some(name)).await?;
        let mut matching = devices.into_iter().filter(|device| device.is_this_app);
        let first = matching.next();
        Ok(first.filter(|_| matching.next().is_none()))
    }

    /// Moves playback to a device.
    pub async fn transfer(&self, device_id: &str) -> Result<()> {
        let body = json!({"device_ids": [device(device_id)?]});
        self.send(Method::PUT, "/me/player", &[], Some(&body))
            .await?;
        Ok(())
    }

    /// Controls what plays on a device.
    pub async fn control(&self, device_id: &str, command: RemoteCommand) -> Result<()> {
        let (method, path, parameter) = command.request();
        let mut query = vec![("device_id", device(device_id)?)];
        if let Some((name, value)) = &parameter {
            query.push((name, value));
        }
        self.send(method, path, &query, None).await?;
        Ok(())
    }

    /// Starts playback on a device.
    pub async fn play_on(&self, device_id: &str, request: &PlayRequest) -> Result<()> {
        let body = play_body(request)?;
        self.send(
            Method::PUT,
            "/me/player/play",
            &[("device_id", device(device_id)?)],
            Some(&body),
        )
        .await?;
        Ok(())
    }
}

fn device(id: &str) -> Result<&str> {
    if id.is_empty() {
        return Err(invalid("Choose a device."));
    }
    Ok(id)
}

fn play_body(request: &PlayRequest) -> Result<Value> {
    match request {
        PlayRequest::Context { uri, offset_uri } => {
            let kind = ids::uri(uri, &["album", "artist", "playlist"])?;
            let mut body = json!({"context_uri": uri});
            // Spotify doesn't allow a starting track for artists.
            if let Some(offset) = offset_uri
                && kind != "artist"
            {
                ids::uri(offset, &["track", "episode"])?;
                body["offset"] = json!({"uri": offset});
            }
            Ok(body)
        }
        PlayRequest::Tracks { uris, start_index } => {
            // A starting track is only allowed for albums and playlists, so cut the list instead.
            let uris = uris
                .get(*start_index..)
                .filter(|rest| !rest.is_empty())
                .ok_or_else(|| invalid("There is nothing to play."))?;
            let uris = &uris[..uris.len().min(MAX_PLAY_URIS)];
            ids::uris(uris, &["track", "episode"])?;
            Ok(json!({"uris": uris}))
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use crate::model::{PlaybackStatus, RepeatMode};

    use super::super::testing::{Reply, Server, signed_in};
    use super::*;

    #[test]
    fn builds_play_bodies() {
        let tracks = PlayRequest::Tracks {
            uris: (0..150).map(|i| format!("spotify:track:t{i}")).collect(),
            start_index: 20,
        };
        let body = play_body(&tracks).unwrap();
        assert_eq!(body["uris"].as_array().unwrap().len(), 100);
        assert_eq!(body["uris"][0], "spotify:track:t20");

        let artist = PlayRequest::Context {
            uri: "spotify:artist:a".into(),
            offset_uri: Some("spotify:track:t".into()),
        };
        assert_eq!(
            play_body(&artist).unwrap(),
            json!({"context_uri": "spotify:artist:a"})
        );
    }

    #[tokio::test]
    async fn finds_this_app_among_the_devices() {
        let server = Server::api(|_| {
            Reply::json(r#"{"devices":[{"id":"1","name":"Phone"},{"id":"2","name":"Spowify"}]}"#)
        })
        .await;

        let found = signed_in(&server)
            .find_device_by_name("Spowify")
            .await
            .unwrap()
            .unwrap();

        assert_eq!(found.id.as_deref(), Some("2"));
        assert!(found.is_this_app);
    }

    #[tokio::test]
    async fn two_devices_with_the_same_name_are_not_mixed_up() {
        let server = Server::api(|_| {
            Reply::json(r#"{"devices":[{"id":"1","name":"Same"},{"id":"2","name":"Same"}]}"#)
        })
        .await;

        let found = signed_in(&server).find_device_by_name("Same").await;

        assert_eq!(found.unwrap(), None);
    }

    #[tokio::test]
    async fn devices_say_what_can_be_controlled() {
        let server = Server::api(|_| {
            let speaker = json!({
                "id": null, "name": "Speaker", "type": "Speaker", "is_active": true,
                "is_restricted": true, "is_private_session": true,
                "volume_percent": null, "supports_volume": false
            });
            let phone = json!({
                "id": "p", "name": "Phone", "volume_percent": 40, "supports_volume": true
            });
            Reply::json(&json!({"devices": [speaker, phone]}).to_string())
        })
        .await;
        let client = signed_in(&server);

        let devices = client.connect_devices().await.unwrap();
        client.set_device_volume("p", 55).await.unwrap();
        client.set_device_volume("p", 101).await.unwrap_err();

        assert_eq!(devices[0].id, None);
        assert!(devices[0].restricted && devices[0].private_session);
        assert_eq!((devices[0].volume, devices[1].volume), (None, Some(40)));
        assert!(devices[1].supports_volume);
        let requests = server.api_requests();
        assert_eq!(requests.len(), 2);
        assert_eq!(requests[1].query("volume_percent"), "55");
        assert_eq!(requests[1].query("device_id"), "p");
    }

    #[tokio::test]
    async fn another_device_can_be_controlled() {
        let server = Server::api(|_| Reply::new(204, "")).await;
        let client = signed_in(&server);
        let commands = [
            (RemoteCommand::Resume, "PUT", "play", ("position_ms", "")),
            (RemoteCommand::Next, "POST", "next", ("position_ms", "")),
            (
                RemoteCommand::Seek(1500),
                "PUT",
                "seek",
                ("position_ms", "1500"),
            ),
            (
                RemoteCommand::Shuffle(true),
                "PUT",
                "shuffle",
                ("state", "true"),
            ),
            (
                RemoteCommand::Repeat(RepeatMode::Track),
                "PUT",
                "repeat",
                ("state", "track"),
            ),
        ];

        for (command, method, path, (name, value)) in commands {
            client.control("p", command).await.unwrap();

            let request = server.api_requests().pop().unwrap();
            assert_eq!(request.method, method);
            assert_eq!(request.path, format!("/me/player/{path}"));
            assert_eq!(request.query("device_id"), "p");
            assert_eq!(request.query(name), value);
        }
        assert!(client.control("", RemoteCommand::Pause).await.is_err());
    }

    #[tokio::test]
    async fn reads_what_plays_on_another_device() {
        let server = Server::api(|_| {
            let playing = json!({
                "device": {"id": "p", "name": "Phone", "volume_percent": 40},
                "is_playing": true,
                "progress_ms": 1500,
                "item": {"uri": "spotify:track:t", "name": "Song"},
                "context": {"uri": "spotify:album:a"},
                "repeat_state": "context",
                "shuffle_state": true
            });
            Reply::json(&playing.to_string())
        })
        .await;

        let playback = signed_in(&server).playback().await.unwrap().unwrap();

        assert_eq!(playback.device.name, "Phone");
        assert_eq!(playback.state.status, PlaybackStatus::Playing);
        assert_eq!(playback.state.track.unwrap().name, "Song");
        assert_eq!(playback.state.position_ms, 1500);
        assert_eq!(playback.state.repeat, RepeatMode::Context);

        let silent = Server::api(|_| Reply::new(204, "")).await;
        assert_eq!(signed_in(&silent).playback().await.unwrap(), None);
    }
}
