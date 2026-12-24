//! Every answer here is invented.

use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use librespot_protocol::context::Context;
use librespot_protocol::context_page::ContextPage;
use librespot_protocol::context_track::ContextTrack;
use librespot_protocol::entity_extension_data::EntityExtensionData;
use librespot_protocol::extended_metadata::{BatchedExtensionResponse, EntityExtensionDataArray};
use librespot_protocol::extension_kind::ExtensionKind;
use librespot_protocol::metadata;
use librespot_protocol::playlist4_external::{
    Item, ListAttributes, ListItems, SelectedListContent,
};
use protobuf::{Message, MessageField};
use serde_json::{Value, json};
use spowify_core::lyrics::Lyrics;

use super::*;
use crate::testing::Setup;

fn bytes(value: &Value) -> Result<Vec<u8>> {
    Ok(value.to_string().into_bytes())
}

async fn answering(value: Value) -> Setup {
    Setup::ready(move |_| bytes(&value)).await
}

fn calls(setup: &Setup) -> usize {
    setup.fake.calls.lock().unwrap().len()
}

fn source(url: &str, width: u32) -> Value {
    json!({"url": url, "width": width})
}

#[tokio::test]
async fn reads_an_artist() {
    let song = json!({"track": {
        "uri": "spotify:track:t1", "name": "Tide", "playcount": "2406368300",
        "duration": {"totalMilliseconds": 201000}, "contentRating": {"label": "EXPLICIT"},
        "albumOfTrack": {"uri": "spotify:album:a1", "coverArt": {"sources": [
            source("https://i/64", 64), source("https://i/300", 300), source("https://i/640", 640),
        ]}},
        "artists": {"items": [{"uri": "spotify:artist:x", "profile": {"name": "Lanterns"}}]},
    }});
    let answer = json!({"data": {"artistUnion": {
        "profile": {"name": "Lanterns", "biography": {"text": "From Hull."}},
        "visuals": {"headerImage": {"sources": [source("https://i/head", 2000)]}},
        "stats": {"monthlyListeners": 73059088, "followers": 5, "worldRank": 12,
            "topCities": {"items": [{"city": "Hull", "country": "GB", "numberOfListeners": 9}]}},
        "discography": {"topTracks": {"items": [song, {"track": {}}]}},
        "relatedContent": {"relatedArtists": {"items": [
            {"uri": "spotify:artist:y", "profile": {"name": "Oars"}},
        ]}},
    }}});
    let setup = answering(answer).await;

    let artist = setup.extras.artist("x").await.unwrap();

    assert_eq!(artist.monthly_listeners, Some(73_059_088));
    assert_eq!(artist.world_rank, Some(12));
    assert_eq!(artist.biography.as_deref(), Some("From Hull."));
    assert_eq!(artist.header_url.as_deref(), Some("https://i/head"));
    assert_eq!(artist.top_cities[0].listeners, 9);
    assert_eq!(artist.popular.len(), 1);
    assert_eq!(artist.popular[0].plays, Some(2_406_368_300));
    assert_eq!(
        artist.popular[0].track.image_url.as_deref(),
        Some("https://i/300")
    );
    assert!(artist.popular[0].track.explicit);
    assert_eq!(artist.related[0].id, "y");
}

#[tokio::test]
async fn an_artist_with_missing_parts_still_loads() {
    let setup = answering(json!({"data": {"artistUnion": {"profile": {"name": "Oars"}}}})).await;

    let artist = setup.extras.artist("x").await.unwrap();

    assert_eq!(artist.monthly_listeners, None);
    assert_eq!(artist.header_url, None);
    assert!(artist.popular.is_empty() && artist.related.is_empty());
}

#[tokio::test]
async fn a_changed_answer_is_an_error() {
    for answer in [json!({"data": null}), json!({"errors": [{}]}), json!([1])] {
        let setup = answering(answer).await;

        assert!(matches!(
            setup.extras.artist("x").await,
            Err(Error::BadAnswer)
        ));
        assert!(matches!(
            setup.extras.new_releases().await,
            Err(Error::BadAnswer)
        ));
    }
    let setup = Setup::ready(|_| Ok(b"not json".to_vec())).await;
    assert!(matches!(
        setup.extras.lyrics("t").await,
        Err(Error::BadAnswer)
    ));
    assert!(matches!(
        setup.extras.playlist("p").await,
        Err(Error::BadAnswer)
    ));
}

