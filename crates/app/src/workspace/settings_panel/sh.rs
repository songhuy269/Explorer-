//! SH: the settings SH adds, as rows of the table (`registry.rs`): asking before closing a window
//! of several tabs, links in a Brave tab, the title bar's strip, staying on a tab after a drop
//! into another program, when a restored tab's program starts, and how many folders the sidebar's
//! Recent section lists.

use std::borrow::Cow;

use gpui::{AnyElement, Context};
use rust_i18n::t;

use super::rows::{card, choice, switch};
use super::{Page, SettingsPanel};
use crate::assets::Icon;

/// Closing a window of several tabs asks first; "Last tabs" brings them back.
pub(super) fn confirm_close_tabs(p: &Page<'_>, _: &mut Context<SettingsPanel>) -> AnyElement {
    card(
        Icon::WindowStart,
        t!("settings.confirm_close_tabs"),
        None,
        switch("confirm-close-tabs", p.s.confirm_close_tabs, |st| {
            st.confirm_close_tabs = !st.confirm_close_tabs;
        }),
    )
}

/// Links in a Brave tab: Windows' Default apps opens to pick SH as the browser (on) or another
/// one again (off).
pub(super) fn links_in_sh(p: &Page<'_>, _: &mut Context<SettingsPanel>) -> AnyElement {
    card(
        Icon::Globe,
        t!("settings.links_in_sh"),
        Some(t!("settings.links_in_sh_desc")),
        switch("links-in-sh", p.s.links_in_sh, |st| {
            st.links_in_sh = !st.links_in_sh;
            crate::platform::programs::links::open_default_apps();
        }),
    )
}

/// The title bar's program buttons, notification icons, taskbar button and clock.
pub(super) fn title_system(p: &Page<'_>, _: &mut Context<SettingsPanel>) -> AnyElement {
    card(
        Icon::Clock,
        t!("settings.title_system"),
        None,
        switch("title-system", p.s.title_system, |st| {
            st.title_system = !st.title_system;
        }),
    )
}

/// The photo library's floating box, above every tab.
pub(super) fn photo_box(p: &Page<'_>, _: &mut Context<SettingsPanel>) -> AnyElement {
    card(
        Icon::Image,
        t!("settings.photo_box"),
        Some(t!("settings.photo_box_desc")),
        switch("photo-box", p.s.photo_box, |st| {
            st.photo_box = !st.photo_box;
        }),
    )
}

/// After a drop into another program's tab (Brave): stay on that tab, or go back.
pub(super) fn drop_out_stays(p: &Page<'_>, _: &mut Context<SettingsPanel>) -> AnyElement {
    card(
        Icon::TabsSide,
        t!("settings.drop_out_stays"),
        None,
        switch("drop-out-stays", p.s.drop_out_stays, |st| {
            st.drop_out_stays = !st.drop_out_stays;
        }),
    )
}

/// A restored tab's program starts when the tab is opened: less memory and a lighter start.
pub(super) fn dock_when_opened(p: &Page<'_>, _: &mut Context<SettingsPanel>) -> AnyElement {
    card(
        Icon::Bolt,
        t!("settings.dock_when_opened"),
        Some(t!("settings.dock_when_opened_desc")),
        switch("dock-when-opened", p.s.dock_when_opened, |st| {
            st.dock_when_opened = !st.dock_when_opened;
        }),
    )
}

/// The choices of how many folders Recent lists.
pub(super) fn sidebar_recent_options() -> Vec<(usize, Cow<'static, str>)> {
    crate::settings::SIDEBAR_RECENT_CHOICES
        .iter()
        .map(|&n| (n, Cow::Owned(n.to_string())))
        .collect()
}

/// How many folders the sidebar's Recent section lists.
pub(super) fn sidebar_recent(p: &Page<'_>, _: &mut Context<SettingsPanel>) -> AnyElement {
    card(
        Icon::History,
        t!("settings.sidebar_recent"),
        None,
        choice(
            "sidebar-recent",
            &sidebar_recent_options(),
            p.s.sidebar_recent,
            |st, v| st.sidebar_recent = v,
            p.ui,
        ),
    )
}
