use engine::{Cursor, El, Id, Motion, Role, TextStyle, Ui, icon, row, sub, text};

/// An icon and a label that light up under the pointer ("Play all", "Shuffle"); read the click with `ui.clicked(id)`.
/// `primary` stays at full ink.
pub fn text_action<'a>(ui: &mut Ui, id: Id, glyph: Option<&'static str>, label: &'a str, primary: bool) -> El<'a> {
    let th = *ui.theme();
    let lit = primary || ui.hovered(id);
    let tween = Motion::small(ui.reduce_motion());
    let color = ui.anim_color(sub(id, 0x43), if lit { th.ink } else { th.ink(0.7) }, tween);
    row()
        .id(id)
        .gap(8.0)
        .align_center()
        .no_shrink()
        .cursor(Cursor::Pointer)
        .role(Role::Button)
        .label(label)
        .child_opt(glyph.map(|g| icon(g, 17.0, color)))
        .child(text(label, TextStyle::albert(14.0, 600).color(color).lines(1)))
}
