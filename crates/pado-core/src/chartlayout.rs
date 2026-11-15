//! Where things go on the chart screen, and how they are seen. Pure arithmetic, no drawing: the
//! window paints what this says, and the tests here say what it should.
//!
//! Two pictures. The call graph is laid out by a force layout (names that call each other end up
//! near each other), and the file map is a small city: a district for each folder, a building for
//! each file, as tall as the file is long, seen from any side by turning the camera.

use std::f32::consts::{FRAC_PI_2, TAU};

/// Positions for `n` nodes joined by `edges` (pairs of indices), each coordinate in -1 to 1.
/// Fruchterman and Reingold: every pair pushes apart, every edge pulls together, and the moves
/// shrink as it cools. It starts from a fixed spiral, so the same graph is always laid out the same.
pub fn force_layout(n: usize, edges: &[(usize, usize)]) -> Vec<(f32, f32)> {
    if n == 0 {
        return vec![];
    }
    if n == 1 {
        return vec![(0.0, 0.0)];
    }
    let golden = 2.399_963_2_f32;
    let mut at: Vec<(f32, f32)> = (0..n)
        .map(|i| {
            let r = ((i as f32 + 0.5) / n as f32).sqrt();
            (r * (i as f32 * golden).cos(), r * (i as f32 * golden).sin())
        })
        .collect();
    let edges: Vec<(usize, usize)> = edges.iter().copied().filter(|(a, b)| a != b && *a < n && *b < n).collect();
    let k = (4.0 / n as f32).sqrt() * 0.9;
    let mut heat = 0.25_f32;
    let steps = 220;
    for _ in 0..steps {
        let mut push = vec![(0.0_f32, 0.0_f32); n];
        for i in 0..n {
            for j in (i + 1)..n {
                let (dx, dy) = (at[i].0 - at[j].0, at[i].1 - at[j].1);
                let d = (dx * dx + dy * dy).sqrt().max(0.001);
                let f = k * k / d;
                let (fx, fy) = (dx / d * f, dy / d * f);
                push[i].0 += fx;
                push[i].1 += fy;
                push[j].0 -= fx;
                push[j].1 -= fy;
            }
        }
        for &(a, b) in &edges {
            let (dx, dy) = (at[a].0 - at[b].0, at[a].1 - at[b].1);
            let d = (dx * dx + dy * dy).sqrt().max(0.001);
            let f = d * d / k;
            let (fx, fy) = (dx / d * f, dy / d * f);
            push[a].0 -= fx;
            push[a].1 -= fy;
            push[b].0 += fx;
            push[b].1 += fy;
        }
        for i in 0..n {
            let (fx, fy) = push[i];
            let len = (fx * fx + fy * fy).sqrt().max(0.0001);
            let step = len.min(heat);
            at[i].0 += fx / len * step;
            at[i].1 += fy / len * step;
        }
        heat *= 0.97;
    }
    // Centre it and fit it to the square.
    let (cx, cy) = (at.iter().map(|p| p.0).sum::<f32>() / n as f32, at.iter().map(|p| p.1).sum::<f32>() / n as f32);
    let far = at.iter().map(|p| (p.0 - cx).abs().max((p.1 - cy).abs())).fold(0.0_f32, f32::max).max(0.0001);
    at.iter().map(|p| ((p.0 - cx) / far, (p.1 - cy) / far)).collect()
}

/// A file of the map: its path inside the folder, how many lines it has and what it leans on.
#[derive(Clone, Debug, PartialEq)]
pub struct FileSpec {
    pub path: String,
    pub lines: u32,
    /// The paths of the files it takes declarations from: what it leans on.
    pub takes: Vec<String>,
}

/// A folder's ground.
#[derive(Clone, Debug, PartialEq)]
pub struct District {
    /// The folder as the files name it ("" for the top), and as shown ("(루트)" for the top).
    pub dir: String,
    pub name: String,
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub d: f32,
}

/// A file's building: where it stands on the ground and how tall.
#[derive(Clone, Debug, PartialEq)]
pub struct Building {
    /// Its place in the list the city was made from.
    pub file: usize,
    pub district: usize,
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub d: f32,
    pub h: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct City {
    pub districts: Vec<District>,
    pub buildings: Vec<Building>,
    pub width: f32,
    pub depth: f32,
}

const FOOT: f32 = 26.0;
const GAP: f32 = 10.0;
const PAD: f32 = 14.0;
const ACROSS: usize = 5;
const COLUMNS: usize = 3;
/// How many folders and how many files in each are kept: a map past this is not a map.
pub const MAX_DISTRICTS: usize = 12;
pub const MAX_PER_DISTRICT: usize = 20;

/// How tall a file of `lines` stands: a doubling of its length is a step up, up to a ceiling.
pub fn height_of(lines: u32) -> f32 {
    (((lines + 1) as f32).log2() * 7.0).clamp(6.0, 70.0)
}

/// The folder a path is in: everything before the last slash, "" at the top.
pub fn dir_of(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(dir, _)| dir)
}

