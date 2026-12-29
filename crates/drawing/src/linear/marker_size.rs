//! Endpoint sizing from Excalidraw's packages/element/src/bounds.ts (65d0ecd9).
//! All lengths are in scene units, independent of viewport zoom and translation.
use super::{ArrowType, Arrowhead, Element, distance, elbow_radius};

const OPEN: f64 = 25.;
const BAR: f64 = 20.;
const FOOT: f64 = 15.;
const CIRCLE: f64 = 15.;
pub(super) const INNER_BAR_OFFSET: f64 = -0.5;
pub(super) const MANY_BAR_OFFSET: f64 = -0.25;
pub(super) const CIRCLE_OFFSET: f64 = 1.5;
pub(super) const CIRCLE_SCALE: f64 = 0.8;

pub(super) struct Size {
    pub length: f64,
    // Composite markers have parts with different nominal sizes.
    pub bar: f64,
    pub circle: f64,
}

pub(super) fn angle(head: Arrowhead, length: f64) -> f64 {
    if head == Arrowhead::Arrow {
        // Small open heads spread out so the wings stay visible.
        (20. + 10. * ((OPEN - length) / (OPEN - 10.)).clamp(0., 1.)).to_radians()
    } else {
        25_f64.to_radians()
    }
}

pub(super) fn at_end(element: &Element, start: bool, head: Arrowhead) -> Size {
    use Arrowhead::*;
    let points = element.points().expect("markers require a linear element");
    let point = |i| points[if start { i } else { points.len() - 1 - i }];
    let tip = point(0);
    let bend = point(1);
    let terminal = distance(tip, bend);
    let nominal = match head {
        Arrow => OPEN,
        Diamond | DiamondOutline => 12.,
        CardinalityOne | CardinalityExactlyOne | CardinalityZeroOrOne => BAR,
        CardinalityMany | CardinalityOneOrMany | CardinalityZeroOrMany => FOOT,
        Circle | CircleOutline => CIRCLE,
        _ => 15.,
    };
    let base = terminal
        / if matches!(head, Diamond | DiamondOutline) {
            4.
        } else {
            2.
        };
    let mut extra = 0.;
    let mut scale = 0.;
    if points.len() >= 3 && terminal > 0. {
        let previous = point(2);
        let adjacent = distance(bend, previous);
        if adjacent > 0. {
            let kind = element.arrow_type();
            // An elbow turns halfway through the rounded joint.
            let inset = if kind == ArrowType::Elbow {
                elbow_radius(terminal, adjacent) / 2.
            } else {
                0.
            };
            let length = terminal - inset;
            let prev_length = adjacent - inset;
            let dot = (tip[0] - bend[0]) * (bend[0] - previous[0])
                + (tip[1] - bend[1]) * (bend[1] - previous[1]);
            let turn = (dot / (length * prev_length)).clamp(-1., 1.).acos();
            let limit = (length + prev_length) / 2.;
            let width = element.style.stroke_width;
            // Distance at which a wing would touch the incoming stroke.
            let clear = |side: f64, gap: f64| {
                if turn <= side {
                    f64::INFINITY
                } else {
                    (length * turn.sin() - gap) / (turn - side).sin()
                }
            };
            extra = match head {
                Circle | CircleOutline => limit,
                _ if kind == ArrowType::Curved => 0.,
                Arrow => {
                    let legible = OPEN / 2.;
                    legible
                        .min(limit)
                        .min(clear(angle(head, legible), width))
                        .min(clear(angle(head, 0.), width))
                }
                Triangle | TriangleOutline => limit.min(clear(angle(head, nominal), 0.)),
                Diamond | DiamondOutline => length / 2.,
                Bar => limit.min(length / (turn / 2.).tan()),
                _ => {
                    scale = cardinality_scale(head, length, turn, width);
                    nominal * scale
                }
            };
        }
    }
    Size {
        length: nominal.min(base.max(extra)),
        bar: BAR.min(base.max(BAR * scale)),
        circle: CIRCLE.min(base.max(CIRCLE * scale)),
    }
}

fn cardinality_scale(head: Arrowhead, length: f64, turn: f64, width: f64) -> f64 {
    let side = angle(head, BAR);
    let bar = |offset: f64| length / (BAR * (offset + side.cos() + side.sin() * (turn / 2.).tan()));
    let foot = length / FOOT;
    let circle = (length - (width - 2.) * CIRCLE_SCALE / 2. - width)
        / (CIRCLE * (CIRCLE_OFFSET + CIRCLE_SCALE / 2.));
    match head {
        Arrowhead::CardinalityOne | Arrowhead::CardinalityExactlyOne => bar(0.),
        Arrowhead::CardinalityMany => foot,
        Arrowhead::CardinalityOneOrMany => foot.min(bar(MANY_BAR_OFFSET)),
        Arrowhead::CardinalityZeroOrOne => circle.min(bar(INNER_BAR_OFFSET)),
        Arrowhead::CardinalityZeroOrMany => circle.min(foot),
        _ => 0.,
    }
    .min(1.)
}
