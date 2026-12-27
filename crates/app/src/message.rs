//! Messages in the corner of the window. A screen reader says them, wherever it is.
//!
//! GPUI Kit's own `Notification` is silent, so screens use this one.

#[cfg(test)]
pub(crate) mod tests;

use std::rc::Rc;

use gpui_kit::{
    AnyElement, App, Context, ElementId, IntoElement, SharedString, Window,
    base::TestSupportExt,
    component::{
        Sizable,
        button::Button,
        live_region::LiveRegion,
        notification::{Notification as Toast, NotificationType},
    },
    div,
    prelude::*,
};

type Content = Rc<dyn Fn(&mut Toast, &mut Window, &mut Context<Toast>) -> AnyElement>;
type Heard = Rc<dyn Fn(&App) -> String>;

/// One message. It is built as in GPUI Kit.
pub struct Notification {
    toast: Toast,
    title: Option<SharedString>,
    message: Option<SharedString>,
    content: Option<Content>,
    heard: Option<Heard>,
    is_error: bool,
}

impl Notification {
    fn of(kind: NotificationType) -> Notification {
        Notification {
            is_error: matches!(kind, NotificationType::Error),
            toast: Toast::new().with_type(kind),
            title: None,
            message: None,
            content: None,
            heard: None,
        }
    }

    pub fn info(message: impl Into<SharedString>) -> Notification {
        Notification::of(NotificationType::Info).message(message)
    }

    pub fn success(message: impl Into<SharedString>) -> Notification {
        Notification::of(NotificationType::Success).message(message)
    }

    pub fn warning(message: impl Into<SharedString>) -> Notification {
        Notification::of(NotificationType::Warning).message(message)
    }

    pub fn error(message: impl Into<SharedString>) -> Notification {
        Notification::of(NotificationType::Error).message(message)
    }

    /// Something that worked, and that `content` shows. `heard` is what a screen reader says of it.
    /// When that changes, it says it again.
    pub fn done(
        heard: impl Fn(&App) -> String + 'static,
        content: impl Fn(&mut Toast, &mut Window, &mut Context<Toast>) -> AnyElement + 'static,
    ) -> Notification {
        let mut note = Notification::of(NotificationType::Success).content(content);
        note.heard = Some(Rc::new(heard));
        note
    }

    pub fn message(mut self, message: impl Into<SharedString>) -> Notification {
        let message = message.into();
        self.toast = self.toast.message(message.clone());
        self.message = Some(message);
        self
    }

    pub fn title(mut self, title: impl Into<SharedString>) -> Notification {
        let title = title.into();
        self.toast = self.toast.title(title.clone());
        self.title = Some(title);
        self
    }

    /// Below the title and the message, such as buttons.
    pub fn content(
        mut self,
        content: impl Fn(&mut Toast, &mut Window, &mut Context<Toast>) -> AnyElement + 'static,
    ) -> Notification {
        self.content = Some(Rc::new(content));
        self
    }

    /// The one with the same key goes when this comes.
    pub fn id1<T: Sized + 'static>(mut self, key: impl Into<ElementId>) -> Notification {
        self.toast = self.toast.id1::<T>(key);
        self
    }

    pub fn autohide(mut self, autohide: bool) -> Notification {
        self.toast = self.toast.autohide(autohide);
        self
    }

    /// Until someone closes it.
    pub fn stays(self) -> Notification {
        self.autohide(false).content(|_, _, cx| {
            let close = div().flex().pt_2().child(close_button(cx));
            close.into_any_element()
        })
    }

    pub fn closable(mut self, closable: bool) -> Notification {
        self.toast = self.toast.closable(closable);
        self
    }

    /// A button beside the text. The message then stays until someone closes it.
    pub fn action(
        mut self,
        action: impl Fn(&mut Toast, &mut Window, &mut Context<Toast>) -> Button + 'static,
    ) -> Notification {
        self.toast = self.toast.action(action);
        self
    }
}

/// GPUI Kit's own cross only shows under the pointer, so no key can get there. A message that stays
/// needs this one.
pub fn close_button(cx: &mut Context<Toast>) -> Button {
    Button::new("close-note")
        .small()
        .label("Close")
        .on_click(cx.listener(|note, _, window, cx| note.dismiss(window, cx)))
}

/// The title and the message as sentences, so there is a pause between them.
fn sentences(title: Option<SharedString>, message: Option<SharedString>) -> String {
    let (Some(title), Some(message)) = (&title, &message) else {
        return title.or(message).unwrap_or_default().into();
    };
    let has_end = title.ends_with(['.', '?', '!', ':']);
    format!("{title}{} {message}", if has_end { "" } else { "." })
}

impl From<Notification> for Toast {
    fn from(note: Notification) -> Toast {
        let Notification {
            toast,
            title,
            message,
            content,
            heard,
            is_error,
        } = note;
        let text = sentences(title, message);
        toast.content(move |toast, window, cx| {
            let text = match &heard {
                Some(heard) => heard(cx),
                None => text.clone(),
            };
            // Of this message alone, so the same words are said again when they come again.
            let region = LiveRegion::new(("heard", cx.entity_id()), text.clone());
            let region = if is_error { region.assertive() } else { region };
            div()
                .id("message")
                // Only for tests. Without a role a screen reader doesn't get it.
                .aria_label(text)
                .test_support()
                .relative()
                .children(content.as_ref().map(|it| it(toast, window, cx)))
                .child(div().absolute().size_0().overflow_hidden().child(region))
                .into_any_element()
        })
    }
}
