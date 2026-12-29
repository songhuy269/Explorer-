//! SH: what SH does with the desktop's other programs, under names that don't say which system:
//! their windows docked in SH's tabs ([`dock`]), the parts of the taskbar in SH's title bar
//! ([`desktop`]), SH as the program web links open with ([`links`]) and the photo library's floating
//! box ([`photo_box`]). Only Windows has them;
//! elsewhere the same names find nothing and do nothing.

#[cfg(windows)]
pub(crate) use imp::claude_links;
#[cfg(windows)]
pub(crate) use imp::shortcuts;
pub(crate) use imp::{desktop, dock, links, photo_box, sh_build_of};

/// SH is crashing: what it holds of the desktop goes back before it is gone, the programs docked in
/// its tabs as windows of their own and the taskbar it hid.
pub(crate) fn rescue() {
    dock::rescue();
    desktop::rescue();
}

#[cfg(windows)]
mod imp {
    pub(crate) use arke_platform::windows::exe_build::of as sh_build_of;

    pub(crate) mod shortcuts {
        pub(crate) use crate::platform::windows::{
            autostart_shortcut, read_shortcut, start_menu_shortcut,
        };
    }

    pub(crate) mod dock {
        pub(crate) use arke_platform::windows::brave_dock::{
            DockApp, END_ARG, Styles, alive, app_windows, ask_close, caught, close,
            close_to_desktop, dock, docked_at_cursor, end_if_left, exists, main_window, new_window,
            open_admin_powershell, open_url_in, open_url_next, photos_exe, place, quit, rehome,
            release_all, rescue, set_photos_exe, set_tasks_exe, settle, undock, unwatch, wake,
            watch, window_exe,
        };
    }

    pub(crate) mod desktop {
        pub(crate) use arke_platform::windows::taskbar::{
            PcTool, TrayClick, TrayIcon, autohide, click_tray, clock_text, hide_taskbar, in_sight,
            open_calendar, open_panel, open_pc_tool, rescue, show_taskbar, taskbar_hidden,
            tray_icons,
        };

        /// The picture of a notification area icon.
        pub(crate) fn tray_pixels(icon: isize) -> Option<arke_core::thumbs::Thumbnail> {
            arke_platform::windows::icons::hicon_pixels(icon)
        }
    }

    pub(crate) mod links {
        pub(crate) use arke_platform::windows::link_handler::{
            URL_ARG, open_default_apps, register,
        };
    }

    /// Links of the second Claude account's tab, from its Brave.
    pub(crate) mod claude_links {
        pub(crate) use arke_platform::windows::claude_links::{ORIGIN, answer};
    }

    pub(crate) mod photo_box {
        pub(crate) use arke_platform::windows::photo_box::{BoxEvent, Says, show};
    }
}

#[cfg(not(windows))]
mod imp {
    /// The build number an SH's exe carries.
    pub(crate) const fn sh_build_of(_: &std::path::Path) -> Option<u32> {
        None
    }

    pub(crate) mod dock {
        use std::collections::HashSet;
        use std::path::{Path, PathBuf};

        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub(crate) enum DockApp {
            Brave,
            Claude,
            ChatGpt,
            Zalo,
            TelegramAir,
            PowerShell,
            Tasks,
            NotepadPp,
            Claude2,
            Photos,
        }

        impl DockApp {
            pub(crate) const fn own_window(self) -> bool {
                matches!(self, Self::Brave | Self::PowerShell | Self::Claude2)
            }
            pub(crate) const fn single_instance(self) -> bool {
                matches!(
                    self,
                    Self::Claude | Self::ChatGpt | Self::Zalo | Self::TelegramAir | Self::NotepadPp
                )
            }
            #[expect(clippy::unused_self, reason = "the same signature as on Windows")]
            pub(crate) fn launch(self, _: Option<&Path>) -> std::io::Result<()> {
                Err(std::io::ErrorKind::Unsupported.into())
            }
        }

        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub(crate) struct Styles;

        pub(crate) const END_ARG: &str = "--dock-end";

