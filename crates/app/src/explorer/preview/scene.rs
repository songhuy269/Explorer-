//! Drawings and 3D models in the preview (`arke_viewer`): dragged to turn or to move, zoomed with
//! the wheel, in the side pane as in Quick Look. The file is read in a process of its own
//! (`model_host.rs`); pictures of it are drawn on a background thread, a quick one while the mouse
//! moves and a fine one once it rests. Until the next picture is there the last one is moved and
//! stretched to where it would be, so the hand never waits.

use std::cell::Cell;
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use arke_core::exif::PhotoInfo;
use arke_viewer::{Camera, Look, Painter, Scene};
use gpui::{
    AnyElement, Bounds, ClickEvent, Context, DispatchPhase, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, Pixels, Point, RenderImage, ScrollEvent, SharedString, Window,
    canvas, div, img, prelude::*, px,
};
use rust_i18n::t;

use super::pane::{PreviewPane, quiet_button};
use super::quick_look::floating;
use super::zoom::{ZOOM_STEP, wheel_notches};
use super::{Preview, PreviewBody};
use crate::model_host::NoScene;
use crate::theme;

/// How long the mouse rests before the fine picture is drawn.
#[cfg(not(test))]
const REST: Duration = Duration::from_millis(140);
#[cfg(test)]
const REST: Duration = Duration::ZERO;
/// The biggest file read on a share or a server's drive.
const FAR_MAX: u64 = 400 << 20;
/// The biggest file read at all.
const NEAR_MAX: u64 = 3 << 30;

/// A model or a drawing on screen.
pub(crate) struct SceneView {
    painter: Arc<Painter>,
    camera: Camera,
    /// The picture there is, and what it shows
    shown: Option<Shown>,
    /// A picture is being drawn
    drawing: bool,
    /// Counts the camera's changes, so only the last rest draws the fine picture
    moves: u64,
    /// Everything is shown, also what lies far off
    everything: bool,
    /// The user hasn't moved it yet: it keeps filling the frame as that changes size
    untouched: bool,
    drag: Option<Drag>,
    /// Where it was drawn last, in the pane or in Quick Look
    area: Rc<Cell<Bounds<Pixels>>>,
    /// Facts for the details
    pub(super) info: PhotoInfo,
}

struct Shown {
    image: Arc<RenderImage>,
    camera: Camera,
    size: gpui::Size<Pixels>,
    look: Look,
}

/// A drag over the model: turning it, or moving it.
#[derive(Clone, Copy)]
struct Drag {
    button: MouseButton,
    last: Point<Pixels>,
    turns: bool,
}

/// A side to look from.
#[derive(Clone, Copy, PartialEq, Eq)]
enum From {
    Corner,
    Top,
    Front,
    Left,
}

/// Whether a file of this extension (any case) is shown as a model or a drawing.
pub(super) fn reads(ext: &str) -> bool {
    arke_viewer::reads(&ext.to_ascii_lowercase())
}

/// Whether this file is read as one: on a disk, and not too big for where it is.
pub(super) fn reads_file(path: &Path, size: u64) -> bool {
    let most = if arke_core::fs::is_network_path(path) {
        FAR_MAX
    } else {
        NEAR_MAX
    };
    path.extension().and_then(|e| e.to_str()).is_some_and(reads)
        && size > 0
        && size <= most
        && std::fs::metadata(path).is_ok_and(|m| m.is_file())
}

/// Whether the file carries a picture of itself, which is there at once.
pub(super) fn has_own_picture(ext: &str) -> bool {
    matches!(
        ext.to_ascii_lowercase().as_str(),
        "dwg" | "dwt" | "skp" | "max"
    )
}

/// A scene's facts as rows of the details, in the user's language.
fn facts(scene: &Scene) -> Vec<(String, String)> {
    let mut rows: Vec<(String, String)> = scene
        .facts
        .iter()
        .map(|(key, value)| {
            // A name that is the same in every language.
            let label = key.strip_prefix('=').map_or_else(
                || {
                    let key = format!("preview.model.{key}");
                    t!(key.as_str()).into_owned()
                },
                str::to_owned,
            );
            (label, value.clone())
        })
        .collect();
    if scene.cut {
        rows.push((
            t!("preview.model.cut").into_owned(),
            t!("preview.model.cut_why").into_owned(),
        ));
    }
    rows
}

