//! The page the browser shows after Spotify sends it back to the app.

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use sha2::{Digest, Sha256};

const STYLE: &str = "\
*{box-sizing:border-box;margin:0}\
body{min-height:100vh;display:flex;align-items:center;justify-content:center;padding:24px;\
background:linear-gradient(145deg,#17603c,#0b4a55 48%,#071c22);background-attachment:fixed;\
color:#f1f3f5;font:18px/1.5 Figtree,system-ui,sans-serif;text-align:center}\
main{width:100%;max-width:440px;padding:40px 32px;border-radius:24px;background:#0c0e10;\
border:1px solid #ffffff1a;box-shadow:0 24px 60px #0006;animation:in .4s ease-out}\
svg{width:96px;height:96px;margin-bottom:16px}\
h1{font-size:28px;line-height:1.25;margin-bottom:12px}\
p{color:#a9b1bb}\
@keyframes in{from{opacity:0;transform:translateY(12px)}}\
@media (prefers-reduced-motion:reduce){main{animation:none}}";

/// Takes the sign-in code out of the address bar and the history.
const SCRIPT: &str = r#"history.replaceState(null,"",location.pathname)"#;

const LOGO: &str = r##"<svg viewBox="0 0 256 256" aria-hidden="true"><path fill="#28C760" d="M128 92A76 76 0 1 1 128 244A76 76 0 1 1 128 92ZM79.11 11.35A25 62-12 1 1 104.89 132.65A25 62-12 1 1 79.11 11.35ZM176.89 11.35A25 62 12 1 1 151.11 132.65A25 62 12 1 1 176.89 11.35ZM128 149A19 19 0 1 0 128 187A19 19 0 1 0 128 149Z"/></svg>"##;

/// Returns a whole page. It only takes fixed text, so nothing from a request can end up in it.
pub(super) fn page(title: &'static str, text: &'static str) -> String {
    format!(
        "<!DOCTYPE html><html lang=\"en\"><head><meta charset=\"utf-8\">\
         <meta name=\"viewport\" content=\"width=device-width,initial-scale=1\">\
         <title>{title} - Spowify</title><style>{STYLE}</style></head>\
         <body><main>{LOGO}<h1>{title}</h1><p>{text}</p></main>\
         <script>{SCRIPT}</script></body></html>"
    )
}

/// Returns the HTTP response that shows a page.
pub(super) fn response(title: &'static str, text: &'static str) -> String {
    let body = page(title, text);
    let (style, script) = (hash(STYLE), hash(SCRIPT));
    format!(
        "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\n\
         Content-Length: {}\r\nCache-Control: no-store\r\nReferrer-Policy: no-referrer\r\n\
         X-Content-Type-Options: nosniff\r\n\
         Content-Security-Policy: default-src 'none'; style-src 'sha256-{style}'; \
         script-src 'sha256-{script}'; base-uri 'none'; form-action 'none'; \
         frame-ancestors 'none'\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )
}

/// Hashes an inline style or script, so that the security policy allows it.
fn hash(source: &str) -> String {
    STANDARD.encode(Sha256::digest(source.as_bytes()))
}
