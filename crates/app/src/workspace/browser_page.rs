//! SH: other programs in tabs (Brave, Claude, ChatGPT, Zalo, Notepad++...): the buttons beside "New
//! tab" open a tab whose content area is the program's own window, docked into SH's window
//! (`arke_platform::windows::brave_dock`). SH draws the tab and its title bar; the window over the
//! paper is the program's, so the keys typed there are its own (SH's shortcuts don't apply in it).
//! Closing the tab closes the program ([`BrowserView`]'s drop).
//!
//! - Each frame the page is shown, the paper's place in the window is handed to the docked window;
//!   a page not shown hides it. So does anything SH draws over the paper (a dialog, the sidebar
//!   opened over the content): the docked window sits above SH's own and would hide it.
//! - A restored session's programs start one after the other, the one in front first
//!   ([`Workspace::queue_dock`]), or each when its tab is first opened (a setting).
//! - A tab moved to another of SH's windows takes its program along ([`MovedDock`]).

use std::cell::Cell;
use std::collections::HashSet;
use std::rc::Rc;
use std::time::Duration;

use gpui::{
    AnyElement, App, ClickEvent, Context, FocusHandle, Window, canvas, div, prelude::*, svg,
};
use rust_i18n::t;
use serde::Deserialize as _;

use super::Workspace;
use crate::a11y::A11yExt as _;
use crate::assets::Icon;
use crate::platform::programs::dock;
use crate::settings::SettingsStore;
use crate::theme;

/// How long a program's window is waited for, and how often it is looked for (the WinEvent hook
/// catches it as it shows; looking through every window is the fallback, now and then).
const FIND_FOR: Duration = Duration::from_secs(20);
const FIND_EVERY: Duration = Duration::from_millis(40);
const LOOK_EVERY: u32 = 10;
/// How often the docked windows are looked after while there are any ([`Workspace::watch_docks`]).
const CHECK_EVERY: Duration = Duration::from_millis(400);

pub(super) use dock::{DockApp, docked_at_cursor};

/// The keys of a saved tab [`Workspace::keep_docks`] writes.
const SAVED_APPS: &str = "sh_apps";
const SAVED_RATIO: &str = "sh_ratio2";

/// Where a given-back window goes on the desktop (x, y, width, height in physical pixels).
const GIVEN_BACK_AT: (i32, i32, i32, i32) = (120, 120, 1280, 860);

/// The program's name, as the tab and the page show it.
pub(super) const fn app_name(app: DockApp) -> &'static str {
    match app {
        DockApp::Brave => "Brave",
        DockApp::Claude => "Claude",
        DockApp::ChatGpt => "ChatGPT",
        DockApp::Zalo => "Zalo",
        DockApp::TelegramAir => "Telegram Air",
        DockApp::PowerShell => "PowerShell",
        DockApp::Tasks => "Quản lý công việc",
        DockApp::NotepadPp => "Notepad++",
        DockApp::Claude2 => "Claude 2",
        DockApp::Photos => "Kho Ảnh",
    }
}

/// Whether the program is one without an installer, run from wherever it was unpacked: found
/// there, or picked once.
const fn portable(app: DockApp) -> bool {
    matches!(app, DockApp::Tasks | DockApp::Photos)
}

/// The programs the Apps menu offers (Brave has its own button).
pub(super) const MENU_APPS: [DockApp; 9] = [
    DockApp::Claude,
    DockApp::Claude2,
    DockApp::ChatGpt,
    DockApp::Zalo,
    DockApp::TelegramAir,
    DockApp::Tasks,
    DockApp::Photos,
    DockApp::NotepadPp,
    DockApp::PowerShell,
];

/// The program a saved tab showed, and back.
pub(super) const fn session_page(app: DockApp) -> crate::settings::SessionPage {
    use crate::settings::SessionPage;
    match app {
        DockApp::Brave => SessionPage::Brave,
        DockApp::Claude => SessionPage::Claude,
        DockApp::ChatGpt => SessionPage::Chatgpt,
        DockApp::Zalo => SessionPage::Zalo,
        DockApp::TelegramAir => SessionPage::TelegramAir,
        DockApp::PowerShell => SessionPage::Powershell,
        DockApp::Tasks => SessionPage::Tasks,
        DockApp::NotepadPp => SessionPage::Notepadpp,
        DockApp::Claude2 => SessionPage::Claude2,
        DockApp::Photos => SessionPage::Photos,
    }
}

pub(super) const fn app_of_page(page: crate::settings::SessionPage) -> Option<DockApp> {
    use crate::settings::SessionPage;
    match page {
        SessionPage::Brave => Some(DockApp::Brave),
        SessionPage::Claude => Some(DockApp::Claude),
        SessionPage::Chatgpt => Some(DockApp::ChatGpt),
        SessionPage::Zalo => Some(DockApp::Zalo),
        SessionPage::TelegramAir => Some(DockApp::TelegramAir),
        SessionPage::Powershell => Some(DockApp::PowerShell),
        SessionPage::Tasks => Some(DockApp::Tasks),
        SessionPage::Notepadpp => Some(DockApp::NotepadPp),
        SessionPage::Claude2 => Some(DockApp::Claude2),
        SessionPage::Photos => Some(DockApp::Photos),
        SessionPage::Settings | SessionPage::Recycle => None,
    }
}

/// The icon for the program's tab and button.
pub(super) const fn app_icon(app: DockApp) -> Icon {
    match app {
        DockApp::Brave => Icon::Globe,
        DockApp::Claude
        | DockApp::Claude2
        | DockApp::ChatGpt
        | DockApp::Zalo
        | DockApp::TelegramAir => Icon::Feedback,
        DockApp::PowerShell => Icon::Terminal,
        DockApp::Tasks => Icon::Calendar,
        DockApp::Photos => Icon::Image,
        DockApp::NotepadPp => Icon::PageLine,
    }
}

