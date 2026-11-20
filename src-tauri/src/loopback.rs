//! The listener on this PC that a browser sign-in comes back to (OAuth 2.0
//! for native apps, RFC 8252): the system browser opens the provider's
//! consent page, the provider sends the browser to
//! `http://localhost:<port>/?code=…&state=…`, and this listener takes that
//! one request. Used by the Microsoft sign-in; Google keeps its own copy in
//! `google/oauth.rs` for now.
//!
//! It listens on `127.0.0.1:<random port>` and, when it can, on
//! `[::1]:<the same port>` too, since a browser may try IPv6 first for
//! `localhost`. It takes one request at a time, from this PC only; it reads at
//! most 8 KB of each request, for at most five seconds, and answers only
//! `GET /?…` (a redirect address without a path comes back with a slash,
//! `http://localhost:<port>/?code=…`). The `state` is checked before anything
//! else: an answer without this sign-in's state is turned away and the wait
//! goes on, so that a stray request or a page that guesses the port cannot
//! end the sign-in. Every text on the pages it answers with is escaped.

use std::io::ErrorKind;
use std::net::{Ipv4Addr, Ipv6Addr};
use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

use crate::google::http::decode;

/// One request to the listener is read for at most this long.
pub const READ_LIMIT: Duration = Duration::from_secs(5);
/// And at most this much of it.
pub const MAX_HEAD: usize = 8 * 1024;
/// Ports tried for one where both addresses are free.
const BIND_TRIES: usize = 5;

pub const DENIED: &str = "You did not allow Tickpane in the browser.";
pub const NOT_THIS_SIGN_IN: &str = "This answer did not belong to the sign-in Tickpane is waiting for, so it was ignored. You can close this tab.";
pub const TRY_AGAIN_PAGE: &str = "You can close this tab and try again from Tickpane.";

/// The listener: IPv4 always, IPv6 on the same port when this PC has it.
pub struct Listener {
    v4: TcpListener,
    v6: Option<TcpListener>,
    port: u16,
}

impl Listener {
    pub fn port(&self) -> u16 {
        self.port
    }

    /// Whether it listens on `[::1]` too.
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn has_v6(&self) -> bool {
        self.v6.is_some()
    }

    /// The next connection, on either address.
    async fn accept(&self) -> std::io::Result<TcpStream> {
        match &self.v6 {
            // Both `accept`s may be dropped unfinished: tokio's are cancel safe.
            Some(v6) => tokio::select! {
                taken = self.v4.accept() => taken.map(|(stream, _)| stream),
                taken = v6.accept() => taken.map(|(stream, _)| stream),
            },
            None => self.v4.accept().await.map(|(stream, _)| stream),
        }
    }
}

/// Listens on a random free port of `127.0.0.1`, and on `[::1]` at the same
/// port when it can: a port whose IPv6 twin is taken is given up for another,
/// a few times; a PC without IPv6 has the IPv4 one only. The error is a
/// sentence for the user.
pub async fn bind() -> Result<Listener, String> {
    let failed = |error: std::io::Error| format!("Tickpane could not get ready for the browser's answer ({error}).");
    let mut last = None;
    for _ in 0..BIND_TRIES {
        let v4 = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.map_err(failed)?;
        let port = v4.local_addr().map_err(failed)?.port();
        match TcpListener::bind((Ipv6Addr::LOCALHOST, port)).await {
            Ok(v6) => return Ok(Listener { v4, v6: Some(v6), port }),
            // Another program has the IPv6 twin of this port: try another.
            Err(error) if error.kind() == ErrorKind::AddrInUse => last = Some(Listener { v4, v6: None, port }),
            // No IPv6 here: the browser can only use IPv4.
            Err(_) => return Ok(Listener { v4, v6: None, port }),
        }
    }
    last.ok_or_else(|| "Tickpane could not get ready for the browser's answer.".to_string())
}

/// What the browser brought.
#[derive(Debug, PartialEq, Eq)]
pub enum Callback {
    Code(String),
    /// Why it cannot be used, for the user.
    Failed(String),
    /// Not this sign-in's answer (no state, or another one): it is turned
    /// away and the wait goes on.
    Stray,
}

