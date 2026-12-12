//! One focus model for the keyboard, the mouse and the controller.
//!
//! Keys ([`key_to_nav`]) and controller buttons (`gamepad::pad_to_nav`)
//! become [`Nav`]s; [`Focus::apply`] moves the focus over a page's widgets
//! (`pages::layout_page`) and says what to do ([`Action`]). A click moves the
//! same focus ([`Focus::set`]). [`Hover`] fades the mouse-hover highlight.
//! Pure: no window, no clock (times are passed in).

use windows::Win32::UI::Input::KeyboardAndMouse::{
    VIRTUAL_KEY, VK_DOWN, VK_ESCAPE, VK_LEFT, VK_NEXT, VK_PRIOR, VK_RETURN, VK_RIGHT, VK_SPACE,
    VK_TAB, VK_UP,
};

use super::PageId;
use super::widgets::{Widget, WidgetId, WidgetKind};

/// A step of navigation, from a key or a controller button.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Nav {
    Up,
    Down,
    Left,
    Right,
    Activate,
    Back,
    NextTab,
    PrevTab,
}

/// The [`Nav`] of virtual key `vk` (`shift`: Shift is held): the arrows,
/// Enter and Space (activate), Esc (back), Tab and Shift+Tab, and PageDown
/// and PageUp (next and previous tab). Other keys: `None`.
pub fn key_to_nav(vk: u16, shift: bool) -> Option<Nav> {
    Some(match VIRTUAL_KEY(vk) {
        VK_UP => Nav::Up,
        VK_DOWN => Nav::Down,
        VK_LEFT => Nav::Left,
        VK_RIGHT => Nav::Right,
        VK_RETURN | VK_SPACE => Nav::Activate,
        VK_ESCAPE => Nav::Back,
        VK_TAB if shift => Nav::PrevTab,
        VK_TAB | VK_NEXT => Nav::NextTab,
        VK_PRIOR => Nav::PrevTab,
        _ => return None,
    })
}

/// What the window does after [`Focus::apply`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    None,
    /// Press this widget (a tab shows its page).
    Activate(WidgetId),
    /// Step this ◀ ▶ setting by -1 or +1.
    Step(WidgetId, i32),
    Back,
}

/// Which widget has the focus: the `index`th interactive widget
/// (`Widget::interactive`, in the widget list's order) of `page`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Focus {
    page: PageId,
    index: usize,
}

impl Focus {
    /// The focus on `page`'s first interactive widget (the Play tab).
    pub fn new(page: PageId) -> Self {
        Self { page, index: 0 }
    }

    /// The focused widget among `widgets`; `None` when none is interactive.
    /// When the page has fewer than before, its last one.
    pub fn current(&self, widgets: &[Widget]) -> Option<WidgetId> {
        let list = focusable(widgets);
        list.get(self.index.min(list.len().checked_sub(1)?))
            .map(|w| w.id)
    }

    /// Moves the focus to `id` (a click). `false` when `id` is not an
    /// interactive widget of `widgets`.
    pub fn set(&mut self, id: WidgetId, widgets: &[Widget]) -> bool {
        match focusable(widgets).iter().position(|w| w.id == id) {
            Some(index) => {
                self.index = index;
                true
            }
            None => false,
        }
    }

    /// The window now shows `page`.
    pub fn set_page(&mut self, page: PageId) {
        self.page = page;
    }