/// Where the tab's window is.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Dock {
    /// Not started yet: a restored tab, in line behind others or until it is first opened.
    Waiting,
    /// The program was started; its window hasn't shown up yet.
    Opening,
    /// Docked: the window's handle.
    Docked(isize),
    /// The program isn't installed where it installs itself.
    NotInstalled,
    /// Claude isn't running and wasn't found where it installs itself (the Microsoft Store's
    /// copy can't be started from its folder): the user opens it, then tries again.
    NotRunning,
    /// Its window didn't show up, or couldn't be taken in.
    Failed,
    /// The user closed it from inside.
    Closed,
}

/// A tab's program page.
pub(super) struct BrowserView {
    /// Tab that owns the page.
    pub(super) owner: super::pages::Owner,
    /// The program in it.
    pub(super) app: DockApp,
    /// The folder PowerShell starts in.
    dir: Option<std::path::PathBuf>,
    dock: Rc<Cell<Dock>>,
    /// The window's styles from before it was docked, to give it back as it was (Claude).
    styles: Rc<Cell<Option<dock::Styles>>>,
    /// Whether the window was last shown, so a hidden page hides it once, not every frame.
    shown: Rc<Cell<bool>>,
    /// SH: Brave was asked to close (its tab's ✕) and the tab waits for its window to go.
    closing: Rc<Cell<bool>>,
    /// SH: the page is replaced by a new one for the same tab: its program stays.
    keep_app: Cell<bool>,
    /// The keyboard's place while SH's own window has it: SH's shortcuts work (Ctrl+Tab, Ctrl+W),
    /// and none reaches the folder under the page.
    focus: FocusHandle,
}

impl BrowserView {
    fn new(owner: super::pages::Owner, app: DockApp, cx: &App) -> Self {
        Self {
            focus: cx.focus_handle(),
            owner,
            app,
            dir: None,
            dock: Rc::new(Cell::new(Dock::Waiting)),
            closing: Rc::new(Cell::new(false)),
            keep_app: Cell::new(false),
            styles: Rc::new(Cell::new(None)),
            shown: Rc::new(Cell::new(false)),
        }
    }

    /// Lets go of the program's window, hidden, for another tab to take; `None` when it has none.
    /// The page here is left without: closing it closes nothing.
    fn hand_over(&self) -> Option<(isize, dock::Styles)> {
        let Dock::Docked(window) = self.dock.get() else {
            return None;
        };
        let styles = self.styles.get().filter(|_| dock::alive(window))?;
        self.hide();
        self.dock.set(Dock::Closed);
        Some((window, styles))
    }

    fn hide(&self) {
        if let Dock::Docked(window) = self.dock.get()
            && self.shown.replace(false)
        {
            dock::place(window, 0, 0, 1, 1, false);
        }
    }
}

/// A program on its way to another of SH's windows, with the tab it is in: its window stays docked.
pub(super) struct MovedDock {
    /// The pane it is in
    pub(super) pane: usize,
    app: DockApp,
    dir: Option<std::path::PathBuf>,
    /// Its window, if it has one yet, and that window's own styles
    window: Option<(isize, dock::Styles)>,
}

impl Drop for BrowserView {
    /// The tab closed (or the window): the program closes with it, or its window goes back to the
    /// desktop where the page is only being opened again.
    fn drop(&mut self) {
        if let Dock::Docked(window) = self.dock.get()
            // Gone, or given back when the program hid it: nothing left to do.
            && dock::alive(window)
        {
            match (self.app, self.styles.get()) {
                // SH: Brave closes as a window of its own, so a question it asks first
                // ("Close all tabs?") shows in front.
                (DockApp::Brave, Some(styles)) => dock::close_to_desktop(window, styles),
                // SH: the tab's program quits with it (Claude, Notepad++...), asked as its
                // own window so a "Save changes?" shows; only when the page is just being
                // replaced (opened again) is the window given back instead.
                (app, Some(styles)) if !app.own_window() => {
                    if self.keep_app.get() {
                        dock::undock(window, styles, GIVEN_BACK_AT);
                    } else {
                        dock::quit(window, styles, app, false);
                    }
                }
                _ => dock::close(window),
            }
        }
    }
}

impl Workspace {
    /// SH: a Brave tab's ✕: Brave is asked to close its window where it is, in the tab, so a
    /// question it asks first ("Close all tabs?") shows over it; the tab closes once the window
    /// is gone, and stays if the answer was no. `true` when the close waits on Brave.
    pub(super) fn ask_brave_to_close(
        &mut self,
        ix: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(page) = self.pages.browsers.iter().find(|p| {
            p.app == DockApp::Brave
                && self.tab_of(&p.owner) == Some(ix)
                && !self.tabs.get(ix).is_some_and(super::Tab::is_split)
        }) else {
            return false;
        };
        let Dock::Docked(handle) = page.dock.get() else {
            return false;
        };
        if !dock::alive(handle) {
            return false;
        }
        if page.closing.replace(true) {
            // Asked already: the question is on screen.
            return true;
        }
        let closing = Rc::clone(&page.closing);
        let view = page.owner.view;
        dock::ask_close(handle);
        let window_handle = window.window_handle();
        cx.spawn(async move |this, cx| {
            // Up to two minutes for an answer.
            for _ in 0..800 {
                cx.background_executor()
                    .timer(Duration::from_millis(150))
                    .await;
                if Rc::strong_count(&closing) == 1 {
                    return;
                }
                if !dock::alive(handle) {
                    let _ = cx.update_window(window_handle, |_, window, cx| {
                        let _ = this.update(cx, |this, cx| {
                            let tab = this
                                .pages
                                .browsers
                                .iter()
                                .find(|p| p.owner.view == view)
                                .and_then(|p| this.tab_of(&p.owner));
                            if let Some(tab) = tab {
                                this.close_tab(tab, window, cx);
                            }
                        });
                    });
                    return;
                }
            }
            closing.set(false);
        })
        .detach();
        true
    }

