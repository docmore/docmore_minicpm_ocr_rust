//! PP-DocLayoutV3 ONNX layout detector and post-processing.
//!
//! Ports the Python pipeline: per-class NMS, image-area filtering,
//! containment-based merge-mode filtering, mask polygon extraction, box
//! unclipping, and the local reading-order fix-ups. OpenCV's cubic resize is
//! reproduced with the same a = -0.75 kernel; contour extraction is a pure-Rust
//! convex-hull + Douglas-Peucker approximation (coordinates may differ by a
//! few pixels; ADR-011).

use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

use image::{GrayImage, RgbImage};
use ort::environment::Environment;
use ort::session::Session;
use ort::session::builder::GraphOptimizationLevel;
use ort::value::Tensor;

use crate::error::{Error, Result};
use crate::geometry::polygon_overlap_ratio;
use crate::schema::LayoutBox;
use crate::settings::settings;

pub const LABEL_LIST: [&str; 25] = [
    "abstract",
    "algorithm",
    "aside_text",
    "chart",
    "content",
    "display_formula",
    "doc_title",
    "figure_title",
    "footer",
    "footer_image",
    "footnote",
    "formula_number",
    "header",
    "header_image",
    "image",
    "inline_formula",
    "number",
    "paragraph_title",
    "reference",
    "reference_content",
    "seal",
    "table",
    "text",
    "vertical_text",
    "vision_footnote",
];

pub const HEADING_LABELS: [&str; 3] = ["doc_title", "paragraph_title", "figure_title"];
pub const BODY_TEXT_LABELS: [&str; 6] = [
    "abstract",
    "aside_text",
    "content",
    "reference_content",
    "text",
    "vertical_text",
];

/// PP-DocLayoutV3 merge modes: chart/display_formula/doc_title/inline_formula/
/// paragraph_title keep only their outermost box; everything else unions.
pub fn layout_merge_mode(cls_id: i32) -> &'static str {
    match cls_id {
        3 | 5 | 6 | 15 | 17 => "large",
        _ => "union",
    }
}

pub const READING_ORDER_TEXT_LABELS: [&str; 10] = [
    "abstract",
    "content",
    "doc_title",
    "figure_title",
    "formula_number",
    "paragraph_title",
    "reference_content",
    "text",
    "vertical_text",
    "vision_footnote",
];

fn cubic_weights(frac: f64) -> [f64; 4] {
    // OpenCV INTER_CUBIC: a = -0.75.
    const A: f64 = -0.75;
    let x = frac;
    let w0 = ((A * (x + 1.0) - 5.0 * A) * (x + 1.0) + 8.0 * A) * (x + 1.0) - 4.0 * A;
    let w1 = ((A + 2.0) * x - (A + 3.0)) * x * x + 1.0;
    let x2 = 1.0 - x;
    let w2 = ((A + 2.0) * x2 - (A + 3.0)) * x2 * x2 + 1.0;
    let x3 = 2.0 - x;
    let w3 = ((A * x3 - 5.0 * A) * x3 + 8.0 * A) * x3 - 4.0 * A;
    [w0, w1, w2, w3]
}

/// Resize RGB8 to `size` with OpenCV's INTER_CUBIC kernel and border clamping.
pub fn resize_rgb_cubic(image: &RgbImage, target_w: u32, target_h: u32) -> RgbImage {
    let src_w = image.width() as usize;
    let src_h = image.height() as usize;
    let dst_w = target_w.max(1) as usize;
    let dst_h = target_h.max(1) as usize;
    let scale_x = src_w as f64 / dst_w as f64;
    let scale_y = src_h as f64 / dst_h as f64;
    let src = image.as_raw();
    let mut tmp = vec![0f32; dst_w * src_h * 3];
    // Horizontal pass.
    for y in 0..src_h {
        for x in 0..dst_w {
            let fx = (x as f64 + 0.5) * scale_x - 0.5;
            let sx = fx.floor() as i64;
            let frac = fx - sx as f64;
            let weights = cubic_weights(frac);
            for c in 0..3 {
                let mut sum = 0.0;
                for (k, weight) in weights.iter().enumerate() {
                    let sample = (sx + k as i64).clamp(0, src_w as i64 - 1) as usize;
                    sum += weight * src[(y * src_w + sample) * 3 + c] as f64;
                }
                tmp[(y * dst_w + x) * 3 + c] = sum as f32;
            }
        }
    }
    let mut out = RgbImage::new(dst_w as u32, dst_h as u32);
    let dst = out.as_mut();
    for y in 0..dst_h {
        let fy = (y as f64 + 0.5) * scale_y - 0.5;
        let sy = fy.floor() as i64;
        let frac = fy - sy as f64;
        let weights = cubic_weights(frac);
        for x in 0..dst_w {
            for c in 0..3 {
                let mut sum = 0.0;
                for (k, weight) in weights.iter().enumerate() {
                    let sample = (sy + k as i64).clamp(0, src_h as i64 - 1) as usize;
                    sum += weight * tmp[(sample * dst_w + x) * 3 + c] as f64;
                }
                dst[(y * dst_w + x) * 3 + c] = sum.round().clamp(0.0, 255.0) as u8;
            }
        }
    }
    out
}

/// Build ONNX feeds from an RGB image: normalized CHW image, im_shape and
/// scale_factor. Returns `(image_chw, scale_factor, original_size)`.
pub fn preprocess_layout_feeds(
    image: &RgbImage,
    target_size: u32,
) -> (Vec<f32>, [f32; 2], (u32, u32)) {
    let width = image.width();
    let height = image.height();
    let resized = resize_rgb_cubic(image, target_size, target_size);
    let size = target_size as usize;
    let raw = resized.as_raw();
    let mut chw = vec![0f32; 3 * size * size];
    for y in 0..size {
        for x in 0..size {
            let idx = (y * size + x) * 3;
            chw[y * size + x] = raw[idx] as f32 / 255.0;
            chw[size * size + y * size + x] = raw[idx + 1] as f32 / 255.0;
            chw[2 * size * size + y * size + x] = raw[idx + 2] as f32 / 255.0;
        }
    }
    let scale = [
        target_size as f32 / height as f32,
        target_size as f32 / width as f32,
    ];
    (chw, scale, (width, height))
}

fn box_area(box_row: &[f32]) -> f64 {
    (box_row[4] - box_row[2]).max(0.0) as f64 * (box_row[5] - box_row[3]).max(0.0) as f64
}

