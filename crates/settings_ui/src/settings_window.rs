//! Zed-style auxiliary window: singleton activation, sidebar search/navigation,
//! a file-scope header, and label/description rows with controls on the right.
#[path = "shortcuts_page.rs"]
mod shortcuts_page;

use gpui::prelude::*;
use gpui::*;
use i18n::t;
use settings::{Appearance, PreviewEditMode, PreviewEditTrigger, PreviewKind, UpdateSource};
use text_input::TextInput;
use theme::BlockMargin;
use ui::{platform_window, window_frame, window_icon};

const SIDEBAR_WIDTH: f32 = 226.;
const CONTENT_MIN_WIDTH: f32 = 400.;

// Settings are an application surface, not a Markdown page. Use One Light's
// neutral UI surfaces rather than the document's white/GitHub-blue palette.
// Dark mode already uses One Dark's surface colors.
#[derive(Clone, Copy)]
struct ControlColors {
    background: u32,
    surface: u32,
    border: u32,
    hover: u32,
}

impl ControlColors {
    fn new(theme: theme::Theme) -> Self {
        if theme.is_dark {
            Self {
                background: theme.background,
                surface: theme.button,
                border: theme.border_variant,
                hover: theme.button_hover,
            }
        } else {
            Self {
                background: 0xfafafa,
                surface: 0xebebec,
                border: 0xdfdfe0,
                hover: 0xdfdfe0,
            }
        }
    }
}

// Mirrors Zed's SwitchColor::Accent and Switch::render. Keep alpha so the
// active track blends with the surface, rather than a solid accent pill.
fn switch_colors(theme: theme::Theme, on: bool) -> (Hsla, Hsla, Hsla) {
    let accent: Hsla = rgb(if theme.is_dark {
        theme.accent
    } else {
        0x5c78e2
    })
    .into();
    let text: Hsla = rgb(theme.text).into();
    let (background, border) = if on {
        (accent.opacity(0.4), accent.opacity(0.2))
    } else {
        (
            rgb(ControlColors::new(theme).surface).into(),
            rgb(if theme.is_dark {
                theme.border
            } else {
                0xc9c9ca
            })
            .into(),
        )
    };
    let adjust = if theme.is_dark { 1. } else { 1.5 };
    let hover = background.blend(text.opacity(if on { 0.16 * adjust } else { 0.05 * adjust }));
    (background, border, hover)
}

actions!(
    workspace,
    [
        OpenSettings,
        CloseSettings,
        DismissSettingsControl,
        FocusSettingsSearch,
        ResetInterface
    ]
);

pub fn init(cx: &mut App) {
    use settings::shortcuts::Shortcut;
    struct Initialized;
    impl Global for Initialized {}
    if cx.has_global::<Initialized>() {
        return;
    }
    cx.set_global(Initialized);
    ui::menu::init_shortcuts(cx);
    cx.bind_keys([KeyBinding::new(
        "escape",
        DismissSettingsControl,
        Some("SettingsControl"),
    )]);
    settings::shortcuts::register(
        cx,
        [
            Shortcut::new(
                "settings.title",
                OpenSettings,
                None,
                if cfg!(target_os = "macos") {
                    &["cmd-,", "ctrl-,"]
                } else {
                    &["ctrl-,", "cmd-,"]
                },
            ),
            Shortcut::new(
                "shortcuts.close_settings",
                CloseSettings,
                Some("Settings"),
                &["escape", "ctrl-w", "cmd-w"],
            ),
            Shortcut::new(
                "shortcuts.search_settings",
                FocusSettingsSearch,
                Some("Settings"),
                &["ctrl-f", "cmd-f"],
            ),
            Shortcut::new(
                "settings.reset",
                ResetInterface,
                Some("Settings"),
                &["ctrl-0", "cmd-0"],
            ),
        ],
    );
}

/// The UI depends only on a window handle, never on a workspace or document.
pub fn open(window: &Window, cx: &mut App) {
    let original = window.window_handle();
    let display = window.display(cx);
    let placement = Placement {
        bounds: centered_bounds(
            window.bounds(),
            display.as_ref().map(|d| d.visible_bounds()),
        ),
        display_id: display.map(|display| display.id()),
        scale_factor: window.scale_factor(),
    };
    // Defer until the caller is off the stack before activating an existing window.
    cx.defer(move |cx| open_settings_window(original, placement, cx));
}

#[derive(Clone, Copy)]
struct Placement {
    bounds: Bounds<Pixels>,
    display_id: Option<DisplayId>,
    scale_factor: f32,
}

fn centered_bounds(parent: Bounds<Pixels>, visible: Option<Bounds<Pixels>>) -> Bounds<Pixels> {
    let desired = size(px(900.), px(750.));
    let size = visible.map_or(desired, |visible| desired.min(&visible.size));
    let mut bounds = Bounds::centered_at(parent.center(), size);
    if let Some(visible) = visible {
        bounds.origin.x = bounds
            .origin
            .x
            .clamp(visible.left(), visible.right() - size.width);
        bounds.origin.y = bounds
            .origin
            .y
            .clamp(visible.top(), visible.bottom() - size.height);
    }
    bounds
}

// Window creation is asynchronous. Keep a single request in flight and return
// focus to the most recent caller when the settings window closes.
struct PendingSettingsOpen(AnyWindowHandle);
impl Global for PendingSettingsOpen {}

fn open_settings_window(original: AnyWindowHandle, placement: Placement, cx: &mut App) {
    if cx.has_global::<PendingSettingsOpen>() {
        cx.global_mut::<PendingSettingsOpen>().0 = original;
        return;
    }
    if let Some(existing) = cx
        .windows()
        .into_iter()
        .find_map(|w| w.downcast::<SettingsWindow>())
    {
        existing
            .update(cx, |settings, window, _| {
                settings.original = Some(original);
                window.activate_window();
            })
            .ok();
        return;
    }
    cx.set_global(PendingSettingsOpen(original));
    let open = cx.open_window(
        WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(placement.bounds)),
            display_id: placement.display_id,
            // Wayland ignores absolute top-level origins. A non-modal floating
            // window supplies the parent relationship for compositor placement
            // without blocking document editing like WindowKind::Dialog.
            kind: auxiliary_window_kind(cx),
            window_min_size: Some(size(px(SIDEBAR_WIDTH + CONTENT_MIN_WIDTH), px(320.))),
            ..window_frame::window_options(t!("settings.window_title"))
        },
        move |window, cx| {
            let original = cx.remove_global::<PendingSettingsOpen>().0;
            theme::observe_system(window);
            // GPUI's X11 backend omits position hints, so the window manager
            // can replace the requested origin. Correct placement once after
            // mapping, using the actual client size (including decorations).
            window.on_next_frame(move |window, _| {
                // The first layout installs client insets, which can change
                // the native size. Position only after that layout completes.
                window.on_next_frame(move |_, cx| {
                    platform_window::center_new_window(
                        t!("settings.window_title"),
                        placement.bounds.center(),
                        placement.scale_factor,
                        cx,
                    );
                });
            });
            cx.new(|cx| SettingsWindow::new(Some(original), window, cx))
        },
    );
    cx.spawn(async move |cx| {
        if let Err(error) = open.await {
            cx.update(|cx| cx.remove_global::<PendingSettingsOpen>());
            eprintln!("Cannot open settings window: {error}");
        }
    })
    .detach();
}

fn auxiliary_window_kind(cx: &App) -> WindowKind {
    if cx.compositor_name() == "Wayland" {
        return WindowKind::Floating;
    }
    WindowKind::Normal
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Page {
    General,
    Appearance,
    Editor,
    Images,
    ThemeStyle,
    Shortcuts,
}

impl Page {
    const ALL: [Self; 6] = [
        Self::General,
        Self::Appearance,
        Self::Editor,
        Self::Images,
        Self::ThemeStyle,
        Self::Shortcuts,
    ];

    fn title(self) -> &'static str {
        t!(self.title_key())
    }

    fn title_key(self) -> &'static str {
        match self {
            Self::General => "settings.general",
            Self::Appearance => "settings.appearance",
            Self::Editor => "settings.editor",
            Self::Images => "settings.images",
            Self::ThemeStyle => "settings.theme_style",
            Self::Shortcuts => "shortcuts.title",
        }
    }

    fn id(self) -> &'static str {
        match self {
            Self::General => "general",
            Self::Appearance => "appearance",
            Self::Editor => "editor",
            Self::Images => "images",
            Self::ThemeStyle => "theme-style",
            Self::Shortcuts => "shortcuts",
        }
    }

    fn matches(self, query: &str, cx: &App) -> bool {
        if self == Self::Shortcuts {
            return shortcuts_page::title_matches(query)
                || settings::shortcuts::commands(cx)
                    .any(|command| shortcuts_page::matches(command, query, cx));
        }
        self.matching_fields(query, cx).next().is_some()
    }

    fn matching_fields(self, query: &str, cx: &App) -> impl Iterator<Item = Field> {
        let settings = settings::get(cx);
        self.fields().filter(move |field| {
            (*field != Field::MarkdownContentWidth || settings.markdown_content_width.is_some())
                && (*field != Field::ImageCustomPath
                    || settings.image_copy_mode == settings::ImageCopyMode::Custom)
                && (*field != Field::PicgoPath
                    || settings.image_uploader == settings::ImageUploader::Picgo)
                && (*field != Field::UploadCommand
                    || settings.image_uploader == settings::ImageUploader::Custom)
                && (*field != Field::AutoUpload
                    || settings.image_uploader != settings::ImageUploader::Disabled)
                && (field.matches(self, query) || field.matches_theme_name(query, cx))
        })
    }

    fn fields(self) -> impl Iterator<Item = Field> {
        let fixed: &[Field] = match self {
            Self::Shortcuts => &[],
            Self::General => &[Field::AutoUpdate, Field::UpdateSource, Field::Proxy],
            Self::Appearance => &[
                Field::Language,
                Field::ThemeFamily,
                Field::Theme,
                Field::CardLayout,
                Field::UiFont,
                Field::UiSize,
                Field::UiScale,
            ],
            Self::Editor => &[
                Field::SourceMode,
                Field::VimMode,
                Field::VimInsertExit,
                Field::StickyNoteVimMode,
                Field::BufferFont,
                Field::BufferSize,
                Field::CodeFont,
                Field::CodeSize,
                Field::MermaidFont,
                Field::SvgFont,
                Field::PdfFont,
                Field::MarkdownContentWidthMode,
                Field::MarkdownContentWidth,
                Field::SectionNumberDepth,
                Field::TableVerticalBorders,
                Field::StickyNoteMarkdown,
                Field::CodeIndentStyle,
                Field::TabSize,
                Field::CursorBlink,
                Field::CursorAnimation,
                Field::CursorTrailStrength,
                Field::ToolbarShortcutHints,
                Field::PreviewTrigger(PreviewEditTrigger::Caret),
                Field::PreviewTrigger(PreviewEditTrigger::VimI),
                Field::PreviewTrigger(PreviewEditTrigger::Enter),
                Field::PreviewTrigger(PreviewEditTrigger::DoubleClick),
                Field::PreviewMode(PreviewKind::Image),
                Field::PreviewMode(PreviewKind::Mermaid),
                Field::PreviewMode(PreviewKind::Formula),
                Field::PreviewMode(PreviewKind::Drawing),
                Field::MathPrediction,
                Field::MathFont,
                Field::MathSize,
                Field::MathColor,
            ],
            Self::Images => &[
                Field::ImageCopyMode,
                Field::ImageCustomPath,
                Field::Uploader,
                Field::PicgoPath,
                Field::UploadCommand,
                Field::AutoUpload,
            ],
            Self::ThemeStyle => &[
                Field::LineHeight,
                Field::CodeLineHeight,
                Field::HeadingLineHeight,
                Field::ListLineHeight,
                Field::QuoteLineHeight,
                Field::TableLineHeight,
                Field::QuotePadding,
                Field::QuoteBorderWidth,
                Field::CodePadding,
                Field::CodeVerticalPadding,
            ],
        };
        let margins = if self == Self::ThemeStyle {
            BlockMargin::ALL
        } else {
            &[]
        };
        fixed
            .iter()
            .copied()
            .chain(margins.iter().copied().map(Field::BlockMargin))
    }
}

/// One field identity drives row rendering, filtering, selection and writes.
/// A page can contain multiple independently editable fields.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Field {
    Language,
    AutoUpdate,
    UpdateSource,
    Proxy,
    ThemeFamily,
    Theme,
    SourceMode,
    PreviewTrigger(PreviewEditTrigger),
    PreviewMode(PreviewKind),
    MarkdownContentWidthMode,
    MarkdownContentWidth,
    ImageCopyMode,
    ImageCustomPath,
    Uploader,
    PicgoPath,
    UploadCommand,
    AutoUpload,
    SectionNumberDepth,
    StickyNoteMarkdown,
    StickyNoteVimMode,
    VimMode,
    VimInsertExit,
    CodeIndentStyle,
    TabSize,
    CursorBlink,
    ToolbarShortcutHints,
    CursorAnimation,
    CursorTrailStrength,
    BufferFont,
    BufferSize,
    CodeFont,
    CodeSize,
    MermaidFont,
    SvgFont,
    PdfFont,
    LineHeight,
    CodeLineHeight,
    HeadingLineHeight,
    ListLineHeight,
    QuoteLineHeight,
    TableLineHeight,
    QuotePadding,
    QuoteBorderWidth,
    CodePadding,
    CodeVerticalPadding,
    BlockMargin(BlockMargin),
    UiFont,
    UiSize,
    UiScale,
    CardLayout,
    TableVerticalBorders,
    MathPrediction,
    MathFont,
    MathSize,
    MathColor,
}

impl Field {
    fn is_switch(self) -> bool {
        matches!(
            self,
            Self::VimMode
                | Self::AutoUpload
                | Self::AutoUpdate
                | Self::SourceMode
                | Self::PreviewTrigger(_)
                | Self::StickyNoteMarkdown
                | Self::StickyNoteVimMode
                | Self::CursorBlink
                | Self::ToolbarShortcutHints
                | Self::CursorAnimation
                | Self::CardLayout
                | Self::TableVerticalBorders
                | Self::MathPrediction
        )
    }

    fn is_font(self) -> bool {
        matches!(self, Self::BufferFont | Self::UiFont) || self.inherited_font_label().is_some()
    }