    /// How many tabs the window has (closing asks first when there are several).
    pub(crate) fn tab_count(&self) -> usize {
        self.tabs.len()
    }

    /// Whether the active tab shows a program page.
    /// In a split tab the program shows in its own pane instead (SH), beside the others.
    pub(super) fn browser_open(&self) -> bool {
        !self.tabs.get(self.active).is_some_and(super::Tab::is_split)
            && self.pages.browsers.iter().any(|p| self.shows(&p.owner))
    }

    /// The program page over the pane `view`, if one is.
    pub(super) fn dock_over(&self, view: gpui::EntityId) -> Option<&BrowserView> {
        self.pages.browsers.iter().find(|p| p.owner.view == view)
    }

    /// The keyboard's place on the program page (or pane) that is in front, if one is.
    pub(super) fn dock_focus(&self) -> Option<FocusHandle> {
        self.dock_over(self.active_view().entity_id())
            .map(|p| p.focus.clone())
    }

    /// Whether the page's window is on show: its pane is in the active tab, which shows panes
    /// (not a page over the whole area), and nothing SH draws is over it.
    fn dock_visible(&self, owner: &super::pages::Owner) -> bool {
        if self.overlay_open() {
            return false;
        }
        let Some(tab) = self.tabs.get(self.active) else {
            return false;
        };
        if !tab.panes.iter().any(|p| p.view.entity_id() == owner.view) {
            return false;
        }
        if !tab.is_split() {
            return true;
        }
        // Another page over the whole area.
        !(self.home_open()
            || self.settings_open()
            || self.recycle_open()
            || self.whats_new_open()
            || self.welcome_open())
    }