fn iou(box_a: &[f32], box_b: &[f32]) -> f64 {
    let x1 = box_a[2].max(box_b[2]) as f64;
    let y1 = box_a[3].max(box_b[3]) as f64;
    let x2 = box_a[4].min(box_b[4]) as f64;
    let y2 = box_a[5].min(box_b[5]) as f64;
    let inter = (x2 - x1 + 1.0).max(0.0) * (y2 - y1 + 1.0).max(0.0);
    let area_a =
        (box_a[4] - box_a[2] + 1.0).max(0.0) as f64 * (box_a[5] - box_a[3] + 1.0).max(0.0) as f64;
    let area_b =
        (box_b[4] - box_b[2] + 1.0).max(0.0) as f64 * (box_b[5] - box_b[3] + 1.0).max(0.0) as f64;
    let denom = area_a + area_b - inter;
    if denom > 0.0 { inter / denom } else { 0.0 }
}

fn layout_nms_indices(boxes: &[Vec<f32>], iou_same: f64, iou_diff: f64) -> Vec<usize> {
    if boxes.is_empty() {
        return Vec::new();
    }
    let mut indices: Vec<usize> = (0..boxes.len()).collect();
    indices.sort_by(|&a, &b| {
        boxes[b][1]
            .partial_cmp(&boxes[a][1])
            .unwrap_or(std::cmp::Ordering::Equal)
            .then(a.cmp(&b))
    });
    let mut selected = Vec::new();
    while !indices.is_empty() {
        let current = indices.remove(0);
        selected.push(current);
        let mut survivors = Vec::new();
        for idx in indices {
            let threshold = if boxes[idx][0] == boxes[current][0] {
                iou_same
            } else {
                iou_diff
            };
            if iou(&boxes[current], &boxes[idx]) < threshold {
                survivors.push(idx);
            }
        }
        indices = survivors;
    }
    selected
}

fn is_contained(box_a: &[f32], box_b: &[f32]) -> bool {
    let x1 = box_a[2].max(box_b[2]) as f64;
    let y1 = box_a[3].max(box_b[3]) as f64;
    let x2 = box_a[4].min(box_b[4]) as f64;
    let y2 = box_a[5].min(box_b[5]) as f64;
    let inter = (x2 - x1).max(0.0) * (y2 - y1).max(0.0);
    let area = (box_a[4] - box_a[2]).max(0.0) as f64 * (box_a[5] - box_a[3]).max(0.0) as f64;
    area > 0.0 && inter / area >= 0.9
}

fn check_containment(
    boxes: &[Vec<f32>],
    category_index: i32,
    mode: &str,
) -> (Vec<bool>, Vec<bool>) {
    let mut contains_other = vec![false; boxes.len()];
    let mut contained_by_other = vec![false; boxes.len()];
    for i in 0..boxes.len() {
        for j in 0..boxes.len() {
            if i == j {
                continue;
            }
            let category_matches = (mode == "large" && boxes[j][0] as i32 == category_index)
                || (mode == "small" && boxes[i][0] as i32 == category_index);
            if category_matches && is_contained(&boxes[i], &boxes[j]) {
                contained_by_other[i] = true;
                contains_other[j] = true;
            }
        }
    }
    (contains_other, contained_by_other)
}

fn layout_merge_keep_mask(boxes: &[Vec<f32>]) -> Vec<bool> {
    let mut keep = vec![true; boxes.len()];
    if boxes.is_empty() {
        return keep;
    }
    for category_index in 0..LABEL_LIST.len() as i32 {
        let mode = layout_merge_mode(category_index);
        if mode == "union" {
            continue;
        }
        let (contains_other, contained_by_other) = check_containment(boxes, category_index, mode);
        for idx in 0..keep.len() {
            if mode == "large" {
                keep[idx] &= !contained_by_other[idx];
            } else if mode == "small" {
                keep[idx] &= !contains_other[idx] || contained_by_other[idx];
            }
        }
    }
    keep
}

fn unclip_boxes(boxes: &mut [Vec<f32>], ratio: (f64, f64)) {
    if boxes.is_empty() {
        return;
    }
    let (width_ratio, height_ratio) = ratio;
    if (width_ratio - 1.0).abs() < f64::EPSILON && (height_ratio - 1.0).abs() < f64::EPSILON {
        return;
    }
    for row in boxes.iter_mut() {
        let x1 = row[2] as f64;
        let y1 = row[3] as f64;
        let x2 = row[4] as f64;
        let y2 = row[5] as f64;
        let width = x2 - x1;
        let height = y2 - y1;
        let center_x = x1 + width / 2.0;
        let center_y = y1 + height / 2.0;
        let new_w = width * width_ratio;
        let new_h = height * height_ratio;
        row[2] = (center_x - new_w / 2.0) as f32;
        row[3] = (center_y - new_h / 2.0) as f32;
        row[4] = (center_x + new_w / 2.0) as f32;
        row[5] = (center_y + new_h / 2.0) as f32;
    }
}

fn rect_from_box(box_row: &[f32]) -> Vec<[f64; 2]> {
    let x1 = box_row[2] as i32 as f64;
    let y1 = box_row[3] as i32 as f64;
    let x2 = box_row[4] as i32 as f64;
    let y2 = box_row[5] as i32 as f64;
    vec![[x1, y1], [x2, y1], [x2, y2], [x1, y2]]
}

fn cross(o: [f64; 2], a: [f64; 2], b: [f64; 2]) -> f64 {
    (a[0] - o[0]) * (b[1] - o[1]) - (a[1] - o[1]) * (b[0] - o[0])
}

fn convex_hull(mut points: Vec<[f64; 2]>) -> Vec<[f64; 2]> {
    points.sort_by(|a, b| {
        a[0].partial_cmp(&b[0])
            .unwrap_or(std::cmp::Ordering::Equal)
            .then(a[1].partial_cmp(&b[1]).unwrap_or(std::cmp::Ordering::Equal))
    });
    points.dedup();
    if points.len() <= 2 {
        return points;
    }
    let mut lower = Vec::new();
    for &p in &points {
        while lower.len() >= 2 && cross(lower[lower.len() - 2], lower[lower.len() - 1], p) <= 0.0 {
            lower.pop();
        }
        lower.push(p);
    }
    let mut upper = Vec::new();
    for &p in points.iter().rev() {
        while upper.len() >= 2 && cross(upper[upper.len() - 2], upper[upper.len() - 1], p) <= 0.0 {
            upper.pop();
        }
        upper.push(p);
    }
    lower.pop();
    upper.pop();
    lower.extend(upper);
    lower
}

