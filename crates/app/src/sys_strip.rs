//! SH: the system strip at the end of the title bar, beside the window buttons: a button per
//! program window on the desktop (as the taskbar's), the notification area's icons (Windows 10)
//! or Windows' quick settings (Windows 11), a button that hides or shows the Windows taskbar, and
//! the clock, which opens the calendar. With the taskbar hidden, a maximized SH is a workspace
//! that fills the screen.
//!
//! One strip for the app ([`strip`]), drawn in each window's title bar; it reads the desktop's
//! windows and the time once a second, off the UI thread, and redraws only when something it draws
//! changed (a title is read when its tooltip shows). While none of SH's windows is in sight, or
//! the strip is switched off, only the taskbar's state is looked after, now and then.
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
use crate::platform::programs::desktop as sys;
use crate::settings::SettingsStore;
use crate::theme;

/// How often the strip looks at the desktop again, and how often while nobody sees it.
const EVERY: Duration = Duration::from_secs(1);
const EVERY_UNSEEN: Duration = Duration::from_secs(3);
/// The notification area is read every so many looks: each icon takes a few questions to Explorer.
const TRAY_EVERY: u32 = 2;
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
    /// The programs' windows, each where it was in the strip before, new ones at the end.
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
    tray_icons: HashMap<isize, Option<TrayPicture>>,
    /// A change of the taskbar was handed to a thread and isn't seen yet.
    taskbar_busy: bool,
}

impl Snapshot {
    /// Whether the strip draws the same for both: titles and tooltips aside, which are read as a
    /// tooltip shows. A page or a player counting in its title redrew SH every second.
    fn draws_as(&self, other: &Self) -> bool {
        let windows = |s: &Self| {
            s.windows
                .iter()
                .take(MAX_BUTTONS)
                .map(|w| (w.hwnd, w.exe.clone()))
                .collect::<Vec<_>>()
        };
        let tray = |s: &Self| {
            s.tray
                .iter()
                .map(|t| (t.toolbar, t.command, t.icon, t.tip.is_empty()))
                .collect::<Vec<_>>()
        };
        self.time == other.time
            && self.date == other.date
            && self.taskbar_hidden == other.taskbar_hidden
            && windows(self) == windows(other)
            && tray(self) == tray(other)
    }
}

/// A notification area icon's picture, with a copy for the title bar it would vanish on.
struct TrayPicture {
    image: Arc<RenderImage>,
    /// The copy, and whether it is for the dark theme or the light one.
    copy: Option<(bool, Arc<RenderImage>)>,
}

impl TrayPicture {
    fn new(picture: arke_core::thumbs::Thumbnail) -> Option<Self> {
        let copy = flipped(&picture.rgba).and_then(|(for_dark, rgba)| {
            let copy = arke_core::thumbs::Thumbnail {
                rgba,
                ..picture.clone()
            };
            Some((for_dark, crate::media::to_render_image(copy)?))
        });
        Some(Self {
            image: crate::media::to_render_image(picture)?,
            copy,
        })
    }

    /// The picture to draw in the current theme.
    fn shown(&self) -> Arc<RenderImage> {
        match &self.copy {
            Some((for_dark, copy)) if *for_dark == theme::is_dark() => Arc::clone(copy),
            _ => Arc::clone(&self.image),
        }
    }
}