#[tokio::test]
async fn reads_every_page_of_play_counts() {
    let setup = Setup::ready(|call| {
        let Call::Query(query) = call else {
            return Err(Error::NotFound);
        };
        let offset = query["variables"]["offset"].as_u64().unwrap();
        bytes(
            &json!({"data": {"albumUnion": {"tracksV2": {"totalCount": 2, "items": [
                {"track": {"uri": format!("spotify:track:{offset}"), "playcount": "7"}},
            ]}}}}),
        )
    })
    .await;

    let plays = setup.extras.album_plays("a").await.unwrap();

    assert_eq!(plays.len(), 2);
    assert_eq!(plays["spotify:track:1"], 7);
}

#[tokio::test]
async fn reads_profiles_in_order_and_only_once() {
    let setup = Setup::ready(|call| match call {
        Call::Profile(user) if user == "gone" => Err(Error::NotFound),
        Call::Profile(user) => bytes(&json!({"name": format!("Name of {user}"), "image_url": ""})),
        _ => Err(Error::NotFound),
    })
    .await;
    let users = ["a", "gone", "old name", "a"].map(str::to_owned);

    let profiles = setup.extras.profiles(&users).await;

    let names: Vec<_> = profiles
        .iter()
        .map(|found| found.as_ref().ok().map(|profile| profile.name.as_str()))
        .collect();
    assert_eq!(
        names,
        [
            Some("Name of a"),
            None,
            Some("Name of old%20name"),
            Some("Name of a")
        ]
    );
    assert_eq!(profiles[2].as_ref().unwrap().id, "old name");
    assert_eq!(calls(&setup), 3);
}

#[tokio::test]
async fn reads_timed_plain_and_missing_lyrics() {
    let setup = Setup::ready(|call| {
        let line = |at: &str, words: &str| json!({"startTimeMs": at, "words": words});
        let answer = |kind: &str| {
            bytes(&json!({"lyrics": {
                "syncType": kind, "providerDisplayName": "Words Ltd",
                "lines": [line("100", "One"), line("2500", "\u{266a}")],
            }}))
        };
        match call {
            Call::Lyrics(id) if id == "timed" => answer("LINE_SYNCED"),
            Call::Lyrics(id) if id == "plain" => answer("UNSYNCED"),
            _ => Err(Error::NotFound),
        }
    })
    .await;

    let timed = setup.extras.lyrics("timed").await.unwrap();
    let Lyrics::Timed(lines) = &timed.lyrics else {
        panic!("{timed:?}");
    };
    assert_eq!((lines[1].at_ms, lines[1].text.as_str()), (2500, ""));
    assert_eq!(timed.provider.as_deref(), Some("Words Ltd"));
    let plain = setup.extras.lyrics("plain").await.unwrap();
    assert!(matches!(&plain.lyrics, Lyrics::Plain(lines) if lines[0] == "One"));
    let missing = setup.extras.lyrics("none").await.unwrap();
    assert_eq!(missing.lyrics, Lyrics::Missing);
}

fn song_details(uris: &[String]) -> Result<Vec<u8>> {
    let mut group = EntityExtensionDataArray::new();
    group.extension_kind = ExtensionKind::TRACK_V4.into();
    for uri in uris.iter().filter(|uri| !uri.ends_with("gone")) {
        let mut track = metadata::Track::new();
        track.set_name(format!("Song {uri}"));
        track.set_duration(1000);
        let mut data = EntityExtensionData::new();
        data.entity_uri.clone_from(uri);
        let mut any = protobuf::well_known_types::any::Any::new();
        any.value = track.write_to_bytes().unwrap();
        data.extension_data = MessageField::some(any);
        group.extension_data.push(data);
    }
    let mut response = BatchedExtensionResponse::new();
    response.extended_metadata.push(group);
    Ok(response.write_to_bytes().unwrap())
}

