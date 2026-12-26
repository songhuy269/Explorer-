//! SH: the photo library's floating box above every tab: pictures dragged onto it go into the
//! library "Kho Ảnh". The box is a window of its own (`arke-platform`, `windows/photo_box.rs`);
//! here are its words, its setting and what a press on it does.

use gpui::{App, Global};
use rust_i18n::t;

use crate::platform::programs::dock;
use crate::platform::programs::photo_box::{BoxEvent, Says, show};
use crate::settings::SettingsStore;

struct Started;

impl Global for Started {}

/// Starts it, once for the app; from then on it follows its setting.
pub(crate) fn start(cx: &mut App) {
    if cx.has_global::<Started>() {
        return;
    }
    let Some(store) = SettingsStore::try_global(cx) else {
        return;
    };
    cx.set_global(Started);
    dock::set_photos_exe(store.read(cx).settings.photos_exe.clone());
    let mut on = store.read(cx).settings.photo_box;
    if on {
        follow(cx);
    }
    cx.observe(&store, move |store, cx| {
        let now = store.read(cx).settings.photo_box;
        if now != on {
            on = now;
            follow(cx);
        }
    })
    .detach();
}

/// Shows the box or puts it away, as the setting says.
fn follow(cx: &mut App) {
    let Some(store) = SettingsStore::try_global(cx) else {
        return;
    };
    let settings = &store.read(cx).settings;
    let Some(events) = show(settings.photo_box, settings.photo_box_at, words) else {
        return;
    };
    cx.spawn(async move |cx: &mut gpui::AsyncApp| {
        while let Ok(event) = events.recv_async().await {
            cx.update(|cx| take(event, cx));
        }
    })
    .detach();
}

fn take(event: BoxEvent, cx: &mut App) {
    let Some(store) = SettingsStore::try_global(cx) else {
        return;
    };
    match event {
        BoxEvent::Open => {
            let Some(host) = crate::app_windows::last_window(cx) else {
                return;
            };
            let _ = host.update(cx, |workspace, window, cx| {
                crate::app_windows::bring_to_front(window, None);
                workspace.open_photos(window, cx);
            });
        }
        BoxEvent::Moved(x, y) => store.update(cx, |store, cx| {
            store.update(|st| st.photo_box_at = Some((x, y)), cx);
        }),
        BoxEvent::Hide => store.update(cx, |store, cx| {
            store.update(|st| st.photo_box = false, cx);
        }),
    }
}

/// What the box says, in the user's language.
fn words(says: &Says) -> String {
    match says {
        Says::Name => t!("photo_box.name"),
        Says::Drop => t!("photo_box.drop"),
        Says::Saving(_, 0) => t!("photo_box.reading"),
        Says::Saving(done, total) => t!("photo_box.saving", done = done, total = total),
        Says::Done(new, known, failed, why) => {
            let mut parts = Vec::new();
            if *new > 0 {
                parts.push(t!("photo_box.saved", n = new).into_owned());
            }
            if *known > 0 {
                parts.push(t!("photo_box.known", n = known).into_owned());
            }
            if *failed > 0 {
                let failed = t!("photo_box.failed", n = failed);
                parts.push(if why.is_empty() {
                    failed.into_owned()
                } else {
                    format!("{failed}: {why}")
                });
            }
            return parts.join("\n");
        }
        Says::NoPicture => t!("photo_box.no_picture"),
        Says::NoLibrary => t!("photo_box.no_library"),
        Says::OldLibrary => t!("photo_box.old_library"),
        Says::MenuOpen => t!("photo_box.open"),
        Says::MenuPaste => t!("photo_box.paste"),
        Says::MenuHide => t!("photo_box.hide"),
    }
    .into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn photo_box_tells_how_it_went() {
        let said = words(&Says::Done(2, 0, 1, "x".into()));
        assert_eq!(said.lines().count(), 2);
        assert!(said.ends_with(": x"), "{said}");
        assert!(words(&Says::Saving(1, 3)).contains("1/3"));
    }
}
