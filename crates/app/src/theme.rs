//! The colours of Jirst, by the job they do. DESIGN.md explains them, and a test keeps the two equal.

use std::{collections::BTreeMap, rc::Rc, sync::LazyLock};

use gpui_kit::{
    App, Background, BoxShadow, Div, Global, Hsla, Pixels, Rgba, SharedString, Window,
    component::{ActiveTheme, TITLE_BAR_HEIGHT, Theme, ThemeConfig, ThemeMode, oklch},
    div, linear_color_stop, linear_gradient, pattern_slash,
    prelude::*,
    px,
};
use serde_json::json;

/// Lightness, chroma and hue.
type Oklch = (f32, f32, f32);

macro_rules! roles {
    ($($name:ident: $light:expr, $dark:expr;)+) => {
        /// One colour per job. Get them with `cx.roles()`.
        pub struct Roles {
            $(pub $name: Hsla,)+
        }

        /// Name, light and dark.
        #[cfg(test)]
        pub const ROLES: &[(&str, Oklch, Oklch)] = &[$((stringify!($name), $light, $dark),)+];

        impl Roles {
            fn new(dark_mode: bool) -> Roles {
                let pick = |light: Oklch, dark: Oklch| {
                    let (l, c, h) = if dark_mode { dark } else { light };
                    oklch(l, c, h)
                };
                Roles { $($name: pick($light, $dark),)+ }
            }

            /// Every colour with its name, in the order of DESIGN.md.
            pub fn all(&self) -> Vec<(&'static str, Hsla)> {
                vec![$((stringify!($name), self.$name),)+]
            }
        }
    };
}

roles! {
    page: (0.985, 0.002, 215.), (0.215, 0.008, 215.);
    chrome: (0.965, 0.004, 215.), (0.185, 0.008, 215.);
    sunken: (0.95, 0.005, 215.), (0.18, 0.008, 215.);
    raised: (1., 0., 0.), (0.265, 0.01, 215.);
    raised_hover: (0.98, 0.004, 215.), (0.31, 0.012, 215.);
    menu: (1., 0., 0.), (0.30, 0.012, 215.);
    hover: (0.93, 0.007, 215.), (0.355, 0.013, 215.);
    pressed: (0.90, 0.009, 215.), (0.385, 0.014, 215.);
    selected: (0.925, 0.035, 205.), (0.32, 0.05, 205.);
    flagged: (0.955, 0.065, 95.), (0.31, 0.055, 90.);
    flagged_hover: (0.935, 0.08, 95.), (0.34, 0.06, 90.);

    text: (0.24, 0.015, 215.), (0.94, 0.005, 215.);
    text_muted: (0.45, 0.018, 215.), (0.79, 0.012, 215.);
    line: (0.90, 0.006, 215.), (0.32, 0.011, 215.);
    line_input: (0.61, 0.015, 215.), (0.635, 0.014, 215.);

    accent: (0.46, 0.078, 205.), (0.52, 0.088, 205.);
    accent_hover: (0.41, 0.07, 205.), (0.55, 0.092, 205.);
    accent_pressed: (0.36, 0.061, 205.), (0.48, 0.081, 205.);
    on_accent: (1., 0., 0.), (1., 0., 0.);
    accent_text: (0.46, 0.078, 205.), (0.76, 0.105, 205.);
    focus: (0.25, 0.042, 205.), (0.85, 0.1, 205.);

    danger: (0.52, 0.19, 25.), (0.75, 0.14, 22.);
    danger_fill: (0.52, 0.19, 25.), (0.55, 0.19, 25.);
    danger_hover: (0.48, 0.18, 25.), (0.51, 0.18, 25.);
    danger_pressed: (0.44, 0.18, 25.), (0.47, 0.17, 25.);
    warning: (0.52, 0.11, 70.), (0.80, 0.13, 78.);
    star: (0.62, 0.13, 75.), (0.80, 0.13, 78.);

    danger_tint: (0.945, 0.025, 20.), (0.295, 0.05, 22.);
    warning_tint: (0.95, 0.04, 85.), (0.30, 0.04, 78.);
    info: (0.44, 0.14, 255.), (0.83, 0.08, 250.);
    info_tint: (0.945, 0.025, 250.), (0.29, 0.05, 255.);
    note: (0.46, 0.17, 305.), (0.83, 0.10, 305.);
    note_tint: (0.945, 0.028, 305.), (0.29, 0.055, 305.);
    success: (0.42, 0.10, 152.), (0.84, 0.12, 155.);
    success_tint: (0.945, 0.035, 152.), (0.285, 0.045, 155.);
    comment: (0.58, 0.12, 90.), (0.84, 0.15, 95.);
    comment_tint: (0.925, 0.1, 95.), (0.35, 0.072, 92.);
    comment_open: (0.87, 0.14, 92.), (0.39, 0.095, 90.);

    todo: (0.42, 0.02, 215.), (0.86, 0.01, 215.);
    todo_tint: (0.91, 0.008, 215.), (0.35, 0.012, 215.);
    in_progress: (0.44, 0.14, 255.), (0.83, 0.08, 250.);
    in_progress_tint: (0.92, 0.035, 250.), (0.35, 0.08, 255.);
    done: (0.42, 0.10, 152.), (0.84, 0.12, 155.);
    done_tint: (0.92, 0.06, 152.), (0.34, 0.065, 155.);

    epic: (0.55, 0.19, 305.), (0.72, 0.15, 305.);
    story: (0.56, 0.13, 150.), (0.74, 0.14, 152.);
    task: (0.56, 0.15, 250.), (0.72, 0.13, 250.);
    bug: (0.57, 0.19, 25.), (0.70, 0.17, 25.);

    card_red: (0.58, 0.2, 25.), (0.68, 0.18, 25.);
    card_orange: (0.61, 0.16, 50.), (0.75, 0.15, 55.);
    card_yellow: (0.61, 0.12, 90.), (0.84, 0.15, 95.);
    card_green: (0.56, 0.14, 150.), (0.74, 0.15, 150.);
    card_teal: (0.56, 0.095, 190.), (0.76, 0.11, 190.);
    card_blue: (0.5, 0.17, 258.), (0.64, 0.17, 258.);
    card_light_blue: (0.61, 0.12, 235.), (0.81, 0.1, 232.);
    card_purple: (0.52, 0.2, 305.), (0.68, 0.17, 305.);
    card_grey: (0.58, 0.01, 215.), (0.66, 0.01, 215.);

    format_red: (0.918, 0.042, 12.), (0.336, 0.093, 12.);
    format_orange: (0.915, 0.059, 66.), (0.282, 0.07, 54.);
    format_yellow: (0.925, 0.1, 95.), (0.35, 0.072, 92.);
    format_green: (0.915, 0.08, 146.), (0.342, 0.085, 146.);
    format_teal: (0.928, 0.062, 183.), (0.288, 0.055, 176.);
    format_blue: (0.914, 0.04, 269.), (0.28, 0.09, 269.);
    format_light_blue: (0.906, 0.063, 223.), (0.347, 0.078, 238.);
    format_purple: (0.919, 0.06, 318.), (0.346, 0.086, 304.);
    format_grey: (0.948, 0.002, 215.), (0.35, 0., 215.);

    on_epic: (0.24, 0.015, 215.), (0.24, 0.015, 215.);
    epic_purple: (0.8, 0.1, 305.), (0.74, 0.12, 305.);
    epic_blue: (0.8, 0.09, 250.), (0.74, 0.11, 250.);
    epic_green: (0.82, 0.13, 150.), (0.76, 0.13, 150.);
    epic_teal: (0.82, 0.09, 195.), (0.76, 0.1, 195.);
    epic_yellow: (0.87, 0.14, 95.), (0.82, 0.14, 95.);
    epic_orange: (0.8, 0.12, 60.), (0.76, 0.13, 60.);
    epic_grey: (0.82, 0.008, 215.), (0.7, 0.01, 215.);
    epic_dark_purple: (0.46, 0.18, 305.), (0.52, 0.18, 305.);
    epic_dark_blue: (0.46, 0.15, 255.), (0.52, 0.15, 255.);
    epic_dark_green: (0.46, 0.1, 150.), (0.52, 0.115, 150.);
    epic_dark_teal: (0.46, 0.078, 195.), (0.52, 0.088, 195.);
    epic_dark_yellow: (0.5, 0.1, 85.), (0.54, 0.11, 85.);
    epic_dark_orange: (0.5, 0.14, 45.), (0.54, 0.15, 45.);
    epic_dark_grey: (0.46, 0.015, 215.), (0.52, 0.014, 215.);

    day_off: (0.955, 0.005, 215.), (0.23, 0.009, 215.);
    chart_1: (0.53, 0.15, 255.), (0.62, 0.16, 255.);
    chart_2: (0.53, 0.13, 50.), (0.62, 0.15, 50.);
    chart_3: (0.63, 0.105, 185.), (0.8, 0.13, 185.);
    chart_4: (0.5, 0.18, 300.), (0.62, 0.17, 300.);
    chart_5: (0.62, 0.16, 148.), (0.8, 0.16, 148.);
    chart_6: (0.5, 0.17, 355.), (0.62, 0.18, 355.);
    chart_7: (0.64, 0.13, 90.), (0.72, 0.14, 90.);
    chart_8: (0.5, 0.18, 25.), (0.62, 0.18, 25.);
}

