// the widget gallery: every page of the engine's pieces drawn with made-up pictures, the visual check for the pages
// built on it. `--page <name>` (drawing, effects, text, images, layout, lists, fields, controls, overlays, dialog, window),
// `--snapshot out.png [--size 1280x800] [--scale 1.5]` draws headless and saves, `--bench <frames>` times the
// lists page, `--idle-check` checks that a settled window draws nothing; `--software`, `--reduce-motion`

use engine::Track::{Auto, Fr, Px};
use engine::widgets::{
    DialogButton, FieldOpts, SliderLook, Tone, button, chip, colour_picker, dialog, icon_button, kbd, link,
    menu_divider, menu_item, menu_note, menu_panel, progress_ring, round_button, segmented, slider, spinner, switch,
    text_field, tick,
};
use engine::{
    Anchor, App, Backdrop, Chrome, Color, El, Fetcher, Fit, Glow, GpuPrefs, Img, Mask, Motion, Overlay, Path,
    PathStyle, Rect, RunOptions, Shadow, Span, TextStyle, Ui, VirtualList, WindowCtl, WindowOptions, col, div, icon,
    id, id_at, image, marquee, paint, row, spans, text,
};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

// pictures come from files on disk here; the real app fetches over the network too
struct Files;

impl Fetcher for Files {
    fn fetch(&self, source: &str) -> Result<Vec<u8>, String> {
        std::fs::read(source.strip_prefix("file://").unwrap_or(source)).map_err(|e| e.to_string())
    }
}

// a diagonal two-colour picture standing in for a cover
fn picture(ui: &mut Ui, i: usize) -> Option<Img> {
    const N: u32 = 64;
    let hue = |k: usize| engine::color::from_hsv((k * 47 % 360) as f32, 0.55, 0.75);
    let (a, b) = (hue(i), hue(i + 3));
    let rgba = (0..N * N)
        .flat_map(|p| {
            let t = ((p % N) + (p / N)) as f32 / (2 * N - 2) as f32;
            let [r, g, bl] = a.lerp(b, t).to_rgb8();
            [r, g, bl, 255]
        })
        .collect();
    ui.images.put_rgba(&format!("gallery-{i}"), N, N, rgba)
}

fn ink(ui: &Ui, a: f32) -> Color {
    ui.theme().ink(a)
}

fn title_bar<'a>(ui: &mut Ui, chrome: Chrome) -> El<'a> {
    let controls = row()
        .gap(4.0)
        .ml_auto()
        .children(["win-min", "win-max", "win-close"].into_iter().map(|name| {
            div()
                .id(id(name))
                .size(30.0, 30.0)
                .align_center()
                .justify_center()
                .child(icon(name, 18.0, ink(ui, 0.55)))
        }));
    row()
        .absolute()
        .left(0.0)
        .right(0.0)
        .top(0.0)
        .h(chrome.bar_height)
        .pad(0.0, 16.0, 0.0, 22.0 + chrome.left_inset)
        .z(5)
        .drag_window()
        .child(text(
            "Spotifry",
            TextStyle::manrope(15.0, 800).tracking(-0.02).color(ink(ui, 0.9)),
        ))
        .child_if(chrome.own_controls, || controls)
}

fn rail<'a>(ui: &mut Ui) -> El<'a> {
    let item = |ui: &mut Ui, name: &'static str, on: bool| {
        div()
            .id(id(name))
            .size(40.0, 40.0)
            .align_center()
            .justify_center()
            .child_if(on, || {
                div()
                    .absolute()
                    .left(-12.0)
                    .top(12.0)
                    .bottom(12.0)
                    .w(2.0)
                    .radius(1.0)
                    .bg(ui.theme().ink)
            })
            .child(icon(name, 20.0, ink(ui, if on { 1.0 } else { 0.4 })))
    };
    col()
        .absolute()
        .left(0.0)
        .top(52.0)
        .bottom(0.0)
        .w(64.0)
        .align_center()
        .gap(6.0)
        .pad(30.0, 0.0, 0.0, 0.0)
        .z(4)
        .child(item(ui, "home", true))
        .child(item(ui, "search", false))
        .child(item(ui, "library", false))
        .child(item(ui, "radio", false))
        .child(item(ui, "settings", false).margin(0.0, 0.0, 18.0, 0.0).mt_auto())
}

fn section<'a>(ui: &Ui, title: &'a str) -> El<'a> {
    row().margin(64.0, 0.0, 18.0, 0.0).child(text(
        title,
        TextStyle::manrope(20.0, 700).tracking(-0.03).color(ui.theme().ink),
    ))
}

fn mixes<'a>(ui: &mut Ui, names: &[(&'a str, &'a str)]) -> El<'a> {
    let mut grid = div().grid(&[Fr(1.0); 5]).gap(28.0);
    for (i, &(title, sub)) in names.iter().enumerate() {
        let pic = picture(ui, i);
        grid = grid.child(
            col()
                .id(id_at("mix", i))
                .child(
                    div()
                        .aspect(1.0)
                        .child(image(pic, Fit::Cover).w_full().h_full().radius(6.0)),
                )
                .child(text(title, TextStyle::albert(14.0, 600).color(ui.theme().ink)).margin(14.0, 0.0, 0.0, 0.0))
                // the mockup's bare span sits on its div's 16 px line: 19 tall, baseline 15 down
                .child(text(sub, TextStyle::albert(12.0, 400).color(ink(ui, 0.5))).pad(4.0, 0.0, 1.0, 0.0)),
        );
    }
    grid
}