    fn inherited_font_label(self) -> Option<&'static str> {
        match self {
            Self::MathFont => Some(t!("settings.follow_editor_font")),
            Self::CodeFont => Some(t!("settings.code_font_default")),
            Self::MermaidFont | Self::SvgFont | Self::PdfFont => {
                Some(t!("settings.follow_buffer_font"))
            }
            _ => None,
        }
    }

    fn is_number(self) -> bool {
        !self.is_switch()
            && !self.is_font()
            && !self.is_text()
            && !matches!(
                self,
                Self::Theme
                    | Self::ThemeFamily
                    | Self::Language
                    | Self::UpdateSource
                    | Self::CodeIndentStyle
                    | Self::ImageCopyMode
                    | Self::Uploader
                    | Self::MarkdownContentWidthMode
                    | Self::PreviewMode(_)
            )
    }

    fn is_text(self) -> bool {
        matches!(
            self,
            Self::MathColor
                | Self::VimInsertExit
                | Self::Proxy
                | Self::ImageCustomPath
                | Self::PicgoPath
                | Self::UploadCommand
        )
    }

    // Keep validation and stepping aligned with the settings' supported values,
    // including discrete zoom levels and the optional line-height inheritance.
    fn number_index(self, text: &str) -> Option<usize> {
        if self == Self::MarkdownContentWidth {
            return text
                .trim()
                .parse::<u16>()
                .ok()
                .filter(|width| settings::MARKDOWN_CONTENT_WIDTHS.contains(width))
                .map(usize::from);
        }
        let text = text.trim().trim_end_matches('%');
        if matches!(
            self,
            Self::HeadingLineHeight
                | Self::ListLineHeight
                | Self::QuoteLineHeight
                | Self::TableLineHeight
        ) && [
            settings::Locale::English,
            settings::Locale::SimplifiedChinese,
        ]
        .into_iter()
        .any(|locale| text == locale.text("settings.inherit"))
        {
            return Some(0);
        }
        self.options(&[])
            .iter()
            .position(|(_, label)| label.trim_end_matches('%') == text)
    }

    fn step_number(self, selected: usize, increase: bool) -> usize {
        if self == Self::MarkdownContentWidth {
            let stepped = if increase {
                selected + 50
            } else {
                selected.saturating_sub(50)
            };
            return stepped.clamp(
                usize::from(*settings::MARKDOWN_CONTENT_WIDTHS.start()),
                usize::from(*settings::MARKDOWN_CONTENT_WIDTHS.end()),
            );
        }
        if increase {
            (selected + 1).min(self.options(&[]).len() - 1)
        } else {
            selected.saturating_sub(1)
        }
    }

    fn key(self) -> &'static str {
        match self {
            Self::Language => "language",
            Self::AutoUpdate => "auto_update",
            Self::UpdateSource => "update_source",
            Self::Proxy => "proxy",
            Self::ThemeFamily => "theme_family",
            Self::Theme => "theme",
            Self::SourceMode => "source_mode",
            Self::PreviewTrigger(trigger) => match trigger {
                PreviewEditTrigger::Caret => "preview_edit.triggers.caret",
                PreviewEditTrigger::VimI => "preview_edit.triggers.vim_i",
                PreviewEditTrigger::Enter => "preview_edit.triggers.enter",
                PreviewEditTrigger::DoubleClick => "preview_edit.triggers.double_click",
            },
            Self::PreviewMode(kind) => match kind {
                PreviewKind::Image => "preview_edit.modes.image",
                PreviewKind::Mermaid => "preview_edit.modes.mermaid",
                PreviewKind::Formula => "preview_edit.modes.formula",
                PreviewKind::Drawing => "preview_edit.modes.drawing",
            },
            Self::MarkdownContentWidthMode => "markdown_content_width_mode",
            Self::ImageCopyMode => "image_copy_mode",
            Self::ImageCustomPath => "image_custom_path",
            Self::Uploader => "image_uploader",
            Self::PicgoPath => "picgo_path",
            Self::UploadCommand => "image_upload_command",
            Self::AutoUpload => "image_auto_upload",
            Self::MarkdownContentWidth => "markdown_content_width",
            Self::SectionNumberDepth => "section_number_depth",
            Self::StickyNoteMarkdown => "sticky_note_markdown",
            Self::StickyNoteVimMode => "sticky_note_vim_mode",
            Self::VimMode => "vim_mode",
            Self::VimInsertExit => "vim_insert_exit",
            Self::CodeIndentStyle => "code_indent_style",
            Self::TabSize => "tab_size",
            Self::CursorBlink => "cursor_blink",
            Self::ToolbarShortcutHints => "toolbar_shortcut_hints",
            Self::CursorAnimation => "cursor_animation",
            Self::CursorTrailStrength => "cursor_trail_strength",
            Self::BufferFont => "buffer_font_family",
            Self::BufferSize => "buffer_font_size",
            Self::CodeFont => "code_font_family",
            Self::MermaidFont => "mermaid_font_family",
            Self::SvgFont => "svg_font_family",
            Self::PdfFont => "pdf_font_family",
            Self::CodeSize => "code_font_size",
            Self::LineHeight => "line_height",
            Self::CodeLineHeight => "code_line_height",
            Self::HeadingLineHeight => "heading_line_height",
            Self::ListLineHeight => "list_line_height",
            Self::QuoteLineHeight => "quote_line_height",
            Self::TableLineHeight => "table_line_height",
            Self::QuotePadding => "quote_padding",
            Self::QuoteBorderWidth => "quote_border_width",
            Self::CodePadding => "code_padding",
            Self::CodeVerticalPadding => "code_vertical_padding",
            Self::BlockMargin(margin) => margin.key(),
            Self::UiFont => "ui_font_family",
            Self::UiSize => "ui_font_size",
            Self::UiScale => "ui_scale",
            Self::CardLayout => "card_layout",
            Self::TableVerticalBorders => "table_vertical_borders",
            Self::MathPrediction => "math_prediction.enabled",
            Self::MathFont => "math_prediction.font_family",
            Self::MathSize => "math_prediction.font_size",
            Self::MathColor => "math_prediction.color",
        }
    }

    fn title(self) -> &'static str {
        t!(self.title_key())
    }

    fn title_key(self) -> &'static str {
        match self {
            Self::Language => "language.title",
            Self::AutoUpdate => "settings.auto_update",
            Self::UpdateSource => "settings.update_source",
            Self::Proxy => "settings.proxy",
            Self::ThemeFamily => "common.theme",
            Self::Theme => "settings.theme_mode",
            Self::SourceMode => "settings.source_mode",
            Self::PreviewTrigger(trigger) => match trigger {
                PreviewEditTrigger::Caret => "settings.preview_on_caret",
                PreviewEditTrigger::VimI => "settings.preview_on_vim_i",
                PreviewEditTrigger::Enter => "settings.preview_on_enter",
                PreviewEditTrigger::DoubleClick => "settings.preview_on_double_click",
            },
            Self::PreviewMode(kind) => match kind {
                PreviewKind::Image => "settings.preview_mode_image",
                PreviewKind::Mermaid => "settings.preview_mode_mermaid",
                PreviewKind::Formula => "settings.preview_mode_formula",
                PreviewKind::Drawing => "settings.preview_mode_drawing",
            },
            Self::MarkdownContentWidthMode => "settings.markdown_content_width_mode",
            Self::ImageCopyMode => "settings.image_copy_mode",
            Self::ImageCustomPath => "settings.image_custom_path",
            Self::Uploader => "settings.image_uploader",
            Self::PicgoPath => "settings.picgo_path",
            Self::UploadCommand => "settings.image_upload_command",
            Self::AutoUpload => "settings.image_auto_upload",
            Self::MarkdownContentWidth => "settings.markdown_content_width",
            Self::SectionNumberDepth => "settings.section_number_depth",
            Self::StickyNoteMarkdown => "settings.sticky_note_markdown",
            Self::StickyNoteVimMode => "settings.sticky_note_vim_mode",
            Self::VimMode => "settings.vim_mode",
            Self::VimInsertExit => "settings.vim_insert_exit",
            Self::CodeIndentStyle => "settings.code_indent_style",
            Self::TabSize => "settings.tab_size",
            Self::CursorBlink => "settings.cursor_blink",
            Self::ToolbarShortcutHints => "settings.toolbar_hints",
            Self::CursorAnimation => "settings.cursor_animation",
            Self::CursorTrailStrength => "settings.cursor_trail",
            Self::BufferFont => "settings.buffer_font",
            Self::BufferSize => "settings.buffer_size",
            Self::CodeFont => "settings.code_font",
            Self::MermaidFont => "settings.mermaid_font",
            Self::SvgFont => "settings.svg_font",
            Self::PdfFont => "settings.pdf_font",
            Self::CodeSize => "settings.code_size",
            Self::LineHeight => "settings.line_height",
            Self::CodeLineHeight => "settings.code_line_height",
            Self::HeadingLineHeight => "settings.heading_line_height",
            Self::ListLineHeight => "settings.list_line_height",
            Self::QuoteLineHeight => "settings.quote_line_height",
            Self::TableLineHeight => "settings.table_line_height",
            Self::QuotePadding => "settings.quote_padding",
            Self::QuoteBorderWidth => "settings.quote_border",
            Self::CodePadding => "settings.code_padding",
            Self::CodeVerticalPadding => "settings.code_vertical_padding",
            Self::BlockMargin(margin) => margin.title_key(),
            Self::UiFont => "settings.ui_font",
            Self::UiSize => "settings.ui_size",
            Self::UiScale => "settings.ui_scale",
            Self::CardLayout => "onboarding.cards",
            Self::TableVerticalBorders => "settings.table_borders",
            Self::MathPrediction => "settings.math_prediction",
            Self::MathFont => "settings.math_font",
            Self::MathSize => "settings.math_size",
            Self::MathColor => "settings.math_color",
        }
    }

    fn description(self) -> &'static str {
        t!(self.description_key())
    }

    fn description_key(self) -> &'static str {
        match self {
            Self::Language => "language.description",
            Self::AutoUpdate => "settings.auto_update_description",
            Self::UpdateSource => "settings.update_source_description",
            Self::Proxy => "settings.proxy_description",
            Self::ThemeFamily => "settings.theme_description",
            Self::Theme => "settings.theme_mode_description",
            Self::SourceMode => "settings.source_description",
            Self::PreviewTrigger(_) => "settings.preview_trigger_description",
            Self::PreviewMode(_) => "settings.preview_mode_description",
            Self::MarkdownContentWidthMode => "settings.markdown_content_width_mode_description",
            Self::ImageCopyMode => "settings.image_copy_mode_description",
            Self::ImageCustomPath => "settings.image_custom_path_description",
            Self::Uploader => "settings.image_uploader_description",
            Self::PicgoPath => "settings.picgo_path_description",
            Self::UploadCommand => "settings.image_upload_command_description",
            Self::AutoUpload => "settings.image_auto_upload_description",
            Self::MarkdownContentWidth => "settings.markdown_content_width_description",
            Self::SectionNumberDepth => "settings.section_number_depth_description",
            Self::StickyNoteMarkdown => "settings.sticky_note_markdown_description",
            Self::StickyNoteVimMode => "settings.sticky_note_vim_mode_description",
            Self::VimMode => "settings.vim_description",
            Self::VimInsertExit => "settings.vim_insert_exit_description",
            Self::CodeIndentStyle => "settings.code_indent_description",
            Self::TabSize => "settings.tab_description",
            Self::CursorBlink => "settings.blink_description",
            Self::ToolbarShortcutHints => "settings.hints_description",
            Self::CursorAnimation => "settings.animation_description",
            Self::CursorTrailStrength => "settings.trail_description",
            Self::BufferFont => "settings.buffer_font_description",
            Self::BufferSize => "settings.buffer_size_description",
            Self::CodeFont => "settings.code_font_description",
            Self::MermaidFont => "settings.mermaid_font_description",
            Self::SvgFont => "settings.svg_font_description",
            Self::PdfFont => "settings.pdf_font_description",
            Self::CodeSize => "settings.code_size_description",
            Self::LineHeight => "settings.line_height_description",
            Self::CodeLineHeight => "settings.code_height_description",
            Self::HeadingLineHeight => "settings.heading_height_description",
            Self::ListLineHeight => "settings.list_height_description",
            Self::QuoteLineHeight => "settings.quote_height_description",
            Self::TableLineHeight => "settings.table_height_description",
            Self::QuotePadding => "settings.quote_padding_description",
            Self::QuoteBorderWidth => "settings.quote_border_description",
            Self::CodePadding => "settings.code_padding_description",
            Self::CodeVerticalPadding => "settings.code_vertical_padding_description",
            Self::BlockMargin(BlockMargin::Paragraph) => "settings.paragraph_margin_description",
            Self::BlockMargin(BlockMargin::QuoteParagraph) => {
                "settings.quote_paragraph_margin_description"
            }
            Self::BlockMargin(BlockMargin::Table) => "settings.table_margin_description",
            Self::BlockMargin(BlockMargin::Code) => "settings.code_margin_description",
            Self::BlockMargin(_) => "settings.block_margin_description",
            Self::UiFont => "settings.ui_font_description",
            Self::UiSize => "settings.ui_size_description",
            Self::UiScale => "settings.ui_scale_description",
            Self::CardLayout => "settings.cards_description",
            Self::TableVerticalBorders => "settings.table_borders_description",
            Self::MathPrediction => "settings.math_prediction_description",
            Self::MathFont => "settings.math_font_description",
            Self::MathSize => "settings.math_size_description",
            Self::MathColor => "settings.math_color_description",
        }
    }

    fn matches_theme_name(self, query: &str, cx: &App) -> bool {
        match self {
            Self::ThemeFamily => {
                theme::family_names(cx).any(|name| name.to_lowercase().contains(query))
            }
            // Keep full variant names such as "One Light" searchable.
            Self::Theme => query
                .strip_suffix(" light")
                .or_else(|| query.strip_suffix(" dark"))
                .is_some_and(|family| {
                    theme::family_names(cx).any(|name| name.to_lowercase() == family)
                }),
            _ => false,
        }
    }

    fn matches(self, page: Page, query: &str) -> bool {
        use settings::Locale::{English, SimplifiedChinese};

        if query.is_empty() {
            return true;
        }
        let aliases = match (page, self) {
            // Keep the former page names searchable alongside the current titles.
            (_, Self::Proxy) => "网络 network",
            (
                _,
                Self::BufferFont
                | Self::BufferSize
                | Self::CodeFont
                | Self::CodeSize
                | Self::MermaidFont
                | Self::SvgFont
                | Self::PdfFont,
            ) => "排版 typography 字体 font",
            (_, Self::Language) => "zh-cn",
            (Page::Appearance, _) => "深色 浅色",
            (Page::Images, _) => "图床 upload",
            (Page::ThemeStyle, _) => "override 字体 font",
            _ => "",
        };
        let text = format!(
            "{aliases} {} {} {} {} {} {} {} {} {}",
            English.text(page.title_key()),
            SimplifiedChinese.text(page.title_key()),
            self.key(),
            English.text(self.title_key()),
            English.text(self.description_key()),
            SimplifiedChinese.text(self.title_key()),
            SimplifiedChinese.text(self.description_key()),
            "system on off 跟随系统 开启 关闭 继承正文 inherit",
            self.options(&[])
                .iter()
                .map(|(id, label)| format!("{id} {label}"))
                .collect::<Vec<_>>()
                .join(" ")
        )
        .to_lowercase();
        query.split_whitespace().all(|word| text.contains(word))
    }

    fn options(self, names: &[String]) -> Vec<(String, String)> {
        match self {
            // The width is a range of integers, not a list of preset choices.
            Self::MarkdownContentWidth
            | Self::ImageCustomPath
            | Self::PicgoPath
            | Self::UploadCommand => return Vec::new(),
            Self::PreviewMode(_) => {
                return [
                    ("source_only", t!("settings.preview_source_only")),
                    ("source_above", t!("settings.preview_source_above")),
                ]
                .map(|(mode, label)| (format!("{}-{mode}", self.key()), label.into()))
                .into();
            }
            Self::CursorTrailStrength => {
                return (0..=100)
                    .map(|step| (format!("trail-{step}"), (step as f32 / 100.).to_string()))
                    .collect();
            }
            Self::QuotePadding
            | Self::CodePadding
            | Self::CodeVerticalPadding
            | Self::BlockMargin(_)
            | Self::QuoteBorderWidth => {
                let range = if self == Self::QuoteBorderWidth {
                    1..=8
                } else if matches!(self, Self::BlockMargin(_)) {
                    theme::BLOCK_MARGIN_RANGE
                } else {
                    0..=64
                };
                return range
                    .map(|size| (format!("{}-{size}", self.key()), size.to_string()))
                    .collect();
            }
            field if field.is_font() || field == Self::ThemeFamily => {
                let inherit = field.inherited_font_label().map(str::to_owned);
                return inherit
                    .iter()
                    .chain(names)
                    .enumerate()
                    .map(|(index, name)| (format!("{}-{index}", self.key()), name.clone()))
                    .collect();
            }
            Self::SectionNumberDepth => {
                return settings::SECTION_NUMBER_DEPTHS
                    .map(|depth| (format!("{}-{depth}", self.key()), depth.to_string()))
                    .collect();
            }
            Self::BufferSize | Self::CodeSize | Self::MathSize => {
                return settings::FONT_SIZES
                    .map(|size| (format!("{}-{size}", self.key()), size.to_string()))
                    .collect();
            }
            Self::HeadingLineHeight
            | Self::ListLineHeight
            | Self::QuoteLineHeight
            | Self::TableLineHeight => {
                return std::iter::once((
                    format!("{}-inherit", self.key()),
                    t!("settings.inherit").into(),
                ))
                .chain(
                    settings::LINE_HEIGHTS
                        .map(|size| (format!("{}-{size}", self.key()), size.to_string())),
                )
                .collect();
            }
            Self::LineHeight | Self::CodeLineHeight => {
                return settings::LINE_HEIGHTS
                    .map(|size| (format!("{}-{size}", self.key()), size.to_string()))
                    .collect();
            }
            Self::UiSize => {
                return settings::UI_FONT_SIZES
                    .map(|size| (format!("ui-size-{size}"), size.to_string()))
                    .collect();
            }
            Self::UiScale => {
                return settings::UI_SCALES
                    .into_iter()
                    .map(|scale| (format!("ui-scale-{scale}"), format!("{scale}%")))
                    .collect();
            }
            _ => {}
        }
        let options: &[(&str, &str)] = match self {
            Self::Language => &[
                ("language-system", t!("common.system")),
                ("language-zh", "简体中文"),
                ("language-en", "English"),
            ],
            Self::Theme => &[
                ("theme-dark", t!("common.dark")),
                ("theme-light", t!("common.light")),
                ("theme-system", t!("common.system")),
            ],
            Self::SourceMode => &[
                ("wysiwyg-off", t!("common.off")),
                ("wysiwyg-on", t!("common.on")),
            ],
            Self::PreviewTrigger(_) => &[
                ("preview-edit-off", t!("common.off")),
                ("preview-edit-on", t!("common.on")),
            ],
            Self::MarkdownContentWidthMode => &[
                ("markdown-follow-window", t!("settings.follow_window")),
                ("markdown-fixed-width", t!("settings.fixed_width")),
            ],
            Self::Uploader => &[
                ("upload-disabled", t!("common.off")),
                ("upload-picgo", "PicGo-Core"),
                ("upload-custom", t!("settings.image_upload_command")),
            ],
            Self::AutoUpload => &[
                ("upload-off", t!("common.off")),
                ("upload-on", t!("common.on")),
            ],
            Self::ImageCopyMode => &[
                ("image-current", t!("settings.image_current")),
                ("image-assets", "./assets"),
                ("image-document-assets", "./${filename}.assets"),
                ("image-custom", t!("settings.image_custom")),
            ],
            Self::StickyNoteMarkdown => &[
                ("sticky-note-markdown-off", t!("common.off")),
                ("sticky-note-markdown-on", t!("common.on")),
            ],
            Self::StickyNoteVimMode => &[
                ("sticky-note-vim-off", t!("common.off")),
                ("sticky-note-vim-on", t!("common.on")),
            ],
            Self::VimMode => &[("vim-off", t!("common.off")), ("vim-on", t!("common.on"))],
            Self::CardLayout => &[
                ("cards-off", t!("common.off")),
                ("cards-on", t!("common.on")),
            ],
            Self::TableVerticalBorders => &[
                ("table-vertical-off", t!("common.off")),
                ("table-vertical-on", t!("common.on")),
            ],
            Self::CodeIndentStyle => &[
                ("code-indent-space", t!("settings.indent_spaces")),
                ("code-indent-tab", t!("settings.indent_tabs")),
            ],
            Self::TabSize => &[
                ("tab-1", "1"),
                ("tab-2", "2"),
                ("tab-3", "3"),
                ("tab-4", "4"),
                ("tab-5", "5"),
                ("tab-6", "6"),
                ("tab-7", "7"),
                ("tab-8", "8"),
            ],
            Self::CursorBlink => &[
                ("blink-off", t!("common.off")),
                ("blink-on", t!("common.on")),
            ],
            Self::ToolbarShortcutHints => &[
                ("toolbar-hints-off", t!("common.off")),
                ("toolbar-hints-on", t!("common.on")),
            ],
            Self::CursorAnimation => &[
                ("animation-off", t!("common.off")),
                ("animation-on", t!("common.on")),
            ],
            Self::AutoUpdate => &[
                ("auto-update-off", t!("common.off")),
                ("auto-update-on", t!("common.on")),
            ],
            Self::UpdateSource => &[
                ("update-source-auto", t!("settings.update_source_auto")),
                ("update-source-github", "GitHub"),
                ("update-source-gitcode", "GitCode"),
            ],
            Self::MathPrediction => &[("math-off", t!("common.off")), ("math-on", t!("common.on"))],
            Self::MathColor => &[("math-color-auto", "auto")],
            Self::VimInsertExit => &[("vim-insert-exit", "j k")],
            Self::Proxy => &[("proxy-environment", t!("settings.proxy_environment"))],
            _ => unreachable!(),
        };
        options
            .iter()
            .map(|(id, label)| ((*id).into(), (*label).into()))
            .collect()
    }

    fn selected(
        self,
        value: &settings::Settings,
        names: &[String],
        style: theme::DocumentStyle,
    ) -> usize {
        let font_override = |family: &Option<String>| {
            family
                .as_ref()
                .and_then(|family| names.iter().position(|name| name == family))
                .map_or(0, |index| index + 1)
        };
        match self {
            Self::Language => match value.language {
                settings::Language::System => 0,
                settings::Language::SimplifiedChinese => 1,
                settings::Language::English => 2,
            },
            Self::QuotePadding => usize::from(style.quote_padding),
            Self::CodePadding => usize::from(style.code_padding),
            Self::CodeVerticalPadding => usize::from(style.code_vertical_padding),
            Self::BlockMargin(margin) => usize::from(margin.get(&style)),
            Self::QuoteBorderWidth => usize::from(style.quote_border_width - 1),
            Self::ThemeFamily => names
                .iter()
                .position(|name| name == &value.theme_family)
                .unwrap_or(0),
            Self::Theme => match value.theme {
                Appearance::Dark => 0,
                Appearance::Light => 1,
                Appearance::System => 2,
            },
            Self::SourceMode => usize::from(!value.source_mode),
            Self::PreviewTrigger(trigger) => {
                usize::from(value.preview_edit.triggers.enabled(trigger))
            }
            Self::PreviewMode(kind) => {
                usize::from(value.preview_edit.modes.get(kind) == PreviewEditMode::SourceAbove)
            }
            Self::MarkdownContentWidthMode => usize::from(value.markdown_content_width.is_some()),
            Self::ImageCopyMode => value.image_copy_mode as usize,
            Self::Uploader => value.image_uploader as usize,
            Self::AutoUpload => value.image_auto_upload as usize,
            Self::PicgoPath | Self::UploadCommand => 0,
            Self::ImageCustomPath => 0,
            Self::MarkdownContentWidth => usize::from(
                value
                    .markdown_content_width
                    .unwrap_or(settings::DEFAULT_MARKDOWN_CONTENT_WIDTH),
            ),
            Self::SectionNumberDepth => {
                usize::from(value.section_number_depth - settings::SECTION_NUMBER_DEPTHS.start())
            }
            Self::StickyNoteMarkdown => usize::from(value.sticky_note_markdown),
            Self::StickyNoteVimMode => usize::from(value.sticky_note_vim_mode),
            Self::CardLayout => usize::from(value.interface.card_layout),
            Self::TableVerticalBorders => usize::from(value.table_vertical_borders),
            Self::MathPrediction => usize::from(value.math_prediction.enabled),
            Self::MathFont => font_override(&value.math_prediction.font_family),
            Self::MathSize => {
                usize::from(value.math_prediction.font_size - *settings::FONT_SIZES.start())
            }
            Self::MathColor | Self::VimInsertExit | Self::Proxy => 0,
            Self::VimMode => usize::from(value.vim_mode),
            Self::CodeIndentStyle => {
                usize::from(value.code_indent_style == settings::CodeIndentStyle::Tab)
            }
            Self::TabSize => usize::from(value.tab_size - 1),
            Self::CursorBlink => usize::from(value.cursor_blink),
            Self::ToolbarShortcutHints => usize::from(value.toolbar_shortcut_hints),
            Self::CursorAnimation => usize::from(value.cursor_animation),
            Self::AutoUpdate => usize::from(value.auto_update),
            Self::UpdateSource => match value.update_source {
                UpdateSource::Auto => 0,
                UpdateSource::GitHub => 1,
                UpdateSource::GitCode => 2,
            },
            Self::CursorTrailStrength => (value.cursor_trail_strength * 100.).round() as usize,
            Self::UiFont => names
                .iter()
                .position(|name| name == &value.interface.ui_font_family)
                .unwrap_or(0),
            Self::UiSize => {
                usize::from(value.interface.ui_font_size - *settings::UI_FONT_SIZES.start())
            }
            Self::UiScale => settings::UI_SCALES
                .iter()
                .position(|scale| *scale == value.interface.ui_scale)
                .unwrap_or(1),
            Self::BufferFont => names
                .iter()
                .position(|name| name == &value.typography.buffer_font_family)
                .unwrap_or(0),
            Self::CodeFont => font_override(&value.typography.code_font_family),
            Self::MermaidFont => font_override(&value.typography.mermaid_font_family),
            Self::SvgFont => font_override(&value.typography.svg_font_family),
            Self::PdfFont => font_override(&value.typography.pdf_font_family),
            Self::BufferSize => {
                usize::from(value.typography.buffer_font_size - *settings::FONT_SIZES.start())
            }
            Self::CodeSize => {
                usize::from(value.typography.code_font_size - *settings::FONT_SIZES.start())
            }
            Self::LineHeight => usize::from(style.line_height - *settings::LINE_HEIGHTS.start()),
            Self::CodeLineHeight => {
                usize::from(style.code_line_height - *settings::LINE_HEIGHTS.start())
            }
            Self::HeadingLineHeight
            | Self::ListLineHeight
            | Self::QuoteLineHeight
            | Self::TableLineHeight => {
                let height = match self {
                    Self::HeadingLineHeight => style.heading_line_height,
                    Self::ListLineHeight => style.list_line_height,
                    Self::QuoteLineHeight => style.quote_line_height,
                    Self::TableLineHeight => style.table_line_height,
                    _ => unreachable!(),
                };
                height.map_or(0, |height| {
                    usize::from(height - *settings::LINE_HEIGHTS.start()) + 1
                })
            }
        }
    }

    fn is_modified(
        self,
        value: &settings::Settings,
        names: &[String],
        style: theme::DocumentStyle,
        base: theme::DocumentStyle,
    ) -> bool {
        let defaults = settings::defaults();
        // Text fields have no option index. Compare exact values for floats
        // and names too: rounding and missing picker entries lose information.
        match self {
            Self::Proxy => value.proxy != defaults.proxy,
            Self::VimInsertExit => value.vim_insert_exit != defaults.vim_insert_exit,
            Self::ImageCustomPath => value.image_custom_path != defaults.image_custom_path,
            Self::PicgoPath => value.picgo_path != defaults.picgo_path,
            Self::UploadCommand => value.image_upload_command != defaults.image_upload_command,
            Self::MathColor => value.math_prediction.color != defaults.math_prediction.color,
            Self::CursorTrailStrength => {
                value.cursor_trail_strength != defaults.cursor_trail_strength
            }
            Self::ThemeFamily => value.theme_family != defaults.theme_family,
            Self::UiFont => value.interface.ui_font_family != defaults.interface.ui_font_family,
            Self::BufferFont => {
                value.typography.buffer_font_family != defaults.typography.buffer_font_family
            }
            _ => self.selected(value, names, style) != self.selected(defaults, names, base),
        }
    }

    /// None restores the default. For theme fields this removes the override,
    /// rather than pinning the current theme's value in the settings file.
    fn write(
        self,
        choice: Option<usize>,
        value: &mut settings::Settings,
        names: &[String],
        theme_name: &str,
    ) {
        let defaults = settings::defaults();
        let index = choice.unwrap_or_else(|| self.selected(defaults, names, Default::default()));
        let name = |default: &String| choice.map_or(default, |i| &names[i]).clone();
        let font_override = || index.checked_sub(1).map(|index| names[index].clone());
        let spacing = choice.map(|i| i as u8);
        match self {
            Self::Language => {
                value.language = [
                    settings::Language::System,
                    settings::Language::SimplifiedChinese,
                    settings::Language::English,
                ][index]
            }
            Self::QuotePadding => value.theme_style_override(theme_name).quote_padding = spacing,
            Self::CodePadding => value.theme_style_override(theme_name).code_padding = spacing,
            Self::CodeVerticalPadding => {
                value.theme_style_override(theme_name).code_vertical_padding = spacing
            }
            Self::BlockMargin(margin) => {
                margin.set_override(value.theme_style_override(theme_name), spacing)
            }
            Self::QuoteBorderWidth => {
                value.theme_style_override(theme_name).quote_border_width = spacing.map(|n| n + 1)
            }
            Self::ThemeFamily => value.theme_family = name(&defaults.theme_family),
            Self::Theme => {
                value.theme = [Appearance::Dark, Appearance::Light, Appearance::System][index]
            }
            // The UI asks for rich mode; preserve the inverse persisted key.
            Self::SourceMode => value.source_mode = index == 0,
            Self::PreviewTrigger(trigger) => value.preview_edit.triggers.set(trigger, index == 1),
            Self::PreviewMode(kind) => value.preview_edit.modes.set(
                kind,
                [PreviewEditMode::SourceOnly, PreviewEditMode::SourceAbove][index],
            ),
            Self::Uploader => {
                use settings::ImageUploader::*;
                value.image_uploader = [Disabled, Picgo, Custom][index];
                value.image_auto_upload = false;
            }
            Self::AutoUpload => value.image_auto_upload = index == 1,
            Self::UploadCommand => {
                value
                    .image_upload_command
                    .clone_from(&defaults.image_upload_command);
                value.image_auto_upload = false;
            }
            Self::PicgoPath => {
                value.picgo_path.clone_from(&defaults.picgo_path);
                value.image_auto_upload = false;
            }
            Self::ImageCopyMode => {
                use settings::ImageCopyMode::*;
                value.image_copy_mode = [Current, Assets, DocumentAssets, Custom][index];
            }
            Self::ImageCustomPath => value
                .image_custom_path
                .clone_from(&defaults.image_custom_path),
            Self::MarkdownContentWidthMode => {
                if index == 0 {
                    value.markdown_content_width = None;
                } else {
                    value
                        .markdown_content_width
                        .get_or_insert(settings::DEFAULT_MARKDOWN_CONTENT_WIDTH);
                }
            }
            Self::MarkdownContentWidth => value.markdown_content_width = Some(index as u16),
            Self::SectionNumberDepth => {
                value.section_number_depth = index as u8 + settings::SECTION_NUMBER_DEPTHS.start()
            }
            Self::StickyNoteMarkdown => value.sticky_note_markdown = index == 1,
            Self::StickyNoteVimMode => value.sticky_note_vim_mode = index == 1,
            Self::CardLayout => value.interface.card_layout = index == 1,
            Self::TableVerticalBorders => value.table_vertical_borders = index == 1,
            Self::MathPrediction => value.math_prediction.enabled = index == 1,
            Self::MathFont => value.math_prediction.font_family = font_override(),
            Self::MathSize => {
                value.math_prediction.font_size = index as u8 + *settings::FONT_SIZES.start()
            }
            Self::MathColor => value
                .math_prediction
                .color
                .clone_from(&defaults.math_prediction.color),
            Self::VimMode => value.vim_mode = index == 1,
            Self::VimInsertExit => value.vim_insert_exit.clone_from(&defaults.vim_insert_exit),
            Self::CodeIndentStyle => {
                value.code_indent_style = [
                    settings::CodeIndentStyle::Space,
                    settings::CodeIndentStyle::Tab,
                ][index]
            }
            Self::TabSize => value.tab_size = (index + 1) as u8,
            Self::CursorBlink => value.cursor_blink = index == 1,
            Self::ToolbarShortcutHints => value.toolbar_shortcut_hints = index == 1,
            Self::CursorAnimation => value.cursor_animation = index == 1,
            Self::AutoUpdate => value.auto_update = index == 1,
            Self::UpdateSource => {
                value.update_source = [
                    UpdateSource::Auto,
                    UpdateSource::GitHub,
                    UpdateSource::GitCode,
                ][index]
            }
            Self::Proxy => value.proxy.clone_from(&defaults.proxy),
            Self::CursorTrailStrength => value.cursor_trail_strength = index as f32 / 100.,
            Self::UiFont => {
                value.interface.ui_font_family = name(&defaults.interface.ui_font_family)
            }
            Self::UiSize => {
                value.interface.ui_font_size = index as u8 + *settings::UI_FONT_SIZES.start()
            }
            Self::UiScale => value.interface.ui_scale = settings::UI_SCALES[index],
            Self::BufferFont => {
                value.typography.buffer_font_family = name(&defaults.typography.buffer_font_family)
            }
            Self::CodeFont => value.typography.code_font_family = font_override(),
            Self::MermaidFont => value.typography.mermaid_font_family = font_override(),
            Self::SvgFont => value.typography.svg_font_family = font_override(),
            Self::PdfFont => value.typography.pdf_font_family = font_override(),
            Self::BufferSize => {
                value.typography.buffer_font_size = index as u8 + *settings::FONT_SIZES.start()
            }
            Self::CodeSize => {
                value.typography.code_font_size = index as u8 + *settings::FONT_SIZES.start()
            }
            Self::LineHeight => {
                value.theme_style_override(theme_name).line_height =
                    spacing.map(|n| n + *settings::LINE_HEIGHTS.start())
            }
            Self::CodeLineHeight => {
                value.theme_style_override(theme_name).code_line_height =
                    spacing.map(|n| n + *settings::LINE_HEIGHTS.start())
            }
            Self::HeadingLineHeight
            | Self::ListLineHeight
            | Self::QuoteLineHeight
            | Self::TableLineHeight => {
                let height = spacing
                    .and_then(|n| n.checked_sub(1))
                    .map(|n| n + *settings::LINE_HEIGHTS.start());
                let style = value.theme_style_override(theme_name);
                match self {
                    Self::HeadingLineHeight => style.heading_line_height = height,
                    Self::ListLineHeight => style.list_line_height = height,
                    Self::QuoteLineHeight => style.quote_line_height = height,
                    Self::TableLineHeight => style.table_line_height = height,
                    _ => unreachable!(),
                }
            }
        }
    }
}

