// renderer checks on a real (or software) gpu, skipped when the machine has none

use engine::testing::{Headless, assert_snapshot, headless};
use engine::{Backdrop, Color, Glow, Layer, Mask, Rect, Scene, Shadow};
use image::RgbaImage;

// the gallery's pages, drawn through its own `build`
#[path = "../examples/gallery.rs"]
#[allow(dead_code)]
mod gallery;

fn gpu() -> Option<Headless> {
    let h = headless();
    if h.is_none() {
        eprintln!("skipped: no GPU adapter");
    }
    h
}

fn px(img: &RgbaImage, x: u32, y: u32) -> [u8; 4] {
    img.get_pixel(x, y).0
}

fn near(v: u8, want: u8, tol: u8) -> bool {
    v.abs_diff(want) <= tol
}

#[test]
fn solid_fill_lands_on_pixels() {
    let Some(mut h) = gpu() else { return };
    let img = h.draw(200, 200, 1.0, |s, _| {
        s.fill(Rect::new(10.0, 10.0, 20.0, 20.0), 0.0, Color::hex(0xff0000));
    });
    assert_eq!(px(&img, 15, 15), [255, 0, 0, 255]);
    assert_eq!(px(&img, 5, 5), [0, 0, 0, 255]);
}

fn two_squares(s: &mut Scene) {
    s.fill(Rect::new(20.0, 20.0, 40.0, 40.0), 0.0, Color::WHITE);
    s.fill(Rect::new(40.0, 40.0, 40.0, 40.0), 0.0, Color::WHITE);
}

#[test]
fn group_opacity_is_one_picture() {
    let Some(mut h) = gpu() else { return };
    let img = h.draw(100, 100, 1.0, |s, _| {
        s.push_layer(Layer::new(Rect::new(0.0, 0.0, 100.0, 100.0)).opacity(0.5));
        two_squares(s);
        s.pop_layer();
    });
    let overlap = px(&img, 50, 50)[0];
    assert!(near(overlap, 128, 2), "overlap {overlap}");
}

#[test]
fn shape_opacity_is_per_shape() {
    let Some(mut h) = gpu() else { return };
    let img = h.draw(100, 100, 1.0, |s, _| {
        s.push_opacity(0.5);
        two_squares(s);
        s.pop_opacity();
    });
    let overlap = px(&img, 50, 50)[0];
    assert!(near(overlap, 191, 2), "overlap {overlap}");
}

// black and white 4 px stripes running down the picture
fn stripes(s: &mut Scene, w: f32, h: f32) {
    let mut x = 0.0;
    while x < w {
        s.fill(Rect::new(x, 0.0, 4.0, h), 0.0, Color::WHITE);
        x += 8.0;
    }
}

fn row_contrast(img: &RgbaImage, y: u32) -> u8 {
    // stay clear of the sides, where the blur holds the edge pixels
    let row = (20..img.width() - 20).map(|x| px(img, x, y)[1]);
    let (lo, hi) = row.fold((255, 0), |(lo, hi), v| (v.min(lo), v.max(hi)));
    hi - lo
}

#[test]
fn frosted_bar_blurs_and_tints() {
    let Some(mut h) = gpu() else { return };
    let img = h.draw(200, 200, 1.0, |s, _| {
        stripes(s, 200.0, 200.0);
        let bar = Rect::new(0.0, 0.0, 200.0, 76.0);
        s.backdrop(
            Backdrop::blur(bar, 10.0)
                .saturation(1.3)
                .tint(Color::rgba8(8, 9, 11, 0.18))
                .mask(Mask::css(bar, 180.0, 0.62, 1.0, false)),
        );
    });
    let top = row_contrast(&img, 20);
    assert!(top < 20, "contrast under the bar {top}");
    assert_eq!(row_contrast(&img, 150), 255);
}

#[test]
fn read_pixels_matches_size_at_scale_1_5() {
    let Some(mut h) = gpu() else { return };
    let img = h.draw(100, 50, 1.5, |s, _| {
        s.fill(Rect::new(0.0, 0.0, 10.0, 10.0), 0.0, Color::WHITE);
    });
    assert_eq!(img.dimensions(), (150, 75));
}