fn list<'a>(ui: &mut Ui) -> El<'a> {
    let songs = [
        ("Kerala", "Bonobo", "4:15"),
        ("Everything In Its Right Place", "Radiohead", "4:11"),
        ("Nights", "Frank Ocean", "5:07"),
        ("Alright", "Kendrick Lamar", "3:39"),
    ];
    let mut grid = div().grid(&[Fr(1.0), Fr(1.0)]).gap_xy(0.0, 56.0);
    for (i, (title, artist, time)) in songs.into_iter().enumerate() {
        let pic = picture(ui, 20 + i);
        grid = grid.child(
            div()
                .id(id_at("song", i))
                .grid(&[Px(40.0), Fr(1.0), Auto])
                .gap(14.0)
                .align_center()
                .py(10.0)
                .child(image(pic, Fit::Cover).size(40.0, 40.0).radius(4.0))
                .child(
                    col()
                        .child(text(title, TextStyle::albert(14.0, 600).color(ui.theme().ink)))
                        .child(text(artist, TextStyle::albert(12.0, 400).color(ink(ui, 0.5)))),
                )
                .child(text(time, TextStyle::albert(12.0, 400).tabular().color(ink(ui, 0.4)))),
        );
    }
    grid
}

fn page<'a>(ui: &mut Ui) -> El<'a> {
    let hero = row()
        .align_end()
        .gap(40.0)
        .margin(26.0, 0.0, 0.0, 0.0)
        .child(
            image(picture(ui, 12), Fit::Cover)
                .size(232.0, 232.0)
                .no_shrink()
                .radius(8.0)
                .shadow(Shadow::css(0.0, 30.0, 70.0, Color::BLACK.with_alpha(0.45))),
        )
        .child(
            col()
                .child(text(
                    "Playing now · from Your evenings",
                    TextStyle::albert(13.0, 400).tracking(0.01).color(ink(ui, 0.6)),
                ))
                .child(
                    text(
                        "Love Galore",
                        TextStyle::manrope(76.0, 700)
                            .tracking(-0.03)
                            .line_height(0.95)
                            .color(ui.theme().ink),
                    )
                    .margin(12.0, 0.0, 14.0, 0.0),
                )
                .child(text("SZA · Ctrl", TextStyle::albert(17.0, 400).color(ink(ui, 0.75))))
                .child(
                    row().gap(26.0).margin(30.0, 0.0, 0.0, 0.0).child(
                        div()
                            .id(id("go"))
                            .size(48.0, 48.0)
                            .circle()
                            .bg(ui.theme().accent)
                            .align_center()
                            .justify_center()
                            .child(icon("pause", 20.0, ui.theme().on_accent)),
                    ),
                ),
        );
    col()
        .absolute()
        .left(64.0)
        .top(0.0)
        .right(0.0)
        .bottom(0.0)
        // right is 72 plus the 10 px thin scrollbar the mockup's page shows
        .pad(96.0, 82.0, 110.0, 56.0)
        .clip()
        .z(3)
        .child(text("Good evening", TextStyle::albert(14.0, 400).color(ink(ui, 0.6))))
        .child(hero)
        .child(section(ui, "Keep listening"))
        .child(mixes(
            ui,
            &[
                ("Your evenings", "6 pm to 10 pm"),
                ("Late nights", "10 pm to 2 am"),
                ("Mix from Love Galore", "then similar songs"),
                ("Your mornings", "6 am to 12 pm"),
                ("Your afternoons", "12 pm to 6 pm"),
            ],
        ))
        .child(section(ui, "Recently played"))
        .child(list(ui))
}

fn layout_page<'a>(ui: &mut Ui, chrome: Chrome) -> El<'a> {
    // one colour from the cover, washed down from the top
    let wash = div().absolute().left(0.0).right(0.0).top(0.0).h(560.0).gradient(
        180.0,
        &[
            (0.0, Color::rgba8(100, 104, 87, 0.55)),
            (0.55, Color::rgba8(100, 104, 87, 0.18)),
            (1.0, Color::rgba8(8, 9, 11, 0.0)),
        ],
    );
    div()
        .w_full()
        .h_full()
        .child(wash)
        .child(rail(ui))
        .child(page(ui))
        .child(title_bar(ui, chrome))
}

fn shelf<'a>(ui: &mut Ui) -> El<'a> {
    let mut shelf = row()
        .scroll_x(id("shelf"))
        .gap(20.0)
        .margin(0.0, 0.0, 24.0, 0.0)
        .no_shrink();
    for i in 0..30 {
        let pic = picture(ui, i % 24);
        shelf = shelf.child(
            col()
                .id(id_at("tile", i))
                .w(160.0)
                .no_shrink()
                .child(image(pic, Fit::Cover).size(160.0, 160.0).radius(6.0))
                .child(
                    text(
                        format!("Tile {}", i + 1),
                        TextStyle::albert(14.0, 600).color(ui.theme().ink),
                    )
                    .margin(10.0, 0.0, 0.0, 0.0),
                ),
        );
    }
    shelf
}

fn song_row<'a>(ui: &mut Ui, i: usize) -> El<'a> {
    let pic = picture(ui, i % 24);
    let secs = 150 + i * 37 % 200;
    div()
        .id(id_at("row", i))
        .grid(&[Px(44.0), Fr(1.0), Auto])
        .gap(14.0)
        .align_center()
        .child(image(pic, Fit::Cover).size(44.0, 44.0).radius(4.0))
        .child(
            col()
                .child(text(
                    format!("Song {}", i + 1),
                    TextStyle::albert(14.0, 600).lines(1).color(ui.theme().ink),
                ))
                .child(text(
                    format!("Artist {}", i % 97 + 1),
                    TextStyle::albert(12.0, 400).lines(1).color(ink(ui, 0.5)),
                )),
        )
        .child(text(
            format!("{}:{:02}", secs / 60, secs % 60),
            TextStyle::albert(12.0, 400).tabular().color(ink(ui, 0.4)),
        ))
}

