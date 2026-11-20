//! Opening web addresses and app links in the program Windows has for them.
//!
//! The addresses come from text people write, a task's description, which
//! others can write too in a shared project, and from the task source. So only
//! two kinds are opened at all: web pages (http and https) and links of the
//! task source's own app. Anything else, a `file:` path or a scheme that
//! starts some other program, is refused, and what is opened is first made
//! into an address that no program can read as more than one.
//!
//! A test run against the mock API opens nothing: it says on the console what
//! it would have opened, so that tests do not open pages on the screen of
//! whoever is at the PC.

use std::ptr::{null, null_mut};

use windows_sys::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE};
use windows_sys::Win32::UI::Shell::{
    AssocQueryStringW, ShellExecuteW, ASSOCF_IS_PROTOCOL, ASSOCSTR_APPID, ASSOCSTR_COMMAND, ASSOCSTR_EXECUTABLE,
    SE_ERR_NOASSOC,
};
use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

use crate::source;
use crate::win;

/// Longer than this is not an address anyone means to open.
const MAX_LENGTH: usize = 4096;
/// ShellExecute returns a number above this when it worked.
const SHELL_EXECUTE_FAILED: isize = 32;

/// An address that `checked` let through, safe to hand to Windows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Link(String);

impl Link {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Checks an address and makes it safe to hand to another program. Web
/// addresses (http, https) need a host; `app_scheme` names the one other
/// scheme that is allowed, if any. Characters an address may not hold as
/// they are, such as quotes, spaces in the middle or letters outside ASCII,
/// are percent-encoded the way browsers encode them. The error is a message
/// for the user.
pub fn checked(address: &str, app_scheme: Option<&str>) -> Result<Link, String> {
    let refused = || "Only web addresses (http or https) are opened from here.".to_string();
    let address = address.trim();
    if address.is_empty() || address.len() > MAX_LENGTH || address.chars().any(char::is_control) {
        return Err(refused());
    }
    let (scheme, rest) = address.split_once("://").ok_or_else(refused)?;
    let scheme = scheme.to_ascii_lowercase();
    let web = scheme == "http" || scheme == "https";
    let app = app_scheme.is_some_and(|allowed| allowed.eq_ignore_ascii_case(&scheme));
    if web {
        // A host, perhaps after a user name, before any path, query or fragment.
        let authority = &rest[..rest.find(['/', '?', '#']).unwrap_or(rest.len())];
        let host = authority.rsplit('@').next().unwrap_or_default();
        if host.is_empty() || host.starts_with(':') {
            return Err(refused());
        }
    } else if !app || rest.is_empty() {
        return Err(refused());
    }

    let mut safe = format!("{scheme}://");
    for character in rest.chars() {
        if allowed_as_is(character) {
            safe.push(character);
        } else {
            let mut bytes = [0u8; 4];
            for byte in character.encode_utf8(&mut bytes).bytes() {
                safe.push_str(&format!("%{byte:02X}"));
            }
        }
    }
    Ok(Link(safe))
}

/// Whether an address is a page of Google Calendar, which "Open in Google
/// Calendar" may open: https on calendar.google.com, or on www.google.com
/// under /calendar/ (where Google's event links point). No user name, no
/// port, no `..` in the path. `checked` still has to let it through.
pub fn is_calendar_link(address: &str) -> bool {
    let address = address.trim();
    if address.is_empty() || address.len() > MAX_LENGTH || address.chars().any(|character| character.is_control() || character.is_whitespace()) {
        return false;
    }
    let Some((scheme, rest)) = address.split_once("://") else {
        return false;
    };
    let host_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let (host, after) = rest.split_at(host_end);
    // A user name (`calendar.google.com@elsewhere`), a port or a backslash makes it some other place.
    if !scheme.eq_ignore_ascii_case("https") || host.contains(['@', ':', '\\']) {
        return false;
    }
    let path = &after[..after.find(['?', '#']).unwrap_or(after.len())];
    if path.split('/').any(|segment| segment == ".." || segment == "." || segment.to_ascii_lowercase().contains("%2e")) {
        return false;
    }
    if host.eq_ignore_ascii_case("calendar.google.com") {
        return true;
    }
    host.eq_ignore_ascii_case("www.google.com") && path.starts_with("/calendar/")
}

/// Outlook on the web for a personal Microsoft account…
pub const OUTLOOK_PERSONAL: &str = "outlook.live.com";
/// …and for a work or school account.
pub const OUTLOOK_WORK: &str = "outlook.office365.com";

/// The host and the path (without query or fragment) of an https address
/// with nothing odd in it: no user name, no port, no backslash in the host,
/// no `.` or `..` in the path, no spaces or control characters anywhere.
fn https_parts(address: &str) -> Option<(&str, &str)> {
    let address = address.trim();
    if address.is_empty() || address.len() > MAX_LENGTH || address.chars().any(|character| character.is_control() || character.is_whitespace()) {
        return None;
    }
    let (scheme, rest) = address.split_once("://")?;
    let host_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let (host, after) = rest.split_at(host_end);
    if !scheme.eq_ignore_ascii_case("https") || host.is_empty() || host.contains(['@', ':', '\\']) {
        return None;
    }
    let path = &after[..after.find(['?', '#']).unwrap_or(after.len())];
    if path.split('/').any(|segment| segment == ".." || segment == "." || segment.to_ascii_lowercase().contains("%2e")) {
        return None;
    }
    Some((host, path))
}

/// Which Outlook on the web an address is on: `OUTLOOK_PERSONAL` for
/// outlook.live.com, `OUTLOOK_WORK` for outlook.office365.com and
/// outlook.office.com; none for any other place. Graph's `webLink` of an
/// event says it when the account's kind is not known.
pub fn outlook_host(address: &str) -> Option<&'static str> {
    let (host, _) = https_parts(address)?;
    if host.eq_ignore_ascii_case(OUTLOOK_PERSONAL) {
        Some(OUTLOOK_PERSONAL)
    } else if host.eq_ignore_ascii_case(OUTLOOK_WORK) || host.eq_ignore_ascii_case("outlook.office.com") {
        Some(OUTLOOK_WORK)
    } else {
        None
    }
}