static LIGHT: LazyLock<Roles> = LazyLock::new(|| Roles::new(false));
static DARK: LazyLock<Roles> = LazyLock::new(|| Roles::new(true));

/// For what has to be the same in both themes.
pub fn light() -> &'static Roles {
    &LIGHT
}

pub trait ActiveRoles {
    fn roles(&self) -> &'static Roles;
}

impl ActiveRoles for App {
    fn roles(&self) -> &'static Roles {
        if self.theme().is_dark() {
            &DARK
        } else {
            &LIGHT
        }
    }
}

/// A card or button that lies on something. In dark a shadow can't be seen, so there it's a ring.
pub fn raised_shadow(cx: &App) -> Vec<BoxShadow> {
    if cx.theme().is_dark() {
        return vec![ring(gpui_kit::white().alpha(0.07), 1.)];
    }
    let ink = |alpha| gpui_kit::black().alpha(alpha);
    vec![
        ring(ink(0.06), 1.),
        BoxShadow::new(px(0.), px(1.), ink(0.07)).blur_radius(px(1.5)),
    ]
}

/// For a question above another dialog. GPUI Kit darkens only what is below all dialogs.
pub fn dim(cx: &App) -> Vec<BoxShadow> {
    // Wider than any screen.
    vec![ring(cx.theme().overlay, 10_000.)]
}

/// A card in the hand.
pub fn lifted_shadow(cx: &App) -> Vec<BoxShadow> {
    let dark = cx.theme().is_dark();
    let ink = |alpha: f32| gpui_kit::black().alpha(if dark { alpha * 3. } else { alpha });
    let edge = if dark {
        gpui_kit::white().alpha(0.12)
    } else {
        ink(0.06)
    };
    vec![
        ring(edge, 1.),
        BoxShadow::new(px(0.), px(4.), ink(0.08)).blur_radius(px(3.)),
        BoxShadow::new(px(0.), px(12.), ink(0.14)).blur_radius(px(12.)),
    ]
}

