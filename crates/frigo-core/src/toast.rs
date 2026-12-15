//! Windows notifications.

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::Path;
use std::sync::Arc;

use anyhow::Result;
use windows::Data::Xml::Dom::XmlDocument;
use windows::Foundation::TypedEventHandler;
use windows::UI::Notifications::{ToastNotification, ToastNotificationManager, ToastNotifier};
use windows::core::HSTRING;

use crate::model::Jid;

/// Windows refuses notifications over 5 KB, and shows about four lines.
const MAX_CHARS: usize = 300;
const DRAFTS_KEPT: usize = 20;

/// Tells Windows the name and icon to show for `app_id`. Without this it shows no notifications.
pub fn register(app_id: &str, name: &str, icon: &Path) -> Result<()> {
    let key = windows_registry::CURRENT_USER
        .create(format!(r"Software\Classes\AppUserModelId\{app_id}"))?;
    key.set_string("DisplayName", name)?;
    key.set_string("IconUri", icon.to_string_lossy())?;
    Ok(())
}

pub struct Toasts {
    notifier: ToastNotifier,
    /// Kept for as long as they are listed in Windows, or clicking them would do nothing.
    shown: HashMap<Jid, Vec<ToastNotification>>,
    /// The same for drafts, which have nothing to do with unread messages.
    drafts: VecDeque<ToastNotification>,
    clicked: Arc<dyn Fn(Jid) + Send + Sync>,
}

impl Toasts {
    /// `clicked` is called from another thread.
    pub fn new(app_id: &str, clicked: impl Fn(Jid) + Send + Sync + 'static) -> Result<Self> {
        Ok(Self {
            notifier: ToastNotificationManager::CreateToastNotifierWithId(&app_id.into())?,
            shown: HashMap::new(),
            drafts: VecDeque::new(),
            clicked: Arc::new(clicked),
        })
    }

    pub fn show(
        &mut self,
        chat: Jid,
        title: &str,
        body: &str,
        picture: Option<&Path>,
    ) -> Result<()> {
        let toast = self.pop_up(&chat, title, body, picture)?;
        self.shown.entry(chat).or_default().push(toast);
        Ok(())
    }

    /// Shows what the assistant wrote to the user in their own chat. Kept like a draft's: the user's own messages
    /// are never unread.
    pub fn show_answer(&mut self, own: Jid, text: &str) -> Result<()> {
        let toast = self.pop_up(&own, "Claude", text, None)?;
        self.drafts.push_back(toast);
        if self.drafts.len() > DRAFTS_KEPT {
            self.drafts.pop_front();
        }
        Ok(())
    }

    /// Says that the assistant left a draft in a chat.
    pub fn show_draft(&mut self, chat: Jid, name: &str) -> Result<()> {
        let title = format!("Draft for {name}");
        let toast = self.pop_up(&chat, &title, "Click to check it and send it.", None)?;
        self.drafts.push_back(toast);
        if self.drafts.len() > DRAFTS_KEPT {
            self.drafts.pop_front();
        }
        Ok(())
    }

    fn pop_up(
        &self,
        chat: &Jid,
        title: &str,
        body: &str,
        picture: Option<&Path>,
    ) -> Result<ToastNotification> {
        let content = XmlDocument::new()?;
        content.LoadXml(&HSTRING::from(toast_xml(title, body, picture)))?;
        let toast = ToastNotification::CreateToastNotification(&content)?;
        let (clicked, to) = (self.clicked.clone(), chat.clone());
        toast.Activated(&TypedEventHandler::new(move |_, _| {
            clicked(to.clone());
            Ok(())
        }))?;
        self.notifier.Show(&toast)?;
        Ok(toast)
    }

    /// Takes away the notifications of chats that have been read.
    pub fn keep_only(&mut self, unread: &HashSet<Jid>) {
        let notifier = &self.notifier;
        self.shown.retain(|chat, toasts| {
            let keep = unread.contains(chat);
            if !keep {
                for toast in toasts {
                    // Fails if the user has already closed it.
                    let _ = notifier.Hide(&*toast);
                }
            }
            keep
        });
    }
}

fn toast_xml(title: &str, body: &str, picture: Option<&Path>) -> String {
    let picture = picture.map_or_else(String::new, |p| {
        format!(
            r#"<image placement="appLogoOverride" hint-crop="circle" src="{}"/>"#,
            xml_text(&p.to_string_lossy())
        )
    });
    format!(
        r#"<toast><visual><binding template="ToastGeneric"><text>{}</text><text>{}</text>{picture}</binding></visual></toast>"#,
        xml_text(title),
        xml_text(body)
    )
}

/// Names and messages are written by other people: they must not be able to add anything to the notification.
fn xml_text(text: &str) -> String {
    let mut safe = String::new();
    for c in text.chars().take(MAX_CHARS) {
        match c {
            '&' => safe.push_str("&amp;"),
            '<' => safe.push_str("&lt;"),
            '>' => safe.push_str("&gt;"),
            '"' => safe.push_str("&quot;"),
            '\n' => safe.push('\n'),
            // Not allowed in XML, not even escaped.
            c if c.is_control() || matches!(c, '\u{fffe}' | '\u{ffff}') => safe.push(' '),
            c => safe.push(c),
        }
    }
    safe
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn any_text_makes_a_valid_notification() {
        let nasty = "</text><image src=\"http://x\"/>\u{0}\u{1b}\u{ffff} & 😀\n";
        let xml = toast_xml(
            nasty,
            &nasty.repeat(500),
            Some(Path::new(r"C:\a & b\c.jpg")),
        );
        assert!(xml.len() < 5000, "{}", xml.len());

        let parsed = XmlDocument::new().unwrap();
        parsed.LoadXml(&HSTRING::from(&xml)).unwrap();
        let count = |tag: &str| {
            let found = parsed.GetElementsByTagName(&HSTRING::from(tag)).unwrap();
            found.Length().unwrap()
        };
        assert_eq!((count("text"), count("image")), (2, 1));
    }

    /// Shows a real notification for a moment: `cargo test -p frigo-core real_toast -- --ignored`.
    #[test]
    #[ignore = "shows a notification on the screen"]
    fn real_toast_goes_away_when_its_chat_is_read() {
        const ID: &str = "com.frigochat.test";
        register(ID, "FrigoChat test", Path::new("")).unwrap();
        let chat = |n: u8| Jid(format!("{n}@g.us"));
        let mut toasts = Toasts::new(ID, |_| {}).unwrap();
        let listed = || {
            let history = ToastNotificationManager::History().unwrap();
            std::thread::sleep(std::time::Duration::from_secs(2));
            history
                .GetHistoryWithId(&ID.into())
                .unwrap()
                .Size()
                .unwrap()
        };
        toasts
            .show(chat(1), "Test", "This goes away by itself", None)
            .unwrap();
        toasts.show(chat(2), "Test", "This one too", None).unwrap();
        assert_eq!(listed(), 2);
        toasts.keep_only(&HashSet::from([chat(2)]));
        assert_eq!(listed(), 1);
        toasts.keep_only(&HashSet::new());
        assert_eq!(listed(), 0);
        let key = format!(r"Software\Classes\AppUserModelId\{ID}");
        windows_registry::CURRENT_USER.remove_tree(key).unwrap();
    }
}