impl SceneView {
    pub(super) fn new(painter: Arc<Painter>, before: Option<PhotoInfo>) -> Self {
        let scene = painter.scene();
        let mut info = before.unwrap_or_default();
        // What the file's own summary said stays, unless the model says the same.
        let rows = facts(scene);
        info.extra
            .retain(|(key, _)| !rows.iter().any(|(k, _)| k == key));
        info.extra.splice(0..0, rows);
        Self {
            camera: Camera::fit(scene, 1.4, false),
            painter,
            shown: None,
            drawing: false,
            moves: 0,
            everything: false,
            untouched: true,
            drag: None,
            area: Rc::default(),
            info,
        }
    }

    pub(super) fn flat(&self) -> bool {
        self.painter.scene().flat
    }

    /// Lets go of its picture, from the graphics card too.
    pub(super) fn release(self, cx: &mut gpui::App) {
        if let Some(shown) = self.shown {
            crate::media::drop_image_later(shown.image, cx);
        }
    }

    fn aspect(&self) -> f64 {
        let size = self.area.get().size;
        f64::from(size.width / size.height.max(px(1.))).max(0.05)
    }

    /// A move of the mouse in parts of the picture's height.
    fn parts(&self, d: Point<Pixels>) -> (f64, f64) {
        let h = self.area.get().size.height.max(px(1.));
        (f64::from(d.x / h), f64::from(d.y / h))
    }

    /// Where the last picture goes while the next one is drawn: moved and stretched to what the
    /// camera sees now. As it is when the model was turned meanwhile.
    fn placed(&self, shown: &Shown, area: gpui::Size<Pixels>) -> Bounds<Pixels> {
        let whole = Bounds::new(Point::default(), area);
        let (was, now) = (&shown.camera, &self.camera);
        if was.yaw != now.yaw || was.pitch != now.pitch || shown.size.height <= px(0.) {
            return whole;
        }
        let scale = was.height / now.height;
        let (right, up, _) = now.axes();
        let along = |axis: [f64; 3]| -> f64 {
            (0..3)
                .map(|i| (was.target[i] - now.target[i]) * axis[i])
                .sum::<f64>()
                / now.height
        };
        let size = gpui::size(
            area.height * (shown.size.width / shown.size.height) * scale as f32,
            area.height * scale as f32,
        );
        // So far off it would say nothing, or be stretched beyond what can be drawn.
        if !(0.02..50.).contains(&scale) {
            return whole;
        }
        let middle = gpui::point(
            area.width / 2. + area.height * along(right) as f32,
            area.height / 2. - area.height * along(up) as f32,
        );
        Bounds::new(
            gpui::point(middle.x - size.width / 2., middle.y - size.height / 2.),
            size,
        )
    }
}

/// The ground a picture is drawn on.
fn ground(flat: bool, paper: bool) -> [[u8; 3]; 2] {
    match (flat, theme::is_dark()) {
        // A drawing on the dark ground its colors were picked on, or on paper.
        (true, _) if paper => [[252, 252, 250]; 2],
        (true, _) => [[33, 40, 48]; 2],
        (false, false) => [[238, 241, 246], [200, 208, 217]],
        (false, true) => [[58, 63, 70], [32, 35, 40]],
    }
}

impl PreviewPane {
    fn scene(&mut self) -> Option<&mut SceneView> {
        match self.preview.as_mut().map(|p| &mut p.body) {
            Some(PreviewBody::Scene(view)) => Some(view),
            _ => None,
        }
    }

    /// The model of the item on screen is read, or couldn't be.
    pub(in crate::explorer) fn handle_scene(
        &mut self,
        generation: u64,
        read: Result<Arc<Painter>, NoScene>,
        cx: &mut Context<Self>,
    ) {
        if generation != self.previewer.generation {
            return;
        }
        self.previewer.reading_scene = false;
        let Some(preview) = self.preview.as_mut() else {
            return;
        };
        match read {
            Ok(painter) => {
                let before = match &preview.body {
                    PreviewBody::Image { info, .. } => info.clone(),
                    _ => None,
                };
                let body = PreviewBody::Scene(Box::new(SceneView::new(painter, before)));
                if let PreviewBody::Image { image, .. } = std::mem::replace(&mut preview.body, body)
                {
                    crate::media::drop_image_later(image, cx);
                }
                self.release_leaving(cx);
            }
            // The file's own picture stays; why there is no more of it is said in the details.
            Err(no) => {
                if let PreviewBody::Image { info, .. } = &mut preview.body {
                    let why = match no {
                        NoScene::NeedsSketchUp => t!("preview.model.needs_sketchup"),
                        _ => t!("preview.model.unreadable"),
                    };
                    info.get_or_insert_default()
                        .extra
                        .push((t!("preview.model.in_3d").into_owned(), why.into_owned()));
                }
            }
        }
        cx.notify();
    }

