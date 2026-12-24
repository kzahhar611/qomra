//! Colours as 8-bit sRGB, their contrast, and the smallest change that makes one readable.

use std::fmt;

#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Rgb(pub u8, pub u8, pub u8);

impl fmt::Display for Rgb {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "#{:02x}{:02x}{:02x}", self.0, self.1, self.2)
    }
}
impl fmt::Debug for Rgb {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self, f)
    }
}

pub const WHITE: Rgb = Rgb(255, 255, 255);

impl Rgb {
    /// `#RGB` or `#RRGGBB`, with or without the sign.
    pub fn parse(s: &str) -> Option<Rgb> {
        let s = s.trim();
        let h = s.strip_prefix('#').unwrap_or(s);
        if !h.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        let n = u32::from_str_radix(h, 16).ok()?;
        match h.len() {
            3 => Some(Rgb((n >> 8 & 15) as u8 * 17, (n >> 4 & 15) as u8 * 17, (n & 15) as u8 * 17)),
            6 => Some(Rgb((n >> 16) as u8, (n >> 8) as u8, n as u8)),
            _ => None,
        }
    }

    /// Print colours, each 0 to 100. A plain conversion: the exact colour depends on the paper and the ink.
    pub fn from_cmyk(c: f64, m: f64, y: f64, k: f64) -> Rgb {
        let f = |v: f64| (255. * (1. - v / 100.) * (1. - k / 100.)).round().clamp(0., 255.) as u8;
        Rgb(f(c), f(m), f(y))
    }

    fn unit(self) -> [f64; 3] {
        [self.0, self.1, self.2].map(|v| f64::from(v) / 255.)
    }

    fn from_unit(v: [f64; 3]) -> Rgb {
        let [r, g, b] = v.map(|v| (v.clamp(0., 1.) * 255.).round() as u8);
        Rgb(r, g, b)
    }

    /// This colour with `k` (0 to 1) of `other` in it.
    pub fn mix(self, other: Rgb, k: f64) -> Rgb {
        let (a, b) = (self.unit(), other.unit());
        Rgb::from_unit([0, 1, 2].map(|i| a[i] * (1. - k) + b[i] * k))
    }

    /// WCAG relative luminance.
    pub fn luminance(self) -> f64 {
        let [r, g, b] = self.unit().map(|v| if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) });
        0.2126 * r + 0.7152 * g + 0.0722 * b
    }

    /// Hue 0 to 360, saturation and lightness 0 to 1.
    pub fn hsl(self) -> (f64, f64, f64) {
        let [r, g, b] = self.unit();
        let (max, min) = (r.max(g).max(b), r.min(g).min(b));
        let (l, d) = ((max + min) / 2., max - min);
        if d < 1e-9 {
            return (0., 0., l);
        }
        let s = d / (1. - (2. * l - 1.).abs());
        let h = if max == r { ((g - b) / d).rem_euclid(6.) } else if max == g { (b - r) / d + 2. } else { (r - g) / d + 4. };
        (h * 60., s, l)
    }

    pub fn from_hsl(h: f64, s: f64, l: f64) -> Rgb {
        let c = (1. - (2. * l - 1.).abs()) * s;
        let x = c * (1. - ((h / 60.).rem_euclid(2.) - 1.).abs());
        let m = l - c / 2.;
        let v = match (h.rem_euclid(360.) / 60.) as u8 {
            0 => [c, x, 0.],
            1 => [x, c, 0.],
            2 => [0., c, x],
            3 => [0., x, c],
            4 => [x, 0., c],
            _ => [c, 0., x],
        };
        Rgb::from_unit(v.map(|v| v + m))
    }

    /// How strong its hue is seen: 0 for white, grey and black.
    pub fn chroma(self) -> f64 {
        let v = self.unit();
        v.iter().copied().fold(0., f64::max) - v.iter().copied().fold(1., f64::min)
    }

    /// The distance between two colours as the eye weighs red, green and blue ("redmean"), 0 to about 765.
    pub fn distance(self, o: Rgb) -> f64 {
        let r = (f64::from(self.0) + f64::from(o.0)) / 2.;
        let d = |a: u8, b: u8| f64::from(a) - f64::from(b);
        let (dr, dg, db) = (d(self.0, o.0), d(self.1, o.1), d(self.2, o.2));
        ((2. + r / 256.) * dr * dr + 4. * dg * dg + (2. + (255. - r) / 256.) * db * db).sqrt()
    }
}

