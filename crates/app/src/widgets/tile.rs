use super::cover;
use engine::{Cursor, El, Id, Role, TextStyle, Ui, col, text};

const WIDTH: f32 = 160.0;

/// A square cover over a title and a grey line; the bool is "clicked this frame".
pub fn tile<'a>(ui: &mut Ui, id: Id, art: Option<&str>, title: &'a str, line: &'a str) -> (El<'a>, bool) {
    let th = *ui.theme();
    let el = col()
        .id(id)
        .w(WIDTH)
        .no_shrink()
        .gap(8.0)
        .cursor(Cursor::Pointer)
        .role(Role::Button)
        .label(title)
        .child(cover(ui, art, WIDTH, 10.0, true))
        .child(text(title, TextStyle::albert(14.0, 600).color(th.ink).lines(1)))
        .child(text(line, TextStyle::albert(13.0, 400).color(th.ink(0.5)).lines(1)));
    (el, ui.clicked(id))
}