/// Waits for the one request that answers the sign-in waiting with `state`,
/// answering anything else (404, or 400 for another sign-in's answer).
/// Returns what it brought and the connection to answer on. `provider`
/// names the service in the sentences, such as "Microsoft".
pub async fn receive(listener: &Listener, state: &str, provider: &str) -> (Callback, TcpStream) {
    loop {
        let mut stream = match listener.accept().await {
            Ok(stream) => stream,
            Err(error) => {
                eprintln!("loopback: the sign-in listener could not take a connection ({error})");
                tokio::time::sleep(Duration::from_millis(50)).await;
                continue;
            }
        };
        let Ok(head) = tokio::time::timeout(READ_LIMIT, read_head(&mut stream)).await else {
            continue;
        };
        if head.is_empty() {
            continue;
        }
        match query_of(&head).map(|query| callback_of(&query, state, provider)) {
            Some(Callback::Stray) => respond(&mut stream, 400, "Bad Request", &page(&[NOT_THIS_SIGN_IN])).await,
            Some(callback) => return (callback, stream),
            None => respond(&mut stream, 404, "Not Found", &page(&["Not found."])).await,
        }
    }
}

/// Reads a request's head: up to the blank line, the end of the connection, or `MAX_HEAD` bytes.
async fn read_head(stream: &mut TcpStream) -> Vec<u8> {
    let mut head = Vec::new();
    let mut buffer = [0u8; 1024];
    while head.len() < MAX_HEAD {
        let room = (MAX_HEAD - head.len()).min(buffer.len());
        match stream.read(&mut buffer[..room]).await {
            Ok(0) | Err(_) => break,
            Ok(read) => {
                head.extend_from_slice(&buffer[..read]);
                if head.windows(4).any(|window| window == b"\r\n\r\n") || head.windows(2).any(|window| window == b"\n\n") {
                    break;
                }
            }
        }
    }
    head
}

/// The query of a `GET /?…` request; `None` for anything else.
fn query_of(head: &[u8]) -> Option<String> {
    let text = std::str::from_utf8(head).ok()?;
    let line = text.split_once('\n')?.0.trim_end_matches('\r');
    let mut parts = line.split(' ');
    let (method, target, version) = (parts.next()?, parts.next()?, parts.next()?);
    if method != "GET" || !version.starts_with("HTTP/") || parts.next().is_some() {
        return None;
    }
    target.strip_prefix("/?").map(str::to_string)
}

/// What a query from the browser means for the sign-in waiting with `state`.
fn callback_of(query: &str, state: &str, provider: &str) -> Callback {
    let pairs: Vec<(String, String)> = query
        .split('&')
        .filter(|pair| !pair.is_empty())
        .map(|pair| {
            let (name, value) = pair.split_once('=').unwrap_or((pair, ""));
            (decode(name), decode(value))
        })
        .collect();
    let get = |name: &str| pairs.iter().find(|(key, _)| key == name).map(|(_, value)| value.as_str());
    // The state first: the provider sends it back with an error too.
    if get("state") != Some(state) {
        return Callback::Stray;
    }
    if let Some(error) = get("error") {
        if error == "access_denied" {
            return Callback::Failed(DENIED.to_string());
        }
        let code = get("error_description").and_then(aadsts).map(|code| format!(", {code}")).unwrap_or_default();
        return Callback::Failed(format!("{provider} did not sign you in ({}{code}).", tidy(error)));
    }
    match get("code").filter(|code| !code.is_empty()) {
        Some(code) => Callback::Code(code.to_string()),
        None => Callback::Failed(format!("{provider}'s answer held no sign-in. Try again.")),
    }
}

/// An error code from the provider, kept to the characters such codes have.
pub fn tidy(code: &str) -> String {
    let kept: String = code.chars().filter(|character| character.is_ascii_alphanumeric() || matches!(character, '_' | '-' | '.')).take(64).collect();
    if kept.is_empty() {
        "no reason given".to_string()
    } else {
        kept
    }
}

/// Microsoft's numbered error in a description, such as `AADSTS65004` in
/// "AADSTS65004: User declined to consent…": the word and its digits only.
pub fn aadsts(description: &str) -> Option<String> {
    let at = description.find("AADSTS")?;
    let digits: String = description[at + 6..].chars().take_while(char::is_ascii_digit).take(10).collect();
    (!digits.is_empty()).then(|| format!("AADSTS{digits}"))
}

