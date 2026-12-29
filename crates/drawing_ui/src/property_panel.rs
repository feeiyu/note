//! Contextual property card. Values come from selection, never from the last
//! clicked preset. The canvas remains the only owner of document transactions.
use super::*;
use properties::{Change, Properties, Property, SMALL_FONT_SIZE, Value};
use toolbar::{Palette, ToolTip};
use ui::{Icon, u};

fn head_label(head: drawing::Arrowhead) -> &'static str {
    use drawing::Arrowhead::*;
    match head {
        None => i18n::t!("drawing.no_head"),
        Arrow => i18n::t!("drawing.arrow"),
        Bar => i18n::t!("drawing.head_bar"),
        Circle => i18n::t!("drawing.head_circle"),
        CircleOutline => i18n::t!("drawing.head_circle_outline"),
        Triangle => i18n::t!("drawing.head_triangle"),
        TriangleOutline => i18n::t!("drawing.head_triangle_outline"),
        Diamond => i18n::t!("drawing.head_diamond"),
        DiamondOutline => i18n::t!("drawing.head_diamond_outline"),
        CardinalityOne => i18n::t!("drawing.head_one"),
        CardinalityMany => i18n::t!("drawing.head_many"),
        CardinalityOneOrMany => i18n::t!("drawing.head_one_many"),
        CardinalityExactlyOne => i18n::t!("drawing.head_exactly_one"),
        CardinalityZeroOrOne => i18n::t!("drawing.head_zero_one"),
        CardinalityZeroOrMany => i18n::t!("drawing.head_zero_many"),
    }
}

// Excalidraw IconPicker order: four common heads, five additional shapes,
// then six cardinality markers. Keep the displayed shortcuts and actions together.
const HEAD_OPTIONS: [(drawing::Arrowhead, Icon, &str); 15] = {
    use drawing::Arrowhead::*;
    [
        (None, Icon::HeadNone, "q"),
        (Arrow, Icon::HeadArrow, "w"),
        (Triangle, Icon::HeadTriangle, "e"),
        (TriangleOutline, Icon::HeadTriangleOutline, "r"),
        (Circle, Icon::HeadCircle, "a"),
        (CircleOutline, Icon::HeadCircleOutline, "s"),
        (Diamond, Icon::HeadDiamond, "d"),
        (DiamondOutline, Icon::HeadDiamondOutline, "f"),
        (Bar, Icon::HeadBar, "z"),
        (CardinalityOne, Icon::HeadOne, "x"),
        (CardinalityMany, Icon::HeadMany, "c"),
        (CardinalityOneOrMany, Icon::HeadOneMany, "v"),
        (CardinalityExactlyOne, Icon::HeadExactlyOne, ""),
        (CardinalityZeroOrOne, Icon::HeadZeroOne, ""),
        (CardinalityZeroOrMany, Icon::HeadZeroMany, ""),
    ]
};

fn head_icon(head: drawing::Arrowhead, start: bool, color: Hsla) -> Svg {
    let (_, icon, _) = HEAD_OPTIONS
        .iter()
        .find(|(value, _, _)| *value == head)
        .unwrap();
    svg()
        .path(icon.path())
        // Preserve the 2:1 preview aspect ratio inside a 32px button.
        // Scaling a scene marker (or filling the button) makes the head too heavy.
        .w(u(20.))
        .h(u(10.))
        .flex_none()
        .text_color(color)
        .when(start, |icon| {
            icon.with_transformation(Transformation::scale(size(-1., 1.)))
        })
}

fn control(
    id: impl Into<SharedString>,
    label: impl Into<SharedString>,
    selected: bool,
    cx: &App,
) -> Stateful<Div> {
    let id = id.into();
    let selector = id.clone();
    let tip = label.into();
    let palette = Palette::for_theme(&theme::theme(cx));
    div()
        .id(id)
        .debug_selector(move || selector.to_string())
        .flex_none()
        .size(u(32.))
        .flex()
        .items_center()
        .justify_center()
        .rounded(u(8.))
        .cursor_pointer()
        .bg(rgb(if selected {
            palette.selected
        } else {
            palette.control
        }))
        .text_color(rgb(if selected {
            palette.selected_foreground
        } else {
            palette.foreground
        }))
        .hover(move |style| {
            style.bg(rgb(if selected {
                palette.selected
            } else {
                palette.hover
            }))
        })
        .tooltip(move |_, cx| cx.new(|_| ToolTip(tip.clone())).into())
}

fn group(title: String, children: impl IntoElement) -> Div {
    div()
        .flex_none()
        .flex()
        .flex_col()
        .gap(u(8.))
        .child(div().text_size(u(12.)).child(title))
        .child(children)
}

fn title<T: std::fmt::Display>(label: &str, value: &Value<T>) -> String {
    match value {
        Value::Common(value) => format!("{label} · {value}"),
        Value::Mixed => format!("{label} · {}", i18n::t!("drawing.mixed")),
        Value::Unavailable => label.to_owned(),
    }
}

fn color_tile(value: Option<String>, palette: Palette) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |bounds, _, window, cx| match value.as_deref() {
            Some("transparent") => {
                for y in 0..4 {
                    for x in 0..4 {
                        let size = bounds.size / 4.;
                        window.paint_quad(fill(
                            Bounds::new(
                                bounds.origin
                                    + point(size.width * x as f32, size.height * y as f32),
                                size,
                            ),
                            rgb(palette.checker[(x + y) % 2]),
                        ));
                    }
                }
            }
            Some(value) => window.paint_quad(
                fill(bounds, render::color(value, 100)).corner_radii(ui::scaled(3., cx)),
            ),
            None => {
                window.paint_quad(
                    fill(bounds, rgb(palette.control)).corner_radii(ui::scaled(3., cx)),
                );
                window.paint_quad(fill(
                    Bounds::new(
                        bounds.origin + point(ui::scaled(4., cx), bounds.size.height / 2.),
                        size(
                            (bounds.size.width - ui::scaled(8., cx)).max(px(1.)),
                            ui::scaled(2., cx),
                        ),
                    ),
                    rgb(palette.muted),
                ));
            }
        },
    )
    .size_full()
}

