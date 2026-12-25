//! SH: the system strip at the end of the title bar, beside the window buttons: the
//! notification area's icons (Windows 10) or Windows' quick settings (Windows 11), a button that hides or shows the Windows taskbar, and
//! the clock, which opens the calendar. With the taskbar hidden, a maximized SH is a workspace
//! that fills the screen.
//!
//! One strip for the app ([`strip`]), drawn in each window's title bar; it reads the
//! icons and the time, off the UI thread, and redraws only when something it draws changed (a
//! tooltip is read as it shows). While none of SH's windows is in sight, or
//! the strip is switched off, only the taskbar's state is looked after, now and then.
//!
//! Every call to Windows that talks to another program (a click on a notification icon, the
//! taskbar's state) runs on a thread of its own ([`off_ui`]): such a call
//! waits for the other program and meanwhile lets Windows hand SH's own window messages in,
//! which re-entered GPUI in the middle of the click and crashed SH (`RefCell already borrowed`).

use std::collections::HashMap;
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
/// How soon after a click on a notification icon the strip looks again: the click may change the
/// icon (sound off and on).
const AFTER_CLICK: Duration = Duration::from_millis(400);
/// The most of a window's width the strip takes; the title bar keeps the rest of its room.
const SHARE: f32 = 0.45;

/// Runs a call to Windows that may wait for another program on a thread of its own, never
/// inside GPUI's handling of a click (see the module's notes).
fn off_ui(job: impl FnOnce() + Send + 'static) {
    let _ = std::thread::Builder::new()
        .name("sh-strip".into())
        .spawn(job);
}

/// Opens one of This PC's tools (its menu in the sidebar, the File Explorer button).
pub(crate) fn open_pc_tool(tool: sys::PcTool) {
    off_ui(move || {
        if !sys::open_pc_tool(tool) {
            log::warn!("cannot open {tool:?}");
        }
    });
}

/// What the strip shows, as of its last look.
#[derive(Clone, Default, PartialEq, Eq)]
struct Snapshot {
    /// The notification area's icons (Windows 10).
    tray: Vec<sys::TrayIcon>,
    time: String,
    date: String,
    taskbar_hidden: bool,
    /// Whether the taskbar is set to hide itself (read here, off the UI thread).
    autohide: bool,
}

/// The strip's state: the last look and the icons' pictures.
pub(crate) struct SysStrip {
    now: Snapshot,
    /// The notification area's icons, by handle.
    tray_icons: HashMap<isize, Option<TrayPicture>>,
    /// A change of the taskbar was handed to a thread and isn't seen yet.
    taskbar_busy: bool,
}

