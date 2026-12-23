//! Controls Spotify Connect devices, for things the local player can't do.

use reqwest::Method;
use serde_json::{Value, json};

use crate::error::Result;

use super::views::{self, Device, PlayRequest};
use super::{SpotifyClient, ids, invalid, wire};

/// The most tracks to send in one play request.
const MAX_PLAY_URIS: usize = 100;

impl SpotifyClient {
    /// Loads the devices. `this_device_name` is used to mark the one that is this app.
    ///
    /// # Errors
    ///
    /// Fails if signed out or the request fails.
    pub async fn devices(&self, this_device_name: Option<&str>) -> Result<Vec<Device>> {
        let response: wire::Devices = self.get("/me/player/devices", &[]).await?;
        Ok(views::present(response.devices, |device| {
            let name = device.name?;
            Some(Device {
                is_this_app: this_device_name == Some(name.as_str()),
                id: device.id,
                name,
                kind: device.kind.unwrap_or_default(),
                active: device.is_active.unwrap_or(false),
                restricted: device.is_restricted.unwrap_or(false),
            })
        }))
    }

    /// # Errors
    ///
    /// Fails if signed out or the request fails.
    pub async fn find_device_by_name(&self, name: &str) -> Result<Option<Device>> {
        let devices = self.devices(Some(name)).await?;
        Ok(devices.into_iter().find(|device| device.is_this_app))
    }

    /// Moves playback to a device. Success means Spotify accepted the command.
    ///
    /// # Errors
    ///
    /// Fails for an empty device id, or if the request fails.
    pub async fn transfer(&self, device_id: &str) -> Result<()> {
        let body = json!({"device_ids": [device(device_id)?]});
        self.send(Method::PUT, "/me/player", &[], Some(&body))
            .await?;
        Ok(())
    }

    /// Starts playback on a device. Success means Spotify accepted the command.
    ///
    /// # Errors
    ///
    /// Fails for an empty device id or unplayable request, or if the request fails.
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
            Reply::json(r#"{"devices":[{"id":"1","name":"Phone"},{"id":"2","name":"Undertone"}]}"#)
        })
        .await;

        let found = signed_in(&server)
            .find_device_by_name("Undertone")
            .await
            .unwrap()
            .unwrap();

        assert_eq!(found.id.as_deref(), Some("2"));
        assert!(found.is_this_app);
    }
}