fn configured_fonts(value: &settings::Settings) -> impl Iterator<Item = &String> {
    let typography = &value.typography;
    [
        Some(&typography.buffer_font_family),
        Some(&value.interface.ui_font_family),
        typography.code_font_family.as_ref(),
        typography.mermaid_font_family.as_ref(),
        typography.svg_font_family.as_ref(),
        typography.pdf_font_family.as_ref(),
        value.math_prediction.font_family.as_ref(),
    ]
    .into_iter()
    .flatten()
}

pub struct SettingsWindow {
    font_names: Vec<String>,
    theme_families: Vec<String>,
    option_scroll: ScrollHandle,
    original: Option<AnyWindowHandle>,
    focus: FocusHandle,
    search: Entity<TextInput>,
    last_query: String,
    page: Page,
    scroll: ScrollHandle,
    sidebar_scroll: ScrollHandle,
    drag_pending: bool,
    options_open: Option<Field>,
    font_search: Entity<TextInput>,
    menu_cursor: usize,
    menu_focus: FocusHandle,
    last_font_query: String,
    number_input: Entity<TextInput>,
    number_open: Option<Field>,
    shortcut_recorder: shortcuts_page::Recorder,
    _font_subscription: Subscription,
    _search_subscription: Subscription,
}

impl SettingsWindow {
    fn new(original: Option<AnyWindowHandle>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| TextInput::standalone("", cx).localized("settings.search"));
        let font_search =
            cx.new(|cx| TextInput::standalone("", cx).localized("settings.search_fonts"));
        let number_input = cx.new(|cx| {
            TextInput::standalone("", cx)
                .localized("settings.enter_value")
                .centered(13.)
        });
        let font_subscription = cx.observe(&font_search, |this, _, cx| {
            let query = this.font_search.read(cx).text.to_string();
            if query == this.last_font_query {
                return;
            }
            this.last_font_query = query;
            this.menu_cursor = 0;
            this.option_scroll.set_offset(point(px(0.), px(0.)));
            cx.notify();
        });
        let subscription = cx.observe(&search, |this, _, cx| {
            let query = this.query(cx);
            if query == this.last_query {
                return;
            }
            this.last_query = query.clone();
            this.options_open = None;
            this.number_open = None;
            this.shortcut_recorder.draft = None;
            if !this.page.matches(&query, cx)
                && let Some(page) = Page::ALL.into_iter().find(|page| page.matches(&query, cx))
            {
                this.page = page;
            }
            this.seed_shortcuts_search(&query, cx);
            this.scroll.set_offset(point(px(0.), px(0.)));
            cx.notify();
        });
        let focus = cx.focus_handle();
        let mut font_names = cx.text_system().all_font_names();
        font_names.extend(configured_fonts(settings::get(cx)).cloned());
        font_names.sort_unstable();
        font_names.dedup();
        window.focus(&search.read(cx).focus.clone(), cx);
        let shortcut_recorder = shortcuts_page::Recorder::new(cx);
        Self {
            font_names,
            theme_families: theme::family_names(cx).map(str::to_owned).collect(),
            option_scroll: ScrollHandle::new(),
            original,
            focus,
            search,
            last_query: String::new(),
            page: Page::ALL[0],
            scroll: ScrollHandle::new(),
            sidebar_scroll: ScrollHandle::new(),
            drag_pending: false,
            options_open: None,
            font_search,
            menu_cursor: 0,
            menu_focus: cx.focus_handle(),
            last_font_query: String::new(),
            number_input,
            number_open: None,
            shortcut_recorder,
            _font_subscription: font_subscription,
            _search_subscription: subscription,
        }
    }

    fn query(&self, cx: &App) -> String {
        self.search.read(cx).text.to_string().trim().to_lowercase()
    }

    fn seed_shortcuts_search(&mut self, query: &str, cx: &mut Context<Self>) {
        if self.page == Page::Shortcuts
            && !shortcuts_page::title_matches(query)
            && self.page.matches(query, cx)
        {
            self.shortcut_recorder.search.update(cx, |input, cx| {
                input.set(query, cx);
            });
        }
    }

    fn reset_interface(&mut self, _: &ResetInterface, window: &mut Window, cx: &mut Context<Self>) {
        self.options_open = None;
        self.number_open = None;
        self.shortcut_recorder.draft = None;
        self.scroll.set_offset(point(px(0.), px(0.)));
        self.sidebar_scroll.set_offset(point(px(0.), px(0.)));
        settings::update(cx, |value| value.interface = Default::default());
        window.focus(&self.search.read(cx).focus.clone(), cx);
        cx.notify();
    }

    fn close(&mut self, _: &CloseSettings, window: &mut Window, cx: &mut Context<Self>) {
        let original = self.original;
        window.remove_window();
        cx.defer(move |cx| {
            if let Some(original) = original {
                original
                    .update(cx, |_, window, _| window.activate_window())
                    .ok();
            }
        });
    }

    fn title_bar(&self, window: &Window, cx: &Context<Self>) -> impl IntoElement {
        use window_icon::WindowIcon;
        let theme = theme::theme(cx);
        div()
            .id("settings-title-bar")
            .debug_selector(|| "settings-title-bar".into())
            .h(if cfg!(target_os = "macos") {
                window_frame::mac_title_height(window)
            } else {
                ui::scaled(34., cx)
            })
            .flex_none()
            .flex()
            .items_center()
            .bg(rgb(theme.title_bar))
            .border_b_1()
            .border_color(rgb(theme.border))
            .when(cfg!(target_os = "windows"), |bar| {
                bar.window_control_area(WindowControlArea::Drag)
            })
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, _| this.drag_pending = true),
            )
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, _| this.drag_pending = false),
            )
            .on_mouse_down_out(cx.listener(|this, _, _, _| this.drag_pending = false))
            .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, window, cx| {
                if this.drag_pending && event.dragging() && !cfg!(target_os = "windows") {
                    this.drag_pending = false;
                    platform_window::start_move(window, cx);
                }
            }))
            .on_click(|event, window, _| {
                if event.click_count() == 2 {
                    window_frame::double_click(window);
                }
            })
            .child(
                div()
                    .flex_1()
                    .map(|title| {
                        if cfg!(target_os = "macos") {
                            title
                                .px(window_frame::mac_title_padding(window))
                                .text_center()
                                .truncate()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(if window.is_window_active() {
                                    theme.text
                                } else {
                                    theme.muted
                                }))
                        } else {
                            title.pl(ui::scaled(14., cx))
                        }
                    })
                    .child(t!("settings.title")),
            )
            .when(
                !cfg!(target_os = "macos") && !window.is_fullscreen(),
                |bar| {
                    bar.child(
                        div()
                            .flex()
                            .gap_3()
                            .px_3()
                            .child(
                                window_icon::window_button(
                                    "settings-minimize",
                                    WindowIcon::Minimize,
                                    WindowControlArea::Min,
                                    theme,
                                )
                                .on_click(|_, window, cx| {
                                    cx.stop_propagation();
                                    window.minimize_window();
                                }),
                            )
                            .child(
                                window_icon::window_button(
                                    "settings-maximize",
                                    if window.is_maximized() {
                                        WindowIcon::Restore
                                    } else {
                                        WindowIcon::Maximize
                                    },
                                    WindowControlArea::Max,
                                    theme,
                                )
                                .on_click(|_, window, cx| {
                                    cx.stop_propagation();
                                    window.zoom_window();
                                    cx.refresh_windows();
                                }),
                            )
                            .child(
                                window_icon::window_button(
                                    "settings-close",
                                    WindowIcon::Close,
                                    WindowControlArea::Close,
                                    theme,
                                )
                                .on_click(cx.listener(
                                    |this, _, window, cx| {
                                        cx.stop_propagation();
                                        this.close(&CloseSettings, window, cx);
                                    },
                                )),
                            ),
                    )
                },
            )
    }

    fn nav(&self, cx: &Context<Self>) -> impl IntoElement {
        let theme = theme::theme(cx);
        let query = self.query(cx);
        div()
            .id("settings-sidebar")
            .debug_selector(|| "settings-sidebar".into())
            .w(ui::u(SIDEBAR_WIDTH))
            .max_w(relative(0.32))
            .h_full()
            .flex_none()
            .p(ui::u(10.))
            .overflow_y_scroll()
            .track_scroll(&self.sidebar_scroll)
            .flex()
            .flex_col()
            .bg(rgb(theme.panel))
            .border_r_1()
            .border_color(rgb(theme.border))
            .child(
                div()
                    .id("settings-search")
                    .h(ui::u(30.))
                    .flex_none()
                    .px_2()
                    .mb_3()
                    .flex()
                    .items_center()
                    .rounded_sm()
                    .border_1()
                    .border_color(rgb(theme.border))
                    .bg(rgb(theme.background))
                    .child(self.search.clone()),
            )
            .children(
                Page::ALL
                    .into_iter()
                    .filter(|page| page.matches(&query, cx))
                    .map(|page| {
                        div()
                            .id(page.id())
                            .debug_selector(move || format!("settings-nav-{}", page.id()))
                            .tab_index(0)
                            .flex_none()
                            .px_2()
                            .py_2()
                            .mb_1()
                            .rounded_sm()
                            .cursor_pointer()
                            .bg(rgb(if self.page == page {
                                theme.outline_selected
                            } else {
                                theme.panel
                            }))
                            .hover(move |style| style.bg(rgb(theme.hover)))
                            .child(page.title())
                            .on_click(cx.listener(move |this, _, _, cx| {
                                let changed_page = this.page != page;
                                this.page = page;
                                if changed_page {
                                    this.seed_shortcuts_search(&this.query(cx), cx);
                                }
                                this.options_open = None;
                                this.number_open = None;
                                this.shortcut_recorder.draft = None;
                                this.scroll.set_offset(point(px(0.), px(0.)));
                                cx.notify();
                            }))
                    }),
            )
            .child(div().flex_1())
            .child(
                div()
                    .text_size(ui::u(11.))
                    .text_color(rgb(theme.muted))
                    .child(
                        settings::shortcuts::hint("shortcuts.search_settings", cx)
                            .map(|keys| t!("shortcuts.search_hint", keys = keys))
                            .unwrap_or_else(|| t!("settings.search").to_owned()),
                    ),
            )
    }

    fn page(&self, window: &Window, cx: &Context<Self>) -> impl IntoElement {
        let theme = theme::theme(cx);
        let base = theme::base_document_style(cx);
        let short = window.viewport_size().height < ui::scaled(450., cx);
        let padding = ui::scaled(32., cx).min(window.viewport_size().width * 0.05);
        let query = self.query(cx);
        let matches = self.page.matches(&query, cx);
        div()
            .id("settings-content")
            .debug_selector(|| "settings-content".into())
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .flex_col()
            .pt(ui::scaled(24., cx).min(window.viewport_size().height * 0.04))
            .gap(ui::scaled(16., cx).min(window.viewport_size().height * 0.025))
            .when_some(settings::error(cx).map(str::to_owned), |page, error| {
                page.child(
                    div()
                        .mx_8()
                        .text_color(rgb(theme.caution))
                        .child(t!("settings.error", error = error)),
                )
            })
            .child(
                div()
                    .id("settings-page-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .px(padding)
                    .pb(ui::scaled(24., cx).min(window.viewport_size().height * 0.05))
                    .when(!matches, |page| page.child(t!("settings.no_matches")))
                    .when(matches, |page| {
                        page.child(
                            div()
                                .text_size(ui::u(22.))
                                .mb_6()
                                .when(short, |title| title.hidden())
                                .child(self.page.title()),
                        )
                        .when(self.page == Page::ThemeStyle, |page| {
                            page.child(
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .items_center()
                                    .gap_2()
                                    .child(
                                        div()
                                            .px_2()
                                            .py_1()
                                            .rounded_sm()
                                            .bg(rgb(theme.outline_selected))
                                            .child(t!(
                                                "settings.override",
                                                theme = theme::active_name(cx)
                                            )),
                                    )
                                    .child(
                                        button(
                                            "reset-theme-layout",
                                            t!("settings.reset_theme"),
                                            false,
                                            theme,
                                        )
                                        .on_click(
                                            cx.listener(move |_, _, _, cx| {
                                                let name = theme::active_name(cx);
                                                settings::update(cx, |value| {
                                                    if let Some(overrides) =
                                                        value.theme_overrides.get_mut(&name)
                                                    {
                                                        overrides.markdown = Default::default();
                                                    }
                                                });
                                            }),
                                        ),
                                    ),
                            )
                        })
                        .when(self.page == Page::Shortcuts, |page| {
                            page.child(self.shortcuts_page(cx))
                        })
                        .children(self.page.matching_fields(&query, cx).map(|field| {
                            let controls = self.row_controls(field, base, window, cx);
                            setting_row(field, controls, theme)
                        }))
                        .when(
                            self.page == Page::Images
                                && settings::get(cx).image_uploader
                                    != settings::ImageUploader::Disabled,
                            |page| {
                                page.child(
                                    button("test-uploader", t!("hosting.test"), false, theme)
                                        .on_click(cx.listener(|_, _, window, cx| {
                                            test_image_uploader(window, cx)
                                        })),
                                )
                            },
                        )
                    }),
            )
    }

    fn choice_names(&self, field: Field) -> &[String] {
        if field == Field::ThemeFamily {
            &self.theme_families
        } else {
            &self.font_names
        }
    }

    fn save_choice(&mut self, field: Field, index: usize, cx: &mut Context<Self>) {
        let theme_name = theme::active_name(cx);
        settings::update(cx, |value| {
            field.write(Some(index), value, self.choice_names(field), &theme_name)
        });
        cx.notify();
    }

    fn row_controls(
        &self,
        field: Field,
        base: theme::DocumentStyle,
        window: &Window,
        cx: &Context<Self>,
    ) -> Div {
        let theme = theme::theme(cx);
        let modified = field.is_modified(
            settings::get(cx),
            self.choice_names(field),
            theme.markdown,
            base,
        );
        let reset = modified.then(|| {
            ui::compact_icon_button(
                format!("settings-reset-{}", field.key()),
                ui::Icon::Undo,
                t!("settings.reset_field"),
                false,
                &theme,
            )
            .tab_index(0)
            .focus_visible(move |s| s.bg(rgb(theme.hover)))
            .on_click(cx.listener(move |this, _, window, cx| {
                this.reset_field(field, window, cx);
            }))
            .on_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
                if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                    this.reset_field(field, window, cx);
                    cx.stop_propagation();
                }
            }))
        });
        div()
            .max_w(relative(0.5))
            .flex_none()
            .flex()
            .items_center()
            .gap_1()
            // Reserve the slot so toggling a switch never reflows its description.
            .child(div().flex_none().w(ui::u(22.)).children(reset))
            .child(self.choice(field, window, cx))
            // Reset discards a draft without first saving it on mouse-down.
            .when(self.number_open == Some(field), |controls| {
                controls.on_mouse_down_out(cx.listener(|this, _, window, cx| {
                    this.commit_number(window, cx);
                }))
            })
    }

    fn reset_field(&mut self, field: Field, window: &mut Window, cx: &mut Context<Self>) {
        let theme_name = theme::active_name(cx);
        settings::update(cx, |value| {
            field.write(None, value, self.choice_names(field), &theme_name)
        });
        self.dismiss_control(&DismissSettingsControl, window, cx);
    }

    fn dismiss_control(
        &mut self,
        _: &DismissSettingsControl,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.options_open = None;
        self.number_open = None;
        window.focus(&self.search.read(cx).focus.clone(), cx);
        cx.notify();
    }

    fn option_menu_command(
        &mut self,
        command: &ui::menu::Command,
        matches: &[usize],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use ui::menu::Command::*;
        let Some(field) = self.options_open else {
            return;
        };
        match *command {
            Select(selection) => {
                if let Some(index) = selection.index(Some(self.menu_cursor), matches.len()) {
                    self.menu_cursor = index;
                    self.option_scroll.scroll_to_item(index);
                    cx.notify();
                }
            }
            Confirm => {
                if let Some(&index) = matches.get(self.menu_cursor) {
                    self.save_choice(field, index, cx);
                    self.dismiss_control(&DismissSettingsControl, window, cx);
                }
            }
            Cancel => self.dismiss_control(&DismissSettingsControl, window, cx),
        }
    }

    fn commit_number(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(field) = self.number_open else {
            return;
        };
        let text = self.number_input.read(cx).text.to_string();
        let valid = if field == Field::Proxy {
            if let Ok(proxy) = settings::ProxySetting::try_from(text) {
                settings::update(cx, |value| value.proxy = proxy);
                settings::error(cx).is_none()
            } else {
                false
            }
        } else if matches!(field, Field::UploadCommand | Field::PicgoPath) {
            let command = text.trim();
            if command.contains(char::is_control)
                || (field == Field::PicgoPath && command.is_empty())
            {
                false
            } else {
                settings::update(cx, |value| {
                    let target = if field == Field::PicgoPath {
                        &mut value.picgo_path
                    } else {
                        &mut value.image_upload_command
                    };
                    if target != command {
                        *target = command.into();
                        value.image_auto_upload = false;
                    }
                });
                settings::error(cx).is_none()
            }
        } else if field == Field::ImageCustomPath {
            let path = text.trim();
            if path.is_empty() || path.contains(char::is_control) {
                false
            } else {
                settings::update(cx, |value| value.image_custom_path = path.into());
                settings::error(cx).is_none()
            }
        } else if field == Field::VimInsertExit {
            if settings::validate_vim_insert_exit(text.trim()).is_ok() {
                settings::update(cx, |value| value.vim_insert_exit = text.trim().into());
                settings::error(cx).is_none()
            } else {
                false
            }
        } else if field == Field::MathColor {
            let mut preferences = settings::get(cx).math_prediction.clone();
            let text = text.trim();
            preferences.color = if text.is_empty() || text == "auto" {
                None
            } else {
                Some(text.into())
            };
            if preferences.color.is_none() || preferences.color_rgb().is_some() {
                settings::update(cx, |value| value.math_prediction.color = preferences.color);
                true
            } else {
                false
            }
        } else if field == Field::CursorTrailStrength {
            if let Some(strength) = text
                .trim()
                .parse::<f32>()
                .ok()
                .filter(|value| (0.0..=1.0).contains(value))
            {
                settings::update(cx, |value| value.cursor_trail_strength = strength);
                true
            } else {
                false
            }
        } else if let Some(index) = field.number_index(&text) {
            self.save_choice(field, index, cx);
            true
        } else {
            false
        };
        if valid {
            self.number_open = None;
            window.focus(&self.search.read(cx).focus.clone(), cx);
        } else {
            self.number_input.update(cx, |input, cx| {
                input.error = true;
                cx.notify();
            });
        }
        cx.notify();
    }

    fn choice(&self, field: Field, window: &Window, cx: &Context<Self>) -> AnyElement {
        let theme = theme::theme(cx);
        let colors = ControlColors::new(theme);
        let value = settings::get(cx);
        let names = self.choice_names(field);
        let options = field.options(names);
        let selected = field.selected(value, names, theme.markdown);
        let number_label = if field == Field::VimInsertExit {
            value.vim_insert_exit.clone()
        } else if field == Field::ImageCustomPath {
            value.image_custom_path.clone()
        } else if field == Field::PicgoPath {
            value.picgo_path.clone()
        } else if field == Field::UploadCommand {
            value.image_upload_command.clone()
        } else if field == Field::Proxy {
            value.proxy.url().unwrap_or_default().to_owned()
        } else if field == Field::MathColor {
            value
                .math_prediction
                .color
                .clone()
                .unwrap_or_else(|| "auto".into())
        } else if field == Field::CursorTrailStrength {
            value.cursor_trail_strength.to_string()
        } else if field == Field::MarkdownContentWidth {
            selected.to_string()
        } else {
            options[selected].1.clone()
        };
        if field.is_switch() {
            let (background, border, hover) = switch_colors(theme, selected == 1);
            return div()
                .id(field.key())
                .debug_selector(move || format!("settings-choice-{}", field.key()))
                .tab_index(0)
                .ml_auto()
                .group("settings-switch")
                .p(px(1.))
                .border_2()
                .border_color(transparent_black())
                .rounded_full()
                .focus_visible(move |style| style.border_color(rgb(theme.accent)))
                .cursor_pointer()
                .child(
                    div()
                        .w(ui::u(32.))
                        .h(ui::u(20.))
                        .px(ui::u(2.))
                        .flex()
                        .items_center()
                        .when(selected == 1, |track| track.justify_end())
                        .rounded_full()
                        .border_1()
                        .border_color(border)
                        .bg(background)
                        .group_hover("settings-switch", move |style| style.bg(hover))
                        .child(
                            div()
                                .size(ui::u(12.))
                                .rounded_full()
                                .bg(rgb(theme.text))
                                .opacity(if selected == 1 { 1. } else { 0.5 }),
                        ),
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.options_open = None;
                    this.save_choice(field, 1 - selected, cx);
                }))
                .on_key_down(cx.listener(move |this, event: &KeyDownEvent, _, cx| {
                    if matches!(event.keystroke.key.as_str(), "space" | "enter") {
                        this.save_choice(field, 1 - selected, cx);
                        cx.stop_propagation();
                    }
                }))
                .into_any_element();
        }
        if field.is_number() || field.is_text() {
            let control = div()
                .id(field.key())
                .debug_selector(move || format!("settings-number-{}", field.key()))
                .w(ui::u(
                    if matches!(
                        field,
                        Field::Proxy
                            | Field::ImageCustomPath
                            | Field::PicgoPath
                            | Field::UploadCommand
                    ) {
                        210.
                    } else if matches!(
                        field,
                        Field::HeadingLineHeight
                            | Field::ListLineHeight
                            | Field::QuoteLineHeight
                            | Field::TableLineHeight
                            | Field::VimInsertExit
                    ) {
                        144.
                    } else {
                        114.
                    },
                ))
                .h(ui::u(28.))
                .flex()
                .items_center()
                .rounded_sm()
                .border_1()
                .border_color(rgb(colors.border))
                .bg(rgb(colors.surface))
                .overflow_hidden()
                .child(
                    stepper_segment(
                        "decrement",
                        ui::Icon::Dash.element(rgb(theme.text).into()),
                        theme,
                    )
                    .w(ui::u(26.))
                    .flex_none()
                    .when(field.is_text(), |control| control.hidden())
                    .border_r_1()
                    .border_color(rgb(colors.border))
                    .debug_selector(move || format!("decrement-{}", field.key()))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.number_open = None;
                        this.save_choice(field, field.step_number(selected, false), cx);
                    })),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .h_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .when(self.number_open == Some(field), |control| {
                            control.child(
                                div()
                                    .id("settings-number-editor")
                                    .debug_selector(move || {
                                        format!("settings-number-editor-{}", field.key())
                                    })
                                    .w_full()
                                    .min_w_0()
                                    .px(ui::u(4.))
                                    .flex()
                                    .items_center()
                                    .key_context("SettingsControl")
                                    .on_action(cx.listener(Self::dismiss_control))
                                    .on_key_down(cx.listener(
                                        |this, event: &KeyDownEvent, window, cx| {
                                            match event.keystroke.key.as_str() {
                                                "enter" => this.commit_number(window, cx),
                                                "escape" => {
                                                    this.number_open = None;
                                                    window.focus(
                                                        &this.search.read(cx).focus.clone(),
                                                        cx,
                                                    );
                                                    cx.notify();
                                                }
                                                _ => return,
                                            }
                                            cx.stop_propagation();
                                        },
                                    ))
                                    .child(self.number_input.clone()),
                            )
                        })
                        .when(self.number_open != Some(field), |control| {
                            let label = if field == Field::Proxy {
                                if number_label.is_empty() {
                                    t!("settings.proxy_environment").to_owned()
                                } else {
                                    value.proxy.to_string()
                                }
                            } else {
                                number_label.clone()
                            };
                            control.child(
                                stepper_segment("number-value", label, theme)
                                    .w_full()
                                    .when(
                                        matches!(
                                            field,
                                            Field::ImageCustomPath
                                                | Field::PicgoPath
                                                | Field::UploadCommand
                                        ),
                                        |control| control.truncate(),
                                    )
                                    .debug_selector(move || {
                                        format!("settings-choice-{}", field.key())
                                    })
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.options_open = None;
                                        this.number_open = Some(field);
                                        let label = number_label.clone();
                                        this.number_input.update(cx, |input, cx| {
                                            input.error = false;
                                            input.set(&label, cx);
                                        });
                                        window.focus(&this.number_input.read(cx).focus.clone(), cx);
                                        cx.notify();
                                    })),
                            )
                        }),
                )
                .child(
                    stepper_segment(
                        "increment",
                        ui::Icon::Plus.element(rgb(theme.text).into()),
                        theme,
                    )
                    .w(ui::u(26.))
                    .flex_none()
                    .border_l_1()
                    .when(field.is_text(), |control| control.hidden())
                    .border_color(rgb(colors.border))
                    .debug_selector(move || format!("increment-{}", field.key()))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.number_open = None;
                        this.save_choice(field, field.step_number(selected, true), cx);
                    })),
                );
            return control.into_any_element();
        }
        let font_query = self
            .font_search
            .read(cx)
            .text
            .to_string()
            .trim()
            .to_lowercase();
        let filtered: Vec<_> = options
            .iter()
            .enumerate()
            .filter(|(_, (_, label))| {
                !field.is_font() || label.to_lowercase().contains(&font_query)
            })
            .collect();
        let matching_indices: Vec<_> = filtered.iter().map(|(index, _)| *index).collect();
        div()
            .id(field.key())
            .max_w(ui::u(220.))
            .relative()
            .child(
                button("settings-choice", options[selected].1.clone(), false, theme)
                    .debug_selector(move || format!("settings-choice-{}", field.key()))
                    .when(self.options_open == Some(field), |trigger| {
                        trigger.text_color(rgb(theme.accent)).bg(rgb(colors.hover))
                    })
                    .child(
                        div()
                            .ml_2()
                            .flex_none()
                            .child(ui::Icon::ChevronsUpDown.element(rgb(theme.muted).into())),
                    )
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.options_open = (this.options_open != Some(field)).then_some(field);
                        this.number_open = None;
                        this.menu_cursor = selected;
                        if field.is_font() && this.options_open.is_some() {
                            this.font_search.update(cx, |input, cx| input.set("", cx));
                            window.focus(&this.font_search.read(cx).focus.clone(), cx);
                        } else if this.options_open.is_some() {
                            window.focus(&this.menu_focus, cx);
                        } else {
                            window.focus(&this.search.read(cx).focus.clone(), cx);
                        }
                        this.option_scroll.set_offset(point(px(0.), px(0.)));
                        this.option_scroll.scroll_to_item(selected);
                        cx.notify();
                        // Present the newly mounted deferred menu after layout,
                        // even when the input caret has stopped blinking.
                        cx.on_next_frame(window, |_, window, _| window.refresh());
                    })),
            )
            .when(self.options_open == Some(field), |control| {
                control.child(
                    deferred(
                        anchored()
                            .position_mode(AnchoredPositionMode::Local)
                            // The anchored element follows the trigger in flow.
                            .position(point(px(0.), ui::scaled(4., cx)))
                            .anchor(Anchor::TopLeft)
                            .snap_to_window_with_margin(px(8.))
                            .child(
                                div()
                                    .id("settings-options")
                                    .track_focus(&self.menu_focus)
                                    .key_context(ui::menu::CONTEXT)
                                    .w(ui::u(
                                        if field.is_font() {
                                            320.
                                        } else {
                                            180.
                                        },
                                    ))
                                    .max_w(window.viewport_size().width - px(16.))
                                    .flex()
                                    .flex_col()
                                    .occlude()
                                    .p_1()
                                    .rounded_md()
                                    .border_1()
                                    .border_color(rgb(theme.border))
                                    .bg(rgb(theme.menu))
                                    .shadow_md()
                                    .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                                        this.options_open = None;
                                        cx.notify();
                                    }))
                                    .on_action(cx.listener(
                                        move |this, command, window, cx| {
                                            this.option_menu_command(command, &matching_indices, window, cx);
                                        },
                                    ))
                                    .when(field.is_font(), |menu| {
                                        menu.child(
                                            div()
                                                .p_1()
                                                .border_b_1()
                                                .border_color(rgb(theme.border))
                                                .child(self.font_search.clone()),
                                        )
                                    })
                                    .child(
                                        div()
                                            .id("settings-option-list")
                                            .max_h(ui::scaled(260., cx).min(
                                                window.viewport_size().height - ui::scaled(70., cx),
                                            ))
                                            .overflow_y_scroll()
                                            .track_scroll(&self.option_scroll)
                                            .when(filtered.is_empty(), |list| {
                                                list.child(
                                                    div()
                                                        .p_3()
                                                        .text_color(rgb(theme.muted))
                                                        .child(t!("settings.no_fonts")),
                                                )
                                            })
                                            .children(filtered.into_iter().enumerate().map(
                                                |(position, (index, (id, label)))| {
                                                    div()
                                                        .id(SharedString::from(id.clone()))
                                                        .debug_selector({
                                                            let id = id.clone();
                                                            move || id.clone()
                                                        })
                                                        .tab_index(0)
                                                        .flex()
                                                        .items_center()
                                                        .justify_between()
                                                        .w_full()
                                                        .px_2()
                                                        .h(ui::u(24.))
                                                        .line_height(ui::u(20.))
                                                        .rounded_sm()
                                                        .when(self.menu_cursor == position, |row| {
                                                            row.bg(rgb(theme.hover))
                                                        })
                                                        .map(ui::menu_item(&theme, selected == index))
                                                        .child(
                                                            div()
                                                                .min_w_0()
                                                                .flex_1()
                                                                .text_ellipsis()
                                                                .when(
                                                                    field.is_font()
                                                                        && (index != 0 || field.inherited_font_label().is_none()),
                                                                    |row| {
                                                                        row.font_family(
                                                                            SharedString::from(
                                                                                label.clone(),
                                                                            ),
                                                                        )
                                                                    },
                                                                )
                                                                .child(ui::menu_label(label.clone())),
                                                        )
                                                        .child(div().w(ui::u(16.)).when(
                                                            selected == index,
                                                            |mark| {
                                                                mark.child(ui::Icon::Check.element(
                                                                    rgb(theme.accent).into(),
                                                                ))
                                                            },
                                                        ))
                                                        .on_click(cx.listener(
                                                            move |this, _, window, cx| {
                                                                this.save_choice(field, index, cx);
                                                                this.options_open = None;
                                                                window.focus(
                                                                    &this
                                                                        .search
                                                                        .read(cx)
                                                                        .focus
                                                                        .clone(),
                                                                    cx,
                                                                );
                                                                cx.notify();
                                                            },
                                                        ))
                                                },
                                            )),
                                    ),
                            ),
                    )
                    .with_priority(1),
                )
            })
            .into_any_element()
    }
}