#[test]
fn shapes() {
    let Some(mut h) = gpu() else { return };
    let ink = Color::hex(0xF2F3F5);
    let accent = Color::hex(0xFF8A3D);
    let img = h.draw(640, 480, 1.0, |s, _| {
        s.background = Color::hex(0x08090B);
        // per-corner radii
        s.fill_corners(Rect::new(20.0, 20.0, 120.0, 80.0), [0.0, 12.0, 24.0, 40.0], accent);
        // 1 and 1.5 px borders
        s.stroke(Rect::new(160.0, 20.0, 100.0, 80.0), [14.0; 4], 1.0, ink);
        s.stroke(Rect::new(280.0, 20.0, 100.0, 80.0), [14.0; 4], 1.5, ink);
        // a focus ring, gap 2
        s.fill(Rect::new(410.0, 30.0, 60.0, 60.0), 30.0, Color::hex(0x17191E));
        s.ring(Rect::new(410.0, 30.0, 60.0, 60.0), [30.0; 4], 2.0, 2.0, accent);
        // shadows under cards
        let card = Rect::new(40.0, 150.0, 140.0, 100.0);
        s.shadow(
            card,
            [16.0; 4],
            Shadow::css(0.0, 30.0, 80.0, Color::rgba(0.0, 0.0, 0.0, 0.5)),
        );
        s.fill(card, 16.0, Color::hex(0x2A2D35));
        let card = Rect::new(240.0, 150.0, 140.0, 100.0);
        s.shadow(
            card,
            [16.0; 4],
            Shadow::css(0.0, 20.0, 50.0, Color::rgba(0.0, 0.0, 0.0, 0.5)),
        );
        s.fill(card, 16.0, Color::hex(0x2A2D35));
        // linear gradients, 90 and 180 degrees, several stops
        let stops = [
            (0.0, Color::hex(0xFF8A3D)),
            (0.55, Color::hex(0x6E4FFF)),
            (1.0, Color::hex(0x08090B)),
        ];
        s.gradient(Rect::new(420.0, 130.0, 200.0, 50.0), [10.0; 4], 90.0, &stops);
        s.gradient(Rect::new(420.0, 190.0, 200.0, 80.0), [10.0; 4], 180.0, &stops);
        // radial-gradient(900px 420px at 30% 0, ...) over a wide panel
        let panel = Rect::new(20.0, 300.0, 400.0, 160.0);
        s.fill(
            panel,
            18.0,
            engine::Fill::Radial {
                center: (panel.x + panel.w * 0.3, panel.y),
                radius: (900.0 * 0.4, 420.0 * 0.4),
                inner: accent.with_alpha(0.45),
                outer: Color::hex(0x17191E),
                eased: true,
            },
        );
        // arcs, part and whole
        s.arc((480.0, 360.0), 30.0, 6.0, 0.0, 0.42, accent);
        s.arc((480.0, 360.0), 42.0, 3.0, 0.0, 1.0, ink.with_alpha(0.3));
        // the hue disc
        s.hue_disc(Rect::new(550.0, 320.0, 80.0, 80.0));
    });
    assert_snapshot("shapes", &img);
}

#[test]
fn effects() {
    let Some(mut h) = gpu() else { return };
    let ink = Color::hex(0xF2F3F5);
    let accent = Color::hex(0xFF8A3D);
    let img = h.draw(640, 480, 1.0, |s, _| {
        s.background = Color::hex(0x08090B);
        // layer blur rows
        for (i, blur) in [0.6, 1.6, 3.0, 4.5].into_iter().enumerate() {
            let y = 20.0 + i as f32 * 40.0;
            let row = Rect::new(20.0, y, 240.0, 30.0);
            s.push_layer(Layer::new(row).blur(blur));
            for j in 0..6 {
                s.fill(Rect::new(30.0 + j as f32 * 38.0, y + 5.0, 24.0, 20.0), 4.0, ink);
            }
            s.pop_layer();
        }
        // a glow under a shape
        let pill = Rect::new(60.0, 220.0, 140.0, 40.0);
        s.push_layer(Layer::new(pill).glow(Glow::under(accent, 14.0)));
        s.fill(pill, 20.0, accent);
        s.pop_layer();
        // a picture faded out on its left and its bottom by two masks
        let pic = Rect::new(320.0, 20.0, 256.0, 256.0);
        s.push_layer(
            Layer::new(pic)
                .mask(Mask::css(pic, 90.0, 0.0, 0.4, true))
                .mask(Mask::css(pic, 180.0, 0.6, 1.0, false)),
        );
        s.gradient(
            pic,
            [0.0; 4],
            90.0,
            &[(0.0, Color::hex(0xFF3D3D)), (1.0, Color::hex(0x3D6BFF))],
        );
        s.gradient(
            pic,
            [0.0; 4],
            180.0,
            &[(0.0, Color::TRANSPARENT), (1.0, Color::hex(0x3DFF8A))],
        );
        s.pop_layer();
        // brightness and saturation on the same picture
        let tile = |s: &mut Scene, r: Rect| {
            s.gradient(
                r,
                [12.0; 4],
                90.0,
                &[(0.0, Color::hex(0xFF3D3D)), (1.0, Color::hex(0x3D6BFF))],
            );
        };
        let a = Rect::new(40.0, 300.0, 160.0, 120.0);
        s.push_layer(Layer::new(a).brightness(0.45));
        tile(s, a);
        s.pop_layer();
        let b = Rect::new(240.0, 300.0, 160.0, 120.0);
        s.push_layer(Layer::new(b).saturation(1.35));
        tile(s, b);
        s.pop_layer();
        tile(s, Rect::new(440.0, 300.0, 160.0, 120.0));
    });
    assert_snapshot("effects", &img);
}

