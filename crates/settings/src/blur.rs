//! The wallpaper as Acrylic and Mica show it: a very small copy, smoothed, drawn at full size.

/// Opaque BGRA pixels, rows from the top.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Picture {
    pub width: u32,
    pub height: u32,
    pub bgra: Vec<u8>,
}

impl Picture {
    /// A picture of one colour (`COLORREF` order, 0x00BBGGRR), for a desktop without wallpaper.
    pub fn plain(colorref: u32) -> Self {
        let px = [(colorref >> 16) as u8, (colorref >> 8) as u8, colorref as u8, 255];
        Self { width: 2, height: 2, bgra: px.repeat(4) }
    }

    /// Smoothed over `radius` pixels, twice: a box blur run two times has no visible edges.
    pub fn smoothed(&self, radius: usize) -> Self {
        let (w, h) = (self.width as usize, self.height as usize);
        let mut out = self.clone();
        for _ in 0..2 {
            out.bgra = pass(&out.bgra, w, h, radius, true);
            out.bgra = pass(&out.bgra, w, h, radius, false);
        }
        out
    }
}

/// One box blur along the rows or the columns; past an edge, the edge's pixel counts again.
fn pass(src: &[u8], w: usize, h: usize, radius: usize, rows: bool) -> Vec<u8> {
    let mut out = src.to_vec();
    let (lines, len) = if rows { (h, w) } else { (w, h) };
    let at = |line: usize, i: usize| if rows { (line * w + i) * 4 } else { (i * w + line) * 4 };
    let n = (2 * radius + 1) as u32;
    for line in 0..lines {
        for i in 0..len {
            for c in 0..3 {
                let sum: u32 = (0..n as usize)
                    .map(|k| (i + k).saturating_sub(radius).min(len - 1))
                    .map(|j| u32::from(src[at(line, j) + c]))
                    .sum();
                out[at(line, i) + c] = ((sum + n / 2) / n) as u8;
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_plain_colour_keeps_its_channels_in_order() {
        let p = Picture::plain(0x00D4_7800);
        assert_eq!(p.bgra[..4], [0xD4, 0x78, 0x00, 255]);
        assert_eq!(p.smoothed(3), p, "smoothing one colour changes nothing");
    }

    #[test]
    fn an_edge_becomes_a_slope_and_stays_opaque() {
        let (w, h) = (16usize, 4usize);
        let mut bgra = vec![255u8; w * h * 4];
        for y in 0..h {
            for x in 0..w / 2 {
                bgra[(y * w + x) * 4..][..3].fill(0);
            }
        }
        let p = Picture { width: w as u32, height: h as u32, bgra }.smoothed(2);
        let row: Vec<u8> = (0..w).map(|x| p.bgra[(w + x) * 4]).collect();
        assert!(row.windows(2).all(|v| v[0] <= v[1]), "{row:?}");
        assert!((100..156).contains(&row[8]) || (100..156).contains(&row[7]), "{row:?}");
        assert_eq!((row[0], row[w - 1]), (0, 255));
        assert!(p.bgra.chunks_exact(4).all(|px| px[3] == 255));
    }
}
