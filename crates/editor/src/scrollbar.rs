#[derive(Default)]
pub(crate) struct Visibility {
    pub recent: bool,
    pub hovered: bool,
    pub hide_task: Option<gpui::Task<()>>,
    pub anchor: Option<(usize, usize, f32)>,
}