fn playlist_bytes(uris: Vec<String>) -> Vec<u8> {
    let mut attributes = ListAttributes::new();
    attributes.set_name("Mix".into());
    attributes.set_picture(vec![0xab, 0x01]);
    let mut contents = ListItems::new();
    contents.set_pos(0);
    contents.set_truncated(false);
    contents.items = uris
        .into_iter()
        .map(|uri| {
            let mut item = Item::new();
            item.set_uri(uri);
            item
        })
        .collect();
    let mut list = SelectedListContent::new();
    list.set_length(contents.items.len().try_into().unwrap());
    list.set_owner_username("spotify".into());
    list.attributes = MessageField::some(attributes);
    list.contents = MessageField::some(contents);
    list.write_to_bytes().unwrap()
}

#[tokio::test]
async fn reads_a_playlist_in_pages() {
    let uris: Vec<String> = (0..60)
        .map(|n| match n {
            1 => "spotify:episode:e".to_owned(),
            2 => "spotify:track:gone".to_owned(),
            n => format!("spotify:track:{n}"),
        })
        .collect();
    let list = playlist_bytes(uris);
    let setup = Setup::ready(move |call| match call {
        Call::Playlist(_) => Ok(list.clone()),
        Call::Songs(uris) => song_details(uris),
        Call::Profile(_) => bytes(&json!({"name": "Spotify"})),
        _ => Err(Error::NotFound),
    })
    .await;

    let card = setup.extras.playlist("p").await.unwrap();
    let first = setup.extras.playlist_songs("p", 0).await.unwrap();
    let second = setup.extras.playlist_songs("p", 50).await.unwrap();

    assert_eq!(
        (card.name.as_str(), card.subtitle.as_str()),
        ("Mix", "Spotify")
    );
    assert_eq!(
        card.image_url.as_deref(),
        Some("https://i.scdn.co/image/ab01")
    );
    assert_eq!(first.items.len(), 48);
    assert_eq!(first.items[1].name, "Song spotify:track:3");
    assert_eq!((first.total, first.next_offset), (60, Some(50)));
    assert_eq!((second.items.len(), second.next_offset), (10, None));
    let playlists = setup.fake.calls.lock().unwrap();
    let loads = playlists.iter().filter(|c| matches!(c, Call::Playlist(_)));
    assert_eq!(loads.count(), 1);
}

#[tokio::test]
async fn a_songs_radio_starts_with_the_song() {
    let mut page = ContextPage::new();
    page.tracks = ["spotify:track:b", "spotify:track:seed", "spotify:track:b"]
        .map(|uri| {
            let mut track = ContextTrack::new();
            track.set_uri(uri.into());
            track
        })
        .into();
    let mut context = Context::new();
    context.pages.push(page);
    let context = context.write_to_bytes().unwrap();
    let setup = Setup::ready(move |call| match call {
        Call::Station(uri) if uri == "spotify:station:track:seed" => Ok(context.clone()),
        Call::Songs(uris) => song_details(uris),
        _ => Err(Error::NotFound),
    })
    .await;

    let songs = setup.extras.radio("spotify:track:seed").await.unwrap();

    let uris: Vec<_> = songs.iter().map(|song| song.uri.as_str()).collect();
    assert_eq!(uris, ["spotify:track:seed", "spotify:track:b"]);
    let bad = setup.extras.radio("spotify:show:x").await;
    assert!(matches!(bad, Err(Error::InvalidId)));
}

fn shelf(name: &str) -> Value {
    json!({"data": {"homeSections": {"sections": [{"sectionItems": {"items": [
        {"content": {"data": {"__typename": "Playlist", "uri": "spotify:playlist:p1",
            "name": name, "ownerV2": {"data": {"name": "Spotify", "uri": "spotify:user:spotify"}},
            "images": {"items": [{"sources": [source("https://i/c", 300)]}]}}}},
        {"content": null},
    ]}}]}}})
}

#[tokio::test]
async fn home_survives_without_top_mixes() {
    let setup = Setup::ready(|call| match call {
        Call::Query(query)
            if query["variables"]["uri"]
                .as_str()
                .unwrap()
                .ends_with("wh3S") =>
        {
            assert_eq!(query["variables"]["sp_t"], "web token");
            bytes(&shelf("Weekly"))
        }
        _ => Err(Error::Network),
    })
    .await;

    let home = setup
        .extras
        .home(async { Ok("web token".into()) })
        .await
        .unwrap();

    assert_eq!(home.made_for_you[0].name, "Weekly");
    assert_eq!(home.made_for_you[0].subtitle, "Spotify");
    assert!(home.top_mixes.is_empty());
}

