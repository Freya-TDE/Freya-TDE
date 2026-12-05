//! Arranging the IDE windows on the main window's screen, without UI:
//! "maximizing" the main window (full width, same height, tool windows to
//! the screen edges, designer and code editor in the space between) and
//! snapping designer and code editor between the main window and the
//! messages window. All rectangles are visible window frames on the screen
//! (title bar included), as RUF's `window_frame` reports them.
//!
//! *Fenster auf dem Bildschirm des Hauptfensters anordnen.*

use ruf::Rect;

/// What the arrangement knows about the windows on the main window's screen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Screen {
    /// Work area of the screen (without task bar, dock, panels).
    pub work: Rect,
    pub main: Rect,
    /// Designer and code editor (visible, on this screen).
    pub center: Vec<(String, Rect)>,
    /// The messages window, if visible on this screen.
    pub messages: Option<Rect>,
    /// Height the messages window needs (frame), e.g. for 7 terminal lines.
    pub messages_height: i32,
    /// The other visible tool windows on this screen.
    pub tools: Vec<(String, Rect)>,
}

/// Where the windows go (only those that move).
pub type Places = Vec<(String, Rect)>;

/// Name of the main window and the messages window in [`Places`].
pub const MAIN: &str = "main";
pub const MESSAGES: &str = "messages";

/// The main window "maximized": full width at the top of the work area,
/// height kept. Tool windows left of the designer/code area go to the left
/// edge, those right of it to the right edge (each side keeps its own
/// arrangement). Messages sit at the bottom of the work area, as wide as the
/// free middle; designer and code editor fill the middle between the main
/// window and the messages, keeping their positions relative to each other.
pub fn maximize_main(screen: &Screen) -> Places {
    let work = screen.work;
    let main = Rect::new(work.x, work.y, work.width, screen.main.height);
    let mut places: Places = vec![(MAIN.into(), main)];

    let (left, right) = split_tools(screen);
    let shift = |tools: &[(String, Rect)], dx: i32, places: &mut Places| {
        for (name, r) in tools {
            places.push((name.clone(), Rect::new(r.x + dx, r.y, r.width, r.height)));
        }
    };
    let left_edge = left.iter().map(|(_, r)| r.x).min();
    if let Some(edge) = left_edge {
        shift(&left, work.x - edge, &mut places);
    }
    let right_edge = right.iter().map(|(_, r)| r.x + r.width).max();
    if let Some(edge) = right_edge {
        shift(&right, work.x + work.width - edge, &mut places);
    }
    // Der freie Mittelbereich zwischen den Spalten.
    let moved = |tools: &[(String, Rect)]| -> Vec<Rect> {
        tools
            .iter()
            .filter_map(|(n, _)| places.iter().find(|(p, _)| p == n).map(|(_, r)| *r))
            .collect()
    };
    let span_left = moved(&left)
        .iter()
        .map(|r| r.x + r.width)
        .max()
        .unwrap_or(work.x);
    let span_right = moved(&right)
        .iter()
        .map(|r| r.x)
        .min()
        .unwrap_or(work.x + work.width);
    places.extend(fit_center(
        screen,
        main.y + main.height,
        Some((span_left, span_right.max(span_left + 1))),
    ));
    places
}

/// Snaps designer and code editor between the main window's bottom edge and
/// the messages window, which goes to the bottom of the work area with its
/// needed height (only vertically; nothing moves sideways).
pub fn snap(screen: &Screen) -> Places {
    fit_center(screen, screen.main.y + screen.main.height, None)
}

/// Tool windows left and right of the designer/code area (by their centres).
fn split_tools(screen: &Screen) -> (Places, Places) {
    let middle = bounds(screen.center.iter().map(|(_, r)| *r))
        .map(|b| b.x + b.width / 2)
        .unwrap_or(screen.main.x + screen.main.width / 2);
    screen
        .tools
        .iter()
        .cloned()
        .partition(|(_, r)| r.x + r.width / 2 < middle)
}

/// Messages at the bottom, designer and code editor between `top` and the
/// messages. `span` = left and right edge of the middle (`None`: keep the
/// horizontal positions).
fn fit_center(screen: &Screen, top: i32, span: Option<(i32, i32)>) -> Places {
    let work = screen.work;
    let bottom_edge = work.y + work.height;
    let mut places = Places::new();
    let center = bounds(screen.center.iter().map(|(_, r)| *r));
    let messages = screen.messages.map(|m| {
        let height = screen.messages_height.clamp(1, (bottom_edge - top).max(1));
        let (x, width) = match (span, center) {
            (Some((l, r)), _) => (l, r - l),
            (None, Some(c)) => (c.x, c.width),
            (None, None) => (m.x, m.width),
        };
        Rect::new(x, bottom_edge - height, width, height)
    });
    if let Some(m) = messages {
        places.push((MESSAGES.into(), m));
    }
    let bottom = messages.map_or(bottom_edge, |m| m.y);
    let Some(from) = center else {
        return places;
    };
    let to = match span {
        Some((l, r)) => Rect::new(l, top, r - l, (bottom - top).max(1)),
        None => Rect::new(from.x, top, from.width, (bottom - top).max(1)),
    };
    for (name, r) in &screen.center {
        places.push((name.clone(), map_into(*r, from, to)));
    }
    places
}