// twelve queue rows to reorder by dragging the grip, which shows while a row is hovered or dragged
fn queue<'a>(ui: &mut Ui, order: &mut Vec<usize>) -> El<'a> {
    let drag = ui.reorder(id("queue"), order.len(), 56.0, |i| id_at("grip", i));
    if let Some((from, to)) = drag.dropped {
        let moved = order.remove(from);
        order.insert(to, moved);
    }
    let ink = ui.theme().ink;
    let mut list = col().margin(0.0, 0.0, 24.0, 0.0).no_shrink();
    for (i, n) in order.iter().enumerate() {
        let shift = ui.reorder_shift(&drag, i, 56.0);
        let show = ui.hovered(id_at("qrow", i)) || drag.lifts(i);
        list = list.child(
            row()
                .passive(id_at("qrow", i))
                .h(56.0)
                .no_shrink()
                .align_center()
                .gap(14.0)
                .translate(0.0, shift)
                .z(if drag.lifts(i) { 1 } else { 0 })
                .bg(if drag.lifts(i) {
                    ui.theme().bg
                } else {
                    Color::TRANSPARENT
                })
                .child(
                    div()
                        .id(id_at("grip", i))
                        .size(24.0, 24.0)
                        .opacity(if show { 1.0 } else { 0.0 })
                        .child(icon("grip", 20.0, ink)),
                )
                .child(text(
                    format!("Queue song {}", n + 1),
                    TextStyle::albert(14.0, 600).color(ink),
                )),
        );
    }
    list
}

fn lists_page<'a>(ui: &mut Ui, chrome: Chrome, order: &mut Vec<usize>) -> El<'a> {
    let list = VirtualList {
        id: id("lists"),
        count: 10_000,
        columns: 1,
        row_height: 62.0,
        gap: 0.0,
        overscan: 6,
    };
    let rows = ui.virtual_list(&list, song_row);
    let page = col()
        .scroll_y(id("lists"))
        .scrollbar_clear(76.0, 0.0)
        .absolute()
        .inset(0.0)
        .pad(96.0, 72.0, 40.0, 56.0)
        .child(shelf(ui))
        .child(queue(ui, order))
        .child(rows);
    let bar = title_bar(ui, chrome)
        .h(76.0)
        .backdrop(Backdrop::blur(engine::Rect::default(), 24.0).tint(ui.theme().bg.with_alpha(0.55)));
    div().w_full().h_full().child(page).child(bar)
}

// ---- the other pages ----

// a small grey caption over a sample
fn cap<'a>(s: &'a str) -> El<'a> {
    text(s, TextStyle::albert(12.0, 400).color(engine::Theme::default().ink(0.5)))
}

// a titled box holding samples side by side
fn sample<'a>(title: &'a str, body: El<'a>) -> El<'a> {
    col().gap(10.0).child(cap(title)).child(body)
}

fn page_frame<'a>(ui: &Ui, title: &'a str, body: El<'a>) -> El<'a> {
    col()
        .w_full()
        .h_full()
        .pad(30.0, 36.0, 24.0, 36.0)
        .gap(22.0)
        .clip()
        .child(text(
            title,
            TextStyle::manrope(22.0, 800).tracking(-0.02).color(ui.theme().ink),
        ))
        .child(body)
}

fn drawing_page<'a>(ui: &mut Ui) -> El<'a> {
    let th = *ui.theme();
    let tile = |w: f32, h: f32| div().size(w, h).no_shrink();
    let shapes = row()
        .gap(24.0)
        .child(tile(110.0, 80.0).radii([0.0, 12.0, 24.0, 40.0]).bg(th.accent))
        .child(tile(110.0, 80.0).radius(14.0).border(1.0, th.ink))
        .child(tile(110.0, 80.0).radius(14.0).border(1.5, th.ink))
        .child(
            tile(110.0, 80.0)
                .radius(14.0)
                .border_dashed(1.5, th.ink(0.6), (6.0, 4.0)),
        )
        .child(tile(60.0, 60.0).circle().bg(th.pop).ring(2.0, 2.0, th.accent))
        .child(tile(110.0, 80.0).radius(16.0).bg(th.pop).shadow(Shadow::css(
            0.0,
            20.0,
            50.0,
            Color::BLACK.with_alpha(0.55),
        )));
    let stops = [(0.0, th.accent), (0.55, Color::hex(0x6E4FFF)), (1.0, th.bg)];
    let gradients = row()
        .gap(24.0)
        .child(tile(200.0, 50.0).radius(10.0).gradient(90.0, &stops))
        .child(tile(200.0, 80.0).radius(10.0).gradient(180.0, &stops))
        .child(
            paint(move |p, r| {
                let fill = engine::Fill::Radial {
                    center: (r.x + 60.0, r.y),
                    radius: (360.0, 168.0),
                    inner: th.accent.with_alpha(0.45),
                    outer: th.pop,
                    eased: true,
                };
                p.scene.fill(r, 14.0, fill);
            })
            .size(200.0, 80.0)
            .no_shrink(),
        );
    let marks = row()
        .gap(36.0)
        .align_center()
        .child(
            paint(move |p, r| {
                let c = (r.x + r.w / 2.0, r.y + r.h / 2.0);
                p.scene.arc(c, 30.0, 6.0, 0.0, 0.42, th.accent);
                p.scene.arc(c, 42.0, 3.0, 0.0, 1.0, th.ink(0.3));
            })
            .size(90.0, 90.0)
            .no_shrink(),
        )
        .child(paint(|p, r| p.scene.hue_disc(r)).size(90.0, 90.0).no_shrink())
        .child(
            paint(move |p, r| {
                let mut star = Path::new();
                star.move_to(r.x + 10.0, r.y + 70.0);
                star.cubic_to(r.x + 30.0, r.y - 10.0, r.x + 70.0, r.y + 90.0, r.x + 110.0, r.y + 10.0);
                p.scene.path(
                    p.text,
                    &star,
                    PathStyle::Stroke {
                        width: 4.0,
                        dash: None,
                        round: true,
                    },
                    th.accent,
                );
                let mut dashed = Path::rounded_rect(Rect::new(r.x + 130.0, r.y + 10.0, 100.0, 60.0), 14.0);
                dashed.close();
                p.scene.path(
                    p.text,
                    &dashed,
                    PathStyle::Stroke {
                        width: 2.0,
                        dash: Some((8.0, 5.0)),
                        round: false,
                    },
                    th.ink,
                );
                p.scene.path(
                    p.text,
                    &Path::circle(r.x + 280.0, r.y + 40.0, 28.0),
                    PathStyle::Fill,
                    th.accent,
                );
            })
            .size(330.0, 90.0)
            .no_shrink(),
        );
    col()
        .gap(30.0)
        .child(sample("Shapes, borders, rings and shadows", shapes))
        .child(sample("Gradients", gradients))
        .child(sample("Arcs, hue disc and paths", marks))
}

