//! SH: the system strip at the end of the title bar, beside the window buttons: a button per
//! program window on the desktop (as the taskbar's), Windows' quick settings (network, sound),
//! a button that hides or shows the Windows taskbar, and the clock, which opens the calendar and
//! notifications. With the taskbar hidden, a maximized SH is a workspace that fills the screen.
//!
//! One strip for the app ([`strip`]), drawn in each window's title bar; it reads the desktop's
//! windows and the time once a second, off the UI thread, and redraws only when they changed.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use gpui::{
    App, AppContext as _, Context, Entity, Global, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, RenderImage, StatefulInteractiveElement as _, Styled as _, Window,
    div, img, prelude::FluentBuilder as _, svg,
};
use rust_i18n::t;

use crate::assets::Icon;
use crate::settings::SettingsStore;
use crate::theme;

/// The desktop's side of the strip.
#[cfg(windows)]
mod sys {
    pub(super) use arke_platform::windows::taskbar::{
        RunningWindow, TrayClick, TrayIcon, activate, autohide, click_tray, clock_text,
        close_window, hide_taskbar, launch, open_calendar, open_panel, popup_menu, running_windows,
        show_taskbar, taskbar_hidden, tray_icons,
    };

    pub(super) fn shortcut_target(path: &std::path::Path) -> Option<std::path::PathBuf> {
        arke_platform::windows::app_id::shortcut_target(path)
    }

    pub(super) fn elevated() -> bool {
        static ELEVATED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        *ELEVATED.get_or_init(arke_platform::windows::elevation::is_elevated)
    }

    pub(super) fn tray_pixels(icon: isize) -> Option<arke_core::thumbs::Thumbnail> {
        arke_platform::windows::icons::hicon_pixels(icon)
    }

    pub(super) fn icon(exe: &std::path::Path, px: u32) -> Option<arke_core::thumbs::Thumbnail> {
        arke_platform::windows::icons::file_icon(exe, px)
    }
}

/// Elsewhere there is no taskbar: the strip shows the time only.
#[cfg(not(windows))]
mod sys {
    #[derive(Clone, Debug, PartialEq, Eq)]
    pub(crate) struct RunningWindow {
        pub(crate) hwnd: isize,
        pub(crate) title: String,
        pub(crate) exe: Option<std::path::PathBuf>,
    }
    pub(super) fn running_windows() -> Vec<RunningWindow> {
        Vec::new()
    }
    pub(super) fn activate(_: isize) {}
    pub(super) fn clock_text() -> (String, String) {
        (String::new(), String::new())
    }
    pub(super) fn open_panel(_: bool) {}
    pub(super) fn taskbar_hidden() -> bool {
        false
    }
    pub(super) fn autohide() -> bool {
        false
    }
    pub(super) fn hide_taskbar() {}
    pub(super) fn show_taskbar(_: bool) {}
    pub(super) fn icon(_: &std::path::Path, _: u32) -> Option<arke_core::thumbs::Thumbnail> {
        None
    }
    #[derive(Clone, Debug, PartialEq, Eq)]
    pub(crate) struct TrayIcon {
        pub(crate) toolbar: isize,
        pub(crate) command: i32,
        pub(crate) icon: isize,
        pub(crate) tip: String,
        pub(crate) system: bool,
    }
    #[derive(Clone, Copy)]
    pub(crate) enum TrayClick {
        Left,
        Right,
        Double,
    }
    pub(super) fn tray_icons() -> Vec<TrayIcon> {
        Vec::new()
    }
    pub(super) fn click_tray(_: isize, _: i32, _: TrayClick) {}
    pub(super) fn launch(_: &std::path::Path) {}
    pub(super) fn close_window(_: isize) {}
    pub(super) fn popup_menu(_: &[Option<String>]) -> Option<usize> {
        None
    }
    pub(super) fn shortcut_target(_: &std::path::Path) -> Option<std::path::PathBuf> {
        None
    }
    pub(super) fn elevated() -> bool {
        false
    }
    pub(super) fn open_calendar() {}
    pub(super) fn tray_pixels(_: isize) -> Option<arke_core::thumbs::Thumbnail> {
        None
    }
}

/// How often the strip looks at the desktop again.
const EVERY: Duration = Duration::from_secs(1);
/// The most program buttons drawn; the title bar keeps the rest of its room.
const MAX_BUTTONS: usize = 10;
/// The program icons' size, in physical pixels.
const ICON_PX: u32 = 32;