/// An icon (RGBA, straight alpha) that is a white glyph, drawn for a dark taskbar as Windows'
/// own are (network, sound, battery), or a dark one for a light taskbar: the same with its grays
/// turned round, for the title bar it can't be seen on, and whether that is the dark theme's. A
/// mark in a color (the red cross of no network) keeps its color. `None` for any other picture.
pub(crate) fn flipped(rgba: &[u8]) -> Option<(bool, Vec<u8>)> {
    /// Widest spread between a pixel's channels for it to count as gray.
    const GRAY_SPREAD: u8 = 24;
    /// Grays from here up are light, and up to here dark.
    const LIGHT: u8 = 168;
    const DARK: u8 = 96;
    let gray = |p: &[u8; 4]| {
        let (hi, lo) = (p[0].max(p[1]).max(p[2]), p[0].min(p[1]).min(p[2]));
        (hi - lo <= GRAY_SPREAD).then_some(hi)
    };
    // How much of the picture there is, and how much of it is gray, light and dark.
    let (mut all, mut grays, mut light, mut dark) = (0u64, 0u64, 0u64, 0u64);
    for p in rgba.as_chunks::<4>().0 {
        let much = u64::from(p[3]);
        all += much;
        if let Some(value) = gray(p) {
            grays += much;
            light += if value >= LIGHT { much } else { 0 };
            dark += if value <= DARK { much } else { 0 };
        }
    }
    // Mostly gray (a white letter on a colored tile isn't), and nearly all of that on one side.
    if all == 0 || grays * 10 < all * 6 {
        return None;
    }
    let for_dark = if light * 10 >= grays * 9 {
        false
    } else if dark * 10 >= grays * 9 {
        true
    } else {
        return None;
    };
    let mut out = rgba.to_vec();
    for p in out.as_chunks_mut::<4>().0 {
        if gray(p).is_some() {
            for channel in &mut p[..3] {
                *channel = 255 - *channel;
            }
        }
    }
    Some((for_dark, out))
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
                let mut round = 0u32;
                loop {
                    let Ok((before, on)) = this.update(cx, |strip, cx| {
                        let on = SettingsStore::try_global(cx)
                            .is_none_or(|s| s.read(cx).settings.title_system);
                        (strip.now.clone(), on)
                    }) else {
                        return;
                    };
                    let tray = round.is_multiple_of(TRAY_EVERY);
                    let (now, seen) = cx
                        .background_executor()
                        .spawn(async move {
                            let seen = on && sys::in_sight();
                            (look(before, seen, tray), seen)
                        })
                        .await;
                    let Ok(()) = this.update(cx, |strip, cx| strip.take(now, cx)) else {
                        return;
                    };
                    round = if seen { round.wrapping_add(1) } else { 0 };
                    let wait = if seen { EVERY } else { EVERY_UNSEEN };
                    cx.background_executor().timer(wait).await;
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

/// The app's strip if it was made and is on; for title rows drawn with a shared `App`.
pub(crate) fn existing(cx: &App) -> Option<Entity<SysStrip>> {
    let on = SettingsStore::try_global(cx).is_none_or(|s| s.read(cx).settings.title_system);
    on.then(|| cx.try_global::<StripGlobal>().map(|g| g.0.clone()))
        .flatten()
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

/// A look at the desktop. `before` is the last one, kept where it isn't looked at again: all but
/// the taskbar while the strip isn't `seen`, the notification area unless it is its turn (`tray`).
fn look(before: Snapshot, seen: bool, tray: bool) -> Snapshot {
    let taskbar_hidden = sys::taskbar_hidden();
    let autohide = sys::autohide();
    if !seen {
        return Snapshot {
            taskbar_hidden,
            autohide,
            ..before
        };
    }
    let (time, date) = sys::clock_text();
    let mut windows = sys::running_windows(&before.windows);
    // Windows lists them front to back: the buttons would change places at every switch.
    let place = |hwnd: isize| {
        before
            .windows
            .iter()
            .position(|w| w.hwnd == hwnd)
            .unwrap_or(usize::MAX)
    };
    windows.sort_by_key(|w| place(w.hwnd));
    Snapshot {
        windows,
        tray: if tray { sys::tray_icons() } else { before.tray },
        time,
        date,
        taskbar_hidden,
        autohide,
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
                            sys::program_icon(&path, ICON_PX)
                                .and_then(crate::media::to_render_image)
                        })
                        .await;
                    let _ = this.update(cx, |strip, cx| {
                        // Its last window may have closed meanwhile.
                        if let Some(slot) = strip.icons.get_mut(&exe) {
                            *slot = image;
                            cx.notify();
                        }
                    });
                },
            )
            .detach();
        }
        // Notification area icons: read once per handle (a program changing its icon gives a
        // new one); handles gone are forgotten, their pictures too: a program drawing its icon
        // anew all the time (a traffic or temperature meter) filled the graphics memory.
        let gone = self
            .tray_icons
            .extract_if(|handle, _| !now.tray.iter().any(|t| t.icon == *handle));
        for (_, picture) in gone {
            if let Some(TrayPicture { image, copy }) = picture {
                crate::media::drop_image_later(image, cx);
                if let Some((_, copy)) = copy {
                    crate::media::drop_image_later(copy, cx);
                }
            }
        }
        // So are the programs' that have no window any more.
        let gone = self
            .icons
            .extract_if(|exe, _| !now.windows.iter().any(|w| w.exe.as_ref() == Some(exe)));
        for (_, image) in gone {
            if let Some(image) = image {
                crate::media::drop_image_later(image, cx);
            }
        }
        for icon in now.tray.iter().map(|t| t.icon) {
            if self.tray_icons.contains_key(&icon) {
                continue;
            }
            let picture = sys::tray_pixels(icon).and_then(TrayPicture::new);
            self.tray_icons.insert(icon, picture);
        }
        let same = self.now.draws_as(&now);
        self.now = now;
        if !same {
            cx.notify();
        }
    }

    /// The taskbar is hidden while SH has a window and the user hid it from SH, and shown
    /// otherwise: hidden again at start (and after Explorer restarts), given back when SH's last
    /// window closes (SH may keep running in the background).
    fn sync_taskbar(&mut self, hidden: bool, cx: &mut Context<Self>) {
        let Some(store) = SettingsStore::try_global(cx) else {
            return;
        };
        let settings = &store.read(cx).settings;
        // With the strip switched off there is no button to show it with again.
        let want = settings.taskbar_hidden && settings.title_system && !cx.windows().is_empty();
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
        let me = cx.entity();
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
                .tooltip({
                    let me = me.clone();
                    move |window, cx| {
                        let title = me
                            .read(cx)
                            .now
                            .windows
                            .iter()
                            .find(|w| w.hwnd == hwnd)
                            .map_or_else(String::new, |w| w.title.clone());
                        crate::workspace::tooltip(title)(window, cx)
                    }
                })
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
                let image = self.tray_icons.get(&t.icon)?.as_ref()?.shown();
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
                    let me = me.clone();
                    button
                        .tooltip(move |window, cx| {
                            let tip = me
                                .read(cx)
                                .now
                                .tray
                                .iter()
                                .find(|t| t.toolbar == toolbar && t.command == command)
                                .map_or_else(String::new, |t| t.tip.clone());
                            crate::workspace::tooltip(tip)(window, cx)
                        })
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
