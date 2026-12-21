//! The welcome page's pixel art: the Blitz mark over a skyline of square cells, shaded with
//! ordered dithering. The skyline follows infer.cheap's, in its colors, bottom to top.

use gpui::{
    Bounds, Hsla, IntoElement, Pixels, Point, Styled, Window, canvas, fill, point, px, size,
};

/// The size of one cell, its 1 px gap included.
const PITCH: f32 = 8.;

/// The 4 by 4 Bayer matrix, row by row.
const BAYER: [u8; 16] = [0, 8, 2, 10, 12, 4, 14, 6, 3, 11, 1, 9, 15, 7, 13, 5];
/// infer.cheap's four hues, bottom to top. The fifth color is its text color.
const HUES: [u32; 4] = [0xf2552c, 0xf2a7c6, 0x8ec5f5, 0x2f55dc];
const CREAM: u32 = 0xefeadf;
const INK: u32 = 0x1a1a18;

/// The Blitz mark, as in `assets/blitz.svg`: a hexagon with a bolt cut out of it.
const HEXAGON: [(f32, f32); 6] = [
    (48., 4.5),
    (85., 26.),
    (85., 70.),
    (48., 91.5),
    (11., 70.),
    (11., 26.),
];
const BOLT: [(f32, f32); 6] = [
    (59., 18.),
    (18., 56.),
    (42., 56.),
    (37., 78.),
    (78., 40.),
    (54., 40.),
];
/// The mark's bounds in the coordinates above.
const MARK_LEFT: f32 = 11.;
const MARK_TOP: f32 = 4.5;
const MARK_WIDTH: f32 = 74.;
const MARK_HEIGHT: f32 = 87.;

#[derive(Clone, Copy)]
pub(super) struct Colors {
    /// Bottom to top.
    bands: [Hsla; 5],
}

impl Colors {
    /// The skyline's colors on a dark or a light background.
    pub(super) fn on(background: Hsla) -> Self {
        let color = |value| Hsla::from(gpui::rgb(value));
        let top = if background.l > 0.5 { INK } else { CREAM };
        let [a, b, c, d] = HUES.map(color);
        Self {
            bands: [a, b, c, d, color(top)],
        }
    }
}

pub(super) struct Scene {
    pub colors: Colors,
    /// Seconds since the art appeared.
    pub time: f32,
    /// Nothing moves, and the finished picture shows.
    pub still: bool,
}

/// A grid of cells, row 0 at the top.
struct Grid {
    cols: usize,
    rows: usize,
    cells: Vec<Option<Hsla>>,
}

impl Grid {
    fn new(cols: usize, rows: usize) -> Self {
        Self {
            cols,
            rows,
            cells: vec![None; cols * rows],
        }
    }

    /// Paints one cell, ignoring those outside the grid.
    fn set(&mut self, x: i32, y: i32, color: Hsla) {
        if let Some(cell) = self.index(x, y) {
            self.cells[cell] = Some(color);
        }
    }

    fn index(&self, x: i32, y: i32) -> Option<usize> {
        let (x, y) = (usize::try_from(x).ok()?, usize::try_from(y).ok()?);
        (x < self.cols && y < self.rows).then(|| y * self.cols + x)
    }

    fn paint(&self, window: &mut Window, origin: Point<Pixels>) {
        for (i, cell) in self.cells.iter().enumerate() {
            let Some(color) = cell else { continue };
            let at = point(
                origin.x + px((i % self.cols) as f32 * PITCH),
                origin.y + px((i / self.cols) as f32 * PITCH),
            );
            let square = Bounds::new(at, size(px(PITCH - 1.), px(PITCH - 1.)));
            window.paint_quad(fill(square, *color));
        }
    }
}

/// A repeatable value in `0..1` for a pair of integers.
fn hash(a: i32, b: i32) -> f32 {
    let mut n = (a as u32)
        .wrapping_mul(0x9E37_79B1)
        .wrapping_add((b as u32).wrapping_mul(0x85EB_CA77));
    n ^= n >> 15;
    n = n.wrapping_mul(0x2C1B_3C6D);
    n ^= n >> 13;
    (n >> 8) as f32 / (1_u32 << 24) as f32
}

