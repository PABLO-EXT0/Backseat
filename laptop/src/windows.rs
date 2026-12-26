//! The window under the pointer, as Hyprland tells it, so the phone can zoom
//! to it. Only the first screen, the one that is captured.

use serde::Deserialize;

use crate::desktop::Rect;

#[derive(Deserialize)]
struct Monitor {
    id: i64,
    x: f64,
    y: f64,
    width: f64,
    height: f64,
    scale: f64,
    #[serde(rename = "activeWorkspace")]
    active: Workspace,
    #[serde(rename = "specialWorkspace")]
    special: Workspace,
}

#[derive(Deserialize)]
struct Workspace {
    id: i64,
}

#[derive(Deserialize)]
struct Window {
    at: [f64; 2],
    size: [f64; 2],
    mapped: bool,
    hidden: bool,
    floating: bool,
    workspace: Workspace,
    #[serde(rename = "focusHistoryID")]
    focus: i64,
}

#[derive(Deserialize)]
struct Cursor {
    x: f64,
    y: f64,
}

/// `run` is `hyprctl -j <what>`. The answer is in parts of the screen, 0 to 1.
pub fn under_pointer(run: impl Fn(&str) -> Option<String>) -> Option<Rect> {
    let monitors: Vec<Monitor> = serde_json::from_str(&run("monitors")?).ok()?;
    let screen = monitors.iter().find(|m| m.id == 0).or(monitors.first())?;
    let windows: Vec<Window> = serde_json::from_str(&run("clients")?).ok()?;
    let pointer: Cursor = serde_json::from_str(&run("cursorpos")?).ok()?;
    // A shown special workspace (the Scratch one) lies over the ordinary one.
    let layer = |w: &Window| match w.workspace.id {
        id if screen.special.id != 0 && id == screen.special.id => Some(0),
        id if id == screen.active.id => Some(1),
        _ => None,
    };
    let window = windows
        .iter()
        .filter(|w| w.mapped && !w.hidden)
        .filter(|w| {
            (w.at[0]..w.at[0] + w.size[0]).contains(&pointer.x)
                && (w.at[1]..w.at[1] + w.size[1]).contains(&pointer.y)
        })
        .filter_map(|w| Some(((layer(w)?, !w.floating, w.focus), w)))
        .min_by_key(|(order, _)| *order)?
        .1;
    let (wide, high) = (screen.width / screen.scale, screen.height / screen.scale);
    let left = ((window.at[0] - screen.x) / wide).clamp(0.0, 1.0);
    let top = ((window.at[1] - screen.y) / high).clamp(0.0, 1.0);
    let right = ((window.at[0] + window.size[0] - screen.x) / wide).clamp(0.0, 1.0);
    let bottom = ((window.at[1] + window.size[1] - screen.y) / high).clamp(0.0, 1.0);
    Some(Rect {
        x: left,
        y: top,
        width: right - left,
        height: bottom - top,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn answer(what: &str) -> Option<String> {
        Some(
            match what {
                "monitors" => {
                    r#"[{"id":0,"x":0,"y":0,"width":2560,"height":1600,"scale":1.6,
                "activeWorkspace":{"id":2},"specialWorkspace":{"id":0}}]"#
                }
                "clients" => {
                    r#"[
                {"at":[0,0],"size":[1600,1000],"mapped":true,"hidden":false,"floating":false,
                 "workspace":{"id":2},"focusHistoryID":0},
                {"at":[400,250],"size":[800,500],"mapped":true,"hidden":false,"floating":true,
                 "workspace":{"id":2},"focusHistoryID":1},
                {"at":[0,0],"size":[1600,1000],"mapped":true,"hidden":false,"floating":false,
                 "workspace":{"id":3},"focusHistoryID":2}]"#
                }
                _ => r#"{"x":500,"y":300}"#,
            }
            .into(),
        )
    }

    #[test]
    fn a_floating_window_is_on_top() {
        let rect = under_pointer(answer).unwrap();
        assert_eq!(
            (rect.x, rect.y, rect.width, rect.height),
            (0.25, 0.25, 0.5, 0.5)
        );
    }
}
