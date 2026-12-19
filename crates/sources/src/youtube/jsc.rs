//! YouTube's link challenges (`n` and the signature), solved by yt-dlp's solver script (`assets/ejs`) in QuickJS.
//! A player script is cut down once ("preprocessed"); after that only the small cut is run.

use crate::{Result, SourceError};
use rquickjs::{Context, Function, Object, Runtime};

const LIB: &str = include_str!("../../assets/ejs/lib.min.js");
const CORE: &str = include_str!("../../assets/ejs/core.min.js");
const SHIM: &str = r#"
function require(name) { const r = (lib?.lib ?? lib)[name]; if (!r) throw `Missing library: ${name}`; return r; }
if (typeof structuredClone !== "function") { globalThis.structuredClone = (x) => JSON.parse(JSON.stringify(x)); }
"#;

fn js_err(e: rquickjs::Error) -> SourceError {
    SourceError::NoAudio(format!("link solver: {e}"))
}

fn engine() -> Result<(Runtime, Context)> {
    let rt = Runtime::new().map_err(js_err)?;
    rt.set_memory_limit(1 << 30);
    rt.set_max_stack_size(8 << 20);
    let ctx = Context::full(&rt).map_err(js_err)?;
    Ok((rt, ctx))
}

/// The player script cut down to the two challenge functions, ready for [`solve`].
pub fn preprocess(player: &str) -> Result<String> {
    let (_rt, ctx) = engine()?;
    ctx.with(|ctx| {
        ctx.eval::<(), _>(format!("{LIB}\n{SHIM}\n{CORE}")).map_err(js_err)?;
        ctx.globals().set("_player", player).map_err(js_err)?;
        let out: Object = ctx
            .eval(r#"jsc.default({type: "player", player: _player, requests: [], output_preprocessed: true})"#)
            .map_err(|e| js_err(caught(&ctx, e)))?;
        out.get::<_, String>("preprocessed_player").map_err(js_err)
    })
}

/// Answers for each `(kind, challenge)`, kind being `"n"` or `"sig"`, in the same order.
pub fn solve(preprocessed: &str, challenges: &[(&str, &str)]) -> Result<Vec<String>> {
    let (_rt, ctx) = engine()?;
    ctx.with(|ctx| {
        ctx.globals().set("_pre", preprocessed).map_err(js_err)?;
        let fns: Object = ctx
            .eval(r#"(() => { const r = {n: null, sig: null}; Function("_result", _pre)(r); return r; })()"#)
            .map_err(|e| js_err(caught(&ctx, e)))?;
        challenges
            .iter()
            .map(|(kind, input)| {
                let f: Function = fns.get(*kind).map_err(js_err)?;
                f.call::<_, String>((*input,)).map_err(|e| js_err(caught(&ctx, e)))
            })
            .collect()
    })
}

/// A thrown JS value turned into its message, so a failure says why.
fn caught(ctx: &rquickjs::Ctx<'_>, e: rquickjs::Error) -> rquickjs::Error {
    if !e.is_exception() {
        return e;
    }
    let v = ctx.catch();
    let msg = v
        .as_exception()
        .and_then(|x| x.message())
        .or_else(|| v.as_string().and_then(|s| s.to_string().ok()))
        .unwrap_or_else(|| "unknown error".into());
    rquickjs::Error::new_from_js_message("solver", "result", msg)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Needs a downloaded player script: `PLAYER_JS=/path/base.js cargo test -p sources jsc -- --ignored --nocapture`.
    #[test]
    #[ignore = "needs a real player script"]
    fn solves_a_real_player() {
        let raw = std::fs::read_to_string(std::env::var("PLAYER_JS").unwrap()).unwrap();
        let t = std::time::Instant::now();
        let pre = preprocess(&raw).unwrap();
        eprintln!("preprocess {:?}, {} bytes", t.elapsed(), pre.len());
        let t = std::time::Instant::now();
        let out = solve(&pre, &[("n", "t2-TPw1TTuZR--qT"), ("sig", "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA")]).unwrap();
        eprintln!("solve {:?}: {out:?}", t.elapsed());
        assert_eq!(out[0], "wrw5l2iFk9aL0c"); // deno gave the same for player 32ecd6ef (tcl)
    }
}
