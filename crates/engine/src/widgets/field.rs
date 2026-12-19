// a text field: one line, or wrapping up to N lines; the caller draws the box around it

use crate::gfx::Rect;
use crate::text::TextStyle;
use crate::ui::edit::{CARET_W, Editor};
use crate::ui::{Cursor, El, Id, Role, Ui, paint};

pub struct FieldOpts<'a> {
    pub placeholder: &'a str,
    // the text's look; style.color is the text colour, the placeholder is drawn at theme.ink(0.38)
    pub style: TextStyle,
    // in characters; typed or pasted text past it is cut
    pub max_len: usize,
    pub digits_only: bool,
    // one dot per character, and Copy and Cut do nothing (bot token)
    pub secret: bool,
    // wraps and grows to at most this many lines, then scrolls
    pub multi_line: Option<usize>,
    // takes the keyboard the first frame it shows
    pub autofocus: bool,
}

impl Default for FieldOpts<'_> {
    fn default() -> Self {
        Self {
            placeholder: "",
            style: TextStyle::albert(17.0, 500),
            max_len: usize::MAX,
            digits_only: false,
            secret: false,
            multi_line: None,
            autofocus: false,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FieldOut {
    pub changed: bool,
    // Enter
    pub submitted: bool,
    // Esc, which also leaves the field
    pub cancelled: bool,
}

pub fn text_field<'a>(ui: &mut Ui, id: Id, value: &mut String, opts: FieldOpts<'_>) -> (El<'a>, FieldOut) {
    ui.text_field(id);
    if let Some(typed) = ui.a11y_text(id) {
        *value = typed;
    }
    let mut ed = std::mem::take(ui.memory::<Editor>(id));
    if opts.autofocus && !ed.autofocused {
        ed.autofocused = true;
        ui.focus(id);
    }
    if ui.take_select_all(id) {
        (ed.anchor, ed.caret) = (0, value.len());
    }
    let v = ui.field_frame(id, &mut ed, value, &opts);
    *ui.memory::<Editor>(id) = ed;

    let placeholder = v.shown.is_empty().then(|| opts.placeholder.to_string());
    let single = opts.multi_line.is_none();
    let (style, text, (sx, sy)) = (v.style, v.shown, v.scroll);
    let (caret, selection, preedit) = (v.caret, v.selection, v.preedit);
    let el = paint(move |p, r| {
        let (x, y) = (r.x - sx, r.y - sy);
        if let Some(ph) = placeholder.filter(|ph| !ph.is_empty()) {
            let mut ph_style = style.clone().color(p.theme.ink(0.38));
            if single {
                ph_style = ph_style.lines(1).wrap(r.w);
            }
            p.scene.text(p.text, &ph, r.x, r.y, &ph_style);
        }
        if let Some(sel) = selection {
            let fill = p.theme.accent.mul_alpha(0.35);
            for b in p.text.selection(&text, &style, sel) {
                p.scene.fill(b.translate(x, y), 0.0, fill);
            }
        }
        p.scene.text(p.text, &text, x, y, &style);
        if let Some(pre) = preedit {
            for b in p.text.selection(&text, &style, pre) {
                p.scene
                    .fill(Rect::new(b.x + x, b.bottom() + y - 2.0, b.w, 1.0), 0.0, style.color);
            }
        }
        if let Some(c) = caret {
            let c = p.text.caret(&text, &style, c);
            p.scene
                .fill(Rect::new(c.x + x, c.y + y, CARET_W, c.h), 0.0, p.theme.accent);
        }
    })
    .id(id)
    .cursor(Cursor::Text)
    .w_full()
    .h(v.height)
    .clip()
    .role(Role::TextInput)
    .label(opts.placeholder.to_string());
    let el = if opts.secret { el } else { el.value(value.clone()) };
    (el, v.out)
}
