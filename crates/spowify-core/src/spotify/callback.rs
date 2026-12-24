//! The local server that Spotify redirects to after sign-in.

use std::time::Duration;

use futures_util::StreamExt;
use futures_util::stream::FuturesUnordered;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

use crate::error::{AppError, ErrorKind, Result};

use super::{internal, page};

pub(super) const TIMEOUT: Duration = Duration::from_secs(5 * 60);
const PATH: &str = "/login";
const MAX_REQUEST: usize = 8 * 1024;
const MAX_CONNECTIONS: usize = 16;
const IO_TIMEOUT: Duration = Duration::from_secs(5);
const NOT_FOUND: &str = "HTTP/1.1 404 Not Found\r\nContent-Type: text/plain; charset=utf-8\r\n\
    Content-Length: 13\r\nCache-Control: no-store\r\nConnection: close\r\n\r\nNothing here.";

#[derive(Debug, PartialEq)]
enum Callback {
    Code(String),
    /// The user pressed Cancel.
    Denied,
    /// Spotify reported another error.
    Failed,
    Unrelated,
}

/// The local server for one sign-in.
pub struct CallbackListener(TcpListener);

impl CallbackListener {
    pub async fn bind(port: u16) -> Result<Self> {
        TcpListener::bind(("127.0.0.1", port))
            .await
            .map(Self)
            .map_err(|_| {
                internal(&format!(
                    "Couldn't start sign-in because port {port} is in use by another program. \
                     Close it, then try again."
                ))
            })
    }

    pub fn redirect_uri(&self) -> Result<String> {
        let address = self
            .0
            .local_addr()
            .map_err(|_| internal("Couldn't start sign-in."))?;
        Ok(format!("http://127.0.0.1:{}{PATH}", address.port()))
    }

    /// Waits for the sign-in code. Takes `self`, so that the port is free afterwards.
    pub async fn wait_for_code(self, state: &str, timeout: Duration) -> Result<String> {
        tokio::time::timeout(timeout, self.accept_until_answered(state))
            .await
            .map_err(|_| not_signed_in("Sign-in timed out. Try again."))?
    }

    async fn accept_until_answered(&self, state: &str) -> Result<String> {
        // Browsers open extra connections that send nothing, so handle them all at the same time.
        let mut connections = FuturesUnordered::new();
        loop {
            tokio::select! {
                accepted = self.0.accept(), if connections.len() < MAX_CONNECTIONS => {
                    let (stream, _) = accepted.map_err(|_| internal("Sign-in was interrupted."))?;
                    connections.push(serve(stream, state));
                }
                Some(callback) = connections.next() => match callback {
                    Callback::Code(code) => return Ok(code),
                    Callback::Denied => return Err(not_signed_in("Sign-in was declined.")),
                    Callback::Failed => {
                        return Err(not_signed_in("Spotify couldn't sign you in. Try again."));
                    }
                    Callback::Unrelated => {}
                },
            }
        }
    }
}

async fn serve(mut stream: TcpStream, state: &str) -> Callback {
    let callback = match tokio::time::timeout(IO_TIMEOUT, read_head(&mut stream)).await {
        Ok(Some(head)) => parse(&head, state),
        _ => Callback::Unrelated,
    };
    let response = match callback {
        Callback::Code(_) => page::response(
            "You're signed in",
            "Go back to Spowify. You can close this tab.",
        ),
        Callback::Denied => page::response(
            "Sign-in cancelled",
            "You pressed Cancel at Spotify. Go back to Spowify and try again.",
        ),
        Callback::Failed => page::response(
            "Something went wrong",
            "Spotify couldn't sign you in. Go back to Spowify and try again.",
        ),
        Callback::Unrelated => NOT_FOUND.to_owned(),
    };
    // The code is already known, so ignore errors when replying to the browser.
    let _ = tokio::time::timeout(IO_TIMEOUT, async {
        stream.write_all(response.as_bytes()).await?;
        stream.shutdown().await
    })
    .await;
    callback
}

/// Reads the request headers. Returns `None` if they are incomplete or too long.
async fn read_head(stream: &mut TcpStream) -> Option<String> {
    let mut request = Vec::new();
    let mut chunk = [0_u8; 1024];
    while !request.windows(4).any(|window| window == b"\r\n\r\n") {
        let read = stream.read(&mut chunk).await.ok()?;
        if read == 0 || request.len() + read > MAX_REQUEST {
            return None;
        }
        request.extend_from_slice(&chunk[..read]);
    }
    String::from_utf8(request).ok()
}

fn parse(head: &str, state: &str) -> Callback {
    let mut request_line = head.lines().next().unwrap_or_default().split(' ');
    let (Some("GET"), Some(target)) = (request_line.next(), request_line.next()) else {
        return Callback::Unrelated;
    };
    let Some((PATH, query)) = target.split_once('?') else {
        return Callback::Unrelated;
    };
    let find = |name: &str| {
        url::form_urlencoded::parse(query.as_bytes())
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.into_owned())
    };
    if !find("state").is_some_and(|given| same(&given, state)) {
        return Callback::Unrelated;
    }
    match find("code") {
        Some(code) if !code.is_empty() => Callback::Code(code),
        _ => match find("error").as_deref() {
            Some("access_denied") => Callback::Denied,
            Some(_) => Callback::Failed,
            None => Callback::Unrelated,
        },
    }
}