#[tokio::test]
async fn reads_new_releases_newest_first() {
    let album = |id: &str, date: &str, precision: &str| {
        json!({"content": {"data": {"uri": format!("spotify:album:{id}"), "name": id,
            "albumType": "EP", "date": {"isoString": date, "precision": precision},
            "artists": {"items": [{"uri": "spotify:artist:x", "profile": {"name": "Oars"}}]}}}})
    };
    let setup = answering(json!({"data": {"whatsNewFeedItems": {"items": [
        album("old", "2025-01-01T00:00:00Z", "YEAR"),
        {"content": {"data": {"uri": "spotify:episode:e", "name": "x"}}},
        album("new", "2026-05-02T00:00:00Z", "DAY"),
    ]}}}))
    .await;

    let releases = setup.extras.new_releases().await.unwrap();

    let dates: Vec<_> = releases.iter().map(|r| r.date.as_deref()).collect();
    assert_eq!(dates, [Some("2026-05-02"), Some("2025")]);
    assert_eq!(releases[0].album.subtitle, "Oars");
}

#[tokio::test]
async fn reads_friends_afresh_each_time_but_once_at_a_time() {
    let setup = answering(json!({"friends": [
        {"timestamp": 1000, "user": {"uri": "spotify:user:ann", "name": "Ann"},
         "track": {"uri": "spotify:track:t", "name": "Tide",
            "artist": {"uri": "spotify:artist:x", "name": "Oars"},
            "context": {"uri": "spotify:playlist:p", "name": "Mix"}}},
        {"timestamp": 2000, "user": {"uri": "spotify:user:bo"}},
    ]}))
    .await;

    let (first, second) = tokio::join!(setup.extras.friends(), setup.extras.friends());

    assert!(Arc::ptr_eq(&first.unwrap(), second.as_ref().unwrap()));
    assert_eq!(calls(&setup), 1);
    let friends = setup.extras.friends().await.unwrap();
    assert_eq!(calls(&setup), 2);
    assert_eq!(friends.len(), 1);
    assert_eq!(friends[0].user.id, "ann");
    assert_eq!(friends[0].context.as_ref().unwrap().name, "Mix");
    assert!(!friends[0].playing_now);
}

#[tokio::test]
async fn nobody_to_show_is_not_an_error() {
    let setup = answering(json!({})).await;

    assert!(setup.extras.friends().await.unwrap().is_empty());
}

#[tokio::test(start_paused = true)]
async fn waits_as_long_as_spotify_asks() {
    let setup = Setup::ready(|call| match call {
        Call::Friends => Err(Error::RateLimited {
            retry_after_secs: 120,
        }),
        _ => bytes(&json!({"name": "Ann"})),
    })
    .await;

    for _ in 0..3 {
        let error = setup.extras.friends().await.unwrap_err();
        assert!(matches!(error, Error::RateLimited { .. }));
    }
    assert_eq!(calls(&setup), 1);
    // Other services aren't affected.
    setup.extras.profile("ann").await.unwrap();

    tokio::time::sleep(Duration::from_secs(121)).await;
    setup.extras.friends().await.unwrap_err();
    assert_eq!(calls(&setup), 3);
}

#[tokio::test]
async fn a_refused_query_is_not_sent_again() {
    let setup = Setup::ready(|_| Err(Error::QueryRefused)).await;

    for _ in 0..2 {
        let error = setup.extras.new_releases().await.unwrap_err();
        assert!(matches!(error, Error::QueryRefused));
    }
    assert_eq!(calls(&setup), 1);
}

#[tokio::test]
async fn nothing_is_asked_while_the_connection_is_down() {
    let setup = answering(json!({})).await;

    setup.fake.closed.store(true, Ordering::Relaxed);

    assert!(matches!(
        setup.extras.friends().await,
        Err(Error::NotAvailable)
    ));
    assert_eq!(calls(&setup), 0);
}

#[tokio::test(start_paused = true)]
async fn a_service_that_never_answers_is_left_alone_for_a_while() {
    let setup = answering(json!({})).await;
    setup.fake.silent.store(true, Ordering::Relaxed);

    let first = setup.extras.friends().await;
    let second = setup.extras.friends().await;

    assert!(matches!(first, Err(Error::Network)));
    assert!(matches!(second, Err(Error::RateLimited { .. })));
    assert_eq!(calls(&setup), 1);
}
