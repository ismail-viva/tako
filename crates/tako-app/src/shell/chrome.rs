//! The window's own chrome, drawn the same on every OS: traffic lights where the OS has none
//! (Linux and Windows) with their hover glyphs, the drag area, and resize edges for client-drawn windows on Linux.

use gpui::{
    AnyElement, CursorStyle, FontWeight, InteractiveElement, IntoElement, MouseButton,
    ParentElement as _, ResizeEdge, StatefulInteractiveElement as _, Styled as _, Window,
    WindowControlArea, div, px, rgb,
};

/// Whether the OS draws the traffic lights itself (macOS).
pub(crate) const NATIVE_LIGHTS: bool = cfg!(target_os = "macos");

/// Makes `d` move the window when dragged: the OS's hit-test on macOS and Windows, a window
/// move on Linux, where the window draws its own frame.
///
/// On Linux the move starts only once the pointer moves with the button held, so a plain click
/// never asks the compositor to move the window. A tiling compositor (Hyprland, Sway) takes a
/// move request on a tiled window as a drag out of the layout and re-tiles, which shows as a
/// flicker. Buttons inside the area use [`no_drag`] so a press on them, or a double click
/// (zoom), stays theirs.
pub(crate) fn drag(d: gpui::Stateful<gpui::Div>) -> gpui::Stateful<gpui::Div> {
    d.window_control_area(WindowControlArea::Drag)
        .when_linux(|d| {
            d.on_mouse_down(MouseButton::Left, |e, window, _| {
                if e.click_count >= 2 {
                    PRESSED.set(false);
                    gesture(window, Gesture::Zoom);
                } else {
                    PRESSED.set(true);
                }
            })
            .on_mouse_move(|e, window, _| {
                if e.pressed_button == Some(MouseButton::Left) && PRESSED.replace(false) {
                    gesture(window, Gesture::Move);
                }
            })
            .on_mouse_up(MouseButton::Left, |_, _, _| PRESSED.set(false))
            .on_mouse_up_out(MouseButton::Left, |_, _, _| PRESSED.set(false))
        })
}

/// Keeps a left press on `e`, a control inside a [`drag`] area, from moving or zooming the
/// window. Its own click still fires.
pub(crate) fn no_drag<E: InteractiveElement>(e: E) -> E {
    e.on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
}

thread_local! {
    /// A left press landed on a drag area itself and the window hasn't moved yet.
    static PRESSED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// What a drag area asks of the window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Gesture {
    /// The compositor's interactive move.
    Move,
    /// Maximise or restore (a double click).
    Zoom,
}

#[cfg(not(test))]
fn gesture(window: &mut Window, g: Gesture) {
    match g {
        Gesture::Move => window.start_window_move(),
        Gesture::Zoom => window.zoom_window(),
    }
}

/// Tests record the gestures instead: the test window can't move or zoom.
#[cfg(test)]
fn gesture(_: &mut Window, g: Gesture) {
    GESTURES.with_borrow_mut(|v| v.push(g));
}

#[cfg(test)]
thread_local! {
    pub(crate) static GESTURES: std::cell::RefCell<Vec<Gesture>> =
        const { std::cell::RefCell::new(Vec::new()) };
}

trait WhenLinux: Sized {
    fn when_linux(self, f: impl FnOnce(Self) -> Self) -> Self {
        if cfg!(any(target_os = "linux", target_os = "freebsd")) {
            f(self)
        } else {
            self
        }
    }
}

impl<T> WhenLinux for T {}

