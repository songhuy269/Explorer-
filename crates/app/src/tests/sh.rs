//! SH's own parts: the programs in tabs (none docks here: the pages and what is saved of them), and
//! split tabs of three panes.

use super::*;
use crate::settings::{Session, SessionPage, SessionTab};

const A: &str = "/w/a";
const B: &str = "/w/b";
const C: &str = "/w/c";

fn saved(panes: &[&str], page: Option<SessionPage>, other: serde_json::Value) -> SessionTab {
    let serde_json::Value::Object(other) = other else {
        panic!("an object")
    };
    SessionTab {
        panes: panes.iter().map(PathBuf::from).collect(),
        active_pane: 0,
        ratio: 0.3,
        pinned: false,
        name: None,
        synced: false,
        home: false,
        page,
        expanded: Vec::new(),
        other,
    }
}

/// A window restoring `tabs`.
fn restored(
    cx: &mut TestAppContext,
    tabs: Vec<SessionTab>,
) -> (Entity<Workspace>, &mut VisualTestContext) {
    let fs = FakeFs::new();
    for dir in [A, B, C] {
        fs.insert_dir(dir, vec![file("f.txt", 1)]);
    }
    arke_core::fs::mark_ui_thread();
    rust_i18n::set_locale("en");
    cx.executor().allow_parking();
    let services = Services {
        fs,
        shell: Arc::new(FakeShell::default()),
        remotes: crate::remote_shell::test_remotes(),
    };
    let session = Session {
        workspace: None,
        tabs,
        active: 0,
        other: serde_json::Map::new(),
    };
    let (ws, cx) = cx.add_window_view(move |window, cx| {
        Workspace::new(
            services,
            PathBuf::from(A),
            false,
            Some(session),
            None,
            Instant::now(),
            window,
            cx,
        )
    });
    cx.run_until_parked();
    (ws, cx)
}

fn snapshot(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> Vec<SessionTab> {
    ws.update(cx, |ws, cx| ws.session_snapshot(cx).tabs)
}

/// A tab showing a program, and a split tab with a program in one of its panes, come back with
/// their programs and are saved the same way again.
#[gpui::test]
fn a_session_keeps_the_programs_of_its_tabs(cx: &mut TestAppContext) {
    let apps = serde_json::json!({ "sh_apps": [null, "claude"] });
    let (ws, cx) = restored(
        cx,
        vec![
            saved(&[A], None, serde_json::json!({})),
            saved(&[B], Some(SessionPage::Brave), serde_json::json!({})),
            saved(&[A, C], None, apps.clone()),
        ],
    );
    let tabs = snapshot(&ws, cx);
    assert_eq!(tabs.len(), 3);
    assert_eq!(tabs[1].page, Some(SessionPage::Brave));
    assert!(tabs[1].other.is_empty());
    assert_eq!(tabs[2].page, None, "a pane's program isn't the tab's");
    assert_eq!(serde_json::Value::Object(tabs[2].other.clone()), apps);
}

/// Three panes come back with both dividers where they were.
#[gpui::test]
fn a_session_keeps_the_widths_of_three_panes(cx: &mut TestAppContext) {
    let (ws, cx) = restored(
        cx,
        vec![saved(
            &[A, B, C],
            None,
            serde_json::json!({ "sh_ratio2": 0.75 }),
        )],
    );
    let tabs = snapshot(&ws, cx);
    assert_eq!(tabs[0].panes.len(), 3);
    assert!((tabs[0].ratio - 0.3).abs() < 1e-3, "{}", tabs[0].ratio);
    let second = tabs[0].other["sh_ratio2"].as_f64().unwrap();
    assert!((second - 0.75).abs() < 1e-3, "{second}");
}

/// What another version may write there is left out, not an error.
#[gpui::test]
fn programs_a_session_names_that_sh_doesnt_know_are_left_out(cx: &mut TestAppContext) {
    let (ws, cx) = restored(
        cx,
        vec![
            saved(
                &[A, B],
                None,
                serde_json::json!({ "sh_apps": ["a program to come", null] }),
            ),
            saved(&[A, B], None, serde_json::json!({ "sh_apps": 5 })),
        ],
    );
    let tabs = snapshot(&ws, cx);
    assert_eq!(tabs.len(), 2);
    assert!(tabs.iter().all(|t| !t.other.contains_key("sh_apps")));
}

/// Windows' white notification icons, drawn for a dark taskbar, show on a light title bar too.
#[test]
fn white_tray_icons_get_a_dark_copy() {
    use crate::sys_strip::flipped;
    let px = |list: &[([u8; 4], usize)]| -> Vec<u8> {
        list.iter()
            .flat_map(|(p, n)| std::iter::repeat_n(*p, *n).flatten())
            .collect()
    };
    // The network icon: white, soft edges, and a red cross that stays red.
    let (white, edge, red) = (
        [255, 255, 255, 255],
        [255, 255, 255, 90],
        [200, 30, 40, 255],
    );
    let (for_dark, copy) = flipped(
        &px(&[(white, 60), (edge, 20), (red, 25), ([0; 4], 151)]),
        false,
    )
    .expect("a white glyph");
    assert!(!for_dark, "the copy is for the light theme");
    assert_eq!(copy[..4], [0, 0, 0, 255]);
    assert_eq!(
        copy[60 * 4..][..4],
        [0, 0, 0, 90],
        "as see-through as before"
    );
    assert_eq!(copy[80 * 4..][..4], red);
    // The sound icon without a device: a large red mark over little of the speaker.
    let muted = px(&[(white, 30), (red, 60), ([0; 4], 166)]);
    assert!(flipped(&muted, true).is_some());
    assert_eq!(flipped(&muted, false), None, "a program's own colors");
    // A dark glyph gets one for the dark theme.
    let (for_dark, copy) = flipped(&px(&[([20, 20, 20, 255], 80)]), false).expect("a dark glyph");
    assert!(for_dark);
    assert_eq!(copy[..4], [235, 235, 235, 255]);
    // A program's own picture stays as it is: a white letter on blue, a page with an outline.
    assert_eq!(
        flipped(&px(&[([0, 104, 255, 255], 160), (white, 60)]), false),
        None
    );
    assert_eq!(
        flipped(&px(&[(white, 100), ([40, 40, 40, 255], 60)]), false),
        None
    );
    assert_eq!(flipped(&px(&[([0; 4], 256)]), true), None);
}