/// A small page for the browser: no outside resources, every text escaped.
pub fn page(lines: &[&str]) -> String {
    let paragraphs: String = lines.iter().map(|line| format!("<p>{}</p>", escape(line))).collect();
    format!(
        "<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width\"><title>Tickpane</title></head>\
         <body style=\"font-family:system-ui,sans-serif;margin:3em auto;max-width:36em;padding:0 1em;line-height:1.5\">{paragraphs}</body></html>"
    )
}

pub fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for character in text.chars() {
        match character {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            other => out.push(other),
        }
    }
    out
}

/// Answers the browser and closes the connection. A browser that has gone is no matter.
pub async fn respond(stream: &mut TcpStream, status: u16, reason: &str, body: &str) {
    let head = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\
         X-Content-Type-Options: nosniff\r\nReferrer-Policy: no-referrer\r\nContent-Security-Policy: default-src 'none'; style-src 'unsafe-inline'\r\n\r\n",
        body.len()
    );
    let write = async {
        stream.write_all(head.as_bytes()).await?;
        stream.write_all(body.as_bytes()).await?;
        stream.shutdown().await
    };
    let _ = tokio::time::timeout(READ_LIMIT, write).await;
}

#[cfg(test)]
mod tests {
    use std::io::{Read, Write};
    use std::net::TcpStream as StdStream;

    use super::*;

    fn run<T>(future: impl std::future::Future<Output = T>) -> T {
        tauri::async_runtime::block_on(future)
    }

    /// Plays the browser: sends `request` to `address` and returns the whole answer.
    fn browser(address: (&str, u16), request: &str) -> String {
        let mut stream = StdStream::connect(address).unwrap();
        stream.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
        stream.write_all(request.as_bytes()).unwrap();
        let mut answer = String::new();
        let _ = stream.read_to_string(&mut answer);
        answer
    }

    #[test]
    fn only_a_get_of_the_root_with_a_query_counts() {
        assert_eq!(query_of(b"GET /?state=a&code=b HTTP/1.1\r\nHost: localhost\r\n\r\n").as_deref(), Some("state=a&code=b"));
        assert_eq!(query_of(b"GET /?x HTTP/1.0\n\n").as_deref(), Some("x"));
        for odd in [
            &b"GET /favicon.ico HTTP/1.1\r\n\r\n"[..],
            b"POST /?code=b HTTP/1.1\r\n\r\n",
            b"GET / HTTP/1.1\r\n\r\n",
            b"GET /callback?code=b HTTP/1.1\r\n\r\n",
            b"GET /?a HTTP/1.1 extra\r\n\r\n",
            b"GET /?a\r\n\r\n",
            b"GET /?a HTTP/1.1",
            b"\xff\xfe",
        ] {
            assert_eq!(query_of(odd), None, "{:?}", String::from_utf8_lossy(odd));
        }
    }

    #[test]
    fn the_state_is_checked_first_then_an_error_then_the_code() {
        let of = |query: &str| callback_of(query, "s1", "Microsoft");
        assert_eq!(of("code=M.C5_BAY.2.U.abc%2Bdef&state=s1"), Callback::Code("M.C5_BAY.2.U.abc+def".into()));
        assert_eq!(of("error=access_denied&error_description=AADSTS65004%3A+User+declined+to+consent.&state=s1"), Callback::Failed(DENIED.into()));
        assert_eq!(
            of("error=invalid_request&error_description=AADSTS50011%3A+The+redirect+URI+does+not+match.&state=s1"),
            Callback::Failed("Microsoft did not sign you in (invalid_request, AADSTS50011).".into())
        );
        assert_eq!(of("error=server_error&state=s1"), Callback::Failed("Microsoft did not sign you in (server_error).".into()));
        assert_eq!(of("state=s1&error=%3Cscript%3E"), Callback::Failed("Microsoft did not sign you in (script).".into()));
        // Without this sign-in's state nothing counts, an error neither.
        assert_eq!(of("state=s2&code=c"), Callback::Stray);
        assert_eq!(of("code=c"), Callback::Stray);
        assert_eq!(of("error=access_denied"), Callback::Stray);
        assert_eq!(of("error=x&state=s2"), Callback::Stray);
        assert_eq!(of("state=s1"), Callback::Failed("Microsoft's answer held no sign-in. Try again.".into()));
        assert_eq!(of("state=s1&code="), Callback::Failed("Microsoft's answer held no sign-in. Try again.".into()));
    }