/// What the strip shows, as of its last look.
/// A program pinned to the title bar, and its windows open now.
#[derive(Clone, PartialEq, Eq)]
struct Pin {
    /// What was pinned (a shortcut, a program, any file).
    path: PathBuf,
    /// The program it starts (a shortcut's target), whose windows are its.
    program: PathBuf,
    windows: Vec<isize>,
}

#[derive(Clone, Default, PartialEq, Eq)]
struct Snapshot {
    pins: Vec<Pin>,
    /// The other programs' windows.
    windows: Vec<sys::RunningWindow>,
    /// The notification area's icons (Windows 10).
    tray: Vec<sys::TrayIcon>,
    time: String,
    date: String,
    taskbar_hidden: bool,
}

/// The strip's state: the last look and the programs' icons.
pub(crate) struct SysStrip {
    now: Snapshot,
    /// Each program's icon, once read (`None`: it has none, or it is being read).
    icons: HashMap<PathBuf, Option<Arc<RenderImage>>>,
    /// The notification area's icons, by handle.
    tray_icons: HashMap<isize, Option<Arc<RenderImage>>>,
}

struct StripGlobal(Entity<SysStrip>);

impl Global for StripGlobal {}

/// The app's strip, made (and its looks started) on first use.
pub(crate) fn strip(cx: &mut App) -> Option<Entity<SysStrip>> {
    let on = SettingsStore::try_global(cx).is_none_or(|s| s.read(cx).settings.title_system);
    if !on {
        return None;
    }
    if let Some(g) = cx.try_global::<StripGlobal>() {
        return Some(g.0.clone());
    }
    let entity = cx.new(|cx| {
        cx.spawn(
            async move |this: gpui::WeakEntity<SysStrip>, cx: &mut gpui::AsyncApp| {
                loop {
                    let Ok(pins) = this.update(cx, |_, cx| pinned(cx)) else {
                        return;
                    };
                    let now = cx
                        .background_executor()
                        .spawn(async move { look(pins) })
                        .await;
                    let Ok(()) = this.update(cx, |strip, cx| strip.take(now, cx)) else {
                        return;
                    };
                    cx.background_executor().timer(EVERY).await;
                }
            },
        )
        .detach();
        SysStrip {
            now: Snapshot::default(),
            icons: HashMap::new(),
            tray_icons: HashMap::new(),
        }
    });
    cx.set_global(StripGlobal(entity.clone()));
    Some(entity)
}

/// Shows the taskbar again when SH quits, if SH hid it.
pub(crate) fn give_back_taskbar(cx: &App) {
    let Some(store) = SettingsStore::try_global(cx) else {
        return;
    };
    let settings = &store.read(cx).settings;
    if settings.taskbar_hidden {
        sys::show_taskbar(settings.taskbar_autohide_before);
    }
}

fn look(pinned: Vec<PathBuf>) -> Snapshot {
    let (time, date) = sys::clock_text();
    let mut windows = sys::running_windows();
    let same = |a: &std::path::Path, b: &std::path::Path| {
        a.as_os_str().eq_ignore_ascii_case(b.as_os_str())
    };
    let pins = pinned
        .into_iter()
        .map(|path| {
            let program = program_of(&path);
            let (mine, others): (Vec<_>, Vec<_>) = std::mem::take(&mut windows)
                .into_iter()
                .partition(|w| w.exe.as_deref().is_some_and(|exe| same(exe, &program)));
            windows = others;
            Pin {
                path,
                program,
                windows: mine.into_iter().map(|w| w.hwnd).collect(),
            }
        })
        .collect();
    Snapshot {
        pins,
        windows,
        tray: sys::tray_icons(),
        time,
        date,
        taskbar_hidden: sys::taskbar_hidden(),
    }
}

/// The program a pinned file starts: a shortcut's target (read once), else the file itself.
fn program_of(path: &std::path::Path) -> PathBuf {
    static TARGETS: std::sync::LazyLock<std::sync::Mutex<HashMap<PathBuf, PathBuf>>> =
        std::sync::LazyLock::new(Default::default);
    let is_link = path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("lnk"));
    if !is_link {
        return path.to_path_buf();
    }
    if let Some(known) = TARGETS.lock().ok().and_then(|t| t.get(path).cloned()) {
        return known;
    }
    let target = sys::shortcut_target(path).unwrap_or_else(|| path.to_path_buf());
    if let Ok(mut t) = TARGETS.lock() {
        t.insert(path.to_path_buf(), target.clone());
    }
    target
}

/// The file a pin's icon is read from: the program when it is one, else what was pinned.
fn icon_source(pin: &Pin) -> PathBuf {
    let exe = pin
        .program
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("exe"));
    if exe {
        pin.program.clone()
    } else {
        pin.path.clone()
    }
}