// the effects page: the frosted bar over scrolling content, the Now playing background and the lyric lines
fn effects_page<'a>(ui: &mut Ui, chrome: Chrome) -> El<'a> {
    let th = *ui.theme();
    // Now playing, left half: the cover's soft copy blurred, the cover melting into the window
    let cover = picture(ui, 12);
    let bgcov = image(cover, Fit::Cover)
        .absolute()
        .inset(-140.0)
        .blur(110.0)
        .saturation(1.35)
        .opacity(0.7);
    let bleed = div()
        .absolute()
        .left(0.0)
        .top(0.0)
        .bottom(0.0)
        .w(700.0)
        .mask(Mask::css(Rect::new(0.0, 0.0, 700.0, 800.0), 90.0, 0.55, 0.98, false))
        .child(image(cover, Fit::Cover).w_full().h_full())
        .child(div().absolute().inset(0.0).gradient(
            180.0,
            &[
                (0.48, Color::rgba8(11, 10, 12, 0.0)),
                (0.88, Color::rgba8(11, 10, 12, 0.78)),
            ],
        ));
    // lyric lines: depth blur and colour by distance from the line being sung, eased over 400 ms
    let sung = *ui.memory::<usize>(id("sung"));
    let mut lyrics = col().absolute().left(740.0).right(110.0).top(220.0).gap(14.0);
    let lines = [
        "Hold on to the night",
        "It's all we have left",
        "Say it to the sky",
        "Say it again",
        "Let it go",
    ];
    for (i, line) in lines.into_iter().enumerate() {
        let d = i.abs_diff(sung).min(4);
        let depth = [0.0, 0.6, 1.6, 3.0, 4.5][d];
        let alpha = [1.0, 0.42, 0.3, 0.2, 0.14][d];
        let tween = Motion::enter(ui.reduce_motion());
        let depth = ui.anim(id_at("lyric-blur", i), depth, tween);
        let alpha = ui.anim(id_at("lyric-ink", i), alpha, tween);
        lyrics = lyrics.child(div().id(id_at("lyric", i)).blur(depth).child(text(
            line,
            TextStyle::manrope(34.0, 700).tracking(-0.02).color(th.ink(alpha)),
        )));
    }
    if let Some(i) = (0..lines.len()).find(|&i| ui.clicked(id_at("lyric", i))) {
        *ui.memory::<usize>(id("sung")) = i;
    }
    let title = div().absolute().left(740.0).top(130.0).child(
        text(
            "Love Galore",
            TextStyle::manrope(44.0, 700).tracking(-0.03).color(th.ink),
        )
        .glow(Glow::under(Color::BLACK.with_alpha(0.55), 12.0)),
    );
    let np = div()
        .absolute()
        .left(0.0)
        .top(0.0)
        .w(1280.0)
        .h(800.0)
        .clip()
        .child(bgcov)
        .child(bleed)
        .child(title)
        .child(lyrics);
    // the frosted bar over content that scrolls under it, mockup 8c: blur 10, saturation 1.3, faded out downwards
    let content = col()
        .scroll_y(id("effects-scroll"))
        .absolute()
        .inset(0.0)
        .pad(96.0, 40.0, 40.0, 40.0)
        .gap(12.0)
        .w(560.0)
        .children((0..24).map(|i| {
            row()
                .h(48.0)
                .no_shrink()
                .gap(12.0)
                .child(image(picture(ui, i), Fit::Cover).size(40.0, 40.0).radius(4.0))
                .child(text(
                    format!("A song under the bar {}", i + 1),
                    TextStyle::albert(14.0, 600).color(th.ink),
                ))
        }));
    let bar = title_bar(ui, chrome).h(76.0).backdrop(
        Backdrop::blur(Rect::default(), 10.0)
            .saturation(1.3)
            .tint(Color::rgba8(8, 9, 11, 0.18))
            .mask(Mask::css(Rect::new(0.0, 0.0, 1280.0, 76.0), 180.0, 0.62, 1.0, false)),
    );
    div().w_full().h_full().child(np).child(content).child(bar)
}