impl Render for SettingsWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        ui::configure(window, cx);
        window.set_window_title(t!("settings.window_title"));
        // Preserve configured names from another machine even if unavailable
        // locally; GPUI supplies glyph/font fallback. Do not shift open choices.
        for name in configured_fonts(settings::get(cx)) {
            if !self.font_names.contains(name) {
                self.font_names.push(name.clone());
            }
        }
        let theme = theme::theme(cx);
        let content = div()
            .size_full()
            .flex()
            .flex_col()
            .text_color(rgb(theme.text))
            .font(ui::font(cx))
            .text_size(ui::u(13.))
            .key_context("Settings")
            .track_focus(&self.focus)
            .on_action(cx.listener(Self::close))
            .on_action(
                cx.listener(
                    |this, action: &window_frame::WindowCommand, window, cx| match action {
                        window_frame::WindowCommand::Minimize => window.minimize_window(),
                        window_frame::WindowCommand::Zoom => window.zoom_window(),
                        window_frame::WindowCommand::Close => {
                            this.close(&CloseSettings, window, cx)
                        }
                    },
                ),
            )
            .on_action(cx.listener(Self::reset_interface))
            .on_action(|_: &OpenSettings, window, _| window.activate_window())
            .on_action(cx.listener(|this, _: &FocusSettingsSearch, window, cx| {
                this.sidebar_scroll.set_offset(point(px(0.), px(0.)));
                window.focus(&this.search.read(cx).focus.clone(), cx);
            }))
            .on_key_down(|event, window, cx| {
                if event.keystroke.key == "tab" {
                    if event.keystroke.modifiers.shift {
                        window.focus_prev(cx);
                    } else {
                        window.focus_next(cx);
                    }
                    cx.stop_propagation();
                }
            })
            .child(self.title_bar(window, cx))
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .child(self.nav(cx))
                    .child(self.page(window, cx)),
            );
        window_frame::frame(
            content,
            rgb(ControlColors::new(theme).background),
            window,
            cx,
        )
    }
}