fn polygon_perimeter(points: &[[f64; 2]]) -> f64 {
    if points.len() < 2 {
        return 0.0;
    }
    let mut sum = 0.0;
    for idx in 0..points.len() {
        let a = points[idx];
        let b = points[(idx + 1) % points.len()];
        sum += ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2)).sqrt();
    }
    sum
}

fn perpendicular_distance(point: [f64; 2], start: [f64; 2], end: [f64; 2]) -> f64 {
    let dx = end[0] - start[0];
    let dy = end[1] - start[1];
    let length = (dx * dx + dy * dy).sqrt();
    if length == 0.0 {
        return ((point[0] - start[0]).powi(2) + (point[1] - start[1]).powi(2)).sqrt();
    }
    ((dy * point[0] - dx * point[1] + end[0] * start[1] - end[1] * start[0]) / length).abs()
}

fn rdp(points: &[[f64; 2]], epsilon: f64) -> Vec<[f64; 2]> {
    if points.len() <= 2 {
        return points.to_vec();
    }
    let mut max_dist = 0.0;
    let mut index = 0;
    for i in 1..points.len() - 1 {
        let dist = perpendicular_distance(points[i], points[0], points[points.len() - 1]);
        if dist > max_dist {
            max_dist = dist;
            index = i;
        }
    }
    if max_dist > epsilon {
        let mut left = rdp(&points[..=index], epsilon);
        let right = rdp(&points[index..], epsilon);
        left.extend_from_slice(&right[1..]);
        left
    } else {
        vec![points[0], points[points.len() - 1]]
    }
}

fn polygon_to_quad(polygon: &[[f64; 2]]) -> Option<Vec<[f64; 2]>> {
    if polygon.len() < 3 {
        return None;
    }
    let hull = convex_hull(polygon.to_vec());
    if hull.len() < 3 {
        return None;
    }
    type Rect = (f64, [f64; 2], [f64; 2], f64, f64); // area, axis, origin, min_u, min_v
    let mut best: Option<Rect> = None;
    for idx in 0..hull.len() {
        let a = hull[idx];
        let b = hull[(idx + 1) % hull.len()];
        let angle = (b[1] - a[1]).atan2(b[0] - a[0]);
        let (sin, cos) = angle.sin_cos();
        let mut min_u = f64::INFINITY;
        let mut min_v = f64::INFINITY;
        let mut max_u = f64::NEG_INFINITY;
        let mut max_v = f64::NEG_INFINITY;
        for p in &hull {
            let u = p[0] * cos + p[1] * sin;
            let v = -p[0] * sin + p[1] * cos;
            min_u = min_u.min(u);
            min_v = min_v.min(v);
            max_u = max_u.max(u);
            max_v = max_v.max(v);
        }
        let area = (max_u - min_u) * (max_v - min_v);
        if best.is_none_or(|(best_area, ..)| area < best_area) {
            best = Some((area, [cos, sin], [max_u, max_v], min_u, min_v));
        }
    }
    let (_, axis, max_uv, min_u, min_v) = best?;
    let max_u = max_uv[0];
    let max_v = max_uv[1];
    let (cos, sin) = (axis[0], axis[1]);
    let to_world = |u: f64, v: f64| [u * cos - v * sin, u * sin + v * cos];
    let mut quad = vec![
        to_world(min_u, min_v),
        to_world(max_u, min_v),
        to_world(max_u, max_v),
        to_world(min_u, max_v),
    ];
    let center = [
        quad.iter().map(|p| p[0]).sum::<f64>() / 4.0,
        quad.iter().map(|p| p[1]).sum::<f64>() / 4.0,
    ];
    quad.sort_by(|a, b| {
        let aa = (a[1] - center[1]).atan2(a[0] - center[0]);
        let bb = (b[1] - center[1]).atan2(b[0] - center[0]);
        aa.partial_cmp(&bb).unwrap_or(std::cmp::Ordering::Equal)
    });
    let top_left_idx = quad
        .iter()
        .enumerate()
        .min_by(|(_, a), (_, b)| {
            (a[0] + a[1])
                .partial_cmp(&(b[0] + b[1]))
                .unwrap_or(std::cmp::Ordering::Equal)
        })
        .map(|(idx, _)| idx)
        .unwrap_or(0);
    quad.rotate_left(top_left_idx);
    Some(quad)
}

fn is_convex(prev: [f64; 2], point: [f64; 2], next: [f64; 2]) -> bool {
    let v1 = [point[0] - prev[0], point[1] - prev[1]];
    let v2 = [next[0] - point[0], next[1] - point[1]];
    v1[0] * v2[1] - v1[1] * v2[0] < 0.0
}

fn angle_between(v1: [f64; 2], v2: [f64; 2]) -> f64 {
    let n1 = (v1[0] * v1[0] + v1[1] * v1[1]).sqrt();
    let n2 = (v2[0] * v2[0] + v2[1] * v2[1]).sqrt();
    if n1 == 0.0 || n2 == 0.0 {
        return 0.0;
    }
    let dot = (v1[0] * v2[0] + v1[1] * v2[1]) / (n1 * n2);
    dot.clamp(-1.0, 1.0).acos().to_degrees()
}