/// The three window buttons as macOS draws them: close, minimise, zoom. Hovering any of them
/// shows what each does (×, −, +), as on macOS. `None` on macOS, which draws its own at the
/// same spot.
pub(crate) fn traffic_lights(id: &'static str) -> Option<AnyElement> {
    if NATIVE_LIGHTS {
        return None;
    }
    let light = |name: &'static str, fill: u32, glyph: &'static str, area: WindowControlArea| {
        no_drag(div().id(name))
            .debug_selector(move || name.to_owned())
            .size(px(12.0))
            .flex()
            .items_center()
            .justify_center()
            .rounded_full()
            .bg(rgb(fill))
            .border_1()
            .border_color(gpui::hsla(0.0, 0.0, 0.0, 0.12))
            .cursor(CursorStyle::PointingHand)
            .window_control_area(area)
            .child(
                // An id, so the glyph redraws when the pointer enters or leaves the group.
                div()
                    .id(gpui::ElementId::Name(gpui::SharedString::from(format!(
                        "{name}-glyph"
                    ))))
                    .text_size(px(10.0))
                    .line_height(px(10.0))
                    .font_weight(FontWeight::BOLD)
                    .text_color(gpui::hsla(0.0, 0.0, 0.0, 0.0))
                    .group_hover(LIGHTS_GROUP, |s| {
                        s.text_color(gpui::hsla(0.0, 0.0, 0.0, 0.55))
                    })
                    .child(glyph),
            )
    };
    Some(
        div()
            .id(id)
            .group(LIGHTS_GROUP)
            .flex()
            .flex_row()
            .items_center()
            .gap(px(8.0))
            .child(
                light("tl-close", 0x00FF_5F57, "×", WindowControlArea::Close)
                    .on_click(|_, window, _| window.remove_window()),
            )
            .child(
                light("tl-min", 0x00FE_BC2E, "−", WindowControlArea::Min)
                    .on_click(|_, window, _| window.minimize_window()),
            )
            .child(
                light("tl-zoom", 0x0028_C840, "+", WindowControlArea::Max)
                    .on_click(|_, window, _| window.zoom_window()),
            )
            .into_any_element(),
    )
}

/// The hover group of the window buttons.
const LIGHTS_GROUP: &str = "traffic-lights";

/// Thin handles on the window's edges that resize it, for a window that draws its own frame
/// (Linux). Empty elsewhere.
pub(crate) fn resize_edges(window: &Window) -> Vec<AnyElement> {
    if !matches!(
        window.window_decorations(),
        gpui::Decorations::Client { .. }
    ) || window.is_maximized()
    {
        return Vec::new();
    }
    const E: f32 = 5.0;
    let edge = |id: &'static str, edge: ResizeEdge, cursor: CursorStyle| {
        div().id(id).absolute().cursor(cursor).on_mouse_down(
            MouseButton::Left,
            move |_, window, cx| {
                cx.stop_propagation();
                window.start_window_resize(edge);
            },
        )
    };
    vec![
        edge("rz-t", ResizeEdge::Top, CursorStyle::ResizeUpDown)
            .top_0()
            .left(px(E))
            .right(px(E))
            .h(px(E))
            .into_any_element(),
        edge("rz-b", ResizeEdge::Bottom, CursorStyle::ResizeUpDown)
            .bottom_0()
            .left(px(E))
            .right(px(E))
            .h(px(E))
            .into_any_element(),
        edge("rz-l", ResizeEdge::Left, CursorStyle::ResizeLeftRight)
            .left_0()
            .top(px(E))
            .bottom(px(E))
            .w(px(E))
            .into_any_element(),
        edge("rz-r", ResizeEdge::Right, CursorStyle::ResizeLeftRight)
            .right_0()
            .top(px(E))
            .bottom(px(E))
            .w(px(E))
            .into_any_element(),
        edge(
            "rz-tl",
            ResizeEdge::TopLeft,
            CursorStyle::ResizeUpLeftDownRight,
        )
        .top_0()
        .left_0()
        .size(px(E))
        .into_any_element(),
        edge(
            "rz-tr",
            ResizeEdge::TopRight,
            CursorStyle::ResizeUpRightDownLeft,
        )
        .top_0()
        .right_0()
        .size(px(E))
        .into_any_element(),
        edge(
            "rz-bl",
            ResizeEdge::BottomLeft,
            CursorStyle::ResizeUpRightDownLeft,
        )
        .bottom_0()
        .left_0()
        .size(px(E))
        .into_any_element(),
        edge(
            "rz-br",
            ResizeEdge::BottomRight,
            CursorStyle::ResizeUpLeftDownRight,
        )
        .bottom_0()
        .right_0()
        .size(px(E))
        .into_any_element(),
    ]
}

/// Whether the window is see-through behind the sidebar and title bar (macOS blur, Windows
/// Mica). Linux has no blur, so it stays opaque there.
pub(crate) const GLASS: bool = cfg!(any(target_os = "macos", target_os = "windows"));

/// `c` at the design's glass opacity where the window is see-through, else opaque.
pub(crate) fn glass(c: gpui::Rgba, alpha: f32) -> gpui::Hsla {
    let mut h = crate::components::hsla(c);
    if GLASS {
        h.a *= alpha;
    }
    h
}
