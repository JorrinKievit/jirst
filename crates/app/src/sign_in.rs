//! The screens for signing in and for choosing spaces on a large site.

use std::{collections::BTreeSet, ops::Range};

use gpui_kit::{
    App, Context, Entity, EventEmitter, FocusHandle, Focusable, FontWeight, IntoElement,
    KeyDownEvent, MouseButton, Render, Role, ScrollStrategy, SharedString, Subscription, Task,
    UniformListScrollHandle, Window,
    base::TestSupportExt,
    component::{
        ActiveTheme, Disableable,
        button::{Button, ButtonVariants},
        checkbox::Checkbox,
        form, h_flex,
        input::{Input, InputEvent, InputState},
        live_region::LiveRegion,
        scroll::ScrollableElement,
        v_flex,
    },
    div, img,
    prelude::*,
    px, uniform_list,
};
use jirst_core::{
    api::ApiError,
    model::{Credentials, Reference, Token},
    session::{Session, SessionError},
    site::SiteUrl,
    sync::LARGE_SITE,
};

use crate::{
    Connect,
    assets::LOGO,
    shell::thousands,
    theme::{ActiveRoles, focus_ring},
    ui::{enter_bar, problem, web_link, wrong},
};

const TOKEN_PAGE: &str = "https://id.atlassian.com/manage-profile/security/api-tokens";

/// Jira accepted the sign-in and it is stored.
pub struct SignedIn(pub Session);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Field {
    Site,
    Email,
    Token,
}

/// What went wrong, and the field to fix if there is one.
pub type Problem = (Option<Field>, SharedString);

pub struct SignIn {
    site: Entity<InputState>,
    email: Entity<InputState>,
    token: Entity<InputState>,
    /// The sign-in that stopped working. Then only the token is asked for.
    renewing: Option<Credentials>,
    connect: Connect,
    problem: Option<Problem>,
    signing_in: Option<Task<()>>,
    _typing: Vec<Subscription>,
}

impl EventEmitter<SignedIn> for SignIn {}