fn extract_custom_vertices(
    polygon: &[[f64; 2]],
    max_allowed_dist_in: f64,
    sharp_angle_thresh: f64,
    max_dist_ratio: f64,
) -> Vec<[f64; 2]> {
    let poly = polygon;
    let point_count = poly.len();
    let max_allowed_dist = max_allowed_dist_in * max_dist_ratio;
    #[derive(Clone)]
    struct Info {
        index: usize,
        convex: bool,
        angle: f64,
        v1: [f64; 2],
        v2: [f64; 2],
    }
    let mut infos = Vec::with_capacity(point_count);
    for idx in 0..point_count {
        let prev = poly[(idx + point_count - 1) % point_count];
        let point = poly[idx];
        let next = poly[(idx + 1) % point_count];
        let v1 = [prev[0] - point[0], prev[1] - point[1]];
        let v2 = [next[0] - point[0], next[1] - point[1]];
        infos.push(Info {
            index: idx,
            convex: is_convex(prev, point, next),
            angle: angle_between(v1, v2),
            v1,
            v2,
        });
    }
    let concave_indices: Vec<usize> = infos
        .iter()
        .filter(|info| !info.convex)
        .map(|info| info.index)
        .collect();
    let mut preserve_concave: Vec<usize> = Vec::new();
    if !concave_indices.is_empty() {
        let mut groups: Vec<usize> = Vec::new();
        let mut current = vec![concave_indices[0]];
        for idx in 1..concave_indices.len() {
            if concave_indices[idx] == concave_indices[idx - 1] + 1
                || (concave_indices[idx - 1] == point_count - 1 && concave_indices[idx] == 0)
            {
                current.push(concave_indices[idx]);
            } else {
                if current.len() >= 2 {
                    groups.extend(current.iter().copied());
                }
                current = vec![concave_indices[idx]];
            }
        }
        if current.len() >= 2 {
            groups.extend(current.iter().copied());
        }
        if concave_indices.len() >= 2
            && concave_indices[0] == 0
            && concave_indices[concave_indices.len() - 1] == point_count - 1
        {
            if groups.contains(&0) && groups.contains(&(point_count - 1)) {
                preserve_concave.extend(groups.iter().copied());
            }
        } else {
            preserve_concave.extend(groups.iter().copied());
        }
    }
    let kept_points: Vec<usize> = infos
        .iter()
        .filter(|info| {
            info.convex || (preserve_concave.contains(&info.index) && info.angle >= 120.0)
        })
        .map(|info| info.index)
        .collect();
    let mut final_points: Vec<usize> = Vec::new();
    for idx in 0..kept_points.len() {
        let current_idx = kept_points[idx];
        let next_idx = kept_points[(idx + 1) % kept_points.len()];
        final_points.push(current_idx);
        let distance = ((poly[current_idx][0] - poly[next_idx][0]).powi(2)
            + (poly[current_idx][1] - poly[next_idx][1]).powi(2))
        .sqrt();
        if distance > max_allowed_dist && max_allowed_dist > 0.0 {
            let intermediate: Vec<usize> = if next_idx > current_idx {
                (current_idx + 1..next_idx).collect()
            } else {
                (current_idx + 1..point_count).chain(0..next_idx).collect()
            };
            if !intermediate.is_empty() {
                let needed = (distance / max_allowed_dist).ceil() as i64 - 1;
                if needed > 0 {
                    if intermediate.len() <= needed as usize {
                        final_points.extend(intermediate.iter().copied());
                    } else {
                        let step = intermediate.len() as f64 / needed as f64;
                        for i in 0..needed as usize {
                            final_points.push(intermediate[(i as f64 * step) as usize]);
                        }
                    }
                }
            }
        }
    }
    final_points.sort_unstable();
    final_points.dedup();
    let mut result = Vec::new();
    for idx in final_points {
        let info = &infos[idx];
        let point = poly[idx];
        if info.convex && (info.angle - sharp_angle_thresh).abs() < 1.0 {
            let n1 = (info.v1[0] * info.v1[0] + info.v1[1] * info.v1[1]).sqrt();
            let n2 = (info.v2[0] * info.v2[0] + info.v2[1] * info.v2[1]).sqrt();
            if n1 > 0.0 && n2 > 0.0 {
                let mut direction = [
                    info.v1[0] / n1 + info.v2[0] / n2,
                    info.v1[1] / n1 + info.v2[1] / n2,
                ];
                let norm = (direction[0] * direction[0] + direction[1] * direction[1]).sqrt();
                if norm > 0.0 {
                    direction = [direction[0] / norm, direction[1] / norm];
                    let distance = (n1 + n2) / 2.0;
                    result.push([
                        point[0] + direction[0] * distance,
                        point[1] + direction[1] * distance,
                    ]);
                    continue;
                }
            }
        }
        result.push(point);
    }
    result
}

fn normalize_layout_polygon(
    box_row: &[f32],
    polygon: Option<&[[f64; 2]]>,
    previous_polygon: Option<&[[f64; 2]]>,
) -> Vec<[f64; 2]> {
    let rect = rect_from_box(box_row);
    let Some(polygon) = polygon else {
        return rect;
    };
    if polygon.len() < 4 {
        return rect;
    }
    if let Some(quad) = polygon_to_quad(polygon) {
        if polygon_overlap_ratio(&rect, &quad, "union") >= 0.95 {
            return rect;
        }
        let iou_poly_quad = polygon_overlap_ratio(polygon, &quad, "union");
        let mut iou_pre = 0.0;
        if let Some(previous) = previous_polygon {
            iou_pre = polygon_overlap_ratio(previous, &rect, "small");
        }
        if iou_poly_quad >= 0.8 && iou_pre < 0.01 {
            return quad;
        }
    }
    polygon.to_vec()
}

fn mask_to_polygon(mask: &GrayImage, max_allowed_dist: f64) -> Option<Vec<[f64; 2]>> {
    let width = mask.width();
    let height = mask.height();
    if width == 0 || height == 0 {
        return None;
    }
    let mut points = Vec::new();
    for y in 0..height {
        for x in 0..width {
            if mask.get_pixel(x, y)[0] > 0 {
                points.push([x as f64, y as f64]);
            }
        }
    }
    if points.len() < 4 {
        return None;
    }
    let hull = convex_hull(points);
    if hull.len() < 4 {
        return None;
    }
    let epsilon = 0.004 * polygon_perimeter(&hull);
    let simplified = if epsilon > 0.0 {
        rdp(&hull, epsilon)
    } else {
        hull
    };
    if simplified.len() < 4 {
        return None;
    }
    Some(extract_custom_vertices(
        &simplified,
        max_allowed_dist,
        45.0,
        0.3,
    ))
}