    #[test]
    fn microsoft_s_numbered_errors_are_read_out_of_a_description() {
        assert_eq!(aadsts("AADSTS7000218: The request body must contain client_secret.").as_deref(), Some("AADSTS7000218"));
        assert_eq!(aadsts("Trace: x AADSTS50011 y").as_deref(), Some("AADSTS50011"));
        assert_eq!(aadsts("AADSTS: none"), None);
        assert_eq!(aadsts("nothing"), None);
        assert_eq!(tidy("invalid_grant"), "invalid_grant");
        assert_eq!(tidy("<>"), "no reason given");
    }

    #[test]
    fn the_page_for_the_browser_escapes_every_text() {
        let shown = page(&["<b>\"Tom\" & 'Ann'</b>"]);
        assert!(shown.contains("<p>&lt;b&gt;&quot;Tom&quot; &amp; &#39;Ann&#39;&lt;/b&gt;</p>"), "{shown}");
        assert!(!shown.contains("http"), "no outside resources: {shown}");
    }

    #[test]
    fn the_listener_takes_the_answer_on_either_address_and_turns_away_the_rest() {
        let listener = run(bind()).unwrap();
        let port = listener.port();
        assert_ne!(port, 0);
        let v6 = listener.has_v6();
        let waiter = std::thread::spawn(move || {
            // Another tab's request, a stray answer and a silent connection: none ends the wait.
            let favicon = browser(("127.0.0.1", port), "GET /favicon.ico HTTP/1.1\r\n\r\n");
            assert!(favicon.starts_with("HTTP/1.1 404"), "{favicon}");
            let stray = browser(("127.0.0.1", port), "GET /?state=other&code=c HTTP/1.1\r\n\r\n");
            assert!(stray.starts_with("HTTP/1.1 400") && stray.contains("did not belong to the sign-in"), "{stray}");
            drop(StdStream::connect(("127.0.0.1", port)).unwrap());
            let long = format!("GET /x{} HTTP/1.1\r\n", "a".repeat(9_000));
            let mut stream = StdStream::connect(("127.0.0.1", port)).unwrap();
            let _ = stream.write_all(long.as_bytes());
            drop(stream);
            // The answer itself, over IPv6 when the listener has it.
            let host = if v6 { "::1" } else { "127.0.0.1" };
            let mut stream = StdStream::connect((host, port)).unwrap();
            stream.write_all(b"GET /?code=the-code&state=s1 HTTP/1.1\r\nHost: localhost\r\n\r\n").unwrap();
            stream.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
            let mut answer = String::new();
            let _ = stream.read_to_string(&mut answer);
            answer
        });
        let (callback, mut stream) = run(receive(&listener, "s1", "Microsoft"));
        assert_eq!(callback, Callback::Code("the-code".into()));
        run(respond(&mut stream, 200, "OK", &page(&["Done."])));
        drop(stream);
        let answer = waiter.join().unwrap();
        assert!(answer.starts_with("HTTP/1.1 200 OK\r\n"), "{answer}");
        for header in ["Content-Type: text/html; charset=utf-8", "Cache-Control: no-store", "Connection: close", "Content-Security-Policy: default-src 'none'"] {
            assert!(answer.contains(header), "{header}: {answer}");
        }
        assert!(answer.contains("<p>Done.</p>"));
    }

    #[test]
    fn an_ipv4_only_answer_is_taken_too() {
        let listener = run(bind()).unwrap();
        let port = listener.port();
        let waiter = std::thread::spawn(move || browser(("127.0.0.1", port), "GET /?state=s1&error=access_denied HTTP/1.1\r\n\r\n"));
        let (callback, mut stream) = run(receive(&listener, "s1", "Microsoft"));
        assert_eq!(callback, Callback::Failed(DENIED.into()));
        run(respond(&mut stream, 400, "Bad Request", &page(&[DENIED, TRY_AGAIN_PAGE])));
        drop(stream);
        assert!(waiter.join().unwrap().contains(DENIED));
    }
}