impl SignIn {
    pub fn new(
        connect: Connect,
        renewing: Option<Credentials>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> SignIn {
        let example = "example.atlassian.net";
        let site = cx.new(|cx| InputState::new(window, cx).placeholder(example));
        let email = cx.new(|cx| InputState::new(window, cx).placeholder("you@example.com"));
        let token = cx.new(|cx| InputState::new(window, cx).masked(true));
        let inputs = [
            (Field::Site, &site),
            (Field::Email, &email),
            (Field::Token, &token),
        ];
        let typing = inputs.map(|(field, input)| {
            cx.subscribe_in(
                input,
                window,
                move |this, _, event, window, cx| match event {
                    InputEvent::PressEnter { .. } => this.submit(window, cx),
                    InputEvent::Change => {
                        this.problem
                            .take_if(|(place, _)| place.is_none_or(|at| at == field));
                        cx.notify();
                    }
                    _ => {}
                },
            )
        });
        let first = if renewing.is_some() { &token } else { &site };
        first.update(cx, |input, cx| input.focus(window, cx));
        SignIn {
            site,
            email,
            token,
            renewing,
            connect,
            problem: None,
            signing_in: None,
            _typing: typing.into(),
        }
    }

    /// Someone who signs in again only types a new token.
    pub fn focus_token(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.token.update(cx, |input, cx| input.focus(window, cx));
    }

    pub fn with_error(mut self, error: impl Into<SharedString>) -> SignIn {
        self.problem = Some((None, error.into()));
        self
    }

    #[cfg(test)]
    pub fn problem(&self) -> Option<Problem> {
        self.problem.clone()
    }

    fn is_complete(&self, cx: &Context<Self>) -> bool {
        let filled = |input: &Entity<InputState>| !input.read(cx).value().trim().is_empty();
        filled(&self.token)
            && (self.renewing.is_some() || (filled(&self.site) && filled(&self.email)))
    }

    fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.is_complete(cx) || self.signing_in.is_some() {
            return;
        }
        let (site, email) = match &self.renewing {
            Some(old) => (Ok(old.site.clone()), old.email.clone()),
            None => {
                let email = self.email.read(cx).value().trim().to_string();
                (SiteUrl::parse(&self.site.read(cx).value()), email)
            }
        };
        let site = match site {
            Ok(site) => site,
            Err(error) => {
                let problem = (Some(Field::Site), error.to_string().into());
                return self.show_problem(problem, window, cx);
            }
        };
        let token = Token::new(self.token.read(cx).value());
        let credentials = Credentials {
            site: site.clone(),
            email,
            token,
        };
        let connect = self.connect.clone();
        let connecting = cx.background_spawn(async move { connect(credentials) });
        self.problem = None;
        self.signing_in = Some(cx.spawn_in(window, async move |this, cx| {
            let result = connecting.await;
            // The window can be closed in the meantime.
            let _ = this.update_in(cx, |this, window, cx| {
                this.signing_in = None;
                match result {
                    Ok(session) => cx.emit(SignedIn(session)),
                    Err(error) => this.show_problem(explain(&error, &site), window, cx),
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    /// Selects what is wrong, so typing or pasting replaces it.
    fn show_problem(&mut self, problem: Problem, window: &mut Window, cx: &mut Context<Self>) {
        let input = match problem.0 {
            Some(Field::Site) => Some(&self.site),
            Some(Field::Email) => Some(&self.email),
            Some(Field::Token) => Some(&self.token),
            None => None,
        };
        if let Some(input) = input {
            input.update(cx, |input, cx| {
                input.focus(window, cx);
                input.select_all(window, cx);
            });
        }
        self.problem = Some(problem);
        cx.notify();
    }
}

fn explain(error: &SessionError, site: &SiteUrl) -> Problem {
    match error {
        SessionError::Api(ApiError::SignIn) => (Some(Field::Token), error.to_string().into()),
        SessionError::Api(ApiError::NotFound) => {
            let text = format!("There is no Jira at {}", site.host());
            (Some(Field::Site), text.into())
        }
        SessionError::Api(ApiError::Offline) => {
            (None, "Can't reach Jira. Check your connection.".into())
        }
        error => (None, error.to_string().into()),
    }
}

impl SignIn {
    fn field(&self, place: Field, window: &Window, cx: &App) -> form::Field {
        let (id, name, input) = match place {
            Field::Site => ("site", "Site", &self.site),
            Field::Email => ("email", "Email", &self.email),
            Field::Token => ("token", "API token", &self.token),
        };
        let problem = self.problem.clone();
        let problem = problem.filter(|(at, _)| *at == Some(place));
        let control = Input::new(input)
            .id(id)
            .aria_label(name)
            .when(place == Field::Token, |control| control.mask_toggle());
        let focused = input.focus_handle(cx).is_focused(window);
        let control = match &problem {
            Some(_) => wrong(control, focused, cx).into_any_element(),
            None => control.into_any_element(),
        };
        let input = input.clone();
        let label = move |_: &mut Window, _: &mut App| {
            let input = input.clone();
            let name = div()
                .child(name)
                .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                    // Without this, the click would take the focus away again.
                    cx.stop_propagation();
                    window.prevent_default();
                    input.update(cx, |input, cx| input.focus(window, cx));
                });
            // Not in the description: an error takes its place, and that is when it's needed.
            let link = web_link("create-token", "Create an API token", TOKEN_PAGE)
                .font_weight(FontWeight::NORMAL);
            h_flex()
                .gap_3()
                // The label cuts off what is outside it, such as the focus ring of the link.
                .pr_1()
                .child(name)
                .when(place == Field::Token, |label| label.child(link))
        };
        form::field()
            .label_fn(label)
            .child(control)
            .when_some(problem, |field, (_, text)| field.error(text))
    }
}

impl Render for SignIn {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let roles = cx.roles();
        let signing_in = self.signing_in.is_some();
        let general = self.problem.clone().filter(|(place, _)| place.is_none());
        let form = form::v_form()
            .when(self.renewing.is_none(), |form| {
                form.child(self.field(Field::Site, window, cx))
                    .child(self.field(Field::Email, window, cx))
            })
            .child(self.field(Field::Token, window, cx));
        v_flex()
            .gap_4()
            .map(|view| match self.renewing {
                // The dialog has its own width.
                Some(_) => view.w_full(),
                None => view.w(px(360.)),
            })
            .map(|view| match &self.renewing {
                Some(old) => {
                    view.child(div().text_sm().text_color(roles.text_muted).child(format!(
                        "{} on {}",
                        old.email,
                        old.site.host()
                    )))
                }
                None => view.child(
                    v_flex()
                        .gap_4()
                        .pb_2()
                        .child(img(LOGO).size_10())
                        .child(title("Sign in to your Atlassian site"))
                        .child(
                            div()
                                .text_sm()
                                .text_color(roles.text_muted)
                                .child("For Jira, and for Confluence when your site has it."),
                        ),
                ),
            })
            .child(form)
            .children(general.map(|(_, text)| problem(text, cx)))
            .child(
                Button::new("sign-in")
                    .primary()
                    .label(if signing_in {
                        "Signing in…"
                    } else {
                        "Sign in"
                    })
                    .loading(signing_in)
                    .disabled(!self.is_complete(cx) || signing_in)
                    .on_click(cx.listener(|this, _, window, cx| this.submit(window, cx))),
            )
    }
}

pub fn title(text: &'static str) -> impl IntoElement {
    div()
        .text_xl()
        .font_weight(FontWeight::SEMIBOLD)
        .child(text)
}

pub enum SpaceChoice {
    /// The keys of the spaces to copy.
    Copy(Vec<String>),
    /// This was the wrong site or account.
    SignOut,
}

/// Asks which spaces to copy from a site that is too large to copy whole.
pub struct ChooseSpaces {
    /// Key and name of every space, by name.
    spaces: Vec<(SharedString, SharedString)>,
    chosen: BTreeSet<SharedString>,
    filter: Entity<InputState>,
    /// The list is one stop for Tab, and the arrows go through it.
    focus: FocusHandle,
    /// The row of the keyboard, of those that fit the filter.
    at: usize,
    scroll: UniformListScrollHandle,
    _typing: Subscription,
}

impl EventEmitter<SpaceChoice> for ChooseSpaces {}

impl ChooseSpaces {
    pub fn new(spaces: &[Reference], window: &mut Window, cx: &mut Context<Self>) -> ChooseSpaces {
        let key_and_name = |space: &Reference| {
            let key = space.json["key"].as_str()?;
            Some((key.to_string().into(), space.name.clone().into()))
        };
        let filter = cx.new(|cx| InputState::new(window, cx).placeholder("Filter by name or key"));
        filter.update(cx, |input, cx| input.focus(window, cx));
        ChooseSpaces {
            spaces: spaces.iter().filter_map(key_and_name).collect(),
            chosen: BTreeSet::new(),
            focus: cx.focus_handle().tab_stop(true),
            at: 0,
            scroll: UniformListScrollHandle::new(),
            _typing: cx.observe(&filter, |this, _, cx| {
                this.at = 0;
                cx.notify();
            }),
            filter,
        }
    }

    /// The spaces that fit what was typed.
    fn found(&self, cx: &App) -> Vec<(SharedString, SharedString)> {
        let wanted = self.filter.read(cx).value().trim().to_lowercase();
        let fits = |text: &SharedString| text.to_lowercase().contains(&wanted);
        let found = self
            .spaces
            .iter()
            .filter(|(key, name)| fits(key) || fits(name));
        found.cloned().collect()
    }

    fn put(&mut self, key: SharedString, is_on: bool, cx: &mut Context<Self>) {
        match is_on {
            true => self.chosen.insert(key),
            false => self.chosen.remove(&key),
        };
        cx.notify();
    }

    fn on_key(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let found = self.found(cx);
        let Some(last) = found.len().checked_sub(1) else {
            return;
        };
        if event.keystroke.modifiers.modified() {
            return;
        }
        self.at = match &*event.keystroke.key {
            "up" => self.at.saturating_sub(1),
            "down" => (self.at + 1).min(last),
            "home" => 0,
            "end" => last,
            "space" => {
                let key = found[self.at.min(last)].0.clone();
                let is_on = !self.chosen.contains(&key);
                cx.stop_propagation();
                return self.put(key, is_on, cx);
            }
            _ => return,
        };
        cx.stop_propagation();
        self.scroll.scroll_to_item(self.at, ScrollStrategy::Nearest);
        cx.notify();
    }

    fn row(
        &self,
        key: SharedString,
        name: SharedString,
        (at, is_here): (usize, bool),
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let checkbox = Checkbox::new(SharedString::from(format!("space-{key}")))
            .w_full()
            // All of the row takes a click.
            .px_3()
            .py(px(7.))
            .tab_stop(false)
            .accessibility_label(format!("{name} ({key})"))
            .when(name.len() > 50, |checkbox| checkbox.tooltip(name.clone()))
            .child(
                h_flex()
                    .flex_1()
                    .min_w_0()
                    .gap_2()
                    .child(div().flex_1().min_w_0().truncate().child(name))
                    .child(div().text_color(cx.roles().text_muted).child(key.clone())),
            )
            .checked(self.chosen.contains(&key))
            .on_change(cx.listener(move |this, checked, _, cx| {
                this.at = at;
                this.put(key.clone(), *checked, cx);
            }));
        let hover = cx.roles().hover;
        let row = h_flex().relative().w_full().h(px(32.)).child(checkbox);
        let row = row.hover(|it| it.bg(hover));
        row.when(is_here, |row| {
            row.bg(cx.roles().hover).child(enter_bar(cx).left(px(2.)))
        })
    }
}

impl Render for ChooseSpaces {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (roles, radius) = (cx.roles(), cx.theme().radius);
        let explanation = format!(
            "This site has more than {} work items, too many to copy all of them. \
             Search and boards will only cover the spaces you choose. \
             To choose others later, sign out and in again. \
             This changes nothing about Confluence.",
            thousands(LARGE_SITE)
        );
        let label = match self.chosen.len() {
            0 => "Copy spaces".to_string(),
            1 => "Copy 1 space".to_string(),
            count => format!("Copy {count} spaces"),
        };
        let found = self.found(cx);
        let nothing = found.is_empty();
        let has_keyboard = self.focus.is_focused(window);
        // The keyboard stays on the list, so nothing else says which row it is at.
        let here = found.get(self.at).filter(|_| has_keyboard);
        let here = here.map_or(String::new(), |(key, name)| {
            let is_on = self.chosen.contains(key);
            let state = if is_on { "chosen" } else { "not chosen" };
            format!("{name} ({key}), {state}")
        });
        let heard = div().absolute().size_0().overflow_hidden();
        let heard = heard.child(LiveRegion::new("space-here", here));
        let list = uniform_list(
            "choose-spaces",
            found.len(),
            cx.processor(move |this, range: Range<usize>, _, cx| {
                let first = range.start;
                let rows = found[range].iter().cloned().enumerate();
                rows.map(|(at, (key, name))| {
                    let at = first + at;
                    this.row(key, name, (at, has_keyboard && at == this.at), cx)
                })
                .collect::<Vec<_>>()
            }),
        );
        v_flex()
            .gap_4()
            .w(px(480.))
            // In a low window the list shrinks, so the buttons stay in view.
            .min_h_0()
            .child(title("Choose Jira spaces to copy"))
            .child(
                div()
                    .text_sm()
                    .flex_shrink_0()
                    .text_color(roles.text_muted)
                    .child(explanation),
            )
            .child(
                v_flex()
                    .min_h_0()
                    .gap_2()
                    .child(
                        Input::new(&self.filter)
                            .id("filter-spaces")
                            .aria_label("Filter spaces"),
                    )
                    .child(
                        div()
                            .id("spaces")
                            .role(Role::List)
                            .aria_label("Spaces")
                            .relative()
                            .when(!nothing, |it| it.track_focus(&self.focus))
                            .on_key_down(cx.listener(Self::on_key))
                            .test_support()
                            .h(px(330.))
                            .min_h_0()
                            .py_1()
                            .border_1()
                            .border_color(roles.line)
                            .bg(roles.raised)
                            .rounded(radius)
                            .map(|area| match nothing {
                                true => area.child(
                                    h_flex()
                                        .size_full()
                                        .justify_center()
                                        .text_sm()
                                        .text_color(roles.text_muted)
                                        .child("No space has this name or key."),
                                ),
                                false => area
                                    .child(list.size_full().track_scroll(&self.scroll))
                                    .vertical_scrollbar(&self.scroll),
                            })
                            .when(has_keyboard, |it| {
                                it.child(focus_ring(roles.accent_text, cx))
                            })
                            .child(heard),
                    ),
            )
            .child(
                h_flex()
                    .flex_shrink_0()
                    .justify_between()
                    .child(
                        Button::new("sign-out")
                            .ghost()
                            .label("Sign out")
                            .on_click(cx.listener(|_, _, _, cx| cx.emit(SpaceChoice::SignOut))),
                    )
                    .child(
                        Button::new("copy-spaces")
                            .primary()
                            .label(label)
                            .disabled(self.chosen.is_empty())
                            .on_click(cx.listener(|this, _, _, cx| {
                                let keys = this.chosen.iter().map(|key| key.to_string());
                                cx.emit(SpaceChoice::Copy(keys.collect()));
                            })),
                    ),
            )
    }
}

#[cfg(test)]
mod tests {
    use gpui_kit::{TestAppContext, test::TestWindowExt};

    use super::*;
    use crate::{
        Screen,
        testing::{TestApp, session},
    };

    fn fill(app: &mut TestApp, site: &str, email: &str, token: &str) {
        for (field, text) in [("site", site), ("email", email), ("token", token)] {
            app.window(|window, cx| {
                window.click(field, cx);
                window.press("secondary-a", cx);
                window.press("backspace", cx);
                window.input(text, cx);
            });
        }
    }

    #[gpui_kit::test]
    fn keyboard_reaches_the_token_page(cx: &mut TestAppContext) {
        let mut app = TestApp::signed_out(cx, |_| panic!("nobody signs in"));
        app.window(|window, cx| {
            window.click("email", cx);
            window.press("tab", cx);
            window.press("enter", cx);
        });
        app.settle();
        assert_eq!(app.cx.opened_url().as_deref(), Some(TOKEN_PAGE));
    }

    #[gpui_kit::test]
    fn sign_in_button_needs_all_three_fields(cx: &mut TestAppContext) {
        let mut app = TestApp::signed_out(cx, |_| panic!("not all fields are filled"));
        for (site, email, token) in [
            ("", "me@x.nl", "t"),
            ("example", "", "t"),
            ("example", "me@x.nl", ""),
        ] {
            fill(&mut app, site, email, token);
            app.window(|window, cx| {
                assert!(window.find("sign-in").disabled().unwrap());
                window.press("enter", cx);
            });
        }
        fill(&mut app, "example", "me@x.nl", "t");
        app.window(|window, _| assert!(!window.find("sign-in").disabled().unwrap_or(false)));
    }

    #[gpui_kit::test]
    fn wrong_site_is_explained_before_sending(cx: &mut TestAppContext) {
        let mut app = TestApp::signed_out(cx, |_| panic!("the token was sent"));
        fill(&mut app, "example.com", "me@x.nl", "t");
        app.window(|window, cx| window.click("sign-in", cx));
        app.settle();
        let expected = "Use your Atlassian address, like example.atlassian.net";
        assert_eq!(
            app.sign_in_error().unwrap(),
            (Some(Field::Site), expected.into())
        );
        // Typing takes the error away. It would only be in the way.
        app.window(|window, cx| {
            window.click("site", cx);
            window.input("x", cx);
        });
        assert_eq!(app.sign_in_error(), None);
    }

    #[gpui_kit::test]
    fn bad_token_keeps_what_you_typed(cx: &mut TestAppContext) {
        let mut app = TestApp::signed_out(cx, |_| Err(SessionError::Api(ApiError::SignIn)));
        fill(&mut app, "example", "me@x.nl", "wrong");
        app.window(|window, cx| window.click("sign-in", cx));
        app.settle();
        let expected = "Jira didn't accept this email and token";
        assert_eq!(
            app.sign_in_error().unwrap(),
            (Some(Field::Token), expected.into())
        );
        app.window(|window, _| {
            assert_eq!(window.find("site").value(), Some("example"));
            assert_eq!(window.find("email").value(), Some("me@x.nl"));
        });
        // The next token replaces the wrong one, which nobody can see.
        app.window(|window, cx| window.input("right", cx));
        let view = app.sign_in();
        app.cx
            .read(|cx| assert_eq!(view.read(cx).token.read(cx).value(), "right"));
        assert_eq!(app.screen(), Screen::SignIn);
    }

    #[gpui_kit::test]
    fn no_connection_is_explained(cx: &mut TestAppContext) {
        let mut app = TestApp::signed_out(cx, |_| Err(SessionError::Api(ApiError::Offline)));
        fill(&mut app, "example", "me@x.nl", "t");
        app.window(|window, cx| window.press("enter", cx));
        app.settle();
        let expected = "Can't reach Jira. Check your connection.";
        assert_eq!(app.sign_in_error().unwrap(), (None, expected.into()));
    }

    #[gpui_kit::test]
    fn enter_signs_in(cx: &mut TestAppContext) {
        let mut app = TestApp::signed_out(cx, |credentials| {
            assert_eq!(credentials.site.host(), "example.atlassian.net");
            assert_eq!(credentials.email, "me@x.nl");
            Ok(session())
        });
        fill(&mut app, "example", " me@x.nl ", "t");
        app.window(|window, cx| window.press("enter", cx));
        app.settle();
        assert_eq!(app.screen(), Screen::Main);
    }
}
