//! Axis-aligned overlap geometry for layout box filtering and merging.

use geo::{Area, BooleanOps, Coord, LineString, Polygon};

use crate::schema::LayoutBox;

fn area(bbox: &[i32; 4]) -> f64 {
    (bbox[2] - bbox[0]).max(0) as f64 * (bbox[3] - bbox[1]).max(0) as f64
}

fn overlap_ratio(bbox_a: &[i32; 4], bbox_b: &[i32; 4], mode: &str) -> f64 {
    let x1 = bbox_a[0].max(bbox_b[0]);
    let y1 = bbox_a[1].max(bbox_b[1]);
    let x2 = bbox_a[2].min(bbox_b[2]);
    let y2 = bbox_a[3].min(bbox_b[3]);
    let inter = (x2 - x1).max(0) as f64 * (y2 - y1).max(0) as f64;
    let area_a = area(bbox_a);
    let area_b = area(bbox_b);
    let denom = match mode {
        "small" => area_a.min(area_b),
        "large" => area_a.max(area_b),
        _ => area_a + area_b - inter,
    };
    if denom > 0.0 { inter / denom } else { 0.0 }
}

fn polygon_from_points(points: &[[f64; 2]]) -> Option<Polygon<f64>> {
    if points.len() < 3 {
        return None;
    }
    let mut coords: Vec<Coord<f64>> = points.iter().map(|p| Coord { x: p[0], y: p[1] }).collect();
    let first = coords[0];
    if coords.last().copied() != Some(first) {
        coords.push(first);
    }
    Some(Polygon::new(LineString::new(coords), Vec::new()))
}

/// Polygon intersection ratio. Mirrors `_polygon_overlap_ratio`; invalid or
/// degenerate polygons contribute zero area (shapely's `buffer(0)` fallback is
/// approximated by the raw polygon, which is the common case).
pub fn polygon_overlap_ratio(polygon_a: &[[f64; 2]], polygon_b: &[[f64; 2]], mode: &str) -> f64 {
    let (Some(poly_a), Some(poly_b)) = (
        polygon_from_points(polygon_a),
        polygon_from_points(polygon_b),
    ) else {
        return 0.0;
    };
    let area_a = poly_a.unsigned_area();
    let area_b = poly_b.unsigned_area();
    if area_a <= 0.0 || area_b <= 0.0 {
        return 0.0;
    }
    let intersection = poly_a.intersection(&poly_b).unsigned_area();
    let denom = match mode {
        "small" => area_a.min(area_b),
        "large" => area_a.max(area_b),
        _ => poly_a.union(&poly_b).unsigned_area(),
    };
    if denom > 0.0 {
        intersection / denom
    } else {
        0.0
    }
}

/// Drop tiny / overlapping boxes, keeping the larger of overlapping regions
/// except for the special image/table/seal/chart cases.
pub fn filter_overlap_boxes(boxes: &[LayoutBox]) -> Vec<LayoutBox> {
    let boxes: Vec<&LayoutBox> = boxes.iter().filter(|b| b.label != "reference").collect();
    let mut dropped = vec![false; boxes.len()];
    for i in 0..boxes.len() {
        let box_i = boxes[i];
        let [x1, y1, x2, y2] = box_i.coordinate;
        if x2 - x1 < 6 || y2 - y1 < 6 {
            dropped[i] = true;
        }
        for j in (i + 1)..boxes.len() {
            if dropped[i] || dropped[j] {
                continue;
            }
            let box_j = boxes[j];
            let overlap = overlap_ratio(&box_i.coordinate, &box_j.coordinate, "small");
            if (box_i.label == "inline_formula" || box_j.label == "inline_formula") && overlap > 0.5
            {
                if box_i.label == "inline_formula" {
                    dropped[i] = true;
                }
                if box_j.label == "inline_formula" {
                    dropped[j] = true;
                }
                continue;
            }
            if overlap > 0.7 {
                if let (Some(poly_i), Some(poly_j)) = (&box_i.polygon_points, &box_j.polygon_points)
                {
                    let polygon_overlap = polygon_overlap_ratio(poly_i, poly_j, "small");
                    if polygon_overlap < 0.7 {
                        continue;
                    }
                }
                let area_i = area(&box_i.coordinate);
                let area_j = area(&box_j.coordinate);
                let labels = [box_i.label.as_str(), box_j.label.as_str()];
                let has_special = labels
                    .iter()
                    .any(|label| ["image", "table", "seal", "chart"].contains(label));
                let distinct_labels = box_i.label != box_j.label;
                if has_special && distinct_labels {
                    let has_table = labels.contains(&"table");
                    let subset_special = labels
                        .iter()
                        .all(|label| ["table", "image", "seal", "chart"].contains(label));
                    if !has_table || subset_special {
                        continue;
                    }
                }
                if area_i >= area_j {
                    dropped[j] = true;
                } else {
                    dropped[i] = true;
                }
            }
        }
    }
    boxes
        .into_iter()
        .enumerate()
        .filter(|(idx, _)| !dropped[*idx])
        .map(|(_, b)| b.clone())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bx(label: &str, c: [i32; 4]) -> LayoutBox {
        LayoutBox::new(0, label, 1.0, c, Some(1))
    }

    #[test]
    fn overlap_math() {
        assert_eq!(
            overlap_ratio(&[0, 0, 10, 10], &[0, 0, 10, 10], "union"),
            1.0
        );
        assert_eq!(
            overlap_ratio(&[0, 0, 10, 10], &[20, 20, 30, 30], "small"),
            0.0
        );
    }

    #[test]
    fn drops_tiny_and_reference() {
        let boxes = vec![
            bx("reference", [0, 0, 100, 100]),
            bx("text", [0, 0, 5, 50]),
            bx("text", [10, 10, 50, 50]),
        ];
        let kept = filter_overlap_boxes(&boxes);
        assert_eq!(kept.len(), 1);
        assert_eq!(kept[0].coordinate, [10, 10, 50, 50]);
    }
}
