//! The chart screen: the call graph as nodes you can move and zoom, or the folder's files as a
//! city you can turn and look at from any side. Where things go and how they are seen is
//! `pado_core::chartlayout`; this paints it and takes the pointer.
use crate::i18n;
use crate::{Editor, ui::{self, c, pal}};
use gpui::{div, prelude::*, px, *};
use pado_core::chartlayout as lay;
use serde_json::Value;
use std::hash::{Hash, Hasher};

/// `a` toward `b` by `t` (0 is `a`, 1 is `b`), channel by channel.
/// About how wide a name is in the graph's monospace at 10.5px (a wide character two columns).
fn label_width(label: &str) -> f32 {
    label.chars().map(|ch| if ch.is_ascii() { 6.4 } else { 12.8 }).sum()
}

fn mix(a: u32, b: u32, t: f32) -> u32 {
    let at = |v: u32, shift: u32| ((v >> shift) & 255) as f32;
    let one = |shift: u32| (at(a, shift) + (at(b, shift) - at(a, shift)) * t.clamp(0.0, 1.0)).round() as u32;
    (one(16) << 16) | (one(8) << 8) | one(0)
}

fn polygon(window: &mut Window, origin: Point<Pixels>, pts: &[(f32, f32)], color: Rgba) {
    let mut path = PathBuilder::fill();
    for (i, p) in pts.iter().enumerate() {
        let at = origin + point(px(p.0), px(p.1));
        if i == 0 { path.move_to(at) } else { path.line_to(at) }
    }
    path.close();
    if let Ok(path) = path.build() {
        window.paint_path(path, color);
    }
}

fn stroke(window: &mut Window, origin: Point<Pixels>, a: (f32, f32), b: (f32, f32), width: f32, color: Rgba) {
    let mut path = PathBuilder::stroke(px(width));
    path.move_to(origin + point(px(a.0), px(a.1)));
    path.line_to(origin + point(px(b.0), px(b.1)));
    if let Ok(path) = path.build() {
        window.paint_path(path, color);
    }
}

/// A line through many points.
fn polyline(window: &mut Window, origin: Point<Pixels>, pts: &[(f32, f32)], width: f32, color: Rgba) {
    let mut path = PathBuilder::stroke(px(width));
    for (i, p) in pts.iter().enumerate() {
        let at = origin + point(px(p.0), px(p.1));
        if i == 0 { path.move_to(at) } else { path.line_to(at) }
    }
    if let Ok(path) = path.build() {
        window.paint_path(path, color);
    }
}

/// A line to the target with a small arrow head at it, so the direction of a call is seen.
fn arrow(window: &mut Window, origin: Point<Pixels>, from: (f32, f32), to: (f32, f32), reach: f32, width: f32, color: Rgba) {
    let (dx, dy) = (to.0 - from.0, to.1 - from.1);
    let len = (dx * dx + dy * dy).sqrt().max(0.001);
    let (ux, uy) = (dx / len, dy / len);
    // Stop at the edge of the node, not its middle.
    let tip = (to.0 - ux * reach, to.1 - uy * reach);
    stroke(window, origin, from, tip, width, color);
    let (back, side) = (6.0, 3.0);
    let base = (tip.0 - ux * back, tip.1 - uy * back);
    polygon(window, origin, &[tip, (base.0 - uy * side, base.1 + ux * side), (base.0 + uy * side, base.1 - ux * side)], color);
}