/// What is left to look at when one folder is picked: its files, and the files of other folders it
/// takes from or that take from it. The folder's own come first, so its district stands first.
pub fn focus(files: &[FileSpec], dir: &str) -> Vec<FileSpec> {
    focus_reach(files, dir, 1).into_iter().map(|(f, _)| f).collect()
}

/// The same reaching `depth` steps out: each step adds the files that take from, or are taken
/// from by, a file added the step before (in both directions). Each comes with the step it was
/// reached in (0 for the folder's own), the folder's own first and then step by step, and in the
/// order the files were given within a step.
pub fn focus_reach(files: &[FileSpec], dir: &str, depth: u8) -> Vec<(FileSpec, u8)> {
    let at: std::collections::HashMap<&str, usize> = files.iter().enumerate().map(|(i, f)| (f.path.as_str(), i)).collect();
    let mut users: std::collections::HashMap<&str, Vec<usize>> = std::collections::HashMap::new();
    for (i, f) in files.iter().enumerate() {
        for t in &f.takes {
            users.entry(t.as_str()).or_default().push(i);
        }
    }
    let mut step: Vec<Option<u8>> = files.iter().map(|f| (dir_of(&f.path) == dir).then_some(0)).collect();
    for now in 1..=depth.min(6) {
        let frontier: Vec<usize> = (0..files.len()).filter(|i| step[*i] == Some(now - 1)).collect();
        for i in frontier {
            let taken = files[i].takes.iter().filter_map(|t| at.get(t.as_str()).copied());
            let takers = users.get(files[i].path.as_str()).into_iter().flatten().copied();
            for j in taken.chain(takers).collect::<Vec<_>>() {
                if step[j].is_none() {
                    step[j] = Some(now);
                }
            }
        }
    }
    let mut out: Vec<(FileSpec, u8)> = files.iter().enumerate().filter_map(|(i, f)| step[i].map(|s| (f.clone(), s))).collect();
    out.sort_by_key(|(_, s)| *s);
    out
}

/// The city for a list of files, in the order given (the list says which matter most): folders
/// in the order they first appear, laid out three across, each file's building in rows of five.
pub fn city(files: &[FileSpec]) -> City {
    city_limited(files, MAX_DISTRICTS, MAX_PER_DISTRICT)
}

/// The same with its own limits on how many folders and how many files of each are kept: a
/// picked folder can show more of its own files than the whole map shows of any.
pub fn city_limited(files: &[FileSpec], most_districts: usize, most_per: usize) -> City {
    let mut groups: Vec<(String, Vec<usize>)> = vec![];
    for (i, f) in files.iter().enumerate() {
        let dir = f.path.rsplit_once('/').map(|(d, _)| d.to_string()).unwrap_or_default();
        match groups.iter().position(|(d, _)| *d == dir) {
            Some(at) => groups[at].1.push(i),
            None if groups.len() < most_districts => groups.push((dir, vec![i])),
            None => {}
        }
    }
    let size = |count: usize| -> (f32, f32) {
        let (cols, rows) = (count.min(ACROSS).max(1), count.div_ceil(ACROSS).max(1));
        (PAD * 2.0 + cols as f32 * FOOT + (cols as f32 - 1.0) * GAP, PAD * 2.0 + 10.0 + rows as f32 * FOOT + (rows as f32 - 1.0) * GAP)
    };
    let (mut districts, mut buildings) = (vec![], vec![]);
    let (mut y, mut width) = (0.0_f32, 0.0_f32);
    for row in groups.chunks(COLUMNS) {
        let sizes: Vec<(f32, f32)> = row.iter().map(|(_, list)| size(list.len().min(most_per))).collect();
        let tallest = sizes.iter().map(|s| s.1).fold(0.0_f32, f32::max);
        let mut x = 0.0_f32;
        for ((name, list), (w, d)) in row.iter().zip(&sizes) {
            let at = districts.len();
            districts.push(District { dir: name.clone(), name: if name.is_empty() { "(루트)".to_string() } else { name.clone() }, x, y, w: *w, d: *d });
            for (n, file) in list.iter().take(most_per).enumerate() {
                let (col, line) = (n % ACROSS, n / ACROSS);
                buildings.push(Building {
                    file: *file,
                    district: at,
                    x: x + PAD + col as f32 * (FOOT + GAP),
                    y: y + PAD + 10.0 + line as f32 * (FOOT + GAP),
                    w: FOOT,
                    d: FOOT,
                    h: height_of(files[*file].lines),
                });
            }
            x += w + GAP * 2.0;
        }
        width = width.max(x - GAP * 2.0);
        y += tallest + GAP * 2.0;
    }
    City { districts, buildings, width, depth: (y - GAP * 2.0).max(0.0) }
}