fn extract_polygon_points_by_masks(
    boxes: &[Vec<f32>],
    masks: Option<&MaskTensor>,
    image_size: (u32, u32),
) -> Vec<Option<Vec<[f64; 2]>>> {
    let Some(masks) = masks else {
        return vec![None; boxes.len()];
    };
    let (width, height) = image_size;
    let mask_h = masks.height;
    let mask_w = masks.width;
    let scale_w = mask_w as f64 / width as f64;
    let scale_h = mask_h as f64 / height as f64;
    let max_box_w = boxes
        .iter()
        .map(|row| (row[4] - row[2]) as f64)
        .fold(f64::NEG_INFINITY, f64::max);
    let mut polygons: Vec<Option<Vec<[f64; 2]>>> = Vec::with_capacity(boxes.len());
    let mut output = Vec::with_capacity(boxes.len());
    for (idx, box_row) in boxes.iter().enumerate() {
        let x1f = box_row[2];
        let y1f = box_row[3];
        let x2f = box_row[4];
        let y2f = box_row[5];
        let x1 = x1f as i32;
        let y1 = y1f as i32;
        let x2 = x2f as i32;
        let y2 = y2f as i32;
        let box_w = x2 - x1;
        let box_h = y2 - y1;
        let polygon = if box_w <= 0 || box_h <= 0 {
            rect_from_box(box_row)
        } else {
            let xs = [
                (x1 as f64 * scale_w).round().clamp(0.0, mask_w as f64) as usize,
                (x2 as f64 * scale_w).round().clamp(0.0, mask_w as f64) as usize,
            ];
            let ys = [
                (y1 as f64 * scale_h).round().clamp(0.0, mask_h as f64) as usize,
                (y2 as f64 * scale_h).round().clamp(0.0, mask_h as f64) as usize,
            ];
            let cropped = masks.crop(idx, xs[0], ys[0], xs[1], ys[1]);
            match cropped {
                Some(grid) if grid.iter().any(|&value| value != 0) => {
                    let mut gray = GrayImage::new(box_w as u32, box_h as u32);
                    let src_h = ys[1].saturating_sub(ys[0]);
                    let src_w = xs[1].saturating_sub(xs[0]);
                    for oy in 0..box_h as usize {
                        let sy = if src_h == 0 {
                            0
                        } else {
                            (oy * src_h / box_h as usize).min(src_h - 1)
                        };
                        for ox in 0..box_w as usize {
                            let sx = if src_w == 0 {
                                0
                            } else {
                                (ox * src_w / box_w as usize).min(src_w - 1)
                            };
                            if grid[sy * src_w + sx] != 0 {
                                gray.put_pixel(ox as u32, oy as u32, image::Luma([255]));
                            }
                        }
                    }
                    let max_allowed_dist = if box_w as f64 > max_box_w * 0.6 {
                        box_w as f64
                    } else {
                        max_box_w
                    };
                    let mask_polygon = mask_to_polygon(&gray, max_allowed_dist).map(|points| {
                        points
                            .into_iter()
                            .map(|[x, y]| [x + x1 as f64, y + y1 as f64])
                            .collect::<Vec<_>>()
                    });
                    normalize_layout_polygon(
                        box_row,
                        mask_polygon.as_deref(),
                        polygons.last().and_then(|p| p.as_deref()),
                    )
                }
                _ => rect_from_box(box_row),
            }
        };
        output.push(
            polygon
                .iter()
                .map(|[x, y]| [*x, *y])
                .collect::<Vec<[f64; 2]>>(),
        );
        polygons.push(Some(polygon));
    }
    output.into_iter().map(Some).collect()
}

/// Masks tensor data: `count` masks of `height x width` (row-major).
#[derive(Debug, Clone)]
pub struct MaskTensor {
    pub width: usize,
    pub height: usize,
    pub count: usize,
    pub data: Vec<i32>,
}

impl MaskTensor {
    fn crop(&self, index: usize, x0: usize, y0: usize, x1: usize, y1: usize) -> Option<Vec<i32>> {
        if index >= self.count {
            return None;
        }
        let x1 = x1.min(self.width);
        let y1 = y1.min(self.height);
        let x0 = x0.min(x1);
        let y0 = y0.min(y1);
        if x0 == x1 || y0 == y1 {
            return None;
        }
        let mut out = Vec::with_capacity((x1 - x0) * (y1 - y0));
        for y in y0..y1 {
            let base = index * self.height * self.width + y * self.width;
            out.extend_from_slice(&self.data[base + x0..base + x1]);
        }
        Some(out)
    }
}