/// The dither threshold of a cell, in `0..1`.
fn bayer(x: i32, y: i32) -> f32 {
    let at = y.rem_euclid(4) * 4 + x.rem_euclid(4);
    (f32::from(BAYER[at as usize]) + 0.5) / 16.
}

/// Whether a point lies inside a polygon.
fn inside(polygon: &[(f32, f32)], (x, y): (f32, f32)) -> bool {
    let mut odd = false;
    let mut last = polygon[polygon.len() - 1];
    for &(ax, ay) in polygon {
        let (bx, by) = last;
        if (ay > y) != (by > y) && x < (bx - ax) * (y - ay) / (by - ay) + ax {
            odd = !odd;
        }
        last = (ax, ay);
    }
    odd
}

/// Where the mark stands, in cells.
#[derive(Clone, Copy)]
struct Stand {
    left: i32,
    top: i32,
    width: i32,
    height: i32,
}

impl Stand {
    /// The largest mark that leaves the skyline room below it, if any does, centered in the
    /// space above the skyline's low middle.
    fn fit(cols: usize, rows: usize) -> Option<Self> {
        let low = tallest(rows) / 4;
        // Never most of the picture, so a short window keeps air around it.
        let height = (rows as i32 - low - 6)
            .min(rows as i32 * 11 / 20)
            .min(28)
            .min(cols as i32);
        let width = (height as f32 * MARK_WIDTH / MARK_HEIGHT).round() as i32;
        (height >= 12).then(|| Self {
            left: (cols as i32 - width) / 2,
            top: (rows as i32 - low - height + 1) / 2,
            width,
            height,
        })
    }

    /// The point of the mark's own coordinates at the middle of a cell.
    fn sample(self, x: i32, y: i32) -> (f32, f32) {
        (
            MARK_LEFT + (x as f32 + 0.5) / self.width as f32 * MARK_WIDTH,
            MARK_TOP + (y as f32 + 0.5) / self.height as f32 * MARK_HEIGHT,
        )
    }
}

/// The height of the skyline's sides, in cells.
fn tallest(rows: usize) -> i32 {
    (rows as i32 * 2 / 5).min(24)
}

impl Scene {
    /// The picture at this moment, over `cols` by `rows` cells.
    fn render(&self, cols: usize, rows: usize) -> Grid {
        let mut grid = Grid::new(cols, rows);
        // Too low a strip reads as a stripe, not as a skyline.
        if rows < 8 {
            return grid;
        }
        self.skyline(&mut grid);
        self.twinkle(&mut grid);
        if let Some(stand) = Stand::fit(cols, rows) {
            self.mark(&mut grid, stand);
        }
        grid
    }

    /// Blocks of two to seven columns, low in the middle and rising to the sides, each shaded
    /// through all five colors from its foot to its roof.
    fn skyline(&self, grid: &mut Grid) {
        let rows = grid.rows as i32;
        let grown = if self.still {
            1.
        } else {
            1. - (1. - (self.time / 0.7).min(1.)).powi(3)
        };
        let shown = (rows as f32 * grown).ceil() as i32;
        let mut x = 0;
        let mut block = 0;
        while x < grid.cols as i32 {
            block += 1;
            let width = 2 + (hash(block, 1) * 6.) as i32;
            let middle = x as f32 + width as f32 / 2.;
            let side = (middle / grid.cols as f32 * 2. - 1.).abs().min(1.);
            let top = tallest(grid.rows) as f32
                * (0.2 + 0.8 * side.powf(1.4))
                * (0.55 + 0.65 * hash(block, 2));
            let top = (top.round() as i32).max(2);
            for column in x..x + width {
                // Antennas and ledges break the silhouette a little.
                let height = top + if hash(column, 3) > 0.9 { 2 } else { 0 };
                for row in 0..height.min(shown) {
                    if hash(column, row + 17) < 0.035 {
                        continue;
                    }
                    let band = row as f32 / (height - 1).max(1) as f32 * 4.
                        + (bayer(column, row) - 0.5) * 1.6;
                    let color = self.colors.bands[band.round().clamp(0., 4.) as usize];
                    grid.set(column, rows - 1 - row, color);
                }
            }
            x += width;
        }
    }