/// Where the camera is: turned `yaw` about the vertical, tilted `pitch` down (a quarter turn is
/// straight down), `zoom` times the size that fits, and moved by `pan` on the screen.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Camera {
    pub yaw: f32,
    pub pitch: f32,
    pub zoom: f32,
    pub pan: (f32, f32),
}

impl Default for Camera {
    fn default() -> Self {
        Camera { yaw: 0.6, pitch: 0.95, zoom: 1.0, pan: (0.0, 0.0) }
    }
}

impl Camera {
    /// Turned by a drag of `dx`, `dy` pixels: sideways turns it, up and down tilts it, within
    /// a little above the ground to straight down. The zoom and pan are kept.
    pub fn dragged(self, dx: f32, dy: f32) -> Camera {
        Camera { yaw: (self.yaw - dx * 0.008).rem_euclid(TAU), pitch: (self.pitch + dy * 0.006).clamp(0.2, FRAC_PI_2), ..self }
    }
    pub fn zoomed(self, by: f32) -> Camera {
        Camera { zoom: (self.zoom * by).clamp(0.3, 6.0), ..self }
    }
}

/// How far from its middle the city reaches whichever way it is turned.
fn reach(city: &City) -> f32 {
    ((city.width / 2.0).powi(2) + (city.depth / 2.0).powi(2)).sqrt().max(1.0)
}

/// A point of the city on the screen: its x and y in pixels, and its depth (greater is farther).
pub fn project(city: &City, cam: &Camera, view: (f32, f32), p: (f32, f32, f32)) -> (f32, f32, f32) {
    let fit = view.0.min(view.1) / (reach(city) * 1.75);
    let (x, y) = (p.0 - city.width / 2.0, p.1 - city.depth / 2.0);
    let (s, c) = cam.yaw.sin_cos();
    let (xr, yr) = (x * c - y * s, x * s + y * c);
    let (sp, cp) = cam.pitch.sin_cos();
    let scale = fit * cam.zoom;
    (view.0 / 2.0 + xr * scale + cam.pan.0, view.1 / 2.0 + (-yr * sp - p.2 * cp) * scale + cam.pan.1, yr * cp - p.2 * sp)
}

/// One face of a building as drawn: its four corners on the screen, how lit it is (0 to 1), and
/// which building it belongs to.
#[derive(Clone, Debug, PartialEq)]
pub struct Face {
    pub pts: [(f32, f32); 4],
    pub shade: f32,
    pub building: usize,
    pub top: bool,
}

/// The faces to paint, farthest building first, so a near one covers a far one. A side is drawn
/// only when it turns toward the camera.
pub fn faces(city: &City, cam: &Camera, view: (f32, f32)) -> Vec<Face> {
    let (s, c) = cam.yaw.sin_cos();
    let mut order: Vec<(f32, usize)> = city
        .buildings
        .iter()
        .enumerate()
        .map(|(i, b)| (project(city, cam, view, (b.x + b.w / 2.0, b.y + b.d / 2.0, 0.0)).2, i))
        .collect();
    order.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));
    let mut out = vec![];
    for (_, i) in order {
        let b = &city.buildings[i];
        let pt = |x: f32, y: f32, z: f32| {
            let q = project(city, cam, view, (x, y, z));
            (q.0, q.1)
        };
        let (x0, y0, x1, y1) = (b.x, b.y, b.x + b.w, b.y + b.d);
        // Outward normal of each side and its corners (bottom, bottom, top, top).
        let sides: [((f32, f32), [(f32, f32); 2]); 4] = [
            ((0.0, -1.0), [(x0, y0), (x1, y0)]),
            ((1.0, 0.0), [(x1, y0), (x1, y1)]),
            ((0.0, 1.0), [(x1, y1), (x0, y1)]),
            ((-1.0, 0.0), [(x0, y1), (x0, y0)]),
        ];
        for ((nx, ny), [a, z]) in sides {
            // The normal as the camera sees it: toward the viewer when its depth part is negative.
            let (rx, ry) = (nx * c - ny * s, nx * s + ny * c);
            if ry < -0.0001 {
                out.push(Face { pts: [pt(a.0, a.1, 0.0), pt(z.0, z.1, 0.0), pt(z.0, z.1, b.h), pt(a.0, a.1, b.h)], shade: (0.55 - 0.25 * rx).clamp(0.3, 0.85), building: i, top: false });
            }
        }
        out.push(Face { pts: [pt(x0, y0, b.h), pt(x1, y0, b.h), pt(x1, y1, b.h), pt(x0, y1, b.h)], shade: 1.0, building: i, top: true });
    }
    out
}

