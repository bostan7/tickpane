//! Windows notifications ("toasts"), through Windows' own WinRT API.
//! `reminders` and `focus` use this, each from its own thread and in its own
//! group.
//!
//! Windows shows a notification under the name and icon of the Start menu
//! shortcut that carries the same app ID (AppUserModelID). Tickpane's setup
//! makes that shortcut with the app's identifier, which is the ID used here.
//!
//! A click on a notification or one of its buttons reaches the copy that
//! showed it, for as long as that copy runs (the `Activated` event). There is
//! no COM server for Windows to start Tickpane with, so a notification left
//! over from an earlier run could not be answered: those go when Tickpane
//! starts, and none is kept past a restart of the PC.

use std::sync::Arc;

use windows::core::{IInspectable, Interface, Ref, HRESULT, HSTRING};
use windows::Data::Xml::Dom::XmlDocument;
use windows::Foundation::TypedEventHandler;
use windows::UI::Notifications::{
    NotificationSetting, ToastActivatedEventArgs, ToastFailedEventArgs, ToastNotification, ToastNotificationManager, ToastNotifier,
};

use crate::source;

/// "Element not found": what Windows says about an app ID it holds no
/// notification settings for, which is also the case until the app's first
/// notification has been shown.
const NOT_FOUND: HRESULT = HRESULT(0x8007_0490_u32 as i32);

/// What a notification says and offers.
#[derive(Clone, Debug, PartialEq)]
pub struct Toast {
    /// Tells it from the others, to replace it or take it away. At most 64 characters.
    pub tag: String,
    pub title: String,
    /// One or two lines under the title.
    pub lines: Vec<String>,
    /// Small text at the bottom, after the app's name.
    pub attribution: Option<String>,
    /// What a click on the notification itself reports.
    pub launch: String,
    /// Each button's label, and what a click on it reports.
    pub buttons: Vec<(String, String)>,
    /// Stays on screen until the user does something with it, as a reminder
    /// does; otherwise it goes to the notification centre after a few seconds.
    pub stays: bool,
    /// No sound.
    pub quiet: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum ToastEvent {
    /// A click on the notification (its `launch`) or on one of its buttons.
    Activated { tag: String, argument: String },
    /// Windows could not show it.
    Failed { tag: String, error: String },
}

/// Whether Windows will show this app's notifications.
#[derive(Clone, Debug, PartialEq)]
pub enum Status {
    Ready,
    /// Switched off, with why, as a sentence for the user.
    Blocked(&'static str),
    /// Windows holds no notification settings for this ID: no notification
    /// shown yet, or no Start menu shortcut for it. It cannot tell which.
    Unregistered,
    /// Windows did not say; notifications are tried anyway.
    Unknown(String),
}

/// How a test run's notifications differ from a release build's.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Look {
    /// "[Test]" before the title, and a line saying where it comes from.
    pub(crate) labelled: bool,
    /// No sound.
    pub(crate) quiet: bool,
}

impl Look {
    /// A test run against the mock API is quiet, and labelled unless
    /// `TICKPANE_PLAIN_TOASTS=1` asks for a release build's look, for the
    /// README's pictures (tools/screenshots.ps1). Release builds never use
    /// the mock, so they are neither.
    pub(crate) fn of_this_run() -> Look {
        let test_run = source::mock_mode();
        let plain = std::env::var("TICKPANE_PLAIN_TOASTS").is_ok_and(|value| value == "1");
        Look { labelled: test_run && !plain, quiet: test_run }
    }

    pub(crate) fn title(&self, title: String) -> String {
        if self.labelled {
            format!("[Test] {title}")
        } else {
            title
        }
    }

    pub(crate) fn attribution(&self) -> Option<String> {
        self.labelled.then(|| "Test run against the mock API".to_string())
    }
}

/// Makes the calling thread able to use WinRT. Harmless if it already can.
pub fn init_thread() {
    use windows_sys::Win32::System::Com::{CoInitializeEx, COINIT_MULTITHREADED};
    unsafe {
        CoInitializeEx(std::ptr::null(), COINIT_MULTITHREADED as u32);
    }
}

/// Shows notifications under one app ID, in one group of its own, and keeps
/// each one it shows for as long as its events may still come.
pub struct Toaster {
    app_id: HSTRING,
    group: HSTRING,
    notifier: ToastNotifier,
    on_event: Arc<dyn Fn(ToastEvent) + Send + Sync>,
    /// The latest notifications, oldest first, at most `MAX_LIVE`: one let go
    /// can no longer report a click.
    live: Vec<(String, ToastNotification)>,
}

const MAX_LIVE: usize = 50;

impl Toaster {
    pub fn new(app_id: &str, group: &str, on_event: impl Fn(ToastEvent) + Send + Sync + 'static) -> Result<Toaster, String> {
        let app_id = HSTRING::from(app_id);
        let notifier = ToastNotificationManager::CreateToastNotifierWithId(&app_id).map_err(describe)?;
        Ok(Toaster { app_id, group: HSTRING::from(group), notifier, on_event: Arc::new(on_event), live: Vec::new() })
    }