/// The files pinned to the title bar.
fn pinned(cx: &App) -> Vec<PathBuf> {
    SettingsStore::try_global(cx)
        .map(|s| s.read(cx).settings.title_pins.clone())
        .unwrap_or_default()
}

/// Changes the pinned files.
fn edit_pins(cx: &mut App, edit: impl FnOnce(&mut Vec<PathBuf>) + 'static) {
    if let Some(store) = SettingsStore::try_global(cx) {
        store.update(cx, |store, cx| {
            store.update(|st| edit(&mut st.title_pins), cx)
        });
    }
}

impl SysStrip {
    fn take(&mut self, now: Snapshot, cx: &mut Context<Self>) {
        self.sync_taskbar(now.taskbar_hidden, cx);
        if now == self.now {
            return;
        }
        // Icons of programs not seen before are read off the UI thread.
        let pin_icons = now.pins.iter().map(|p| icon_source(p));
        for exe in now
            .windows
            .iter()
            .filter_map(|w| w.exe.clone())
            .chain(pin_icons)
        {
            if self.icons.contains_key(&exe) {
                continue;
            }
            self.icons.insert(exe.clone(), None);
            cx.spawn(
                async move |this: gpui::WeakEntity<Self>, cx: &mut gpui::AsyncApp| {
                    let path = exe.clone();
                    let image = cx
                        .background_executor()
                        .spawn(async move {
                            sys::icon(&path, ICON_PX).and_then(crate::media::to_render_image)
                        })
                        .await;
                    let _ = this.update(cx, |strip, cx| {
                        strip.icons.insert(exe, image);
                        cx.notify();
                    });
                },
            )
            .detach();
        }
        // Notification area icons: read once per handle (a program changing its icon gives a
        // new one); handles gone are forgotten.
        self.tray_icons
            .retain(|handle, _| now.tray.iter().any(|t| t.icon == *handle));
        for icon in now.tray.iter().map(|t| t.icon) {
            if self.tray_icons.contains_key(&icon) {
                continue;
            }
            let image = sys::tray_pixels(icon).and_then(crate::media::to_render_image);
            self.tray_icons.insert(icon, image);
        }
        self.now = now;
        cx.notify();
    }

    /// The taskbar is hidden while SH has a window and the user hid it from SH, and shown
    /// otherwise: hidden again at start (and after Explorer restarts), given back when SH's last
    /// window closes (SH may keep running in the background).
    fn sync_taskbar(&mut self, hidden: bool, cx: &mut Context<Self>) {
        let Some(store) = SettingsStore::try_global(cx) else {
            return;
        };
        let settings = &store.read(cx).settings;
        let want = settings.taskbar_hidden && !cx.windows().is_empty();
        if want && !hidden {
            sys::hide_taskbar();
        } else if !want && hidden && settings.taskbar_hidden {
            sys::show_taskbar(settings.taskbar_autohide_before);
        }
    }

    /// Pins dropped files (shortcuts, programs) at the end of the pins.
    fn pin(&mut self, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        edit_pins(cx, move |pins| {
            for path in paths {
                if !pins.contains(&path) {
                    pins.push(path);
                }
            }
        });
        cx.notify();
    }

    /// A pin's click: its window comes forward (or minimizes, when in front already); with
    /// none open, the program starts.
    fn open_pin(pin: &Pin) {
        match pin.windows.first() {
            Some(&window) => sys::activate(window),
            None => sys::launch(&pin.path),
        }
    }

    /// A pin's right click: Windows' menu with what its taskbar button offers.
    fn pin_menu(&mut self, ix: usize, cx: &mut Context<Self>) {
        let Some(pin) = self.now.pins.get(ix).cloned() else {
            return;
        };
        let open = !pin.windows.is_empty();
        let mut items = vec![Some(name_of(&pin.path)), None];
        items.push(Some(t!("sys.unpin").into_owned()));
        if open {
            items.push(Some(t!("sys.close_windows").into_owned()));
        }
        match sys::popup_menu(&items) {
            Some(0) => sys::launch(&pin.path),
            Some(2) => {
                let path = pin.path.clone();
                edit_pins(cx, move |pins| pins.retain(|p| *p != path));
                self.now.pins.retain(|p| p.path != pin.path);
                cx.notify();
            }
            Some(3) => pin.windows.iter().for_each(|&w| sys::close_window(w)),
            _ => {}
        }
    }

