//! Rounded selection outlines, following Zed's highlighted-range rendering:
//! join touching rows into one path and round both convex and concave corners.
use gpui::{Bounds, ContentMask, Hsla, PathBuilder, Pixels, Point, Window, point, px};

#[cfg(test)]
use crate::LINE_HEIGHT;

/// Include neighboring physical rows when computing corners, but paint only
/// this row's vertical band. This keeps selection above each row's code/table
/// background without double-blending the translucent selection color.
pub fn paint_selection_row(
    rects: &[Bounds<Pixels>],
    previous: Option<Bounds<Pixels>>,
    next: Option<Bounds<Pixels>>,
    bounds: Bounds<Pixels>,
    color: Hsla,
    window: &mut Window,
) {
    let (Some(first), Some(last)) = (rects.first(), rects.last()) else {
        return;
    };
    let mut joined = Vec::with_capacity(rects.len() + 2);
    joined.extend(previous.filter(|previous| connected(previous, first)));
    joined.extend_from_slice(rects);
    joined.extend(next.filter(|next| connected(last, next)));
    let band = Bounds::from_corners(
        point(bounds.left(), first.top()),
        point(bounds.right(), last.bottom()),
    );
    window.with_content_mask(Some(ContentMask { bounds: band }), |window| {
        paint(&joined, color, window);
    });
}

fn paint(rects: &[Bounds<Pixels>], color: Hsla, window: &mut Window) {
    for rows in rects.chunk_by(connected) {
        let radius = rows
            .iter()
            .map(|row| row.size.height)
            .fold(px(f32::MAX), |a, b| a.min(b))
            * 0.15;
        let corners = outline(rows);
        let mut builder = PathBuilder::fill();
        for (index, &corner) in corners.iter().enumerate() {
            let previous = corners[(index + corners.len() - 1) % corners.len()];
            let next = corners[(index + 1) % corners.len()];
            let before = tangent(corner, previous, radius);
            let after = tangent(corner, next, radius);
            if index == 0 {
                builder.move_to(before);
            } else {
                builder.line_to(before);
            }
            builder.curve_to(after, corner);
        }
        if let Some(&first) = corners.first() {
            builder.line_to(tangent(first, *corners.last().unwrap(), radius));
            if let Ok(path) = builder.build() {
                window.paint_path(path, color);
            }
        }
    }
}

fn connected(above: &Bounds<Pixels>, below: &Bounds<Pixels>) -> bool {
    above.bottom() == below.top()
        && above.left().max(below.left()) < above.right().min(below.right())
}

// Walk both edges so centered text and changing indentation work too.
fn outline(rows: &[Bounds<Pixels>]) -> Vec<Point<Pixels>> {
    let mut points = Vec::with_capacity(rows.len() * 4);
    for row in rows {
        points.push(point(row.right(), row.top()));
        points.push(point(row.right(), row.bottom()));
    }
    for row in rows.iter().rev() {
        points.push(point(row.left(), row.bottom()));
        points.push(point(row.left(), row.top()));
    }
    points.dedup();
    // Remove straight-edge vertices before rounding; otherwise equal-width
    // adjacent rows would acquire tiny notches along the shared edge.
    let count = points.len();
    (0..count)
        .filter_map(|index| {
            let previous = points[(index + count - 1) % count];
            let current = points[index];
            let next = points[(index + 1) % count];
            (!(previous.x == current.x && current.x == next.x
                || previous.y == current.y && current.y == next.y))
                .then_some(current)
        })
        .collect()
}

fn tangent(corner: Point<Pixels>, toward: Point<Pixels>, radius: Pixels) -> Point<Pixels> {
    let delta = toward - corner;
    let length = delta.x.abs() + delta.y.abs();
    // Zed uses 15% of line height, capped by half the edge for narrow spans.
    let radius = radius.min(length / 2.);
    corner + delta * (radius / length)
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::size;

    fn row(x: f32, y: f32, width: f32) -> Bounds<Pixels> {
        Bounds::new(point(px(x), px(y)), size(px(width), px(LINE_HEIGHT)))
    }

    #[test]
    fn equal_width_rows_have_only_outer_corners() {
        let rows = [row(0., 0., 100.), row(0., LINE_HEIGHT, 100.)];
        assert!(connected(&rows[0], &rows[1]));
        assert_eq!(outline(&rows).len(), 4);
    }

    #[test]
    fn blank_lines_connect_with_neighbors_without_left_edge_seams() {
        let rows = [
            row(0., 0., 100.),
            row(0., LINE_HEIGHT, LINE_HEIGHT * 0.3),
            row(0., LINE_HEIGHT * 2., LINE_HEIGHT * 0.3),
            row(0., LINE_HEIGHT * 3., 80.),
        ];
        assert_eq!(rows.chunk_by(connected).count(), 1);
        let corners = outline(&rows);
        let left: Vec<_> = corners.iter().filter(|point| point.x == px(0.)).collect();
        assert_eq!(left.len(), 2, "only the top and bottom are rounded");
        assert_eq!(corners.len(), 8);
    }

    #[test]
    fn stepped_edges_and_disconnected_rows() {
        let rows = [row(30., 0., 70.), row(0., LINE_HEIGHT, 80.)];
        assert!(connected(&rows[0], &rows[1]));
        assert_eq!(outline(&rows).len(), 8);
        assert!(!connected(&row(80., 0., 20.), &row(0., LINE_HEIGHT, 30.)));
        assert!(!connected(&rows[0], &row(0., LINE_HEIGHT * 2., 100.)));
    }

    #[test]
    fn narrow_spans_limit_curve_width() {
        assert_eq!(
            tangent(
                point(px(0.), px(0.)),
                point(px(2.), px(0.)),
                px(LINE_HEIGHT * 0.15)
            ),
            point(px(1.), px(0.))
        );
        assert!(outline(&[]).is_empty());
    }
}