fn setting_row(field: Field, control: impl IntoElement, theme: theme::Theme) -> Div {
    let id = field.key();
    div()
        .flex()
        .items_center()
        .justify_between()
        .gap_4()
        .py_4()
        .border_b_1()
        .border_color(rgb(ControlColors::new(theme).border))
        .child(
            div()
                .id(id)
                .debug_selector(move || format!("settings-label-{id}"))
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap_1()
                .child(field.title())
                .child(
                    div()
                        .text_size(ui::u(12.))
                        .text_color(rgb(theme.muted))
                        .child(field.description()),
                )
                .when(field == Field::ThemeFamily, |label| {
                    label.child(div().flex().child(themes_folder_button(theme)))
                }),
        )
        .child(control)
}

fn themes_folder_button(theme: theme::Theme) -> Stateful<Div> {
    let size = ui::u(16.);
    button_surface("open-themes-folder", false, theme)
        .justify_center()
        .gap_1()
        .child(
            div()
                .debug_selector(|| "themes-folder-label".into())
                .min_w_0()
                .h(size)
                // Center the visible glyphs, not just the font's line box.
                .pt(ui::u(1.))
                .line_height(size)
                .text_size(ui::u(12.))
                .truncate()
                .child(t!("settings.open_themes_folder")),
        )
        .child(
            div()
                .debug_selector(|| "themes-folder-icon".into())
                .size(size)
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .child(ui::Icon::FolderOpen.element(rgb(theme.text).into())),
        )
        .tooltip(|_, cx| {
            let path = settings::themes_directory(cx)
                .map(i18n::display_path)
                .unwrap_or_else(|| t!("validation.config_directory").into());
            ui::text_tooltip(path, cx)
        })
        .on_click(|_, window, cx| {
            let error = match settings::themes_directory(cx) {
                Some(path) => match std::fs::create_dir_all(&path) {
                    Ok(()) => return cx.open_with_system(&path),
                    Err(error) => format!("{}: {error}", i18n::display_path(path)),
                },
                None => t!("validation.config_directory").to_owned(),
            };
            drop(window.prompt(
                PromptLevel::Warning,
                t!("settings.open_themes_folder"),
                Some(&t!("files.open_folder_failed", error = error)),
                &[t!("common.ok")],
                cx,
            ));
        })
}

// Joined numeric segments deliberately have no individual border, corner radius,
// or gap. The enclosing stepper owns the outline and the two internal dividers.
fn stepper_segment(
    id: &'static str,
    content: impl IntoElement,
    theme: theme::Theme,
) -> Stateful<Div> {
    div()
        .id(id)
        .tab_index(0)
        .h_full()
        .text_size(ui::u(13.))
        .line_height(ui::u(20.))
        .flex()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .hover(move |style| style.bg(rgb(ControlColors::new(theme).hover)))
        .child(content)
}

fn test_image_uploader(window: &mut Window, cx: &mut App) {
    let notice = |window: &mut Window, cx: &mut App, detail: &str| {
        drop(window.prompt(
            PromptLevel::Info,
            t!("hosting.test"),
            Some(detail),
            &[t!("common.ok")],
            cx,
        ));
    };
    let provider = match image_hosting::uploader(settings::get(cx)) {
        Ok(provider) => provider,
        Err(error) => return notice(window, cx, &error.to_string()),
    };
    let confirm = window.prompt(
        PromptLevel::Warning,
        t!("hosting.test"),
        Some(&t!("hosting.test_confirm", name = provider.name())),
        &[t!("common.cancel"), t!("hosting.upload")],
        cx,
    );
    window
        .spawn(cx, async move |cx| {
            if !matches!(confirm.await, Ok(1)) {
                return;
            }
            let result = cx
                .background_spawn(async move { provider.upload(&image_hosting::test_image()) })
                .await;
            cx.update(|window, cx| {
                let message = match result {
                    Ok(url) => t!(
                        "hosting.verified",
                        origin = url.origin().ascii_serialization()
                    ),
                    Err(error) => error.to_string(),
                };
                notice(window, cx, &message);
            })
            .ok();
        })
        .detach();
}

fn button(
    id: impl Into<SharedString>,
    label: impl Into<SharedString>,
    selected: bool,
    theme: theme::Theme,
) -> Stateful<Div> {
    let label = label.into();
    button_surface(id, selected, theme).child(div().min_w_0().flex_1().text_ellipsis().child(label))
}

fn button_surface(
    id: impl Into<SharedString>,
    selected: bool,
    theme: theme::Theme,
) -> Stateful<Div> {
    let id = id.into();
    div()
        .id(id.clone())
        .debug_selector(move || id.to_string())
        .tab_index(0)
        .flex()
        .items_center()
        .justify_between()
        .px_2()
        .h(ui::u(28.))
        .line_height(ui::u(20.))
        .rounded_sm()
        .border_1()
        .border_color(rgb(if selected {
            theme.accent
        } else {
            ControlColors::new(theme).border
        }))
        .bg(rgb(ControlColors::new(theme).surface))
        .cursor_pointer()
        .hover(move |style| style.bg(rgb(ControlColors::new(theme).hover)))
        .when(selected, |button| {
            button.child(
                div()
                    .mr_1()
                    .child(ui::Icon::Check.element(rgb(theme.accent).into())),
            )
        })
}

#[cfg(test)]
mod tests {
    use super::{CloseSettings, Field, Page, SIDEBAR_WIDTH, SettingsWindow, centered_bounds, open};
    use gpui::{Bounds, IntoElement, TestAppContext, point, px, size};

    fn click_nav(visual: &mut gpui::VisualTestContext, selector: &'static str) {
        let item = visual.debug_bounds(selector).unwrap();
        visual.simulate_click(item.center(), Default::default());
    }

    /// A double click on the row at `position`, as the platform reports it.
    fn double_click(visual: &mut gpui::VisualTestContext, position: gpui::Point<gpui::Pixels>) {
        let modifiers = gpui::Modifiers::default();
        visual.simulate_event(gpui::MouseDownEvent {
            button: gpui::MouseButton::Left,
            position,
            modifiers,
            click_count: 2,
            first_mouse: false,
        });
        visual.simulate_event(gpui::MouseUpEvent {
            button: gpui::MouseButton::Left,
            position,
            modifiers,
            click_count: 2,
        });
    }

    #[gpui::test]
    fn shortcut_row_edits_in_place_and_persists(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        cx.update(|cx| {
            theme::init(cx);
            settings::init_at(path.clone(), cx);
            super::init(cx);
            editor::init_shortcuts(cx);
        });
        let (view, visual) = cx.add_window_view(|window, cx| SettingsWindow::new(None, window, cx));
        visual.draw(point(px(0.), px(0.)), size(px(900.), px(750.)), |_, _| {
            view.clone().into_any_element()
        });
        visual.simulate_input("documentfocus");

        // Idle rows render no controls and no editor.
        let row = visual.debug_bounds("shortcut-row-editor.bold").unwrap();
        let neighbour = visual.debug_bounds("shortcut-row-editor.italic").unwrap();
        assert!(visual.debug_bounds("shortcut-save-editor.bold").is_none());
        assert!(
            visual
                .debug_bounds("shortcut-capture-editor.bold")
                .is_none()
        );
        // A single click only focuses the row; Enter then starts editing.
        visual.simulate_mouse_move(row.center(), None, Default::default());
        visual.simulate_click(row.center(), Default::default());
        visual.update(|_, cx| assert!(view.read(cx).shortcut_recorder.draft.is_none()));
        visual.simulate_keystrokes("enter");
        visual.update(|_, cx| assert!(view.read(cx).shortcut_recorder.draft.is_some()));
        visual.simulate_keystrokes("escape");

        // Editing happens in place: the row keeps its bounds and only its keys
        // column turns into a recorder.
        double_click(visual, row.center());
        visual.update(|_, cx| {
            assert_eq!(
                view.read(cx)
                    .shortcut_recorder
                    .draft
                    .as_ref()
                    .map(|draft| draft.id),
                Some("editor.bold")
            );
        });
        assert_eq!(
            visual.debug_bounds("shortcut-row-editor.bold").unwrap(),
            row
        );
        assert_eq!(
            visual.debug_bounds("shortcut-row-editor.italic").unwrap(),
            neighbour
        );
        assert!(visual.debug_bounds("shortcut-save-editor.italic").is_none());
        assert!(
            visual
                .debug_bounds("shortcut-capture-editor.bold")
                .is_some()
        );

        // The existing Close Settings binding must not run while recording.
        visual.simulate_keystrokes("ctrl-w escape");
        visual.update(|_, cx| {
            assert!(view.read(cx).shortcut_recorder.draft.is_none());
            assert!(settings::get(cx).key_bindings.is_empty());
        });

        double_click(visual, row.center());
        visual.simulate_keystrokes("ctrl-k b");
        let save = visual.debug_bounds("shortcut-save-editor.bold").unwrap();
        visual.simulate_click(save.center(), Default::default());
        visual.update(|_, cx| {
            assert_eq!(
                settings::get(cx).key_bindings["editor.bold"].as_deref(),
                Some("ctrl-k b")
            );
            assert!(view.read(cx).shortcut_recorder.draft.is_none());
        });
        visual.update(|_, cx| {
            settings::init_at(path.clone(), cx);
            assert_eq!(
                settings::get(cx).key_bindings["editor.bold"].as_deref(),
                Some("ctrl-k b")
            );
        });

        double_click(visual, row.center());
        visual.simulate_keystrokes("f9 enter");
        visual.update(|_, cx| {
            assert_eq!(
                settings::get(cx).key_bindings["editor.bold"].as_deref(),
                Some("f9")
            );
            assert!(view.read(cx).shortcut_recorder.draft.is_none());
        });

        double_click(visual, row.center());
        let disable = visual.debug_bounds("shortcut-disable-editor.bold").unwrap();
        visual.simulate_click(disable.center(), Default::default());
        visual.update(|_, cx| assert_eq!(settings::get(cx).key_bindings["editor.bold"], None));
        double_click(visual, row.center());
        let reset = visual.debug_bounds("shortcut-reset-editor.bold").unwrap();
        visual.simulate_click(reset.center(), Default::default());
        visual.update(|_, cx| assert!(settings::get(cx).key_bindings.is_empty()));
    }

    #[gpui::test]
    fn shortcut_page_search_filters_rows_by_name_context_and_keys(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        cx.update(|cx| {
            theme::init(cx);
            settings::init_at(dir.path().join("settings.json"), cx);
            super::init(cx);
            editor::init_shortcuts(cx);
        });
        let (view, visual) = cx.add_window_view(|window, cx| SettingsWindow::new(None, window, cx));
        visual.draw(point(px(0.), px(0.)), size(px(900.), px(750.)), |_, _| {
            view.clone().into_any_element()
        });
        visual.simulate_input("editor.bold");
        let rows = |visual: &mut gpui::VisualTestContext| {
            [
                "shortcut-row-editor.bold",
                "shortcut-row-editor.italic",
                "shortcut-row-shortcuts.close_settings",
            ]
            .map(|selector| visual.debug_bounds(selector).is_some())
        };
        assert_eq!(rows(visual), [true, false, false]);
        let search = visual.debug_bounds("shortcuts-search").unwrap();
        visual.simulate_click(search.center(), Default::default());
        let (italic, bold) = if cfg!(target_os = "macos") {
            ("cmd+i", "Cmd-B")
        } else {
            ("ctrl+i", "Ctrl-B")
        };
        for (query, expected) in [
            (italic, [false, true, false]),
            (bold, [true, false, false]),
            ("escape", [false, false, true]),
            ("Esc", [false, false, true]),
            ("documentfocus", [true, true, false]),
            ("editor.ital", [false, true, false]),
        ] {
            visual.simulate_keystrokes("ctrl-a backspace");
            visual.simulate_input(query);
            assert_eq!(rows(visual), expected, "{query}");
        }
        visual.simulate_keystrokes("ctrl-a backspace");
        visual.simulate_input("no-such-shortcut");
        assert_eq!(rows(visual), [false, false, false]);

        // While recording, only a conflict produces a note below the row.
        visual.simulate_keystrokes("ctrl-a backspace");
        let row = visual.debug_bounds("shortcut-row-editor.bold").unwrap();
        double_click(visual, row.center());
        visual.update(|_, cx| assert!(view.read(cx).shortcut_recorder.draft.is_some()));
        assert!(
            visual
                .debug_bounds("shortcut-conflict-editor.bold")
                .is_none()
        );
        visual.simulate_keystrokes("ctrl-i");
        assert!(
            visual
                .debug_bounds("shortcut-conflict-editor.bold")
                .is_some()
        );
        visual.simulate_keystrokes("escape");
        visual.update(|_, cx| {
            settings::update(cx, |settings| {
                settings
                    .key_bindings
                    .insert("editor.bold".into(), Some("f9".into()));
                settings.key_bindings.insert("editor.italic".into(), None);
            });
        });
        visual.simulate_click(search.center(), Default::default());
        for (query, expected) in [
            (bold, [false, false, false]),
            (italic, [false, false, false]),
            ("f9", [true, false, false]),
        ] {
            visual.simulate_keystrokes("ctrl-a backspace");
            visual.simulate_input(query);
            assert_eq!(rows(visual), expected, "{query}");
        }
    }

    #[test]
    fn settings_catalogs_and_search_cover_both_languages() {
        for language in [
            settings::Language::English,
            settings::Language::SimplifiedChinese,
        ] {
            i18n::set_language(language);
            let locale = language.resolve();
            for page in Page::ALL {
                assert_ne!(page.title(), page.title_key());
                for field in page.fields() {
                    assert_ne!(locale.text(field.title_key()), field.title_key());
                    assert_ne!(
                        locale.text(field.description_key()),
                        field.description_key()
                    );
                    assert!(field.matches(page, field.key()));
                    assert!(field.matches(page, &page.title().to_lowercase()));
                }
            }
            assert!(Field::CursorBlink.matches(Page::Editor, "cursor blink"));
            assert!(Field::CursorBlink.matches(Page::Editor, "光标 闪烁"));
            assert_eq!(
                Field::HeadingLineHeight.number_index("Inherit text"),
                Some(0)
            );
            assert_eq!(Field::HeadingLineHeight.number_index("继承正文"), Some(0));
        }
        i18n::set_language(settings::Language::System);
    }

    #[gpui::test]
    fn language_picker_changes_and_persists_language(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        cx.update(|cx| {
            theme::init(cx);
            settings::init_at(path.clone(), cx);
        });
        let (view, visual) = cx.add_window_view(|window, cx| SettingsWindow::new(None, window, cx));
        visual.draw(point(px(0.), px(0.)), size(px(900.), px(750.)), |_, _| {
            view.clone().into_any_element()
        });
        visual.simulate_input("language");
        for (option, language) in [
            ("language-zh", settings::Language::SimplifiedChinese),
            ("language-en", settings::Language::English),
            ("language-system", settings::Language::System),
        ] {
            let trigger = visual.debug_bounds("settings-choice-language").unwrap();
            visual.simulate_click(trigger.center(), Default::default());
            let option = visual.debug_bounds(option).unwrap();
            visual.simulate_click(option.center(), Default::default());
            visual.update(|_, cx| {
                assert_eq!(settings::get(cx).language, language);
                assert!(settings::error(cx).is_none());
            });
            view.read_with(visual, |view, cx| assert_eq!(view.query(cx), "language"));
        }
        assert!(Field::Language.matches(Page::Appearance, "界面语言"));
        assert!(Field::Language.matches(Page::Appearance, "interface language"));
        visual.update(|window, cx| {
            settings::init_at(path, cx);
            assert_eq!(settings::get(cx).language, settings::Language::System);
            window.remove_window();
        });
    }

    #[gpui::test]
    fn theme_folder_label_and_icon_share_the_button_center(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        cx.update(|cx| {
            theme::init(cx);
            settings::init_at(dir.path().join("settings.json"), cx);
        });
        let (_, visual) = cx.add_window_view(|window, cx| SettingsWindow::new(None, window, cx));
        visual.simulate_resize(size(px(1200.), px(900.)));
        click_nav(visual, "settings-nav-appearance");
        for scale in [100, 125, 150] {
            visual.update(|_, cx| settings::update(cx, |value| value.interface.ui_scale = scale));
            let button = visual.debug_bounds("open-themes-folder").unwrap();
            for selector in ["themes-folder-label", "themes-folder-icon"] {
                let bounds = visual.debug_bounds(selector).unwrap();
                assert!((bounds.center().y - button.center().y).abs() <= px(0.5));
                assert!(bounds.left() >= button.left() && bounds.right() <= button.right());
            }
        }
        visual.update(|window, _| window.remove_window());
    }