    /// The Brave button: opens a new tab with Brave in it.
    pub(super) fn open_brave_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_dock_tab(DockApp::Brave, window, cx);
    }

    /// SH: a web link handed to SH (SH as the browser): it opens in the Brave tab, as a tab of
    /// that Brave window; with no Brave tab, one opens on it.
    pub(crate) fn open_url_in_brave(
        &mut self,
        url: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let docked = self.pages.browsers.iter().find_map(|p| match p.dock.get() {
            Dock::Docked(w) if p.app == DockApp::Brave && dock::alive(w) => {
                Some((p.owner.clone(), w))
            }
            _ => None,
        });
        if let Some((owner, handle)) = docked
            && let Some(tab) = self.tab_of(&owner)
        {
            let pane = self.tabs[tab]
                .panes
                .iter()
                .position(|p| p.view.entity_id() == owner.view)
                .unwrap_or(0);
            self.activate_pane(tab, pane, window, cx);
            dock::open_url_in(handle, url);
            return;
        }
        dock::open_url_next(url);
        self.open_brave_tab(window, cx);
    }

    /// SH: the photo library's floating box was pressed (`photo_box.rs`): its tab, a new one unless
    /// one holds it.
    pub(crate) fn open_photos(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_dock_tab(DockApp::Photos, window, cx);
    }

    /// Opens `app` in a new tab (the Apps menu, the buttons).
    pub(super) fn open_dock_tab(
        &mut self,
        app: DockApp,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Claude has one window: a tab already holding it comes forward.
        if !app.own_window()
            && let Some(owner) = self
                .pages
                .browsers
                .iter()
                .find(|p| {
                    p.app == app
                        && matches!(
                            p.dock.get(),
                            Dock::Docked(_) | Dock::Opening | Dock::Waiting
                        )
                })
                .map(|p| p.owner.clone())
            && self.go_to_page(Some(&owner), window, cx)
        {
            return;
        }
        let dir = self.active_folder(cx);
        self.open_page_tab(window, cx);
        self.show_dock_in(app, dir, window, cx);
    }

    /// The folder the active tab shows, if it is one on this computer (PowerShell starts there).
    fn active_folder(&self, cx: &App) -> Option<std::path::PathBuf> {
        let path = self
            .active_view()
            .read(cx)
            .display_path()
            .map(std::path::PathBuf::from)?;
        path.is_dir().then_some(path)
    }

    /// The Apps menu's "PowerShell (Admin)": a window of its own, as administrator, in the
    /// active tab's folder (Windows keeps an elevated window from being taken into SH).
    pub(super) fn open_admin_powershell(&mut self, cx: &mut Context<Self>) {
        let dir = self.active_folder(cx);
        cx.background_executor()
            .spawn(async move {
                if let Err(err) = dock::open_admin_powershell(dir.as_deref()) {
                    log::info!("PowerShell as administrator didn't start: {err}");
                }
            })
            .detach();
    }

    /// The programs of a saved tab, opened again over the panes of tab `ix`: the tab's own (`page`),
    /// or one per pane of a split tab ([`Self::keep_docks`]). Each starts when its turn comes
    /// ([`Self::queue_dock`]), or at once takes the window a tab of this window has it in (a saved
    /// workspace opening in place of those tabs).
    pub(super) fn restore_docks(
        &mut self,
        ix: usize,
        saved: &crate::settings::SessionTab,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let apps: Vec<Option<DockApp>> = match saved.other.get(SAVED_APPS) {
            Some(apps) => Vec::<Option<crate::settings::SessionPage>>::deserialize(apps)
                .unwrap_or_default()
                .into_iter()
                .map(|page| page.and_then(app_of_page))
                .collect(),
            None => vec![saved.page.and_then(app_of_page)],
        };
        if let Some(tab) = self.tabs.get_mut(ix)
            && tab.panes.len() > 2
            && let Some(ratio2) = saved
                .other
                .get(SAVED_RATIO)
                .and_then(serde_json::Value::as_f64)
        {
            tab.ratio = saved.ratio.clamp(0.1, 0.8);
            tab.ratio2 = (ratio2 as f32).clamp(0.1, 0.9);
        }
        let docks = apps
            .into_iter()
            .enumerate()
            .filter_map(|(pane, app)| {
                let app = app?;
                let window = (!app.own_window())
                    .then(|| self.pages.browsers.iter().find(|p| p.app == app))
                    .flatten()
                    .and_then(BrowserView::hand_over);
                Some(MovedDock {
                    pane,
                    app,
                    dir: None,
                    window,
                })
            })
            .collect::<Vec<_>>();
        if !docks.is_empty() {
            self.adopt_docks(ix, docks, window, cx);
        }
    }

    /// What a saved tab keeps besides what upstream's does: the program in each pane of a split
    /// tab, and where the second divider of three panes is. Among the keys other versions leave as
    /// they are, so a session goes back and forth between them whole.
    pub(super) fn keep_docks(&self, ix: usize) -> serde_json::Map<String, serde_json::Value> {
        let mut kept = serde_json::Map::new();
        let Some(tab) = self.tabs.get(ix).filter(|t| t.is_split()) else {
            return kept;
        };
        let apps: Vec<Option<crate::settings::SessionPage>> = tab
            .panes
            .iter()
            .map(|p| {
                self.dock_over(p.view.entity_id())
                    .map(|p| session_page(p.app))
            })
            .collect();
        if apps.iter().any(Option::is_some)
            && let Ok(apps) = serde_json::to_value(apps)
        {
            kept.insert(SAVED_APPS.to_owned(), apps);
        }
        if tab.panes.len() > 2 {
            kept.insert(SAVED_RATIO.to_owned(), f64::from(tab.ratio2).into());
        }
        kept
    }

    /// Starts the programs of restored tabs one at a time: the one on show, then the others, each
    /// once the one before has its window (or gave up). All at once they took the whole computer
    /// for a while. With the setting on, only one on show starts: the others wait to be opened.
    fn queue_dock(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.pages.docks_queued {
            return;
        }
        self.pages.docks_queued = true;
        let handle = window.window_handle();
        cx.spawn(async move |this, cx| {
            loop {
                // First too: the session is still being restored, its active tab not set yet.
                cx.background_executor().timer(CHECK_EVERY).await;
                let more = cx
                    .update_window(handle, |_, window, cx| {
                        this.update(cx, |this, cx| this.start_next_dock(window, cx))
                            .unwrap_or(false)
                    })
                    .unwrap_or(false);
                if !more {
                    let _ = this.update(cx, |this, _| this.pages.docks_queued = false);
                    return;
                }
            }
        })
        .detach();
    }

    /// Starts the next program waiting to, unless one is just opening. Whether any still waits.
    fn start_next_dock(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let waits = |p: &BrowserView| p.dock.get() == Dock::Waiting;
        if !self.pages.browsers.iter().any(waits) {
            return false;
        }
        if self
            .pages
            .browsers
            .iter()
            .any(|p| p.dock.get() == Dock::Opening)
        {
            return true;
        }
        let when_opened = SettingsStore::global(cx).read(cx).settings.dock_when_opened;
        let shown = |p: &&BrowserView| {
            self.tabs.get(self.active).is_some_and(|tab| {
                tab.panes
                    .iter()
                    .any(|pane| pane.view.entity_id() == p.owner.view)
            })
        };
        let next = self
            .pages
            .browsers
            .iter()
            .filter(|p| waits(p))
            .find(shown)
            .or_else(|| {
                self.pages
                    .browsers
                    .iter()
                    .find(|p| waits(p) && !when_opened)
            })
            .map(|p| p.owner.view);
        if let Some(view) = next {
            self.start_dock_of(view, window, cx);
        }
        true
    }

    /// Starts the program of the page over the pane `view`.
    fn start_dock_of(&mut self, view: gpui::EntityId, window: &mut Window, cx: &mut Context<Self>) {
        let Some(page) = self.dock_over(view) else {
            return;
        };
        let (app, dir) = (page.app, page.dir.clone());
        let (state, styles) = (Rc::clone(&page.dock), Rc::clone(&page.styles));
        self.start_dock(app, dir, state, styles, window, cx);
    }

    /// The programs in tab `ix`, on their way to another of SH's windows with it. Their pages here
    /// let go of them: closing the tab closes none.
    pub(super) fn hand_over_docks(&self, ix: usize, cx: &App) -> Vec<MovedDock> {
        let Some(tab) = self.tabs.get(ix) else {
            return Vec::new();
        };
        tab.panes
            .iter()
            // The panes that move (`moved_tab`).
            .filter(|p| p.view.read(cx).display_path().is_some())
            .enumerate()
            .filter_map(|(pane, p)| {
                let page = self.dock_over(p.view.entity_id())?;
                Some(MovedDock {
                    pane,
                    app: page.app,
                    dir: page.dir.clone(),
                    window: page.hand_over(),
                })
            })
            .collect()
    }

    /// Takes in the programs of a tab moved here from another of SH's windows, now tab `ix`.
    pub(super) fn adopt_docks(
        &mut self,
        ix: usize,
        docks: Vec<MovedDock>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let parent = crate::shell::window_ref(window).map(crate::shell::WindowRef::raw);
        for moved in docks {
            let Some(view) = self
                .tabs
                .get(ix)
                .and_then(|t| t.panes.get(moved.pane))
                .map(|p| p.view.clone())
            else {
                continue;
            };
            // A page over it already is the one that let go of the program.
            let here = view.entity_id();
            self.pages.browsers.retain(|p| p.owner.view != here);
            let owner = super::pages::Owner::of_own_tab(&view, cx);
            let mut page = BrowserView::new(owner, moved.app, cx);
            page.dir = moved.dir;
            if let (Some((docked, styles)), Some(parent)) = (moved.window, parent)
                && dock::rehome(docked, parent)
            {
                page.styles.set(Some(styles));
                page.dock.set(Dock::Docked(docked));
            }
            self.pages.browsers.push(page);
        }
        self.queue_dock(window, cx);
        self.watch_docks(window, cx);
        cx.notify();
    }

    /// Shows `app` in the active tab; PowerShell starts in `dir`.
    fn show_dock_in(
        &mut self,
        app: DockApp,
        dir: Option<std::path::PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let owner = self.owner_here(true, cx);
        let view = owner.view;
        let mut page = BrowserView::new(owner, app, cx);
        page.dir = dir;
        self.pages.browsers.push(page);
        self.start_dock_of(view, window, cx);
        self.focus_active(window, cx);
    }

    /// The program tab `ix` shows, for the session.
    pub(super) fn tab_dock_app(&self, ix: usize) -> Option<DockApp> {
        self.pages
            .browsers
            .iter()
            .find(|p| self.tab_of(&p.owner) == Some(ix))
            // A program in one pane of a split tab isn't the tab's page: [`Self::keep_docks`].
            .filter(|_| !self.tabs.get(ix).is_some_and(super::Tab::is_split))
            .map(|p| p.app)
    }

    /// Whether something is known to be drawn over the tab's content before it is: the Ctrl+T
    /// palette (the "+" button), a dialog, the Workspaces panel, the layout editor, and while a tab
    /// is dragged, the places it can be dropped on. The docked window, which sits above SH's own,
    /// steps aside while it is, or it would hide it. Anything else over it is found while painting
    /// ([`Self::dock_body`]).
    fn overlay_open(&self) -> bool {
        self.palette.open.is_some()
            || self.dialogs.any_open()
            || self.saved.panel().is_some()
            || self.edit.is_some()
            || self.split_zone_tab().is_some()
    }

    /// Before each frame: pages not shown, or under an overlay ([`Self::overlay_open`]), hide
    /// their window; a window the user closed from inside leaves its page saying so.
    pub(super) fn sync_browsers(&mut self) {
        // SH: a page whose tab or pane closed goes, and its window with it (Brave's closes,
        // Claude's goes back to the desktop).
        if self
            .pages
            .browsers
            .iter()
            .any(|p| self.tab_of(&p.owner).is_none())
        {
            let pages = std::mem::take(&mut self.pages.browsers);
            let (keep, gone): (Vec<_>, Vec<_>) = pages
                .into_iter()
                .partition(|p| self.tab_of(&p.owner).is_some());
            self.pages.browsers = keep;
            drop(gone);
        }
        for page in &self.pages.browsers {
            if let Dock::Docked(w) = page.dock.get()
                && !dock::alive(w)
            {
                page.dock.set(Dock::Closed);
                continue;
            }
            if !self.dock_visible(&page.owner) {
                page.hide();
            }
        }
    }

    /// SH: a [`portable`] program wasn't found: the Windows "Open" dialog picks its program file,
    /// kept in the settings, and the tab opens it.
    fn pick_portable_exe(
        &mut self,
        app: DockApp,
        view: gpui::EntityId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let request = crate::shell::PickRequest {
            title: t!("browser.tasks_pick").into_owned(),
            filter_name: t!("openwith.filter").into_owned(),
            patterns: "*.exe".to_owned(),
            folder: std::env::var_os("USERPROFILE")
                .map(|h| std::path::PathBuf::from(h).join("Downloads")),
            folders: false,
        };
        let shell = std::sync::Arc::clone(&self.services.shell);
        let owner = crate::explorer::Explorer::owner_from(window);
        let (tx, rx) = flume::bounded(1);
        crate::explorer::spawn_thread("pick-file", move || {
            let _ = tx.send(shell.pick_file(&request, owner));
        });
        let handle = window.window_handle();
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(path))) = rx.recv_async().await {
                let _ = cx.update_window(handle, |_, window, cx| {
                    let _ = this.update(cx, |this, cx| {
                        let store = SettingsStore::global(cx);
                        store.update(cx, |store, cx| {
                            store.update(
                                |st| match app {
                                    DockApp::Photos => st.photos_exe = Some(path),
                                    _ => st.tasks_exe = Some(path),
                                },
                                cx,
                            );
                        });
                        this.reopen_dock_of(view, window, cx);
                    });
                });
            }
        })
        .detach();
    }

    /// SH: the page's "show again" button: a window that shows nothing is woken (shown,
    /// resized and redrawn); Claude, ChatGPT and Zalo are also started again, which makes the
    /// running program show its window itself. A page without its window opens it again.
    fn refresh_dock(&mut self, view: gpui::EntityId, window: &mut Window, cx: &mut Context<Self>) {
        let Some(page) = self.dock_over(view) else {
            return;
        };
        let app = page.app;
        match page.dock.get() {
            Dock::Docked(handle) if dock::alive(handle) => {
                page.shown.set(false);
                // Off the UI thread: it waits for the program (see `sys_strip.rs`).
                std::thread::spawn(move || dock::wake(handle));
                if app.single_instance() {
                    cx.background_executor()
                        .spawn(async move {
                            let _ = app.launch(None);
                        })
                        .detach();
                }
                cx.notify();
            }
            Dock::Opening => {}
            Dock::Waiting => self.start_dock_of(view, window, cx),
            _ => self.reopen_dock_of(view, window, cx),
        }
    }

    /// Opens the program of the page over the pane `here` again in its place (after it closed
    /// or didn't show).
    fn reopen_dock_of(
        &mut self,
        here: gpui::EntityId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(ix) = self
            .pages
            .browsers
            .iter()
            .position(|p| p.owner.view == here)
        else {
            return;
        };
        // The same tab keeps the page: the owner stays; the old window (if any) goes.
        let old = self.pages.browsers.remove(ix);
        let (owner, app, dir) = (old.owner.clone(), old.app, old.dir.clone());
        old.keep_app.set(true);
        drop(old);
        let mut page = BrowserView::new(owner, app, cx);
        page.dir = dir;
        self.pages.browsers.push(page);
        self.start_dock_of(here, window, cx);
    }

    /// SH: looks at the docked windows a few times a second while there are any: one that went
    /// (closed, or hidden by its program) changes its tab at once, instead of the tab staying
    /// blank until something else redraws SH. Claude's, ChatGPT's and Zalo's own close button
    /// only hides their window (they go on in the notification area): such a window is docked
    /// again, so the button, often pressed by mistake, leaves the tab as it was.
    fn watch_docks(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        thread_local! {
            static WATCHED: std::cell::RefCell<HashSet<gpui::EntityId>> =
                std::cell::RefCell::new(HashSet::new());
        }
        let me = cx.entity_id();
        if !WATCHED.with_borrow_mut(|w| w.insert(me)) {
            return;
        }
        let handle = window.window_handle();
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(CHECK_EVERY).await;
                let keep = cx
                    .update_window(handle, |_, window, cx| {
                        this.update(cx, |this, cx| this.check_docks(window, cx))
                            .unwrap_or(false)
                    })
                    .unwrap_or(false);
                if !keep {
                    WATCHED.with_borrow_mut(|w| w.remove(&me));
                    return;
                }
            }
        })
        .detach();
    }

    /// One look of [`Self::watch_docks`]; whether to go on looking.
    fn check_docks(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        thread_local! {
            /// When each page last docked its window again, so a program that keeps hiding it
            /// isn't fought: after one try the tab says it closed.
            static AGAIN: std::cell::RefCell<std::collections::HashMap<gpui::EntityId, std::time::Instant>> =
                std::cell::RefCell::new(std::collections::HashMap::new());
        }
        if self.pages.browsers.is_empty() {
            AGAIN.with_borrow_mut(std::collections::HashMap::clear);
            return false;
        }
        // One left behind (its program hung, or moved it) goes back in place.
        dock::settle();
        // Looking for a program that isn't there goes through every window: not each time.
        self.pages.dock_checks = self.pages.dock_checks.wrapping_add(1);
        let look = self.pages.dock_checks.is_multiple_of(5);
        let lost: Vec<(gpui::EntityId, DockApp, bool, bool)> = self
            .pages
            .browsers
            .iter()
            .filter_map(|page| match page.dock.get() {
                Dock::Docked(w) if !dock::alive(w) => {
                    Some((page.owner.view, page.app, dock::exists(w), true))
                }
                // Its window went before a new one showed (signing out and in): the new one
                // is taken once it shows.
                Dock::Closed if look && page.app.single_instance() => {
                    Some((page.owner.view, page.app, false, false))
                }
                _ => None,
            })
            .collect();
        for (view, app, exists, docked) in lost {
            let recent = AGAIN.with_borrow(|a| {
                a.get(&view)
                    .is_some_and(|at| at.elapsed() < Duration::from_secs(3))
            });
            // Hidden by its program (its close button), or closed and replaced by a new window
            // of its own (Claude signing out and in again makes a new one): docked again.
            let again = exists || dock::main_window(app).is_some();
            if app.single_instance() && again && !recent {
                AGAIN.with_borrow_mut(|a| a.insert(view, std::time::Instant::now()));
                self.reopen_dock_of(view, window, cx);
            } else if docked {
                cx.notify();
            }
        }
        true
    }

    /// Finds or starts `app`'s window for the page whose state is `state`, and docks it.
    fn start_dock(
        &mut self,
        app: DockApp,
        dir: Option<std::path::PathBuf>,
        state: Rc<Cell<Dock>>,
        styles: Rc<Cell<Option<dock::Styles>>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        state.set(Dock::Opening);
        cx.notify();
        self.watch_docks(window, cx);
        let Some(parent) = crate::shell::window_ref(window).map(crate::shell::WindowRef::raw)
        else {
            state.set(Dock::Failed);
            return;
        };
        if app == DockApp::Tasks {
            let known = SettingsStore::global(cx)
                .read(cx)
                .settings
                .tasks_exe
                .clone();
            dock::set_tasks_exe(known);
        }
        if app == DockApp::Photos {
            let store = SettingsStore::global(cx);
            dock::set_photos_exe(store.read(cx).settings.photos_exe.clone());
        }
        // The program's window on show is taken as it is, wherever it was installed.
        if !app.own_window()
            && let Some(found) = dock::main_window(app)
        {
            take(found, parent, &state, &styles);
            remember_exe(app, found, cx);
            return;
        }
        // The windows open now, and those other tabs hold: the new one is none of them.
        let mut before: HashSet<isize> = dock::app_windows(app);
        before.extend(
            self.pages
                .browsers
                .iter()
                .filter_map(|p| match p.dock.get() {
                    Dock::Docked(w) => Some(w),
                    _ => None,
                }),
        );
        let watch = dock::watch(app, before);
        cx.spawn(async move |this, cx| {
            // Started off the UI thread: finding it in the Start menu takes a moment.
            let launched = cx
                .background_executor()
                .spawn(async move { app.launch(dir.as_deref()) })
                .await;
            if let Err(err) = launched {
                log::warn!("{} did not start: {err}", app_name(app));
                dock::unwatch(watch, None);
                state.set(if app.own_window() || portable(app) {
                    // The photo library is there, but it or the Brave to show it doesn't start.
                    if app == DockApp::Photos && err.kind() != std::io::ErrorKind::NotFound {
                        Dock::Failed
                    } else {
                        Dock::NotInstalled
                    }
                } else {
                    Dock::NotRunning
                });
                let _ = this.update(cx, |_, cx| cx.notify());
                return;
            }
            let tries = FIND_FOR.as_millis() / FIND_EVERY.as_millis();
            for round in 1..=u32::try_from(tries).unwrap_or(u32::MAX) {
                cx.background_executor().timer(FIND_EVERY).await;
                // The tab was closed while waiting.
                if Rc::strong_count(&state) == 1 {
                    dock::unwatch(watch, None);
                    return;
                }
                let found = if round.is_multiple_of(LOOK_EVERY) {
                    dock::new_window(watch)
                } else {
                    dock::caught(watch)
                };
                if let Some(found) = found {
                    dock::unwatch(watch, Some(found));
                    take(found, parent, &state, &styles);
                    let _ = this.update(cx, |_, cx| {
                        remember_exe(app, found, cx);
                        cx.notify();
                    });
                    return;
                }
            }
            dock::unwatch(watch, None);
            state.set(Dock::Failed);
            let _ = this.update(cx, |_, cx| cx.notify());
        })
        .detach();
    }

    /// The program page for the content area, or `None` when the active tab has none (or is
    /// split: each pane draws its own, [`Self::render_dock_pane`]).
    pub(super) fn render_browser_page(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !self.browser_open() {
            return None;
        }
        let page = self.pages.browsers.iter().find(|p| self.shows(&p.owner))?;
        let name = app_name(page.app);
        let view = page.owner.view;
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
                            .path(app_icon(page.app).path())
                            .size(theme::icon())
                            .text_color(theme::text_muted()),
                    )
                    .child(div().font_weight(theme::FW_STRONG).child(name)),
            )
            .child(self.refresh_button(view, page.app, cx))
            .child(super::drag_area("browser-drag", cx).flex_1().h_full())
            // The strip and the window buttons, unless the tabs' title row has them.
            .children(Self::page_caption(window, cx));
        let body = self.dock_body(page, cx);
        Some(
            div()
                .id("browser-page")
                .key_context("ProgramPage")
                .track_focus(&page.focus)
                .flex_1()
                .min_w_0()
                .h_full()
                .flex()
                .flex_col()
                .child(top_bar)
                .children(self.tab_strip_under_bar(window, cx))
                .child(paper(body).mr(theme::paper_gap()))
                .into_any_element(),
        )
    }

    /// SH: a program in one pane of a split tab: a bar with its name and buttons (a press there
    /// makes the pane the active one), and its window on the pane's paper.
    pub(super) fn render_dock_pane(
        &self,
        tab_ix: usize,
        pane_ix: usize,
        view: gpui::EntityId,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let page = self.dock_over(view)?;
        let name = app_name(page.app);
        let active = self
            .tabs
            .get(tab_ix)
            .is_some_and(|t| t.active_pane == pane_ix);
        let bar = div()
            .id(("dock-pane-bar", pane_ix))
            .h(theme::h_ctl() + theme::s_8())
            .flex_none()
            .flex()
            .items_center()
            .gap(theme::s_4())
            .px(theme::s_8())
            .child(
                svg()
                    .path(app_icon(page.app).path())
                    .size(theme::icon())
                    .text_color(if active {
                        theme::signal()
                    } else {
                        theme::text_muted()
                    }),
            )
            .child(div().font_weight(theme::FW_STRONG).child(name))
            .child(self.refresh_button(view, page.app, cx))
            .child(div().flex_1())
            .child(
                dock_button_look(("dock-pane-close", pane_ix), Icon::Close)
                    .tooltip(super::tooltip(t!("sidebar.close_side").to_string()))
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                        cx.stop_propagation();
                        this.activate_pane(tab_ix, pane_ix, window, cx);
                        this.close_side(tab_ix, window, cx);
                    })),
            )
            .on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(move |this, _, window, cx| {
                    this.activate_pane(tab_ix, pane_ix, window, cx);
                }),
            );
        let body = self.dock_body(page, cx);
        Some(
            div()
                .key_context("ProgramPage")
                .track_focus(&page.focus)
                .size_full()
                .flex()
                .flex_col()
                .child(bar)
                .child(paper(body))
                .into_any_element(),
        )
    }

    /// The "show again" button beside a program's name.
    fn refresh_button(
        &self,
        view: gpui::EntityId,
        app: DockApp,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        dock_button_look(("dock-refresh", view.as_u64()), Icon::Refresh)
            .tooltip(super::tooltip(
                t!("browser.refresh", app = app_name(app)).to_string(),
            ))
            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                cx.stop_propagation();
                this.refresh_dock(view, window, cx);
            }))
    }

    /// What a program page's paper holds: the docked window's place, or a line saying where
    /// the window is.
    fn dock_body(&self, page: &BrowserView, cx: &mut Context<Self>) -> AnyElement {
        let name = app_name(page.app);
        let view = page.owner.view;
        match page.dock.get() {
            Dock::Docked(handle) if self.dock_visible(&page.owner) => {
                let shown = Rc::clone(&page.shown);
                // Hands the paper's place to the docked window, in the window's physical pixels,
                // on every frame: it may have been moved (its own maximize button, a drag of its
                // title area), and the platform side leaves one already there alone.
                // The program steps aside for whatever is drawn over it, once everything has its
                // place in the frame.
                canvas(
                    |bounds, window, _| window.insert_hitbox(bounds, gpui::HitboxBehavior::Normal),
                    move |bounds, hitbox, window, _| {
                        if window.is_covered(&hitbox) {
                            if shown.replace(false) {
                                dock::place(handle, 0, 0, 1, 1, false);
                            }
                            return;
                        }
                        let scale = window.scale_factor();
                        let px = |v: gpui::Pixels| (f32::from(v) * scale).round() as i32;
                        let at = (
                            px(bounds.origin.x),
                            px(bounds.origin.y),
                            px(bounds.size.width),
                            px(bounds.size.height),
                        );
                        dock::place(handle, at.0, at.1, at.2, at.3, true);
                        shown.set(true);
                    },
                )
                .size_full()
                .into_any_element()
            }
            // Under an overlay: the paper stays empty until it closes.
            Dock::Docked(_) => div().size_full().into_any_element(),
            Dock::Waiting | Dock::Opening => message(
                t!("browser.opening", app = name).into_owned(),
                None,
                view,
                cx,
            ),
            Dock::NotInstalled if portable(page.app) => message(
                if page.app == DockApp::Photos {
                    t!("browser.photos_missing").into_owned()
                } else {
                    t!("browser.tasks_missing").into_owned()
                },
                Some(t!("browser.tasks_pick").into_owned()),
                view,
                cx,
            ),
            Dock::NotInstalled => message(
                t!("browser.no_brave", app = name).into_owned(),
                None,
                view,
                cx,
            ),
            Dock::NotRunning => message(
                t!("browser.start_first", app = name).into_owned(),
                Some(t!("browser.try_again").into_owned()),
                view,
                cx,
            ),
            Dock::Failed => message(
                t!("browser.failed", app = name).into_owned(),
                Some(t!("browser.try_again").into_owned()),
                view,
                cx,
            ),
            Dock::Closed => message(
                t!("browser.closed", app = name).into_owned(),
                Some(t!("browser.open_again", app = name).into_owned()),
                view,
                cx,
            ),
        }
    }
}