    /// A program window's right click: pin the program, close the window.
    fn window_menu(&mut self, window: &sys::RunningWindow, cx: &mut Context<Self>) {
        let items = [
            Some(t!("sys.pin").into_owned()),
            None,
            Some(t!("sys.close_window").into_owned()),
        ];
        match sys::popup_menu(&items) {
            Some(0) => {
                if let Some(exe) = window.exe.clone() {
                    self.pin(vec![exe], cx);
                }
            }
            Some(2) => sys::close_window(window.hwnd),
            _ => {}
        }
    }

    /// The taskbar button: hides the Windows taskbar, or shows it as it was.
    fn toggle_taskbar(&mut self, cx: &mut Context<Self>) {
        let hide = !self.now.taskbar_hidden;
        let before = if hide { sys::autohide() } else { false };
        if hide {
            sys::hide_taskbar();
        }
        if let Some(store) = SettingsStore::try_global(cx) {
            store.update(cx, |store, cx| {
                store.update(
                    |st| {
                        if hide {
                            st.taskbar_autohide_before = before;
                        } else {
                            sys::show_taskbar(st.taskbar_autohide_before);
                        }
                        st.taskbar_hidden = hide;
                    },
                    cx,
                );
            });
        } else if !hide {
            sys::show_taskbar(false);
        }
        self.now.taskbar_hidden = hide;
        cx.notify();
    }
}

