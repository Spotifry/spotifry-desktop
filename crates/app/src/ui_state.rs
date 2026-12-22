use crate::window::mini::MiniLook;
use crate::window::skin::{Sheet, Skin};
use crate::{Effect, Pref, WindowOp};
use std::sync::Arc;
use std::time::Duration;

/// Shell flags: the shortcut list, picks, the Space tip and the volume.
#[derive(Debug)]
pub struct UiState {
    pub keys_shown: bool,
    pub picks: crate::Picks,
    pub space_tip: bool,
    pub space_tip_done: bool,
    pub volume: crate::Volume,
    pub corner_peek: bool,
    /// Playlists show as a grid, and the grid's tile width in px.
    pub playlist_grid: bool,
    pub grid_tile: f32,
    /// The kept choice to show the side panel.
    pub panel_pref: bool,
    /// Laid over the page on a narrow window while asked for.
    pub panel_over: bool,
    /// The panel shows the queue instead of the song.
    pub panel_queue: bool,
    /// The window is wide enough to dock the panel.
    pub panel_wide: bool,
    /// The window is the mini player, in its wide shape or its tall one.
    pub mini: bool,
    pub mini_wide: bool,
    /// The mini player wears the loaded Winamp skin.
    pub mini_skin: bool,
    pub skin: Option<Arc<Skin>>,
    /// The skin's equalizer and playlist windows are open.
    pub mini_eq: bool,
    pub mini_pl: bool,
    /// The name `skin` is kept under.
    pub skin_name: Option<String>,
}

impl UiState {
    pub fn look(&self) -> MiniLook {
        if let Some(skin) = self.skin.as_ref().filter(|_| self.mini_skin) {
            let has = |sheet| skin.sheets.contains_key(&sheet);
            MiniLook::Skin {
                eq: self.mini_eq && has(Sheet::Eqmain),
                pl: self.mini_pl && has(Sheet::Pledit),
            }
        } else if self.mini_wide {
            MiniLook::Wide
        } else {
            MiniLook::Tall
        }
    }
}

