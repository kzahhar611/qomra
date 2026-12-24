//! Which part of the screen a click's picture shows and which parts of it are covered. Plain geometry in screen pixels, so that the
//! rule that keeps an ignored program out of a picture is tested without Windows.

use crate::doc::{Area, Picture};

/// A picture smaller than this a side (a click on the taskbar, a tooltip) shows its surroundings too.
const LEAST: f32 = 360.;

/// The part of `screen` (the clicked monitor) to keep: the clicked window, with the window in front when it belongs to the same
/// program (a menu is a window of its own: alone it would not say where it was opened).
pub fn part(at: (i32, i32), clicked: Option<Area>, front: Option<Area>, screen: Area) -> Area {
    let mut a = clicked.and_then(|c| c.overlap(&screen)).unwrap_or(screen);
    if let Some(f) = front.and_then(|f| f.overlap(&screen)) {
        let (r, b) = (a.right().max(f.right()), a.bottom().max(f.bottom()));
        (a.x, a.y) = (a.x.min(f.x), a.y.min(f.y));
        (a.w, a.h) = (r - a.x, b - a.y);
    }
    let widen = |from: f32, len: f32, at: f32, lo: f32, size: f32| {
        if len >= LEAST.min(size) {
            return (from, len);
        }
        let len = (LEAST * 2.).min(size);
        ((at - len / 2.).clamp(lo, lo + size - len), len)
    };
    (a.x, a.w) = widen(a.x, a.w, at.0 as f32, screen.x, screen.w);
    (a.y, a.h) = widen(a.y, a.h, at.1 as f32, screen.y, screen.h);
    a
}

/// `a` without `hole`, as up to four rectangles.
fn without(a: Area, hole: &Area) -> Vec<Area> {
    let Some(h) = a.overlap(hole) else { return vec![a] };
    [
        Area::new(a.x, a.y, a.w, h.y - a.y),
        Area::new(a.x, h.bottom(), a.w, a.bottom() - h.bottom()),
        Area::new(a.x, h.y, h.x - a.x, h.h),
        Area::new(h.right(), h.y, a.right() - h.right(), h.h),
    ]
    .into_iter()
    .filter(|r| r.w > 0. && r.h > 0.)
    .collect()
}

pub struct Window {
    pub at: Area,
    pub ignored: bool,
    /// Known to be opaque and really in front of what it stands on: the clicked window and the one in the foreground. Nothing else
    /// is trusted to hide an ignored program (a see-through overlay would not).
    pub solid: bool,
}

/// Where ignored programs may be seen in `area`. `windows`: topmost first.
pub fn ignored_parts(windows: &[Window], area: Area) -> Vec<Area> {
    let mut out = Vec::new();
    for (i, w) in windows.iter().enumerate().filter(|(_, w)| w.ignored) {
        let mut parts: Vec<Area> = w.at.overlap(&area).into_iter().collect();
        for above in windows[..i].iter().filter(|a| a.solid) {
            parts = parts.into_iter().flat_map(|p| without(p, &above.at)).collect();
        }
        out.extend(parts);
    }
    out
}

/// Paints `areas` (in the picture's own pixels) over for good, a little more than they are.
pub fn cover(p: &mut Picture, areas: &[Area]) {
    for a in areas {
        let Some((x, y, w, h)) = a.grown(2.).pixels(p.w, p.h) else { continue };
        for j in y..y + h {
            let from = ((j * p.w + x) * 4) as usize;
            for px in p.rgba[from..from + w as usize * 4].chunks_exact_mut(4) {
                px.copy_from_slice(&[0x3A, 0x44, 0x4B, 255]);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCREEN: Area = Area { x: 0., y: 0., w: 1920., h: 1080. };

    #[test]
    fn a_menu_is_shown_with_the_window_it_belongs_to() {
        let menu = Area::new(300., 200., 180., 400.);
        let window = Area::new(100., 100., 800., 600.);
        assert_eq!(part((350, 250), Some(menu), Some(window), SCREEN), window);
        assert_eq!(part((350, 250), Some(window), None, SCREEN), window);
    }

    #[test]
    fn a_picture_stays_on_the_monitor_and_a_thin_window_shows_what_is_around_it() {
        let half_out = Area::new(1700., 100., 800., 600.);
        let a = part((1800, 300), Some(half_out), None, SCREEN);
        assert!(a.right() <= 1920. && a.w >= LEAST);
        let taskbar = Area::new(0., 1040., 1920., 40.);
        let a = part((900, 1060), Some(taskbar), None, SCREEN);
        assert_eq!((a.w, a.h, a.bottom()), (1920., 720., 1080.));
        assert_eq!(part((5, 5), None, None, SCREEN), SCREEN);
        let left = Area::new(-1280., 0., 1280., 1024.);
        let a = part((-1270, 10), Some(Area::new(-1280., 0., 50., 50.)), None, left);
        assert!(a.x >= -1280. && a.right() <= 0.);
    }

    #[test]
    fn an_ignored_program_is_covered_where_it_can_be_seen() {
        let area = Area::new(0., 0., 100., 100.);
        let w = |x, y, w, h, ignored, solid| Window { at: Area::new(x, y, w, h), ignored, solid };
        // on top: all of it
        assert_eq!(ignored_parts(&[w(10., 10., 20., 20., true, false), w(0., 0., 100., 100., false, true)], area), [Area::new(10., 10., 20., 20.)]);
        // behind the clicked window: what sticks out
        assert_eq!(ignored_parts(&[w(0., 0., 50., 100., false, true), w(40., 10., 20., 20., true, false)], area), [Area::new(50., 10., 10., 20.)]);
        // wholly behind it: nothing
        assert!(ignored_parts(&[w(0., 0., 100., 100., false, true), w(40., 10., 20., 20., true, false)], area).is_empty());
        // behind a window that may be see-through: covered all the same
        assert_eq!(ignored_parts(&[w(0., 0., 100., 100., false, false), w(40., 10., 20., 20., true, false)], area).len(), 1);
        // outside the picture
        assert!(ignored_parts(&[w(200., 10., 20., 20., true, false)], area).is_empty());
    }

    #[test]
    fn a_hole_in_the_middle_leaves_four_sides_and_the_whole_area() {
        let r = without(Area::new(0., 0., 30., 30.), &Area::new(10., 10., 10., 10.));
        assert_eq!(r.len(), 4);
        assert_eq!(r.iter().map(|r| r.w * r.h).sum::<f32>(), 800.);
    }

    #[test]
    fn a_covered_part_is_one_colour_to_its_edges() {
        let mut p = Picture::new(20, 20, (0..1600).map(|i| i as u8).collect()).unwrap();
        cover(&mut p, &[Area::new(5.5, 5.5, 5., 5.), Area::new(-9., -9., 2., 2.)]);
        let at = |x: usize, y: usize| &p.rgba[(y * 20 + x) * 4..(y * 20 + x) * 4 + 3];
        assert_eq!(at(3, 3), [0x3A, 0x44, 0x4B]);
        assert_eq!(at(12, 12), [0x3A, 0x44, 0x4B]);
        assert_ne!(at(14, 14), [0x3A, 0x44, 0x4B]);
    }
}