#[test]
fn text() {
    use engine::{Span, TextStyle};
    let Some(mut h) = gpu() else { return };
    let ink = Color::hex(0xF2F3F5);
    let dim = ink.with_alpha(0.75);
    let img = h.draw(640, 520, 1.0, |s, t| {
        s.background = Color::hex(0x08090B);
        s.text(
            t,
            "Love Galore",
            20.0,
            10.0,
            &TextStyle::manrope(76.0, 700)
                .tracking(-0.03)
                .line_height(0.95)
                .color(ink),
        );
        s.text(
            t,
            "Spotifry",
            20.0,
            100.0,
            &TextStyle::manrope(15.0, 800).tracking(-0.02).color(ink.with_alpha(0.9)),
        );
        for (i, w) in [400u16, 500, 600, 700].into_iter().enumerate() {
            let st = TextStyle::albert(14.0, w).color(dim);
            s.text(
                t,
                &format!("Albert Sans {w} - the quick brown fox"),
                20.0,
                130.0 + i as f32 * 22.0,
                &st,
            );
        }
        let para = TextStyle::albert(14.0, 400).color(ink).wrap(200.0).lines(2);
        s.text(
            t,
            "A long paragraph that must stop after two lines and end in an ellipsis, not run on",
            20.0,
            230.0,
            &para,
        );
        s.text(t, "12", 300.0, 230.0, &TextStyle::albert(14.0, 500).italic().color(dim));
        s.text(
            t,
            "3:52 / 12:04",
            300.0,
            256.0,
            &TextStyle::albert(13.0, 400).tabular().color(dim),
        );
        s.text(
            t,
            "Read the lyrics",
            20.0,
            290.0,
            &TextStyle::albert(14.0, 500).color(ink).underline(3.0, 1.0),
        );
        s.spans(
            t,
            &[
                Span::new("Love Galore"),
                Span::new(" · SZA").color(ink.with_alpha(0.5)).weight(500),
            ],
            20.0,
            320.0,
            &TextStyle::albert(17.0, 700).color(ink),
        );
    });
    assert_snapshot("text", &img);
}