impl DrawingEditor {
    fn stroke_color_label(&self) -> &'static str {
        if self.sticky_context() {
            i18n::t!("drawing.text_color")
        } else {
            i18n::t!("drawing.stroke")
        }
    }

    fn property_button(
        &self,
        id: String,
        tip: String,
        selected: bool,
        change: Change,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        control(id, tip, selected, cx).on_click(cx.listener(move |this, _, window, cx| {
            this.apply_property(change.clone(), window, cx);
            cx.stop_propagation();
        }))
    }

    fn color_row(
        &self,
        property: Property,
        value: &Value<String>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let label = if property == Property::Stroke {
            self.stroke_color_label()
        } else {
            i18n::t!("drawing.fill")
        };
        let palette = Palette::for_theme(&theme::theme(cx));
        let colors = if property == Property::Stroke {
            ["#1e1e1e", "#e03131", "#2f9e44", "#1971c2", "#f08c00"]
        } else if self.sticky_context() {
            ["#ffdf6b", "#fcc2d7", "#b2f2bb", "#a5d8ff", "#ffd8a8"]
        } else if self.tool == Tool::Bucket {
            color_tools::PICKS
        } else {
            ["transparent", "#ffc9c9", "#b2f2bb", "#a5d8ff", "#ffec99"]
        };
        let mut row = div().flex().items_center().gap(u(4.));
        for (index, color) in colors.into_iter().enumerate() {
            let selected = value == &Value::Common(color.to_owned());
            let change = if property == Property::Stroke {
                Change::Stroke(color.into())
            } else {
                Change::Fill(color.into())
            };
            row = row.child(
                self.property_button(
                    format!("drawing-{}-{index}", property.key()),
                    color.to_owned(),
                    selected,
                    change,
                    cx,
                )
                .size(u(24.))
                .p(u(2.))
                .border_1()
                .border_color(if selected {
                    rgb(palette.accent).into()
                } else {
                    transparent_black()
                })
                .child(color_tile(Some(color.to_owned()), palette)),
            );
        }
        let current = match value {
            Value::Common(color) => Some(color.clone()),
            _ => None,
        };
        row = row.child(
            control(
                format!("drawing-{}", property.key()),
                label,
                self.color_property() == Some(property),
                cx,
            )
            .ml(u(5.))
            .size(u(26.))
            .p(u(2.))
            .border_1()
            .border_color(rgb(palette.border))
            .child(color_tile(current, palette))
            .on_click(cx.listener(move |this, _, window, cx| {
                this.open_color(property, window, cx);
                cx.stop_propagation();
            })),
        );
        group(
            if matches!(value, Value::Mixed) {
                format!("{label} · {}", i18n::t!("drawing.mixed"))
            } else {
                label.to_owned()
            },
            row,
        )
    }

    fn property_contents(
        &self,
        section: Option<Popup>,
        properties: &Properties,
        cx: &mut Context<Self>,
    ) -> Div {
        let palette = Palette::for_theme(&theme::theme(cx));
        let mut card = div().flex().flex_col().gap(u(16.));
        if section.is_none() && properties.stroke.available() {
            card = card.child(self.color_row(Property::Stroke, &properties.stroke, cx));
        }
        if section.is_none() && properties.fill.available() {
            card = card.child(self.color_row(Property::Fill, &properties.fill, cx));
        }
        if matches!(section, None | Some(Popup::Stroke)) && properties.fill_style.available() {
            let mut row = div().flex().gap(u(8.));
            for (key, label, value, icon) in [
                (
                    "hachure",
                    i18n::t!("drawing.hachure"),
                    drawing::FillStyle::Hachure,
                    Icon::FillHachure,
                ),
                (
                    "cross-hatch",
                    i18n::t!("drawing.cross_hatch"),
                    drawing::FillStyle::CrossHatch,
                    Icon::FillCrossHatch,
                ),
                (
                    "solid",
                    i18n::t!("drawing.fill_solid"),
                    drawing::FillStyle::Solid,
                    Icon::FillSolid,
                ),
            ] {
                let selected = properties.fill_style == Value::Common(value);
                row = row.child(
                    self.property_button(
                        format!("drawing-fill-style-{key}"),
                        label.into(),
                        selected,
                        Change::FillStyle(value),
                        cx,
                    )
                    .child(
                        icon.element(
                            rgb(if selected {
                                palette.selected_foreground
                            } else {
                                palette.foreground
                            })
                            .into(),
                        ),
                    ),
                );
            }
            card = card.child(group(i18n::t!("drawing.fill_style").into(), row));
        }
        if matches!(section, None | Some(Popup::Stroke)) && properties.width.available() {
            let mut row = div().flex().flex_wrap().gap(u(8.));
            for value in [1., 2., 4.] {
                row = row.child(
                    self.property_button(
                        format!("drawing-width-{value}"),
                        format!("{} {value}", i18n::t!("drawing.width")),
                        properties.width == Value::Common(value),
                        Change::Width(value),
                        cx,
                    )
                    .child(
                        div().w(u(14.)).h(u(value as f32)).rounded(u(2.)).bg(rgb(
                            if properties.width == Value::Common(value) {
                                palette.selected_foreground
                            } else {
                                palette.foreground
                            },
                        )),
                    ),
                );
            }
            card = card.child(group(
                if matches!(properties.width, Value::Common(1. | 2. | 4.)) {
                    i18n::t!("drawing.width").into()
                } else {
                    title(i18n::t!("drawing.width"), &properties.width)
                },
                row,
            ));
        }
        if matches!(section, None | Some(Popup::Stroke)) {
            if properties.stroke_style.available() {
                let mut row = div().flex().gap(u(8.));
                for (key, label, value, icon) in [
                    (
                        "solid",
                        i18n::t!("drawing.solid"),
                        drawing::StrokeStyle::Solid,
                        Icon::DrawingLine,
                    ),
                    (
                        "dashed",
                        i18n::t!("drawing.dashed"),
                        drawing::StrokeStyle::Dashed,
                        Icon::StrokeDashed,
                    ),
                    (
                        "dotted",
                        i18n::t!("drawing.dotted"),
                        drawing::StrokeStyle::Dotted,
                        Icon::StrokeDotted,
                    ),
                ] {
                    let selected = properties.stroke_style == Value::Common(value);
                    row = row.child(
                        self.property_button(
                            format!("drawing-stroke-style-{key}"),
                            label.into(),
                            selected,
                            Change::StrokeStyle(value),
                            cx,
                        )
                        .child(
                            icon.element(
                                rgb(if selected {
                                    palette.selected_foreground
                                } else {
                                    palette.foreground
                                })
                                .into(),
                            ),
                        ),
                    );
                }
                card = card.child(group(i18n::t!("drawing.stroke_style").into(), row));
            }
            if properties.roundness.available() {
                let mut row = div().flex().gap(u(8.));
                for (key, label, value, icon) in [
                    (
                        "sharp",
                        i18n::t!("drawing.sharp"),
                        false,
                        Icon::CornersSharp,
                    ),
                    ("round", i18n::t!("drawing.round"), true, Icon::CornersRound),
                ] {
                    let selected = properties.roundness == Value::Common(value);
                    row = row.child(
                        self.property_button(
                            format!("drawing-roundness-{key}"),
                            label.into(),
                            selected,
                            Change::Roundness(value),
                            cx,
                        )
                        .child(
                            icon.element(
                                rgb(if selected {
                                    palette.selected_foreground
                                } else {
                                    palette.foreground
                                })
                                .into(),
                            ),
                        ),
                    );
                }
                if properties.polygon.available() {
                    let selected = properties.polygon == Value::Common(true);
                    row = row.child(
                        self.property_button(
                            "drawing-polygon".into(),
                            i18n::t!("drawing.polygon").into(),
                            selected,
                            Change::Polygon(!selected),
                            cx,
                        )
                        .child(
                            Icon::DrawingPolygon.element(
                                rgb(if selected {
                                    palette.selected_foreground
                                } else {
                                    palette.foreground
                                })
                                .into(),
                            ),
                        ),
                    );
                }
                card = card.child(group(i18n::t!("drawing.edges").into(), row));
            }
            if properties.roughness.available() {
                let mut row = div().flex().gap(u(8.));
                for (key, label, value, icon) in [
                    (
                        "architect",
                        i18n::t!("drawing.architect"),
                        0.,
                        Icon::DrawingLine,
                    ),
                    ("artist", i18n::t!("drawing.artist"), 1., Icon::StrokeArtist),
                    (
                        "cartoonist",
                        i18n::t!("drawing.cartoonist"),
                        2.,
                        Icon::StrokeCartoonist,
                    ),
                ] {
                    let selected = properties.roughness == Value::Common(value);
                    row = row.child(
                        self.property_button(
                            format!("drawing-roughness-{key}"),
                            label.into(),
                            selected,
                            Change::Roughness(value),
                            cx,
                        )
                        .child(
                            icon.element(
                                rgb(if selected {
                                    palette.selected_foreground
                                } else {
                                    palette.foreground
                                })
                                .into(),
                            ),
                        ),
                    );
                }
                let label = i18n::t!("drawing.roughness");
                card = card.child(group(
                    if matches!(properties.roughness, Value::Common(0. | 1. | 2.)) {
                        label.into()
                    } else {
                        title(label, &properties.roughness)
                    },
                    row,
                ));
            }
            if properties.start_head.available() {
                let mut row = div().flex().gap(u(8.));
                for (popup, key, label, value, start) in [
                    (
                        Popup::StartHead,
                        "start-head",
                        i18n::t!("drawing.start_head"),
                        &properties.start_head,
                        true,
                    ),
                    (
                        Popup::EndHead,
                        "end-head",
                        i18n::t!("drawing.end_head"),
                        &properties.end_head,
                        false,
                    ),
                ] {
                    let entity = cx.entity().downgrade();
                    row = row.child(
                        control(
                            format!("drawing-{key}"),
                            label,
                            self.popup.as_ref() == Some(&popup),
                            cx,
                        )
                        .relative()
                        .child(
                            canvas(
                                move |bounds, _, cx| {
                                    let _ = entity.update(cx, |this, _| {
                                        this.head_bounds[if start { 0 } else { 1 }] = bounds;
                                    });
                                },
                                |_, _, _, _| {},
                            )
                            .absolute()
                            .size_full(),
                        )
                        .child(match value {
                            Value::Common(head) => {
                                head_icon(*head, start, rgb(palette.foreground).into())
                                    .into_any_element()
                            }
                            _ => Icon::ChevronsUpDown
                                .element(rgb(palette.foreground).into())
                                .into_any_element(),
                        })
                        .on_click(cx.listener(
                            move |this, _, window, cx| {
                                this.open_section(popup.clone(), window, cx);
                                cx.stop_propagation();
                            },
                        )),
                    );
                }
                card = card.child(group(i18n::t!("drawing.arrowheads").into(), row));
            }
            if properties.arrow_type.available() {
                let mut row = div().flex().gap(u(8.));
                for (kind, label, icon) in [
                    (
                        drawing::ArrowType::Straight,
                        i18n::t!("drawing.straight"),
                        Icon::DrawingArrow,
                    ),
                    (
                        drawing::ArrowType::Curved,
                        i18n::t!("drawing.curved"),
                        Icon::ArrowCurved,
                    ),
                    (
                        drawing::ArrowType::Elbow,
                        i18n::t!("drawing.elbow"),
                        Icon::ArrowElbow,
                    ),
                ] {
                    let selected = properties.arrow_type == Value::Common(kind);
                    row = row.child(
                        self.property_button(
                            format!("drawing-arrow-type-{}", kind.key()),
                            label.into(),
                            selected,
                            Change::ArrowType(kind),
                            cx,
                        )
                        .child(
                            icon.element(
                                rgb(if selected {
                                    palette.selected_foreground
                                } else {
                                    palette.foreground
                                })
                                .into(),
                            ),
                        ),
                    );
                }
                card = card.child(group(i18n::t!("drawing.arrow_type").into(), row));
            }
        }
        if matches!(section, None | Some(Popup::Text)) && properties.font_size.available() {
            let mut row = div().flex().flex_wrap().gap(u(8.));
            for (label, value) in [("S", SMALL_FONT_SIZE), ("M", 20.), ("L", 28.), ("XL", 36.)] {
                let selected = properties.font_size == Value::Common(value);
                row = row.child(
                    self.property_button(
                        format!("drawing-font-{value}"),
                        format!("{} {label} ({value})", i18n::t!("drawing.font_size")),
                        selected,
                        Change::FontSize(value),
                        cx,
                    )
                    .child(
                        div()
                            .text_size(u(16.))
                            .text_color(rgb(if selected {
                                palette.selected_foreground
                            } else {
                                palette.foreground
                            }))
                            .child(label),
                    ),
                );
            }
            card = card.child(group(
                if properties.has_sticky_font_size
                    || matches!(
                        properties.font_size,
                        Value::Common(SMALL_FONT_SIZE | 20. | 28. | 36.)
                    )
                {
                    i18n::t!("drawing.font_size").into()
                } else {
                    title(i18n::t!("drawing.font_size"), &properties.font_size)
                },
                row,
            ));
        }
        if matches!(section, None | Some(Popup::Text)) && properties.align.available() {
            let mut row = div().flex().flex_wrap().gap(u(8.));
            for (key, label, align, icon) in [
                (
                    "left",
                    i18n::t!("drawing.align_left"),
                    TextAlign::Left,
                    Icon::AlignLeft,
                ),
                (
                    "center",
                    i18n::t!("drawing.align_center"),
                    TextAlign::Center,
                    Icon::AlignCenter,
                ),
                (
                    "right",
                    i18n::t!("drawing.align_right"),
                    TextAlign::Right,
                    Icon::AlignRight,
                ),
            ] {
                row = row.child(
                    self.property_button(
                        format!("drawing-align-{key}"),
                        label.to_owned(),
                        properties.align == Value::Common(align),
                        Change::Align(align),
                        cx,
                    )
                    .child(
                        icon.element(
                            rgb(if properties.align == Value::Common(align) {
                                palette.selected_foreground
                            } else {
                                palette.foreground
                            })
                            .into(),
                        ),
                    ),
                );
            }
            let heading = if matches!(properties.align, Value::Mixed)
                || matches!(properties.vertical_align, Value::Mixed)
            {
                format!(
                    "{} · {}",
                    i18n::t!("drawing.text_align"),
                    i18n::t!("drawing.mixed")
                )
            } else {
                i18n::t!("drawing.text_align").to_owned()
            };
            let mut alignment = div().flex().flex_col().gap(u(8.)).child(row);
            if properties.vertical_align.available() {
                let mut row = div().flex().gap(u(8.));
                for (key, value, label, icon) in [
                    (
                        "top",
                        drawing::VerticalAlign::Top,
                        i18n::t!("drawing.align_top"),
                        Icon::AlignTop,
                    ),
                    (
                        "middle",
                        drawing::VerticalAlign::Middle,
                        i18n::t!("drawing.align_middle"),
                        Icon::AlignMiddle,
                    ),
                    (
                        "bottom",
                        drawing::VerticalAlign::Bottom,
                        i18n::t!("drawing.align_bottom"),
                        Icon::AlignBottom,
                    ),
                ] {
                    row = row.child(
                        self.property_button(
                            format!("drawing-vertical-{key}"),
                            label.into(),
                            properties.vertical_align == Value::Common(value),
                            Change::VerticalAlign(value),
                            cx,
                        )
                        .child(
                            icon.element(
                                rgb(if properties.vertical_align == Value::Common(value) {
                                    palette.selected_foreground
                                } else {
                                    palette.foreground
                                })
                                .into(),
                            ),
                        ),
                    );
                }
                alignment = alignment.child(row);
            }
            card = card.child(
                group(heading, alignment)
                    .id("drawing-text-alignment")
                    .debug_selector(|| "drawing-text-alignment".into()),
            );
        }
        let opacity = if let Some(session) = &self.opacity {
            Value::Common(f64::from(session.value))
        } else {
            properties.opacity.clone()
        };
        // For an opacity-only selection, Actions is the only compact popup.
        let show_opacity = !matches!(section, Some(Popup::Actions))
            || !(properties.has_stroke_controls() || properties.font_size.available());
        if show_opacity && opacity.available() {
            card = card.child(group(
                if matches!(opacity, Value::Mixed) {
                    format!(
                        "{} · {}",
                        i18n::t!("drawing.opacity"),
                        i18n::t!("drawing.mixed")
                    )
                } else {
                    i18n::t!("drawing.opacity").into()
                },
                div()
                    .flex()
                    .flex_col()
                    .child(self.opacity_slider(opacity, cx))
                    .child(
                        div()
                            .flex()
                            .justify_between()
                            .text_size(u(10.))
                            .child("0")
                            .child("100"),
                    ),
            ));
        }
        if matches!(section, None | Some(Popup::Actions))
            && !self.selected.is_empty()
            && self.text.is_none()
        {
            let targets: Vec<_> = self
                .scene()
                .elements
                .iter()
                .filter(|e| self.selected.contains(&e.id))
                .collect();
            let grouped = targets.iter().any(|e| !e.group_ids.is_empty());
            let roots = targets
                .iter()
                .filter(|e| e.container_id().is_none())
                .count();
            let bound_arrow = targets.iter().any(|e| matches!(&e.kind,
                ElementKind::Arrow { start_binding, end_binding, .. } if start_binding.is_some() || end_binding.is_some()));
            let mut row = div()
                .flex()
                .flex_wrap()
                .gap(u(8.))
                .child(self.action_control("duplicate", i18n::t!("drawing.duplicate"), cx))
                .child(self.action_control("delete", i18n::t!("drawing.delete"), cx));
            let has_frame = targets.iter().any(|e| e.is_frame());
            for (key, label, enabled) in [
                ("group", i18n::t!("drawing.group"), roots > 1 && !has_frame),
                ("ungroup", i18n::t!("drawing.ungroup"), grouped),
                ("wrap-frame", i18n::t!("drawing.wrap_frame"), !has_frame),
                (
                    "rename-frame",
                    i18n::t!("drawing.rename_frame"),
                    self.single_frame().is_some(),
                ),
                (
                    "select-frame-children",
                    i18n::t!("drawing.select_frame_children"),
                    self.single_frame().is_some(),
                ),
                (
                    "remove-frame-children",
                    i18n::t!("drawing.remove_frame_children"),
                    self.single_frame().is_some(),
                ),
                ("unbind", i18n::t!("drawing.unbind"), bound_arrow),
                (
                    "edit-points",
                    i18n::t!("drawing.edit_points"),
                    self.single_editable_path().is_some(),
                ),
            ] {
                if enabled {
                    row = row.child(self.action_control(key, label, cx));
                }
            }
            if self.single_image().is_some() {
                row = row.child(self.action_control(
                    "crop",
                    if self.crop_edit.is_some() {
                        i18n::t!("drawing.crop_done")
                    } else {
                        i18n::t!("drawing.crop")
                    },
                    cx,
                ));
                if self.single_image().is_some_and(
                    |e| matches!(&e.kind, ElementKind::Image(image) if image.crop.is_some()),
                ) {
                    row = row.child(self.action_control(
                        "reset-crop",
                        i18n::t!("drawing.reset_crop"),
                        cx,
                    ));
                }
            }
            if targets
                .iter()
                .any(|e| matches!(e.kind, ElementKind::Image(_)))
            {
                row = row
                    .child(self.action_control(
                        "flip-horizontal",
                        i18n::t!("drawing.flip_horizontal"),
                        cx,
                    ))
                    .child(self.action_control(
                        "flip-vertical",
                        i18n::t!("drawing.flip_vertical"),
                        cx,
                    ));
            }
            if self.selected.len() == 1 {
                row = row.child(self.action_control("link", i18n::t!("drawing.link"), cx));
                if targets.iter().any(|e| e.attributes.link.is_some()) {
                    row = row.child(self.action_control(
                        "open-link",
                        i18n::t!("drawing.open_link"),
                        cx,
                    ));
                }
            }
            card = card.child(group(
                i18n::t!("drawing.layers").to_owned(),
                div()
                    .flex()
                    .flex_wrap()
                    .gap(u(8.))
                    .child(self.action_control("back", i18n::t!("drawing.back"), cx))
                    .child(self.action_control("backward", i18n::t!("drawing.backward"), cx))
                    .child(self.action_control("forward", i18n::t!("drawing.forward"), cx))
                    .child(self.action_control("front", i18n::t!("drawing.front"), cx)),
            ));
            // Only the command itself needs every unit's geometry.
            let units = self.arrangement_units().take(3).count();
            if units > 1 {
                let mut alignment = div().flex().flex_col().gap(u(8.));
                for buttons in [
                    [
                        ("align-left", i18n::t!("drawing.align_left")),
                        ("align-center", i18n::t!("drawing.align_center")),
                        ("align-right", i18n::t!("drawing.align_right")),
                        (
                            "distribute-horizontal",
                            i18n::t!("drawing.distribute_horizontal"),
                        ),
                    ],
                    [
                        ("align-top", i18n::t!("drawing.align_top")),
                        ("align-middle", i18n::t!("drawing.align_middle")),
                        ("align-bottom", i18n::t!("drawing.align_bottom")),
                        (
                            "distribute-vertical",
                            i18n::t!("drawing.distribute_vertical"),
                        ),
                    ],
                ] {
                    let mut row = div().flex().gap(u(8.));
                    for (key, label) in buttons {
                        let enabled = units >= 3 || !key.starts_with("distribute-");
                        row = row.child(self.action_button(key, label, enabled, cx));
                    }
                    alignment = alignment.child(row);
                }
                card = card.child(group(i18n::t!("drawing.align").into(), alignment));
            }
            card = card.child(group(
                i18n::t!("drawing.actions").to_owned(),
                div()
                    .flex()
                    .flex_col()
                    .gap(u(8.))
                    .child(row)
                    .when(self.crop_edit.is_some(), |el| {
                        el.child(i18n::t!("drawing.crop_hint"))
                    }),
            ));
        }
        card
    }

    pub fn tools_panel(&self, width: Pixels, cx: &mut Context<Self>) -> AnyElement {
        let theme = theme::theme(cx);
        let palette = Palette::for_theme(&theme);
        let properties = self.properties();
        ui::panel(&theme, theme.outline_background, cx)
            .id("drawing-tools-panel")
            .debug_selector(|| "drawing-tools-panel".into())
            .w(width)
            .h_full()
            .flex_none()
            .flex()
            .flex_col()
            .text_size(u(12.))
            .text_color(rgb(palette.foreground))
            // The whole dock, including its header and empty space, must not
            // transfer focus to the workspace on mouse-down. Child actions
            // can still explicitly focus a real input such as the hex field.
            .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
            .on_mouse_down(MouseButton::Middle, |_, window, _| window.prevent_default())
            .on_mouse_down(MouseButton::Right, |_, window, _| window.prevent_default())
            .child(
                div()
                    .debug_selector(|| "drawing-tools-header".into())
                    .h(u(ui::PANEL_HEADER_HEIGHT))
                    .flex_none()
                    .px_4()
                    .flex()
                    .items_center()
                    .border_b_1()
                    .border_color(Hsla::from(rgb(theme.border)).opacity(0.35))
                    .text_color(rgb(theme.muted))
                    .child(i18n::t!("drawing.tools")),
            )
            .child(
                div()
                    .id("drawing-tools-scroll")
                    .flex_1()
                    .min_h_0()
                    .p(u(12.))
                    .overflow_scroll()
                    .track_scroll(&self.property_scroll)
                    .when_else(
                        self.editable() && properties.opacity.available(),
                        |body| {
                            body.child(self.property_contents(None, &properties, cx).min_w(u(180.)))
                        },
                        |body| {
                            body.text_color(rgb(palette.muted))
                                .child(i18n::t!("drawing.tools_empty"))
                        },
                    ),
            )
            .into_any_element()
    }

    pub(crate) fn property_panel(
        &self,
        properties: &Properties,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if self.workspace_properties_visible.is_some()
            || !self.editable()
            || !properties.opacity.available()
        {
            return None;
        }
        let layout = self.chrome_layout(cx);
        if layout.compact {
            return Some(self.compact_properties(properties, cx));
        }
        Some(
            surface("drawing-properties", cx)
                .absolute()
                .left(u(layout.margin))
                .top(u(76.))
                .w(u(197.))
                .max_h(u(layout.panel_height()))
                .p(u(12.))
                .overflow_y_scroll()
                .track_scroll(&self.property_scroll)
                .child(self.property_contents(None, properties, cx))
                .into_any_element(),
        )
    }

    fn compact_properties(&self, p: &Properties, cx: &mut Context<Self>) -> AnyElement {
        let layout = self.chrome_layout(cx);
        let palette = Palette::for_theme(&theme::theme(cx));
        let mut rail = surface("drawing-properties-compact", cx)
            .absolute()
            .left(u(layout.margin))
            .top(u(76.))
            .w(u(50.))
            .p(u(8.))
            .h(self.compact_rail_bounds(p, cx).size.height)
            .flex()
            .flex_col()
            .gap(u(8.))
            .overflow_y_scroll();
        for (property, label, value) in [
            (
                Property::Stroke,
                self.stroke_color_label(),
                p.stroke.clone(),
            ),
            (Property::Fill, i18n::t!("drawing.fill"), p.fill.clone()),
        ] {
            if !value.available() {
                continue;
            }
            let color = match value {
                Value::Common(color) => Some(color),
                _ => None,
            };
            rail = rail.child(
                control(
                    format!("drawing-{}", property.key()),
                    label,
                    self.color_property() == Some(property),
                    cx,
                )
                .p(u(3.))
                .child(color_tile(color, palette))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.open_color(property, window, cx);
                    cx.stop_propagation();
                })),
            );
        }
        for (section, id, label, icon, available) in [
            (
                Popup::Stroke,
                "drawing-section-stroke",
                i18n::t!("drawing.stroke_properties"),
                Icon::Settings,
                p.has_stroke_controls(),
            ),
            (
                Popup::Text,
                "drawing-section-text",
                i18n::t!("drawing.text_properties"),
                Icon::DrawingText,
                p.font_size.available(),
            ),
            (
                Popup::Actions,
                "drawing-section-actions",
                i18n::t!("drawing.actions"),
                Icon::ChevronsUpDown,
                !self.selected.is_empty() && self.text.is_none(),
            ),
        ] {
            if available {
                rail = rail.child(
                    control(id, label, self.popup.as_ref() == Some(&section), cx)
                        .child(
                            icon.element(
                                rgb(if self.popup.as_ref() == Some(&section) {
                                    palette.selected_foreground
                                } else {
                                    palette.foreground
                                })
                                .into(),
                            ),
                        )
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.open_section(section.clone(), window, cx);
                            cx.stop_propagation();
                        })),
                );
            }
        }
        rail.into_any_element()
    }

    fn popup_card(
        &self,
        id: &'static str,
        title: &'static str,
        content: Div,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let layout = self.chrome_layout(cx);
        let mut bounds = layout.popover();
        if matches!(self.popup, Some(Popup::Link(_))) {
            if let Some(card) = self.single_embed() {
                let rect = frame::screen_bounds(card, self.viewport, self.bounds);
                let center = (rect.center() - self.bounds.origin) / ui::scale(cx);
                let half_height = f32::from(rect.size.height) / ui::scale(cx) / 2.;
                bounds.width = 400_f32.min(layout.width - layout.margin * 2.);
                bounds.left = (f32::from(center.x) - bounds.width / 2.).clamp(
                    layout.margin,
                    (layout.width - layout.margin - bounds.width).max(layout.margin),
                );
                // Leave the rotation handle clear. Prefer below if there isn't
                // room between the upper edge of the card and the toolbar.
                let above = f32::from(center.y) - half_height - 194.;
                let below = f32::from(center.y) + half_height + 14.;
                bounds.top = (if above >= 68. { above } else { below }).clamp(
                    layout.margin,
                    (layout.height - layout.margin - 154.).max(layout.margin),
                );
                bounds.max_height = layout.height - bounds.top - layout.margin;
            } else {
                bounds.width = 320_f32.min((layout.width - bounds.left - layout.margin).max(0.));
            }
        }
        if matches!(self.popup, Some(Popup::FrameName(_)))
            && let Some(frame) = self.single_frame()
        {
            let anchor =
                frame::screen_bounds(frame, self.viewport, self.bounds).origin - self.bounds.origin;
            let scale = ui::scale(cx);
            bounds = layout.frame_name_popover(point(
                f32::from(anchor.x) / scale,
                f32::from(anchor.y) / scale,
            ));
        }
        if self.workspace_properties_visible.is_some() && self.color_property().is_some() {
            bounds.left = if self.property_scroll.bounds().left() >= self.bounds.right() {
                (layout.width - bounds.width - layout.margin).max(layout.margin)
            } else {
                layout.margin
            };
        }
        self.popup_surface(id, title, content, bounds.max_height, cx)
            .absolute()
            .left(u(bounds.left))
            .top(u(bounds.top))
            .w(u(bounds.width))
    }

    fn popup_surface(
        &self,
        id: &'static str,
        title: &'static str,
        content: Div,
        max_height: f32,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let palette = Palette::for_theme(&theme::theme(cx));
        surface(id, cx)
            .max_h(u(max_height))
            .overflow_hidden()
            .flex()
            .flex_col()
            .gap(u(8.))
            .p(u(8.))
            .when(
                self.color_property().is_none()
                    && self.popup != Some(Popup::Zoom)
                    && !(self.popup == Some(Popup::Text) && self.text.is_some()),
                |el| el.track_focus(&self.popup_focus),
            )
            .on_mouse_down_out(cx.listener(|this, event: &MouseDownEvent, window, cx| {
                if this.picker.is_some() && this.bounds.contains(&event.position) {
                    return;
                }
                if this.workspace_properties_visible.is_none()
                    && this.chrome_layout(cx).compact
                    && this
                        .compact_rail_bounds(&this.properties(), cx)
                        .contains(&event.position)
                {
                    // The rail switches/toggles the existing popover directly.
                    return;
                }
                let in_canvas = this.bounds.contains(&event.position);
                this.clear_popup(cx);
                if in_canvas {
                    this.focus_text_or_canvas(window, cx);
                    cx.stop_propagation();
                }
            }))
            .child(
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(u(4.))
                    .child(div().min_w_0().child(title))
                    .child(
                        control(
                            "drawing-popup-close",
                            i18n::t!("drawing.close_properties"),
                            false,
                            cx,
                        )
                        .child(Icon::Close.element(rgb(palette.foreground).into()))
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.dismiss_popup(window, cx);
                            cx.stop_propagation();
                        })),
                    ),
            )
            .child(
                content
                    .id("drawing-popup-scroll")
                    .debug_selector(|| "drawing-popup-scroll".into())
                    .min_h_0()
                    .max_h(u((max_height - 58.).max(0.)))
                    .px(u(4.))
                    .pb(u(4.))
                    .overflow_y_scroll()
                    .track_scroll(&self.popup_scroll),
            )
    }

    pub(crate) fn section_popup(
        &self,
        p: &Properties,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let section = self.popup.as_ref()?;
        if matches!(section, Popup::FrameName(_)) {
            let contents = div()
                .flex()
                .flex_col()
                .gap(u(8.))
                .child(self.property_input.clone())
                .child(self.action_control("save-frame-name", i18n::t!("drawing.save"), cx));
            return Some(
                self.popup_card(
                    "drawing-frame-name-popup",
                    i18n::t!("drawing.rename_frame"),
                    contents,
                    cx,
                )
                .into_any_element(),
            );
        }
        if matches!(section, Popup::Link(_)) {
            let hint = if self.single_embed().is_some() {
                i18n::t!("drawing.embed_hint")
            } else {
                i18n::t!("drawing.link_hint")
            };
            let contents = div()
                .flex()
                .flex_col()
                .gap(u(8.))
                .child(self.property_input.clone())
                .child(hint)
                .child(
                    div()
                        .flex()
                        .gap(u(8.))
                        .child(self.action_control("save-link", i18n::t!("drawing.save"), cx))
                        .child(self.action_control(
                            "remove-link",
                            i18n::t!("drawing.remove_link"),
                            cx,
                        )),
                );
            return Some(
                self.popup_card("drawing-link-popup", i18n::t!("drawing.link"), contents, cx)
                    .into_any_element(),
            );
        }
        let title = match section {
            Popup::Stroke => i18n::t!("drawing.stroke_properties"),
            Popup::Text => i18n::t!("drawing.text_properties"),
            Popup::Actions => i18n::t!("drawing.actions"),
            Popup::StartHead => i18n::t!("drawing.start_head"),
            Popup::EndHead => i18n::t!("drawing.end_head"),
            Popup::Zoom => return None,      // Hosted by the status bar.
            Popup::MoreTools => return None, // Anchored to the toolbar.
            Popup::Color(_) => return None,
            Popup::Link(_) | Popup::FrameName(_) => unreachable!(),
        };
        if matches!(section, Popup::StartHead | Popup::EndHead) {
            return Some(
                self.head_picker(*section == Popup::StartHead, p, cx)
                    .into_any_element(),
            );
        }
        let contents = self.property_contents(Some(section.clone()), p, cx);
        Some(
            self.popup_card("drawing-property-popup", title, contents, cx)
                .into_any_element(),
        )
    }

    fn head_picker(&self, start: bool, p: &Properties, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = Palette::for_theme(&theme::theme(cx));
        let value = if start { &p.start_head } else { &p.end_head };
        let options = |range: std::ops::Range<usize>, cx: &mut Context<Self>| {
            // Fixed rows preserve the four-column layout, including the short
            // last shape row before the separately labelled cardinality section.
            let mut rows = div().flex().flex_col().gap(u(8.));
            for chunk in HEAD_OPTIONS[range].chunks(4) {
                let mut row = div().flex().flex_none().gap(u(8.));
                for &(head, _, key) in chunk {
                    let selected = *value == Value::Common(head);
                    let label = if key.is_empty() {
                        head_label(head).to_owned()
                    } else {
                        format!("{} — {}", head_label(head), key.to_uppercase())
                    };
                    row = row.child(
                        self.property_button(
                            format!("drawing-head-{}", head.key()),
                            label,
                            selected,
                            if start {
                                Change::StartHead(head)
                            } else {
                                Change::EndHead(head)
                            },
                            cx,
                        )
                        .relative()
                        .child(head_icon(
                            head,
                            start,
                            rgb(if selected {
                                palette.selected_foreground
                            } else {
                                palette.foreground
                            })
                            .into(),
                        ))
                        .when(!key.is_empty(), |button| {
                            button.child(
                                div()
                                    .absolute()
                                    .right(u(2.))
                                    .bottom(u(2.))
                                    .text_size(u(9.))
                                    .line_height(u(10.))
                                    .text_color(rgb(palette.muted))
                                    .child(key),
                            )
                        }),
                    );
                }
                rows = rows.child(row);
            }
            rows
        };
        let mut content = div()
            .id("drawing-head-options")
            .flex()
            .flex_col()
            .gap(u(8.))
            .min_h_0()
            .overflow_y_scroll()
            .child(options(0..4, cx))
            .child(
                div()
                    .id("drawing-head-more")
                    .debug_selector(|| "drawing-head-more".into())
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_between()
                    .h(u(18.))
                    .cursor_pointer()
                    .text_size(u(12.))
                    .line_height(u(18.))
                    .child(i18n::t!("drawing.more_options"))
                    .child(
                        svg()
                            .path(Icon::ChevronRight.path())
                            .size(u(12.))
                            .text_color(rgb(palette.foreground))
                            .with_transformation(Transformation::rotate(radians(
                                if self.head_options_expanded {
                                    -std::f32::consts::FRAC_PI_2
                                } else {
                                    std::f32::consts::FRAC_PI_2
                                },
                            ))),
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.head_options_expanded = !this.head_options_expanded;
                        cx.notify();
                        cx.stop_propagation();
                    })),
            );
        if self.head_options_expanded {
            content = content
                .child(options(4..9, cx))
                .child(
                    div()
                        .flex_none()
                        .text_size(u(12.))
                        .line_height(u(18.))
                        .child(i18n::t!("drawing.cardinality")),
                )
                .child(options(9..15, cx));
        }
        let layout = self.chrome_layout(cx);
        let anchor = self.head_bounds[if start { 0 } else { 1 }];
        let scale = ui::scale(cx);
        // IconPicker: 8px padding/gaps, 32px controls, 12px anchor offsets.
        let width = 168_f32.min((layout.width - layout.margin * 2.).max(0.));
        let left = (f32::from(anchor.left() - self.bounds.left()) / scale + 12.).clamp(
            layout.margin,
            (layout.width - layout.margin - width).max(layout.margin),
        );
        let height = if self.head_options_expanded {
            260.
        } else {
            74.
        };
        let top = (f32::from(anchor.bottom() - self.bounds.top()) / scale + 12.)
            .min((layout.height - layout.margin - height).max(layout.margin));
        surface("drawing-property-popup", cx)
            .border_0()
            .rounded(u(4.))
            .absolute()
            .left(u(left))
            .top(u(top))
            .w(u(width))
            .max_h(u((layout.height - top - layout.margin).max(0.)))
            .p(u(8.))
            .flex()
            .flex_col()
            .track_focus(&self.popup_focus)
            .on_mouse_down_out(cx.listener(|this, event: &MouseDownEvent, window, cx| {
                if this
                    .head_bounds
                    .iter()
                    .any(|bounds| bounds.contains(&event.position))
                {
                    return;
                }
                this.dismiss_popup(window, cx);
            }))
            .child(content)
    }

    pub(crate) fn head_picker_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let start = self.popup == Some(Popup::StartHead);
        let key = &event.keystroke;
        if key.modifiers.control || key.modifiers.platform || key.modifiers.alt {
            return;
        }
        if let Some(&(head, _, _)) = HEAD_OPTIONS
            .iter()
            .find(|(_, _, shortcut)| !shortcut.is_empty() && *shortcut == key.key)
        {
            if HEAD_OPTIONS[4..].iter().any(|(value, _, _)| *value == head) {
                self.head_options_expanded = true;
            }
            self.apply_property(
                if start {
                    Change::StartHead(head)
                } else {
                    Change::EndHead(head)
                },
                window,
                cx,
            );
        }
    }

    fn action_control(
        &self,
        key: &'static str,
        label: &'static str,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        self.action_button(key, label, true, cx)
    }

    fn action_button(
        &self,
        key: &'static str,
        label: &'static str,
        enabled: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let palette = Palette::for_theme(&theme::theme(cx));
        let enabled = enabled && self.editable();
        control(format!("drawing-{key}"), label, false, cx)
            .when(!enabled, |el| el.opacity(0.35).cursor(CursorStyle::Arrow))
            .child(
                if key == "crop" && self.crop_edit.is_some() {
                    Icon::Check
                } else {
                    action_icon(key)
                }
                .element(rgb(palette.foreground).into()),
            )
            .on_click(cx.listener(move |this, _, window, cx| {
                if enabled {
                    this.panel_action(key, window, cx);
                }
                cx.stop_propagation();
            }))
    }

    pub fn status_zoom(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let theme = theme::theme(cx);
        let open = self.popup == Some(Popup::Zoom);
        let button = div()
            .id("drawing-zoom")
            .debug_selector(|| "drawing-zoom".into())
            .px(u(6.))
            .h(u(22.))
            .flex()
            .items_center()
            .rounded(u(4.))
            .cursor_pointer()
            .when(open, |el| el.bg(rgb(theme.hover)))
            .hover(move |style| style.bg(rgb(theme.hover)))
            .tooltip(|_, cx| ui::text_tooltip(i18n::t!("drawing.zoom"), cx))
            .child(format!("{:.0}%", self.viewport.zoom * 100.))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, window, cx| {
                    window.prevent_default();
                    // Outside mouse-down may already have dismissed the menu.
                    if open {
                        this.dismiss_popup(window, cx);
                    } else {
                        this.open_section(Popup::Zoom, window, cx);
                    }
                    cx.stop_propagation();
                }),
            );
        div()
            .relative()
            .flex_none()
            .child(button)
            .when(open, |el| {
                el.child(
                    div().absolute().top_0().right_0().child(deferred(
                        anchored()
                            .anchor(Anchor::BottomRight)
                            .offset(point(px(0.), -ui::scaled(4., cx)))
                            .snap_to_window()
                            .child(self.zoom_popup(window, cx)),
                    )),
                )
            })
            .into_any_element()
    }

    fn zoom_popup(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let palette = Palette::for_theme(&theme::theme(cx));
        let mut contents = div().flex().flex_col().gap(u(4.));
        for (key, label, shortcut) in [
            ("zoom-in", i18n::t!("drawing.zoom_in"), "Ctrl +"),
            ("zoom-out", i18n::t!("drawing.zoom_out"), "Ctrl −"),
            ("fit", i18n::t!("drawing.fit"), "Shift 1"),
            (
                "fit-selection",
                i18n::t!("drawing.fit_selection"),
                "Shift 2",
            ),
            ("reset-zoom", i18n::t!("drawing.reset_zoom"), "Shift 0"),
        ] {
            let enabled = key != "fit-selection" || !self.selected.is_empty();
            contents = contents.child(
                control(format!("drawing-{key}"), label, false, cx)
                    .w_full()
                    .px(u(4.))
                    .gap(u(8.))
                    .justify_start()
                    .when(!enabled, |el| el.opacity(0.35).cursor(CursorStyle::Arrow))
                    .child(action_icon(key).element(rgb(palette.foreground).into()))
                    .child(div().flex_1().child(label))
                    .child(
                        div()
                            .text_size(u(10.))
                            .text_color(rgb(palette.muted))
                            .child(shortcut),
                    )
                    .on_click(cx.listener(move |this, _, window, cx| {
                        if enabled {
                            this.dismiss_popup(window, cx);
                            this.panel_action(key, window, cx);
                        }
                        cx.stop_propagation();
                    })),
            );
        }
        let viewport = window.viewport_size();
        self.popup_surface(
            "drawing-navigation-popup",
            i18n::t!("drawing.zoom"),
            contents,
            (f32::from(viewport.height) / ui::scale(cx) - 38.).max(0.),
            cx,
        )
        .w(viewport.width.min(ui::scaled(240., cx)))
        .into_any_element()
    }

    fn opacity_slider(&self, value: Value<f64>, cx: &mut Context<Self>) -> impl IntoElement {
        let entity = cx.entity();
        let palette = Palette::for_theme(&theme::theme(cx));
        div()
            .id("drawing-opacity")
            .debug_selector(|| "drawing-opacity".into())
            .h(u(24.))
            .w_full()
            .px(u(6.))
            .cursor_pointer()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, event: &MouseDownEvent, window, cx| {
                    this.begin_opacity(event.position.x, window, cx);
                    // Capture this drag before it reaches the dock's mouse-down
                    // handler or the workspace's default focus handler.
                    cx.stop_propagation();
                }),
            )
            .child(
                canvas(
                    |_, _, _| (),
                    move |bounds, _, window, cx| {
                        entity.update(cx, |this, cx| {
                            this.opacity_bounds = bounds;
                            let thickness = ui::scaled(4., cx);
                            let radius = ui::scaled(6., cx);
                            let track = Bounds::new(
                                bounds.origin
                                    + point(px(0.), bounds.size.height / 2. - thickness / 2.),
                                size(bounds.size.width, thickness),
                            );
                            window.paint_quad(
                                fill(track, rgb(palette.control)).corner_radii(thickness / 2.),
                            );
                            if let Value::Common(value) = value {
                                let x = bounds.size.width * value as f32 / 100.;
                                window.paint_quad(
                                    fill(
                                        Bounds::new(track.origin, size(x, thickness)),
                                        rgb(palette.slider),
                                    )
                                    .corner_radii(thickness / 2.),
                                );
                                window.paint_quad(
                                    fill(
                                        Bounds::new(
                                            bounds.origin
                                                + point(
                                                    x - radius,
                                                    bounds.size.height / 2. - radius,
                                                ),
                                            size(radius * 2., radius * 2.),
                                        ),
                                        rgb(palette.foreground),
                                    )
                                    .corner_radii(radius),
                                );
                            }
                            if this.opacity.is_some() {
                                let weak = cx.entity().downgrade();
                                window.on_mouse_event(
                                    move |event: &MouseMoveEvent, phase, _, cx| {
                                        if phase == DispatchPhase::Capture {
                                            weak.update(cx, |this, cx| {
                                                this.update_opacity(event.position.x, cx)
                                            })
                                            .ok();
                                            cx.stop_propagation();
                                        }
                                    },
                                );
                            }
                            // A click can finish before the slider repaints its drag.
                            let weak = cx.weak_entity();
                            window.on_mouse_event(move |event: &MouseUpEvent, phase, _, cx| {
                                if phase == DispatchPhase::Capture
                                    && event.button == MouseButton::Left
                                {
                                    weak.update(cx, |this, cx| {
                                        if this.opacity.is_some() {
                                            this.update_opacity(event.position.x, cx);
                                            this.finish_opacity(cx);
                                            cx.stop_propagation();
                                        }
                                    })
                                    .ok();
                                }
                            });
                        });
                    },
                )
                .size_full(),
            )
    }

    pub(crate) fn open_color(
        &mut self,
        property: Property,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.editable() {
            return;
        }
        if self.color_property() == Some(property) {
            self.close_color(window, cx);
            return;
        }
        let value = match property {
            Property::Stroke => self.properties().stroke,
            Property::Fill => self.properties().fill,
            _ => return,
        };
        if !value.available() {
            return;
        }
        let targets = self.property_targets(property);
        self.cancel_gesture();
        self.popup = Some(Popup::Color(chrome::ColorSession { property, targets }));
        self.popup_scroll.set_offset(point(px(0.), px(0.)));
        let value = match value {
            Value::Common(v) if v != "transparent" => v,
            _ => String::new(),
        };
        self.property_input.update(cx, |input, cx| {
            input.reset(property_input::InputMode::Color, &value, window, cx)
        });
        cx.notify();
    }

    pub(crate) fn close_color(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.color_property().is_some() {
            self.dismiss_popup(window, cx);
        }
    }

    pub(crate) fn color_popup(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let property = self.color_property()?;
        let palette = Palette::for_theme(&theme::theme(cx));
        let mut colors = div().flex().flex_wrap().gap(u(6.));
        for (index, color) in [
            "transparent",
            "#ffffff",
            "#868e96",
            "#1e1e1e",
            "#e03131",
            "#f08c00",
            "#fab005",
            "#2f9e44",
            "#0c8599",
            "#1971c2",
            "#6741d9",
            "#c2255c",
            "#ffc9c9",
            "#ffec99",
            "#b2f2bb",
            "#a5d8ff",
        ]
        .into_iter()
        .enumerate()
        {
            if self.tool == Tool::Bucket && color == "transparent" {
                continue;
            }
            colors = colors.child(
                control(format!("drawing-palette-{index}"), color, false, cx)
                    .size(u(28.))
                    .p(u(2.))
                    .child(color_tile(Some(color.to_owned()), palette))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        let change = if property == Property::Stroke {
                            Change::Stroke(color.into())
                        } else {
                            Change::Fill(color.into())
                        };
                        this.apply_property(change, window, cx);
                        this.close_color(window, cx);
                        cx.stop_propagation();
                    })),
            );
        }
        // In short popovers put the focused input first. This keeps it reachable
        // in the current frame without depending on last frame's scroll bounds.
        let input_first = self.chrome_layout(cx).popover().max_height < 400.;
        let mut contents = div().flex().flex_col().gap(u(10.));
        let mut colors = Some(colors.flex_none());
        if !input_first {
            contents = contents.child(colors.take().unwrap());
        }
        contents = contents
            .when(!input_first, |content| {
                content.child(div().flex_none().child(i18n::t!("drawing.hex")))
            })
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(u(4.))
                    .child(div().flex_1().min_w_0().child(self.property_input.clone()))
                    .child(
                        control(
                            "drawing-picker",
                            format!("{} — I", i18n::t!("drawing.picker")),
                            self.picker.is_some(),
                            cx,
                        )
                        .child(Icon::DrawingPicker.element(rgb(palette.foreground).into()))
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.toggle_palette_picker(window, cx);
                            cx.stop_propagation();
                        })),
                    ),
            )
            .child(
                div()
                    .flex_none()
                    .text_size(u(10.))
                    .text_color(rgb(palette.muted))
                    .child(i18n::t!("drawing.hex_hint")),
            )
            .child(
                control("drawing-color-apply", i18n::t!("drawing.apply"), false, cx)
                    .w_full()
                    .track_focus(&self.popup_focus)
                    .focus(|style| style.border_1().border_color(rgb(palette.accent)))
                    .child(Icon::Check.element(rgb(palette.foreground).into()))
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.property_input.update(cx, |input, cx| {
                            window.focus(&input.focus, cx);
                            input.submit(cx);
                        });
                        cx.stop_propagation();
                    })),
            );
        if let Some(colors) = colors {
            contents = contents.child(colors);
        }
        Some(
            self.popup_card(
                "drawing-color-popup",
                if property == Property::Stroke {
                    self.stroke_color_label()
                } else {
                    i18n::t!("drawing.fill")
                },
                contents,
                cx,
            )
            .into_any_element(),
        )
    }
}