/// Turn raw ONNX outputs into layout boxes.
pub fn postprocess_layout(
    raw_boxes: &[Vec<f32>],
    image_size: (u32, u32),
    raw_masks: Option<&MaskTensor>,
    threshold: f64,
    layout_nms: bool,
    layout_unclip_ratio: (f64, f64),
    layout_merge_bboxes_mode: bool,
) -> Vec<LayoutBox> {
    // Python rounds bbox columns then keeps score > threshold and cls > -1.
    let mut boxes: Vec<Vec<f32>> = Vec::new();
    let mut mask_indices: Vec<usize> = Vec::new();
    for (idx, row) in raw_boxes.iter().enumerate() {
        let mut row = row.clone();
        for value in row.iter_mut().take(6).skip(2) {
            *value = value.round();
        }
        if row.len() >= 6 && row[1] as f64 > threshold && row[0] > -1.0 {
            boxes.push(row);
            mask_indices.push(idx);
        }
    }
    if boxes.is_empty() {
        return Vec::new();
    }
    let mut masks = raw_masks.map(|masks| MaskTensor {
        width: masks.width,
        height: masks.height,
        count: mask_indices.len(),
        data: mask_indices
            .iter()
            .flat_map(|&idx| {
                let start = idx * masks.height * masks.width;
                masks.data[start..start + masks.height * masks.width].to_vec()
            })
            .collect(),
    });

    if layout_nms {
        let selected = layout_nms_indices(&boxes, 0.6, 0.98);
        boxes = selected.iter().map(|&idx| boxes[idx].clone()).collect();
        if let Some(current) = &masks {
            let mut data = Vec::new();
            for &idx in &selected {
                let start = idx * current.height * current.width;
                data.extend_from_slice(
                    &current.data[start..start + current.height * current.width],
                );
            }
            masks = Some(MaskTensor {
                width: current.width,
                height: current.height,
                count: selected.len(),
                data,
            });
        }
    }

    let (width, height) = image_size;
    if boxes.len() > 1 && matches!(boxes[0].len(), 6..=8) {
        let image_index = LABEL_LIST
            .iter()
            .position(|&label| label == "image")
            .unwrap_or(14) as i32;
        let area_threshold = if width > height { 0.82 } else { 0.93 };
        let image_area = width as f64 * height as f64;
        let mut filtered: Vec<Vec<f32>> = Vec::new();
        let mut filtered_mask_indices = Vec::new();
        for (idx, row) in boxes.iter().enumerate() {
            if row[0] as i32 != image_index {
                filtered.push(row.clone());
                filtered_mask_indices.push(idx);
                continue;
            }
            let mut clipped = row.clone();
            clipped[2] = clipped[2].max(0.0);
            clipped[3] = clipped[3].max(0.0);
            clipped[4] = clipped[4].min(width as f32);
            clipped[5] = clipped[5].min(height as f32);
            if box_area(&clipped) <= area_threshold * image_area {
                filtered.push(row.clone());
                filtered_mask_indices.push(idx);
            }
        }
        if !filtered.is_empty() {
            boxes = filtered;
            if let Some(current) = &masks {
                let mut data = Vec::new();
                for &idx in &filtered_mask_indices {
                    let start = idx * current.height * current.width;
                    data.extend_from_slice(
                        &current.data[start..start + current.height * current.width],
                    );
                }
                masks = Some(MaskTensor {
                    width: current.width,
                    height: current.height,
                    count: filtered_mask_indices.len(),
                    data,
                });
            }
        }
    }

    if layout_merge_bboxes_mode {
        let keep = layout_merge_keep_mask(&boxes);
        boxes = boxes
            .iter()
            .enumerate()
            .filter(|(idx, _)| keep[*idx])
            .map(|(_, row)| row.clone())
            .collect();
        if let Some(current) = &masks {
            let mut data = Vec::new();
            let mut count = 0;
            for (idx, &kept) in keep.iter().enumerate() {
                if kept {
                    let start = idx * current.height * current.width;
                    data.extend_from_slice(
                        &current.data[start..start + current.height * current.width],
                    );
                    count += 1;
                }
            }
            masks = Some(MaskTensor {
                width: current.width,
                height: current.height,
                count,
                data,
            });
        }
    }

    if boxes.first().is_some_and(|row| row.len() == 7) {
        let mut order: Vec<usize> = (0..boxes.len()).collect();
        order.sort_by(|&a, &b| {
            boxes[a][6]
                .partial_cmp(&boxes[b][6])
                .unwrap_or(std::cmp::Ordering::Equal)
                .then(a.cmp(&b))
        });
        boxes = order.iter().map(|&idx| boxes[idx].clone()).collect();
        if let Some(current) = &masks {
            let mut data = Vec::new();
            for &idx in &order {
                let start = idx * current.height * current.width;
                data.extend_from_slice(
                    &current.data[start..start + current.height * current.width],
                );
            }
            masks = Some(MaskTensor {
                width: current.width,
                height: current.height,
                count: order.len(),
                data,
            });
        }
    } else if boxes.first().is_some_and(|row| row.len() == 8) {
        let mut order: Vec<usize> = (0..boxes.len()).collect();
        order.sort_by(|&a, &b| {
            boxes[a][6]
                .partial_cmp(&boxes[b][6])
                .unwrap_or(std::cmp::Ordering::Equal)
                .then(
                    boxes[b][7]
                        .partial_cmp(&boxes[a][7])
                        .unwrap_or(std::cmp::Ordering::Equal),
                )
                .then(a.cmp(&b))
        });
        boxes = order.iter().map(|&idx| boxes[idx].clone()).collect();
        if let Some(current) = &masks {
            let mut data = Vec::new();
            for &idx in &order {
                let start = idx * current.height * current.width;
                data.extend_from_slice(
                    &current.data[start..start + current.height * current.width],
                );
            }
            masks = Some(MaskTensor {
                width: current.width,
                height: current.height,
                count: order.len(),
                data,
            });
        }
    }

    let polygon_points = extract_polygon_points_by_masks(&boxes, masks.as_ref(), image_size);
    unclip_boxes(&mut boxes, layout_unclip_ratio);

    let mut results = Vec::new();
    for (idx, row) in boxes.iter().enumerate() {
        let cls_id = row[0] as i32;
        let x1 = row[2].max(0.0) as i32;
        let y1 = row[3].max(0.0) as i32;
        let x2 = (row[4] as i32).min(width as i32);
        let y2 = (row[5] as i32).min(height as i32);
        if x2 <= x1 || y2 <= y1 {
            continue;
        }
        let label = LABEL_LIST
            .get(cls_id as usize)
            .copied()
            .unwrap_or("text")
            .to_string();
        results.push(LayoutBox {
            cls_id,
            label,
            score: row[1] as f64,
            coordinate: [x1, y1, x2, y2],
            order: Some(idx as i32 + 1),
            polygon_points: polygon_points.get(idx).cloned().flatten(),
        });
    }
    results
}

fn horizontal_overlap_ratio(a: [i32; 4], b: [i32; 4]) -> f64 {
    let overlap = (a[2].min(b[2]) - a[0].max(b[0])).max(0);
    let min_width = (a[2] - a[0]).min(b[2] - b[0]).max(1);
    overlap as f64 / min_width as f64
}

fn heading_should_precede_body(heading: &LayoutBox, body: &LayoutBox) -> bool {
    let hb = heading.coordinate;
    let bb = body.coordinate;
    let heading_center_y = (hb[1] + hb[3]) as f64 / 2.0;
    let body_center_y = (bb[1] + bb[3]) as f64 / 2.0;
    if heading_center_y >= body_center_y {
        return false;
    }
    let vertical_gap = bb[1] - hb[3];
    if !(-4..=96).contains(&vertical_gap) {
        return false;
    }
    horizontal_overlap_ratio(hb, bb) >= 0.45
}

fn same_column_should_precede(upper: &LayoutBox, lower: &LayoutBox) -> bool {
    if upper.label != lower.label {
        return false;
    }
    if !["text", "content", "reference_content", "vertical_text"].contains(&upper.label.as_str()) {
        return false;
    }
    if upper.coordinate[1] >= lower.coordinate[1] {
        return false;
    }
    let vertical_gap = lower.coordinate[1] - upper.coordinate[3];
    if !(0..=8).contains(&vertical_gap) {
        return false;
    }
    horizontal_overlap_ratio(upper.coordinate, lower.coordinate) >= 0.45
}

/// Local heading/body and same-column swap pass (not used by the pipeline).
pub fn normalize_layout_order(boxes: &[LayoutBox]) -> Vec<LayoutBox> {
    let mut ordered = boxes.to_vec();
    let mut index = 0usize;
    while index + 1 < ordered.len() {
        let current = &ordered[index];
        let following = &ordered[index + 1];
        let swap = same_column_should_precede(following, current)
            || (BODY_TEXT_LABELS.contains(&current.label.as_str())
                && HEADING_LABELS.contains(&following.label.as_str())
                && heading_should_precede_body(following, current));
        if swap {
            ordered.swap(index, index + 1);
            index = index.saturating_sub(1);
        } else {
            index += 1;
        }
    }
    ordered
}