/// The paper a program's window sits on.
fn paper(body: AnyElement) -> gpui::Div {
    div()
        .relative()
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .mb(theme::paper_gap())
        .rounded(theme::r_paper())
        .bg(theme::paper())
        .shadow(theme::elev_2())
        .overflow_hidden()
        .child(body)
}

/// A small icon button of a program's bar (its look; the caller adds the click).
fn dock_button_look(id: impl Into<gpui::ElementId>, icon: Icon) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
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
                .path(icon.path())
                .size(theme::icon())
                .text_color(theme::text_muted()),
        )
}

/// SH: where a [`portable`] program runs from, kept for next time.
fn remember_exe(app: DockApp, found: isize, cx: &mut App) {
    if app == DockApp::Photos {
        // Its window is a Brave's; the launch knows.
        let exe = dock::photos_exe();
        let store = SettingsStore::global(cx);
        if exe.is_some() && store.read(cx).settings.photos_exe != exe {
            store.update(cx, |store, cx| {
                store.update(|st| st.photos_exe = exe, cx);
            });
        }
        return;
    }
    if app != DockApp::Tasks {
        return;
    }
    let Some(exe) = dock::window_exe(found) else {
        return;
    };
    let store = SettingsStore::global(cx);
    if store.read(cx).settings.tasks_exe.as_ref() != Some(&exe) {
        store.update(cx, |store, cx| {
            store.update(|st| st.tasks_exe = Some(exe), cx);
        });
    }
}

