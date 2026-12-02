//! Brave in a tab: the button beside "New tab" opens a tab whose content area is a Brave window,
//! Brave's own (its Shields, bookmarks, extensions, passwords and accounts), docked into Arke's
//! window (`arke_platform::windows::brave_dock`). Arke draws the tab and its title bar; the
//! window over the paper is Brave's, so the keys typed there are Brave's too (Arke's shortcuts
//! don't apply in it).
//!
//! Each frame the page is shown, the paper's place in the window is handed to the docked window;
//! a page not shown hides it. Closing the tab asks the Brave window to close.

use std::cell::Cell;
use std::collections::HashSet;
use std::rc::Rc;
use std::time::Duration;

use gpui::{AnyElement, ClickEvent, Context, Window, canvas, div, prelude::*, svg};
use rust_i18n::t;

use super::Workspace;
use crate::a11y::A11yExt as _;
use crate::assets::Icon;
use crate::theme;

/// How long a new Brave window is waited for, and how often it is looked for.
const FIND_FOR: Duration = Duration::from_secs(15);
const FIND_EVERY: Duration = Duration::from_millis(150);

/// The Windows side (`brave_dock`); elsewhere there is no Brave to dock.
#[cfg(windows)]
mod dock {
    pub(super) use arke_platform::windows::brave_dock::{
        alive, brave_exe, brave_windows, close, dock, launch, new_brave_window, place,
    };
}
#[cfg(not(windows))]
mod dock {
    use std::collections::HashSet;
    use std::path::{Path, PathBuf};
    pub(super) fn brave_exe() -> Option<PathBuf> {
        None
    }
    pub(super) fn launch(_: &Path, _: &str) -> std::io::Result<()> {
        Err(std::io::ErrorKind::Unsupported.into())
    }
    pub(super) fn brave_windows() -> HashSet<isize> {
        HashSet::new()
    }
    pub(super) fn new_brave_window(_: &HashSet<isize>) -> Option<isize> {
        None
    }
    pub(super) fn dock(_: isize, _: isize) -> bool {
        false
    }
    pub(super) fn place(_: isize, _: i32, _: i32, _: i32, _: i32, _: bool) {}
    pub(super) fn alive(_: isize) -> bool {
        false
    }
    pub(super) fn close(_: isize) {}
}

/// Where the tab's Brave window is.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Dock {
    /// Brave was started; its new window hasn't shown up yet.
    Opening,
    /// Docked: the window's handle.
    Docked(isize),
    /// Brave isn't installed where it installs itself.
    NoBrave,
    /// Its window didn't show up, or couldn't be taken in.
    Failed,
    /// The user closed it (its last tab) from inside.
    Closed,
}

/// A tab's Brave page.
pub(super) struct BrowserView {
    /// Tab that owns the page.
    pub(super) owner: super::pages::Owner,
    dock: Rc<Cell<Dock>>,
    /// Whether the window was last shown, so a hidden page hides it once, not every frame.
    shown: Rc<Cell<bool>>,
    /// Its last place (x, y, width, height in physical pixels), so it moves only when that changes.
    placed: Rc<Cell<Option<(i32, i32, i32, i32)>>>,
}

impl Drop for BrowserView {
    /// The tab closed (or the window): its Brave window closes too.
    fn drop(&mut self) {
        if let Dock::Docked(window) = self.dock.get() {
            dock::close(window);
        }
    }
}

impl BrowserView {
    fn hide(&self) {
        if let Dock::Docked(window) = self.dock.get()
            && self.shown.replace(false)
        {
            dock::place(window, 0, 0, 1, 1, false);
            self.placed.set(None);
        }
    }
}

impl Workspace {
    /// Whether the active tab shows a Brave page.
    pub(super) fn browser_open(&self) -> bool {
        self.pages.browsers.iter().any(|p| self.shows(&p.owner))
    }