impl Default for UiState {
    fn default() -> Self {
        Self {
            keys_shown: false,
            picks: Default::default(),
            space_tip: false,
            space_tip_done: false,
            volume: crate::Volume::new(100.0),
            corner_peek: false,
            playlist_grid: false,
            grid_tile: 180.0,
            panel_pref: false,
            panel_over: false,
            panel_queue: false,
            panel_wide: true,
            mini: false,
            mini_wide: false,
            mini_skin: false,
            skin: None,
            mini_eq: false,
            mini_pl: false,
            skin_name: None,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum ShellMsg {
    ShowKeys(bool),
    /// The slider moved: 0..100.
    SetVolume(f32),
    VolumeStep(f32),
    ToggleMute,
    /// The play or pause button was clicked with the pointer: toggles playback and shows the Space tip once.
    /// Every pointer play/pause button sends this, not `audio::Command::Toggle`, so the tip cannot be missed.
    PlayClicked,
    CloseTip,
    /// The panel button: docked, it shows or hides the panel and keeps the choice; narrow, it lies over the page.
    TogglePanel,
    /// The window crossed the width the panel docks at.
    Wide(bool),
    /// Esc or a click beside the panel lying over the page.
    CloseOver,
    /// "Open queue ›": the queue takes the panel's place.
    OpenQueue,
    /// Shrinks the window into the mini player, or brings the full app back.
    Mini(bool),
    /// The next mini player look: tall, wide, then the Winamp skin if one is loaded.
    MiniShape,
    /// Opens the mini player in this skin, or in our own look.
    WearSkin(Option<(String, Arc<Skin>)>),
    /// A kept skin was deleted.
    SkinRemoved(String),
    /// Shows or hides the skin's equalizer or playlist window.
    MiniEq,
    MiniPl,
}

fn volume_effects(level: f32, pref: bool) -> Vec<Effect> {
    let mut out = vec![Effect::Player(audio::Command::SetVolume(level / 100.0))];
    if pref {
        out.push(Effect::Pref(Pref::Volume(level.round() as i32)));
    }
    out
}

fn resized(ui: &UiState, pref: Pref) -> Vec<Effect> {
    let mut out = vec![Effect::Pref(pref)];
    if ui.mini {
        out.push(Effect::Window(WindowOp::Mini(Some(ui.look()))));
    }
    out
}

pub(crate) fn update(ui: &mut UiState, m: ShellMsg) -> Vec<Effect> {
    match m {
        ShellMsg::ShowKeys(on) => {
            ui.keys_shown = on;
            vec![]
        }
        ShellMsg::SetVolume(v) => volume_effects(ui.volume.change(v), true),
        ShellMsg::VolumeStep(by) => volume_effects(ui.volume.step(by), true),
        ShellMsg::ToggleMute => volume_effects(ui.volume.toggle_mute(), false),
        ShellMsg::PlayClicked => {
            let mut out = vec![Effect::Player(audio::Command::Toggle)];
            if !ui.space_tip_done {
                ui.space_tip_done = true;
                ui.space_tip = true;
                out.push(Effect::Pref(Pref::SpaceTipShown));
                out.push(Effect::After(
                    Duration::from_secs(7),
                    Box::new(crate::Msg::Shell(ShellMsg::CloseTip)),
                ));
            }
            out
        }
        ShellMsg::CloseTip => {
            ui.space_tip = false;
            vec![]
        }
        ShellMsg::TogglePanel if ui.panel_wide => {
            ui.panel_pref = !ui.panel_pref;
            vec![Effect::Pref(Pref::SidePanel(ui.panel_pref))]
        }
        ShellMsg::TogglePanel => {
            ui.panel_over = !ui.panel_over;
            vec![]
        }
        ShellMsg::Wide(on) => {
            ui.panel_wide = on;
            ui.panel_over = false;
            vec![]
        }
        ShellMsg::CloseOver => {
            ui.panel_over = false;
            vec![]
        }
        ShellMsg::Mini(on) => {
            ui.mini = on;
            vec![Effect::Window(WindowOp::Mini(on.then(|| ui.look())))]
        }
        ShellMsg::MiniShape => {
            let mut prefs = vec![];
            match ui.look() {
                MiniLook::Tall => {
                    ui.mini_wide = true;
                    prefs.push(Pref::MiniWide(true));
                }
                MiniLook::Wide => {
                    ui.mini_wide = false;
                    prefs.push(Pref::MiniWide(false));
                    if ui.skin.is_some() {
                        ui.mini_skin = true;
                        prefs.push(Pref::MiniSkin(true));
                    }
                }
                MiniLook::Skin { .. } => {
                    ui.mini_skin = false;
                    ui.mini_wide = false;
                    prefs.push(Pref::MiniSkin(false));
                }
            }
            let mut out = vec![Effect::Window(WindowOp::Mini(Some(ui.look())))];
            out.extend(prefs.into_iter().map(Effect::Pref));
            out
        }
        ShellMsg::WearSkin(chosen) => {
            let mut prefs = vec![];
            ui.mini_skin = chosen.is_some();
            if let Some((name, skin)) = chosen {
                prefs.push(Pref::SkinName(Some(name.clone())));
                (ui.skin_name, ui.skin) = (Some(name), Some(skin));
            }
            prefs.push(Pref::MiniSkin(ui.mini_skin));
            ui.mini = true;
            let mut out: Vec<Effect> = prefs.into_iter().map(Effect::Pref).collect();
            out.push(Effect::Window(WindowOp::Mini(Some(ui.look()))));
            out
        }
        ShellMsg::SkinRemoved(name) => {
            if ui.skin_name.as_ref() != Some(&name) {
                return vec![];
            }
            (ui.skin, ui.skin_name, ui.mini_skin) = (None, None, false);
            vec![Effect::Pref(Pref::SkinName(None)), Effect::Pref(Pref::MiniSkin(false))]
        }
        ShellMsg::MiniEq => {
            ui.mini_eq = !ui.mini_eq;
            resized(ui, Pref::MiniEq(ui.mini_eq))
        }
        ShellMsg::MiniPl => {
            ui.mini_pl = !ui.mini_pl;
            resized(ui, Pref::MiniPl(ui.mini_pl))
        }
        ShellMsg::OpenQueue => {
            ui.panel_over = false;
            ui.panel_queue = true;
            vec![]
        }
    }
}