    /// Now and then a few cells take a neighboring color.
    fn twinkle(&self, grid: &mut Grid) {
        if self.still || grid.cells.is_empty() {
            return;
        }
        let now = (self.time / 0.16) as i32;
        for step in (now - 8).max(0)..=now {
            for n in 0..6 {
                let cell = (hash(step, n) * grid.cells.len() as f32) as usize % grid.cells.len();
                let Some(color) = grid.cells[cell] else {
                    continue;
                };
                if let Some(band) = self.colors.bands.iter().position(|&b| b == color) {
                    let next = if hash(n, step) < 0.5 {
                        band.saturating_sub(1)
                    } else {
                        (band + 1).min(4)
                    };
                    grid.cells[cell] = Some(self.colors.bands[next]);
                }
            }
        }
    }

    /// The mark in the top color, assembling cell by cell in the order of the dither matrix.
    fn mark(&self, grid: &mut Grid, stand: Stand) {
        let assembled = if self.still {
            1.
        } else {
            ((self.time - 0.2) / 0.7).clamp(0., 1.)
        };
        for row in 0..stand.height {
            for column in 0..stand.width {
                let at = stand.sample(column, row);
                let (x, y) = (stand.left + column, stand.top + row);
                if inside(&HEXAGON, at) && !inside(&BOLT, at) && bayer(x, y) <= assembled {
                    grid.set(x, y, self.colors.bands[4]);
                }
            }
        }
    }
}

/// The scene filling the space it is given.
pub(super) fn scene(scene: Scene) -> impl IntoElement + Styled {
    canvas(
        |_, _, _| (),
        move |bounds: Bounds<Pixels>, (), window, _| {
            let cols = (f32::from(bounds.size.width) / PITCH).ceil() as usize;
            let rows = (f32::from(bounds.size.height) / PITCH).floor() as usize;
            if cols == 0 || rows == 0 {
                return;
            }
            // Stand the skyline on the bottom edge.
            let origin = point(
                bounds.origin.x,
                bounds.origin.y + bounds.size.height - px(rows as f32 * PITCH),
            );
            window.with_content_mask(Some(gpui::ContentMask { bounds }), |window| {
                scene.render(cols, rows).paint(window, origin);
            });
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scene_at(time: f32, still: bool) -> Scene {
        Scene {
            colors: Colors::on(gpui::black()),
            time,
            still,
        }
    }

    #[test]
    fn the_dither_matrix_holds_every_level_once() {
        let mut levels = BAYER;
        levels.sort_unstable();
        assert_eq!(levels, std::array::from_fn(|i| i as u8));
    }

    #[test]
    fn the_mark_stands_clear_of_the_skyline_with_its_bolt_cut_out() {
        let scene = scene_at(0., true);
        let grid = scene.render(130, 54);
        let stand = Stand::fit(130, 54).expect("room for the mark");
        for row in 0..stand.height {
            for column in 0..stand.width {
                let at = stand.sample(column, row);
                let cell = grid.index(stand.left + column, stand.top + row);
                let cell = cell.and_then(|cell| grid.cells[cell]);
                if inside(&BOLT, at) {
                    assert_eq!(cell, None);
                } else if inside(&HEXAGON, at) {
                    assert_eq!(cell, Some(scene.colors.bands[4]));
                }
            }
        }
    }

    #[test]
    fn the_top_color_stays_legible_on_a_light_background() {
        assert!(Colors::on(gpui::black()).bands[4].l > 0.5);
        assert!(Colors::on(gpui::white()).bands[4].l < 0.5);
    }

    #[test]
    fn every_size_renders_without_leaving_its_grid() {
        for (cols, rows) in [(1, 1), (20, 10), (48, 20), (320, 90)] {
            for time in [0., 0.4, 9.] {
                let scene = scene_at(time, false);
                assert_eq!(scene.render(cols, rows).cells.len(), cols * rows);
            }
        }
    }
}