impl Snapshot {
    /// Whether the strip draws the same for both: tooltips aside, which are
    /// read as they show.
    fn draws_as(&self, other: &Self) -> bool {
        let tray = |s: &Self| {
            s.tray
                .iter()
                .map(|t| (t.toolbar, t.command, t.icon, t.tip.is_empty()))
                .collect::<Vec<_>>()
        };
        self.time == other.time
            && self.date == other.date
            && self.taskbar_hidden == other.taskbar_hidden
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
    fn new(picture: arke_core::thumbs::Thumbnail, system: bool) -> Option<Self> {
        let copy = flipped(&picture.rgba, system).and_then(|(for_dark, rgba)| {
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
/// `system`: it is one of Windows' own, a glyph however little of it such a mark leaves.
pub(crate) fn flipped(rgba: &[u8], system: bool) -> Option<(bool, Vec<u8>)> {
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
    if all == 0 || grays * 10 < all * if system { 2 } else { 6 } {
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

/// How many of the programs' `icons`, each `each` wide, fit in `room`.
fn fitting(room: f32, icons: usize, each: f32) -> usize {
    let mut n = 0u16;
    while usize::from(n) < icons && f32::from(n + 1) * each <= room {
        n += 1;
    }
    usize::from(n)
}

/// A look at the desktop. `before` is the last one, kept where it isn't looked at again: all but
/// the taskbar while the strip isn't `seen`, the notification area unless it is its turn (`tray`)
/// and Explorer answers.
fn look(before: Snapshot, seen: bool, tray: bool) -> Snapshot {
    let taskbar_hidden = sys::taskbar_hidden();
    if !seen {
        return Snapshot {
            taskbar_hidden,
            ..before
        };
    }
    // Asked of Explorer, so not every time; hidden, it is as SH set it.
    let autohide = (tray && !taskbar_hidden)
        .then(sys::autohide)
        .flatten()
        .unwrap_or(before.autohide);
    let (time, date) = sys::clock_text();
    Snapshot {
        tray: tray.then(sys::tray_icons).flatten().unwrap_or(before.tray),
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
        // Notification area icons: read once per handle (a program changing its icon gives a
        // new one), and again while that fails: an icon its program was just replacing never
        // showed.
        let mut read = false;
        for (icon, system) in now.tray.iter().map(|t| (t.icon, t.system)) {
            if matches!(self.tray_icons.get(&icon), Some(Some(_))) {
                continue;
            }
            let picture = sys::tray_pixels(icon).and_then(|p| TrayPicture::new(p, system));
            read |= picture.is_some();
            self.tray_icons.insert(icon, picture);
        }
        if read {
            cx.notify();
        }
        if now == self.now {
            return;
        }
        // Icons gone are forgotten, their pictures too: a program drawing its icon anew all the
        // time (a traffic or temperature meter) filled the graphics memory.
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
        let same = self.now.draws_as(&now);
        self.now = now;
        if !same {
            cx.notify();
        }
    }

    /// Sends a click to a notification icon, and looks at the icons again soon after.
    fn click_tray(
        &self,
        toolbar: isize,
        command: i32,
        click: sys::TrayClick,
        cx: &mut Context<Self>,
    ) {
        off_ui(move || sys::click_tray(toolbar, command, click));
        cx.spawn(
            async move |this: gpui::WeakEntity<Self>, cx: &mut gpui::AsyncApp| {
                cx.background_executor().timer(AFTER_CLICK).await;
                let Ok(before) = this.update(cx, |strip, _| strip.now.clone()) else {
                    return;
                };
                let now = cx
                    .background_executor()
                    .spawn(async move { look(before, true, true) })
                    .await;
                let _ = this.update(cx, |strip, cx| strip.take(now, cx));
            },
        )
        .detach();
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

impl Render for SysStrip {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let now = &self.now;
        let me = cx.entity();
        // In a narrow window (half the screen) the icons would push the tabs and the search box
        // out: as many as fit in the strip's share, beside Windows' own, the taskbar button and
        // the clock.
        let width = |px: gpui::Pixels| f32::from(px + theme::s_2());
        let (button, icon) = (width(theme::h_ctl()), width(theme::s_24()));
        let own = now.tray.iter().filter(|t| t.system).count();
        let kept = f32::from(u16::try_from(own).unwrap_or(u16::MAX)).mul_add(icon, button * 4.);
        let icons = fitting(
            f32::from(window.viewport_size().width).mul_add(SHARE, -kept),
            now.tray.len() - own,
            icon,
        );
        let left_out = now.tray.len() - own - icons;
        // The notification area: a small button per icon; a click, double click or right click
        // on it is the same on the icon in the taskbar.
        let tray: Vec<gpui::AnyElement> = now
            .tray
            .iter()
            .enumerate()
            // Programs' come first, those behind the taskbar's arrow before the others.
            .skip(left_out)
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
                    .on_click(cx.listener(move |strip, e: &gpui::ClickEvent, _, cx| {
                        cx.stop_propagation();
                        // As Windows counts them: every second press is the double click's.
                        let click = if e.click_count().is_multiple_of(2) {
                            sys::TrayClick::Second
                        } else {
                            sys::TrayClick::Left
                        };
                        strip.click_tray(toolbar, command, click, cx);
                    }))
                    // Let go, not pressed: the menu opens under the pointer, and letting go over
                    // it picked an item or closed it.
                    .on_aux_click(cx.listener(move |strip, e: &gpui::ClickEvent, _, cx| {
                        if e.is_right_click() {
                            cx.stop_propagation();
                            strip.click_tray(toolbar, command, sys::TrayClick::Right, cx);
                        }
                    }));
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
                        })
                        // Windows 10 has them behind a button of the taskbar's own.
                        .on_aux_click(|e, _, cx| {
                            if e.is_right_click() {
                                cx.stop_propagation();
                                off_ui(|| sys::open_panel(false));
                            }
                        }),
                )
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_narrow_window_leaves_icons_out() {
        assert_eq!(fitting(700., 12, 26.), 12);
        assert_eq!(fitting(110., 12, 26.), 4);
        assert_eq!(fitting(0., 12, 26.), 0);
        assert_eq!(fitting(-50., 12, 26.), 0);
    }
}
