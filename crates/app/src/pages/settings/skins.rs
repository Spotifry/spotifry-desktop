//! Settings group Skins: our own mini player and every added Winamp skin, one click to wear.

use super::SettingsPage;
use crate::pages::kit::Job;
use crate::pages::song_cover;
use crate::window::skin::{self, Skin, SkinError, View};
use crate::window::{skin_store, skin_view};
use crate::{AppCx, Msg, ShellMsg};
use engine::{Color, Cursor, El, Role, TextStyle, Ui, col, div, icon, id, row, sub, text};
use std::path::PathBuf;
use std::sync::Arc;

const GAP: f32 = 24.0;
const NARROWEST: f32 = 260.0;

/// The size of each card when `room` is shared by as many as fit.
fn card_size(room: f32) -> (f32, f32) {
    let across = ((room + GAP) / (NARROWEST + GAP)).floor().max(1.0);
    let w = ((room - GAP * (across - 1.0)) / across).floor();
    let (sw, sh) = skin::SIZE;
    (w, (w * sh as f32 / sw as f32).round())
}

struct Listed {
    skins: Vec<(String, Arc<Skin>)>,
    note: Option<String>,
}

#[derive(Default)]
pub struct SkinsState {
    job: Option<Job<Listed>>,
    skins: Vec<(String, Arc<Skin>)>,
    loaded: bool,
}

/// Copies the picked files in, then reads everything kept.
fn read_all(root: PathBuf, picked: Vec<PathBuf>) -> Listed {
    let mut known = skin_store::list(&root);
    let (mut refused, mut again) = (Vec::new(), Vec::new());
    for path in picked {
        match skin_store::add(&root, &path) {
            Ok(name) if known.contains(&name) => again.push(name),
            Ok(name) => known.push(name),
            Err(e) => refused.push((path, e)),
        }
    }
    // shortcut: every kept skin is held while the page is open; load on scroll if someone keeps hundreds
    let skins = skin_store::list(&root)
        .into_iter()
        .filter_map(|name| {
            let loaded = skin_store::load(&root, &name).ok()?;
            Some((name, Arc::new(loaded)))
        })
        .collect();
    Listed {
        skins,
        note: note(&refused, &again),
    }
}

/// What to say about picked files that added nothing.
fn note(refused: &[(PathBuf, SkinError)], again: &[String]) -> Option<String> {
    let refused = match refused {
        [] => None,
        [(path, e)] => {
            let file = path.file_name().unwrap_or_default().to_string_lossy();
            Some(format!("{file}: {}", skin_view::why(*e)))
        }
        many => Some(format!("{} files couldn't be added as skins.", many.len())),
    };
    let again = match again {
        [] => None,
        [name] => Some(format!("{name} is already in your skins.")),
        many => Some(format!("{} of those are already in your skins.", many.len())),
    };
    let said: Vec<String> = refused.into_iter().chain(again).collect();
    (!said.is_empty()).then(|| said.join(" "))
}

fn job(cx: &AppCx, pick: bool) -> Job<Listed> {
    let root = cx.store.paths.root.clone();
    Job::spawn(cx, async move {
        let picked = if pick {
            platform::files::pick_skins("Add Winamp skins").await
        } else {
            Vec::new()
        };
        tokio::task::spawn_blocking(move || read_all(root, picked))
            .await
            .unwrap_or(Listed {
                skins: Vec::new(),
                note: Some(skin_view::why(SkinError::NotKept).into()),
            })
    })
}

/// A skin's main window with a made-up song on it.
fn picture<'a>(ui: &mut Ui, skin: &Skin, name: &str, scale: f32, (w, h): (f32, f32)) -> El<'a> {
    let parts = skin::parts(&View {
        title: name,
        position_ms: 134_000,
        duration_ms: 200_000,
        volume: 70.0,
        playing: false,
        shuffle: false,
        repeat: false,
        stereo: true,
        eq_open: false,
        pl_open: false,
        pressed: None,
        scroll: 0,
    });
    let px = w / skin::SIZE.0 as f32;
    let textures = skin_view::textures(ui, skin, (scale * px).ceil().max(1.0) as u32);
    skin_view::painter(parts, textures, px, w, h)
}