/// The spot of light around the pointer in presenter mode. The words below it stay readable.
pub fn pointer_light(color: Hsla) -> Hsla {
    color.alpha(0.2)
}

/// The squares of a QR code and what is behind them, in light and dark: a phone reads no other.
pub fn code() -> (Hsla, Hsla) {
    (gpui_kit::black(), gpui_kit::white())
}

/// A line around something that takes no room.
pub fn ring(color: Hsla, width: f32) -> BoxShadow {
    BoxShadow::new(px(0.), px(0.), color).spread_radius(px(width))
}

/// The same line on the inside, for something that can't draw past its edges.
pub fn inner_ring(color: Hsla, width: f32) -> BoxShadow {
    ring(color, width).inset()
}

/// An area of a chart. Its edge has the colour itself, so the grid stays visible through the rest.
pub fn chart_wash(color: Hsla) -> Hsla {
    color.alpha(0.3)
}

/// Between two numbers, with other things in front of it that have to stand out.
pub fn band_wash(color: Hsla) -> Hsla {
    color.alpha(0.15)
}

/// Behind text, stronger in four steps: 0 for a little and 3 for the most. And a bit stronger
/// under the pointer.
pub fn heat_wash(color: Hsla, step: usize, is_under: bool) -> Hsla {
    let more = if is_under { 0.06 } else { 0. };
    color.alpha([0.08, 0.16, 0.26, 0.38][step.min(3)] + more)
}

/// A pale one of this colour, to put text on. Nothing shows through it.
pub fn tint_of(color: Hsla, cx: &App) -> Hsla {
    cx.roles().page.blend(color.alpha(0.3))
}

/// What is going on with something that a format rule gave a colour.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fill {
    Rest,
    /// The pointer is on its row.
    Hover,
    Selected,
}

/// A `format_` role in that state. All text can be read on each of them.
pub fn format_fill(color: Hsla, fill: Fill, cx: &App) -> Hsla {
    fill_of(color, fill, cx.roles())
}

fn fill_of(color: Hsla, fill: Fill, roles: &Roles) -> Hsla {
    color.blend(match fill {
        Fill::Rest => return color,
        Fill::Hover => roles.text.alpha(0.02),
        Fill::Selected => roles.accent_text.alpha(0.07),
    })
}

/// Over a bar whose dates come from its children. Lighter under dark words and darker under light
/// ones, so they stay as easy to read.
pub fn stripes(text: Hsla) -> Background {
    pattern_slash(stripe_colour(text.l > 0.5), 2., 6.)
}

/// What [`stripes`] are drawn in, for a bar with light or with dark words.
pub fn stripe_colour(has_light_words: bool) -> Hsla {
    match has_light_words {
        true => gpui_kit::black().alpha(0.25),
        false => gpui_kit::white().alpha(0.45),
    }
}

/// Over the side of a bar without a date. It goes to the colour that lies behind the bar.
pub fn runs_out(behind: Hsla, at_start: bool) -> Background {
    let (clear, solid) = (behind.alpha(0.), behind);
    let angle = if at_start { 270. } else { 90. };
    linear_gradient(
        angle,
        linear_color_stop(clear, 0.),
        linear_color_stop(solid, 1.),
    )
}

/// The edge of a status or label. Its tint alone is hard to tell from a row under the pointer.
pub fn tint_edge(text: Hsla) -> BoxShadow {
    inner_ring(text.alpha(0.3), 1.)
}

/// Around an input with the focus on it, as GPUI Kit draws it. The input is see-through in dark,
/// so this has a hole in it, and a shadow doesn't.
pub fn focus_ring(color: Hsla, cx: &App) -> Div {
    const WIDTH: Pixels = px(3.);
    div()
        .absolute()
        .inset(-WIDTH)
        .border(WIDTH)
        .border_color(color.alpha(0.5))
        .rounded(cx.theme().radius + WIDTH)
}

/// Lies on a picture, so one with a white edge doesn't run into a white panel.
pub fn picture_edge(cx: &App) -> Hsla {
    let ink = if cx.theme().is_dark() {
        gpui_kit::white()
    } else {
        gpui_kit::black()
    };
    ink.alpha(0.1)
}

/// Over something that can't be used right now. What is below still shows through.
pub fn veil(cx: &App) -> Hsla {
    cx.roles().page.alpha(0.6)
}

/// What a progress bar fills. See-through, so it also shows on a row under the pointer.
pub fn track(cx: &App) -> Hsla {
    cx.roles().todo.alpha(0.2)
}

/// How strong a card or sub-task shows on the board while it is in the hand.
pub const LEFT_BEHIND: f32 = 0.4;

/// Until the pointer is there, or the keyboard. Unlike with `invisible`, Tab still stops at it and
/// a screen reader finds it.
pub fn unseen<E: Styled>(element: E) -> E {
    element.opacity(0.)
}

/// Takes `unseen` back.
pub fn seen<E: Styled>(element: E) -> E {
    element.opacity(1.)
}

pub fn left_behind<E: Styled>(element: E) -> E {
    element.opacity(LEFT_BEHIND)
}

/// Around what is only a copy or on its way out. 1 shows it as it is, 0 not at all.
pub fn faded(strength: f32) -> Div {
    fade(div(), strength)
}

/// The same for what is there already, while it comes in.
pub fn fade<T: Styled>(it: T, strength: f32) -> T {
    it.opacity(strength)
}

/// Behind the text of an input, as GPUI Kit draws it. See-through in dark.
pub fn input_background(cx: &App) -> Hsla {
    cx.theme().input_background()
}

