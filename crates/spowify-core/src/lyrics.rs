//! Finds lyrics. The only source so far is LRCLIB, and it is only asked if the user turned lyrics on.

use std::collections::VecDeque;
use std::future::Future;
use std::time::{Duration, Instant};

use reqwest::header::RETRY_AFTER;
use reqwest::{Response, StatusCode};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use tokio::sync::Mutex;

use crate::error::{AppError, ErrorKind, Result};

const LRCLIB: &str = "https://lrclib.net";
const USER_AGENT: &str = concat!("Spowify/", env!("CARGO_PKG_VERSION"));
const TIMEOUT: Duration = Duration::from_secs(15);
const DEFAULT_WAIT: Duration = Duration::from_secs(60);
const MAX_WAIT: Duration = Duration::from_secs(24 * 60 * 60);
/// The largest answer to read.
const MAX_BYTES: usize = 2 * 1024 * 1024;
/// How many songs to remember lyrics for.
const REMEMBERED: usize = 40;
/// How much the length of a search result may differ from the song.
const LENGTH_SLACK_SECS: f64 = 3.0;

/// What a source needs to know to find a song's lyrics.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Song {
    pub title: String,
    pub artist: String,
    pub album: String,
    pub duration_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Line {
    pub at_ms: u64,
    /// Empty while nobody sings.
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Lyrics {
    /// The lines in the order they are sung.
    Timed(Vec<Line>),
    Plain(Vec<String>),
    Instrumental,
    /// The source doesn't have this song.
    Missing,
}

pub trait LyricsSource: Send + Sync {
    fn find(&self, song: &Song) -> impl Future<Output = Result<Lyrics>> + Send;
}

/// Finds lyrics on <https://lrclib.net>.
pub struct Lrclib {
    http: reqwest::Client,
    address: String,
    state: Mutex<State>,
}

#[derive(Default)]
struct State {
    /// The lyrics found lately. The newest come first.
    found: VecDeque<(Song, Lyrics)>,
    /// LRCLIB asked not to be called before this time.
    blocked_until: Option<Instant>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Record {
    #[serde(default)]
    track_name: String,
    #[serde(default)]
    artist_name: String,
    duration: Option<f64>,
    #[serde(default)]
    instrumental: bool,
    plain_lyrics: Option<String>,
    synced_lyrics: Option<String>,
}

impl Lrclib {
    pub fn new() -> Result<Self> {
        Self::build(reqwest::Client::builder(), LRCLIB.to_owned())
    }

    fn build(http: reqwest::ClientBuilder, address: String) -> Result<Self> {
        let http = http
            .user_agent(USER_AGENT)
            .timeout(TIMEOUT)
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|_| AppError::new(ErrorKind::Internal, "Couldn't set up lyrics."))?;
        Ok(Self {
            http,
            address,
            state: Mutex::default(),
        })
    }

    async fn ask(&self, state: &mut State, song: &Song) -> Result<Lyrics> {
        let seconds = (song.duration_ms as f64 / 1000.0).round().to_string();
        let exact = [
            ("track_name", song.title.as_str()),
            ("artist_name", &song.artist),
            ("album_name", &song.album),
            ("duration", &seconds),
        ];
        if let Some(record) = self.get::<Record>(state, "/api/get", &exact).await? {
            return Ok(record.into());
        }
        let results = self
            .get::<Vec<Record>>(state, "/api/search", &exact[..2])
            .await?;
        let mut matches: Vec<Record> = results.unwrap_or_default();
        matches.retain(|record| record.is_for(song));
        let timed = matches
            .iter()
            .position(|record| record.synced_lyrics.is_some());
        let best = matches.into_iter().nth(timed.unwrap_or(0));
        Ok(best.map_or(Lyrics::Missing, Into::into))
    }

    /// Returns `None` if LRCLIB has nothing.
    async fn get<T: DeserializeOwned>(
        &self,
        state: &mut State,
        path: &str,
        query: &[(&str, &str)],
    ) -> Result<Option<T>> {
        let request = self.http.get(format!("{}{path}", self.address));
        let response = request.query(query).send().await.map_err(|_| offline())?;
        match response.status() {
            StatusCode::NOT_FOUND => return Ok(None),
            StatusCode::TOO_MANY_REQUESTS => {
                let wait = wait_time(&response);
                state.blocked_until = Some(Instant::now() + wait);
                return Err(busy(wait));
            }
            status if !status.is_success() => {
                tracing::warn!(status = status.as_u16(), "LRCLIB failed");
                return Err(offline());
            }
            _ => {}
        }
        let body = read(response).await?;
        serde_json::from_slice(&body).map(Some).map_err(|error| {
            tracing::warn!(%error, "LRCLIB sent an answer that can't be read");
            offline()
        })
    }
}

impl LyricsSource for Lrclib {
    /// # Errors
    ///
    /// Fails if LRCLIB can't be reached or asked for a pause.
    async fn find(&self, song: &Song) -> Result<Lyrics> {
        // Holding this during the request keeps it to one request at a time.
        let mut state = self.state.lock().await;
        if let Some((_, lyrics)) = state.found.iter().find(|(known, _)| known == song) {
            return Ok(lyrics.clone());
        }
        let blocked = state.blocked_until;
        if let Some(wait) = blocked.and_then(|until| until.checked_duration_since(Instant::now())) {
            return Err(busy(wait));
        }
        let lyrics = self.ask(&mut state, song).await?;
        state.found.push_front((song.clone(), lyrics.clone()));
        state.found.truncate(REMEMBERED);
        Ok(lyrics)
    }
}

impl Record {
    fn is_for(&self, song: &Song) -> bool {
        let seconds = song.duration_ms as f64 / 1000.0;
        let same_length = self
            .duration
            .is_some_and(|length| (length - seconds).abs() <= LENGTH_SLACK_SECS);
        same_length
            && simple(&self.track_name) == simple(&song.title)
            && simple(&self.artist_name) == simple(&song.artist)
    }
}

impl From<Record> for Lyrics {
    fn from(record: Record) -> Self {
        if record.instrumental {
            return Self::Instrumental;
        }
        let timed = record.synced_lyrics.as_deref().map(parse_lrc);
        if let Some(lines) = timed.filter(|lines| !lines.is_empty()) {
            return Self::Timed(lines);
        }
        match record.plain_lyrics.as_deref().map(str::trim) {
            Some(text) if !text.is_empty() => {
                Self::Plain(text.lines().map(|line| line.trim().to_owned()).collect())
            }
            _ => Self::Missing,
        }
    }
}

/// Reads LRC text, where each line starts with one or more times, such as `[00:17.12]`. Lines
/// without a time are left out.
fn parse_lrc(text: &str) -> Vec<Line> {
    let mut lines = Vec::new();
    for mut rest in text.lines().map(str::trim) {
        let first = lines.len();
        while let Some((at_ms, after)) = leading_time(rest) {
            lines.push(Line {
                at_ms,
                text: String::new(),
            });
            rest = after.trim_start();
        }
        for line in &mut lines[first..] {
            rest.clone_into(&mut line.text);
        }
    }
    lines.sort_by_key(|line| line.at_ms);
    lines
}

/// Splits a time from the start of a line.
fn leading_time(line: &str) -> Option<(u64, &str)> {
    let (time, rest) = line.strip_prefix('[')?.split_once(']')?;
    let (minutes, seconds) = time.split_once(':')?;
    let minutes: u32 = minutes.parse().ok()?;
    let seconds: f64 = seconds.parse().ok()?;
    if !(0.0..60.0).contains(&seconds) {
        return None;
    }
    let at_ms = u64::from(minutes) * 60_000 + (seconds * 1000.0).round() as u64;
    Some((at_ms, rest))
}

/// Leaves only lowercase letters and digits, to compare names.
fn simple(name: &str) -> String {
    let characters = name.chars().filter(|c| c.is_alphanumeric());
    characters.flat_map(char::to_lowercase).collect()
}

async fn read(mut response: Response) -> Result<Vec<u8>> {
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|_| offline())? {
        if body.len() + chunk.len() > MAX_BYTES {
            tracing::warn!("LRCLIB sent too much");
            return Err(offline());
        }
        body.extend_from_slice(&chunk);
    }
    Ok(body)
}

