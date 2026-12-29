//! Bucket paint is an ordinary, independently editable, strokeless polygon.
//! It has no private marker: changing its stroke makes it a boundary again.
mod arrangement;

use crate::{
    Element, ElementKind, FillStyle, Geometry, LineProperties, Scene, Style, color, freehand,
    geometry::{self, Point, polygon_contains},
    linear,
};

#[derive(Debug, PartialEq, Eq)]
pub enum Failure {
    Open,
    TooComplex,
}

struct Boundary {
    index: usize,
    path: Vec<Point>,
    stroke: bool,
    opaque: bool,
    margin: f64,
}

fn paint(e: &Element) -> bool {
    linear::is_polygon(e)
        && linear::is_closed(e)
        && e.style.opacity > 0.
        && color::is_transparent(&e.style.stroke_color)
        && !color::is_transparent(&e.style.background_color)
}

fn boundary(e: &Element) -> bool {
    matches!(
        e.kind,
        ElementKind::Rectangle
            | ElementKind::Diamond
            | ElementKind::Ellipse
            | ElementKind::Line { .. }
            | ElementKind::FreeDraw(_)
            | ElementKind::Frame { .. }
            | ElementKind::MagicFrame { .. }
    )
}

fn closed(e: &Element) -> bool {
    match e.kind {
        ElementKind::Line { .. } => linear::is_loop(e),
        ElementKind::FreeDraw(_) => freehand::is_loop(e),
        _ => true,
    }
}

fn outline(e: &Element) -> Vec<Point> {
    let mut path = if matches!(e.kind, ElementKind::FreeDraw(_)) {
        freehand::centerline(e)
    } else {
        geometry::outline(e)
    };
    if closed(e) && path.first() != path.last() {
        path.push(path[0]);
    }
    path
}

fn same_region(existing: &[Point], path: &[Point]) -> bool {
    let a = arrangement::area(existing).abs();
    let b = arrangement::area(path).abs();
    let x = linear::point_bounds(existing);
    let y = linear::point_bounds(path);
    (a - b).abs() <= 0.05 * a.max(b)
        && (x.x - y.x).abs() <= 2.
        && (x.y - y.y).abs() <= 2.
        && (x.x + x.width - y.x - y.width).abs() <= 2.
        && (x.y + x.height - y.y - y.height).abs() <= 2.
}

fn collect(
    elements: &[Element],
    owner: Option<usize>,
    search: &Geometry,
) -> Result<Vec<Boundary>, Failure> {
    let mut result = Vec::new();
    let mut budget = arrangement::MAX_SEGMENTS;
    for (index, e) in elements.iter().enumerate() {
        if !boundary(e)
            || e.style.opacity == 0.
            || !geometry::overlaps(&geometry::bounds(e), search, 10.)
        {
            continue;
        }
        let stroke = Some(index) == owner || !color::is_transparent(&e.style.stroke_color);
        let opaque = !e.is_frame()
            && closed(e)
            && e.style.opacity == 100.
            && e.style.fill_style == FillStyle::Solid
            && color::parse(&e.style.background_color).is_some_and(|v| v[3] == 255);
        if !stroke && !opaque {
            continue;
        }
        let path = outline(e);
        if path.len() < 2 {
            continue;
        }
        budget = budget
            .checked_sub(path.len() - 1)
            .ok_or(Failure::TooComplex)?;
        result.push(Boundary {
            index,
            path,
            stroke,
            opaque,
            margin: (e.style.stroke_width / 2.).max(2.),
        });
    }
    Ok(result)
}

fn region(
    elements: &[Element],
    point: Point,
    owner: Option<usize>,
) -> Result<(arrangement::Face, Vec<Boundary>), Failure> {
    if let Some(i) = owner {
        let lines = collect(elements, owner, &geometry::bounds(&elements[i]))?;
        return Ok((arrangement::region(&lines, point)?, lines));
    }
    // A loop made entirely of open strokes has no natural search bounds.
    for radius in [512., 1024., 2048., 4096.] {
        let search = Geometry {
            x: point[0] - radius,
            y: point[1] - radius,
            width: radius * 2.,
            height: radius * 2.,
        };
        let lines = collect(elements, None, &search)?;
        let result = arrangement::region(&lines, point);
        if lines.len() == elements.len() {
            return Ok((result?, lines));
        }
        match result {
            Ok(face)
                if radius == 4096. || face.path.iter().all(|&p| geometry::contains(&search, p)) =>
            {
                return Ok((face, lines));
            }
            Err(Failure::TooComplex) => return Err(Failure::TooComplex),
            _ => {}
        }
    }
    Err(Failure::Open)
}