impl Editor {
    /// The chart: a row to choose how to see it, the picture, and what is picked.
    pub fn native_chart(&mut self, chart: Value, cx: &mut Context<Self>) -> Div {
        let p = pal();
        let view = ((self.panel_width - 28.).clamp(240., 900.), 360.);
        let Some(w) = self.workspace.as_mut() else { return div() };
        let city_view = w.chart_city;
        // The node picture's layout is kept while the same nodes and edges are shown.
        let nodes: Vec<Value> = chart["nodes"].as_array().cloned().unwrap_or_default().into_iter().take(60).collect();
        let edges_all: Vec<Value> = chart["edges"].as_array().cloned().unwrap_or_default();
        let index_of: std::collections::HashMap<String, usize> = nodes.iter().enumerate().map(|(i, n)| (n["id"].as_str().unwrap_or("").to_string(), i)).collect();
        let pairs: Vec<(usize, usize)> = edges_all.iter().filter_map(|e| Some((*index_of.get(e["from"].as_str()?)?, *index_of.get(e["to"].as_str()?)?))).collect();
        if !city_view {
            let mut key = std::collections::hash_map::DefaultHasher::new();
            nodes.iter().for_each(|n| n["id"].as_str().unwrap_or("").hash(&mut key));
            pairs.hash(&mut key);
            let key = key.finish();
            if w.node_layout.0 != key || w.node_layout.1.len() != nodes.len() {
                w.node_layout = (key, lay::force_layout(nodes.len(), &pairs));
            }
        }
        let (zoom, pan, cam, picked, links_mode) = (w.chart_zoom, w.chart_pan, w.chart_cam, w.chart_picked.clone(), w.chart_links);
        let (focus, dir_picked, depth) = (w.chart_focus.clone(), w.chart_dir.clone(), w.chart_depth);
        let files: Vec<lay::FileSpec> = w.city["files"].as_array().into_iter().flatten().filter_map(|f| Some(lay::FileSpec { path: f["path"].as_str()?.to_string(), lines: f["lines"].as_u64().unwrap_or(0).min(u32::MAX as u64) as u32, takes: f["takes"].as_array().into_iter().flatten().filter_map(|t| t.as_str().map(String::from)).collect() })).collect();
        let positions = w.node_layout.1.clone();
        let city_total = w.city["total"].as_u64().unwrap_or(files.len() as u64) as usize;
        let city_asked = !w.city.is_null();
        let city_error = w.city["error"].as_str().map(String::from);

        // The picture and what it says about what is picked: (label, path, line).
        // Narrowed to a folder: its files and the files across its dependencies, with room for more of its own.
        let (files, steps): (Vec<lay::FileSpec>, Vec<u8>) = match (&focus, city_view) {
            (Some(dir), true) => lay::focus_reach(&files, dir, depth).into_iter().unzip(),
            _ => {
                let n = files.len();
                (files, vec![0; n])
            }
        };
        let (picture, about, note, folder) = if city_view {
            let city = if focus.is_some() { lay::city_limited(&files, lay::MAX_DISTRICTS, 60) } else { lay::city(&files) };
            let (pic, picked_file, folder) = self.city_picture(&city, &files, &steps, cam, view, &picked, links_mode, &focus, &dir_picked, cx);
            let note = if let Some(error) = city_error { error } else if !city_asked { i18n::t("chart.city.reading").to_string() } else if files.is_empty() { i18n::t("chart.city.empty").to_string() } else { i18n::tr!("chart.city.note", n = city.buildings.len(), v = if focus.is_none() && city_total > city.buildings.len() { i18n::tr!("chart.city.of_total", city_total = city_total) } else { String::new() }, v2 = if focus.is_some() && files.len() > city.buildings.len() { i18n::tr!("chart.city.partial", n = files.len()) } else { String::new() }) };
            (pic, picked_file.map(|(path, lines, uses, used)| (path.clone(), i18n::tr!("chart.city.picked", lines = lines, uses = uses, used = used), path, 1usize)), note, folder)
        } else {
            let (pic, picked_node) = self.node_picture(&nodes, &pairs, &positions, zoom, pan, view, &picked, cx);
            let note = if nodes.is_empty() { i18n::t("chart.nodes.empty").to_string() } else { i18n::tr!("chart.nodes.note", n = nodes.len(), n2 = pairs.len()) };
            (pic, picked_node, note, None)
        };

        let mode_button = |id: usize, glyph: &'static str, on: bool, tip: &'static str, city: bool, cx: &mut Context<Self>| {
            ui::icon_segment(("chart-mode", id), glyph, on).tooltip(ui::tip(tip)).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                if let Some(w) = this.workspace.as_mut() {
                    w.chart_city = city;
                    w.chart_picked.clear();
                    if city && w.city.is_null() {
                        w.query_city();
                    }
                }
                cx.notify();
            }))
        };
        div().flex().flex_col().gap(px(8.))
            .child(div().flex().items_center().gap(px(6.))
                .child(ui::segmented()
                    .child(mode_button(0, "waypoints", !city_view, i18n::t("chart.mode.nodes.tip"), false, cx))
                    .child(mode_button(1, "box", city_view, i18n::t("chart.mode.city.tip"), true, cx)))
                .when(city_view, |v| v.child(ui::secondary("chart-links", match links_mode { 0 => i18n::t("chart.links.picked.btn"), 1 => i18n::t("chart.links.folders.btn"), 2 => i18n::t("chart.links.all.btn"), _ => i18n::t("chart.links.off.btn") }).tooltip(ui::tip(i18n::t("chart.links.tip"))).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
                    if let Some(w) = this.workspace.as_mut() {
                        w.chart_links = (w.chart_links + 1) % 4;
                    }
                    cx.notify();
                }))))
                .child(div().flex_1())
                .child(ui::icon_button("chart-zoom-out", "minus", 15., false).tooltip(ui::tip(i18n::t("chart.zoom_out.tip"))).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| { if let Some(w) = this.workspace.as_mut() { w.chart_zoom_by(0.8); } cx.notify(); })))
                .child(ui::icon_button("chart-zoom-in", "plus", 15., false).tooltip(ui::tip(i18n::t("chart.zoom_in.tip"))).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| { if let Some(w) = this.workspace.as_mut() { w.chart_zoom_by(1.25); } cx.notify(); })))
                .child(ui::icon_button("chart-reset", "refresh-cw", 14., false).tooltip(ui::tip(i18n::t("chart.reset.tip"))).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| { if let Some(w) = this.workspace.as_mut() { w.chart_reset(); } cx.notify(); }))))
            .when_some(focus.clone().filter(|_| city_view), |v, dir| v.child(div().flex().items_center().gap(px(8.))
                .child(ui::secondary("chart-unfocus", i18n::t("chart.unfocus.btn")).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
                    if let Some(w) = this.workspace.as_mut() {
                        w.chart_focus = None;
                        w.chart_picked.clear();
                    }
                    cx.notify();
                })))
                .child(div().flex_1().min_w(px(0.)).font(font(ui::MONO)).text_size(px(11.5)).text_color(c(p.fg2)).whitespace_nowrap().overflow_hidden().text_ellipsis().child(if dir.is_empty() { i18n::t("chart.root").to_string() } else { dir.clone() }))
                .child(ui::segmented()
                    .child(ui::segment("chart-depth-1", i18n::t("chart.depth_1.btn"), depth <= 1).tooltip(ui::tip(i18n::t("chart.depth_1.tip"))).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| { if let Some(w) = this.workspace.as_mut() { w.chart_depth = 1; w.chart_picked.clear(); } cx.notify(); })))
                    .child(ui::segment("chart-depth-2", i18n::t("chart.depth_2.btn"), depth == 2).tooltip(ui::tip(i18n::t("chart.depth_2.tip"))).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| { if let Some(w) = this.workspace.as_mut() { w.chart_depth = 2; w.chart_picked.clear(); } cx.notify(); })))
                    .child(ui::segment("chart-depth-3", i18n::t("chart.depth_3.btn"), depth >= 3).tooltip(ui::tip(i18n::t("chart.depth_3.tip"))).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| { if let Some(w) = this.workspace.as_mut() { w.chart_depth = 3; w.chart_picked.clear(); } cx.notify(); }))))))
            .child(ui::muted(note).text_size(px(11.5)))
            .child(picture)
            .when_some(folder, |v, (dir, name, files_n, leans, leaned, focused)| {
                v.child(ui::card().flex_row().items_center().gap(px(8.))
                    .child(div().flex_1().min_w(px(0.)).flex().flex_col().gap(px(2.))
                        .child(div().font(font(ui::MONO)).text_size(px(12.)).whitespace_nowrap().overflow_hidden().text_ellipsis().child(i18n::tr!("chart.folder", name = name)))
                        .child(div().text_size(px(11.5)).text_color(c(p.fg3)).child(i18n::tr!("chart.folder.stats", files_n = files_n, leans = leans, leaned = leaned))))
                    .when(!focused, |v| v.child(ui::secondary("chart-focus", i18n::t("chart.focus.btn")).tooltip(ui::tip(i18n::t("chart.focus.tip"))).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                        if let Some(w) = this.workspace.as_mut() {
                            w.chart_focus = Some(dir.clone());
                            w.chart_picked.clear();
                            w.chart_reset();
                        }
                        cx.notify();
                    })))))
            })
            .when_some(about, |v, (label, detail, path, line)| {
                v.child(ui::card().flex_row().items_center().gap(px(8.))
                    .child(div().flex_1().min_w(px(0.)).flex().flex_col().gap(px(2.))
                        .child(div().font(font(ui::MONO)).text_size(px(12.)).whitespace_nowrap().overflow_hidden().text_ellipsis().child(label))
                        .child(div().text_size(px(11.5)).text_color(c(p.fg3)).whitespace_nowrap().overflow_hidden().text_ellipsis().child(if detail.is_empty() { path.clone() } else { format!("{path} · {detail}") })))
                    .child(ui::secondary("chart-open", i18n::t("chart.open.btn")).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                        let root = this.workspace.as_ref().and_then(|w| w.root.clone());
                        if let Some(root) = root {
                            let target = root.join(&path);
                            if pado_core::places::inside(&root, &target) {
                                this.load(target, cx);
                                let row = line.saturating_sub(1).min(this.text().len_lines().saturating_sub(1));
                                this.head = this.text().line_to_char(row);
                                this.anchor = this.head;
                            }
                        }
                        cx.notify();
                    }))))
            })
    }

    /// The frame both pictures sit in: it takes the drag and the wheel.
    fn chart_frame(&self, view: (f32, f32), cx: &mut Context<Self>) -> Stateful<Div> {
        let p = pal();
        div().id("chart-frame").relative().w(px(view.0)).h(px(view.1)).flex_none().rounded(px(ui::CARD_RADIUS)).border_1().border_color(c(p.line)).bg(c(p.sunken)).overflow_hidden()
            .cursor(CursorStyle::PointingHand)
            .on_mouse_down(MouseButton::Left, cx.listener(|this, e: &MouseDownEvent, _, cx| {
                if let Some(w) = this.workspace.as_mut() {
                    w.chart_drag = Some((f32::from(e.position.x), f32::from(e.position.y)));
                    w.chart_moved = 0.0;
                }
                cx.notify();
            }))
            .on_scroll_wheel(cx.listener(|this, e: &ScrollWheelEvent, _, cx| {
                let dy = f32::from(e.delta.pixel_delta(px(16.)).y);
                if let Some(w) = this.workspace.as_mut() {
                    w.chart_zoom_by((1.0 + dy * 0.002).clamp(0.8, 1.25));
                }
                cx.notify();
                cx.stop_propagation();
            }))
    }

    /// The call graph: a dot for each name, an arrow for each call, laid out by the force layout.
    fn node_picture(&mut self, nodes: &[Value], pairs: &[(usize, usize)], layout: &[(f32, f32)], zoom: f32, pan: (f32, f32), view: (f32, f32), picked: &str, cx: &mut Context<Self>) -> (Stateful<Div>, Option<(String, String, String, usize)>) {
        let p = pal();
        let at = |i: usize| -> (f32, f32) {
            let (x, y) = layout.get(i).copied().unwrap_or((0.0, 0.0));
            (view.0 / 2.0 + x * (view.0 / 2.0 - 34.0) * zoom + pan.0, view.1 / 2.0 + y * (view.1 / 2.0 - 26.0) * zoom + pan.1)
        };
        let mut degree = vec![0usize; nodes.len()];
        for (a, b) in pairs {
            degree[*a] += 1;
            degree[*b] += 1;
        }
        // Names are written for the busiest few and for the one picked; the rest say theirs when pointed at.
        let mut busiest: Vec<usize> = (0..nodes.len()).collect();
        busiest.sort_by(|a, b| degree[*b].cmp(&degree[*a]).then(a.cmp(b)));
        let named: std::collections::HashSet<usize> = busiest.into_iter().take(8).collect();
        let picked_at = nodes.iter().position(|n| n["id"].as_str() == Some(picked));
        let lines: Vec<((f32, f32), (f32, f32), bool)> = pairs.iter().map(|(a, b)| (at(*a), at(*b), picked_at.is_some_and(|k| k == *a || k == *b))).collect();
        let (calm, hot) = (p.fg4, p.fg2);
        let about = picked_at.map(|k| {
            let n = &nodes[k];
            (n["label"].as_str().unwrap_or(i18n::t("chart.name")).to_string(), i18n::tr!("chart.calls", v = degree[k]), n["path"].as_str().unwrap_or("").to_string(), n["line"].as_u64().unwrap_or(1) as usize)
        });
        let frame = self.chart_frame(view, cx)
            .child(canvas(|_, _, _| (), move |bounds, _, window, _| {
                for (a, b, on) in &lines {
                    arrow(window, bounds.origin, *a, *b, 7.0, if *on { 1.6 } else { 1.0 }, c(if *on { hot } else { calm }));
                }
            }).absolute().size_full())
            .children(nodes.iter().enumerate().map(|(i, n)| {
                let (x, y) = at(i);
                let (id, label) = (n["id"].as_str().unwrap_or("").to_string(), n["label"].as_str().unwrap_or(i18n::t("chart.name")).to_string());
                let on = picked_at == Some(i);
                let r = if on { 7.0 } else { 5.0 + (degree[i] as f32).sqrt().min(3.0) };
                let tip = label.clone();
                div().absolute().left(px(x - r)).top(px(y - r)).child(
                    div().id(("chart-node", i)).size(px(r * 2.)).rounded(px(r)).border_1().border_color(c(if on { p.accent } else { p.fg3 })).bg(c(if on { p.accent } else { p.raised }))
                        .hover(move |s| s.border_color(c(p.fg)).bg(c(p.fg3)))
                        .cursor(CursorStyle::PointingHand)
                        .tooltip(ui::tip_owned(tip))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if let Some(w) = this.workspace.as_mut().filter(|w| w.chart_moved <= 4.0) {
                                w.chart_picked = id.clone();
                            }
                            cx.notify();
                        })),
                )
                // A name that would run past the right edge is written to the dot's left instead.
                .when(named.contains(&i) || on, |v| {
                    let wide = label_width(&label);
                    let left = if x + r + 4. + wide > view.0 - 6. { -(wide + 4.) } else { r * 2. + 4. };
                    v.child(div().absolute().left(px(left)).top(px(r - 7.)).font(font(ui::MONO)).text_size(px(10.5)).text_color(c(if on { p.fg } else { p.fg2 })).whitespace_nowrap().child(label))
                })
            }));
        (frame, about)
    }

    /// The files as a city: a ground for each folder, a building for each file, turned by the drag.
    fn city_picture(&mut self, city: &lay::City, files: &[lay::FileSpec], steps: &[u8], cam: lay::Camera, view: (f32, f32), picked: &str, links_mode: u8, focus: &Option<String>, dir_picked: &Option<String>, cx: &mut Context<Self>) -> (Stateful<Div>, Option<(String, u32, usize, usize)>, Option<(String, String, usize, usize, usize, bool)>) {
        let p = pal();
        let faces = lay::faces(city, &cam, view);
        let grounds: Vec<[(f32, f32); 4]> = (0..city.districts.len()).map(|d| lay::ground(city, &cam, view, d)).collect();
        let picked_building = city.buildings.iter().position(|b| files.get(b.file).is_some_and(|f| f.path == picked));
        let pairs = lay::links(city, files);
        // The folder picked, and how it stands to the others.
        let dir_at = dir_picked.as_ref().and_then(|d| city.districts.iter().position(|x| x.dir == *d));
        let focus_at = focus.as_ref().and_then(|d| city.districts.iter().position(|x| x.dir == *d));
        let folder = dir_at.map(|k| {
            let all = lay::district_links(city, files);
            (city.districts[k].dir.clone(), city.districts[k].name.clone(), city.buildings.iter().filter(|b| b.district == k).count(), all.iter().filter(|l| l.from == k).count(), all.iter().filter(|l| l.to == k).count(), focus.as_deref() == Some(city.districts[k].dir.as_str()))
        });
        let hot_ground: Vec<u8> = (0..city.districts.len()).map(|d| if Some(d) == dir_at { 2 } else if Some(d) == focus_at { 1 } else { 0 }).collect();
        let ground_boxes: Vec<(usize, (f32, f32, f32, f32))> = grounds.iter().enumerate().map(|(i, q)| (i, q.iter().fold((f32::MAX, f32::MAX, f32::MIN, f32::MIN), |m, p| (m.0.min(p.0), m.1.min(p.1), m.2.max(p.0), m.3.max(p.1))))).collect();
        let about = picked_building.and_then(|i| files.get(city.buildings[i].file).map(|f| (f.path.clone(), f.lines, pairs.iter().filter(|(a, _)| *a == i).count(), pairs.iter().filter(|(_, b)| *b == i).count())));
        // The arches to draw: those of the building picked, or all (the first four hundred), or none.
        // Each is its points on the screen and how it stands to the building picked.
        let mut arches: Vec<(Vec<(f32, f32)>, u8)> = vec![];
        for (from, to) in pairs.iter().take(if links_mode == 2 { 400 } else { usize::MAX }) {
            let how = match picked_building { Some(k) if *from == k => 1u8, Some(k) if *to == k => 2, _ => 0 };
            if links_mode == 3 || links_mode == 1 || (links_mode == 0 && how == 0) {
                continue;
            }
            arches.push((lay::arc(city, &cam, view, *from, *to), how));
        }
        // Gathered by folder: an arch for each pair of districts that lean on each other, as thick as how many
        // files lean across; the ones at the picked building's own district are brighter.
        let picked_district = picked_building.map(|k| city.buildings[k].district);
        let mut folder_arches: Vec<(Vec<(f32, f32)>, f32, u8, usize)> = vec![];
        if links_mode == 1 {
            let all = lay::district_links(city, files);
            for l in all.iter().take(40) {
                let both = all.iter().any(|o| o.from == l.to && o.to == l.from);
                let how = match picked_district { Some(d) if l.from == d => 1u8, Some(d) if l.to == d => 2, _ => 0 };
                folder_arches.push((lay::district_arc(city, &cam, view, l.from, l.to, if both { 1.0 } else { 0.0 }), 1.2 + (l.count as f32).log2().min(4.0) * 0.9, how, l.count));
            }
            folder_arches.sort_by_key(|(_, _, how, _)| u8::from(*how != 0));
        }
        // The lines of the picked building are drawn last, so they lie over the rest.
        arches.sort_by_key(|(_, how)| u8::from(*how != 0));
        // The box each building takes on the screen, in the order they are drawn, for pressing on.
        let mut boxes: Vec<(usize, (f32, f32, f32, f32))> = vec![];
        for f in &faces {
            let (x0, y0, x1, y1) = f.pts.iter().fold((f32::MAX, f32::MAX, f32::MIN, f32::MIN), |m, q| (m.0.min(q.0), m.1.min(q.1), m.2.max(q.0), m.3.max(q.1)));
            match boxes.iter_mut().find(|(b, _)| *b == f.building) {
                Some((_, m)) => *m = (m.0.min(x0), m.1.min(y0), m.2.max(x1), m.3.max(y1)),
                None => boxes.push((f.building, (x0, y0, x1, y1))),
            }
        }
        // Brighter for a longer file; the one picked is ivory. Ink and grey, no colour of its own.
        let tallest = city.buildings.iter().map(|b| b.h).fold(1.0_f32, f32::max);
        let shades: Vec<f32> = city.buildings.iter().map(|b| (b.h / tallest).clamp(0.0, 1.0)).collect();
        // The farther a file was reached, the darker its building, so the first ring stands out.
        let dim: Vec<f32> = city.buildings.iter().map(|b| match steps.get(b.file).copied().unwrap_or(0) { 0 | 1 => 0.0, 2 => 0.45, _ => 0.7 }).collect();
        let (ground_fill, ground_edge, low, high, lit, dark, calm, soft) = (p.panel, p.line_strong, p.fg4, p.fg2, p.accent, p.window, p.fg4, p.fg2);
        let counts: Vec<(f32, f32, usize)> = folder_arches.iter().filter(|(_, _, _, n)| *n >= 2 || folder_arches.len() <= 12).map(|(line, _, _, n)| (line[line.len() / 2].0, line[line.len() / 2].1, *n)).collect();
        let folder_paint = folder_arches.clone();
        let labels: Vec<(String, f32, f32)> = grounds.iter().zip(&city.districts).map(|(q, d)| ((if d.name.chars().count() > 22 { format!("…{}", d.name.chars().rev().take(21).collect::<Vec<_>>().into_iter().rev().collect::<String>()) } else { d.name.clone() }), q.iter().map(|x| x.0).sum::<f32>() / 4.0, q.iter().map(|x| x.1).fold(f32::MIN, f32::max))).collect();
        let faces_paint = faces.clone();
        let frame = self.chart_frame(view, cx)
            .child(canvas(|_, _, _| (), move |bounds, _, window, _| {
                for (d, q) in grounds.iter().enumerate() {
                    // The folder picked is lit a little and edged in ivory; the one narrowed to, only edged.
                    polygon(window, bounds.origin, q, c(if hot_ground[d] == 2 { mix(ground_fill, lit, 0.16) } else { ground_fill }));
                    for i in 0..4 {
                        stroke(window, bounds.origin, q[i], q[(i + 1) % 4], if hot_ground[d] > 0 { 1.6 } else { 1.0 }, c(if hot_ground[d] > 0 { lit } else { ground_edge }));
                    }
                }
                for f in &faces_paint {
                    let top = if Some(f.building) == picked_building { lit } else { mix(mix(low, high, shades[f.building]), dark, dim[f.building]) };
                    let color = if f.top { top } else { mix(top, dark, 1.0 - f.shade) };
                    polygon(window, bounds.origin, &f.pts, c(color));
                    for i in 0..4 {
                        stroke(window, bounds.origin, f.pts[i], f.pts[(i + 1) % 4], 0.6, c(mix(color, dark, 0.5)));
                    }
                }
                // Over the buildings: who leans on whom. The picked building's own take an arrow head
                // at the end that is leaned on; the rest are only lines.
                for (line, how) in &arches {
                    let (width, color) = match how { 1 => (1.6, lit), 2 => (1.2, soft), _ => (0.8, calm) };
                    polyline(window, bounds.origin, line, width, c(color));
                    if *how != 0 && line.len() >= 2 {
                        let (a, b) = (line[line.len() - 2], line[line.len() - 1]);
                        arrow(window, bounds.origin, a, b, 0.0, width, c(color));
                    }
                }
                for (line, width, how, _) in &folder_paint {
                    let color = match how { 1 => lit, 2 => soft, _ => mix(calm, soft, 0.5) };
                    polyline(window, bounds.origin, line, *width, c(color));
                    if line.len() >= 2 {
                        arrow(window, bounds.origin, line[line.len() - 2], line[line.len() - 1], 0.0, *width, c(color));
                    }
                }
            }).absolute().size_full())
            .children(counts.into_iter().map(|(x, y, n)| div().absolute().left(px(x - 11.)).top(px(y - 8.)).w(px(22.)).h(px(16.)).flex().items_center().justify_center().rounded(px(8.)).bg(c(p.panel)).border_1().border_color(c(p.line_strong)).text_size(px(10.)).text_color(c(p.fg2)).child(format!("{n}"))))
            .children(labels.into_iter().map(|(name, x, y)| div().absolute().left(px(x - 60.)).top(px(y + 2.)).w(px(120.)).flex().justify_center().text_size(px(10.)).text_color(c(p.fg3)).whitespace_nowrap().child(name)))
            .children(ground_boxes.into_iter().map(|(d, (x0, y0, x1, y1))| {
                let (dir, name) = (city.districts[d].dir.clone(), city.districts[d].name.clone());
                div().id(("chart-ground", d)).absolute().left(px(x0)).top(px(y0)).w(px((x1 - x0).max(4.))).h(px((y1 - y0).max(4.)))
                    .cursor(CursorStyle::PointingHand)
                    .tooltip(ui::tip_owned(i18n::tr!("chart.folder", name = name)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(w) = this.workspace.as_mut().filter(|w| w.chart_moved <= 4.0) {
                            w.chart_dir = Some(dir.clone());
                            w.chart_picked.clear();
                        }
                        cx.notify();
                    }))
            }))
            .children(boxes.into_iter().map(|(b, (x0, y0, x1, y1))| {
                let (path, lines) = files.get(city.buildings[b].file).map(|f| (f.path.clone(), f.lines)).unwrap_or_default();
                let tip = i18n::tr!("chart.building.tip", path = path, lines = lines);
                let own_dir = city.districts[city.buildings[b].district].dir.clone();
                div().id(("chart-building", b)).absolute().left(px(x0)).top(px(y0)).w(px((x1 - x0).max(4.))).h(px((y1 - y0).max(4.)))
                    .cursor(CursorStyle::PointingHand)
                    .tooltip(ui::tip_owned(tip))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(w) = this.workspace.as_mut().filter(|w| w.chart_moved <= 4.0) {
                            w.chart_picked = path.clone();
                            w.chart_dir = Some(own_dir.clone());
                        }
                        cx.notify();
                    }))
            }));
        (frame, about, folder)
    }
}
