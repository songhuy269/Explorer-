//! SH: the system strip at the end of the title bar, beside the window buttons: a button per
//! program window on the desktop (as the taskbar's), the notification area's icons (Windows 10)
//! or Windows' quick settings (Windows 11), a button that hides or shows the Windows taskbar, and
//! the clock, which opens the calendar. With the taskbar hidden, a maximized SH is a workspace
//! that fills the screen.
//!
//! One strip for the app ([`strip`]), drawn in each window's title bar; it reads the desktop's
//! windows and the time once a second, off the UI thread, and redraws only when they changed.
//!
//! Every call to Windows that talks to another program (bringing a window forward, a click on a
//! notification icon, the taskbar's state) runs on a thread of its own ([`off_ui`]): such a call
//! waits for the other program and meanwhile lets Windows hand SH's own window messages in,
//! which re-entered GPUI in the middle of the click and crashed SH (`RefCell already borrowed`).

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
        hide_taskbar, open_calendar, open_panel, running_windows, show_taskbar, taskbar_hidden,
        tray_icons,
    };

    pub(super) fn tray_pixels(icon: isize) -> Option<arke_core::thumbs::Thumbnail> {
        arke_platform::windows::icons::hicon_pixels(icon)
    }

    pub(super) fn elevated() -> bool {
        static ELEVATED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        *ELEVATED.get_or_init(arke_platform::windows::elevation::is_elevated)
    }

    pub(super) fn icon(exe: &std::path::Path, px: u32) -> Option<arke_core::thumbs::Thumbnail> {
        arke_platform::windows::icons::file_icon(exe, px)
    }
}

/// Elsewhere there is no taskbar: the strip shows nothing of it.
#[cfg(not(windows))]
mod sys {
    #[derive(Clone, Debug, PartialEq, Eq)]
    pub(crate) struct RunningWindow {
        pub(crate) hwnd: isize,
        pub(crate) title: String,
        pub(crate) exe: Option<std::path::PathBuf>,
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
    pub(super) fn running_windows() -> Vec<RunningWindow> {
        Vec::new()
    }
    pub(super) fn tray_icons() -> Vec<TrayIcon> {
        Vec::new()
    }
    pub(super) fn activate(_: isize) {}
    pub(super) fn click_tray(_: isize, _: i32, _: TrayClick) {}
    pub(super) fn clock_text() -> (String, String) {
        (String::new(), String::new())
    }
    pub(super) fn open_panel(_: bool) {}
    pub(super) fn open_calendar() {}
    pub(super) fn taskbar_hidden() -> bool {
        false
    }
    pub(super) fn autohide() -> bool {
        false
    }
    pub(super) fn hide_taskbar() {}
    pub(super) fn show_taskbar(_: bool) {}
    pub(super) fn tray_pixels(_: isize) -> Option<arke_core::thumbs::Thumbnail> {
        None
    }
    pub(super) fn elevated() -> bool {
        false
    }
    pub(super) fn icon(_: &std::path::Path, _: u32) -> Option<arke_core::thumbs::Thumbnail> {
        None
    }
}

/// How often the strip looks at the desktop again.
const EVERY: Duration = Duration::from_secs(1);
/// The most program buttons drawn; the title bar keeps the rest of its room.
const MAX_BUTTONS: usize = 10;
/// The program icons' size, in physical pixels.
const ICON_PX: u32 = 32;

/// Runs a call to Windows that may wait for another program on a thread of its own, never
/// inside GPUI's handling of a click (see the module's notes).
fn off_ui(job: impl FnOnce() + Send + 'static) {
    let _ = std::thread::Builder::new()
        .name("sh-strip".into())
        .spawn(job);
}

/// What the strip shows, as of its last look.
#[derive(Clone, Default, PartialEq, Eq)]
struct Snapshot {
    /// The programs' windows.
    windows: Vec<sys::RunningWindow>,
    /// The notification area's icons (Windows 10).
    tray: Vec<sys::TrayIcon>,
    time: String,
    date: String,
    taskbar_hidden: bool,
    /// Whether the taskbar is set to hide itself (read here, off the UI thread).
    autohide: bool,
}

/// The strip's state: the last look and the programs' icons.
pub(crate) struct SysStrip {
    now: Snapshot,
    /// Each program's icon, once read (`None`: it has none, or it is being read).
    icons: HashMap<PathBuf, Option<Arc<RenderImage>>>,
    /// The notification area's icons, by handle.
    tray_icons: HashMap<isize, Option<Arc<RenderImage>>>,
    /// A change of the taskbar was handed to a thread and isn't seen yet.
    taskbar_busy: bool,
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
                    let now = cx.background_executor().spawn(async move { look() }).await;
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
            taskbar_busy: false,
        }
    });
    cx.set_global(StripGlobal(entity.clone()));
    Some(entity)
}