/// Who leans on whom, as pairs of buildings (the one that takes, the one it takes from). A
/// file that is not on the map, itself, and a pair already given are left out.
pub fn links(city: &City, files: &[FileSpec]) -> Vec<(usize, usize)> {
    let at: std::collections::HashMap<&str, usize> = city.buildings.iter().enumerate().filter_map(|(i, b)| files.get(b.file).map(|f| (f.path.as_str(), i))).collect();
    let mut out: Vec<(usize, usize)> = vec![];
    for (from, b) in city.buildings.iter().enumerate() {
        for path in files.get(b.file).map(|f| f.takes.as_slice()).unwrap_or(&[]) {
            if let Some(&to) = at.get(path.as_str()) {
                if to != from && !out.contains(&(from, to)) {
                    out.push((from, to));
                }
            }
        }
    }
    out
}

/// A line from the top of one building to the top of another, as an arch (higher the farther
/// apart they are, so it clears what stands between), as points on the screen.
pub fn arc(city: &City, cam: &Camera, view: (f32, f32), from: usize, to: usize) -> Vec<(f32, f32)> {
    const STEPS: usize = 12;
    let top = |i: usize| {
        let b = &city.buildings[i];
        (b.x + b.w / 2.0, b.y + b.d / 2.0, b.h)
    };
    let (a, z) = (top(from), top(to));
    let span = ((a.0 - z.0).powi(2) + (a.1 - z.1).powi(2)).sqrt();
    let lift = (10.0 + span * 0.3).min(90.0);
    (0..=STEPS)
        .map(|k| {
            let t = k as f32 / STEPS as f32;
            let q = project(city, cam, view, (a.0 + (z.0 - a.0) * t, a.1 + (z.1 - a.1) * t, a.2 + (z.2 - a.2) * t + lift * (t * std::f32::consts::PI).sin()));
            (q.0, q.1)
        })
        .collect()
}

/// How many files of one folder take from files of another.
#[derive(Clone, Debug, PartialEq)]
pub struct DistrictLink {
    /// The district whose files take, and the one they take from.
    pub from: usize,
    pub to: usize,
    pub count: usize,
}

/// The dependencies gathered by folder: for each pair of districts, how many files lean across.
/// Leaning within a folder is left out. The most are first (then in the order the districts stand).
pub fn district_links(city: &City, files: &[FileSpec]) -> Vec<DistrictLink> {
    let mut out: Vec<DistrictLink> = vec![];
    for (a, b) in links(city, files) {
        let (from, to) = (city.buildings[a].district, city.buildings[b].district);
        if from == to {
            continue;
        }
        match out.iter_mut().find(|l| l.from == from && l.to == to) {
            Some(l) => l.count += 1,
            None => out.push(DistrictLink { from, to, count: 1 }),
        }
    }
    out.sort_by(|a, b| b.count.cmp(&a.count).then(a.from.cmp(&b.from)).then(a.to.cmp(&b.to)));
    out
}

/// An arch between the middles of two districts, above the tallest building of each, as points on
/// the screen. `side` moves the middle of the arch to one side or the other (-1, 0 or 1), so two
/// districts that lean on each other have an arch each rather than one on top of the other.
pub fn district_arc(city: &City, cam: &Camera, view: (f32, f32), from: usize, to: usize, side: f32) -> Vec<(f32, f32)> {
    const STEPS: usize = 14;
    let end = |d: usize| {
        let g = &city.districts[d];
        let tall = city.buildings.iter().filter(|b| b.district == d).map(|b| b.h).fold(0.0_f32, f32::max);
        (g.x + g.w / 2.0, g.y + g.d / 2.0, tall + 6.0)
    };
    let (a, z) = (end(from), end(to));
    let (dx, dy) = (z.0 - a.0, z.1 - a.1);
    let span = (dx * dx + dy * dy).sqrt().max(1.0);
    let (nx, ny) = (-dy / span, dx / span);
    let lift = 16.0 + span * 0.28;
    (0..=STEPS)
        .map(|k| {
            let t = k as f32 / STEPS as f32;
            let bow = (t * std::f32::consts::PI).sin();
            let q = project(city, cam, view, (a.0 + dx * t + nx * side * 9.0 * bow, a.1 + dy * t + ny * side * 9.0 * bow, a.2 + (z.2 - a.2) * t + lift * bow));
            (q.0, q.1)
        })
        .collect()
}

/// A district's ground as four screen corners.
pub fn ground(city: &City, cam: &Camera, view: (f32, f32), district: usize) -> [(f32, f32); 4] {
    let d = &city.districts[district];
    let pt = |x: f32, y: f32| {
        let q = project(city, cam, view, (x, y, 0.0));
        (q.0, q.1)
    };
    [pt(d.x, d.y), pt(d.x + d.w, d.y), pt(d.x + d.w, d.y + d.d), pt(d.x, d.y + d.d)]
}

fn inside(quad: &[(f32, f32); 4], p: (f32, f32)) -> bool {
    let mut positive = false;
    let mut negative = false;
    for i in 0..4 {
        let (a, b) = (quad[i], quad[(i + 1) % 4]);
        let cross = (b.0 - a.0) * (p.1 - a.1) - (b.1 - a.1) * (p.0 - a.0);
        positive |= cross > 0.0;
        negative |= cross < 0.0;
    }
    !(positive && negative)
}