// fallback fonts come from the system, so this only checks that something was drawn, not how
#[test]
fn fallback_glyphs_are_placed() {
    use engine::TextStyle;
    let Some(mut h) = gpu() else { return };
    let img = h.draw(200, 60, 1.0, |s, t| {
        let start = std::time::Instant::now();
        while !t.poll_fonts() && start.elapsed().as_secs() < 5 {
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        s.background = Color::hex(0x08090B);
        s.text(
            t,
            "東京 ☕",
            10.0,
            10.0,
            &TextStyle::albert(17.0, 500).color(Color::hex(0xF2F3F5)),
        );
    });
    let bg = *img.get_pixel(0, 0);
    assert!(img.pixels().any(|p| *p != bg), "no fallback glyphs were drawn");
}

#[test]
fn icons() {
    use engine::{Icons, Path, PathStyle, Theme};
    let Some(mut h) = gpu() else { return };
    let th = Theme::default();
    let mut names: Vec<String> = std::fs::read_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/icons"))
        .unwrap()
        .map(|e| e.unwrap().path().file_stem().unwrap().to_str().unwrap().to_string())
        .collect();
    names.sort();
    // the equalizer.html curve, 900 by 270 there, drawn 330 wide
    let k = 330.0 / 900.0;
    let img = h.draw(330, 330, 1.0, |s, t| {
        s.background = th.bg;
        let icons = Icons::new();
        for (i, n) in names.iter().enumerate() {
            let (x, y) = ((i % 11) as f32 * 30.0 + 6.0, (i / 11) as f32 * 30.0 + 6.0);
            icons.draw(s, t, n, Rect::new(x, y, 18.0, 18.0), th.ink(0.7));
        }
        let mut curve_path = Path::new();
        curve_path.move_to(0.0, 94.7 * k + 200.0);
        for c in [
            (16.7, 96.3, 66.7, 99.7, 100.0, 104.8),
            (133.3, 109.8, 166.7, 119.9, 200.0, 124.9),
            (233.3, 130.0, 266.7, 131.6, 300.0, 135.0),
            (333.3, 138.4, 366.7, 145.1, 400.0, 145.1),
            (433.3, 145.1, 466.7, 138.4, 500.0, 135.0),
            (533.3, 131.6, 566.7, 128.3, 600.0, 124.9),
            (633.3, 121.6, 666.7, 118.2, 700.0, 114.8),
            (733.3, 111.5, 766.7, 106.4, 800.0, 104.8),
            (833.3, 103.1, 883.3, 104.8, 900.0, 104.8),
        ] {
            curve_path.cubic_to(
                c.0 * k,
                200.0 + c.1 * k,
                c.2 * k,
                200.0 + c.3 * k,
                c.4 * k,
                200.0 + c.5 * k,
            );
        }
        let mut fill = curve_path.clone();
        fill.line_to(330.0, 200.0 + 135.0 * k);
        fill.line_to(0.0, 200.0 + 135.0 * k);
        fill.close();
        s.path(
            t,
            &fill,
            PathStyle::Fill,
            Color::rgba(1.0, 138.0 / 255.0, 61.0 / 255.0, 0.10),
        );
        let stroke = PathStyle::Stroke {
            width: 2.0,
            dash: None,
            round: true,
        };
        s.path(t, &curve_path, stroke, th.accent);
        let dashed = PathStyle::Stroke {
            width: 1.5,
            dash: Some((4.0, 4.0)),
            round: false,
        };
        s.path(
            t,
            &Path::rounded_rect(Rect::new(250.0, 255.0, 60.0, 60.0), 12.0),
            dashed,
            th.ink(0.5),
        );
    });
    assert_snapshot("icons", &img);
}

#[test]
fn render_to_image_matches_headless_frame() {
    let Some(mut h) = gpu() else { return };
    let draw = |s: &mut Scene, _: &mut engine::TextSystem| {
        s.fill(Rect::new(10.0, 8.0, 30.0, 20.0), 6.0, Color::hex(0xFF8A3D));
        s.hairline((0.0, 35.5), (60.0, 35.5), 1.0, Color::WHITE);
    };
    let want = h.draw(60, 40, 2.0, draw);
    // a window-sized frame first, so the offscreen picture has to replace the renderer's own
    h.draw(300, 200, 1.0, |s, _| {
        s.fill(Rect::new(0.0, 0.0, 300.0, 200.0), 0.0, Color::WHITE)
    });
    let got = h.render_to_image(120, 80, 2.0, draw).expect("the gpu drew the picture");
    assert_eq!(got.dimensions(), (120, 80));
    let d = engine::testing::compare(&got, &want).unwrap();
    assert!(d.mean == 0.0 && d.over == 0.0, "{d:?}");
    assert!(h.render_to_image(0, 80, 2.0, |_, _| {}).is_none());
}

// a settings-like column of every plain control, a menu, a dialog, a toast and a tooltip
fn widgets_page(ui: &mut engine::Ui, first: bool) -> engine::El<'static> {
    use engine::text::TextStyle;
    use engine::widgets::{
        DialogButton, FieldOpts, SliderLook, Tone, button, chip, colour_picker, dialog, icon_button, kbd, menu_back,
        menu_divider, menu_item, menu_note, menu_panel, progress_ring, round_button, scroll_fade, segmented, slider,
        spinner, switch, text_field, tick,
    };
    use engine::{Side, col, div, id, paint, row, spacer, text};

    let th = *ui.theme();
    let accent = th.accent;
    if first {
        ui.toast("Moved to Liked songs", Some(("Undo", id("undo"))));
    }
    let item = |title: &'static str, note: &'static str, control: engine::El<'static>| {
        row()
            .gap(24.0)
            .py(15.0)
            .min_h(64.0)
            .hairline(Side::Bottom, th.ink(0.07))
            .child(
                col()
                    .grow(1.0)
                    .child(text(title, TextStyle::albert(15.0, 600).color(th.ink)))
                    .child(
                        text(note, TextStyle::albert(13.0, 400).color(th.ink(0.52)).line_height(1.45))
                            .margin(3.0, 0.0, 0.0, 0.0),
                    ),
            )
            .child(control)
    };
    let look = SliderLook {
        width: Some(290.0),
        track: 3.0,
        fill: accent,
        knob: 14.0,
        knob_on_hover: false,
    };
    let (slide, ..) = slider(ui, id("w.slide"), 38.0, 0.0, 100.0, 1.0, look);
    let (seg, _) = segmented(ui, id("w.seg"), &["Low", "Normal", "High"], 1);
    let dots = [0xFF8A3D, 0x3D8BFF, 0xF2C14E, 0xFF4B3A]
        .into_iter()
        .enumerate()
        .fold(row().gap(10.0), |dots, (i, c)| {
            let dot = div().size(24.0, 24.0).circle().bg(Color::hex(c));
            dots.child(if i == 0 { dot.ring(1.5, 3.5, th.ink) } else { dot })
        })
        .child(paint(|p, r| p.scene.hue_disc(r)).size(24.0, 24.0));
    let mut hsv = (24.0, 0.76, 1.0);
    let (picker, _) = colour_picker(ui, id("w.pick"), &mut hsv);
    let left = col()
        .w(640.0)
        .child(item(
            "Normalise volume",
            "Keeps songs at the same loudness.",
            switch(ui, id("w.on"), true),
        ))
        .child(item(
            "Show lyrics",
            "Words move with the song.",
            switch(ui, id("w.off"), false),
        ))
        .child(item("Audio quality", "Used when streaming.", seg))
        .child(item("Fade length", "Seconds between songs.", slide))
        .child(item("Accent colour", "Ember is the default.", dots))
        .child(item(
            "Speed",
            "Playback speed presets.",
            row()
                .gap(2.0)
                .child(chip(ui, id("w.c1"), "0.75x", false))
                .child(chip(ui, id("w.c2"), "1x", true))
                .child(chip(ui, id("w.c3"), "1.5x", false)),
        ))
        .child(
            row()
                .gap(16.0)
                .margin(22.0, 0.0, 0.0, 0.0)
                .child(button(ui, id("w.b1"), "Cancel", None, Tone::Plain))
                .child(button(ui, id("w.b2"), "Create", Some("plus"), Tone::Accent))
                .child(button(ui, id("w.b3"), "Remove", None, Tone::Danger))
                .child(button(ui, id("w.b4"), "Play", Some("play"), Tone::Ink)),
        )
        .child(
            row()
                .gap(14.0)
                .margin(22.0, 0.0, 0.0, 0.0)
                .child(round_button(ui, id("w.r1"), "play", 48.0, Tone::Accent, "Play"))
                .child(round_button(ui, id("w.r2"), "pause", 50.0, Tone::Ink, "Pause"))
                .child(icon_button(ui, id("w.i1"), "shuffle", 36.0, 18.0, "Shuffle"))
                .child(icon_button(ui, id("w.i2"), "queue", 30.0, 16.0, "Queue"))
                .child(tick(ui, Some(true)))
                .child(tick(ui, None))
                .child(tick(ui, Some(false)))
                .child(spinner(ui, 24.0, th.ink))
                .child(progress_ring(16.0, 2.0, 0.42, th.ink(0.18), accent))
                .child(progress_ring(76.0, 3.0, 0.42, th.ink(0.18), accent))
                .child(kbd(ui, "C K", false))
                .child(kbd(ui, "Shift →", true)),
        )
        .child(
            div().w(300.0).h(70.0).margin(22.0, 0.0, 0.0, 0.0).child(
                div()
                    .absolute()
                    .inset(0.0)
                    .child(text("A list behind", TextStyle::albert(14.0, 400).color(th.ink(0.6))).p(10.0))
                    .child(
                        scroll_fade(th.bg, Side::Bottom, 40.0)
                            .absolute()
                            .bottom(0.0)
                            .left(0.0)
                            .right(0.0),
                    ),
            ),
        );
    let items = vec![
        menu_back(ui, id("w.back"), "Add to playlist"),
        menu_item(
            ui,
            id("w.m1"),
            Some("playlists"),
            "Liked songs",
            Some("128"),
            Tone::Plain,
        ),
        menu_item(ui, id("w.m2"), Some("plus"), "New playlist", None, Tone::Accent),
        menu_divider(),
        menu_item(ui, id("w.m3"), Some("close"), "Remove from queue", None, Tone::Danger),
        menu_note("Songs added here also show up in your library."),
    ];
    let menu = menu_panel(ui, id("w.menu"), 290.0, items);
    let mut name = String::from("Road trip");
    let (field, _) = text_field(ui, id("w.field"), &mut name, FieldOpts::default());
    let body = col()
        .margin(22.0, 0.0, 0.0, 0.0)
        .child(field)
        .child(div().h(1.5).bg(accent));
    let buttons = vec![
        DialogButton {
            id: id("w.cancel"),
            label: "Cancel",
            tone: Tone::Plain,
            primary: false,
            cancel: true,
        },
        DialogButton {
            id: id("w.create"),
            label: "Create",
            tone: Tone::Accent,
            primary: true,
            cancel: false,
        },
    ];
    let dlg = dialog(
        ui,
        id("w.dlg"),
        "New playlist",
        Some("Give it a name you will remember."),
        440.0,
        body,
        buttons,
    )
    .el;
    let right = col()
        .w(440.0)
        .gap(28.0)
        .child(menu)
        .child(dlg)
        .child(picker)
        .child(spacer());
    row()
        .w(1200.0)
        .h(980.0)
        .p(40.0)
        .gap(60.0)
        .align_start()
        .bg(th.bg)
        .child(left)
        .child(right)
}