fn wait_time(response: &Response) -> Duration {
    let header = response.headers().get(RETRY_AFTER);
    let seconds = header.and_then(|value| value.to_str().ok()?.trim().parse().ok());
    seconds
        .map_or(DEFAULT_WAIT, Duration::from_secs)
        .min(MAX_WAIT)
}

fn busy(wait: Duration) -> AppError {
    AppError {
        retry_after_secs: Some(wait.as_secs()),
        ..AppError::new(
            ErrorKind::RateLimited,
            "LRCLIB is busy. Try again in a while.",
        )
    }
}

fn offline() -> AppError {
    AppError::new(ErrorKind::Network, "Couldn't get lyrics from LRCLIB.")
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;
    use crate::spotify::testing::{Reply, Request, Server};

    fn song() -> Song {
        Song {
            title: "Paper Boats".into(),
            artist: "The Lanterns".into(),
            album: "Harbour".into(),
            duration_ms: 201_400,
        }
    }

    fn record(title: &str, duration: f64, synced: Option<&str>) -> Value {
        json!({
            "id": 1, "trackName": title, "artistName": "the lanterns", "albumName": "x",
            "duration": duration, "instrumental": false,
            "plainLyrics": "One\n\nTwo", "syncedLyrics": synced,
        })
    }

    fn source(server: &Server) -> Lrclib {
        let http = reqwest::Client::builder().no_proxy();
        Lrclib::build(http, server.url().to_owned()).unwrap()
    }

    async fn answering(
        reply: impl Fn(&Request) -> Reply + Send + Sync + 'static,
    ) -> (Server, Lrclib) {
        let server = Server::start(reply).await;
        let source = source(&server);
        (server, source)
    }

    #[tokio::test]
    async fn asks_once_for_the_exact_song() {
        let body = record("Paper Boats", 201.0, Some("[00:17.12] One\n[00:20.5]\n")).to_string();
        let (server, source) = answering(move |_| Reply::json(&body)).await;

        let lyrics = source.find(&song()).await.unwrap();
        assert_eq!(source.find(&song()).await.unwrap(), lyrics);

        let lines = [(17_120, "One"), (20_500, "")].map(|(at_ms, text)| Line {
            at_ms,
            text: text.into(),
        });
        assert_eq!(lyrics, Lyrics::Timed(lines.into()));
        let requests = server.requests();
        assert_eq!(requests.len(), 1);
        assert_eq!(requests[0].path, "/api/get");
        assert_eq!(requests[0].query("track_name"), "Paper Boats");
        assert_eq!(requests[0].query("artist_name"), "The Lanterns");
        assert_eq!(requests[0].query("album_name"), "Harbour");
        assert_eq!(requests[0].query("duration"), "201");
        assert_eq!(requests[0].header("user-agent"), USER_AGENT);
    }

    #[tokio::test]
    async fn a_search_only_accepts_the_same_song() {
        let search = |results: Value| {
            let results = results.to_string();
            move |request: &Request| match request.path.as_str() {
                "/api/get" => Reply::new(404, "{}"),
                _ => Reply::json(&results),
            }
        };
        let wrong = json!([
            record("Paper Boats (Live)", 201.0, None),
            record("Paper Boats", 240.0, None),
        ]);
        let (_server, source) = answering(search(wrong)).await;
        assert_eq!(source.find(&song()).await.unwrap(), Lyrics::Missing);

        let right = json!([
            record("Paper boats", 203.9, None),
            record("Paper boats!", 199.0, Some("[01:02.003]Two")),
        ]);
        let (_server, source) = answering(search(right)).await;
        let lyrics = source.find(&song()).await.unwrap();
        assert!(matches!(lyrics, Lyrics::Timed(lines) if lines[0].at_ms == 62_003));
    }

    #[tokio::test]
    async fn waits_as_long_as_the_server_asks() {
        let (server, source) = answering(|_| Reply::new(429, "").retry_after(120)).await;

        let first = source.find(&song()).await.unwrap_err();
        let second = source.find(&song()).await.unwrap_err();

        assert_eq!(first.retry_after_secs, Some(120));
        assert_eq!(second.kind, ErrorKind::RateLimited);
        assert_eq!(server.requests().len(), 1);
    }

    #[tokio::test]
    async fn a_failure_is_not_remembered() {
        let too_much = "x".repeat(MAX_BYTES + 1);
        for (status, body) in [(500, "secret"), (200, "not json"), (200, too_much.as_str())] {
            let reply = Reply::new(status, body);
            let (server, source) = answering(move |_| reply.clone()).await;

            let error = source.find(&song()).await.unwrap_err();
            source.find(&song()).await.unwrap_err();

            assert_eq!(error.kind, ErrorKind::Network);
            assert!(!error.message.contains("secret"));
            assert_eq!(server.requests().len(), 2);
        }
    }

    #[test]
    fn reads_every_kind_of_record() {
        let lyrics = |change: fn(&mut Value)| {
            let mut value = record("Paper Boats", 201.0, None);
            change(&mut value);
            Lyrics::from(serde_json::from_value::<Record>(value).unwrap())
        };
        assert_eq!(
            lyrics(|_| {}),
            Lyrics::Plain(["One", "", "Two"].map(Into::into).into())
        );
        assert_eq!(
            lyrics(|value| value["instrumental"] = true.into()),
            Lyrics::Instrumental
        );
        assert_eq!(
            lyrics(|value| value["plainLyrics"] = Value::Null),
            Lyrics::Missing
        );
    }

    #[test]
    fn reads_repeated_lines_and_skips_what_has_no_time() {
        let lines = parse_lrc(
            "[ar:Someone]\n[00:30.00][00:10.00] Again\nNo time\n[00:20.00]Once\r\n[00:99.00]Bad",
        );
        let lines: Vec<_> = lines.iter().map(|l| (l.at_ms, l.text.as_str())).collect();
        assert_eq!(
            lines,
            [(10_000, "Again"), (20_000, "Once"), (30_000, "Again")]
        );
    }

    #[tokio::test]
    async fn forgets_the_oldest_songs() {
        let body = record("x", 1.0, None).to_string();
        let (server, source) = answering(move |_| Reply::json(&body)).await;
        let numbered = |n: usize| Song {
            title: n.to_string(),
            ..song()
        };
        for n in 0..=REMEMBERED {
            source.find(&numbered(n)).await.unwrap();
        }
        assert_eq!(source.state.lock().await.found.len(), REMEMBERED);
        source.find(&numbered(0)).await.unwrap();
        assert_eq!(server.requests().len(), REMEMBERED + 2);
    }
}