    /// The Brave page button: opens a new tab with Brave in it.
    pub(super) fn open_brave_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_page_tab(window, cx);
        let owner = self.owner_here(true, cx);
        let state = Rc::new(Cell::new(Dock::Opening));
        let page = BrowserView {
            owner,
            dock: Rc::clone(&state),
            shown: Rc::new(Cell::new(false)),
            placed: Rc::new(Cell::new(None)),
        };
        self.pages.browsers.push(page);
        self.start_brave(state, window, cx);
    }

    /// Before each frame: Brave pages not shown hide their window; a window the user closed from
    /// inside leaves its page saying so.
    pub(super) fn sync_browsers(&self) {
        for page in &self.pages.browsers {
            if let Dock::Docked(w) = page.dock.get()
                && !dock::alive(w)
            {
                page.dock.set(Dock::Closed);
                continue;
            }
            if !self.shows(&page.owner) {
                page.hide();
            }
        }
    }

    /// Closes the active tab's Brave page and opens Brave again in its place.
    fn reopen_brave(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let here = self.active_view().entity_id();
        let Some(ix) = self
            .pages
            .browsers
            .iter()
            .position(|p| p.owner.view == here)
        else {
            return;
        };
        // The same tab keeps the page: the owner stays; the old window (if any) closes.
        let owner = self.pages.browsers.remove(ix).owner.clone();
        let state = Rc::new(Cell::new(Dock::Opening));
        self.pages.browsers.push(BrowserView {
            owner,
            dock: Rc::clone(&state),
            shown: Rc::new(Cell::new(false)),
            placed: Rc::new(Cell::new(None)),
        });
        self.start_brave(state, window, cx);
    }

    /// Starts Brave for the page whose state is `state` and docks its window when it shows.
    fn start_brave(&mut self, state: Rc<Cell<Dock>>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(exe) = dock::brave_exe() else {
            state.set(Dock::NoBrave);
            return;
        };
        let Some(parent) = crate::shell::window_ref(window).map(crate::shell::WindowRef::raw)
        else {
            state.set(Dock::Failed);
            return;
        };
        let mut before: HashSet<isize> = dock::brave_windows();
        before.extend(
            self.pages
                .browsers
                .iter()
                .filter_map(|p| match p.dock.get() {
                    Dock::Docked(w) => Some(w),
                    _ => None,
                }),
        );
        if dock::launch(&exe, "").is_err() {
            state.set(Dock::Failed);
            return;
        }
        cx.spawn(async move |this, cx| {
            let tries = FIND_FOR.as_millis() / FIND_EVERY.as_millis();
            for _ in 0..tries {
                cx.background_executor().timer(FIND_EVERY).await;
                if Rc::strong_count(&state) == 1 {
                    return;
                }
                if let Some(found) = dock::new_brave_window(&before) {
                    let docked = dock::dock(found, parent);
                    state.set(if docked {
                        Dock::Docked(found)
                    } else {
                        Dock::Failed
                    });
                    if !docked {
                        dock::close(found);
                    }
                    let _ = this.update(cx, |_, cx| cx.notify());
                    return;
                }
            }
            state.set(Dock::Failed);
            let _ = this.update(cx, |_, cx| cx.notify());
        })
        .detach();
        cx.notify();
    }

    /// The Brave page for the content area, or `None` when the active tab has none.
    pub(super) fn render_browser_page(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let page = self.pages.browsers.iter().find(|p| self.shows(&p.owner))?;
        let state = page.dock.get();
        let top_bar = div()
            .h(theme::h_bar())
            .flex_none()
            .flex()
            .items_center()
            .gap(theme::s_2())
            .pr(theme::s_8())
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(theme::s_8())
                    .px(theme::s_8())
                    .child(
                        svg()
                            .path(Icon::Globe.path())
                            .size(theme::icon())
                            .text_color(theme::text_muted()),
                    )
                    .child(
                        div()
                            .font_weight(theme::FW_STRONG)
                            .child(t!("browser.title").into_owned()),
                    ),
            )
            .child(super::drag_area("browser-drag", cx).flex_1().h_full())
            .child(crate::explorer::caption_buttons(window));
        let body: AnyElement = match state {
            Dock::Docked(handle) => {
                let shown = Rc::clone(&page.shown);
                let placed = Rc::clone(&page.placed);
                // Hands the paper's place to the docked window, in the window's physical pixels.
                canvas(
                    move |bounds, window, _| {
                        let scale = window.scale_factor();
                        let px = |v: gpui::Pixels| (f32::from(v) * scale).round() as i32;
                        let at = (
                            px(bounds.origin.x),
                            px(bounds.origin.y),
                            px(bounds.size.width),
                            px(bounds.size.height),
                        );
                        if placed.get() != Some(at) || !shown.get() {
                            dock::place(handle, at.0, at.1, at.2, at.3, true);
                            placed.set(Some(at));
                            shown.set(true);
                        }
                    },
                    |_, (), _, _| {},
                )
                .size_full()
                .into_any_element()
            }
            Dock::Opening => message(t!("browser.opening").into_owned(), None, cx),
            Dock::NoBrave => message(t!("browser.no_brave").into_owned(), None, cx),
            Dock::Failed => message(
                t!("browser.failed").into_owned(),
                Some(t!("browser.try_again").into_owned()),
                cx,
            ),
            Dock::Closed => message(
                t!("browser.closed").into_owned(),
                Some(t!("browser.open_again").into_owned()),
                cx,
            ),
        };
        Some(
            div()
                .id("browser-page")
                .flex_1()
                .min_w_0()
                .h_full()
                .flex()
                .flex_col()
                .child(top_bar)
                .children(self.tab_strip_under_bar(window, cx))
                .child(
                    div()
                        .relative()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_h_0()
                        .mr(theme::paper_gap())
                        .mb(theme::paper_gap())
                        .rounded(theme::r_paper())
                        .bg(theme::paper())
                        .shadow(theme::elev_2())
                        .overflow_hidden()
                        .child(body),
                )
                .into_any_element(),
        )
    }
}

/// A line of text in the middle of the page, with a button under it that opens Brave again.
fn message(text: String, button: Option<String>, cx: &mut Context<Workspace>) -> AnyElement {
    div()
        .size_full()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(theme::s_12())
        .text_color(theme::text_muted())
        .child(text)
        .when_some(button, |d, label| {
            d.child(
                div()
                    .id("browser-again")
                    .a11y_button(label.clone())
                    .px(theme::s_12())
                    .py(theme::s_6())
                    .rounded(theme::r_8())
                    .cursor_pointer()
                    .bg(theme::wash())
                    .hover(|s| s.bg(theme::wash_strong()))
                    .text_color(theme::text())
                    .child(label)
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                        this.reopen_brave(window, cx);
                    })),
            )
        })
        .into_any_element()
}

/// The button beside "New tab" that opens a Brave tab (its look; the caller adds the click).
pub(super) fn brave_button(id: &'static str) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .a11y_button(t!("browser.new_tab"))
        .size(theme::h_ctl())
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .rounded(theme::r_8())
        .cursor_pointer()
        .hover(|s| s.bg(theme::wash_strong()))
        .child(
            svg()
                .path(Icon::Globe.path())
                .size(theme::icon())
                .text_color(theme::text_muted()),
        )
}

#[cfg(test)]
impl Workspace {
    /// Brave pages open, for tests (none dock outside Windows).
    pub(crate) fn browser_pages_for_test(&self) -> usize {
        self.pages.browsers.len()
    }
}