fn text_page<'a>(ui: &mut Ui) -> El<'a> {
    let th = *ui.theme();
    let fg = th.ink;
    let manrope = |weight: u16, sizes: &[f32]| {
        sizes.iter().fold(col().gap(4.0).no_shrink(), |c, &s| {
            c.child(text(
                format!("Manrope {weight} {s}"),
                TextStyle::manrope(s, weight)
                    .tracking(-0.02)
                    .line_height(1.0)
                    .lines(1)
                    .color(fg),
            ))
        })
    };
    let albert = (400..=700).step_by(100).fold(row().gap(14.0), |r, weight| {
        r.child(
            [11.0, 12.0, 13.0, 14.0, 15.0, 16.0, 17.0]
                .into_iter()
                .fold(col().gap(3.0), |c, s| {
                    c.child(text(
                        format!("Albert {weight} {s}"),
                        TextStyle::albert(s, weight).color(fg),
                    ))
                }),
        )
    });
    let body = TextStyle::albert(14.0, 400).color(th.ink(0.8));
    let features = row()
        .wrap()
        .align_start()
        .gap_xy(20.0, 32.0)
        .w(560.0)
        .no_shrink()
        .child(sample(
            "Ellipsis",
            text("A long title that will not fit in the box", body.clone().lines(1)).w(220.0),
        ))
        .child(sample(
            "Wrap, two lines then an ellipsis",
            text(
                "Songs you play late at night, pulled together into one mix that keeps going until morning.",
                body.clone().lines(2),
            )
            .w(260.0),
        ))
        .child(sample(
            "Tabular digits, then proportional",
            col()
                .child(text("1:11 0:00 8:88", body.clone().tabular()))
                .child(text("1:11 0:00 8:88", body.clone())),
        ))
        .child(sample(
            "Italic and underline",
            row()
                .gap(16.0)
                .child(text("Slanted words", body.clone().italic()))
                .child(text("Underlined", body.clone().underline(2.0, 1.0))),
        ))
        .child(sample(
            "Spans",
            spans(
                vec![
                    Span::new("Plain, "),
                    Span::new("bold orange, ").weight(700).color(th.accent),
                    Span::new("linked").underline(),
                ],
                body.clone(),
            ),
        ))
        .child(sample(
            "Marquee",
            marquee(
                id("marquee"),
                "A title far too long for its box, sliding past it",
                body.clone(),
            )
            .w(200.0)
            .clip(),
        ))
        .child(sample("CJK and emoji", text("日本語のテキスト 🎵", body)));
    row()
        .gap(32.0)
        .align_start()
        .child(manrope(
            700,
            &[15.0, 20.0, 22.0, 28.0, 30.0, 34.0, 38.0, 44.0, 46.0, 76.0],
        ))
        .child(
            col()
                .gap(24.0)
                .child(manrope(800, &[15.0, 22.0, 24.0]))
                .child(albert)
                .child(features)
                .no_shrink(),
        )
}

fn images_page<'a>(ui: &mut Ui) -> El<'a> {
    let th = *ui.theme();
    let wide = picture(ui, 3);
    let fits = [("Cover", Fit::Cover), ("Contain", Fit::Contain), ("Fill", Fit::Fill)]
        .into_iter()
        .fold(row().gap(24.0), |r, (name, fit)| {
            r.child(sample(
                name,
                image(wide, fit).size(200.0, 120.0).no_shrink().radius(8.0).bg(th.pop),
            ))
        });
    let radii = row()
        .gap(24.0)
        .child(sample(
            "Square, 4",
            image(picture(ui, 5), Fit::Cover).size(96.0, 96.0).radius(4.0),
        ))
        .child(sample(
            "Round",
            image(picture(ui, 6), Fit::Cover).size(96.0, 96.0).circle(),
        ))
        .child(sample(
            "Shadow",
            image(picture(ui, 7), Fit::Cover)
                .size(96.0, 96.0)
                .radius(8.0)
                .shadow(Shadow::css(0.0, 20.0, 40.0, Color::BLACK.with_alpha(0.5))),
        ))
        .child(sample(
            "While loading",
            image(None, Fit::Cover).size(96.0, 96.0).radius(8.0).bg(th.pop),
        ))
        .child(sample(
            "Brightness .45, saturation 1.35",
            image(picture(ui, 8), Fit::Cover)
                .size(96.0, 96.0)
                .radius(8.0)
                .brightness(0.45)
                .saturation(1.35),
        ));
    let names = "play pause next prev shuffle repeat volume home search library radio settings more download lyrics \
                 queue list edit folder close sparkle wave headphones cut tune info share plus check star star-outline grip";
    let icons = names.split(' ').fold(row().wrap().gap(14.0).w(900.0), |r, n| {
        r.child(icon(n, 24.0, th.ink(0.85)))
    });
    col()
        .gap(26.0)
        .child(sample("Fit", fits))
        .child(radii)
        .child(sample("Icons", icons))
}

// a bordered box a field sits in
fn field_box<'a>(ui: &Ui, field: El<'a>, w: f32, focused: bool) -> El<'a> {
    let th = ui.theme();
    div()
        .w(w)
        .no_shrink()
        .pad(12.0, 16.0, 12.0, 16.0)
        .radius(10.0)
        .bg(th.ink(0.05))
        .border(1.5, if focused { th.accent } else { th.ink(0.12) })
        .child(field)
}

#[derive(Default)]
struct Typed([String; 4]);

fn fields_page<'a>(ui: &mut Ui) -> El<'a> {
    let mut v = std::mem::take(ui.memory::<Typed>(id("typed")));
    if v.0[0].is_empty() {
        v.0 = [
            "Evening drive".into(),
            String::new(),
            "123456:ABC-secret".into(),
            "Notes about this song.\nA second line.".into(),
        ];
    }
    let style = TextStyle::albert(17.0, 500).color(ui.theme().ink);
    let one = |ui: &mut Ui, n: usize, tag: &str, opts: FieldOpts<'_>, value: &mut String| {
        let (el, _) = text_field(ui, id_at(&format!("field-{tag}"), n), value, opts);
        field_box(ui, el, 360.0, false)
    };
    let [a, b, c, d] = &mut v.0;
    let plain = one(
        ui,
        0,
        "plain",
        FieldOpts {
            style: style.clone(),
            ..FieldOpts::default()
        },
        a,
    );
    let empty = one(
        ui,
        1,
        "empty",
        FieldOpts {
            style: style.clone(),
            placeholder: "Search songs, artists and albums",
            ..FieldOpts::default()
        },
        b,
    );
    let secret = one(
        ui,
        2,
        "secret",
        FieldOpts {
            style: style.clone(),
            secret: true,
            ..FieldOpts::default()
        },
        c,
    );
    let multi = one(
        ui,
        3,
        "multi",
        FieldOpts {
            style,
            multi_line: Some(4),
            placeholder: "A note",
            ..FieldOpts::default()
        },
        d,
    );
    *ui.memory::<Typed>(id("typed")) = v;
    col()
        .gap(22.0)
        .child(sample("Text", plain))
        .child(sample("Placeholder", empty))
        .child(sample("Secret, one dot per character", secret))
        .child(sample("Several lines", multi))
}