    /// Draws the model again if what is on screen isn't what should be: a quick picture while it
    /// moves, a fine one when it rests. One picture at a time; the one that ends asks again.
    fn draw_scene(&mut self, scale: f32, cx: &mut Context<Self>) {
        let paper = self.previewer.paper;
        let Some(view) = self.scene() else { return };
        let size = view.area.get().size;
        if view.drawing || size.width < px(2.) || size.height < px(2.) {
            return;
        }
        if view.untouched {
            let (aspect, all) = (view.aspect(), view.everything);
            let painter = Arc::clone(&view.painter);
            view.camera.fit_again(painter.scene(), aspect, all);
        }
        let moving = view.moves > 0;
        let look = Look {
            ground: ground(view.flat(), paper),
            quick: moving,
        };
        if let Some(shown) = &view.shown
            && shown.camera == view.camera
            && shown.size == size
            && shown.look.ground == look.ground
            && (!shown.look.quick || look.quick)
        {
            return;
        }
        view.drawing = true;
        let (painter, camera) = (Arc::clone(&view.painter), view.camera);
        let (w, h) = (
            (f32::from(size.width) * scale).round() as u32,
            (f32::from(size.height) * scale).round() as u32,
        );
        let generation = self.previewer.generation;
        let drawn = cx.background_spawn(async move {
            let frame = painter.draw(&camera, w, h, look);
            crate::media::to_render_image(arke_core::thumbs::Thumbnail {
                width: frame.width,
                height: frame.height,
                rgba: frame.rgba,
            })
        });
        cx.spawn(async move |this, cx| {
            let image = drawn.await;
            let _ = this.update(cx, |this, cx| {
                let current = this.previewer.generation == generation;
                let Some(view) = this.scene().filter(|_| current) else {
                    if let Some(image) = image {
                        crate::media::drop_image_later(image, cx);
                    }
                    return;
                };
                view.drawing = false;
                if let Some(image) = image {
                    let new = Shown {
                        image,
                        camera,
                        size,
                        look,
                    };
                    if let Some(old) = view.shown.replace(new) {
                        crate::media::drop_image_later(old.image, cx);
                    }
                }
                cx.notify();
                this.draw_scene(scale, cx);
            });
        })
        .detach();
    }

