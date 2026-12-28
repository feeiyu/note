//! Containment against the painted outline, not its axis-aligned bounds.
use drawing::{Scene, geometry};
use std::collections::HashSet;

type Point = [f64; 2];

fn cross(a: Point, b: Point, p: Point) -> f64 {
    (b[0] - a[0]) * (p[1] - a[1]) - (b[1] - a[1]) * (p[0] - a[0])
}

fn contains(path: &[Point], p: Point) -> bool {
    let mut winding = 0;
    for (a, b) in edges(path) {
        let side = cross(a, b, p);
        if side.abs() < 1e-8
            && p[0] >= a[0].min(b[0])
            && p[0] <= a[0].max(b[0])
            && p[1] >= a[1].min(b[1])
            && p[1] <= a[1].max(b[1])
        {
            return true;
        }
        if a[1] <= p[1] && b[1] > p[1] && side > 0. {
            winding += 1;
        } else if a[1] > p[1] && b[1] <= p[1] && side < 0. {
            winding -= 1;
        }
    }
    winding != 0
}

fn edges(path: &[Point]) -> impl Iterator<Item = (Point, Point)> + '_ {
    path.iter()
        .copied()
        .zip(path.iter().copied().cycle().skip(1))
        .take(path.len())
}

fn enclosed(path: &[Point], outline: &[Point]) -> bool {
    // Reuse one intersection buffer for all edges of this outline.
    let mut cuts = Vec::new();
    !outline.is_empty()
        && outline.iter().all(|&p| contains(path, p))
        && outline.windows(2).all(|s| {
            // Vertices alone are insufficient for a concave lasso: an edge
            // can leave and re-enter even through polygon vertices. Split at
            // every boundary intersection, then test each open interval.
            cuts.clear();
            cuts.extend([0., 1.]);
            for (a, b) in edges(path) {
                let from = cross(a, b, s[0]);
                let to = cross(a, b, s[1]);
                if (from - to).abs() > 1e-10 {
                    let t = from / (from - to);
                    let u = cross(s[0], s[1], a);
                    let v = cross(s[0], s[1], b);
                    if (0. ..=1.).contains(&t) && u * v <= 0. {
                        cuts.push(t);
                    }
                }
            }
            cuts.sort_by(f64::total_cmp);
            cuts.dedup();
            cuts.windows(2).all(|pair| {
                let t = (pair[0] + pair[1]) / 2.;
                contains(
                    path,
                    [
                        s[0][0] + t * (s[1][0] - s[0][0]),
                        s[0][1] + t * (s[1][1] - s[0][1]),
                    ],
                )
            })
        })
}