    /// Asks Windows whether it shows this app's notifications. Do not disturb
    /// is not part of this: Windows applies it to each notification itself.
    pub fn status(&self) -> Status {
        match self.notifier.Setting() {
            Ok(NotificationSetting::Enabled) => Status::Ready,
            Ok(NotificationSetting::DisabledForApplication) => {
                Status::Blocked("Notifications from Tickpane are turned off in Windows: Settings → System → Notifications.")
            }
            Ok(NotificationSetting::DisabledForUser) => {
                Status::Blocked("Notifications are turned off in Windows: Settings → System → Notifications.")
            }
            Ok(NotificationSetting::DisabledByGroupPolicy) => Status::Blocked("A policy on this PC turns notifications off."),
            Ok(_) => Status::Blocked("Windows does not let Tickpane show notifications."),
            Err(error) if error.code() == NOT_FOUND => Status::Unregistered,
            Err(error) => Status::Unknown(describe(error)),
        }
    }

    /// Shows a notification, or replaces the one with the same tag.
    pub fn show(&mut self, toast: &Toast) -> Result<(), String> {
        let document = XmlDocument::new().map_err(describe)?;
        document.LoadXml(&HSTRING::from(xml(toast))).map_err(describe)?;
        let notification = ToastNotification::CreateToastNotification(&document).map_err(describe)?;
        notification.SetTag(&HSTRING::from(toast.tag.as_str())).map_err(describe)?;
        notification.SetGroup(&self.group).map_err(describe)?;
        // After a restart of the PC no copy could answer it. Older Windows may not know this.
        let _ = notification.SetExpiresOnReboot(true);

        let (tag, events) = (toast.tag.clone(), self.on_event.clone());
        let activated = TypedEventHandler::new(move |_: Ref<ToastNotification>, args: Ref<IInspectable>| {
            let argument = args
                .as_ref()
                .and_then(|args| args.cast::<ToastActivatedEventArgs>().ok())
                .and_then(|args| args.Arguments().ok())
                .map(|argument| argument.to_string())
                .unwrap_or_default();
            events(ToastEvent::Activated { tag: tag.clone(), argument });
            Ok(())
        });
        notification.Activated(&activated).map_err(describe)?;

        let (tag, events) = (toast.tag.clone(), self.on_event.clone());
        let failed = TypedEventHandler::new(move |_: Ref<ToastNotification>, args: Ref<ToastFailedEventArgs>| {
            let error = args.as_ref().and_then(|args| args.ErrorCode().ok()).map_or_else(|| "no reason given".to_string(), |code| describe(code.into()));
            events(ToastEvent::Failed { tag: tag.clone(), error });
            Ok(())
        });
        notification.Failed(&failed).map_err(describe)?;

        // Closing it only moves it to the notification centre, where it can
        // still be clicked: it is kept until it is clicked or taken away.
        self.notifier.Show(&notification).map_err(describe)?;
        self.live.retain(|(kept, _)| *kept != toast.tag);
        self.live.push((toast.tag.clone(), notification));
        if self.live.len() > MAX_LIVE {
            self.live.remove(0);
        }
        Ok(())
    }

    /// Takes a notification away, from the screen and the notification centre.
    pub fn remove(&mut self, tag: &str) {
        self.live.retain(|(kept, _)| kept != tag);
        if let Ok(history) = ToastNotificationManager::History() {
            let _ = history.RemoveGroupedTagWithId(&HSTRING::from(tag), &self.group, &self.app_id);
        }
    }

    /// Takes away every notification of this group: what this run showed,
    /// and what an earlier run left in the notification centre.
    pub fn clear(&mut self) {
        self.live.clear();
        if let Ok(history) = ToastNotificationManager::History() {
            let _ = history.RemoveGroupWithId(&self.group, &self.app_id);
        }
    }

    /// Whether a notification is still held, so that a click on it is reported.
    pub fn is_live(&self, tag: &str) -> bool {
        self.live.iter().any(|(kept, _)| kept == tag)
    }