/// `r` (inside `from`) at the same relative place inside `to`.
fn map_into(r: Rect, from: Rect, to: Rect) -> Rect {
    let scale = |v: i32, origin: i32, size: i32, new_origin: i32, new_size: i32| {
        if size <= 0 {
            new_origin
        } else {
            new_origin + ((i64::from(v - origin) * i64::from(new_size)) / i64::from(size)) as i32
        }
    };
    let x0 = scale(r.x, from.x, from.width, to.x, to.width);
    let y0 = scale(r.y, from.y, from.height, to.y, to.height);
    let x1 = scale(r.x + r.width, from.x, from.width, to.x, to.width);
    let y1 = scale(r.y + r.height, from.y, from.height, to.y, to.height);
    Rect::new(x0, y0, (x1 - x0).max(1), (y1 - y0).max(1))
}

/// The smallest rectangle around all of them.
fn bounds(rects: impl Iterator<Item = Rect>) -> Option<Rect> {
    rects.fold(None, |acc: Option<Rect>, r| {
        Some(match acc {
            None => r,
            Some(a) => {
                let (x0, y0) = (a.x.min(r.x), a.y.min(r.y));
                let x1 = (a.x + a.width).max(r.x + r.width);
                let y1 = (a.y + a.height).max(r.y + r.height);
                Rect::new(x0, y0, x1 - x0, y1 - y0)
            }
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn place(places: &Places, name: &str) -> Rect {
        places
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, r)| *r)
            .unwrap_or_else(|| panic!("{name} fehlt in {places:?}"))
    }

    /// The user's standard arrangement on a 1920×1080 screen with a 40 px
    /// task bar (visible frames).
    fn screen() -> Screen {
        Screen {
            work: Rect::new(0, 0, 1920, 1040),
            main: Rect::new(0, 0, 1423, 236),
            center: vec![
                ("code".into(), Rect::new(283, 222, 820, 466)),
                ("designer".into(), Rect::new(320, 287, 800, 466)),
            ],
            messages: Some(Rect::new(282, 762, 1145, 282)),
            messages_height: 250,
            tools: vec![
                ("structure".into(), Rect::new(0, 223, 280, 259)),
                ("inspector".into(), Rect::new(0, 487, 280, 359)),
                ("project".into(), Rect::new(1123, 222, 300, 369)),
            ],
        }
    }

    #[test]
    fn maximizing_spreads_the_columns_and_fills_the_middle() {
        let s = screen();
        let places = maximize_main(&s);
        assert_eq!(place(&places, MAIN), Rect::new(0, 0, 1920, 236));
        // Links bleibt links, rechts wandert an den Rand.
        assert_eq!(place(&places, "structure").x, 0);
        assert_eq!(place(&places, "inspector").x, 0);
        let project = place(&places, "project");
        assert_eq!(project.x + project.width, 1920);
        assert_eq!(project.y, 222);
        // Meldungen unten, so breit wie die Mitte.
        let messages = place(&places, MESSAGES);
        assert_eq!(messages, Rect::new(280, 1040 - 250, 1620 - 280, 250));
        // Designer und Code: unter dem Hauptfenster bis zu den Meldungen.
        let designer = place(&places, "designer");
        let code = place(&places, "code");
        let top = code.y.min(designer.y);
        let bottom = (code.y + code.height).max(designer.y + designer.height);
        assert_eq!(top, 236);
        assert_eq!(bottom, messages.y);
        assert_eq!(code.x.min(designer.x), 280);
        assert_eq!((code.x + code.width).max(designer.x + designer.width), 1620);
        // Der Versatz bleibt erhalten: Code links oben, Designer rechts unten.
        assert!(code.x < designer.x && code.y < designer.y);
    }

    #[test]
    fn snapping_only_moves_vertically() {
        let s = screen();
        let places = snap(&s);
        assert!(places.iter().all(|(n, _)| n != MAIN && n != "project"));
        let messages = place(&places, MESSAGES);
        assert_eq!(messages.y + messages.height, 1040);
        assert_eq!(messages.height, 250);
        let designer = place(&places, "designer");
        let code = place(&places, "code");
        assert_eq!(code.y.min(designer.y), 236);
        assert_eq!(
            (code.y + code.height).max(designer.y + designer.height),
            messages.y
        );
        // Waagerecht wie vorher.
        assert_eq!(code.x.min(designer.x), 283);
        assert_eq!((code.x + code.width).max(designer.x + designer.width), 1120);
        assert_eq!((messages.x, messages.width), (283, 1120 - 283));
    }

    #[test]
    fn without_messages_or_tools() {
        let mut s = screen();
        s.messages = None;
        s.tools.clear();
        let places = maximize_main(&s);
        assert!(places.iter().all(|(n, _)| n != MESSAGES));
        let designer = place(&places, "designer");
        let code = place(&places, "code");
        assert_eq!(
            (code.y + code.height).max(designer.y + designer.height),
            1040
        );
        assert_eq!(code.x.min(designer.x), 0);
        assert_eq!((code.x + code.width).max(designer.x + designer.width), 1920);
    }
}