/// Shows the taskbar again when SH quits, if SH hid it. SH is going: nothing of it re-enters.
pub(crate) fn give_back_taskbar(cx: &App) {
    let Some(store) = SettingsStore::try_global(cx) else {
        return;
    };
    let settings = &store.read(cx).settings;
    if settings.taskbar_hidden {
        sys::show_taskbar(settings.taskbar_autohide_before);
    }
}

fn look() -> Snapshot {
    let (time, date) = sys::clock_text();
    Snapshot {
        windows: sys::running_windows(),
        tray: sys::tray_icons(),
        time,
        date,
        taskbar_hidden: sys::taskbar_hidden(),
        autohide: sys::autohide(),
    }
}

impl SysStrip {
    fn take(&mut self, now: Snapshot, cx: &mut Context<Self>) {
        self.taskbar_busy = false;
        self.sync_taskbar(now.taskbar_hidden, cx);
        if now == self.now {
            return;
        }
        // Icons of programs not seen before are read off the UI thread.
        for exe in now.windows.iter().filter_map(|w| w.exe.clone()) {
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
            self.taskbar_busy = true;
            off_ui(sys::hide_taskbar);
        } else if !want && hidden && settings.taskbar_hidden {
            let before = settings.taskbar_autohide_before;
            self.taskbar_busy = true;
            off_ui(move || sys::show_taskbar(before));
        }
    }

    /// The taskbar button: hides the Windows taskbar, or shows it as it was.
    fn toggle_taskbar(&mut self, cx: &mut Context<Self>) {
        if self.taskbar_busy {
            return;
        }
        let hide = !self.now.taskbar_hidden;
        let before = self.now.autohide;
        let mut give_back = false;
        if let Some(store) = SettingsStore::try_global(cx) {
            give_back = store.read(cx).settings.taskbar_autohide_before;
            store.update(cx, |store, cx| {
                store.update(
                    |st| {
                        if hide {
                            st.taskbar_autohide_before = before;
                        }
                        st.taskbar_hidden = hide;
                    },
                    cx,
                );
            });
        }
        self.taskbar_busy = true;
        if hide {
            off_ui(sys::hide_taskbar);
        } else {
            off_ui(move || sys::show_taskbar(give_back));
        }
        self.now.taskbar_hidden = hide;
        cx.notify();
    }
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

fn separator() -> gpui::Div {
    div()
        .w(gpui::px(1.))
        .h(theme::s_16())
        .mx(theme::s_4())
        .bg(theme::line_strong())
}

impl Render for SysStrip {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let now = &self.now;
        // The programs' windows: a click brings one forward (restored if minimized), or
        // minimizes it when it is in front already.
        let buttons = now.windows.iter().take(MAX_BUTTONS).map(|w| {
            let hwnd = w.hwnd;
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
                    off_ui(move || sys::activate(hwnd));
                })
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
                        off_ui(move || sys::click_tray(toolbar, command, click));
                    })
                    .on_mouse_down(gpui::MouseButton::Right, move |_, _, cx| {
                        cx.stop_propagation();
                        off_ui(move || sys::click_tray(toolbar, command, sys::TrayClick::Right));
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
        div()
            .id("sys-strip")
            .flex()
            .flex_none()
            .overflow_hidden()
            .items_center()
            .gap(theme::s_2())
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
            .children(buttons)
            .when(!now.windows.is_empty(), |d| d.child(separator()))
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
                            off_ui(|| sys::open_panel(true));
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
                            off_ui(sys::open_calendar);
                        }),
                )
            })
    }
}