    /// Lets go of a notification that is gone anyway: clicked, or failed.
    pub fn forget(&mut self, tag: &str) {
        self.live.retain(|(kept, _)| kept != tag);
    }
}

fn describe(error: windows::core::Error) -> String {
    let message = error.message();
    let message = message.trim();
    if message.is_empty() {
        format!("error {:#010X}", error.code().0)
    } else {
        format!("{message} ({:#010X})", error.code().0)
    }
}

/// The notification as Windows reads it: the generic template, with every
/// text escaped, since task names are the user's own text.
pub fn xml(toast: &Toast) -> String {
    let mut out = format!(r#"<toast launch="{}""#, escape(&toast.launch));
    if toast.stays {
        out.push_str(r#" scenario="reminder""#);
    }
    out.push_str(r#"><visual><binding template="ToastGeneric">"#);
    out.push_str(&format!(r#"<text hint-maxLines="2">{}</text>"#, escape(&toast.title)));
    for line in toast.lines.iter().take(2) {
        out.push_str(&format!("<text>{}</text>", escape(line)));
    }
    if let Some(attribution) = &toast.attribution {
        out.push_str(&format!(r#"<text placement="attribution">{}</text>"#, escape(attribution)));
    }
    out.push_str("</binding></visual>");
    if !toast.buttons.is_empty() {
        out.push_str("<actions>");
        for (label, argument) in &toast.buttons {
            out.push_str(&format!(r#"<action content="{}" arguments="{}"/>"#, escape(label), escape(argument)));
        }
        out.push_str("</actions>");
    }
    if toast.quiet {
        out.push_str(r#"<audio silent="true"/>"#);
    } else if toast.stays {
        out.push_str(r#"<audio src="ms-winsoundevent:Notification.Reminder"/>"#);
    }
    out.push_str("</toast>");
    out
}

/// Text for XML: the five characters with a meaning there are written as
/// entities, and control characters, which XML does not allow, become spaces.
fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for character in text.chars() {
        match character {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            '\t' | '\n' | '\r' => out.push(' '),
            control if control.is_control() => out.push(' '),
            other => out.push(other),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reminder(title: &str) -> Toast {
        Toast {
            tag: "t4".into(),
            title: title.into(),
            lines: vec!["23:30 · Home".into()],
            attribution: None,
            launch: "open".into(),
            buttons: vec![("Done".into(), "done".into()), ("Snooze 10 min".into(), "snooze".into())],
            stays: true,
            quiet: false,
        }
    }

    #[test]
    fn a_reminder_stays_on_screen_with_its_buttons_and_sound() {
        assert_eq!(
            xml(&reminder("Call dentist")),
            concat!(
                r#"<toast launch="open" scenario="reminder"><visual><binding template="ToastGeneric">"#,
                r#"<text hint-maxLines="2">Call dentist</text><text>23:30 · Home</text></binding></visual>"#,
                r#"<actions><action content="Done" arguments="done"/><action content="Snooze 10 min" arguments="snooze"/></actions>"#,
                r#"<audio src="ms-winsoundevent:Notification.Reminder"/></toast>"#
            )
        );
    }

    #[test]
    fn the_user_s_text_cannot_change_the_notification() {
        let sneaky = reminder(r#"Pay <b>"rent"</b> & 'fees'</text><action content="x"/>"#);
        let text = xml(&sneaky);
        assert!(text.contains("Pay &lt;b&gt;&quot;rent&quot;&lt;/b&gt; &amp; &apos;fees&apos;&lt;/text&gt;&lt;action content=&quot;x&quot;/&gt;"), "{text}");
        assert_eq!(text.matches("<action ").count(), 2);
        // Control characters are not allowed in XML at all.
        assert_eq!(escape("a\u{0}b\u{7}c\nd\u{1b}e"), "a b c d e");
        // Letters from anywhere stay as they are.
        assert_eq!(escape("Bucureşti · 東京 · 🙂"), "Bucureşti · 東京 · 🙂");
    }

    #[test]
    fn a_quiet_summary_has_no_buttons_and_no_sound() {
        let summary = Toast {
            tag: "missed".into(),
            title: "3 reminders came due while your PC was asleep".into(),
            lines: vec!["A (9:00), B (9:30) and 1 more".into(), "second".into(), "a third line is not shown".into()],
            attribution: Some("Tickpane test run".into()),
            launch: "open".into(),
            buttons: vec![],
            stays: false,
            quiet: true,
        };
        let text = xml(&summary);
        assert!(!text.contains("scenario") && !text.contains("<actions>"), "{text}");
        assert!(text.ends_with(r#"<text placement="attribution">Tickpane test run</text></binding></visual><audio silent="true"/></toast>"#), "{text}");
        assert!(!text.contains("a third line"));
    }
}