/// Docks `found` into `parent` and records the outcome in the page's state.
fn take(found: isize, parent: isize, state: &Cell<Dock>, styles: &Cell<Option<dock::Styles>>) {
    match dock::dock(found, parent) {
        Some(before) => {
            styles.set(Some(before));
            state.set(Dock::Docked(found));
        }
        None => state.set(Dock::Failed),
    }
}

/// A line of text in the middle of the page, with a button under it that opens the program again.
fn message(
    text: String,
    button: Option<String>,
    view: gpui::EntityId,
    cx: &mut Context<Workspace>,
) -> AnyElement {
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
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                        let missing = this
                            .dock_over(view)
                            .filter(|p| portable(p.app) && p.dock.get() == Dock::NotInstalled)
                            .map(|p| p.app);
                        if let Some(app) = missing {
                            this.pick_portable_exe(app, view, window, cx);
                        } else {
                            this.reopen_dock_of(view, window, cx);
                        }
                    })),
            )
        })
        .into_any_element()
}

/// A button beside "New tab" (its look; the caller adds the click): Brave's opens Brave in a
/// tab; the Apps button opens a menu of the other programs ([`MENU_APPS`]).
pub(super) fn dock_button(id: &'static str, app: Option<DockApp>) -> gpui::Stateful<gpui::Div> {
    let (tip, icon) = match app {
        Some(app) => (t!("browser.new_tab", app = app_name(app)), app_icon(app)),
        None => (t!("browser.apps"), Icon::Feedback),
    };
    strip_button(id, tip, icon)
}