/// What a pin is called: its file's name without `.lnk` or `.exe`.
fn name_of(path: &std::path::Path) -> String {
    path.file_stem()
        .or_else(|| path.file_name())
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// A small square button of the strip.
fn square(id: impl Into<gpui::ElementId>) -> gpui::Stateful<gpui::Div> {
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
}

fn glyph(icon: Icon) -> gpui::Svg {
    svg()
        .path(icon.path())
        .size(theme::icon())
        .text_color(theme::text_muted())
}

impl Render for SysStrip {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let now = &self.now;
        // Pinned programs: a dot under the ones open.
        let pins: Vec<gpui::AnyElement> = now
            .pins
            .iter()
            .enumerate()
            .map(|(ix, pin)| {
                let icon = self.icons.get(&icon_source(pin)).cloned().flatten();
                let open = !pin.windows.is_empty();
                let clicked = pin.clone();
                square(("sys-pin", ix))
                    .relative()
                    .child(match icon {
                        Some(image) => img(image).size(theme::icon()).into_any_element(),
                        None => glyph(Icon::FtApp).into_any_element(),
                    })
                    .when(open, |d| {
                        d.child(
                            div()
                                .absolute()
                                .bottom(gpui::px(2.))
                                .w(theme::s_8())
                                .h(gpui::px(3.))
                                .rounded(theme::r_4())
                                .bg(theme::signal()),
                        )
                    })
                    .tooltip(crate::workspace::tooltip(name_of(&pin.path)))
                    .on_click(move |_, _, cx| {
                        cx.stop_propagation();
                        Self::open_pin(&clicked);
                    })
                    .on_mouse_down(
                        gpui::MouseButton::Right,
                        cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.pin_menu(ix, cx);
                        }),
                    )
                    .into_any_element()
            })
            .collect();
        let buttons = now.windows.iter().take(MAX_BUTTONS).map(|w| {
            let hwnd = w.hwnd;
            let menu_of = w.clone();
            let icon = w
                .exe
                .as_ref()
                .and_then(|exe| self.icons.get(exe).cloned().flatten());
            square(("sys-app", hwnd.unsigned_abs()))
                .child(match icon {
                    Some(image) => img(image).size(theme::icon()).into_any_element(),
                    None => glyph(Icon::Window).into_any_element(),
                })
                .tooltip(crate::workspace::tooltip(w.title.clone()))
                .on_click(move |_, _, cx| {
                    cx.stop_propagation();
                    sys::activate(hwnd);
                })
                .on_mouse_down(
                    gpui::MouseButton::Right,
                    cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.window_menu(&menu_of, cx);
                    }),
                )
        });
        // The notification area: a small button per icon; a click, double click or right click
        // on it is the same on the icon in the taskbar.
        let tray: Vec<gpui::AnyElement> = now
            .tray
            .iter()
            .enumerate()
            .filter_map(|(ix, t)| {
                let image = self.tray_icons.get(&t.icon).cloned().flatten()?;
                let (toolbar, command) = (t.toolbar, t.command);
                let button = div()
                    .id(("sys-tray", ix))
                    .w(theme::s_24())
                    .h(theme::h_ctl())
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_center()
                    .rounded(theme::r_4())
                    .cursor_pointer()
                    .hover(|s| s.bg(theme::wash_strong()))
                    .child(img(image).size(theme::s_16()))
                    .on_click(move |e, _, cx| {
                        cx.stop_propagation();
                        let click = if e.click_count() >= 2 {
                            sys::TrayClick::Double
                        } else {
                            sys::TrayClick::Left
                        };
                        sys::click_tray(toolbar, command, click);
                    })
                    .on_mouse_down(gpui::MouseButton::Right, move |_, _, cx| {
                        cx.stop_propagation();
                        sys::click_tray(toolbar, command, sys::TrayClick::Right);
                    });
                Some(if t.tip.is_empty() {
                    button.into_any_element()
                } else {
                    button
                        .tooltip(crate::workspace::tooltip(t.tip.clone()))
                        .into_any_element()
                })
            })
            .collect();
        let hidden = now.taskbar_hidden;
        let taskbar_tip = if hidden {
            t!("sys.show_taskbar")
        } else {
            t!("sys.hide_taskbar")
        };
        let has_pins = !now.pins.is_empty();
        div()
            .id("sys-strip")
            .flex()
            .flex_none()
            .min_w(theme::s_32())
            .overflow_hidden()
            .items_center()
            .gap(theme::s_2())
            .rounded(theme::r_8())
            // Files dropped here (shortcuts, programs, from the desktop or SH) are pinned.
            .drag_over::<gpui::ExternalPaths>(|s, _, _, _| s.bg(theme::signal_wash()))
            .drag_over::<crate::explorer::DraggedFiles>(|s, _, _, _| s.bg(theme::signal_wash()))
            .on_drop(cx.listener(|this, paths: &gpui::ExternalPaths, _, cx| {
                this.pin(paths.paths().to_vec(), cx);
            }))
            .on_drop(cx.listener(|this, files: &crate::explorer::DraggedFiles, _, cx| {
                let paths = files.paths(cx);
                this.pin(paths, cx);
            }))
            // SH running as administrator: Windows refuses its drags to the desktop and to other
            // programs (and theirs into it); the chip says so.
            .when(sys::elevated(), |d| {
                d.child(
                    div()
                        .id("sys-admin")
                        .px(theme::s_6())
                        .h(theme::s_20())
                        .flex()
                        .flex_none()
                        .items_center()
                        .rounded(theme::r_4())
                        .bg(theme::danger())
                        .text_color(gpui::white())
                        .text_size(theme::fs_12())
                        .child("Admin")
                        .tooltip(crate::workspace::tooltip(t!("sys.elevated").to_string())),
                )
            })
            .children(pins)
            .when(has_pins, |d| {
                d.child(
                    div()
                        .w(px1())
                        .h(theme::s_16())
                        .mx(theme::s_4())
                        .bg(theme::line_strong()),
                )
            })
            .children(buttons)
            .when(!now.windows.is_empty(), |d| {
                d.child(
                    div()
                        .w(px1())
                        .h(theme::s_16())
                        .mx(theme::s_4())
                        .bg(theme::line_strong()),
                )
            })
            .children(tray)
            // Windows 11 has no readable notification area: its quick settings panel instead.
            .when(now.tray.is_empty(), |d| {
                d.child(
                    square("sys-quick")
                        .child(glyph(Icon::Volume))
                        .tooltip(crate::workspace::tooltip(
                            t!("sys.quick_settings").to_string(),
                        ))
                        .on_click(|_, _, cx| {
                            cx.stop_propagation();
                            sys::open_panel(true);
                        }),
                )
            })
            .child(
                square("sys-taskbar")
                    .child(glyph(if hidden {
                        Icon::FullscreenExit
                    } else {
                        Icon::Fullscreen
                    }))
                    .tooltip(crate::workspace::tooltip(taskbar_tip.to_string()))
                    .on_click(cx.listener(|this, _, _, cx| {
                        cx.stop_propagation();
                        this.toggle_taskbar(cx);
                    })),
            )
            .when(!now.time.is_empty(), |d| {
                d.child(
                    div()
                        .id("sys-clock")
                        .h(theme::h_ctl())
                        .px(theme::s_6())
                        .flex()
                        .flex_col()
                        .flex_none()
                        .items_end()
                        .justify_center()
                        .rounded(theme::r_8())
                        .cursor_pointer()
                        .hover(|s| s.bg(theme::wash_strong()))
                        .text_size(theme::fs_12())
                        .line_height(gpui::relative(1.15))
                        .child(now.time.clone())
                        .child(
                            div()
                                .text_color(theme::text_muted())
                                .child(now.date.clone()),
                        )
                        .tooltip(crate::workspace::tooltip(t!("sys.calendar").to_string()))
                        .on_click(|_, _, cx| {
                            cx.stop_propagation();
                            sys::open_calendar();
                        }),
                )
            })
    }
}

fn px1() -> gpui::Pixels {
    gpui::px(1.)
}