/// Behind selected text.
pub fn selection(cx: &App) -> Hsla {
    cx.theme().selection
}

/// The font of code.
pub fn mono(cx: &App) -> SharedString {
    cx.theme().mono_font_family.clone()
}

/// A colour that someone chose for text in Jira, such as "#ff5630", so that it can be read in both
/// themes. `on` is a background they chose too.
pub fn chosen_text(color: &str, on: Option<Hsla>, cx: &App) -> Option<Hsla> {
    // `hover` is the hardest surface to read on, in both themes.
    Some(apart(solid(color)?, on.unwrap_or(cx.roles().hover), 4.5))
}

/// A colour that someone chose for a background in Jira, so that our text can be read on it.
pub fn chosen_background(color: &str, cx: &App) -> Option<Hsla> {
    let mut color = solid(color)?;
    if cx.theme().is_dark() {
        // Made for a white page, so far too bright here.
        color.s *= 0.5;
        color.l = color.l.min(0.22);
    }
    // All text can be read on `hover`, so also on what is at least as far from it.
    let roles = cx.roles();
    Some(apart(color, roles.text, contrast(roles.hover, roles.text)))
}

/// A colour that someone chose for the line around a picture, so that it can be seen.
pub fn chosen_line(color: &str, cx: &App) -> Option<Hsla> {
    let roles = cx.roles();
    match Rgba::try_from(color).ok()?.a < 1. {
        // The pale one that Confluence offers, made for a white page.
        true => Some(roles.line),
        false => Some(apart(solid(color)?, roles.raised, 3.)),
    }
}

fn solid(color: &str) -> Option<Hsla> {
    let color = Rgba::try_from(color).ok()?;
    Some(Hsla::from(Rgba { a: 1., ..color }))
}

/// Makes a colour lighter or darker until it has at least this contrast with the other one.
fn apart(mut color: Hsla, from: Hsla, least: f32) -> Hsla {
    let lighter = contrast(from, gpui_kit::white()) > contrast(from, gpui_kit::black());
    while contrast(color, from) < least && (0. ..=1.).contains(&color.l) {
        color.l += if lighter { 0.01 } else { -0.01 };
    }
    color.l = color.l.clamp(0., 1.);
    color
}

/// Gives the components of GPUI Kit the colours above. Call it once, after `gpui_kit::init`.
pub fn init(cx: &mut App) {
    let mode = cx.theme().mode;
    Theme::update(cx, |theme| {
        // The list limits that colour to a fifth of its strength, which nobody can see on a menu.
        theme.list.active_highlight = false;
        // Messages come below the bar at the top of the window and the row with "Search", so they
        // don't cover the buttons there.
        theme.notification.margins.top = TITLE_BAR_HEIGHT + px(50.);
        theme.light_theme = Rc::new(config(&LIGHT, ThemeMode::Light));
        theme.dark_theme = Rc::new(config(&DARK, ThemeMode::Dark));
    });
    Theme::change(mode, None, cx);
}

/// Light, dark, or what the system has.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Appearance {
    Light,
    Dark,
    #[default]
    System,
}

impl Global for Appearance {}

/// The one of a wallboard, while there is one that looks different.
#[derive(Default)]
struct OnWall(Option<Appearance>);

impl Global for OnWall {}

impl Appearance {
    pub const ALL: [Appearance; 3] = [Appearance::Light, Appearance::Dark, Appearance::System];

    pub fn name(self) -> &'static str {
        match self {
            Appearance::Light => "Light",
            Appearance::Dark => "Dark",
            Appearance::System => "Same as the system",
        }
    }

    /// How it is stored.
    pub fn word(self) -> &'static str {
        match self {
            Appearance::Light => "light",
            Appearance::Dark => "dark",
            Appearance::System => "system",
        }
    }

    pub fn read(word: Option<&str>) -> Appearance {
        let mut all = Appearance::ALL.into_iter();
        all.find(|it| Some(it.word()) == word).unwrap_or_default()
    }

    /// What someone chose.
    pub fn of(cx: &App) -> Appearance {
        cx.try_global().copied().unwrap_or_default()
    }

    pub fn choose(self, window: &mut Window, cx: &mut App) {
        cx.set_global(self);
        Appearance::follow(window, cx);
    }

    /// Draws everything in this one until it is called with `None`.
    pub fn on_wall(it: Option<Appearance>, window: &mut Window, cx: &mut App) {
        cx.set_global(OnWall(it));
        Appearance::follow(window, cx);
    }

    /// Draws everything in it. The system can change too.
    pub fn follow(window: &mut Window, cx: &mut App) {
        let on_wall = cx.try_global::<OnWall>().and_then(|it| it.0);
        match on_wall.unwrap_or(Appearance::of(cx)) {
            Appearance::Light => Theme::change(ThemeMode::Light, Some(window), cx),
            Appearance::Dark => Theme::change(ThemeMode::Dark, Some(window), cx),
            Appearance::System => Theme::sync_system_appearance(Some(window), cx),
        }
    }
}