#[derive(Clone, Default)]
struct Knobs {
    on: bool,
    pick: usize,
    volume: f32,
    chip: bool,
    ticks: [bool; 2],
    hsv: (f32, f32, f32),
    set: bool,
}

fn controls_page<'a>(ui: &mut Ui) -> El<'a> {
    let mut k = std::mem::take(ui.memory::<Knobs>(id("knobs")));
    if !k.set {
        k = Knobs {
            on: true,
            pick: 1,
            volume: 40.0,
            ticks: [true, false],
            hsv: (24.0, 0.76, 1.0),
            set: true,
            ..Knobs::default()
        };
    }
    let th = *ui.theme();
    let buttons = row()
        .gap(12.0)
        .child(button(ui, id("b-accent"), "Play", Some("play"), Tone::Accent))
        .child(button(ui, id("b-plain"), "Add to queue", None, Tone::Plain))
        .child(button(ui, id("b-ink"), "Shuffle", Some("shuffle"), Tone::Ink))
        .child(button(ui, id("b-danger"), "Delete", Some("close"), Tone::Danger))
        .child(icon_button(ui, id("b-icon"), "more", 36.0, 20.0, "More"))
        .child(round_button(ui, id("b-round"), "play", 48.0, Tone::Accent, "Play"))
        .child(link(
            ui,
            id("b-link"),
            "See all",
            TextStyle::albert(14.0, 600).color(th.accent),
        ));
    if ui.clicked(id("switch")) {
        k.on = !k.on;
    }
    if ui.clicked(id("chip")) {
        k.chip = !k.chip;
    }
    for (i, on) in k.ticks.iter_mut().enumerate() {
        if ui.clicked(id_at("tick", i)) {
            *on = !*on;
        }
    }
    let (seg, picked) = segmented(ui, id("seg"), &["Songs", "Albums", "Artists"], k.pick);
    if let Some(p) = picked {
        k.pick = p;
    }
    let look = SliderLook {
        width: Some(260.0),
        track: 3.0,
        fill: th.accent,
        knob: 14.0,
        knob_on_hover: false,
    };
    let (slide, new, _) = slider(ui, id("volume"), k.volume, 0.0, 100.0, 1.0, look);
    if let Some(v) = new {
        k.volume = v;
    }
    let (picker, _) = colour_picker(ui, id("colour"), &mut k.hsv);
    let small = row()
        .gap(24.0)
        .child(div().id(id("switch")).child(switch(ui, id("switch-box"), k.on)))
        .child(seg)
        .child(div().id(id("chip")).child(chip(ui, id("chip-box"), "Lossless", k.chip)))
        .child(div().id(id_at("tick", 0)).child(tick(ui, Some(k.ticks[0]))))
        .child(div().id(id_at("tick", 1)).child(tick(ui, Some(k.ticks[1]))))
        .child(tick(ui, None))
        .child(spinner(ui, 24.0, th.ink))
        .child(progress_ring(44.0, 4.0, 0.42, th.ink(0.2), th.accent))
        .child(kbd(ui, "Ctrl K", false))
        .child(kbd(ui, "Space", true));
    ui.memory::<Knobs>(id("knobs")).clone_from(&k);
    col()
        .gap(26.0)
        .child(sample("Buttons", buttons))
        .child(sample("Switch, segmented, chip, tick, spinner, ring, keys", small))
        .child(sample("Slider", div().w(260.0).child(slide)))
        .child(sample("Colour picker", picker))
}

fn overlays_page<'a>(ui: &mut Ui) -> El<'a> {
    let th = *ui.theme();
    let items = vec![
        menu_item(ui, id("m-play"), Some("play"), "Play next", None, Tone::Plain),
        menu_item(ui, id("m-queue"), Some("queue"), "Add to queue", Some("Q"), Tone::Plain),
        menu_divider(),
        menu_item(
            ui,
            id("m-del"),
            Some("close"),
            "Remove from playlist",
            None,
            Tone::Danger,
        ),
        menu_note("Plays right after the song that is on now."),
    ];
    let menu = menu_panel(ui, id("menu"), 240.0, items);
    ui.overlay(Overlay {
        id: id("menu-overlay"),
        anchor: Anchor::Point(60.0, 250.0),
        modal: false,
        veil: false,
        el: menu,
    });
    let shown = ui.memory::<bool>(id("toasted"));
    if !*shown {
        *shown = true;
        ui.toast("Added to your queue", Some(("Undo", id("undo"))));
    }
    let target = button(ui, id("tip-target"), "Hover me", Some("info"), Tone::Plain)
        .tooltip("Lyrics and timing", Some("Ctrl L"), engine::Side::Bottom)
        .self_start();
    col()
        .gap(14.0)
        .child(target)
        .child(text(
            "Content under the veil",
            TextStyle::manrope(28.0, 700).color(th.ink),
        ))
        .child(text(
            "Menu at the left, the question in the middle, the toast at the bottom.",
            TextStyle::albert(15.0, 400).color(th.ink(0.6)),
        ))
}