/// WCAG contrast ratio, 1 to 21.
pub fn contrast(a: Rgb, b: Rgb) -> f64 {
    let (x, y) = (a.luminance(), b.luminance());
    (x.max(y) + 0.05) / (x.min(y) + 0.05)
}

/// `c`, darker or lighter by as little as gives `min` contrast on every one of `on`. Its hue stays.
pub fn readable(c: Rgb, on: &[Rgb], min: f64) -> Rgb {
    let ok = |c: Rgb| on.iter().all(|b| contrast(c, *b) >= min);
    if ok(c) {
        return c;
    }
    let (h, s, l) = c.hsl();
    // (toward the end that is farther from the backgrounds)
    let light_behind = on.iter().map(|b| b.luminance()).sum::<f64>() / on.len().max(1) as f64 > 0.18;
    for i in 1..=200 {
        let l = if light_behind { l - f64::from(i) * 0.005 } else { l + f64::from(i) * 0.005 };
        let next = Rgb::from_hsl(h, s, l.clamp(0., 1.));
        if ok(next) {
            return next;
        }
        if !(0. ..=1.).contains(&l) {
            break;
        }
    }
    if light_behind { Rgb(0, 0, 0) } else { WHITE }
}

/// The text colour for a surface of `c`: near white or near black, whichever reads better.
pub fn text_on(c: Rgb, light: Rgb, dark: Rgb) -> Rgb {
    if contrast(light, c) >= contrast(dark, c) { light } else { dark }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codes_are_read_and_written() {
        assert_eq!(Rgb::parse("#1F6B4A"), Some(Rgb(31, 107, 74)));
        assert_eq!(Rgb::parse("1f6b4a").unwrap().to_string(), "#1f6b4a");
        assert_eq!(Rgb::parse("#fa0"), Some(Rgb(255, 170, 0)));
        for bad in ["", "#", "#12", "#12345", "#gggggg", "#1234567", "+12345"] {
            assert_eq!(Rgb::parse(bad), None, "{bad}");
        }
        assert_eq!(Rgb::from_cmyk(0., 0., 0., 0.), WHITE);
        assert_eq!(Rgb::from_cmyk(100., 0., 0., 0.), Rgb(0, 255, 255));
        assert_eq!(Rgb::from_cmyk(0., 0., 0., 100.), Rgb(0, 0, 0));
    }

    #[test]
    fn contrast_is_wcags() {
        assert!((contrast(WHITE, Rgb(0, 0, 0)) - 21.).abs() < 1e-9);
        assert!((contrast(Rgb(0x77, 0x77, 0x77), WHITE) - 4.48).abs() < 0.01);
        assert_eq!(contrast(WHITE, WHITE), 1.);
    }

    #[test]
    fn hsl_there_and_back() {
        for c in [Rgb(31, 107, 74), Rgb(224, 176, 80), Rgb(1, 2, 3), Rgb(255, 0, 255), Rgb(128, 128, 128), Rgb(0, 0, 255)] {
            let (h, s, l) = c.hsl();
            assert_eq!(Rgb::from_hsl(h, s, l), c);
        }
    }

    #[test]
    fn a_fix_is_small_and_keeps_the_hue() {
        let gold = Rgb::parse("#e0b050").unwrap();
        let fixed = readable(gold, &[WHITE], 4.5);
        assert!(contrast(fixed, WHITE) >= 4.5 && contrast(fixed, WHITE) < 4.75, "{fixed} is no darker than it must be");
        assert!((gold.hsl().0 - fixed.hsl().0).abs() < 2.);
        let navy = Rgb::parse("#0a2540").unwrap();
        assert_eq!(readable(navy, &[WHITE], 4.5), navy, "a readable colour stays");
        let on_dark = readable(navy, &[Rgb(10, 14, 18)], 4.5);
        assert!(contrast(on_dark, Rgb(10, 14, 18)) >= 4.5 && on_dark.luminance() > navy.luminance());
    }
}