/// What GPUI Kit calls each colour.
fn colors(roles: &Roles, mode: ThemeMode) -> BTreeMap<&'static str, String> {
    let hex = |color: Hsla| {
        let Rgba { r, g, b, a } = color.into();
        let [r, g, b, a] = [r, g, b, a].map(|part| (part * 255.).round() as u8);
        format!("#{r:02x}{g:02x}{b:02x}{a:02x}")
    };
    let overlay = if mode.is_dark() { 0.5 } else { 0.2 };
    let named = [
        ("background", roles.page),
        ("foreground", roles.text),
        ("border", roles.line),
        ("input.border", roles.line_input),
        ("muted.background", roles.sunken),
        ("muted.foreground", roles.text_muted),
        ("accent.background", roles.hover),
        ("accent.foreground", roles.text),
        ("popover.background", roles.menu),
        ("popover.foreground", roles.text),
        ("sidebar.background", roles.chrome),
        ("sidebar.foreground", roles.text),
        ("sidebar.border", roles.line),
        ("status_bar.background", roles.chrome),
        ("status_bar.border", roles.line),
        ("title_bar.background", roles.chrome),
        ("title_bar.border", roles.line),
        ("button.foreground", roles.text),
        ("button.hover.background", roles.hover),
        ("button.active.background", roles.pressed),
        ("secondary.background", roles.hover),
        ("secondary.foreground", roles.text),
        ("secondary.hover.background", roles.pressed),
        ("secondary.active.background", roles.selected),
        ("primary.background", roles.accent),
        ("primary.foreground", roles.on_accent),
        ("primary.hover.background", roles.accent_hover),
        ("primary.active.background", roles.accent_pressed),
        ("danger.background", roles.danger),
        ("danger.foreground", roles.on_accent),
        ("button.danger.background", roles.danger_fill),
        ("button.danger.foreground", roles.on_accent),
        ("button.danger.hover.background", roles.danger_hover),
        ("button.danger.active.background", roles.danger_pressed),
        ("warning.background", roles.warning),
        ("success.background", roles.done),
        ("info.background", roles.in_progress),
        ("link", roles.accent_text),
        ("link.hover", roles.text),
        ("link.active", roles.text),
        ("ring", roles.focus),
        ("caret", roles.text),
        // Stronger, and muted text can't be read on it.
        ("selection.background", roles.accent_text.alpha(0.2)),
        ("drag.border", roles.accent_text),
        ("drop_target.background", roles.accent_text.alpha(0.15)),
        ("list.hover.background", roles.hover),
        ("list.highlight.foreground", roles.accent_text),
        // Tables are in the panel, and have no surface of their own.
        ("table.background", roles.raised),
        ("table.head.background", roles.raised),
        ("table.head.foreground", roles.text_muted),
        ("table.row.border", roles.line),
        ("table.active.background", gpui_kit::transparent_black()),
        ("table.active.border", roles.accent_text),
        ("table.hover.background", roles.raised_hover),
        ("progress.bar.background", roles.accent_text),
        ("skeleton.background", roles.hover),
        ("switch.background", roles.line_input),
        ("scrollbar.background", gpui_kit::transparent_black()),
        ("scrollbar.thumb.background", roles.text_muted.alpha(0.4)),
        (
            "scrollbar.thumb.hover.background",
            roles.text_muted.alpha(0.7),
        ),
        ("overlay", gpui_kit::black().alpha(overlay)),
    ];
    named.map(|(name, color)| (name, hex(color))).into()
}

fn config(roles: &Roles, mode: ThemeMode) -> ThemeConfig {
    let config = json!({
        "name": "Jirst",
        "mode": mode,
        "radius": 6,
        "radius.lg": 10,
        "colors": colors(roles, mode),
    });
    serde_json::from_value(config).expect("the theme has the right shape")
}

/// The contrast between two solid colours, from 1 to 21, as WCAG measures it.
pub fn contrast(one: Hsla, other: Hsla) -> f32 {
    let brightness = |color: Hsla| {
        let color = Rgba::from(color);
        let linear = |part: f32| match part {
            ..=0.04045 => part / 12.92,
            _ => ((part + 0.055) / 1.055).powf(2.4),
        };
        0.2126 * linear(color.r) + 0.7152 * linear(color.g) + 0.0722 * linear(color.b)
    };
    let (one, other) = (brightness(one), brightness(other));
    (one.max(other) + 0.05) / (one.min(other) + 0.05)
}

#[cfg(test)]
mod tests {
    use std::{fs, path::Path};

    use gpui_kit::TestAppContext;

    use super::*;

    fn all_of(roles: &Roles, names: &[&str]) -> Vec<(&'static str, Hsla)> {
        let all = roles.all().into_iter();
        all.filter(|(name, _)| names.contains(name)).collect()
    }

