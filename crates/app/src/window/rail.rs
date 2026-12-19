//! The 64 px rail down the left: one icon per tab, a bar that slides to the lit one, Settings at the bottom.

use crate::{AppCx, Msg, NavMsg, NavStack, Route, Tab};
use engine::{El, Motion, Side, Ui, col, div, icon, id_at, row, sub};

pub const RAIL_ITEMS: [(Tab, &str, Option<&str>); 5] = [
    (Tab::Home, "Home", Some("C 1")),
    (Tab::Search, "Search", Some("C K")),
    (Tab::Library, "Library", Some("C 3")),
    (Tab::Radio, "Radio", None),
    (Tab::Settings, "Settings", Some("C ,")),
];

const ICONS: [&str; 5] = ["home", "search", "library", "radio", "settings"];
const TOP: f32 = 52.0;

/// The tab the bar sits on.
pub fn rail_lit(nav: &NavStack) -> Tab {
    nav.page()
}

pub fn view<'a>(ui: &mut Ui, cx: &mut AppCx<'a, '_>) -> El<'a> {
    // the rail lies under Now playing
    if *cx.nav.current() == Route::NowPlaying {
        return div();
    }
    let th = *ui.theme();
    let lit = rail_lit(&cx.state.nav);
    let mut rail = col()
        .absolute()
        .left(0.0)
        .top(TOP)
        .bottom(0.0)
        .w(64.0)
        .align_center()
        .pad(30.0, 0.0, 18.0, 0.0)
        .gap(6.0);
    for (i, (tab, tip, keys)) in RAIL_ITEMS.iter().enumerate() {
        let item_id = id_at("rail.item", i);
        let on = ui.hovered(item_id) || *tab == lit;
        let tween = Motion::small(ui.reduce_motion());
        let color = ui.anim_color(sub(item_id, 0x43), if on { th.ink } else { th.ink(0.4) }, tween);
        if ui.clicked(item_id) {
            cx.msg(Msg::Nav(NavMsg::Tab(NavStack::root_of(*tab))));
        }
        if i == RAIL_ITEMS.len() - 1 {
            rail = rail.child(div().grow(1.0));
        }
        rail = rail.child(
            row()
                .id(item_id)
                .size(40.0, 40.0)
                .no_shrink()
                .align_center()
                .justify_center()
                .role(engine::Role::Button)
                .label(*tip)
                .tooltip(tip, *keys, Side::Right)
                .child(icon(ICONS[i], 20.0, color)),
        );
    }
    // the bar's y comes from last frame's item box; the first frame guesses the stacked spot
    let at = RAIL_ITEMS.iter().position(|(t, ..)| *t == lit);
    let bar = at.map(|i| {
        let y = ui
            .rect(id_at("rail.item", i))
            .map_or(30.0 + 46.0 * i as f32, |r| r.y - TOP)
            + 12.0;
        let tween = Motion::moving(ui.reduce_motion());
        let y = ui.anim(engine::id("rail.bar"), y, tween);
        div().absolute().left(0.0).top(y).w(2.0).h(16.0).radius(1.0).bg(th.ink)
    });
    rail.child_opt(bar)
}