fn is_stacked_text(upper: &LayoutBox, lower: &LayoutBox) -> bool {
    if !READING_ORDER_TEXT_LABELS.contains(&upper.label.as_str()) {
        return false;
    }
    if !READING_ORDER_TEXT_LABELS.contains(&lower.label.as_str()) {
        return false;
    }
    let ub = upper.coordinate;
    let lb = lower.coordinate;
    if ub[3] > lb[1] + 4 {
        return false;
    }
    horizontal_overlap_ratio(ub, lb) >= 0.45
}

/// Fix local top-to-bottom inversions in the model's reading order.
pub fn normalize_reading_order(boxes: &[LayoutBox]) -> Vec<LayoutBox> {
    let mut ordered = boxes.to_vec();
    let mut changed = true;
    while changed {
        changed = false;
        for index in 0..ordered.len().saturating_sub(1) {
            let current = &ordered[index];
            let following = &ordered[index + 1];
            if is_stacked_text(following, current) {
                ordered.swap(index, index + 1);
                changed = true;
            }
        }
    }
    for (index, item) in ordered.iter_mut().enumerate() {
        if item.order.is_some() {
            item.order = Some(index as i32 + 1);
        }
    }
    ordered
}

// ---------------------------------------------------------------------------
// ONNX Runtime backend
// ---------------------------------------------------------------------------

fn known_python_ort_paths() -> Vec<PathBuf> {
    let suffix = [
        "Lib",
        "site-packages",
        "onnxruntime",
        "capi",
        if cfg!(windows) {
            "onnxruntime.dll"
        } else {
            "libonnxruntime.so"
        },
    ];
    let mut roots: Vec<PathBuf> = Vec::new();
    // Virtualenvs next to this crate (the Python project stays beside the
    // port as a reference) usually hold a recent, compatible runtime; prefer
    // them over system-wide installs.
    let base = crate::settings::base_dir();
    roots.push(base.join(".venv"));
    if let Some(parent) = base.parent()
        && let Ok(entries) = std::fs::read_dir(parent)
    {
        for entry in entries.flatten() {
            let venv = entry.path().join(".venv");
            if venv.is_dir() {
                roots.push(venv);
            }
        }
    }
    for key in ["CONDA_PREFIX", "VIRTUAL_ENV", "PYTHONHOME"] {
        if let Some(value) = std::env::var_os(key) {
            roots.push(PathBuf::from(value));
        }
    }
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        let programs = PathBuf::from(local).join("Programs").join("Python");
        if let Ok(entries) = std::fs::read_dir(programs) {
            for entry in entries.flatten() {
                roots.push(entry.path());
            }
        }
    }
    for key in ["USERPROFILE", "HOME"] {
        if let Some(home) = std::env::var_os(key) {
            for name in ["miniconda3", "anaconda3", "miniforge3"] {
                roots.push(PathBuf::from(&home).join(name));
            }
        }
    }
    roots.extend(
        [
            "C:/ProgramData/miniconda3",
            "C:/ProgramData/anaconda3",
            "D:/apps/miniconda3",
            "D:/apps/anaconda3",
            "/opt/conda",
            "/usr",
            "/usr/local",
        ]
        .iter()
        .map(PathBuf::from),
    );
    let mut out = Vec::new();
    for root in roots {
        let direct = root
            .join("onnxruntime")
            .join("capi")
            .join(if cfg!(windows) {
                "onnxruntime.dll"
            } else {
                "libonnxruntime.so"
            });
        out.push(direct);
        let mut candidate = root.clone();
        for part in suffix {
            candidate = candidate.join(part);
        }
        out.push(candidate);
    }
    out
}

fn dll_name() -> &'static str {
    if cfg!(windows) {
        "onnxruntime.dll"
    } else if cfg!(target_os = "macos") {
        "libonnxruntime.dylib"
    } else {
        "libonnxruntime.so"
    }
}

/// Locate an ONNX Runtime dynamic library.
pub fn find_ort_dylib() -> Option<PathBuf> {
    if let Some(value) = std::env::var_os("ORT_DYLIB_PATH") {
        let path = PathBuf::from(value);
        if path.is_file() {
            return Some(path);
        }
    }
    ort_dylib_candidates()
        .into_iter()
        .find(|path| path.is_file())
}

fn ort_dylib_candidates() -> Vec<PathBuf> {
    let mut candidates: Vec<PathBuf> = Vec::new();
    // An explicit path wins over discovered runtimes (which may be stale).
    if let Some(value) = std::env::var_os("ORT_DYLIB_PATH") {
        let path = PathBuf::from(value);
        if path.is_file() {
            candidates.push(path);
        }
    }
    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
    {
        candidates.push(dir.join(dll_name()));
        candidates.push(dir.join("lib").join(dll_name()));
    }
    if let Ok(cwd) = std::env::current_dir() {
        candidates.push(cwd.join(dll_name()));
    }
    candidates.extend(known_python_ort_paths());
    if let Some(path) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path) {
            candidates.push(dir.join(dll_name()));
        }
    }
    let mut unique: Vec<PathBuf> = Vec::new();
    for candidate in candidates {
        if candidate.is_file() && !unique.contains(&candidate) {
            unique.push(candidate);
        }
    }
    unique
}

static ORT_ENV: OnceLock<std::result::Result<Environment, String>> = OnceLock::new();

fn ort_environment() -> Result<Environment> {
    match ORT_ENV.get_or_init(|| {
        let mut tried: Vec<String> = Vec::new();
        // Try each candidate: a stale runtime on PATH must not shadow the
        // compatible one shipped with the project's virtualenv.
        for path in ort_dylib_candidates() {
            match ort::init_from(&path) {
                Ok(builder) => match builder.build() {
                    Ok(env) => return Ok(env),
                    Err(err) => tried.push(format!("{}: {err}", path.display())),
                },
                Err(err) => tried.push(format!("{}: {err}", path.display())),
            }
        }
        if tried.is_empty() {
            return Err("ONNX Runtime dynamic library not found (set ORT_DYLIB_PATH)".to_string());
        }
        Err(format!(
            "no compatible ONNX Runtime dynamic library (tried {})",
            tried.join("; ")
        ))
    }) {
        Ok(env) => Ok(env.clone()),
        Err(message) => Err(Error::runtime(message.clone())),
    }
}

/// Whether the ONNX layout stage can run (runtime library + model file).
pub fn layout_available() -> bool {
    let model_path = Path::new(&settings().layout_model_dir).join("inference.onnx");
    model_path.is_file() && ort_environment().is_ok()
}