    #[test]
    fn colors_can_be_read() {
        for (mode, roles) in [("light", &*LIGHT), ("dark", &*DARK)] {
            let at_least = |lowest: f32, front: &[&str], back: &[&str]| {
                let all = roles.all();
                let color = |name: &str| all.iter().find(|(at, _)| *at == name).unwrap().1;
                for (front, back) in front.iter().flat_map(|f| back.iter().map(move |b| (f, b))) {
                    let ratio = contrast(color(front), color(back));
                    assert!(ratio >= lowest, "{mode}: {front} on {back} is {ratio:.2}");
                }
            };
            let surfaces = [
                "page",
                "chrome",
                "sunken",
                "raised",
                "raised_hover",
                "menu",
                "hover",
                "selected",
                "flagged",
                "flagged_hover",
            ];
            let texts = ["text", "text_muted", "accent_text", "danger", "warning"];
            at_least(4.5, &texts, &surfaces);
            at_least(4.5, &["text"], &["pressed"]);
            let fills = ["accent", "accent_hover", "accent_pressed"];
            at_least(4.5, &["on_accent"], &fills);
            let fills = ["danger_fill", "danger_hover", "danger_pressed"];
            at_least(4.5, &["on_accent"], &fills);
            at_least(4.5, &["todo"], &["todo_tint"]);
            at_least(4.5, &["in_progress"], &["in_progress_tint"]);
            at_least(4.5, &["done"], &["done_tint"]);
            for tint in ["info", "note", "success", "warning", "danger"] {
                let tint = format!("{tint}_tint");
                let name = tint.trim_end_matches("_tint");
                at_least(4.5, &["text", "text_muted", "accent_text", name], &[&tint]);
            }
            at_least(
                4.5,
                &["text", "accent_text"],
                &["comment_tint", "comment_open"],
            );
            at_least(3., &["comment"], &["comment_tint", "page", "raised"]);
            let epics = crate::ui::EPIC_COLOURS.map(|it| format!("epic_{it}"));
            let epics: Vec<&str> = epics.iter().map(String::as_str).collect();
            at_least(4.5, &["on_epic"], &epics[..7]);
            at_least(4.5, &["on_accent"], &epics[7..]);
            // Icons and the edges of inputs.
            at_least(3., &["epic", "story", "task", "bug"], &surfaces);
            at_least(3., &["star"], &["chrome"]);
            // GPUI Kit draws the ring of what has the keyboard at half its strength.
            for (name, back) in all_of(roles, &surfaces) {
                let ratio = contrast(back.blend(roles.focus.alpha(0.5)), back);
                assert!(ratio >= 3., "{mode}: the ring on {name} is {ratio:.2}");
            }
            let cards: Vec<_> = roles.all().into_iter().map(|(name, _)| name).collect();
            let cards: Vec<_> = cards
                .into_iter()
                .filter(|it| it.starts_with("card_"))
                .collect();
            assert_eq!(cards.len(), 9);
            at_least(
                3.,
                &cards,
                &[
                    "raised",
                    "raised_hover",
                    "selected",
                    "flagged",
                    "flagged_hover",
                    "menu",
                ],
            );
            at_least(
                3.,
                &["line_input"],
                &["page", "chrome", "raised", "menu", "hover"],
            );
        }
    }

    #[test]
    fn format_rules_can_be_read() {
        for (mode, roles) in [("light", &*LIGHT), ("dark", &*DARK)] {
            let all = roles.all().into_iter();
            let all: Vec<_> = all
                .filter(|(name, _)| name.starts_with("format_"))
                .collect();
            assert_eq!(all.len(), 9);
            for (name, color) in all {
                for fill in [Fill::Rest, Fill::Hover, Fill::Selected] {
                    let back = fill_of(color, fill, roles);
                    for text in [roles.text, roles.text_muted, roles.accent_text] {
                        let ratio = contrast(text, back);
                        assert!(ratio >= 4.5, "{mode}: {name}, {fill:?} is {ratio:.2}");
                    }
                    // Of work types and priorities.
                    let icons = [roles.epic, roles.story, roles.task, roles.bug];
                    for icon in icons.into_iter().chain([roles.danger, roles.warning]) {
                        let ratio = contrast(icon, back);
                        assert!(
                            ratio >= 3.,
                            "{mode}: an icon on {name}, {fill:?} is {ratio:.2}"
                        );
                    }
                }
            }
        }
    }

    /// They are all pale, so they can't differ as much as the colours of a chart. This is the most
    /// that leaves the text readable.
    #[test]
    fn format_rules_differ() {
        for (mode, least) in [("light", 4.5), ("dark", 7.)] {
            let all = ROLES.iter().filter(|it| it.0.starts_with("format_"));
            let all = all.map(|(name, light, dark)| {
                let (l, c, h) = if mode == "light" { *light } else { *dark };
                let (sin, cos) = h.to_radians().sin_cos();
                (name, [l, c * cos, c * sin])
            });
            let all: Vec<_> = all.collect();
            for (at, (name, one)) in all.iter().enumerate() {
                for (next, other) in &all[at + 1..] {
                    let parts = one.iter().zip(other).map(|(a, b)| (a - b).powi(2));
                    let apart = parts.sum::<f32>().sqrt() * 100.;
                    assert!(
                        apart >= least,
                        "{mode}: {name} and {next} are {apart:.1} apart"
                    );
                }
            }
        }
    }

    /// How far apart two colours look, as distance in OKLab times 100, for someone who sees all
    /// colours, no red, or no green (Machado and others, 2009). Under 8 they are hard to tell apart.
    fn apart(one: Hsla, other: Hsla) -> f32 {
        const SIGHT: [[[f32; 3]; 3]; 3] = [
            [[1., 0., 0.], [0., 1., 0.], [0., 0., 1.]],
            [
                [0.152286, 1.052583, -0.204868],
                [0.114503, 0.786281, 0.099216],
                [-0.003882, -0.048116, 1.051998],
            ],
            [
                [0.367322, 0.860646, -0.227968],
                [0.280085, 0.672501, 0.047413],
                [-0.01182, 0.04294, 0.968881],
            ],
        ];
        let times = |m: &[[f32; 3]; 3], v: [f32; 3]| {
            m.map(|row| row[0] * v[0] + row[1] * v[1] + row[2] * v[2])
        };
        let lab = |sight: &[[f32; 3]; 3], color: Hsla| {
            let Rgba { r, g, b, .. } = color.into();
            let linear = [r, g, b].map(|part| match part {
                ..=0.04045 => part / 12.92,
                _ => ((part + 0.055) / 1.055).powf(2.4),
            });
            let seen = times(sight, linear).map(|part| part.clamp(0., 1.));
            let cones = [
                [0.41222146, 0.53633255, 0.051445995],
                [0.2119035, 0.6806995, 0.10739696],
                [0.08830246, 0.28171885, 0.6299787],
            ];
            let to_lab = [
                [0.21045426, 0.7936178, -0.004072047],
                [1.9779985, -2.4285922, 0.4505937],
                [0.025904037, 0.78277177, -0.80867577],
            ];
            times(&to_lab, times(&cones, seen).map(f32::cbrt))
        };
        let distance = |sight| {
            let (one, other) = (lab(sight, one), lab(sight, other));
            let parts = one.iter().zip(other).map(|(a, b)| (a - b).powi(2));
            parts.sum::<f32>().sqrt() * 100.
        };
        SIGHT.iter().map(distance).fold(f32::MAX, f32::min)
    }