/// Whether an address is a page of Outlook on the web's calendar, which
/// "Open in Outlook" may open: https on outlook.live.com,
/// outlook.office365.com or outlook.office.com, under /calendar/. No user
/// name, no port, no `..` in the path. `checked` still has to let it through.
pub fn is_outlook_link(address: &str) -> bool {
    https_parts(address).is_some_and(|(_, path)| path.starts_with("/calendar/")) && outlook_host(address).is_some()
}

/// What an address may hold as it is: letters, digits, and the punctuation
/// that RFC 3986 gives a meaning to, the percent sign of an encoding among it.
fn allowed_as_is(character: char) -> bool {
    character.is_ascii_alphanumeric() || "-._~:/?#[]@!$&'()*+,;=%".contains(character)
}

/// Opens a checked address in the program Windows has for it.
pub async fn open(link: Link) -> Result<(), String> {
    on_shell_thread(move || launch(&link)).await
}

/// Opens something of the task source in its desktop app, if Windows has a
/// program for `scheme`, and otherwise in the browser. `address` is told
/// whether the app is there and makes the address to open.
pub async fn open_preferring_app(
    scheme: &'static str,
    address: impl FnOnce(bool) -> Result<String, String> + Send + 'static,
) -> Result<(), String> {
    on_shell_thread(move || {
        let address = address(handles(scheme))?;
        launch(&checked(&address, Some(scheme))?)
    })
    .await
}

/// Whether Windows has a program for links of this scheme, such as the one
/// an app registers when it is installed. Asked each time: the app can be
/// installed or removed while the widget runs.
fn handles(scheme: &str) -> bool {
    let scheme = win::wide(scheme);
    // The command for a program installed the usual way, the app's identity for one from the Store.
    [ASSOCSTR_COMMAND, ASSOCSTR_EXECUTABLE, ASSOCSTR_APPID].into_iter().any(|what| {
        let mut answer = [0u16; 1024];
        let mut length = answer.len() as u32;
        let result = unsafe {
            AssocQueryStringW(ASSOCF_IS_PROTOCOL, what, scheme.as_ptr(), null(), answer.as_mut_ptr(), &mut length)
        };
        result == 0 && length > 1
    })
}

/// Runs `work` on a thread of its own, set up for the shell the way
/// ShellExecute asks: starting a browser can take a moment, and the thread
/// that draws the windows should not wait for it.
async fn on_shell_thread(work: impl FnOnce() -> Result<(), String> + Send + 'static) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        let com = unsafe { CoInitializeEx(null(), (COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) as u32) };
        let result = work();
        // Only what succeeded is undone; a failure left nothing to undo.
        if com >= 0 {
            unsafe { CoUninitialize() };
        }
        result
    })
    .await
    .map_err(|error| format!("The link could not be opened ({error})."))?
}