/// ONNX Runtime wrapper around the PP-DocLayoutV3 layout model.
pub struct PPDocLayoutV3Onnx {
    session: Mutex<Session>,
    target_size: u32,
    _environment: Environment,
    pub layout_provider_requested: String,
    pub layout_providers_active: Vec<String>,
}

impl PPDocLayoutV3Onnx {
    pub fn new(
        model_dir: &Path,
        providers: Option<Vec<String>>,
        intra_op_threads: Option<usize>,
        requested_provider: Option<&str>,
        target_size: u32,
    ) -> Result<Self> {
        let model_path = model_dir.join("inference.onnx");
        if !model_path.exists() {
            return Err(Error::not_found(format!(
                "PP-DocLayoutV3 ONNX not found: {}",
                model_path.display()
            )));
        }
        let requested = requested_provider.unwrap_or("auto");
        let provider_list = providers.unwrap_or_else(|| vec!["CPUExecutionProvider".to_string()]);
        let requested_lower = requested.trim().to_ascii_lowercase();
        if requested_lower == "directml" || requested_lower == "cuda" {
            let name = if requested_lower == "directml" {
                "DmlExecutionProvider"
            } else {
                "CUDAExecutionProvider"
            };
            let message = if requested_lower == "directml" {
                "DmlExecutionProvider is unavailable. Install onnxruntime-directml.".to_string()
            } else {
                "CUDAExecutionProvider is unavailable. Install onnxruntime-gpu.".to_string()
            };
            let _ = name;
            return Err(Error::runtime(message));
        }
        if !["auto", "cpu", "directml", "cuda"].contains(&requested_lower.as_str()) {
            return Err(Error::value(format!(
                "Unsupported layout provider: {requested}"
            )));
        }
        let environment = ort_environment()?;
        let mut builder = Session::builder(&environment)
            .map_err(|err| Error::runtime(err.to_string()))?
            .with_optimization_level(GraphOptimizationLevel::Level3)
            .map_err(|err| Error::runtime(err.to_string()))?;
        if let Some(threads) = intra_op_threads
            && threads > 0
        {
            builder = builder
                .with_intra_threads(threads)
                .map_err(|err| Error::runtime(err.to_string()))?;
        }
        let session = builder
            .commit_from_file(&model_path)
            .map_err(|err| Error::runtime(err.to_string()))?;
        let layout_provider_requested = match requested_lower.as_str() {
            "directml" => "directml",
            "cuda" => "cuda",
            _ => "cpu",
        };
        Ok(Self {
            session: Mutex::new(session),
            target_size,
            _environment: environment,
            layout_provider_requested: layout_provider_requested.to_string(),
            layout_providers_active: provider_list,
        })
    }

    pub fn predict_image(
        &self,
        image: &RgbImage,
        threshold: f64,
        layout_nms: bool,
        layout_unclip_ratio: (f64, f64),
        layout_merge_bboxes_mode: bool,
    ) -> Result<Vec<LayoutBox>> {
        let (chw, scale_factor, image_size) = preprocess_layout_feeds(image, self.target_size);
        let size = self.target_size as usize;
        let im_shape = Tensor::from_array((
            [1_i64, 2_i64],
            vec![self.target_size as f32, self.target_size as f32],
        ))
        .map_err(|err| Error::runtime(err.to_string()))?;
        let image_tensor = Tensor::from_array(([1_i64, 3_i64, size as i64, size as i64], chw))
            .map_err(|err| Error::runtime(err.to_string()))?;
        let scale_tensor = Tensor::from_array(([1_i64, 2_i64], scale_factor.to_vec()))
            .map_err(|err| Error::runtime(err.to_string()))?;
        let mut session = self
            .session
            .lock()
            .map_err(|_| Error::runtime("layout session lock poisoned"))?;
        let outputs = session
            .run(ort::inputs![
                "im_shape" => im_shape,
                "image" => image_tensor,
                "scale_factor" => scale_tensor
            ])
            .map_err(|err| Error::runtime(err.to_string()))?;
        let (_, box_data) = outputs[0]
            .try_extract_tensor::<f32>()
            .map_err(|err| Error::runtime(err.to_string()))?;
        let raw_width = box_data.len() / 7;
        let mut raw_boxes: Vec<Vec<f32>> = Vec::with_capacity(raw_width);
        for idx in 0..raw_width {
            raw_boxes.push(box_data[idx * 7..(idx + 1) * 7].to_vec());
        }
        let mut masks = None;
        if outputs.len() > 2
            && let Ok((shape, mask_data)) = outputs[2].try_extract_tensor::<i32>()
        {
            let dims: Vec<usize> = shape.iter().map(|&value| value.max(0) as usize).collect();
            if dims.len() >= 3 {
                masks = Some(MaskTensor {
                    count: dims[dims.len() - 3],
                    height: dims[dims.len() - 2],
                    width: dims[dims.len() - 1],
                    data: mask_data.to_vec(),
                });
            }
        }
        Ok(postprocess_layout(
            &raw_boxes,
            image_size,
            masks.as_ref(),
            threshold,
            layout_nms,
            layout_unclip_ratio,
            layout_merge_bboxes_mode,
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resize_and_preprocess_shapes() {
        let image = RgbImage::from_pixel(100, 50, image::Rgb([255, 0, 0]));
        let resized = resize_rgb_cubic(&image, 800, 800);
        assert_eq!(resized.dimensions(), (800, 800));
        let (chw, scale, size) = preprocess_layout_feeds(&image, 800);
        assert_eq!(chw.len(), 3 * 800 * 800);
        assert_eq!(scale, [16.0, 8.0]);
        assert_eq!(size, (100, 50));
        assert!((chw[0] - 1.0).abs() < 1e-6);
    }

    #[test]
    fn order_fixes_stacked_blocks() {
        let mut lower = LayoutBox::new(0, "text", 1.0, [0, 100, 100, 200], Some(1));
        lower.polygon_points = None;
        let upper = LayoutBox::new(0, "text", 1.0, [0, 0, 100, 90], Some(2));
        let ordered = normalize_reading_order(&[lower, upper]);
        assert_eq!(ordered[0].coordinate[1], 0);
        assert_eq!(ordered[0].order, Some(1));
        assert_eq!(ordered[1].order, Some(2));
    }

    #[test]
    fn merge_modes() {
        assert_eq!(layout_merge_mode(3), "large");
        assert_eq!(layout_merge_mode(21), "union");
    }
}