    #[test]
    fn chart_colors_differ_from_their_neighbours() {
        for (mode, roles) in [("light", &*LIGHT), ("dark", &*DARK)] {
            let all = roles.all();
            let charts: Vec<_> = all.iter().filter(|it| it.0.starts_with("chart_")).collect();
            assert_eq!(charts.len(), 8);
            for (at, (name, color)) in charts.iter().enumerate() {
                let ratio = contrast(*color, roles.raised);
                assert!(ratio >= 3., "{mode}: {name} on raised is {ratio:.2}");
                // In a pie chart the last one lies next to the first.
                let (next, other) = charts[(at + 1) % charts.len()];
                let apart = apart(*color, *other);
                assert!(
                    apart >= 10.,
                    "{mode}: {name} and {next} are {apart:.1} apart"
                );
            }
            // What sprint, epic and version reports show together: left, done and scope.
            let pairs = [
                ("left and done", roles.chart_1, roles.done),
                ("done and scope", roles.done, roles.chart_7),
                ("scope and left", roles.chart_7, roles.chart_1),
            ];
            for (name, one, other) in pairs {
                let apart = apart(one, other);
                assert!(apart >= 10., "{mode}: {name} are {apart:.1} apart");
                // Those charts can be read in greys too.
                let ratio = contrast(one, other);
                assert!(ratio >= 1.4, "{mode}: {name} are {ratio:.2} in greys");
            }
        }
    }

    #[test]
    fn design_md_has_the_same_colors() {
        let text = include_str!("../../../DESIGN.md");
        let row = |line: &str| {
            let cells: Vec<_> = line.split('|').map(str::trim).collect();
            let name = cells.get(1)?.strip_prefix('`')?.strip_suffix('`')?;
            let color = |cell: &str| {
                let parts: Vec<f32> = cell
                    .split(' ')
                    .filter_map(|part| part.parse().ok())
                    .collect();
                <[f32; 3]>::try_from(parts).ok().map(|[l, c, h]| (l, c, h))
            };
            Some((
                name.to_string(),
                color(cells.get(2)?)?,
                color(cells.get(3)?)?,
            ))
        };
        let written: Vec<_> = text.lines().filter_map(row).collect();
        let real: Vec<_> = ROLES
            .iter()
            .map(|(name, light, dark)| (name.to_string(), *light, *dark))
            .collect();
        assert_eq!(written, real);
    }

    /// Colours come from the roles, so both themes and DESIGN.md stay right.
    #[test]
    fn screens_have_no_colors_of_their_own() {
        let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut paths = vec![folder];
        while let Some(path) = paths.pop() {
            if path.is_dir() {
                paths.extend(fs::read_dir(path).unwrap().map(|file| file.unwrap().path()));
                continue;
            }
            if path.ends_with("theme.rs") {
                continue;
            }
            for (index, line) in fs::read_to_string(&path).unwrap().lines().enumerate() {
                let loose = [
                    "hsla(",
                    "rgb(",
                    "rgba(",
                    "oklch(",
                    "black()",
                    "white()",
                    ".opacity(",
                    ".alpha(",
                    "::red()",
                    "::green()",
                    "::blue()",
                    "::yellow()",
                ];
                let found = loose.iter().find(|name| line.contains(**name));
                let place = format!("{}:{}", path.display(), index + 1);
                assert_eq!(found, None, "{place}: use a role from cx.roles()");
                // Everything else in the theme of GPUI Kit is a colour.
                let shape = [
                    "radius",
                    "motion_tokens",
                    "is_dark",
                    "mode",
                    "font_family",
                    "spacing_tokens",
                ];
                for part in line.split("theme().").skip(1) {
                    let is_shape = shape.iter().any(|name| part.starts_with(name));
                    assert!(is_shape, "{place}: use a role from cx.roles()");
                }
            }
        }
    }

    #[gpui_kit::test]
    fn components_follow_the_theme(cx: &mut TestAppContext) {
        cx.update(|cx| {
            gpui_kit::init(cx);
            init(cx);
            for (mode, roles) in [(ThemeMode::Dark, &*DARK), (ThemeMode::Light, &*LIGHT)] {
                Theme::change(mode, None, cx);
                assert_eq!(cx.roles().page, roles.page);
                let theme = cx.theme();
                let same = |one: Hsla, other: Hsla| {
                    let (one, other) = (Rgba::from(one), Rgba::from(other));
                    let near = |one: f32, other: f32| (one - other).abs() < 0.01;
                    near(one.r, other.r) && near(one.g, other.g) && near(one.b, other.b)
                };
                let pairs = [
                    ("page", theme.background, roles.page),
                    ("menu", theme.popover, roles.menu),
                    ("input", theme.input, roles.line_input),
                    ("switch, off", theme.switch, roles.line_input),
                    ("primary button", theme.button_primary, roles.accent),
                    ("danger button", theme.button_danger, roles.danger_fill),
                    ("ghost button, hovered", theme.button_hover, roles.hover),
                    ("ghost button, on", theme.secondary_active, roles.selected),
                    ("error", theme.danger, roles.danger),
                    ("focus", theme.ring, roles.focus),
                ];
                for (name, real, wanted) in pairs {
                    assert!(same(real, wanted), "{mode:?}: {name}");
                }
            }
        });
    }