    #[gpui::test]
    fn themes_folder_button_opens_the_active_config_directory(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("custom config");
        let themes = root.join("themes");
        cx.update(|cx| {
            theme::init(cx);
            settings::init_at(root.join("settings.json"), cx);
        });
        let (_, visual) = cx.add_window_view(|window, cx| SettingsWindow::new(None, window, cx));
        visual.simulate_resize(size(px(900.), px(750.)));
        assert!(!themes.exists());
        for query in ["自定义主题", "themes folder"] {
            visual.simulate_keystrokes("ctrl-a");
            visual.simulate_input(query);
            let button = visual.debug_bounds("open-themes-folder").unwrap();
            visual.simulate_click(button.center(), Default::default());
            assert!(themes.is_dir());
            assert_eq!(visual.opened_path().as_ref(), Some(&themes));
        }
        assert!(!root.join("settings.json").exists());
        visual.update(|window, _| window.remove_window());
    }

    #[gpui::test]
    fn themes_folder_button_reports_an_existing_file_without_replacing_it(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let themes = dir.path().join("themes");
        std::fs::write(&themes, "keep").unwrap();
        cx.update(|cx| {
            theme::init(cx);
            settings::init_at(dir.path().join("settings.json"), cx);
        });
        let (_, visual) = cx.add_window_view(|window, cx| SettingsWindow::new(None, window, cx));
        visual.simulate_resize(size(px(900.), px(750.)));
        click_nav(visual, "settings-nav-appearance");
        let button = visual.debug_bounds("open-themes-folder").unwrap();
        visual.simulate_click(button.center(), Default::default());
        assert!(visual.opened_path().is_none());
        assert!(
            visual
                .pending_prompt()
                .unwrap()
                .1
                .contains(&i18n::display_path(&themes))
        );
        assert_eq!(std::fs::read_to_string(themes).unwrap(), "keep");
        visual.simulate_prompt_answer(i18n::t!("common.ok"));
        visual.update(|window, _| window.remove_window());
    }