fn launch(link: &Link) -> Result<(), String> {
    if source::mock_mode() {
        eprintln!("open: a test run does not open {}", link.as_str());
        return Ok(());
    }
    let verb = win::wide("open");
    let file = win::wide(link.as_str());
    let result =
        unsafe { ShellExecuteW(null_mut(), verb.as_ptr(), file.as_ptr(), null(), null(), SW_SHOWNORMAL) } as isize;
    match result {
        opened if opened > SHELL_EXECUTE_FAILED => Ok(()),
        code if code == SE_ERR_NOASSOC as isize => Err("No program on this PC opens such links.".to_string()),
        code => Err(format!("Windows could not open the link (error {code}).")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn web(address: &str) -> Result<String, String> {
        checked(address, None).map(|link| link.0)
    }

    #[test]
    fn web_addresses_go_through_as_they_are() {
        for address in [
            "https://example.com",
            "https://example.com/a/b?c=d&e=f#g",
            "http://localhost:8787/control/state",
            "https://user@example.com/",
            "https://[::1]:8080/",
            "https://example.com/wiki/Plan_(2026)",
            "https://example.com/already%20encoded",
        ] {
            assert_eq!(web(address).as_deref(), Ok(address), "{address}");
        }
        // The scheme is not case sensitive; it is written the usual way. Spaces around go.
        assert_eq!(web("  HTTPS://Example.com/Path ").unwrap(), "https://Example.com/Path");
    }

    #[test]
    fn nothing_but_web_addresses_is_opened() {
        for address in [
            "javascript:alert(1)",
            "file:///C:/Windows/System32/cmd.exe",
            "file://server/share/run.exe",
            "mailto:someone@example.com",
            "ms-settings:display",
            "ms-settings://display",
            "data:text/html,<script>alert(1)</script>",
            "ftp://example.com/file",
            "todoist://task?id=1",
            "example.com",
            "//example.com",
            "",
        ] {
            assert!(web(address).is_err(), "{address} should be refused");
        }
    }

    #[test]
    fn a_web_address_needs_a_host() {
        for address in ["https://", "https:///etc/passwd", "https://?q=1", "https://#top", "https://user@/x", "https://:443/"] {
            assert!(web(address).is_err(), "{address} should be refused");
        }
    }

    #[test]
    fn what_could_split_an_address_in_two_is_encoded_or_refused() {
        // A quote could end the address on the command line of the program
        // that opens it; it, spaces and the like are encoded.
        assert_eq!(web(r#"https://example.com/a"b c<d>"#).unwrap(), "https://example.com/a%22b%20c%3Cd%3E");
        assert_eq!(web(r"https://example.com/a\b|c^d`e{f}").unwrap(), "https://example.com/a%5Cb%7Cc%5Ed%60e%7Bf%7D");
        // Letters outside ASCII, the way browsers send them.
        assert_eq!(web("https://ro.wikipedia.org/wiki/Bucureşti").unwrap(), "https://ro.wikipedia.org/wiki/Bucure%C5%9Fti");
        // Control characters, such as a line break in the middle, are refused rather than encoded.
        assert!(web("https://example.com/a\nb").is_err());
        assert!(web("https://example.com/\u{0}").is_err());
        assert!(web(&format!("https://example.com/{}", "a".repeat(MAX_LENGTH))).is_err());
    }

    #[test]
    fn an_app_scheme_is_opened_only_where_it_is_allowed() {
        let link = checked("todoist://task?id=6X7rM8997g3RQmvh", Some("todoist")).unwrap();
        assert_eq!(link.as_str(), "todoist://task?id=6X7rM8997g3RQmvh");
        assert_eq!(checked("Todoist://task?id=1", Some("todoist")).unwrap().as_str(), "todoist://task?id=1");
        assert!(checked("todoist://", Some("todoist")).is_err());
        // Allowing one app scheme allows no other, and web addresses stay allowed.
        assert!(checked("ms-settings://display", Some("todoist")).is_err());
        assert!(checked("https://app.todoist.com/app/task/1", Some("todoist")).is_ok());
    }

    #[test]
    fn only_google_calendar_s_own_pages_count_as_event_links() {
        for good in [
            "https://www.google.com/calendar/event?eid=YWJjIHRpY2twYW5lLXRlc3RAZXhhbXBsZS5jb20",
            "https://calendar.google.com/calendar/u/0/r/eventedit/abc",
            "https://calendar.google.com/",
            "https://calendar.google.com",
            "HTTPS://WWW.GOOGLE.COM/calendar/event?eid=x",
            "  https://Calendar.Google.com/calendar/event?eid=x  ",
        ] {
            assert!(is_calendar_link(good), "{good} should pass");
            assert!(checked(good, None).is_ok(), "{good}");
        }
        for bad in [
            "http://www.google.com/calendar/event?eid=x",
            "http://calendar.google.com/",
            "https://www.google.com/maps/place/x",
            "https://www.google.com/",
            "https://www.google.com/calendarx/event",
            "https://www.google.com?/calendar/event",
            "https://www.google.com#/calendar/",
            "https://google.com/calendar/event?eid=x",
            "https://calendar.google.com.evil.example/calendar/event",
            "https://evil.example/calendar.google.com/",
            "https://calendar.google.com@evil.example/",
            "https://user@calendar.google.com/",
            "https://www.google.com@evil.example/calendar/event",
            "https://calendar.google.com:8443/",
            "https://www.google.com\\@evil.example/calendar/",
            "https://www.google.com/calendar/../url?q=https://evil.example",
            "https://www.google.com/calendar/%2E%2E/url?q=x",
            "https://www.google.com/calendar/ event",
            "https://www.google.com/calendar/ev\nent",
            "javascript:alert(1)//calendar.google.com",
            "calendar.google.com/calendar",
            "",
        ] {
            assert!(!is_calendar_link(bad), "{bad:?} should be refused");
        }
    }

    #[test]
    fn only_outlook_s_own_calendar_pages_count_as_outlook_event_links() {
        for good in [
            "https://outlook.live.com/calendar/item/AAMkADAwATM0MDAAMS1iNTcwLWI2NTEtMDACLTAwCgBGAAAD%3D",
            "https://outlook.office365.com/calendar/item/AAMkAG%2BI2%2FTH%3D",
            "https://outlook.office.com/calendar/item/x",
            "HTTPS://OUTLOOK.LIVE.COM/calendar/view/day",
            "  https://Outlook.Office365.com/calendar/item/x?ref=1  ",
        ] {
            assert!(is_outlook_link(good), "{good} should pass");
            assert!(checked(good, None).is_ok(), "{good}");
        }
        for bad in [
            "http://outlook.live.com/calendar/item/x",
            "https://outlook.live.com/mail/inbox",
            "https://outlook.live.com/owa/?itemid=x&path=/calendar/item",
            "https://outlook.live.com/",
            "https://outlook.live.com",
            "https://outlook.live.com/calendarx/item",
            "https://outlook.live.com?/calendar/item",
            "https://outlook.live.com#/calendar/item",
            "https://live.com/calendar/item/x",
            "https://outlook.live.com.evil.example/calendar/item/x",
            "https://evil.example/outlook.live.com/calendar/item/x",
            "https://outlook.live.com@evil.example/calendar/item/x",
            "https://user@outlook.live.com/calendar/item/x",
            "https://outlook.live.com:8443/calendar/item/x",
            "https://outlook.live.com\\@evil.example/calendar/",
            "https://outlook.live.com/calendar/../owa/redir?url=https://evil.example",
            "https://outlook.office365.com/calendar/%2E%2E/x",
            "https://outlook.live.com/calendar/ item",
            "https://outlook.live.com/calendar/it\nem",
            "https://calendar.google.com/calendar/event?eid=x",
            "javascript:alert(1)//outlook.live.com/calendar/",
            "outlook.live.com/calendar/item/x",
            "",
        ] {
            assert!(!is_outlook_link(bad), "{bad:?} should be refused");
        }
    }

    #[test]
    fn graph_s_web_link_tells_which_outlook_an_account_uses() {
        assert_eq!(outlook_host("https://outlook.live.com/owa/?itemid=AAMk%3D&exvsurl=1&path=/calendar/item"), Some(OUTLOOK_PERSONAL));
        assert_eq!(outlook_host("https://outlook.office365.com/owa/?itemid=x"), Some(OUTLOOK_WORK));
        assert_eq!(outlook_host("https://OUTLOOK.OFFICE.COM/owa/?itemid=x"), Some(OUTLOOK_WORK));
        for elsewhere in [
            "http://outlook.live.com/owa/?itemid=x",
            "https://outlook.live.com.evil.example/owa/",
            "https://outlook.live.com@evil.example/owa/",
            "https://outlook.live.com:444/owa/",
            "https://evil.example/?u=https://outlook.live.com/",
            "https://www.outlook.com/owa/",
            "not a link",
        ] {
            assert_eq!(outlook_host(elsewhere), None, "{elsewhere}");
        }
    }

    #[test]
    fn asking_windows_about_a_scheme_does_not_fail() {
        // Every Windows has a program for web pages; nobody has one for this.
        assert!(handles("https"));
        assert!(!handles("tickpane-test-no-such-scheme"));
    }
}