    /// Applies `nav` to the focus over `widgets` (the page shown):
    /// - Up and Down move to the previous and next interactive widget,
    ///   wrapping round the page (the tabs first, then the page's own);
    /// - Left and Right step a ◀ ▶ row; elsewhere they move to the nearest
    ///   interactive widget on that side, if there is one;
    /// - NextTab and PrevTab move to the next or previous page's tab
    ///   (wrapping) and activate it;
    /// - Activate presses the focused widget; Back is passed on.
    pub fn apply(&mut self, nav: Nav, widgets: &[Widget]) -> Action {
        let list = focusable(widgets);
        if let Nav::NextTab | Nav::PrevTab = nav {
            let at = PageId::ALL
                .iter()
                .position(|&p| p == self.page)
                .unwrap_or(0);
            let step = if nav == Nav::NextTab {
                1
            } else {
                PageId::ALL.len() - 1
            };
            self.page = PageId::ALL[(at + step) % PageId::ALL.len()];
            let tab = WidgetId::Tab(self.page);
            if let Some(index) = list.iter().position(|w| w.id == tab) {
                self.index = index;
            }
            return Action::Activate(tab);
        }
        if nav == Nav::Back {
            return Action::Back;
        }
        let Some(last) = list.len().checked_sub(1) else {
            return Action::None;
        };
        let i = self.index.min(last);
        self.index = i;
        let here = list[i];
        match nav {
            Nav::Up => self.index = if i == 0 { last } else { i - 1 },
            Nav::Down => self.index = if i == last { 0 } else { i + 1 },
            Nav::Left | Nav::Right => {
                let step = if nav == Nav::Left { -1 } else { 1 };
                if let WidgetKind::ArrowRow { .. } = here.kind {
                    return Action::Step(here.id, step);
                }
                if let Some(index) = beside(&list, i, step) {
                    self.index = index;
                }
            }
            Nav::Activate => {
                if let WidgetKind::Tab { page, .. } = here.kind {
                    self.page = page;
                }
                return Action::Activate(here.id);
            }
            // Answered before the focus was looked at.
            Nav::Back | Nav::NextTab | Nav::PrevTab => {}
        }
        Action::None
    }
}

/// The widgets the focus moves between, in order.
fn focusable(widgets: &[Widget]) -> Vec<&Widget> {
    widgets.iter().filter(|w| w.interactive()).collect()
}

/// The index in `list` of the widget beside `list[i]` on the left
/// (`step` -1) or the right (+1):
/// - on the same side of the column edge, the nearest widget wholly on that
///   side, nearness counting vertical distance twice;
/// - from the page leftwards into the column, the selected tab;
/// - from the column rightwards into the page, the page's first widget.
fn beside(list: &[&Widget], i: usize, step: i32) -> Option<usize> {
    let here = list[i];
    let centre_y = |w: &Widget| w.rect.y + w.rect.h / 2.0;
    let near = list
        .iter()
        .enumerate()
        .filter(|(j, w)| *j != i && w.in_column() == here.in_column())
        .filter_map(|(j, w)| {
            let gap = if step < 0 {
                here.rect.x - w.rect.right()
            } else {
                w.rect.x - here.rect.right()
            };
            // Wholly on that side (a hundredth of a pixel of rounding).
            (gap >= -0.01).then(|| (j, gap + 2.0 * (centre_y(w) - centre_y(here)).abs()))
        })
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(j, _)| j);
    near.or_else(|| match (step < 0, here.in_column()) {
        (true, false) => list
            .iter()
            .position(|w| matches!(w.kind, WidgetKind::Tab { selected: true, .. })),
        (false, true) => list.iter().position(|w| !w.in_column()),
        _ => None,
    })
}

/// How long the hover highlight takes to fade in or out (feature A).
pub const HOVER_MS: f32 = 120.0;

/// The mouse-hover highlight: the widget under the mouse fades in over
/// [`HOVER_MS`] and the one it left fades out.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Hover {
    target: Option<WidgetId>,
    /// Each fading or shown widget and its linear level, 0..=1.
    levels: Vec<(WidgetId, f32)>,
}

impl Hover {
    /// The mouse is now over `id` (`None`: over no interactive widget, or
    /// outside the window). `true` when that changed.
    pub fn set(&mut self, id: Option<WidgetId>) -> bool {
        if id == self.target {
            return false;
        }
        self.target = id;
        if let Some(id) = id
            && !self.levels.iter().any(|(w, _)| *w == id)
        {
            self.levels.push((id, 0.0));
        }
        true
    }

    /// Moves every level `elapsed_ms` closer to its end (`f32::INFINITY`:
    /// straight there). `true` while any is still fading.
    pub fn advance(&mut self, elapsed_ms: f32) -> bool {
        let step = (elapsed_ms / HOVER_MS).max(0.0);
        let target = self.target;
        for (id, level) in &mut self.levels {
            *level = if Some(*id) == target {
                (*level + step).min(1.0)
            } else {
                (*level - step).max(0.0)
            };
        }
        self.levels
            .retain(|&(id, level)| level > 0.0 || Some(id) == target);
        self.levels.iter().any(|&(id, level)| {
            if Some(id) == target {
                level < 1.0
            } else {
                level > 0.0
            }
        })
    }

