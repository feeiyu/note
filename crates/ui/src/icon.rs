use gpui::{prelude::*, *};

// Keep the public icon names, asset paths and embedded bytes in one registry.
// Both element-based rendering and canvas painting use these same paths.
macro_rules! icons {
    ($($variant:ident => $name:literal),+ $(,)?) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub enum Icon {
            $($variant),+
        }

        impl Icon {
            pub const ALL: &'static [Self] = &[$(Self::$variant),+];

            pub fn path(self) -> &'static str {
                match self {
                    $(Self::$variant => concat!("icons/", $name, ".svg")),+
                }
            }

            pub(crate) fn bytes(self) -> &'static [u8] {
                match self {
                    $(Self::$variant =>
                        include_bytes!(concat!("../assets/icons/", $name, ".svg"))),+
                }
            }
        }
    };
}

icons! {
    Note => "note",
    Download => "download",
    Search => "search",
    CaseSensitive => "case_sensitive",
    WholeWord => "whole_word",
    Regex => "regex",
    Replace => "replace",
    ReplaceNext => "replace_next",
    ReplaceAll => "replace_all",
    ChevronLeft => "chevron_left",
    ChevronRight => "chevron_right",
    Close => "close",
    Pin => "pin",
    Code => "code",
    PreviewCode => "preview_code",
    Calendar => "calendar",
    Tag => "tag",
    Copy => "copy",
    RelativePath => "relative_path",
    AbsolutePath => "absolute_path",
    Maximize => "maximize",
    Plus => "plus",
    Ellipsis => "ellipsis",
    FileDiff => "file_diff",
    CompareFiles => "compare_files",
    History => "history",
    Camera => "camera",
    SelectForCompare => "select_for_compare",
    SplitColumns => "split_columns",
    SplitRows => "split_rows",
    OutlineLeft => "outline_left",
    OutlineRight => "outline_right",
    Swap => "swap",
    ArrowUp => "arrow_up",
    ArrowDown => "arrow_down",
    Dash => "dash",
    Folder => "folder",
    FolderOpen => "folder_open",
    File => "file",
    FileText => "file_text",
    FileJavaScript => "file_javascript",
    FileCpp => "file_cpp",
    FilePlus => "file_plus",
    FolderPlus => "folder_plus",
    FolderMinus => "folder_minus",
    Rename => "rename",
    Info => "info",
    Lightbulb => "lightbulb",
    MessageSquareWarning => "message_square_warning",
    Warning => "warning",
    OctagonAlert => "octagon_alert",
    ExpandAll => "expand_all",
    CollapseAll => "collapse_all",
    Book => "book",
    Image => "image",
    Crop => "crop",
    FlipHorizontal => "flip_horizontal",
    FlipVertical => "flip_vertical",
    Link => "link",
    ExternalLink => "external_link",
    SortAscending => "sort_ascending",
    SortDescending => "sort_descending",
    InsertLeft => "insert_left",
    InsertRight => "insert_right",
    InsertAbove => "insert_above",
    InsertBelow => "insert_below",
    AlignLeft => "align_left",
    AlignCenter => "align_center",
    AlignRight => "align_right",
    AlignTop => "align_top",
    AlignMiddle => "align_middle",
    AlignBottom => "align_bottom",
    ObjectAlignLeft => "object_align_left",
    ObjectAlignCenter => "object_align_center",
    ObjectAlignRight => "object_align_right",
    ObjectAlignTop => "object_align_top",
    ObjectAlignMiddle => "object_align_middle",
    ObjectAlignBottom => "object_align_bottom",
    DistributeHorizontal => "distribute_horizontal",
    DistributeVertical => "distribute_vertical",
    Trash => "trash",
    Reply => "reply",
    Upload => "upload",
    CircleCheck => "circle_check",
    Agent => "agent",
    MessageCircle => "message_circle",
    Eye => "eye",
    EyeOff => "eye_off",
    ChevronDown => "chevron_down",
    ChevronsUpDown => "chevrons_up_down",
    Check => "check",
    ListTree => "list_tree",
    PanelLeft => "panel_left",
    PanelRight => "panel_right",
    Bold => "bold",
    Italic => "italic",
    Heading1 => "heading_1",
    Heading2 => "heading_2",
    Heading3 => "heading_3",
    Heading4 => "heading_4",
    Heading5 => "heading_5",
    Pilcrow => "pilcrow",
    Paintbrush => "paintbrush",
    Highlighter => "highlighter",
    Settings => "settings",
    SlidersHorizontal => "sliders_horizontal",
    Table => "table",
    Scissors => "scissors",
    Clipboard => "clipboard",
    SelectAll => "square_dashed",
    Strikethrough => "strikethrough",
    RemoveFormatting => "remove_formatting",
    List => "list",
    ListOrdered => "list_ordered",
    ListTodo => "list_todo",
    Quote => "quote",
    DrawingSelect => "drawing_select",
    DrawingHand => "drawing_hand",
    DrawingRectangle => "drawing_rectangle",
    DrawingFrame => "drawing_frame",
    DrawingStickyNote => "drawing_sticky_note",
    DrawingDiamond => "drawing_diamond",
    DrawingPolygon => "drawing_polygon",
    DrawingEllipse => "drawing_ellipse",
    DrawingArrow => "drawing_arrow",
    DrawingLine => "drawing_line",
    DrawingText => "drawing_text",
    Lock => "lock",
    Unlock => "unlock",
    StrokeDashed => "stroke_dashed",
    StrokeDotted => "stroke_dotted",
    StrokeArtist => "stroke_artist",
    StrokeCartoonist => "stroke_cartoonist",
    FillHachure => "fill_hachure",
    FillCrossHatch => "fill_cross_hatch",
    FillSolid => "fill_solid",
    CornersSharp => "corners_sharp",
    CornersRound => "corners_round",
    ArrowLeft => "arrow_left",
    ArrowUpRight => "arrow_up_right",
    ArrowCurved => "arrow_curved",
    ArrowElbow => "arrow_elbow",
    HeadNone => "head_none",
    HeadArrow => "head_arrow",
    HeadTriangle => "head_triangle",
    HeadTriangleOutline => "head_triangle_outline",
    HeadCircle => "head_circle",
    HeadCircleOutline => "head_circle_outline",
    HeadDiamond => "head_diamond",
    HeadDiamondOutline => "head_diamond_outline",
    HeadBar => "head_bar",
    HeadOne => "head_one",
    HeadMany => "head_many",
    HeadOneMany => "head_one_many",
    HeadExactlyOne => "head_exactly_one",
    HeadZeroOne => "head_zero_one",
    HeadZeroMany => "head_zero_many",
    BindingOrbit => "binding_orbit",
    BindingInside => "binding_inside",
    Undo => "undo",
    Redo => "redo",
    LayerBack => "layer_back",
    LayerDown => "layer_down",
    LayerUp => "layer_up",
    LayerFront => "layer_front",
    Group => "group",
    Ungroup => "ungroup",
    Unlink => "unlink",
    RotateLeft => "rotate_left",
    RotateRight => "rotate_right",
    Save => "save",
    SaveAs => "save_as",
    ZoomFit => "zoom_fit",
    ZoomSelection => "zoom_selection",
    ZoomReset => "zoom_reset",
    Menu => "menu",
}

impl Icon {
    /// A theme-colored 16px SVG. Install `UiAssets` on the application first.
    pub fn element(self, color: Hsla) -> Svg {
        svg()
            .path(self.path())
            .size(crate::u(16.))
            .flex_none()
            .text_color(color)
    }
}