        pub(crate) fn open_admin_powershell(_: Option<&Path>) -> std::io::Result<()> {
            Err(std::io::ErrorKind::Unsupported.into())
        }
        pub(crate) fn app_windows(_: DockApp) -> HashSet<isize> {
            HashSet::new()
        }
        pub(crate) fn watch(_: DockApp, _: HashSet<isize>) -> u64 {
            0
        }
        pub(crate) fn unwatch(_: u64, _: Option<isize>) {}
        pub(crate) fn caught(_: u64) -> Option<isize> {
            None
        }
        pub(crate) fn new_window(_: u64) -> Option<isize> {
            None
        }
        pub(crate) fn main_window(_: DockApp) -> Option<isize> {
            None
        }
        pub(crate) fn dock(_: isize, _: isize) -> Option<Styles> {
            None
        }
        pub(crate) fn rehome(_: isize, _: isize) -> bool {
            false
        }
        pub(crate) fn undock(_: isize, _: Styles, _: (i32, i32, i32, i32)) {}
        pub(crate) fn place(_: isize, _: i32, _: i32, _: i32, _: i32, _: bool) {}
        pub(crate) fn settle() {}
        pub(crate) fn alive(_: isize) -> bool {
            false
        }
        pub(crate) fn exists(_: isize) -> bool {
            false
        }
        pub(crate) fn docked_at_cursor() -> bool {
            false
        }
        pub(crate) fn close(_: isize) {}
        pub(crate) fn close_to_desktop(_: isize, _: Styles) {}
        pub(crate) fn ask_close(_: isize) {}
        pub(crate) fn quit(_: isize, _: Styles, _: DockApp, _: bool) {}
        pub(crate) fn end_if_left(_: u32, _: isize) {}
        pub(crate) fn release_all() {}
        pub(crate) fn rescue() {}
        pub(crate) fn wake(_: isize) {}
        pub(crate) fn open_url_in(_: isize, _: String) {}
        pub(crate) fn open_url_next(_: String) {}
        pub(crate) fn set_tasks_exe(_: Option<PathBuf>) {}
        pub(crate) fn set_photos_exe(_: Option<PathBuf>) {}
        pub(crate) fn photos_exe() -> Option<PathBuf> {
            None
        }
        pub(crate) fn window_exe(_: isize) -> Option<PathBuf> {
            None
        }
    }

    pub(crate) mod desktop {
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub(crate) enum PcTool {
            Explorer,
            Manage,
            Disconnect,
            AddLocation,
            Properties,
        }

        pub(crate) fn open_pc_tool(_: PcTool) -> bool {
            false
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
            Second,
        }

        pub(crate) fn in_sight() -> bool {
            false
        }
        pub(crate) fn tray_icons() -> Option<Vec<TrayIcon>> {
            Some(Vec::new())
        }
        pub(crate) fn click_tray(_: isize, _: i32, _: TrayClick) {}
        pub(crate) fn clock_text() -> (String, String) {
            (String::new(), String::new())
        }
        pub(crate) fn open_panel(_: bool) {}
        pub(crate) fn open_calendar() {}
        pub(crate) fn taskbar_hidden() -> bool {
            false
        }
        pub(crate) fn autohide() -> Option<bool> {
            Some(false)
        }
        pub(crate) fn hide_taskbar() {}
        pub(crate) fn show_taskbar(_: bool) {}
        pub(crate) fn rescue() {}
        pub(crate) fn tray_pixels(_: isize) -> Option<arke_core::thumbs::Thumbnail> {
            None
        }
    }

    pub(crate) mod links {
        pub(crate) const URL_ARG: &str = "--url";

        pub(crate) fn register(_: &std::path::Path) -> bool {
            false
        }
        pub(crate) fn open_default_apps() {}
    }

    pub(crate) mod photo_box {
        #[derive(Clone, Copy, Debug)]
        #[expect(dead_code, reason = "only Windows' box has something to tell")]
        pub(crate) enum BoxEvent {
            Open,
            Moved(i32, i32),
            Hide,
        }

        #[expect(dead_code, reason = "only Windows' box says something")]
        pub(crate) enum Says {
            Name,
            Drop,
            Saving(usize, usize),
            Done(usize, usize, usize, String),
            NoPicture,
            NoLibrary,
            OldLibrary,
            MenuOpen,
            MenuPaste,
            MenuHide,
        }

        pub(crate) fn show(
            _: bool,
            _: Option<(i32, i32)>,
            _: fn(&Says) -> String,
        ) -> Option<flume::Receiver<BoxEvent>> {
            None
        }
    }
}