    #[gpui::test]
    fn theme_family_menu_selects_local_pair_and_resets_to_its_own_layout(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let themes = dir.path().join("themes");
        std::fs::create_dir(&themes).unwrap();
        std::fs::write(
            themes.join("forest.json"),
            r##"{
            "name":"Forest", "light":{"background":"#eaffea"},
            "dark":{"background":"#192d20","markdown":{"quote_padding":23}}
        }"##,
        )
        .unwrap();
        cx.update(|cx| {
            theme::init(cx);
            settings::init_at(path.clone(), cx);
            settings::update(cx, |settings| settings.theme = settings::Appearance::Dark);
        });
        let (_, visual) = cx.add_window_view(|window, cx| SettingsWindow::new(None, window, cx));
        visual.simulate_resize(size(px(900.), px(750.)));
        visual.simulate_input("forest");
        let trigger = visual.debug_bounds("settings-choice-theme_family").unwrap();
        visual.simulate_click(trigger.center(), Default::default());
        let forest = visual.debug_bounds("theme_family-3").unwrap();
        visual.simulate_click(forest.center(), Default::default());
        visual.update(|_, cx| {
            assert_eq!(theme::active_name(cx), "Forest Dark");
            assert_eq!(theme::theme(cx).background, 0x192d20);
        });
        visual.simulate_keystrokes("ctrl-a");
        visual.simulate_input("quote_padding");
        assert!(
            visual
                .debug_bounds("settings-reset-quote_padding")
                .is_none()
        );
        let padding = visual
            .debug_bounds("settings-choice-quote_padding")
            .unwrap();
        visual.simulate_click(padding.center(), Default::default());
        visual.simulate_input("5");
        visual.simulate_keystrokes("enter");
        visual.update(|_, cx| {
            settings::init_at(path.clone(), cx);
            assert_eq!(settings::get(cx).theme_family, "Forest");
            assert_eq!(
                settings::get(cx).theme_overrides["Forest Dark"]
                    .markdown
                    .quote_padding,
                Some(5)
            );
            assert_eq!(theme::theme(cx).markdown.quote_padding, 5);
            settings::update(cx, |value| {
                value.theme_style_override("Forest Dark").code_padding = Some(4);
            });
        });
        let reset = visual.debug_bounds("settings-reset-quote_padding").unwrap();
        visual.simulate_click(reset.center(), Default::default());
        assert!(
            visual
                .debug_bounds("settings-reset-quote_padding")
                .is_none()
        );
        visual.update(|window, cx| {
            settings::init_at(path, cx);
            assert_eq!(theme::theme(cx).markdown.quote_padding, 23);
            let style = &settings::get(cx).theme_overrides["Forest Dark"].markdown;
            assert_eq!(style.quote_padding, None);
            assert_eq!(style.code_padding, Some(4));
            settings::update(cx, |settings| settings.theme = settings::Appearance::Light);
            assert_eq!(theme::active_name(cx), "Forest Light");
            assert_eq!(theme::theme(cx).background, 0xeaffea);
            window.remove_window();
        });
    }

    #[gpui::test]
    fn github_theme_picker_persists_and_uses_its_own_layout(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        cx.update(|cx| {
            theme::init(cx);
            settings::init_at(path.clone(), cx);
        });
        let (view, visual) = cx.add_window_view(|window, cx| SettingsWindow::new(None, window, cx));
        visual.draw(point(px(0.), px(0.)), size(px(900.), px(750.)), |_, _| {
            view.clone().into_any_element()
        });
        visual.simulate_input("One Light");
        let trigger = visual.debug_bounds("settings-choice-theme").unwrap();
        visual.simulate_click(trigger.center(), Default::default());
        let option = visual.debug_bounds("theme-light").unwrap();
        visual.simulate_click(option.center(), Default::default());
        visual.update(|_, cx| {
            assert_eq!(settings::get(cx).theme, settings::Appearance::Light);
            assert_eq!(theme::active_name(cx), "One Light");
            assert_eq!(theme::theme(cx).markdown.line_height, 24);
            assert_eq!(
                Field::QuotePadding.selected(settings::get(cx), &[], theme::theme(cx).markdown),
                16
            );
            settings::update(cx, |value| {
                value.theme_style_override("One Light").quote_padding = Some(6)
            });
            settings::init_at(path.clone(), cx);
            assert_eq!(theme::active_name(cx), "One Light");
            assert_eq!(theme::theme(cx).markdown.quote_padding, 6);
            assert_eq!(theme::theme(cx).markdown.code_line_height, 21);
            assert!(!settings::get(cx).theme_overrides.contains_key("One Dark"));
        });
        assert!(std::fs::read_to_string(path).unwrap().contains("\"light\""));
    }

    #[gpui::test]
    fn theme_spacing_controls_write_named_overrides_and_reset_only_layout(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        cx.update(|cx| {
            theme::init(cx);
            settings::init_at(path.clone(), cx);
            settings::update(cx, |value| {
                value.theme = settings::Appearance::Dark;
                value.typography.buffer_font_size = 20;
                value.theme_style_override(theme::LIGHT_NAME).quote_padding = Some(12);
                value
                    .theme_overrides
                    .entry(theme::DARK_NAME.into())
                    .or_default()
                    .quote = Some("#123456".into());
            });
        });
        let (view, visual) = cx.add_window_view(|window, cx| SettingsWindow::new(None, window, cx));
        visual.draw(point(px(0.), px(0.)), size(px(900.), px(750.)), |_, _| {
            view.clone().into_any_element()
        });
        visual.simulate_input("quote_padding");
        let trigger = visual
            .debug_bounds("settings-choice-quote_padding")
            .unwrap();
        visual.simulate_click(trigger.center(), Default::default());
        visual.simulate_input("4");
        visual.simulate_keystrokes("enter");
        visual.update(|_, cx| {
            assert_eq!(theme::theme(cx).markdown.quote_padding, 4);
            assert_eq!(
                settings::get(cx).theme_overrides[theme::LIGHT_NAME]
                    .markdown
                    .quote_padding,
                Some(12)
            );
            assert!(view.read(cx).page == Page::ThemeStyle);
        });
        let reset = visual.debug_bounds("reset-theme-layout").unwrap();
        visual.simulate_click(reset.center(), Default::default());
        visual.update(|_, cx| {
            assert_eq!(theme::theme(cx).markdown.quote_padding, 8);
            assert_eq!(theme::theme(cx).quote, 0x123456);
            assert_eq!(settings::get(cx).typography.buffer_font_size, 20);
            assert_eq!(
                settings::get(cx).theme_overrides[theme::LIGHT_NAME]
                    .markdown
                    .quote_padding,
                Some(12)
            );
        });
        assert!(
            std::fs::read_to_string(path)
                .unwrap()
                .contains("\"theme_overrides\"")
        );
    }

    #[gpui::test]
    fn theme_spacing_controls_persist_zero_and_reset_with_the_theme(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        cx.update(|cx| {
            theme::init(cx);
            super::init(cx);
            settings::init_at(path.clone(), cx);
            settings::update(cx, |value| value.theme = settings::Appearance::Dark);
        });
        let (view, visual) = cx.add_window_view(|window, cx| SettingsWindow::new(None, window, cx));
        visual.simulate_resize(size(px(900.), px(750.)));
        for (field, value, id) in [
            ("code_padding", "6", "settings-choice-code_padding"),
            (
                "code_vertical_padding",
                "2",
                "settings-choice-code_vertical_padding",
            ),
            ("code_margin", "0", "settings-choice-code_margin"),
            ("paragraph_margin", "0", "settings-choice-paragraph_margin"),
            ("heading_margin", "32", "settings-choice-heading_margin"),
        ] {
            visual.simulate_keystrokes("ctrl-f ctrl-a");
            visual.simulate_input(field);
            let trigger = visual.debug_bounds(id).unwrap();
            visual.simulate_click(trigger.center(), Default::default());
            visual.simulate_input(value);
            visual.simulate_keystrokes("enter");
        }
        visual.update(|_, cx| {
            assert_eq!(theme::theme(cx).markdown.code_padding, 6);
            assert_eq!(theme::theme(cx).markdown.code_vertical_padding, 2);
            assert_eq!(theme::theme(cx).markdown.code_margin, 0);
            assert_eq!(theme::theme(cx).markdown.paragraph_margin, 0);
            assert_eq!(theme::theme(cx).markdown.heading_margin, 32);
            settings::init_at(path.clone(), cx);
            assert_eq!(theme::theme(cx).markdown.code_padding, 6);
            assert_eq!(theme::theme(cx).markdown.code_vertical_padding, 2);
            assert_eq!(theme::theme(cx).markdown.code_margin, 0);
            assert_eq!(theme::theme(cx).markdown.paragraph_margin, 0);
            assert_eq!(theme::theme(cx).markdown.heading_margin, 32);
            assert!(!settings::get(cx).theme_overrides.contains_key("One Light"));
            assert!(view.read(cx).page == Page::ThemeStyle);
        });
        let reset = visual.debug_bounds("reset-theme-layout").unwrap();
        visual.simulate_click(reset.center(), Default::default());
        visual.update(|_, cx| {
            assert_eq!(
                theme::theme(cx).markdown.code_padding,
                theme::DARK.markdown.code_padding
            );
            assert_eq!(
                theme::theme(cx).markdown.code_margin,
                theme::DARK.markdown.code_margin
            );
            assert_eq!(
                theme::theme(cx).markdown.code_vertical_padding,
                theme::DARK.markdown.code_vertical_padding
            );
            assert_eq!(theme::theme(cx).markdown.paragraph_margin, 12);
            assert_eq!(theme::theme(cx).markdown.heading_margin, 16);
        });
    }

    #[test]
    fn field_choices_round_trip_and_search_is_per_setting() {
        let mut value = settings::Settings::default();
        let fonts = vec![
            "DejaVu Sans".into(),
            "DejaVu Sans Mono".into(),
            "One".into(),
        ];
        for page in Page::ALL {
            for field in page.fields() {
                for index in 0..field.options(&fonts).len() {
                    field.write(Some(index), &mut value, &fonts, theme::DARK_NAME);
                    let mut style = theme::DARK.markdown;
                    if let Some(overrides) = value.theme_overrides.get(theme::DARK_NAME) {
                        overrides.markdown.apply(&mut style);
                    }
                    assert_eq!(field.selected(&value, &fonts, style), index, "{field:?}");
                }
                field.write(None, &mut value, &fonts, theme::DARK_NAME);
                let base = theme::DARK.markdown;
                let mut style = base;
                if let Some(overrides) = value.theme_overrides.get(theme::DARK_NAME) {
                    overrides.markdown.apply(&mut style);
                }
                assert!(!field.is_modified(&value, &fonts, style, base), "{field:?}");
                assert!(field.matches(page, field.key()));
            }
        }
        assert_eq!(
            Field::TabSize.options(&fonts).len(),
            settings::TAB_SIZES.count()
        );
        assert!(Field::Theme.matches(Page::Appearance, "system"));
        assert!(Field::CursorBlink.matches(Page::Editor, "光标 闪烁"));
        assert!(!Field::CursorAnimation.matches(Page::Editor, "cursor_blink"));
        assert!(!Field::TabSize.matches(Page::Editor, "vim_mode"));
    }

    #[test]
    fn numeric_controls_validate_the_same_domain_as_settings() {
        for page in Page::ALL {
            for field in page.fields().filter(|field| field.is_number()) {
                for (index, (_, label)) in field.options(&[]).iter().enumerate() {
                    assert_eq!(field.number_index(label), Some(index), "{field:?}");
                }
                for invalid in ["", "-1", "9999", "NaN", "1.5"] {
                    assert_eq!(field.number_index(invalid), None, "{field:?}");
                }
            }
        }
        assert_eq!(Field::UiScale.number_index("150%"), Some(3));
        assert_eq!(Field::UiScale.number_index("110"), None);
        assert_eq!(Field::HeadingLineHeight.number_index("继承正文"), Some(0));
    }

    #[gpui::test]
    fn controls_stay_beside_labels_when_font_size_or_window_width_changes(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        cx.update(|cx| {
            theme::init(cx);
            settings::init_at(dir.path().join("settings.json"), cx);
        });
        let (_, visual) = cx.add_window_view(|window, cx| SettingsWindow::new(None, window, cx));
        click_nav(visual, "settings-nav-appearance");
        for (width, font_size) in [(900., 14), (800., 13), (626., 13)] {
            visual.update(|_, cx| {
                settings::update(cx, |value| value.interface.ui_font_size = font_size)
            });
            visual.simulate_resize(size(px(width), px(750.)));
            let label = visual.debug_bounds("settings-label-theme").unwrap();
            let control = visual.debug_bounds("settings-choice-theme").unwrap();
            assert!(label.right() <= control.left());
            assert!((label.center().y - control.center().y).abs() < px(1.));
        }
        visual.update(|window, _| window.remove_window());
    }

    #[gpui::test]
    fn ui_font_size_edit_is_visible_and_does_not_move_adjacent_rows(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        cx.update(|cx| {
            theme::init(cx);
            super::init(cx);
            settings::init_at(dir.path().join("settings.json"), cx);
        });
        let (view, visual) = cx.add_window_view(|window, cx| SettingsWindow::new(None, window, cx));
        visual.draw(point(px(0.), px(0.)), size(px(900.), px(750.)), |_, _| {
            view.clone().into_any_element()
        });
        click_nav(visual, "settings-nav-appearance");
        let trigger = visual.debug_bounds("settings-choice-ui_font_size").unwrap();
        let stepper = visual.debug_bounds("settings-number-ui_font_size").unwrap();
        let next_row = visual.debug_bounds("settings-number-ui_scale").unwrap();
        visual.simulate_click(trigger.center(), Default::default());
        let editor = visual
            .debug_bounds("settings-number-editor-ui_font_size")
            .unwrap();
        assert_eq!(editor.size.width, trigger.size.width);
        assert!(editor.size.width >= px(50.) && editor.size.height >= px(20.));
        assert_eq!(
            visual.debug_bounds("settings-number-ui_font_size").unwrap(),
            stepper
        );
        assert_eq!(
            visual.debug_bounds("settings-number-ui_scale").unwrap(),
            next_row
        );
        visual.update(|window, cx| {
            assert!(view.read(cx).number_input.read(cx).focus.is_focused(window));
        });
        visual.simulate_input("15");
        visual.simulate_keystrokes("enter");
        visual.update(|window, cx| {
            assert_eq!(settings::get(cx).interface.ui_font_size, 15);
            assert!(view.read(cx).number_open.is_none());
            window.remove_window();
        });
    }

    #[test]
    fn switch_palette_matches_zed_alpha_and_hover_rules() {
        for theme in [*theme::DARK, *theme::LIGHT] {
            let text: gpui::Hsla = gpui::rgb(theme.text).into();
            let adjust = if theme.is_dark { 1. } else { 1.5 };
            for on in [false, true] {
                let (background, border, hover) = super::switch_colors(theme, on);
                assert_eq!(background.a, if on { 0.4 } else { 1. });
                assert_eq!(border.a, if on { 0.2 } else { 1. });
                assert_eq!(
                    hover,
                    background.blend(text.opacity(if on { 0.16 * adjust } else { 0.05 * adjust }))
                );
            }
        }
    }

    #[gpui::test]
    fn numeric_segments_are_compact_joined_and_centered(cx: &mut TestAppContext) {
        cx.update(theme::init);
        let (view, visual) = cx.add_window_view(|window, cx| SettingsWindow::new(None, window, cx));
        visual.draw(point(px(0.), px(0.)), size(px(900.), px(750.)), |_, _| {
            view.clone().into_any_element()
        });
        visual.simulate_input("tab_size");
        let stepper = visual.debug_bounds("settings-number-tab_size").unwrap();
        let minus = visual.debug_bounds("decrement-tab_size").unwrap();
        let value = visual.debug_bounds("settings-choice-tab_size").unwrap();
        let plus = visual.debug_bounds("increment-tab_size").unwrap();
        assert_eq!(stepper.size, size(px(114.), px(28.)));
        assert_eq!(minus.right(), value.left());
        assert_eq!(value.right(), plus.left());
        assert_eq!(minus.center().y, value.center().y);
        assert_eq!(value.center().y, plus.center().y);
        visual.update(|window, _| window.remove_window());
    }

    #[gpui::test]
    fn reset_only_appears_for_modified_rows_and_persists(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        cx.update(|cx| {
            theme::init(cx);
            super::init(cx);
            settings::init_at(path.clone(), cx);
            settings::update(cx, |s| {
                s.typography.buffer_font_family = "Other font".into();
                s.cursor_trail_strength = 0.999;
                s.proxy = "localhost:7890".to_string().try_into().unwrap();
                s.tab_size = 8;
                s.code_indent_style = settings::CodeIndentStyle::Tab;
            });
        });
        let (_, visual) = cx.add_window_view(|window, cx| SettingsWindow::new(None, window, cx));
        visual.simulate_resize(size(px(900.), px(750.)));
        visual.simulate_input("cursor_blink");
        assert!(visual.debug_bounds("settings-reset-cursor_blink").is_none());
        let switch = visual.debug_bounds("settings-choice-cursor_blink").unwrap();
        visual.simulate_click(switch.center(), Default::default());
        let reset = visual.debug_bounds("settings-reset-cursor_blink").unwrap();
        assert!(reset.right() < switch.left());
        assert!((reset.center().y - switch.center().y).abs() < px(1.));
        assert_eq!(
            visual.debug_bounds("settings-choice-cursor_blink"),
            Some(switch)
        );
        visual.simulate_click(reset.center(), Default::default());
        assert!(visual.debug_bounds("settings-reset-cursor_blink").is_none());
        for id in [
            "settings-reset-buffer_font_family",
            "settings-reset-cursor_trail_strength",
            "settings-reset-proxy",
            "settings-reset-code_indent_style",
            "settings-reset-tab_size",
        ] {
            let key = id.strip_prefix("settings-reset-").unwrap();
            visual.simulate_keystrokes("ctrl-f ctrl-a");
            visual.simulate_input(key);
            if key == "tab_size" {
                let stepper = visual.debug_bounds("settings-choice-tab_size").unwrap();
                visual.simulate_click(stepper.center(), Default::default());
                visual.simulate_input("6");
            }
            let reset = visual.debug_bounds(id).unwrap_or_else(|| panic!("{key}"));
            visual.simulate_click(reset.center(), Default::default());
            assert!(visual.debug_bounds(id).is_none(), "{key}");
        }
        visual.update(|window, cx| {
            settings::init_at(path, cx);
            assert_eq!(settings::get(cx), settings::defaults());
            window.remove_window();
        });
    }

    #[gpui::test]
    fn switches_and_enum_menus_support_keyboard_controls(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        cx.update(|cx| {
            theme::init(cx);
            super::init(cx);
            settings::init_at(dir.path().join("settings.json"), cx);
        });
        let (view, visual) = cx.add_window_view(|window, cx| SettingsWindow::new(None, window, cx));
        visual.simulate_input("vim_mode");
        let switch = visual.debug_bounds("settings-choice-vim_mode").unwrap();
        visual.simulate_click(switch.center(), Default::default());
        visual.update(|_, cx| {
            assert!(settings::get(cx).vim_mode);
            assert!(view.read(cx).options_open.is_none());
        });
        visual.simulate_keystrokes("space");
        visual.update(|_, cx| assert!(!settings::get(cx).vim_mode));
        visual.simulate_keystrokes("ctrl-f ctrl-a");
        visual.simulate_input("source_mode");
        let trigger = visual.debug_bounds("settings-choice-source_mode").unwrap();
        visual.simulate_click(trigger.center(), Default::default());
        visual.update(|_, cx| {
            assert!(settings::get(cx).source_mode);
            assert!(view.read(cx).options_open.is_none());
        });
        visual.simulate_keystrokes("space");
        visual.update(|_, cx| assert!(!settings::get(cx).source_mode));
        visual.simulate_keystrokes("ctrl-f ctrl-a");
        visual.simulate_input("theme");
        let trigger = visual.debug_bounds("settings-choice-theme").unwrap();
        visual.simulate_click(trigger.center(), Default::default());
        let first = visual.debug_bounds("theme-dark").unwrap();
        let second = visual.debug_bounds("theme-light").unwrap();
        assert!(second.top() >= first.bottom());
        assert_eq!(first.left(), second.left());
        visual.simulate_keystrokes("up down enter");
        visual.update(|window, cx| {
            assert_eq!(settings::get(cx).theme, settings::Appearance::Light);
            assert!(view.read(cx).options_open.is_none());
            window.remove_window();
        });
    }

    #[gpui::test]
    fn preview_edit_controls_save_the_shared_trigger_and_individual_mode(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        cx.update(|cx| {
            theme::init(cx);
            super::init(cx);
            settings::init_at(path.clone(), cx);
        });
        let (_view, visual) =
            cx.add_window_view(|window, cx| SettingsWindow::new(None, window, cx));
        visual.simulate_input("preview_edit.triggers.caret");
        let switch = visual
            .debug_bounds("settings-choice-preview_edit.triggers.caret")
            .unwrap();
        visual.simulate_click(switch.center(), Default::default());
        visual.simulate_keystrokes("ctrl-f ctrl-a");
        visual.simulate_input("preview_edit.modes.mermaid");
        let choice = visual
            .debug_bounds("settings-choice-preview_edit.modes.mermaid")
            .unwrap();
        visual.simulate_click(choice.center(), Default::default());
        let option = visual
            .debug_bounds("preview_edit.modes.mermaid-source_above")
            .unwrap();
        visual.simulate_click(option.center(), Default::default());
        visual.update(|window, cx| {
            settings::init_at(path.clone(), cx);
            let edit = settings::get(cx).preview_edit;
            assert_eq!(
                edit.triggers,
                settings::PreviewEditTriggers {
                    caret: true,
                    ..Default::default()
                },
            );
            assert_eq!(
                edit.modes,
                settings::PreviewEditModes {
                    mermaid: settings::PreviewEditMode::SourceAbove,
                    ..Default::default()
                },
            );
            window.remove_window();
        });
    }

    #[gpui::test]
    fn trail_strength_accepts_continuous_decimals_and_rejects_invalid_input(
        cx: &mut TestAppContext,
    ) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        cx.update(|cx| {
            theme::init(cx);
            super::init(cx);
            settings::init_at(path.clone(), cx);
        });
        let (view, visual) = cx.add_window_view(|window, cx| SettingsWindow::new(None, window, cx));
        visual.simulate_input("cursor_trail_strength");
        for text in ["0.12345", "0", "1"] {
            let trigger = visual
                .debug_bounds("settings-choice-cursor_trail_strength")
                .unwrap();
            visual.simulate_click(trigger.center(), Default::default());
            visual.simulate_keystrokes("ctrl-a");
            visual.simulate_input(text);
            visual.simulate_keystrokes("enter");
            visual.update(|_, cx| {
                assert_eq!(
                    settings::get(cx).cursor_trail_strength,
                    text.parse::<f32>().unwrap()
                );
            });
            visual.update(|_, cx| {
                settings::init_at(path.clone(), cx);
                assert_eq!(
                    settings::get(cx).cursor_trail_strength,
                    text.parse::<f32>().unwrap()
                );
            });
        }
        for invalid in ["-0.1", "1.1", "NaN", "inf", "abc"] {
            let trigger = visual
                .debug_bounds("settings-choice-cursor_trail_strength")
                .unwrap();
            visual.simulate_click(trigger.center(), Default::default());
            visual.simulate_keystrokes("ctrl-a");
            visual.simulate_input(invalid);
            visual.simulate_keystrokes("enter");
            visual.update(|_, cx| {
                assert_eq!(settings::get(cx).cursor_trail_strength, 1.);
                assert!(view.read(cx).number_input.read(cx).error);
            });
            visual.simulate_keystrokes("escape");
        }
        visual.update(|window, _| window.remove_window());
    }

    #[gpui::test]
    fn document_font_pickers_override_and_restore_inheritance(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        cx.update(|cx| {
            theme::init(cx);
            super::init(cx);
            settings::init_at(path.clone(), cx);
        });
        let (view, visual) = cx.add_window_view(|window, cx| SettingsWindow::new(None, window, cx));
        for (field, selector) in [
            (Field::CodeFont, "settings-choice-code_font_family"),
            (Field::MermaidFont, "settings-choice-mermaid_font_family"),
            (Field::SvgFont, "settings-choice-svg_font_family"),
            (Field::PdfFont, "settings-choice-pdf_font_family"),
        ] {
            visual.simulate_keystrokes("ctrl-a");
            visual.simulate_input(field.key());
            for (keys, selected) in [("down enter", 1), ("up enter", 0)] {
                let trigger = visual.debug_bounds(selector).unwrap();
                visual.simulate_click(trigger.center(), Default::default());
                visual.simulate_keystrokes(keys);
                visual.update(|_, cx| {
                    settings::init_at(path.clone(), cx);
                    assert_eq!(
                        field.selected(
                            settings::get(cx),
                            &view.read(cx).font_names,
                            theme::DARK.markdown
                        ),
                        selected
                    );
                });
            }
        }
        visual.update(|window, _| window.remove_window());
    }

    #[gpui::test]
    fn math_font_picker_can_override_and_restore_editor_inheritance(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        cx.update(|cx| {
            theme::init(cx);
            super::init(cx);
            settings::init_at(path.clone(), cx);
        });
        let (view, visual) = cx.add_window_view(|window, cx| SettingsWindow::new(None, window, cx));
        visual.simulate_input("math_prediction.font_family");
        visual.update(|_, cx| assert!(settings::get(cx).math_prediction.font_family.is_none()));
        let trigger = visual
            .debug_bounds("settings-choice-math_prediction.font_family")
            .unwrap();
        visual.simulate_click(trigger.center(), Default::default());
        assert!(
            visual
                .debug_bounds("math_prediction.font_family-0")
                .is_some()
        );
        visual.simulate_keystrokes("down enter");
        visual.update(|_, cx| {
            assert_eq!(
                settings::get(cx).math_prediction.font_family.as_ref(),
                Some(&view.read(cx).font_names[0])
            );
        });
        let trigger = visual
            .debug_bounds("settings-choice-math_prediction.font_family")
            .unwrap();
        visual.simulate_click(trigger.center(), Default::default());
        visual.simulate_keystrokes("up enter");
        visual.update(|window, cx| {
            assert!(settings::get(cx).math_prediction.font_family.is_none());
            settings::init_at(path.clone(), cx);
            assert!(settings::get(cx).math_prediction.font_family.is_none());
            window.remove_window();
        });
    }

    #[gpui::test]
    fn update_proxy_saves_rejects_invalid_edits_and_clears(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        cx.update(|cx| {
            theme::init(cx);
            super::init(cx);
            settings::init_at(path.clone(), cx);
        });
        let (view, visual) = cx.add_window_view(|window, cx| SettingsWindow::new(None, window, cx));
        let update_controls = [
            "settings-choice-auto_update",
            "settings-choice-update_source",
            "settings-choice-proxy",
        ];
        for selector in update_controls {
            assert!(visual.debug_bounds(selector).is_some(), "{selector}");
        }
        click_nav(visual, "settings-nav-appearance");
        for selector in update_controls {
            assert!(visual.debug_bounds(selector).is_none(), "{selector}");
        }
        visual.simulate_keystrokes("ctrl-f");
        visual.simulate_input("网络 proxy");
        visual.update(|_, cx| assert!(view.read(cx).page == Page::General));
        let trigger = visual.debug_bounds("settings-choice-proxy").unwrap();
        visual.simulate_click(trigger.center(), Default::default());
        let proxy = "https://user:p%40ss@127.0.0.1:7890";
        visual.simulate_input(proxy);
        visual.simulate_keystrokes("enter");
        visual.update(|_, cx| {
            settings::init_at(path.clone(), cx);
            assert_eq!(settings::get(cx).proxy.url(), Some(proxy));
        });
        visual.simulate_click(trigger.center(), Default::default());
        visual.update(|_, cx| {
            assert_eq!(view.read(cx).number_input.read(cx).text.to_string(), proxy);
        });
        visual.simulate_input("http://");
        visual.simulate_keystrokes("enter");
        visual.update(|_, cx| {
            assert!(view.read(cx).number_input.read(cx).error);
            assert_eq!(settings::get(cx).proxy.url(), Some(proxy));
        });
        visual.simulate_keystrokes("ctrl-a backspace enter");
        visual.update(|_, cx| {
            settings::init_at(path.clone(), cx);
            assert_eq!(settings::get(cx).proxy.url(), None);
        });
    }

    #[gpui::test]
    fn vim_insert_exit_control_saves_validates_and_disables(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        cx.update(|cx| {
            theme::init(cx);
            super::init(cx);
            settings::init_at(dir.path().join("settings.json"), cx);
        });
        let (view, visual) = cx.add_window_view(|window, cx| SettingsWindow::new(None, window, cx));
        visual.simulate_keystrokes("ctrl-f");
        visual.simulate_input("vim_insert_exit");
        let trigger = visual
            .debug_bounds("settings-choice-vim_insert_exit")
            .unwrap();
        visual.simulate_click(trigger.center(), Default::default());
        visual.simulate_input("j j");
        visual.simulate_keystrokes("enter");
        visual.update(|_, cx| {
            assert_eq!(settings::get(cx).vim_insert_exit, "j j");
            assert!(view.read(cx).number_open.is_none());
            settings::init_at(dir.path().join("settings.json"), cx);
            assert_eq!(settings::get(cx).vim_insert_exit, "j j");
        });
        let trigger = visual
            .debug_bounds("settings-choice-vim_insert_exit")
            .unwrap();
        visual.simulate_click(trigger.center(), Default::default());
        visual.simulate_input("bad-key");
        visual.simulate_keystrokes("enter");
        visual.update(|_, cx| {
            assert!(view.read(cx).number_input.read(cx).error);
            assert_eq!(settings::get(cx).vim_insert_exit, "j j");
        });
        visual.simulate_keystrokes("ctrl-a backspace enter");
        visual.update(|_, cx| {
            assert_eq!(settings::get(cx).vim_insert_exit, "");
            assert!(view.read(cx).number_open.is_none());
        });
    }

    #[gpui::test]
    fn math_prediction_controls_save_and_validate(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        cx.update(|cx| {
            theme::init(cx);
            super::init(cx);
            settings::init_at(dir.path().join("settings.json"), cx);
        });
        let (view, visual) = cx.add_window_view(|window, cx| SettingsWindow::new(None, window, cx));
        for (key, text, selector) in [
            (
                "math_prediction.enabled",
                "",
                "settings-choice-math_prediction.enabled",
            ),
            (
                "math_prediction.font_size",
                "24",
                "settings-choice-math_prediction.font_size",
            ),
            (
                "math_prediction.color",
                "#aabbcc",
                "settings-choice-math_prediction.color",
            ),
        ] {
            visual.simulate_keystrokes("ctrl-f ctrl-a");
            visual.simulate_input(key);
            let trigger = visual.debug_bounds(selector).unwrap();
            visual.simulate_click(trigger.center(), Default::default());
            if !text.is_empty() {
                visual.simulate_input(text);
                visual.simulate_keystrokes("enter");
            }
        }
        visual.update(|_, cx| {
            let preferences = &settings::get(cx).math_prediction;
            assert!(!preferences.enabled);
            assert_eq!(preferences.font_size, 24);
            assert_eq!(preferences.color_rgb(), Some(0xaabbcc));
            let saved = preferences.clone();
            settings::init_at(dir.path().join("settings.json"), cx);
            assert_eq!(settings::get(cx).math_prediction, saved);
        });
        let trigger = visual
            .debug_bounds("settings-choice-math_prediction.color")
            .unwrap();
        visual.simulate_click(trigger.center(), Default::default());
        visual.simulate_input("#wrong");
        visual.simulate_keystrokes("enter");
        visual.update(|_, cx| {
            assert!(view.read(cx).number_input.read(cx).error);
            assert_eq!(
                settings::get(cx).math_prediction.color_rgb(),
                Some(0xaabbcc)
            );
        });
        visual.simulate_keystrokes("ctrl-a");
        visual.simulate_input("auto");
        visual.simulate_keystrokes("enter");
        visual.update(|window, cx| {
            assert!(settings::get(cx).math_prediction.color.is_none());
            assert!(view.read(cx).number_open.is_none());
            window.remove_window();
        });
    }

    #[gpui::test]
    fn numeric_edits_reject_invalid_values_and_cancel_without_closing(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        cx.update(|cx| {
            theme::init(cx);
            super::init(cx);
            settings::init_at(dir.path().join("settings.json"), cx);
        });
        let (view, visual) = cx.add_window_view(|window, cx| SettingsWindow::new(None, window, cx));
        visual.simulate_input("tab_size");
        let trigger = visual.debug_bounds("settings-choice-tab_size").unwrap();
        visual.simulate_click(trigger.center(), Default::default());
        visual.simulate_input("999");
        visual.simulate_keystrokes("enter");
        visual.update(|_, cx| {
            assert_eq!(settings::get(cx).tab_size, 4);
            assert!(view.read(cx).number_input.read(cx).error);
        });
        visual.simulate_keystrokes("escape");
        visual.update(|_, cx| assert!(view.read(cx).number_open.is_none()));
        let trigger = visual.debug_bounds("settings-choice-tab_size").unwrap();
        visual.simulate_click(trigger.center(), Default::default());
        visual.simulate_input("8");
        visual.simulate_keystrokes("enter");
        let increment = visual.debug_bounds("increment-tab_size").unwrap();
        visual.simulate_click(increment.center(), Default::default());
        visual.update(|_, cx| assert_eq!(settings::get(cx).tab_size, 8));
        let decrement = visual.debug_bounds("decrement-tab_size").unwrap();
        visual.simulate_click(decrement.center(), Default::default());
        visual.update(|window, cx| {
            assert_eq!(settings::get(cx).tab_size, 7);
            window.remove_window();
        });
    }

    #[gpui::test]
    fn section_number_depth_is_editable_and_persists(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        cx.update(|cx| {
            theme::init(cx);
            super::init(cx);
            settings::init_at(path.clone(), cx);
        });
        let (view, visual) = cx.add_window_view(|window, cx| SettingsWindow::new(None, window, cx));
        visual.simulate_input("section_number_depth");
        let trigger = visual
            .debug_bounds("settings-choice-section_number_depth")
            .unwrap();
        visual.simulate_click(trigger.center(), Default::default());
        visual.simulate_input("7");
        visual.simulate_keystrokes("enter");
        visual.update(|_, cx| {
            assert_eq!(settings::get(cx).section_number_depth, 3);
            assert!(view.read(cx).number_input.read(cx).error);
        });
        visual.simulate_keystrokes("ctrl-a");
        visual.simulate_input("6");
        visual.simulate_keystrokes("enter");
        visual.update(|window, cx| {
            assert_eq!(settings::get(cx).section_number_depth, 6);
            assert!(view.read(cx).number_open.is_none());
            settings::init_at(path, cx);
            assert_eq!(settings::get(cx).section_number_depth, 6);
            window.remove_window();
        });
    }

    #[gpui::test]
    fn image_uploader_is_opt_in_and_changing_provider_resets_auto_upload(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        cx.update(|cx| {
            theme::init(cx);
            super::init(cx);
            settings::init_at(path.clone(), cx);
        });
        let (_, visual) = cx.add_window_view(|window, cx| SettingsWindow::new(None, window, cx));
        let click = |visual: &mut gpui::VisualTestContext, selector: &'static str| {
            let target = visual.debug_bounds(selector).unwrap().center();
            visual.simulate_click(target, Default::default());
        };
        visual.simulate_input("图床");
        let provider = "settings-choice-image_uploader";
        let auto = "settings-choice-image_auto_upload";
        assert!(visual.debug_bounds(auto).is_none());
        click(visual, provider);
        click(visual, "upload-custom");
        click(visual, "settings-choice-image_upload_command");
        visual.simulate_input("uploader --blog");
        visual.simulate_keystrokes("enter");
        click(visual, auto);
        visual.update(|_, cx| {
            settings::init_at(path.clone(), cx);
            assert_eq!(settings::get(cx).image_upload_command, "uploader --blog");
            assert!(settings::get(cx).image_auto_upload);
        });
        click(visual, provider);
        click(visual, "upload-picgo");
        assert!(visual.debug_bounds("settings-choice-picgo_path").is_some());
        assert!(
            visual
                .debug_bounds("settings-choice-image_upload_command")
                .is_none()
        );
        click(visual, "test-uploader");
        visual.simulate_prompt_answer(i18n::t!("common.cancel"));
        visual.update(|window, cx| {
            settings::init_at(path, cx);
            assert!(!settings::get(cx).image_auto_upload);
            assert_eq!(
                settings::get(cx).image_uploader,
                settings::ImageUploader::Picgo
            );
            window.remove_window();
        });
    }

    #[gpui::test]
    fn image_copy_mode_shows_and_retains_custom_path(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        cx.update(|cx| {
            theme::init(cx);
            super::init(cx);
            settings::init_at(path.clone(), cx);
        });
        let (view, visual) = cx.add_window_view(|window, cx| SettingsWindow::new(None, window, cx));
        visual.simulate_input("图床");
        let mode = "settings-choice-image_copy_mode";
        let custom = "settings-choice-image_custom_path";
        let click = |visual: &mut gpui::VisualTestContext, selector: &'static str| {
            let target = visual.debug_bounds(selector).unwrap().center();
            visual.simulate_click(target, Default::default());
        };
        assert!(visual.debug_bounds(custom).is_none());
        click(visual, mode);
        click(visual, "image-custom");
        click(visual, custom);
        visual.simulate_input(" ");
        visual.simulate_keystrokes("enter");
        visual.update(|_, cx| assert!(view.read(cx).number_input.read(cx).error));
        let template = "../图片/${filename}/${YYYYMMDD}";
        visual.simulate_keystrokes("ctrl-a");
        visual.simulate_input(template);
        visual.simulate_keystrokes("enter");
        click(visual, mode);
        click(visual, "image-document-assets");
        assert!(visual.debug_bounds(custom).is_none());
        visual.update(|window, cx| {
            settings::init_at(path, cx);
            assert_eq!(
                settings::get(cx).image_copy_mode,
                settings::ImageCopyMode::DocumentAssets
            );
            assert_eq!(settings::get(cx).image_custom_path, template);
            window.remove_window();
        });
    }

    #[gpui::test]
    fn markdown_content_width_is_only_shown_in_fixed_mode(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        cx.update(|cx| {
            theme::init(cx);
            super::init(cx);
            settings::init_at(path.clone(), cx);
        });
        let (view, visual) = cx.add_window_view(|window, cx| SettingsWindow::new(None, window, cx));
        visual.simulate_input("markdown content width");
        let width = "settings-choice-markdown_content_width";
        let mode = "settings-choice-markdown_content_width_mode";
        let click = |visual: &mut gpui::VisualTestContext, selector: &'static str| {
            let target = visual.debug_bounds(selector).unwrap().center();
            visual.simulate_click(target, Default::default());
        };
        click(visual, width);
        visual.simulate_input("319");
        visual.simulate_keystrokes("enter");
        visual.update(|_, cx| {
            assert_eq!(settings::get(cx).markdown_content_width, Some(900));
            assert!(view.read(cx).number_input.read(cx).error);
        });
        visual.simulate_keystrokes("ctrl-a");
        visual.simulate_input("675");
        visual.simulate_keystrokes("enter");
        visual.update(|_, cx| {
            settings::init_at(path.clone(), cx);
            assert_eq!(settings::get(cx).markdown_content_width, Some(675));
            assert!(view.read(cx).number_open.is_none());
        });

        click(visual, mode);
        click(visual, "markdown-follow-window");
        assert!(visual.debug_bounds(width).is_none());
        assert!(
            visual
                .debug_bounds("settings-label-markdown_content_width")
                .is_none()
        );
        visual.update(|_, cx| {
            settings::init_at(path.clone(), cx);
            assert_eq!(settings::get(cx).markdown_content_width, None);
        });

        click(visual, mode);
        visual.simulate_keystrokes("down enter");
        assert!(visual.debug_bounds(width).is_some());
        visual.update(|window, cx| {
            settings::init_at(path, cx);
            assert_eq!(settings::get(cx).markdown_content_width, Some(900));
            window.remove_window();
        });
    }

    #[gpui::test]
    fn font_search_supports_empty_results_keyboard_selection_and_escape(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        cx.update(|cx| {
            theme::init(cx);
            super::init(cx);
            settings::init_at(dir.path().join("settings.json"), cx);
        });
        let (view, visual) = cx.add_window_view(|window, cx| {
            let mut view = SettingsWindow::new(None, window, cx);
            view.font_names = vec![
                "Test Sans".into(),
                "Test Mono A".into(),
                "Test Mono B".into(),
            ];
            view
        });
        visual.simulate_input("buffer_font_family");
        let trigger = visual
            .debug_bounds("settings-choice-buffer_font_family")
            .unwrap();
        visual.simulate_click(trigger.center(), Default::default());
        visual.simulate_input("no-such-font");
        visual.simulate_keystrokes("ctrl-n end ctrl-p enter");
        visual.update(|_, cx| assert_eq!(view.read(cx).options_open, Some(Field::BufferFont)));
        visual.simulate_keystrokes("ctrl-a");
        visual.simulate_input("MONO");
        assert!(visual.debug_bounds("buffer_font_family-0").is_none());
        assert!(visual.debug_bounds("buffer_font_family-1").is_some());
        visual.simulate_keystrokes("ctrl-p enter");
        visual.update(|_, cx| {
            assert_eq!(
                settings::get(cx).typography.buffer_font_family,
                "Test Mono B"
            );
            assert!(view.read(cx).options_open.is_none());
        });
        let trigger = visual
            .debug_bounds("settings-choice-buffer_font_family")
            .unwrap();
        visual.simulate_click(trigger.center(), Default::default());
        assert!(visual.debug_bounds("buffer_font_family-0").is_some());
        visual.simulate_keystrokes("escape");
        visual.update(|window, cx| {
            assert!(view.read(cx).options_open.is_none());
            window.remove_window();
        });
    }

    #[gpui::test]
    fn all_fields_can_be_changed_independently_and_persisted(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        cx.update(|cx| {
            theme::init(cx);
            settings::init_at(path.clone(), cx);
        });
        let (view, visual) = cx.add_window_view(|window, cx| SettingsWindow::new(None, window, cx));
        visual.draw(point(px(0.), px(0.)), size(px(900.), px(750.)), |_, _| {
            view.clone().into_any_element()
        });
        for (field, index, selector) in [
            (Field::VimMode, 1, "settings-choice-vim_mode"),
            (Field::AutoUpdate, 0, "settings-choice-auto_update"),
            (Field::UpdateSource, 2, "settings-choice-update_source"),
            (
                Field::StickyNoteVimMode,
                1,
                "settings-choice-sticky_note_vim_mode",
            ),
            (
                Field::CodeIndentStyle,
                1,
                "settings-choice-code_indent_style",
            ),
            (Field::TabSize, 1, "settings-choice-tab_size"),
            (Field::CursorBlink, 0, "settings-choice-cursor_blink"),
            (
                Field::ToolbarShortcutHints,
                0,
                "settings-choice-toolbar_shortcut_hints",
            ),
            (
                Field::CursorAnimation,
                0,
                "settings-choice-cursor_animation",
            ),
            (Field::SourceMode, 0, "settings-choice-source_mode"),
            (
                Field::StickyNoteMarkdown,
                0,
                "settings-choice-sticky_note_markdown",
            ),
            (Field::Theme, 1, "settings-choice-theme"),
            (Field::CardLayout, 0, "settings-choice-card_layout"),
            (
                Field::TableVerticalBorders,
                0,
                "settings-choice-table_vertical_borders",
            ),
        ] {
            visual.update(|window, cx| {
                window.focus(&view.read(cx).search.read(cx).focus.clone(), cx)
            });
            visual.simulate_keystrokes("ctrl-a");
            visual.simulate_input(field.key());
            let trigger = visual.debug_bounds(selector).unwrap();
            visual.simulate_click(trigger.center(), Default::default());
            if field.is_number() {
                visual.simulate_input("2");
                visual.simulate_keystrokes("enter");
            } else if !field.is_switch() {
                let option = visual
                    .debug_bounds(match field {
                        Field::CodeIndentStyle => "code-indent-tab",
                        Field::Theme => "theme-light",
                        Field::UpdateSource => "update-source-gitcode",
                        _ => unreachable!(),
                    })
                    .unwrap();
                visual.simulate_click(option.center(), Default::default());
            }
            visual.update(|_, cx| {
                assert_eq!(
                    field.selected(settings::get(cx), &[], theme::theme(cx).markdown),
                    index,
                    "{field:?}"
                );
                assert!(settings::error(cx).is_none());
            });
        }
        visual.update(|window, cx| {
            settings::init_at(path, cx);
            let value = settings::get(cx);
            assert!(value.vim_mode && value.source_mode);
            assert!(!value.auto_update);
            assert_eq!(value.update_source, settings::UpdateSource::GitCode);
            assert!(!value.sticky_note_markdown);
            assert!(value.sticky_note_vim_mode);
            assert_eq!(value.tab_size, 2);
            assert_eq!(value.code_indent_style, settings::CodeIndentStyle::Tab);
            assert!(!value.cursor_blink && !value.cursor_animation);
            assert!(!value.toolbar_shortcut_hints);
            assert!(!value.table_vertical_borders);
            assert_eq!(value.theme, settings::Appearance::Light);
            window.remove_window();
        });
    }

    #[gpui::test]
    fn number_stepper_fits_inside_a_small_settings_window(cx: &mut TestAppContext) {
        cx.update(theme::init);
        let (view, visual) = cx.add_window_view(|window, cx| SettingsWindow::new(None, window, cx));
        visual.simulate_resize(size(px(626.), px(320.)));
        visual.draw(point(px(0.), px(0.)), size(px(626.), px(320.)), |_, _| {
            view.clone().into_any_element()
        });
        visual.simulate_input("tab_size");
        let trigger = visual.debug_bounds("settings-choice-tab_size").unwrap();
        visual.simulate_click(trigger.center(), Default::default());
        let first = visual.debug_bounds("decrement-tab_size").unwrap();
        let last = visual.debug_bounds("increment-tab_size").unwrap();
        assert!(first.top() >= px(8.));
        assert!(last.bottom() <= px(312.));
        assert!(first.left() >= px(8.) && last.right() <= px(618.));
        visual.update(|window, _| window.remove_window());
    }

    #[gpui::test]
    fn typography_controls_save_fonts_sizes_and_line_height(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        cx.update(|cx| {
            theme::init(cx);
            settings::init_at(dir.path().join("settings.json"), cx);
        });
        let (view, visual) = cx.add_window_view(|window, cx| {
            let mut view = SettingsWindow::new(None, window, cx);
            view.font_names = vec!["DejaVu Sans".into(), "DejaVu Sans Mono".into()];
            view
        });
        visual.draw(point(px(0.), px(0.)), size(px(900.), px(750.)), |_, _| {
            view.clone().into_any_element()
        });
        for (key, trigger, option, index) in [
            (
                "buffer_font_family",
                "settings-choice-buffer_font_family",
                "buffer_font_family-1",
                1,
            ),
            (
                "code_font_family",
                "settings-choice-code_font_family",
                "code_font_family-1",
                0,
            ),
            (
                "buffer_font_size",
                "settings-choice-buffer_font_size",
                "buffer_font_size-24",
                14,
            ),
            (
                "code_font_size",
                "settings-choice-code_font_size",
                "code_font_size-20",
                10,
            ),
            (
                "line_height",
                "settings-choice-line_height",
                "line_height-48",
                32,
            ),
        ] {
            visual.simulate_keystrokes("ctrl-a");
            visual.simulate_input(key);
            let trigger = visual.debug_bounds(trigger).unwrap();
            visual.simulate_click(trigger.center(), Default::default());
            if key.ends_with("family") {
                visual.simulate_input(if index == 1 { "MONO" } else { "sans" });
                let option = visual.debug_bounds(option).unwrap();
                visual.simulate_click(option.center(), Default::default());
            } else {
                visual.simulate_input(option.rsplit('-').next().unwrap());
                visual.simulate_keystrokes("enter");
            }
            visual.update(|_, cx| assert!(settings::error(cx).is_none()));
        }
        visual.update(|window, cx| {
            let typography = &settings::get(cx).typography;
            assert_eq!(typography.buffer_font_family, "DejaVu Sans Mono");
            assert_eq!(typography.code_font_family.as_deref(), Some("DejaVu Sans"));
            assert_eq!(typography.buffer_font_size, 24);
            assert_eq!(typography.code_font_size, 20);
            assert_eq!(theme::theme(cx).markdown.line_height, 48);
            window.remove_window();
        });
    }

    #[gpui::test]
    fn interface_zoom_updates_geometry_and_can_reset_in_small_windows(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        cx.update(|cx| {
            theme::init(cx);
            super::init(cx);
            settings::init_at(dir.path().join("settings.json"), cx);
        });
        let (view, visual) = cx.add_window_view(|window, cx| SettingsWindow::new(None, window, cx));
        visual.simulate_input("ui_scale");
        let old = visual.debug_bounds("settings-choice-ui_scale").unwrap();
        let dpi = visual.update(|window, _| window.scale_factor());
        visual.simulate_click(old.center(), Default::default());
        visual.simulate_input("150");
        visual.simulate_keystrokes("enter");
        visual.update(|window, cx| {
            assert_eq!(settings::get(cx).interface.ui_scale, 150);
            assert_eq!(window.scale_factor(), dpi);
        });
        let enlarged = visual.debug_bounds("settings-choice-ui_scale").unwrap();
        assert!(enlarged.size.height > old.size.height * 1.4);
        visual.update(|_, cx| {
            settings::update(cx, |value| {
                value.interface.ui_font_size = 24;
                value.interface.ui_scale = 200;
            })
        });
        visual.simulate_resize(size(px(626.), px(320.)));
        visual.run_until_parked();
        visual.update(|window, cx| {
            assert_eq!(window.scale_factor(), dpi);
            assert!(view.read(cx).page == Page::Appearance);
        });
        visual.simulate_keystrokes("ctrl-0");
        visual.update(|window, cx| {
            assert_eq!(settings::get(cx).interface, settings::Interface::default());
            assert_eq!(window.scale_factor(), dpi);
            window.remove_window();
        });
    }

    #[test]
    fn centered_on_parent_including_negative_monitor_coordinates() {
        for origin in [point(px(100.), px(60.)), point(px(-1800.), px(100.))] {
            let parent = Bounds::new(origin, size(px(1200.), px(900.)));
            let bounds = centered_bounds(parent, None);
            assert_eq!(bounds.center(), parent.center());
            assert_eq!(bounds.size, size(px(900.), px(750.)));
        }
    }

    #[test]
    fn centering_keeps_the_window_inside_the_source_displays_work_area() {
        let visible = Bounds::new(point(px(-1920.), px(40.)), size(px(1920.), px(1000.)));
        let parent = Bounds::new(point(px(-200.), px(900.)), size(px(480.), px(320.)));
        let bounds = centered_bounds(parent, Some(visible));
        assert_eq!(bounds.right(), visible.right());
        assert_eq!(bounds.bottom(), visible.bottom());
        let small = Bounds::new(point(px(100.), px(30.)), size(px(800.), px(600.)));
        assert_eq!(centered_bounds(parent, Some(small)), small);
    }

    #[gpui::test]
    fn general_opens_first_and_editor_starts_with_modes_and_fonts(cx: &mut TestAppContext) {
        use settings::PreviewEditTrigger::{Caret, DoubleClick, Enter, VimI};

        cx.update(theme::init);
        let (view, visual) = cx.add_window_view(|window, cx| SettingsWindow::new(None, window, cx));
        visual.simulate_resize(size(px(900.), px(750.)));
        let general = visual.debug_bounds("settings-nav-general").unwrap();
        let appearance = visual.debug_bounds("settings-nav-appearance").unwrap();
        assert!(general.bottom() <= appearance.top());
        assert!(visual.debug_bounds("settings-nav-network").is_none());
        assert!(visual.debug_bounds("settings-nav-typography").is_none());
        visual.update(|_, cx| {
            assert!(view.read(cx).page == Page::General);
            for query in ["general", "通用"] {
                assert!(Page::General.matching_fields(query, cx).eq([
                    Field::AutoUpdate,
                    Field::UpdateSource,
                    Field::Proxy,
                ]));
            }
        });

        click_nav(visual, "settings-nav-editor");
        let fonts = [
            Field::BufferFont,
            Field::BufferSize,
            Field::CodeFont,
            Field::CodeSize,
            Field::MermaidFont,
            Field::SvgFont,
            Field::PdfFont,
        ];
        visual.update(|window, cx| {
            let page = view.read(cx).page;
            assert!(page == Page::Editor);
            let mut fields = page.matching_fields("", cx);
            for field in [
                Field::SourceMode,
                Field::VimMode,
                Field::VimInsertExit,
                Field::StickyNoteVimMode,
            ]
            .into_iter()
            .chain(fonts)
            {
                assert_eq!(fields.next(), Some(field));
            }
            let mut triggers =
                fields.skip_while(|field| !matches!(field, Field::PreviewTrigger(_)));
            for trigger in [Caret, VimI, Enter, DoubleClick] {
                assert_eq!(triggers.next(), Some(Field::PreviewTrigger(trigger)));
            }
            for query in ["editor typography", "编辑器 排版"] {
                assert!(page.matching_fields(query, cx).eq(fonts));
            }
            window.remove_window();
        });
    }

    #[gpui::test]
    fn sidebar_search_filters_pages_and_content_stays_beside_nav(cx: &mut TestAppContext) {
        cx.update(theme::init);
        let (view, visual) = cx.add_window_view(|window, cx| SettingsWindow::new(None, window, cx));
        visual.draw(point(px(0.), px(0.)), size(px(900.), px(750.)), |_, _| {
            view.clone().into_any_element()
        });
        let sidebar = visual.debug_bounds("settings-sidebar").unwrap();
        let content = visual.debug_bounds("settings-content").unwrap();
        assert_eq!(sidebar.size.width, px(SIDEBAR_WIDTH));
        assert_eq!(sidebar.right(), content.left());
        visual.simulate_input("source_mode");
        visual.update(|_, cx| {
            assert!(view.read(cx).page == Page::Editor);
            assert!(!Page::Appearance.matches(&view.read(cx).query(cx), cx));
        });
        visual.simulate_keystrokes("ctrl-a");
        visual.simulate_input("no-such-setting");
        visual.update(|_, cx| {
            assert!(
                Page::ALL
                    .into_iter()
                    .all(|page| !page.matches(&view.read(cx).query(cx), cx))
            );
        });
        visual.simulate_keystrokes("ctrl-a");
        visual.simulate_input("主题");
        let trigger = visual.debug_bounds("settings-choice-theme").unwrap();
        visual.simulate_click(trigger.center(), Default::default());
        let option = visual.debug_bounds("theme-light").unwrap();
        visual.simulate_click(option.center(), Default::default());
        visual.update(|window, cx| {
            assert!(view.read(cx).page == Page::Appearance);
            assert!(view.read(cx).options_open.is_none());
            assert!(view.read(cx).search.read(cx).focus.is_focused(window));
            window.remove_window();
        });
    }

    #[gpui::test]
    fn simultaneous_settings_requests_share_one_window(cx: &mut TestAppContext) {
        cx.update(theme::init);
        let first = cx.add_window(|_, _| gpui::Empty);
        let last = cx.add_window(|_, _| gpui::Empty);
        for caller in [first, last] {
            caller.update(cx, |_, window, cx| open(window, cx)).unwrap();
        }
        cx.run_until_parked();
        cx.read(|cx| {
            assert_eq!(cx.windows().len(), 3);
            let settings = cx
                .windows()
                .into_iter()
                .find_map(|w| w.downcast::<SettingsWindow>())
                .unwrap();
            assert_eq!(
                settings.entity(cx).unwrap().read(cx).original,
                Some(last.into())
            );
        });
    }

    #[gpui::test]
    fn settings_survives_original_workspace_closing(cx: &mut TestAppContext) {
        let original = cx.add_window(|window, cx| {
            theme::init(cx);
            open(window, cx);
            gpui::Empty
        });
        cx.run_until_parked();
        original
            .update(cx, |_, window, _| window.remove_window())
            .unwrap();
        let settings = cx.read(|cx| {
            assert_eq!(cx.windows().len(), 1);
            cx.windows()[0].downcast::<SettingsWindow>().unwrap()
        });
        settings
            .update(cx, |this, window, cx| {
                this.close(&CloseSettings, window, cx)
            })
            .unwrap();
        cx.run_until_parked();
        cx.read(|cx| assert!(cx.windows().is_empty()));
    }
}