// the question box over its veil, which dims and blurs everything else, so it has a page of its own
fn dialog_page<'a>(ui: &mut Ui) -> El<'a> {
    let th = *ui.theme();
    let body = text(
        "Songs stay in your library.",
        TextStyle::albert(14.0, 500).color(th.ink(0.7)),
    );
    let ask = dialog(
        ui,
        id("dialog"),
        "Delete this playlist?",
        Some("This cannot be undone."),
        420.0,
        body,
        vec![
            DialogButton {
                id: id("d-cancel"),
                label: "Cancel",
                tone: Tone::Plain,
                primary: false,
                cancel: true,
            },
            DialogButton {
                id: id("d-ok"),
                label: "Delete",
                tone: Tone::Danger,
                primary: true,
                cancel: false,
            },
        ],
    );
    ui.overlay(ask);
    col()
        .gap(14.0)
        .child(text(
            "Content under the veil",
            TextStyle::manrope(28.0, 700).color(th.ink),
        ))
        .child(text(
            "Menu, toast and hints are on the overlays page.",
            TextStyle::albert(15.0, 400).color(th.ink(0.6)),
        ))
}

fn window_page<'a>(ui: &mut Ui, chrome: Chrome) -> El<'a> {
    let th = *ui.theme();
    let bar = |ui: &mut Ui, maximised: bool, label: &'static str| {
        let (controls, _) = engine::widgets::window_controls_for(ui, chrome, maximised);
        col().gap(8.0).child(cap(label)).child(
            row()
                .w(720.0)
                .h(chrome.bar_height)
                .pad(0.0, 16.0, 0.0, 22.0 + chrome.left_inset)
                .bg(th.ink(0.04))
                .radius(10.0)
                .drag_window()
                .child(text(
                    "Spotifry",
                    TextStyle::manrope(15.0, 800).tracking(-0.02).color(th.ink(0.9)),
                ))
                .child(controls.ml_auto()),
        )
    };
    col()
        .gap(26.0)
        .child(bar(ui, false, "Title bar, window controls"))
        .child(bar(ui, true, "Maximised"))
        .child(sample(
            "Drag strip: the bar above moves the window",
            div()
                .w(720.0)
                .h(40.0)
                .radius(8.0)
                .border_dashed(1.0, th.ink(0.3), (5.0, 4.0))
                .drag_window(),
        ))
}

// the pages the gallery shows; `--page <name>` picks one
pub const PAGES: [&str; 11] = [
    "drawing", "effects", "text", "images", "layout", "lists", "fields", "controls", "overlays", "dialog", "window",
];

// a page of the gallery for the title bar given; a name that is none of PAGES shows the layout page
pub fn build_with<'a>(page: &str, ui: &mut Ui, chrome: Chrome) -> El<'a> {
    match page {
        "drawing" => {
            let body = drawing_page(ui);
            page_frame(ui, "Drawing", body)
        }
        "effects" => effects_page(ui, chrome),
        "text" => {
            let body = text_page(ui);
            page_frame(ui, "Text", body)
        }
        "images" => {
            let body = images_page(ui);
            page_frame(ui, "Images", body)
        }
        "lists" => {
            let mut order = std::mem::take(ui.memory::<Vec<usize>>(id("queue-order")));
            if order.is_empty() {
                order = (0..12).collect();
            }
            let el = lists_page(ui, chrome, &mut order);
            *ui.memory::<Vec<usize>>(id("queue-order")) = order;
            el
        }
        "fields" => {
            let body = fields_page(ui);
            page_frame(ui, "Fields", body)
        }
        "controls" => {
            let body = controls_page(ui);
            page_frame(ui, "Controls", body)
        }
        "overlays" => {
            let body = overlays_page(ui);
            page_frame(ui, "Overlays", body)
        }
        "dialog" => {
            let body = dialog_page(ui);
            page_frame(ui, "Dialog", body)
        }
        "window" => {
            let body = window_page(ui, chrome);
            page_frame(ui, "Window", body)
        }
        _ => layout_page(ui, chrome),
    }
}

// the 1280 x 800 frame the snapshots use: the Windows-style bar with its own controls
pub const CHROME: Chrome = Chrome {
    own_controls: true,
    left_inset: 0.0,
    bar_height: 52.0,
};

pub fn build<'a>(page: &str, ui: &mut Ui) -> El<'a> {
    build_with(page, ui, CHROME)
}

struct Gallery {
    page: String,
    reduce_motion: bool,
    frames: Arc<AtomicU64>,
    last: Arc<Mutex<Instant>>,
}

impl App for Gallery {
    fn frame<'a>(&'a mut self, ui: &mut Ui, win: &mut WindowCtl) -> El<'a> {
        self.frames.fetch_add(1, Ordering::Relaxed);
        *self.last.lock().unwrap() = Instant::now();
        if self.reduce_motion {
            ui.set_reduce_motion(true);
        }
        build_with(&self.page, ui, win.chrome())
    }
}

fn flag<'a>(args: &'a [String], name: &str) -> Option<&'a str> {
    let i = args.iter().position(|a| a == name)?;
    args.get(i + 1).map(String::as_str)
}

// the pictures made up for a page show a frame after the first; the clock stands at 2 s, so nothing is mid-fade
pub fn shot(h: &mut engine::testing::Headless, page: &str, (w, ht): (u32, u32), scale: f32) -> image::RgbaImage {
    h.ui.set_reduce_motion(true);
    engine::testing::advance(&mut h.ui, 2000);
    h.frame(w, ht, scale, |ui| build(page, ui));
    let mut img = h.frame(w, ht, scale, |ui| build(page, ui));
    if page == "overlays" {
        // the overlays fade in, and the hint shows after the pointer rests on its box
        if let Some(r) = h.ui.rect(id("tip-target")) {
            h.pointer(r.x + r.w / 2.0, r.y + r.h / 2.0);
        }
        h.frame(w, ht, scale, |ui| build(page, ui));
        h.frame(w, ht, scale, |ui| build(page, ui));
        engine::testing::advance(&mut h.ui, 700);
        h.frame(w, ht, scale, |ui| build(page, ui));
        h.frame(w, ht, scale, |ui| build(page, ui));
        engine::testing::advance(&mut h.ui, 400);
        img = h.frame(w, ht, scale, |ui| build(page, ui));
    }
    img
}

