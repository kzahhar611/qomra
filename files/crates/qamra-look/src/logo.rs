//! The colours of a logo, from its pixels.

use std::collections::HashMap;

use crate::color::Rgb;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Found {
    pub color: Rgb,
    /// Its part of the drawn pixels, 0 to 1.
    pub share: f64,
}

/// Two shades closer than this are one colour of the logo (a gradient, the soft edge of a line).
const SAME: f64 = 70.;
/// A colour with less than this part of the picture is an edge or noise.
const LEAST: f64 = 0.012;

/// The main colours of straight RGBA pixels, the largest first; white, grey and black after the real colours. At most `most`.
/// A white or black sheet behind the logo (the colour of its corners) is not one of its colours.
pub fn colors(rgba: &[u8], width: usize, most: usize) -> Vec<Found> {
    let px = |i: usize| rgba.get(i * 4..i * 4 + 4);
    let n = rgba.len() / 4;
    if n == 0 || width == 0 {
        return Vec::new();
    }
    let sheet = {
        let h = n / width;
        let corners: Vec<&[u8]> = [0, width - 1, (h.max(1) - 1) * width, n - 1].into_iter().filter_map(px).collect();
        let first = corners[0];
        let c = Rgb(first[0], first[1], first[2]);
        (corners.iter().all(|p| p[3] > 250 && Rgb(p[0], p[1], p[2]).distance(c) < 12.) && c.chroma() < 0.08).then_some(c)
    };
    // boxes of 16 steps a channel, each with the sum of what fell in it
    let mut boxes: HashMap<(u8, u8, u8), [f64; 4]> = HashMap::new();
    let mut total = 0.;
    for p in rgba.chunks_exact(4) {
        let c = Rgb(p[0], p[1], p[2]);
        if p[3] < 128 || sheet.is_some_and(|s| s.distance(c) < 40.) {
            continue;
        }
        let b = boxes.entry((p[0] >> 4, p[1] >> 4, p[2] >> 4)).or_default();
        for (s, v) in b.iter_mut().zip([p[0], p[1], p[2], 1]) {
            *s += f64::from(v);
        }
        total += 1.;
    }
    let mut all: Vec<(Rgb, f64)> = boxes.values().map(|b| (Rgb((b[0] / b[3]).round() as u8, (b[1] / b[3]).round() as u8, (b[2] / b[3]).round() as u8), b[3])).collect();
    all.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
    // near shades join the largest one, which keeps its own value: an average would be a colour the logo does not have
    let mut groups: Vec<(Rgb, f64)> = Vec::new();
    for (c, w) in all {
        match groups.iter_mut().find(|(g, _)| g.distance(c) < SAME) {
            Some(g) => g.1 += w,
            None => groups.push((c, w)),
        }
    }
    groups.retain(|(_, w)| w / total >= LEAST);
    let grey = |c: Rgb| c.chroma() < 0.12;
    groups.sort_by(|a, b| grey(a.0).cmp(&grey(b.0)).then(b.1.total_cmp(&a.1)));
    groups.into_iter().take(most).map(|(color, w)| Found { color, share: w / total }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A picture of 40 x 40 drawn by `f`.
    fn draw(f: impl Fn(usize, usize) -> [u8; 4]) -> Vec<u8> {
        (0..1600).flat_map(|i| f(i % 40, i / 40)).collect()
    }
    const GREEN: [u8; 4] = [31, 107, 74, 255];
    const GOLD: [u8; 4] = [224, 176, 80, 255];

    #[test]
    fn the_two_colours_of_a_logo_on_a_clear_sheet() {
        let p = draw(|x, y| if y < 5 { [0, 0, 0, 0] } else if x < 28 { GREEN } else { GOLD });
        let got = colors(&p, 40, 5);
        assert_eq!(got.iter().map(|f| f.color).collect::<Vec<_>>(), [Rgb(31, 107, 74), Rgb(224, 176, 80)]);
        assert!((got[0].share - 0.7).abs() < 0.01);
    }

    #[test]
    fn a_white_sheet_and_soft_edges_are_not_colours() {
        let p = draw(|x, y| {
            if !(8..32).contains(&x) || !(8..32).contains(&y) { [255; 4] } else if x == 8 { [143, 181, 164, 255] } else { GREEN }
        });
        let got = colors(&p, 40, 5);
        assert_eq!(got[0].color, Rgb(31, 107, 74));
        assert!(got.iter().all(|f| f.color.chroma() > 0.05), "{got:?}");
    }

    #[test]
    fn a_gradient_is_one_colour() {
        let p = draw(|_, y| [31 + y as u8 / 2, 107 + y as u8 / 2, 74 + y as u8 / 2, 255]);
        assert_eq!(colors(&p, 40, 5).len(), 1);
    }

    #[test]
    fn greys_come_last_and_a_black_logo_still_has_its_colour() {
        let p = draw(|x, _| if x < 30 { [40, 40, 42, 255] } else { GOLD });
        assert_eq!(colors(&p, 40, 5)[0].color, Rgb(224, 176, 80));
        let p = draw(|x, y| if x + y < 40 { [20, 20, 20, 255] } else { [0; 4] });
        assert_eq!(colors(&p, 40, 5).iter().map(|f| f.color).collect::<Vec<_>>(), [Rgb(20, 20, 20)]);
        assert!(colors(&draw(|_, _| [0; 4]), 40, 5).is_empty());
        assert!(colors(&[], 0, 5).is_empty());
    }
}