/// Compares two values in constant time, so that timing reveals nothing.
fn same(a: &str, b: &str) -> bool {
    a.len() == b.len()
        && a.bytes()
            .zip(b.bytes())
            .fold(0, |diff, (x, y)| diff | (x ^ y))
            == 0
}

fn not_signed_in(message: &str) -> AppError {
    AppError::new(ErrorKind::NotSignedIn, message)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(target: &str) -> String {
        format!("GET {target} HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n")
    }

    #[test]
    fn reads_the_code_or_the_refusal() {
        assert_eq!(
            parse(&request("/login?code=a%2Bb&state=s1"), "s1"),
            Callback::Code("a+b".into())
        );
        assert_eq!(
            parse(&request("/login?error=access_denied&state=s1"), "s1"),
            Callback::Denied
        );
    }

    #[test]
    fn ignores_wrong_state_path_and_method() {
        for head in [
            request("/login?code=a&state=other"),
            request("/login?code=a"),
            request("/favicon.ico"),
            request("/login/extra?code=a&state=s1"),
            "POST /login?code=a&state=s1 HTTP/1.1\r\n\r\n".into(),
            String::new(),
        ] {
            assert_eq!(parse(&head, "s1"), Callback::Unrelated, "{head:?}");
        }
    }

    /// Follows a redirect and returns what the browser receives.
    async fn visit(query: &str) -> String {
        let listener = CallbackListener::bind(0).await.unwrap();
        let port = listener.0.local_addr().unwrap().port();
        let browser = async {
            let mut stream = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
            let head = request(&format!("/login?{query}&state=s"));
            stream.write_all(head.as_bytes()).await.unwrap();
            let mut received = String::new();
            stream.read_to_string(&mut received).await.unwrap();
            received
        };
        let (_, received) = tokio::join!(listener.wait_for_code("s", IO_TIMEOUT), browser);
        received
    }

    #[tokio::test]
    async fn each_outcome_has_a_whole_page_that_repeats_nothing_from_the_address() {
        for (query, title) in [
            ("code=SECRET123", "You're signed in"),
            ("error=access_denied&extra=SECRET123", "Sign-in cancelled"),
            ("error=%3Cscript%3ESECRET123", "Something went wrong"),
        ] {
            let received = visit(query).await;
            let (head, body) = received.split_once("\r\n\r\n").unwrap();

            assert!(body.contains(&format!("<h1>{title}</h1>")), "{body}");
            assert!(body.ends_with("</html>"));
            assert!(head.contains(&format!("Content-Length: {}", body.len())));
            assert!(!received.contains("SECRET123"), "{query}");
            for header in [
                "Content-Type: text/html; charset=utf-8",
                "Cache-Control: no-store",
                "Referrer-Policy: no-referrer",
                "Content-Security-Policy: default-src 'none'; style-src 'sha256-",
                "Connection: close",
            ] {
                assert!(head.contains(header), "{header}");
            }
            // Nothing is loaded from the network.
            assert!(!body.contains("http://") && !body.contains("https://"));
            assert!(body.len() < 8 * 1024);
        }
    }

    #[test]
    #[ignore = "writes the pages into SPOWIFY_SNAPSHOTS"]
    fn save_the_pages() {
        let folder = std::env::var_os("SPOWIFY_SNAPSHOTS").expect("a folder");
        let folder = std::path::PathBuf::from(folder);
        std::fs::create_dir_all(&folder).expect("folder");
        for (name, title, text) in [
            (
                "browser-signed-in",
                "You're signed in",
                "Go back to Spowify. You can close this tab.",
            ),
            (
                "browser-cancelled",
                "Sign-in cancelled",
                "You pressed Cancel at Spotify. Go back to Spowify and try again.",
            ),
            (
                "browser-failed",
                "Something went wrong",
                "Spotify couldn't sign you in. Go back to Spowify and try again.",
            ),
        ] {
            let path = folder.join(format!("{name}.html"));
            std::fs::write(path, page::page(title, text)).expect("saves");
        }
    }

    #[tokio::test]
    async fn times_out_and_frees_the_port() {
        let listener = CallbackListener::bind(0).await.unwrap();
        let port = listener.0.local_addr().unwrap().port();

        let result = listener.wait_for_code("s", Duration::from_millis(10)).await;

        assert_eq!(result.unwrap_err().kind, ErrorKind::NotSignedIn);
        assert!(CallbackListener::bind(port).await.is_ok());
    }

    #[tokio::test]
    async fn an_idle_or_oversized_connection_does_not_block_the_answer() {
        let listener = CallbackListener::bind(0).await.unwrap();
        let port = listener.0.local_addr().unwrap().port();
        let browser = async {
            let _idle = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
            let mut big = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
            big.write_all(&[b'a'; MAX_REQUEST + 1]).await.unwrap();
            let mut real = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
            real.write_all(request("/login?code=ok&state=s").as_bytes())
                .await
                .unwrap();
            let mut page = Vec::new();
            real.read_to_end(&mut page).await.unwrap();
        };

        let (code, ()) = tokio::join!(listener.wait_for_code("s", IO_TIMEOUT), browser);

        assert_eq!(code.unwrap(), "ok");
    }
}