/// The button after those: Windows' own File Explorer ([`Workspace::open_file_explorer`]).
pub(super) fn explorer_button(id: &'static str) -> gpui::Stateful<gpui::Div> {
    strip_button(id, t!("pc.explorer"), Icon::Folder)
        .tooltip(super::tooltip(t!("pc.explorer").to_string()))
}

fn strip_button(
    id: &'static str,
    tip: std::borrow::Cow<'static, str>,
    icon: Icon,
) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .a11y_button(tip)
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
                .path(icon.path())
                .size(theme::icon())
                .text_color(theme::text_muted()),
        )
}

impl Workspace {
    /// Windows' File Explorer in a window of its own: at the folder in front, or at This PC while
    /// a page or a program is.
    pub(super) fn open_file_explorer(&self, cx: &Context<Self>) {
        let folder = self
            .sidebar_here(cx)
            .filter(|path| self.dock_focus().is_none() && !arke_core::site::off_disk(path));
        match folder {
            Some(path) => {
                self.active_view()
                    .read(cx)
                    .ask_shell("reveal", move |shell| {
                        shell
                            .reveal_in_explorer(&path, false)
                            .map_err(|e| t!("error.reveal_failed", error = e).into_owned())
                    });
            }
            None => {
                crate::sys_strip::open_pc_tool(crate::platform::programs::desktop::PcTool::Explorer)
            }
        }
    }

    /// The Apps button: a menu of the programs that open in a tab, at the pointer.
    pub(super) fn open_apps_menu(&mut self, at: gpui::Point<gpui::Pixels>, cx: &mut Context<Self>) {
        let items = MENU_APPS
            .iter()
            .map(|&app| {
                (
                    gpui::SharedString::from(app_name(app)),
                    super::sidebar::SidebarAction::OpenApp(app),
                )
            })
            .chain([(
                gpui::SharedString::from(rust_i18n::t!("browser.powershell_admin").into_owned()),
                super::sidebar::SidebarAction::OpenAdminPowerShell,
            )])
            .collect();
        self.open_sidebar_menu(at, items, cx);
    }
}