fn action_icon(key: &str) -> Icon {
    match key {
        "align-left" => Icon::ObjectAlignLeft,
        "align-center" => Icon::ObjectAlignCenter,
        "align-right" => Icon::ObjectAlignRight,
        "align-top" => Icon::ObjectAlignTop,
        "align-middle" => Icon::ObjectAlignMiddle,
        "align-bottom" => Icon::ObjectAlignBottom,
        "distribute-horizontal" => Icon::DistributeHorizontal,
        "distribute-vertical" => Icon::DistributeVertical,
        "crop" => Icon::Crop,
        "reset-crop" => Icon::Maximize,
        "flip-horizontal" => Icon::FlipHorizontal,
        "flip-vertical" => Icon::FlipVertical,
        "link" => Icon::Link,
        "open-link" => Icon::ExternalLink,
        "save-link" => Icon::Check,
        "remove-link" => Icon::Unlink,
        "wrap-frame" => Icon::DrawingFrame,
        "rename-frame" => Icon::Rename,
        "save-frame-name" => Icon::Check,
        "select-frame-children" => Icon::SelectAll,
        "remove-frame-children" => Icon::Unlink,
        "fit" => Icon::ZoomFit,
        "fit-selection" => Icon::ZoomSelection,
        "reset-zoom" => Icon::ZoomReset,
        "zoom-in" => Icon::Plus,
        "zoom-out" => Icon::Dash,
        "group" => Icon::Group,
        "ungroup" => Icon::Ungroup,
        "unbind" => Icon::Unlink,
        "edit-points" => Icon::DrawingLine,
        "back" => Icon::LayerBack,
        "backward" => Icon::LayerDown,
        "forward" => Icon::LayerUp,
        "front" => Icon::LayerFront,
        "rotate-left" => Icon::RotateLeft,
        "rotate-right" => Icon::RotateRight,
        "duplicate" => Icon::Copy,
        "delete" => Icon::Trash,
        _ => unreachable!("drawing action must have an icon: {key}"),
    }
}

fn surface(id: &'static str, cx: &App) -> Stateful<Div> {
    let palette = Palette::for_theme(&theme::theme(cx));
    div()
        .id(id)
        .debug_selector(move || id.into())
        .occlude()
        .font(ui::font(cx))
        .text_size(u(12.))
        .text_color(rgb(palette.foreground))
        .bg(rgb(palette.surface))
        .border_1()
        .border_color(rgb(palette.border))
        .rounded(u(8.))
        .shadow_md()
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_mouse_down(MouseButton::Middle, |_, _, cx| cx.stop_propagation())
        .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
        .on_mouse_move(|_, _, cx| cx.stop_propagation())
        .on_scroll(|_, _, cx| cx.stop_propagation())
}