/// Our own look as it is now: the playing song's cover washed behind it, or the accent colour with nothing on.
fn ours<'a>(ui: &mut Ui, cx: &AppCx, (w, h): (f32, f32)) -> El<'a> {
    let th = *ui.theme();
    let k = w / skin::SIZE.0 as f32;
    let song = cx.state.shown_song();
    let base = div().size(w, h).bg(Color::hex(0x0B0B0D));
    let (base, art, title, artist) = match &song {
        Some((song, _)) => {
            let side = w + 60.0 * k;
            let wash = song_cover(ui, song, side, 0.0)
                .blur(30.0 * k)
                .saturation(1.5)
                .absolute()
                .left((w - side) / 2.0)
                .top((h - side) / 2.0);
            let base = base
                .child(wash)
                .child(div().absolute().inset(0.0).bg(Color::BLACK.with_alpha(0.5)));
            (
                base,
                song_cover(ui, song, 88.0 * k, 10.0),
                song.title.clone(),
                song.artist.clone(),
            )
        }
        None => (
            base.gradient(135.0, &[(0.0, th.accent.with_alpha(0.55)), (1.0, Color::hex(0x16171B))]),
            div()
                .size(88.0 * k, 88.0 * k)
                .radius(10.0)
                .bg(Color::WHITE.with_alpha(0.14)),
            "Nothing playing".into(),
            String::new(),
        ),
    };
    base.child(art.absolute().left(14.0 * k).top(14.0 * k)).child(
        col()
            .absolute()
            .left(116.0 * k)
            .top(38.0 * k)
            .w(w - 130.0 * k)
            .child(text(
                title,
                TextStyle::manrope(15.0 * k, 700).color(Color::WHITE).lines(1),
            ))
            .child(text(
                artist,
                TextStyle::albert(13.0 * k, 500)
                    .color(Color::WHITE.with_alpha(0.62))
                    .lines(1),
            )),
    )
}

/// One choice. True when it was picked; the second when its remove button was.
fn card<'a>(
    ui: &mut Ui,
    i: u64,
    art: El<'a>,
    name: &str,
    (w, h): (f32, f32),
    worn: bool,
    removable: bool,
) -> (bool, bool, El<'a>) {
    let th = *ui.theme();
    let (cid, xid) = (sub(id("skins.card"), i), sub(id("skins.remove"), i));
    let over = ui.hovered(cid) || ui.hovered(xid);
    let mut frame = div()
        .size(w, h)
        .radius(8.0)
        .clip()
        // a layer, so the painted skin is rounded with it
        .group_opacity(0.999)
        .child(art);
    frame = if worn {
        frame.ring(2.0, 2.0, th.ink)
    } else {
        frame.ring(1.0, 0.0, th.ink(if over { 0.4 } else { 0.1 }))
    };
    let label = row()
        .w(w)
        .justify_between()
        .child(text(
            name.to_string(),
            TextStyle::albert(14.0, 600).color(th.ink).lines(1),
        ))
        .child(text(
            if worn { "In use" } else { "" },
            TextStyle::albert(14.0, 500).color(th.ink(0.45)),
        ));
    let body = col()
        .id(cid)
        .gap(10.0)
        .role(Role::Button)
        .label(format!("Wear {name}"))
        .cursor(Cursor::Pointer)
        .child(frame)
        .child(label);
    let mut out = div().child(body);
    if removable {
        out = out.child(
            row()
                .id(xid)
                .absolute()
                .right(8.0)
                .top(8.0)
                .size(26.0, 26.0)
                .align_center()
                .justify_center()
                .circle()
                .bg(Color::BLACK.with_alpha(0.65))
                // never quite 0: a transparent button can't be reached by keyboard
                .group_opacity(if over { 1.0 } else { 0.002 })
                .role(Role::Button)
                .label(format!("Remove {name}"))
                .cursor(Cursor::Pointer)
                .child(icon("close", 14.0, Color::WHITE)),
        );
    }
    (ui.clicked(cid), removable && ui.clicked(xid), out)
}