pub(crate) fn selection(
    scene: &Scene,
    path: &[Point],
    previous: Option<&HashSet<String>>,
) -> HashSet<String> {
    if path.len() < 3 {
        return previous.cloned().unwrap_or_default();
    }
    let area = drawing::linear::point_bounds(path);
    let contained: HashSet<_> = scene
        .elements
        .iter()
        .filter(|e| !e.attributes.locked)
        .filter(|e| {
            let b = geometry::bounds(e);
            b.x >= area.x
                && b.y >= area.y
                && b.x + b.width <= area.x + area.width
                && b.y + b.height <= area.y + area.height
                && enclosed(path, &geometry::outline(e))
        })
        .map(|e| e.id.as_str())
        .collect();
    let excluded_containers: HashSet<_> = scene
        .elements
        .iter()
        .filter(|e| !contained.contains(e.id.as_str()))
        .filter_map(|e| e.container_id())
        .collect();
    let mut selected: HashSet<_> = scene
        .elements
        .iter()
        .filter(|e| {
            e.container_id().is_none()
                && contained.contains(e.id.as_str())
                && !excluded_containers.contains(e.id.as_str())
        })
        .map(|e| e.id.as_str())
        .collect();
    let incomplete: HashSet<_> = scene
        .elements
        .iter()
        .filter(|e| {
            !e.attributes.locked && e.container_id().is_none() && !selected.contains(e.id.as_str())
        })
        .filter_map(|e| e.group_ids.last().map(String::as_str))
        .collect();
    for e in &scene.elements {
        if e.group_ids
            .last()
            .is_some_and(|g| incomplete.contains(g.as_str()))
        {
            selected.remove(e.id.as_str());
        }
    }
    // Combine before removing frame children: Shift may add a frame to
    // selected children or enclose children of an already selected frame.
    if let Some(previous) = previous {
        selected.extend(previous.iter().map(String::as_str));
    }
    scene
        .elements
        .iter()
        .filter(|e| !e.frame_id().is_some_and(|id| selected.contains(id)))
        .filter(|e| {
            selected.contains(e.id.as_str())
                || e.container_id().is_some_and(|id| selected.contains(id))
        })
        .map(|e| e.id.clone())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use drawing::{Element, ElementKind, Geometry};

    #[test]
    fn concave_lasso_excludes_notch_and_crossing_edges() {
        let path = [
            [0., 0.],
            [100., 0.],
            [100., 100.],
            [60., 100.],
            [60., 40.],
            [40., 40.],
            [40., 100.],
            [0., 100.],
        ];
        assert!(enclosed(&path, &[[10., 10.], [90., 10.]]));
        assert!(!enclosed(&path, &[[10., 80.], [90., 80.]]));
        assert!(!enclosed(&path, &[[50., 80.]]));
        assert!(enclosed(&path, &[[40., 40.], [60., 40.]]));
        // Crossing at a concave vertex must not be mistaken for tangency.
        assert!(!enclosed(&path, &[[20., 20.], [80., 80.]]));
    }

    #[test]
    fn selects_actual_diamond_outline_and_only_complete_groups() {
        let element = |id| {
            Element::new(
                id,
                Geometry {
                    x: 20.,
                    y: 20.,
                    width: 60.,
                    height: 60.,
                },
                ElementKind::Diamond,
            )
        };
        let mut scene = Scene {
            elements: vec![element("a")],
            ..Default::default()
        };
        let path = [[50., 10.], [90., 50.], [50., 90.], [10., 50.]];
        assert_eq!(selection(&scene, &path, None), HashSet::from(["a".into()]));
        scene.elements[0].group_ids.push("g".into());
        let mut outside = element("b");
        outside.geometry.x = 200.;
        outside.group_ids.push("g".into());
        scene.elements.push(outside);
        assert!(selection(&scene, &path, None).is_empty());
    }

    #[test]
    fn enclosing_a_frame_subsumes_its_children_even_across_shift_selections() {
        let mut scene = Scene {
            elements: vec![
                Element::new(
                    "child",
                    Geometry {
                        x: 20.,
                        y: 20.,
                        width: 20.,
                        height: 20.,
                    },
                    ElementKind::Rectangle,
                ),
                drawing::frames::new(
                    "frame".into(),
                    Geometry {
                        x: 10.,
                        y: 10.,
                        width: 80.,
                        height: 80.,
                    },
                ),
            ],
            ..Default::default()
        };
        drawing::frames::capture(&mut scene, "frame");
        let inner = [[15., 15.], [50., 15.], [50., 50.], [15., 50.]];
        let outer = [[0., 0.], [100., 0.], [100., 100.], [0., 100.]];
        let child = HashSet::from(["child".into()]);
        let frame = HashSet::from(["frame".into()]);
        assert_eq!(selection(&scene, &inner, None), child);
        assert_eq!(selection(&scene, &outer, None), frame);
        assert_eq!(selection(&scene, &outer, Some(&child)), frame);
        assert_eq!(selection(&scene, &inner, Some(&frame)), frame);
    }

    #[test]
    fn ownership_filtering_keeps_labels_with_complete_containers() {
        let shape = Element::new(
            "shape",
            Geometry {
                x: 10.,
                y: 10.,
                width: 40.,
                height: 40.,
            },
            ElementKind::Rectangle,
        );
        let label = Element::new(
            "label",
            Geometry {
                x: 20.,
                y: 20.,
                width: 10.,
                height: 10.,
            },
            ElementKind::Text(drawing::Text {
                text: "label".into(),
                font_family: drawing::FontFamily::Helvetica,
                font_size: 16.,
                align: drawing::TextAlign::Left,
                vertical_align: Default::default(),
                label_position: None,
                container_id: Some("shape".into()),
                wrapped_text: None,
                options: Default::default(),
            }),
        );
        let mut scene = Scene {
            elements: vec![shape, label],
            ..Default::default()
        };
        let path = [[0., 0.], [60., 0.], [60., 60.], [0., 60.]];
        let both = HashSet::from(["shape".into(), "label".into()]);
        assert_eq!(selection(&scene, &path, None), both);
        scene.elements[1].geometry.x = 100.;
        assert!(
            selection(&scene, &path, None).is_empty(),
            "label outside excludes its owner"
        );
        scene.elements[1].geometry.x = 20.;
        scene.elements[0].geometry.x = 100.;
        assert!(
            selection(&scene, &path, None).is_empty(),
            "label is not independently selected"
        );
        scene.elements[0].geometry.x = 10.;
        let mut outside = scene.elements[0].clone();
        outside.id = "outside".into();
        outside.geometry.x = 100.;
        outside.group_ids = vec!["group".into()];
        scene.elements[0].group_ids = outside.group_ids.clone();
        scene.elements.push(outside);
        assert!(
            selection(&scene, &path, None).is_empty(),
            "incomplete group excludes owned labels"
        );
        scene.elements[2].attributes.locked = true;
        assert_eq!(
            selection(&scene, &path, None),
            both,
            "locked group members do not expand selection"
        );
    }
}
