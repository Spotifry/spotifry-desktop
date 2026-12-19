use engine::{Cursor, El, Id, Role, Ui, col, div, icon, row, sub};

const GAP: f32 = 18.0;
const ARROW: f32 = 44.0;

fn arrow<'a>(ui: &mut Ui, id: Id, glyph: &'static str, label: &'static str, at_left: bool) -> El<'a> {
    let th = *ui.theme();
    let bg = th.bg.with_alpha(if ui.hovered(id) { 1.0 } else { 0.82 });
    let button = row()
        .id(id)
        .size(ARROW, ARROW)
        .no_shrink()
        .justify_center()
        .circle()
        .bg(bg)
        .cursor(Cursor::Pointer)
        .role(Role::Button)
        .label(label)
        .child(icon(glyph, 20.0, th.ink));
    let slot = col().absolute().top(0.0).bottom(0.0).justify_center();
    if at_left { slot.left(0.0) } else { slot.right(0.0) }.child(button)
}

/// Items side by side, 18 apart, that scroll sideways. A round arrow shows at an end only when the row can go that way,
/// and a click moves 80% of the width. Shift with the wheel scrolls it too (the engine does that).
pub fn shelf<'a>(ui: &mut Ui, id: Id, items: Vec<El<'a>>) -> El<'a> {
    let (scroll, inner, left, right) = (sub(id, 1), sub(id, 2), sub(id, 3), sub(id, 4));
    let view = ui.rect(scroll).map_or(0.0, |r| r.w);
    let content = ui.rect(inner).map_or(0.0, |r| r.w);
    let at = ui.scroll_offset(scroll).0;
    if ui.clicked(left) {
        ui.scroll_to(scroll, (at - 0.8 * view).max(0.0), true);
    }
    if ui.clicked(right) {
        ui.scroll_to(scroll, (at + 0.8 * view).min(content - view).max(0.0), true);
    }
    let can_left = at > 0.5;
    let can_right = content - view - at > 0.5;
    let strip = row()
        .w_full()
        .scroll_x(scroll)
        .no_scrollbar()
        .child(row().passive(inner).gap(GAP).no_shrink().children(items));
    div()
        .w_full()
        .child(strip)
        .child_if(can_left, || arrow(ui, left, "back", "Scroll left", true))
        .child_if(can_right, || arrow(ui, right, "chevron", "Scroll right", false))
}