    /// The colours that GPUI Kit works out itself, and those that lie over something else.
    #[gpui_kit::test]
    fn components_can_be_read(cx: &mut TestAppContext) {
        let mut wrong = Vec::new();
        cx.update(|cx| {
            gpui_kit::init(cx);
            init(cx);
            for mode in [ThemeMode::Light, ThemeMode::Dark] {
                Theme::change(mode, None, cx);
                let (it, roles) = (cx.theme(), cx.roles());
                let mut check = |name: &str, text: Hsla, layers: &[Hsla], least: f32| {
                    let back = layers.iter().fold(roles.page, |back, it| back.blend(*it));
                    let ratio = contrast(back.blend(text), back);
                    if ratio < least {
                        wrong.push(format!("{mode:?}: {name} is {ratio:.2}, not {least}"));
                    }
                };
                for (name, back) in [
                    ("page", roles.page),
                    ("chrome", roles.chrome),
                    ("sunken", roles.sunken),
                    ("raised", roles.raised),
                    ("menu", roles.menu),
                ] {
                    let on = |what: &str| format!("{what} on {name}");
                    check(
                        &on("a placeholder"),
                        it.muted_foreground,
                        &[back, input_background(cx)],
                        4.5,
                    );
                    check(&on("a link"), it.link, &[back], 4.5);
                    check(&on("a tab"), it.tab_foreground, &[back, it.tab], 4.5);
                    check(
                        &on("the open tab"),
                        it.tab_active_foreground,
                        &[back, it.tab_active],
                        4.5,
                    );
                    check(
                        &on("text on a tab bar"),
                        it.tab_foreground,
                        &[back, it.tab_bar_segmented],
                        4.5,
                    );
                    check(
                        &on("a match in a list"),
                        it.list_highlight_foreground,
                        &[back, it.list_hover],
                        4.5,
                    );
                    check(
                        &on("a row in a list"),
                        it.foreground,
                        &[back, it.list_active],
                        4.5,
                    );
                    for (what, text) in [("text", roles.text), ("muted text", roles.text_muted)] {
                        check(
                            &on(&format!("selected {what}")),
                            text,
                            &[back, it.selection],
                            4.5,
                        );
                        check(
                            &on(&format!("{what} to drop on")),
                            text,
                            &[back, it.drop_target],
                            4.5,
                        );
                    }
                    for (what, icon) in [
                        ("the icon of info", it.info),
                        ("the icon of success", it.success),
                        ("the icon of a warning", it.warning),
                        ("the icon of an error", it.danger),
                    ] {
                        check(&on(what), icon, &[back], 3.);
                    }
                }
                for (name, text, back) in [
                    ("a button", it.button_foreground, it.button),
                    (
                        "a primary button",
                        it.button_primary_foreground,
                        it.button_primary,
                    ),
                    (
                        "a primary button, hovered",
                        it.button_primary_foreground,
                        it.button_primary_hover,
                    ),
                    (
                        "a danger button",
                        it.button_danger_foreground,
                        it.button_danger,
                    ),
                    (
                        "a danger button, hovered",
                        it.button_danger_foreground,
                        it.button_danger_hover,
                    ),
                    (
                        "a second button",
                        it.button_secondary_foreground,
                        it.button_secondary,
                    ),
                    (
                        "a second button, hovered",
                        it.button_secondary_foreground,
                        it.button_secondary_hover,
                    ),
                    ("a menu item", it.accent_foreground, it.accent),
                    ("muted", it.muted_foreground, it.muted),
                    (
                        "the head of a table",
                        it.table_head_foreground,
                        it.table_head,
                    ),
                    (
                        "the sidebar",
                        it.sidebar_accent_foreground,
                        it.sidebar_accent,
                    ),
                ] {
                    check(name, text, &[back], 4.5);
                }
            }
        });
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }

    #[gpui_kit::test]
    fn chosen_colors_can_be_read(cx: &mut TestAppContext) {
        cx.update(|cx| {
            gpui_kit::init(cx);
            init(cx);
            for mode in [ThemeMode::Dark, ThemeMode::Light] {
                Theme::change(mode, None, cx);
                let roles = cx.roles();
                for color in [
                    "#000000",
                    "#fff",
                    "#172b4d",
                    "#ff5630",
                    "#ffff00",
                    "#808080",
                    "#DEEBFF",
                    "#00000000",
                ] {
                    let back = chosen_background(color, cx).unwrap();
                    let on_back = chosen_text(color, Some(back), cx).unwrap();
                    let text = chosen_text(color, None, cx).unwrap();
                    for (text, back) in [
                        (roles.text, back),
                        (roles.text_muted, back),
                        (roles.accent_text, back),
                        // Coloured text in a panel with a colour of its own.
                        (text, back),
                        (on_back, back),
                        (text, roles.raised),
                        (text, roles.hover),
                    ] {
                        let ratio = contrast(text, back);
                        assert!(ratio >= 4.45, "{mode:?}: {color} gives {ratio:.2}");
                    }
                }
                for color in ["", "red", "#12", "#ééé", "var(--x)"] {
                    assert_eq!(chosen_text(color, None, cx), None);
                    assert_eq!(chosen_background(color, cx), None);
                }
            }
        });
    }

    /// GPUI Kit ignores a name it doesn't know, and then shows its own colour.
    #[test]
    fn gpui_kit_knows_every_name() {
        let config = serde_json::to_value(config(&LIGHT, ThemeMode::Light)).unwrap();
        for (name, color) in colors(&LIGHT, ThemeMode::Light) {
            assert_eq!(config["colors"][name], color, "{name}");
        }
    }
}