#[test]
fn widgets() {
    let Some(mut h) = gpu() else { return };
    h.frame(1200, 980, 1.0, |ui| widgets_page(ui, true));
    // the pointer rests on the shuffle button long enough for its tooltip
    let r = h.ui.rect(engine::id("w.i1")).expect("the button was drawn");
    h.pointer(r.x + 5.0, r.y + 5.0);
    h.frame(1200, 980, 1.0, |ui| widgets_page(ui, false));
    h.advance(600);
    h.frame(1200, 980, 1.0, |ui| widgets_page(ui, false));
    h.advance(300);
    let img = h.frame(1200, 980, 1.0, |ui| widgets_page(ui, false));
    assert_snapshot("widgets", &img);
}

// every gallery page at 1280 x 800, scale 1, the clock at 2 s
#[test]
fn gallery_pages_match() {
    for page in gallery::PAGES {
        let Some(mut h) = gpu() else { return };
        let img = gallery::shot(&mut h, page, (1280, 800), 1.0);
        assert_eq!(img.dimensions(), (1280, 800));
        assert_snapshot(&format!("gallery-{page}"), &img);
    }
}

#[test]
fn gallery_page_at_150_is_sharp() {
    let Some(mut h) = gpu() else { return };
    let img = gallery::shot(&mut h, "text", (1280, 800), 1.5);
    assert_eq!(img.dimensions(), (1920, 1200));
    assert_snapshot("gallery-text-150", &img);
}

#[test]
fn radial_gradient_box_is_bright_at_its_centre() {
    let Some(mut h) = gpu() else { return };
    let img = h.frame(200, 100, 1.0, |_| {
        engine::div().w(200.0).h(100.0).radial_gradient(
            100.0,
            50.0,
            (0.5, 0.5),
            &[(0.0, Color::WHITE), (1.0, Color::rgba(1.0, 1.0, 1.0, 0.0))],
        )
    });
    assert!(px(&img, 100, 50)[0] > 200);
    assert!(px(&img, 5, 5)[0] < 40);
}

#[test]
fn close_button_hover_is_red() {
    let Some(mut h) = gpu() else { return };
    let ctl = engine::Chrome {
        own_controls: true,
        left_inset: 0.0,
        bar_height: 52.0,
    };
    let build = |ui: &mut engine::Ui| engine::row().child(engine::widgets::window_controls_for(ui, ctl, false).0);
    // the close box is the third 30 px box, 34 px apart
    h.pointer(76.0, 15.0);
    let img = h.settle(120, 30, 1.0, build);
    let p = px(&img, 71, 15);
    assert!(p[0] > 200 && p[1] < 120, "{p:?}");
}