    /// The camera moved: a quick picture now, and the fine one after a rest.
    fn scene_moved(&mut self, scale: f32, cx: &mut Context<Self>) {
        let Some(view) = self.scene() else { return };
        view.untouched = false;
        view.moves += 1;
        let moves = view.moves;
        let generation = self.previewer.generation;
        cx.notify();
        self.draw_scene(scale, cx);
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(REST).await;
            let _ = this.update(cx, |this, cx| {
                if this.previewer.generation != generation {
                    return;
                }
                if let Some(view) = this.scene().filter(|v| v.moves == moves) {
                    view.moves = 0;
                    this.draw_scene(scale, cx);
                }
            });
        })
        .detach();
    }

    /// Zooms the model by `notches` around `at` (a place in the window), or its middle.
    pub(super) fn zoom_scene(
        &mut self,
        at: Option<Point<Pixels>>,
        notches: f32,
        scale: f32,
        cx: &mut Context<Self>,
    ) {
        let Some(view) = self.scene() else { return };
        let (x, y) = at.map_or((0., 0.), |at| view.parts(at - view.area.get().center()));
        let painter = Arc::clone(&view.painter);
        let factor = f64::from(ZOOM_STEP).powf(f64::from(notches));
        view.camera.zoom(painter.scene(), factor, x, y);
        self.scene_moved(scale, cx);
    }

    /// The whole model again; asked once more, also what lies far off from it.
    pub(super) fn fit_scene(&mut self, scale: f32, cx: &mut Context<Self>) {
        let Some(view) = self.scene() else { return };
        view.everything = view.untouched && !view.everything;
        let (aspect, all) = (view.aspect(), view.everything);
        let painter = Arc::clone(&view.painter);
        view.camera.fit_again(painter.scene(), aspect, all);
        self.scene_moved(scale, cx);
        if let Some(view) = self.scene() {
            view.untouched = true;
        }
    }

    fn look_from(&mut self, from: From, scale: f32, cx: &mut Context<Self>) {
        let Some(view) = self.scene() else { return };
        let right = std::f64::consts::FRAC_PI_2;
        (view.camera.yaw, view.camera.pitch) = match from {
            From::Corner => (-35_f64.to_radians(), 28_f64.to_radians()),
            From::Top => (0., right),
            From::Front => (0., 0.),
            From::Left => (-right, 0.),
        };
        view.untouched = false;
        self.fit_scene(scale, cx);
    }

    fn scene_pressed(&mut self, e: &MouseDownEvent, window: &Window, cx: &mut Context<Self>) {
        if e.button == MouseButton::Left && e.click_count == 2 {
            if let Some(view) = self.scene() {
                view.drag = None;
            }
            self.fit_scene(window.scale_factor(), cx);
            return;
        }
        if let Some(view) = self.scene() {
            let turns = !view.flat() && e.button == MouseButton::Left && !e.modifiers.shift;
            view.drag = Some(Drag {
                button: e.button,
                last: e.position,
                turns,
            });
        }
    }

    fn scene_dragged(&mut self, e: &MouseMoveEvent, scale: f32, cx: &mut Context<Self>) -> bool {
        let Some(view) = self.scene() else {
            return false;
        };
        let Some(drag) = view.drag else { return false };
        if e.pressed_button != Some(drag.button) {
            view.drag = None;
            return false;
        }
        let (dx, dy) = view.parts(e.position - drag.last);
        if drag.turns {
            view.camera.turn(dx, dy);
        } else {
            view.camera.pan(dx, dy);
        }
        view.drag = Some(Drag {
            last: e.position,
            ..drag
        });
        self.scene_moved(scale, cx);
        true
    }

    /// The model as the pane (or Quick Look, `look`) shows it: its picture, which the mouse moves,
    /// and the buttons over it.
    pub(super) fn scene_view(
        &self,
        view: &SceneView,
        look: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let scale = window.scale_factor();
        // Behind Quick Look the pane only shows the picture there is.
        let live = look == self.props.look_open;
        let area = view.area.get().size;
        let flat = view.flat();
        let ground = ground(flat, self.previewer.paper);
        let picture = view.shown.as_ref().map(|shown| {
            let at = if live {
                view.placed(shown, area)
            } else {
                Bounds::new(Point::default(), area)
            };
            img(Arc::clone(&shown.image))
                .absolute()
                .left(at.origin.x)
                .top(at.origin.y)
                .w(at.size.width)
                .h(at.size.height)
        });
        let entity = cx.entity();
        let measured = Rc::clone(&view.area);
        let held = view.drag.is_some();
        let measure = canvas(
            move |bounds, _, _| bounds,
            move |_, bounds, window, cx| {
                if !live {
                    return;
                }
                if measured.replace(bounds).size != bounds.size {
                    let entity = entity.clone();
                    cx.defer(move |cx| {
                        entity.update(cx, |this, cx| {
                            this.draw_scene(scale, cx);
                            cx.notify();
                        });
                    });
                }
                if !held {
                    return;
                }
                // A drag goes on outside the frame it began in.
                let moved = entity.clone();
                window.on_mouse_event(move |e: &MouseMoveEvent, phase, _, cx| {
                    if phase == DispatchPhase::Capture
                        && moved.update(cx, |this, cx| this.scene_dragged(e, scale, cx))
                    {
                        cx.stop_propagation();
                    }
                });
                let entity = entity.clone();
                window.on_mouse_event(move |_: &MouseUpEvent, phase, _, cx| {
                    if phase == DispatchPhase::Capture {
                        entity.update(cx, |this, cx| {
                            if let Some(view) = this.scene() {
                                view.drag = None;
                                cx.notify();
                            }
                        });
                    }
                });
            },
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full();
        let press =
            |this: &mut Self, e: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>| {
                this.scene_pressed(e, window, cx);
                cx.notify();
                cx.stop_propagation();
            };
        div()
            .relative()
            .size_full()
            .child(
                div()
                    .id(if look { "ql-scene" } else { "pane-scene" })
                    .debug_selector(move || if look { "ql-scene" } else { "pane-scene" }.to_owned())
                    .relative()
                    .size_full()
                    .overflow_hidden()
                    .when(!look, |d| d.rounded(theme::r_8()))
                    .bg(color(ground[1]))
                    .cursor(if held {
                        gpui::CursorStyle::ClosedHand
                    } else {
                        gpui::CursorStyle::OpenHand
                    })
                    .child(measure)
                    .children(picture)
                    .on_mouse_down(MouseButton::Left, cx.listener(press))
                    .on_mouse_down(MouseButton::Middle, cx.listener(press))
                    .on_mouse_down(MouseButton::Right, cx.listener(press))
                    .on_scroll(cx.listener(|this, e: &ScrollEvent, window, cx| {
                        let line = theme::scaled_px(20.);
                        let notches = wheel_notches(e.delta.pixel_delta(line).y, line);
                        this.zoom_scene(Some(e.position), notches, window.scale_factor(), cx);
                        cx.stop_propagation();
                    })),
            )
            .child(self.scene_buttons(flat, look, area.width, cx))
            .into_any_element()
    }

    /// The buttons over a model: the whole of it, the sides to look from; over a drawing, its
    /// ground. In a narrow pane the sides don't fit.
    fn scene_buttons(
        &self,
        flat: bool,
        look: bool,
        width: Pixels,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let fit = quiet_button(
            if look {
                "ql-scene-fit"
            } else {
                "pane-scene-fit"
            },
            crate::assets::Icon::Fullscreen,
            true,
            t!("preview.model.fit"),
            cx.listener(|this, _: &ClickEvent, window, cx| {
                this.fit_scene(window.scale_factor(), cx);
            }),
        );
        let pill = div().id("scene-buttons").child(fit);
        if flat {
            return floating(
                pill.child(quiet_button(
                    if look {
                        "ql-scene-paper"
                    } else {
                        "pane-scene-paper"
                    },
                    crate::assets::Icon::Sun,
                    true,
                    t!("preview.model.ground"),
                    cx.listener(|this, _: &ClickEvent, window, cx| {
                        this.previewer.paper = !this.previewer.paper;
                        this.draw_scene(window.scale_factor(), cx);
                        cx.notify();
                    }),
                )),
                true,
            );
        }
        if !look && width < theme::scaled_px(270.) {
            return floating(pill, true);
        }
        let sides = [
            (
                "scene-corner",
                From::Corner,
                t!("preview.model.from_corner"),
            ),
            ("scene-top", From::Top, t!("preview.model.from_top")),
            ("scene-front", From::Front, t!("preview.model.from_front")),
            ("scene-left", From::Left, t!("preview.model.from_left")),
        ];
        floating(
            pill.children(sides.map(|(id, from, name)| {
                let name = SharedString::from(name.into_owned());
                side_button(id, name).on_click(cx.listener(
                    move |this, _: &ClickEvent, window, cx| {
                        this.look_from(from, window.scale_factor(), cx);
                    },
                ))
            })),
            true,
        )
    }

    /// "Reading the model", over the picture the file carries.
    pub(super) fn reading_note(&self, preview: &Preview) -> Option<AnyElement> {
        (self.previewer.reading_scene && matches!(preview.body, PreviewBody::Image { .. })).then(
            || {
                floating(
                    div().id("scene-reading").child(
                        div()
                            .px(theme::s_12())
                            .child(t!("preview.model.reading").to_string()),
                    ),
                    false,
                )
            },
        )
    }
}

fn color([r, g, b]: [u8; 3]) -> gpui::Rgba {
    let part = |c: u8| f32::from(c) / 255.;
    gpui::Rgba {
        r: part(r),
        g: part(g),
        b: part(b),
        a: 1.,
    }
}

/// A side's name as a button.
fn side_button(id: &'static str, name: SharedString) -> gpui::Stateful<gpui::Div> {
    use crate::a11y::A11yExt as _;
    div()
        .id(id)
        .a11y_button(name.clone())
        .h(theme::h_ctl())
        .px(theme::s_8())
        .flex()
        .items_center()
        .rounded(theme::R_FULL)
        .cursor_pointer()
        .hover(|s| s.bg(theme::wash_strong()).text_color(theme::text()))
        .child(name)
}