    /// The highlights for `Model::hover`, eased (smoothstep).
    pub fn amounts(&self) -> Vec<(WidgetId, f32)> {
        self.levels
            .iter()
            .map(|&(id, x)| (id, x * x * (3.0 - 2.0 * x)))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session::{Exit, Summary};
    use crate::ui::gamepad::pad_to_nav;
    use crate::ui::pages::layout_page;
    use crate::ui::widgets::ButtonId;
    use crate::ui::{Model, RectF};
    use std::path::PathBuf;
    use std::time::Duration;
    use windows::Win32::UI::Input::XboxController::{
        XINPUT_GAMEPAD_LEFT_SHOULDER, XINPUT_GAMEPAD_RIGHT_SHOULDER,
    };

    /// The Play page after a bad session: four tabs, Play, Open log and
    /// Zip logs.
    fn model(page: PageId) -> Model {
        Model {
            version: "v1.3.1-darp.1".to_owned(),
            system: Vec::new(),
            notice: None,
            status: "Ready to play".to_owned(),
            last_session: Some(Summary {
                played: Duration::from_secs(420),
                exit: Exit::Code(1),
                errors: Some(281),
                stalls: 0,
                recovered: 0,
                crash: Some(PathBuf::from("larp-1-2-3-0-crash.dmp")),
                log: None,
                backup: None,
            }),
            ..Model::new(page)
        }
    }

    fn play_page() -> Vec<Widget> {
        layout_page(
            PageId::Play,
            RectF::new(0.0, 0.0, 1080.0, 604.0),
            96.0,
            &model(PageId::Play),
        )
    }

    const ORDER: [WidgetId; 7] = [
        WidgetId::Tab(PageId::Play),
        WidgetId::Tab(PageId::GameSettings),
        WidgetId::Tab(PageId::Tools),
        WidgetId::Tab(PageId::Setup),
        WidgetId::Play,
        WidgetId::Button(ButtonId::OpenLog),
        WidgetId::Button(ButtonId::ZipLogs),
    ];

    #[test]
    fn arrows_move_and_wrap_within_page() {
        use windows::Win32::UI::Input::KeyboardAndMouse::{VK_A, VK_F10};
        for (vk, nav) in [
            (VK_UP, Nav::Up),
            (VK_DOWN, Nav::Down),
            (VK_LEFT, Nav::Left),
            (VK_RIGHT, Nav::Right),
            (VK_RETURN, Nav::Activate),
            (VK_SPACE, Nav::Activate),
            (VK_ESCAPE, Nav::Back),
        ] {
            assert_eq!(key_to_nav(vk.0, false), Some(nav), "{vk:?}");
            assert_eq!(key_to_nav(vk.0, true), Some(nav), "Shift+{vk:?}");
        }
        assert_eq!(key_to_nav(VK_A.0, false), None);
        assert_eq!(key_to_nav(VK_F10.0, false), None);

        let widgets = play_page();
        let mut focus = Focus::new(PageId::Play);
        assert_eq!(focus.current(&widgets), Some(ORDER[0]));
        // Down walks every interactive widget in order, then wraps.
        for want in ORDER[1..].iter().chain(&ORDER[..1]) {
            assert_eq!(focus.apply(Nav::Down, &widgets), Action::None);
            assert_eq!(focus.current(&widgets), Some(*want));
        }
        // Up wraps from the first to the last.
        assert_eq!(focus.apply(Nav::Up, &widgets), Action::None);
        assert_eq!(
            focus.current(&widgets),
            Some(WidgetId::Button(ButtonId::ZipLogs))
        );
        // Left and Right move sideways: Zip logs ↔ Open log; from the page
        // into the column to the selected tab, and from a tab to the page's
        // first widget.
        focus.apply(Nav::Left, &widgets);
        assert_eq!(
            focus.current(&widgets),
            Some(WidgetId::Button(ButtonId::OpenLog))
        );
        focus.apply(Nav::Right, &widgets);
        assert_eq!(
            focus.current(&widgets),
            Some(WidgetId::Button(ButtonId::ZipLogs))
        );
        focus.apply(Nav::Left, &widgets);
        focus.apply(Nav::Left, &widgets);
        assert_eq!(focus.current(&widgets), Some(WidgetId::Tab(PageId::Play)));
        assert!(focus.set(WidgetId::Tab(PageId::Setup), &widgets));
        focus.apply(Nav::Right, &widgets);
        assert_eq!(focus.current(&widgets), Some(WidgetId::Play));
        focus.apply(Nav::Left, &widgets);
        assert_eq!(focus.current(&widgets), Some(WidgetId::Tab(PageId::Play)));
        // Nothing left of the column: the focus stays.
        assert_eq!(focus.apply(Nav::Left, &widgets), Action::None);
        assert_eq!(focus.current(&widgets), Some(WidgetId::Tab(PageId::Play)));
        focus.apply(Nav::Right, &widgets);
        assert_eq!(focus.current(&widgets), Some(WidgetId::Play));
        // Nothing further right of Play: the focus stays.
        assert_eq!(focus.apply(Nav::Right, &widgets), Action::None);
        assert_eq!(focus.current(&widgets), Some(WidgetId::Play));
        // Only interactive widgets take the focus.
        assert!(!focus.set(WidgetId::Status, &widgets));
        assert_eq!(focus.current(&widgets), Some(WidgetId::Play));
        // Activate presses the focused widget; Back is passed on.
        assert_eq!(
            focus.apply(Nav::Activate, &widgets),
            Action::Activate(WidgetId::Play)
        );
        assert_eq!(focus.apply(Nav::Back, &widgets), Action::Back);
        // A page with fewer widgets: the focus is kept inside it.
        let mut far = Focus::new(PageId::Play);
        assert!(far.set(WidgetId::Button(ButtonId::ZipLogs), &widgets));
        let short = &widgets[..widgets.len() - 3];
        let in_short = far.current(short);
        assert!(short.iter().any(|w| Some(w.id) == in_short), "{in_short:?}");
    }

    /// A ◀ ▶ row between two plain buttons, one under the other.
    fn arrow_rows() -> Vec<Widget> {
        let button = |id, y| {
            Widget::new(
                WidgetId::Button(id),
                RectF::new(300.0, y, 60.0, 24.0),
                WidgetKind::Button {
                    label: "x".to_owned(),
                },
            )
        };
        vec![
            button(ButtonId::OpenLog, 100.0),
            Widget::new(
                WidgetId::Setting("frame_cap"),
                RectF::new(300.0, 140.0, 400.0, 31.0),
                WidgetKind::ArrowRow {
                    label: "Frame-rate cap".to_owned(),
                    value: "60".to_owned(),
                    note: None,
                    enabled: true,
                    line: true,
                    changed: false,
                    selected: false,
                },
            ),
            button(ButtonId::ZipLogs, 200.0),
        ]
    }

    #[test]
    fn left_right_steps_arrow_rows() {
        let widgets = arrow_rows();
        let row = WidgetId::Setting("frame_cap");
        let mut focus = Focus::new(PageId::GameSettings);
        assert!(focus.set(row, &widgets));
        assert_eq!(focus.apply(Nav::Left, &widgets), Action::Step(row, -1));
        assert_eq!(focus.apply(Nav::Right, &widgets), Action::Step(row, 1));
        // Stepping keeps the focus on the row; Up and Down still leave it.
        assert_eq!(focus.current(&widgets), Some(row));
        focus.apply(Nav::Down, &widgets);
        assert_eq!(
            focus.current(&widgets),
            Some(WidgetId::Button(ButtonId::ZipLogs))
        );
        // On a plain button Left and Right move the focus (nothing beside
        // it here, so it stays) and step nothing.
        assert_eq!(focus.apply(Nav::Left, &widgets), Action::None);
        assert_eq!(focus.apply(Nav::Right, &widgets), Action::None);
        assert_eq!(
            focus.current(&widgets),
            Some(WidgetId::Button(ButtonId::ZipLogs))
        );
    }

    #[test]
    fn tab_and_shoulders_change_page() {
        assert_eq!(key_to_nav(VK_TAB.0, false), Some(Nav::NextTab));
        assert_eq!(key_to_nav(VK_TAB.0, true), Some(Nav::PrevTab));
        assert_eq!(key_to_nav(VK_NEXT.0, false), Some(Nav::NextTab));
        assert_eq!(key_to_nav(VK_PRIOR.0, false), Some(Nav::PrevTab));
        let (rb, lb) = (
            XINPUT_GAMEPAD_RIGHT_SHOULDER.0,
            XINPUT_GAMEPAD_LEFT_SHOULDER.0,
        );
        assert_eq!(pad_to_nav(0, rb), [Nav::NextTab]);
        assert_eq!(pad_to_nav(0, lb), [Nav::PrevTab]);

        let widgets = play_page();
        let mut focus = Focus::new(PageId::Play);
        assert!(focus.set(WidgetId::Button(ButtonId::OpenLog), &widgets));
        // Next: Game settings, from wherever the focus was; the focus goes
        // to that page's tab.
        let next = WidgetId::Tab(PageId::GameSettings);
        assert_eq!(focus.apply(Nav::NextTab, &widgets), Action::Activate(next));
        assert_eq!(focus.page, PageId::GameSettings);
        assert_eq!(focus.current(&widgets), Some(next));
        // Through every page and round again.
        for page in [PageId::Tools, PageId::Setup, PageId::Play] {
            assert_eq!(
                focus.apply(Nav::NextTab, &widgets),
                Action::Activate(WidgetId::Tab(page))
            );
            assert_eq!(focus.page, page);
        }
        // Back from Play wraps to Setup.
        assert_eq!(
            focus.apply(Nav::PrevTab, &widgets),
            Action::Activate(WidgetId::Tab(PageId::Setup))
        );
        assert_eq!(focus.current(&widgets), Some(WidgetId::Tab(PageId::Setup)));
        // Activating a tab presses it like a click.
        assert!(focus.set(WidgetId::Tab(PageId::Tools), &widgets));
        assert_eq!(
            focus.apply(Nav::Activate, &widgets),
            Action::Activate(WidgetId::Tab(PageId::Tools))
        );
    }

    /// The focused widget carries `focused` (its ring is drawn) after
    /// keyboard navigation alone: no mouse, so nothing is hovered.
    #[test]
    fn focus_visible_without_hover() {
        let client = RectF::new(0.0, 0.0, 1080.0, 604.0);
        let mut m = model(PageId::Play);
        let mut focus = Focus::new(PageId::Play);
        let widgets = layout_page(PageId::Play, client, 96.0, &m);
        assert!(widgets.iter().all(|w| !w.focused && w.hover == 0.0));
        for want in &ORDER[1..] {
            focus.apply(Nav::Down, &widgets);
            m.focus = focus.current(&widgets);
            let shown = layout_page(PageId::Play, client, 96.0, &m);
            let focused: Vec<WidgetId> = shown.iter().filter(|w| w.focused).map(|w| w.id).collect();
            assert_eq!(focused, [*want]);
            assert!(shown.iter().all(|w| w.hover == 0.0), "{shown:?}");
        }
        // Hover is its own flag: a hovered widget is not focused.
        m.focus = None;
        m.hover = vec![(WidgetId::Play, 0.5)];
        let shown = layout_page(PageId::Play, client, 96.0, &m);
        let play = shown.iter().find(|w| w.id == WidgetId::Play).unwrap();
        assert_eq!((play.focused, play.hover), (false, 0.5));
    }

    #[test]
    fn hover_fades_in_and_out_over_120_ms() {
        let mut hover = Hover::default();
        assert!(hover.set(Some(WidgetId::Play)));
        assert!(!hover.set(Some(WidgetId::Play)));
        assert_eq!(hover.amounts(), [(WidgetId::Play, 0.0)]);
        assert!(hover.advance(60.0));
        assert_eq!(hover.amounts(), [(WidgetId::Play, 0.5)]);
        assert!(!hover.advance(60.0));
        assert_eq!(hover.amounts(), [(WidgetId::Play, 1.0)]);
        // Moving to a tab: Play fades out while the tab fades in.
        let tab = WidgetId::Tab(PageId::Tools);
        assert!(hover.set(Some(tab)));
        assert!(hover.advance(30.0));
        let amounts = hover.amounts();
        assert_eq!(amounts.len(), 2);
        assert!(
            amounts.iter().all(|&(_, a)| a > 0.0 && a < 1.0),
            "{amounts:?}"
        );
        // Left alone, both reach their end and Play is forgotten.
        assert!(!hover.advance(f32::INFINITY));
        assert_eq!(hover.amounts(), [(tab, 1.0)]);
        assert!(hover.set(None));
        assert!(!hover.advance(120.0));
        assert_eq!(hover.amounts(), []);
        assert!(!hover.set(None));
    }
}