/// The building under a point of the screen: the nearest face that holds it.
pub fn pick(faces: &[Face], p: (f32, f32)) -> Option<usize> {
    faces.iter().rev().find(|f| inside(&f.pts, p)).map(|f| f.building)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec(path: &str, lines: u32) -> FileSpec {
        FileSpec { path: path.into(), lines, takes: vec![] }
    }
    fn leaning(path: &str, takes: &[&str]) -> FileSpec {
        FileSpec { path: path.into(), lines: 50, takes: takes.iter().map(|t| t.to_string()).collect() }
    }
    fn mean(points: &[(f32, f32)], pairs: &[(usize, usize)]) -> f32 {
        pairs.iter().map(|(a, b)| ((points[*a].0 - points[*b].0).powi(2) + (points[*a].1 - points[*b].1).powi(2)).sqrt()).sum::<f32>() / pairs.len() as f32
    }

    #[test]
    fn nodes_that_call_each_other_end_up_near_each_other() {
        assert!(force_layout(0, &[]).is_empty());
        assert_eq!(force_layout(1, &[]), vec![(0.0, 0.0)]);
        // Two triangles with nothing between them.
        let edges = [(0, 1), (1, 2), (0, 2), (3, 4), (4, 5), (3, 5)];
        let at = force_layout(6, &edges);
        assert_eq!(at.len(), 6);
        assert!(at.iter().all(|p| p.0.is_finite() && p.1.is_finite() && p.0.abs() <= 1.0001 && p.1.abs() <= 1.0001));
        let within = mean(&at, &edges);
        let between = mean(&at, &[(0, 3), (0, 4), (0, 5), (1, 3), (1, 4), (1, 5), (2, 3), (2, 4), (2, 5)]);
        assert!(within < between * 0.7, "within {within} between {between}");
        // No two sit on the same spot, and the same graph is laid out the same way again.
        for i in 0..6 {
            for j in (i + 1)..6 {
                assert!(mean(&at, &[(i, j)]) > 0.05, "{i} and {j} are on top of each other");
            }
        }
        assert_eq!(at, force_layout(6, &edges));
        // An edge to itself or past the end says nothing and does no harm.
        assert_eq!(force_layout(3, &[(0, 0), (1, 9)]).len(), 3);
    }

    #[test]
    fn the_city_has_a_district_for_each_folder_and_a_taller_building_for_a_longer_file() {
        let files = [spec("src/a.rs", 10), spec("src/b.rs", 1000), spec("lib/c.rs", 100), spec("main.rs", 5)];
        let city = city(&files);
        assert_eq!(city.districts.iter().map(|d| d.name.as_str()).collect::<Vec<_>>(), ["src", "lib", "(루트)"]);
        assert_eq!(city.buildings.len(), 4);
        let h = |file: usize| city.buildings.iter().find(|b| b.file == file).unwrap().h;
        assert!(h(1) > h(2) && h(2) > h(0) && h(0) >= h(3));
        // Every building stands inside its own district, and none stands on another.
        for b in &city.buildings {
            let d = &city.districts[b.district];
            assert!(b.x >= d.x && b.y >= d.y && b.x + b.w <= d.x + d.w && b.y + b.d <= d.y + d.d);
        }
        for (i, a) in city.buildings.iter().enumerate() {
            for b in &city.buildings[i + 1..] {
                assert!(a.x + a.w <= b.x || b.x + b.w <= a.x || a.y + a.d <= b.y || b.y + b.d <= a.y, "buildings overlap");
            }
        }
        // Districts do not overlap either, even with many folders.
        let many: Vec<FileSpec> = (0..30).map(|i| spec(&format!("d{i}/f.rs"), 50)).collect();
        let big = super::city(&many);
        assert_eq!(big.districts.len(), MAX_DISTRICTS);
        for (i, a) in big.districts.iter().enumerate() {
            for b in &big.districts[i + 1..] {
                assert!(a.x + a.w <= b.x || b.x + b.w <= a.x || a.y + a.d <= b.y || b.y + b.d <= a.y, "districts overlap");
            }
        }
        // Past twenty files in a folder, the rest are left off.
        let crowded: Vec<FileSpec> = (0..40).map(|i| spec(&format!("same/f{i}.rs"), 10)).collect();
        assert_eq!(super::city(&crowded).buildings.len(), MAX_PER_DISTRICT);
        assert!(super::city(&[]).buildings.is_empty());
    }

    #[test]
    fn looking_straight_down_shows_the_plan_and_turning_a_quarter_moves_east_to_south() {
        let city = city(&[spec("a.rs", 10)]);
        let view = (400.0, 300.0);
        let down = Camera { yaw: 0.0, pitch: FRAC_PI_2, zoom: 1.0, pan: (0.0, 0.0) };
        let (cx, cy) = (city.width / 2.0, city.depth / 2.0);
        // The middle of the city is the middle of the screen.
        let mid = project(&city, &down, view, (cx, cy, 0.0));
        assert!((mid.0 - 200.0).abs() < 0.01 && (mid.1 - 150.0).abs() < 0.01);
        // To the east is to the right; farther along y is higher on the screen, as on a map.
        let east = project(&city, &down, view, (cx + 10.0, cy, 0.0));
        let far = project(&city, &down, view, (cx, cy + 10.0, 0.0));
        assert!(east.0 > mid.0 && (east.1 - mid.1).abs() < 0.01);
        assert!(far.1 < mid.1 && (far.0 - mid.0).abs() < 0.01);
        // Turned a quarter, what was to the east is where the far side was.
        let turned = Camera { yaw: FRAC_PI_2, ..down };
        let east_now = project(&city, &turned, view, (cx + 10.0, cy, 0.0));
        assert!(east_now.1 < mid.1 && (east_now.0 - mid.0).abs() < 0.01);
        // Height raises a point on the screen when the camera is tilted, and not when it looks straight down.
        let tilted = Camera { pitch: 0.8, ..down };
        assert!(project(&city, &tilted, view, (cx, cy, 20.0)).1 < project(&city, &tilted, view, (cx, cy, 0.0)).1);
        assert!((project(&city, &down, view, (cx, cy, 20.0)).1 - mid.1).abs() < 0.01);
        // Zoom and pan act on the screen.
        let zoomed = project(&city, &down.zoomed(2.0), view, (cx + 10.0, cy, 0.0));
        assert!((zoomed.0 - 200.0 - 2.0 * (east.0 - 200.0)).abs() < 0.01);
        let panned = project(&city, &Camera { pan: (30.0, -5.0), ..down }, view, (cx, cy, 0.0));
        assert!((panned.0 - 230.0).abs() < 0.01 && (panned.1 - 145.0).abs() < 0.01);
    }

    #[test]
    fn a_side_is_drawn_only_when_it_turns_toward_the_camera_and_near_covers_far() {
        let files = [spec("a.rs", 100), spec("sub/b.rs", 100)];
        let city = city(&files);
        let view = (400.0, 300.0);
        // Square to the front: one side and the top of each building.
        let front = Camera { yaw: 0.0, pitch: 0.9, zoom: 1.0, pan: (0.0, 0.0) };
        let faces_front = faces(&city, &front, view);
        assert_eq!(faces_front.len(), 2 * city.buildings.len());
        // Turned half a quarter: two sides and the top.
        let corner = Camera { yaw: FRAC_PI_2 / 2.0, ..front };
        assert_eq!(faces(&city, &corner, view).len(), 3 * city.buildings.len());
        // Straight down the sides have no height on the screen: nothing to see but the tops.
        let down = Camera { pitch: FRAC_PI_2, ..front };
        let flat = faces(&city, &down, view).iter().filter(|f| !f.top).all(|f| (f.pts[0].1 - f.pts[3].1).abs() < 0.01 && (f.pts[1].1 - f.pts[2].1).abs() < 0.01);
        assert!(flat);
        // Each building paints its sides before its top, and the farthest building comes first.
        let order: Vec<usize> = faces_front.iter().map(|f| f.building).collect();
        let first = order[0];
        let depth = |b: usize| project(&city, &front, view, (city.buildings[b].x, city.buildings[b].y, 0.0)).2;
        assert!(depth(first) >= depth(1 - first));
        assert!(faces_front.iter().all(|f| f.shade > 0.0 && f.shade <= 1.0));
    }

    #[test]
    fn a_press_on_a_building_finds_it_and_a_press_on_the_ground_finds_nothing() {
        let files = [spec("a.rs", 400), spec("b.rs", 20)];
        let city = city(&files);
        let view = (400.0, 300.0);
        let cam = Camera::default();
        let faces = faces(&city, &cam, view);
        for (i, b) in city.buildings.iter().enumerate() {
            let top = project(&city, &cam, view, (b.x + b.w / 2.0, b.y + b.d / 2.0, b.h));
            assert_eq!(pick(&faces, (top.0, top.1)), Some(i));
        }
        assert_eq!(pick(&faces, (1.0, 1.0)), None);
        // The drag turns and tilts within limits and keeps what it should.
        let moved = cam.dragged(50.0, 1000.0);
        assert!((moved.pitch - FRAC_PI_2).abs() < 0.0001 && moved.zoom == cam.zoom && moved.pan == cam.pan);
        assert!(cam.dragged(0.0, -1000.0).pitch >= 0.2);
        assert!((cam.zoomed(100.0).zoom - 6.0).abs() < 0.0001);
    }

    #[test]
    fn who_leans_on_whom_is_found_among_the_files_on_the_map() {
        let files = [leaning("a.rs", &["b.rs", "b.rs", "a.rs", "gone.rs"]), leaning("b.rs", &["c.rs"]), leaning("lib/c.rs", &[]), leaning("lib/d.rs", &["lib/c.rs"])];
        let city = city(&files);
        let at = |path: &str| city.buildings.iter().position(|b| files[b.file].path == path).unwrap();
        let found = links(&city, &files);
        // a leans on b (once), b's "c.rs" is not a path on the map (c is lib/c.rs), d leans on c.
        // Itself and files that are not on the map are left out.
        assert_eq!(found, vec![(at("a.rs"), at("b.rs")), (at("lib/d.rs"), at("lib/c.rs"))]);
        assert!(links(&city, &[]).is_empty());
    }

    #[test]
    fn a_link_is_an_arch_from_one_top_to_the_other() {
        let files = [leaning("a.rs", &["far/b.rs"]), leaning("far/b.rs", &[])];
        let city = city(&files);
        let view = (400.0, 300.0);
        let cam = Camera { yaw: 0.0, pitch: 0.7, zoom: 1.0, pan: (0.0, 0.0) };
        let (from, to) = (0, city.buildings.iter().position(|b| files[b.file].path == "far/b.rs").unwrap());
        let line = arc(&city, &cam, view, from, to);
        assert_eq!(line.len(), 13);
        let top = |i: usize| {
            let b = &city.buildings[i];
            let q = project(&city, &cam, view, (b.x + b.w / 2.0, b.y + b.d / 2.0, b.h));
            (q.0, q.1)
        };
        // It starts on the top of the one that takes and ends on the top of the one it takes from.
        assert!((line[0].0 - top(from).0).abs() < 0.01 && (line[0].1 - top(from).1).abs() < 0.01);
        assert!((line[12].0 - top(to).0).abs() < 0.01 && (line[12].1 - top(to).1).abs() < 0.01);
        // In the middle it is lifted: higher on the screen than the straight line between them.
        let straight = ((top(from).1 + top(to).1) / 2.0, (top(from).0 + top(to).0) / 2.0);
        assert!(line[6].1 < straight.0 - 1.0 && (line[6].0 - straight.1).abs() < 1.0, "{:?} {:?}", line[6], straight);
        // Farther apart, a higher arch: how far it rises above the straight line between the ends.
        let bulge = |files: &[FileSpec]| {
            let city = super::city(files);
            let line = arc(&city, &cam, view, 0, 1);
            let (first, last) = (line[0], line[12]);
            line.iter().enumerate().map(|(k, p)| first.1 + (last.1 - first.1) * k as f32 / 12.0 - p.1).fold(0.0_f32, f32::max)
        };
        let close = bulge(&[leaning("a.rs", &["a2.rs"]), leaning("a2.rs", &[])]);
        let apart = bulge(&[leaning("a.rs", &["x/y/z/a2.rs"]), leaning("x/y/z/a2.rs", &[])]);
        assert!(close > 0.0 && apart > close, "{close} {apart}");
    }

    #[test]
    fn dependencies_are_gathered_by_folder_and_leaning_within_a_folder_is_left_out() {
        let files = [
            leaning("a/one.rs", &["b/x.rs", "b/y.rs", "a/two.rs"]),
            leaning("a/two.rs", &["b/x.rs"]),
            leaning("b/x.rs", &["a/one.rs"]),
            leaning("b/y.rs", &["c/z.rs"]),
            leaning("c/z.rs", &[]),
        ];
        let city = city(&files);
        let d = |name: &str| city.districts.iter().position(|d| d.name == name).unwrap();
        let found = district_links(&city, &files);
        // Three files of a lean on b's files (one.rs twice, two.rs once), the most, so it is first;
        // b leans on a once and on c once; a's own two.rs is not across anything.
        assert_eq!(found[0], DistrictLink { from: d("a"), to: d("b"), count: 3 });
        assert_eq!(found.len(), 3);
        assert!(found.contains(&DistrictLink { from: d("b"), to: d("a"), count: 1 }));
        assert!(found.contains(&DistrictLink { from: d("b"), to: d("c"), count: 1 }));
        assert!(found.iter().all(|l| l.from != l.to));
        assert!(district_links(&city, &[]).is_empty());
    }

    #[test]
    fn a_folder_arch_rises_between_the_middles_and_two_that_lean_on_each_other_do_not_overlap() {
        let files = [leaning("a/one.rs", &["b/x.rs"]), leaning("b/x.rs", &["a/one.rs"])];
        let city = city(&files);
        let view = (400.0, 300.0);
        let cam = Camera { yaw: 0.0, pitch: 0.7, zoom: 1.0, pan: (0.0, 0.0) };
        let (a, b) = (0, 1);
        let there = district_arc(&city, &cam, view, a, b, 1.0);
        let back = district_arc(&city, &cam, view, b, a, 1.0);
        assert_eq!(there.len(), 15);
        // It starts above the middle of the first district and ends above the middle of the second.
        let above = |d: usize| {
            let g = &city.districts[d];
            let tall = city.buildings.iter().filter(|x| x.district == d).map(|x| x.h).fold(0.0_f32, f32::max);
            let q = project(&city, &cam, view, (g.x + g.w / 2.0, g.y + g.d / 2.0, tall + 6.0));
            (q.0, q.1)
        };
        assert!((there[0].0 - above(a).0).abs() < 0.01 && (there[0].1 - above(a).1).abs() < 0.01);
        assert!((there[14].0 - above(b).0).abs() < 0.01 && (there[14].1 - above(b).1).abs() < 0.01);
        // The arch that goes and the one that comes back are not the same line: their middles are apart.
        let apart = ((there[7].0 - back[7].0).powi(2) + (there[7].1 - back[7].1).powi(2)).sqrt();
        assert!(apart > 3.0, "{apart}");
        // With no side they are the same line, one over the other.
        let plain_there = district_arc(&city, &cam, view, a, b, 0.0);
        let plain_back = district_arc(&city, &cam, view, b, a, 0.0);
        assert!((plain_there[7].0 - plain_back[7].0).abs() < 0.01 && (plain_there[7].1 - plain_back[7].1).abs() < 0.01);
    }

    #[test]
    fn picking_a_folder_leaves_its_files_and_the_files_across_its_dependencies() {
        let files = [
            leaning("app/a.rs", &["lib/x.rs"]),
            leaning("app/b.rs", &[]),
            leaning("lib/x.rs", &[]),
            leaning("lib/y.rs", &[]),
            leaning("tool/t.rs", &["app/b.rs"]),
            leaning("other/o.rs", &["lib/y.rs"]),
        ];
        let kept = focus(&files, "app");
        let paths: Vec<&str> = kept.iter().map(|f| f.path.as_str()).collect();
        // Its own first, then what it takes from (lib/x) and what takes from it (tool/t); lib/y and other/o have nothing to do with it.
        assert_eq!(paths, ["app/a.rs", "app/b.rs", "lib/x.rs", "tool/t.rs"]);
        // The top folder is "" and a folder with no file is an empty picture.
        assert_eq!(dir_of("main.rs"), "");
        assert_eq!(dir_of("a/b/c.rs"), "a/b");
        assert!(focus(&files, "nope").is_empty());
        // The picked folder stands first, with its own name as the files give it.
        let focused = city(&kept);
        assert_eq!(focused.districts[0].dir, "app");
        assert_eq!(focused.districts.iter().map(|d| d.dir.as_str()).collect::<Vec<_>>(), ["app", "lib", "tool"]);
        // A picked folder may keep more of its own files than the whole map keeps of any folder.
        let many: Vec<FileSpec> = (0..45).map(|i| spec(&format!("big/f{i}.rs"), 10)).collect();
        assert_eq!(city_limited(&many, 12, 60).buildings.len(), 45);
        assert_eq!(city(&many).buildings.len(), MAX_PER_DISTRICT);
    }

    #[test]
    fn the_view_can_reach_two_steps_out_in_both_directions() {
        let files = [
            leaning("app/a.rs", &["lib/b.rs"]),
            leaning("lib/b.rs", &["deep/c.rs"]),
            leaning("deep/c.rs", &["far/d.rs"]),
            leaning("far/d.rs", &[]),
            leaning("user/e.rs", &["app/a.rs"]),
            leaning("user2/f.rs", &["user/e.rs"]),
            leaning("stray/g.rs", &[]),
        ];
        let reached = |depth: u8| focus_reach(&files, "app", depth).into_iter().map(|(f, s)| (f.path, s)).collect::<Vec<_>>();
        let (one, two, three) = (reached(1), reached(2), reached(3));
        // One step: what app/a takes from (lib/b) and what takes from it (user/e).
        assert_eq!(one, [("app/a.rs".to_string(), 0), ("lib/b.rs".to_string(), 1), ("user/e.rs".to_string(), 1)]);
        // Two: and what those lean on or are leaned on by (deep/c, user2/f), marked as the second step.
        assert_eq!(two.len(), 5);
        assert!(two.contains(&("deep/c.rs".to_string(), 2)) && two.contains(&("user2/f.rs".to_string(), 2)));
        assert!(!two.iter().any(|(p, _)| p == "far/d.rs" || p == "stray/g.rs"));
        // Three reaches far/d; the unrelated file is never reached.
        assert!(three.contains(&("far/d.rs".to_string(), 3)) && !three.iter().any(|(p, _)| p == "stray/g.rs"));
        // The steps come in order, and depth 0 is the folder alone.
        assert!(two.windows(2).all(|w| w[0].1 <= w[1].1));
        assert_eq!(reached(0), [("app/a.rs".to_string(), 0)]);
        // `focus` is one step.
        assert_eq!(focus(&files, "app").len(), 3);
    }
}