/// Apply a single click to a draft scene. `Ok(false)` is a silent miss or
/// an unchanged fill. The caller supplies the effective, non-transparent color.
pub fn fill(scene: &mut Scene, point: Point, style: &Style, id: String) -> Result<bool, Failure> {
    let elements = &scene.elements;
    let visible = |e: &Element| {
        e.style.opacity > 0.
            && (!color::is_transparent(&e.style.stroke_color)
                || !color::is_transparent(&e.style.background_color)
                || matches!(e.kind, ElementKind::Image(_)))
    };
    let owns = |e: &Element| {
        boundary(e)
            && visible(e)
            && !paint(e)
            && closed(e)
            && (!matches!(e.kind, ElementKind::Line { .. }) || linear::is_polygon(e))
            && geometry::contains(&geometry::bounds(e), point)
            && polygon_contains(&outline(e), point)
    };
    // Frames serialize after their children, but an enclosing member is
    // more specific than the frame and carries its own group membership.
    let owner = elements.iter().rposition(owns).map(|i| {
        if elements[i].is_frame() {
            elements[..i]
                .iter()
                .rposition(|e| e.frame_id() == Some(&elements[i].id) && owns(e))
                .unwrap_or(i)
        } else {
            i
        }
    });
    let hit = elements
        .iter()
        .rposition(|e| visible(e) && geometry::hit(e, point, 0.))
        .filter(|&i| paint(&elements[i]));
    let result = region(elements, point, owner);
    if let Some(i) = hit
        && result
            .as_ref()
            .ok()
            .is_none_or(|(face, _)| same_region(&linear::vertices(&elements[i]), &face.path))
    {
        let target = &mut scene.elements[i].style;
        if target.background_color == style.background_color
            && target.fill_style == style.fill_style
            && target.opacity == style.opacity
        {
            return Ok(false);
        }
        target.background_color.clone_from(&style.background_color);
        target.fill_style = style.fill_style;
        target.opacity = style.opacity;
        return Ok(true);
    }
    if owner.is_none() && result.is_err() {
        return Ok(false);
    }
    let (face, lines) = result?;
    let mut fill = Element::new(
        id,
        linear::point_bounds(&face.path),
        ElementKind::Line {
            points: Vec::new(),
            properties: LineProperties {
                polygon: true,
                ..Default::default()
            },
        },
    );
    linear::set_vertices(&mut fill, &face.path);
    fill.style = Style {
        stroke_color: "transparent".into(),
        stroke_width: 1.,
        background_color: style.background_color.clone(),
        fill_style: style.fill_style,
        opacity: style.opacity,
        ..Style::default()
    };
    if let Some(i) = owner {
        let owner = &elements[i];
        fill.group_ids.clone_from(&owner.group_ids);
        fill.attributes.frame_id = if owner.is_frame() {
            Some(owner.id.clone())
        } else {
            owner.attributes.frame_id.clone()
        };
    } else {
        let mut contributors = elements
            .iter()
            .enumerate()
            .filter(|(i, _)| face.sources.contains(i))
            .map(|(_, e)| e);
        if let Some(first) = contributors.next() {
            fill.group_ids.clone_from(&first.group_ids);
            for e in contributors {
                fill.group_ids.retain(|g| e.group_ids.contains(g));
            }
        }
        fill.attributes.frame_id = elements
            .iter()
            .rev()
            .find(|e| e.is_frame() && geometry::contains(&e.geometry, point))
            .map(|e| e.id.clone());
    }

    // Cover previous opaque paint, otherwise stay below the participating
    // outlines and any labels or other marks floating inside this region.
    let covering = lines.iter().rev().find(|line| {
        line.opaque
            && (polygon_contains(&line.path, point)
                || line.path.iter().any(|&p| polygon_contains(&face.path, p))
                || face.path.iter().any(|&p| polygon_contains(&line.path, p)))
    });
    let mut index = if let Some(line) = covering {
        let container = &elements[line.index];
        let has_label = elements
            .get(line.index + 1)
            .is_some_and(|e| e.container_id() == Some(container.id.as_str()));
        // A solid container and its label are inseparable in the file. For a
        // whole-shape repaint, keep the text above the fill instead of hiding
        // it under a new polygon or inserting between the two elements.
        if has_label
            && !container.attributes.locked
            && Some(line.index) == owner
            && same_region(&line.path, &face.path)
            && style.opacity == 100.
            && style.fill_style == FillStyle::Solid
        {
            let color = &mut scene.elements[line.index].style.background_color;
            if color == &style.background_color {
                return Ok(false);
            }
            color.clone_from(&style.background_color);
            return Ok(true);
        }
        line.index + 1 + usize::from(has_label)
    } else {
        elements
            .iter()
            .enumerate()
            .position(|(i, e)| {
                Some(i) == owner
                    || face.sources.contains(&i)
                    || visible(e)
                        && (polygon_contains(&face.path, geometry::center(e))
                            || e.points().is_some()
                                && linear::vertices(e)
                                    .iter()
                                    .any(|&p| polygon_contains(&face.path, p)))
            })
            .unwrap_or(elements.len())
    };
    // A foreign overlapping element must not split a group, or detach
    // this new member from its own innermost group.
    if let Some(group) = fill.group_ids.first() {
        let member = |e: &Element| e.group_ids.contains(group);
        if let (Some(first), Some(last)) = (
            elements.iter().position(member),
            elements.iter().rposition(member),
        ) {
            index = index.clamp(first, last + 1);
        }
    }
    if index > 0 && index < elements.len() {
        let before = &elements[index - 1];
        let after = &elements[index];
        if let Some(group) = before
            .group_ids
            .iter()
            .rev()
            .find(|g| after.group_ids.contains(g) && !fill.group_ids.contains(g))
        {
            if covering.is_some() {
                while index < elements.len() && elements[index].group_ids.contains(group) {
                    index += 1;
                }
            } else {
                while index > 0 && elements[index - 1].group_ids.contains(group) {
                    index -= 1;
                }
            }
        } else if after.container_id() == Some(before.id.as_str()) {
            index -= 1;
        }
    }
    scene.elements.insert(index, fill);
    Ok(true)
}