fn size(args: &[String]) -> (u32, u32) {
    flag(args, "--size")
        .and_then(|s| s.split_once('x'))
        .and_then(|(w, h)| Some((w.parse().ok()?, h.parse().ok()?)))
        .unwrap_or((1280, 800))
}

fn snapshot(args: &[String], path: &str) {
    let Some(mut h) = engine::testing::headless_with(args.iter().any(|a| a == "--software")) else {
        eprintln!("no gpu adapter");
        std::process::exit(1);
    };
    let scale = flag(args, "--scale").and_then(|s| s.parse().ok()).unwrap_or(1.0);
    let page = flag(args, "--page").unwrap_or("layout");
    shot(&mut h, page, size(args), scale)
        .save(path)
        .expect("the picture saves");
    // where the boxes landed, to hold against the mockup
    let named = ["home", "search", "settings", "go"].map(|n| (n.to_string(), id(n)));
    let mixes = (0..5).map(|i| (format!("mix {i}"), id_at("mix", i)));
    let songs = (0..2).map(|i| (format!("song {i}"), id_at("song", i)));
    for (name, at) in named.into_iter().chain(mixes).chain(songs) {
        if let Some(r) = h.ui.rect(at) {
            println!("{name}: {} {} {} {}", r.x, r.y, r.w, r.h);
        }
    }
}

// the lists page scrolled under its frosted bar for n frames, each drawn and waited on; prints the mean and the
// slowest 5% as milliseconds
fn bench(args: &[String], frames: usize) {
    let Some(mut h) = engine::testing::headless_with(args.iter().any(|a| a == "--software")) else {
        eprintln!("no gpu adapter");
        std::process::exit(1);
    };
    let scale = flag(args, "--scale").and_then(|s| s.parse().ok()).unwrap_or(1.0);
    let (w, ht) = size(args);
    h.ui.set_reduce_motion(args.iter().any(|a| a == "--reduce-motion"));
    let mut times = Vec::with_capacity(frames);
    for i in 0..frames.max(1) + 2 {
        // a notch down, and back up now and then so the list does not run out
        h.wheel(0.0, if i / 150 % 2 == 0 { -1.0 } else { 1.0 });
        engine::testing::advance(&mut h.ui, 16);
        let t = Instant::now();
        h.frame_unread(w, ht, scale, |ui| build("lists", ui));
        // the first two frames upload pictures and fonts
        if i >= 2 {
            times.push(t.elapsed().as_secs_f64() * 1000.0);
        }
    }
    let info = h.adapter();
    println!("adapter: {} ({:?}, {:?})", info.name, info.device_type, info.backend);
    let mean = times.iter().sum::<f64>() / times.len() as f64;
    times.sort_by(f64::total_cmp);
    let p95 = times[(times.len() * 95 / 100).min(times.len() - 1)];
    println!(
        "{} frames at {w}x{ht} scale {scale}: mean {mean:.2} ms, 95th percentile {p95:.2} ms",
        times.len()
    );
    // the gate: 16.6 ms on a real gpu, 50 ms for --software; no read back, but no present either
    let limit = if args.iter().any(|a| a == "--software") {
        50.0
    } else {
        16.6
    };
    let ok = p95 < limit;
    println!(
        "{}: 95th percentile {} {limit} ms",
        if ok { "pass" } else { "FAIL" },
        if ok { "under" } else { "over" }
    );
    if !ok {
        std::process::exit(1);
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if let Some(path) = flag(&args, "--snapshot") {
        return snapshot(&args, path);
    }
    if let Some(n) = flag(&args, "--bench").and_then(|n| n.parse().ok()) {
        return bench(&args, n);
    }
    let frames = Arc::new(AtomicU64::new(0));
    let last = Arc::new(Mutex::new(Instant::now()));
    if args.iter().any(|a| a == "--idle-check") {
        let (frames, last) = (frames.clone(), last.clone());
        std::thread::spawn(move || idle_check(&frames, &last));
    }
    let options = RunOptions {
        window: WindowOptions {
            title: "Gallery".into(),
            gpu: GpuPrefs::from_args(&args),
            activation_token: std::env::var("XDG_ACTIVATION_TOKEN").ok(),
            ..WindowOptions::default()
        },
        fetcher: Arc::new(Files),
        spawn: Arc::new(|job| {
            std::thread::spawn(job);
        }),
    };
    let page = match flag(&args, "--page") {
        Some(p) => p.to_string(),
        None if args.iter().any(|a| a == "--lists") => "lists".to_string(),
        None => "layout".to_string(),
    };
    let reduce_motion = args.iter().any(|a| a == "--reduce-motion");
    if let Err(e) = engine::run(options, move |_, _| Gallery {
        page,
        reduce_motion,
        frames,
        last,
    }) {
        eprintln!("{e}");
        std::process::exit(1);
    }
}

// waits for a second without a frame, then counts frames for 3 s: any frame drawn is a failure
fn idle_check(frames: &AtomicU64, last: &Mutex<Instant>) {
    let started = Instant::now();
    loop {
        std::thread::sleep(Duration::from_millis(50));
        let quiet = last.lock().unwrap().elapsed() > Duration::from_secs(1);
        if quiet && frames.load(Ordering::Relaxed) > 0 {
            break;
        }
        if started.elapsed() > Duration::from_secs(30) {
            eprintln!("never settled");
            std::process::exit(1);
        }
    }
    let before = frames.load(Ordering::Relaxed);
    std::thread::sleep(Duration::from_secs(3));
    let drawn = frames.load(Ordering::Relaxed) - before;
    if drawn > 0 {
        eprintln!("{drawn} frames drawn while idle");
        std::process::exit(1);
    }
    println!("idle: no frames in 3 s");
    std::process::exit(0);
}