pub fn view<'a>(ui: &mut Ui, cx: &mut AppCx, page: &'a mut SettingsPage) -> El<'a> {
    let me = &mut page.skins;
    let th = *ui.theme();
    if !me.loaded {
        me.loaded = true;
        me.job = Some(job(cx, false));
    }
    if let Some(done) = me.job.as_mut().and_then(Job::take) {
        (me.skins, me.job) = (done.skins, None);
        if let Some(note) = done.note {
            cx.toasts.show(note, None);
        }
    }
    let state = cx.state;
    let worn = state.ui.skin_name.as_deref().filter(|_| state.ui.mini_skin);
    let scale = cx.win.as_ref().map_or(1.0, |w| w.scale());

    let add = id("skins.add");
    if ui.clicked(add) && me.job.is_none() {
        me.job = Some(job(cx, true));
    }
    let add = row()
        .id(add)
        .h(36.0)
        .pad(0.0, 18.0, 0.0, 18.0)
        .align_center()
        .no_shrink()
        .radius(18.0)
        .bg(th.ink)
        .role(Role::Button)
        .label("Add skins")
        .cursor(Cursor::Pointer)
        .child(text(
            "Add skins",
            TextStyle::albert(14.0, 600).color(if th.ink.r > 0.5 { Color::BLACK } else { Color::WHITE }),
        ));
    let head = row()
        .w_full()
        .justify_between()
        .align_center()
        .gap(16.0)
        .child(text(
            "Click a skin to wear it in the mini player.",
            TextStyle::albert(14.0, 400).color(th.ink(0.55)),
        ))
        .child(add);

    let gid = id("skins.grid");
    let size = card_size(ui.rect(gid).map_or(640.0, |r| r.w));
    let mut grid = row().id(gid).w_full().wrap().gap(GAP);
    let art = ours(ui, cx, size);
    let (pick, _, el) = card(ui, 0, art, "Spotifry", size, worn.is_none(), false);
    grid = grid.child(el);
    if pick {
        cx.msg(Msg::Shell(ShellMsg::WearSkin(None)));
    }
    let mut gone = None;
    for (i, (name, skin)) in me.skins.iter().enumerate() {
        let art = picture(ui, skin, name, scale, size);
        let (pick, remove, el) = card(ui, i as u64 + 1, art, name, size, worn == Some(name), true);
        grid = grid.child(el);
        if remove {
            gone = Some(i);
        } else if pick {
            cx.msg(Msg::Shell(ShellMsg::WearSkin(Some((name.clone(), skin.clone())))));
        }
    }
    if let Some(i) = gone {
        let (name, _) = me.skins.remove(i);
        skin_store::remove(&cx.store.paths.root, &name);
        cx.msg(Msg::Shell(ShellMsg::SkinRemoved(name)));
    }

    col().w_full().gap(24.0).child(head).child(grid)
}

#[cfg(test)]
mod tests {
    use super::read_all;

    #[test]
    fn a_picked_duplicate_and_a_random_zip_are_both_said() {
        let (from, root) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let junk = from.path().join("photos.zip");
        std::fs::write(&junk, b"no").unwrap();
        let mut zip = zip::ZipWriter::new(std::fs::File::create(from.path().join("Amber.wsz")).unwrap());
        zip.start_file("main.bmp", zip::write::SimpleFileOptions::default())
            .unwrap();
        let mut bmp = std::io::Cursor::new(Vec::new());
        image::RgbaImage::new(4, 4)
            .write_to(&mut bmp, image::ImageFormat::Bmp)
            .unwrap();
        std::io::Write::write_all(&mut zip, &bmp.into_inner()).unwrap();
        zip.finish().unwrap();
        let skin = from.path().join("Amber.wsz");

        let first = read_all(root.path().into(), vec![skin.clone()]);
        assert_eq!((first.skins.len(), first.note), (1, None));
        let second = read_all(root.path().into(), vec![skin, junk]);
        assert_eq!(second.skins.len(), 1);
        assert_eq!(
            second.note.as_deref(),
            Some("photos.zip: That file isn't a Winamp skin. Amber is already in your skins.")
        );
    }
}
