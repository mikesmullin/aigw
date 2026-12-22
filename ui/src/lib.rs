use rustex1_kit::{self as kit, App, Def, Runtime, mjs, js};
use rustex1_kit::h::{lit, m};
use wasm_bindgen::prelude::*;
use aigw_ui_components::{runtime_panel, metrics_panel, sparkline};
mod helpers;

struct Ui;
fn put(key: &str, value: JsValue) {
    let s = mjs::store_ref("runtime");
    if js_sys::JSON::stringify(&js::get(&s, key)).ok() != js_sys::JSON::stringify(&value).ok() {
        js::set(&s, key, &value);
        mjs::redraw();
    }
}
fn refresh() {
    kit::api::get("/runtime/api/state", None, |v| put("runtime", v));
    kit::api::get("/runtime/api/metrics", None, |v| put("metrics", v));
    let s = mjs::store_ref("runtime");
    let alias = js::get_str(&s, "logAlias");
    if !alias.is_empty() { fetch_log(&alias); }
}
fn fetch_log(alias: &str) {
    let want = alias.to_string();
    kit::api::get(&format!("/runtime/api/logs/{alias}"), None, move |v| {
        let s = mjs::store_ref("runtime");
        if js::get_str(&s, "logAlias") == want { put("logText", js::get(&v, "text")); }
    });
}
fn toggle(this: JsValue, args: js_sys::Array) -> JsValue {
    let alias = js::arg_str(&args, 0);
    if alias.is_empty() || js::get_bool(&this, "rtBusy") { return JsValue::UNDEFINED; }
    post_toggle(&alias);
    JsValue::UNDEFINED
}
const FAVS_KEY: &str = "aigw.favModels";
fn storage() -> Option<JsValue> {
    let w: JsValue = js::window().into();
    let storage = js::get(&w, "localStorage");
    if js::is_missing(&storage) { None } else { Some(storage) }
}
fn favs_from_storage() -> JsValue {
    let out: JsValue = js::obj().into();
    if let Some(storage) = storage() {
        let raw = js::call(&storage, "getItem", &[JsValue::from_str(FAVS_KEY)]);
        if let Some(text) = raw.as_string() {
            if let Ok(parsed) = js_sys::JSON::parse(&text) {
                if parsed.is_object() {
                    if let Ok(keys) = js_sys::Reflect::own_keys(&parsed) {
                        for k in keys.iter() {
                            let key = k.as_string().unwrap_or_default();
                            if js::get_bool(&parsed, &key) {
                                js::set(&out, &key, &JsValue::from_bool(true));
                            }
                        }
                    }
                }
            }
        }
    }
    out
}
fn favs_to_storage(favs: &JsValue) {
    if let Some(storage) = storage() {
        if let Ok(json) = js_sys::JSON::stringify(favs) {
            let text: JsValue = json.into();
            if let Some(s) = text.as_string() {
                js::call(&storage, "setItem", &[JsValue::from_str(FAVS_KEY), JsValue::from_str(&s)]);
            }
        }
    }
}
fn toggle_fav(_this: JsValue, args: js_sys::Array) -> JsValue {
    let reference = js::arg_str(&args, 0);
    if reference.is_empty() { return JsValue::UNDEFINED; }
    let store = mjs::store_ref("runtime");
    let favs = js::get(&store, "favs");
    let next: JsValue = js::obj().into();
    if let Ok(keys) = js_sys::Reflect::own_keys(&favs) {
        for k in keys.iter() {
            let key = k.as_string().unwrap_or_default();
            if key != reference && js::get_bool(&favs, &key) {
                js::set(&next, &key, &JsValue::from_bool(true));
            }
        }
    }
    if !js::get_bool(&favs, &reference) {
        js::set(&next, &reference, &JsValue::from_bool(true));
    }
    favs_to_storage(&next);
    put("favs", next);
    JsValue::UNDEFINED
}
fn phase(runtime: &JsValue, alias: &str) -> String {
    let presets = js::get(&js::get(runtime, "state"), "presets");
    if !js_sys::Array::is_array(&presets) { return String::new(); }
    for row in js_sys::Array::from(&presets).iter() {
        if js::get_str(&row, "alias") == alias { return js::get_str(&row, "phase"); }
    }
    String::new()
}
fn post_toggle(alias: &str) {
    let store = mjs::store_ref("runtime");
    let action = if matches!(phase(&js::get(&store, "runtime"), alias).as_str(), "running" | "starting") { "stop" } else { "start" };
    js::set_bool(&store, "rtBusy", true);
    js::set_str(&store, "rtError", "");
    kit::api::post_json(&format!("/runtime/api/presets/{alias}/{action}"), &js::obj().into(), |v| {
        let s = mjs::store_ref("runtime");
        js::set_bool(&s, "rtBusy", false);
        let mut error = js::get_str(&v, "error");
        if error.is_empty() { error = js::get_str(&js::get(&v, "error"), "message"); }
        js::set_str(&s, "rtError", &error);
        refresh();
    });
}
fn load_log(this: JsValue, args: js_sys::Array) -> JsValue {
    let alias = js::arg_str(&args, 0);
    if js::get_str(&this, "logAlias") == alias {
        js::set_str(&this, "logAlias", "");
    } else {
        js::set_str(&this, "logAlias", &alias);
        fetch_log(&alias);
    }
    sync_log_url(&js::get_str(&this, "logAlias"));
    JsValue::UNDEFINED
}
/// Persist the open log in `?log=<alias>` (replaceState: no history spam).
/// Slugs only — the alias lands in a fetch path, so anything else is dropped.
fn sync_log_url(alias: &str) {
    let w: JsValue = js::window().into();
    let location = js::get(&w, "location");
    if js::is_missing(&location) {
        return;
    }
    let path = js::get_str(&location, "pathname");
    let path = if path.is_empty() {
        "/runtime".to_string()
    } else {
        path
    };
    let url = if alias.is_empty() {
        path
    } else {
        format!("{path}?log={alias}")
    };
    let history = js::get(&w, "history");
    if js::is_missing(&history) {
        return;
    }
    js::call(
        &history,
        "replaceState",
        &[JsValue::NULL, JsValue::from_str(""), JsValue::from_str(&url)],
    );
}
fn read_log_param() -> String {
    let w: JsValue = js::window().into();
    let location = js::get(&w, "location");
    if js::is_missing(&location) {
        return String::new();
    }
    js::get_str(&location, "search")
        .trim_start_matches('?')
        .split('&')
        .find_map(|kv| {
            let (k, v) = kv.split_once('=')?;
            (k == "log").then(|| v.trim().to_string())
        })
        .filter(|v| {
            !v.is_empty()
                && v.chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
        })
        .unwrap_or_default()
}
fn inject(name: &str, css: &str) {
    let doc = js::document();
    let id = format!("css-{name}");
    let mut el = js::call(&doc, "getElementById", &[JsValue::from_str(&id)]);
    if el.is_null() {
        el = js::call(&doc, "createElement", &[JsValue::from_str("style")]);
        js::set_str(&el, "id", &id);
        js::call(&js::get(&doc, "head"), "append", &[el.clone()]);
    }
    js::set_str(&el, "textContent", css);
}
impl App for Ui {
    fn register_stores(&self, rt: &mut Runtime) {
        let mut d = Def::new().named("runtime");
        d.val("runtime", &js::obj().into()).val("metrics", &js::obj().into())
            .val("favs", &favs_from_storage())
            .str("rtError", "").bool("rtBusy", false)
            .str("logAlias", "").str("logText", "")
            .method("togglePreset", toggle).method("loadLog", load_log)
            .method("toggleFav", toggle_fav)
            .method("pct", helpers::fmt_pct).method("gib", helpers::fmt_gib).method("dur", helpers::fmt_dur)
            .method("gbPair", helpers::fmt_gb_pair).method("spark", helpers::spark_points)
            .method("sizePair", helpers::fmt_size_pair)
            .method("phaseCount", helpers::count_phase)
            .method("tempPair", helpers::fmt_temp_pair).method("tempTone", helpers::fmt_temp_tone)
            .method("tempFrac", helpers::fmt_temp_frac);
        rt.store("runtime", &d.finish());
    }
    fn register_components(&self, _: &mut Runtime) {
        inject("runtime-panel", runtime_panel::CSS);
        inject("metrics-panel", metrics_panel::CSS);
        inject("sparkline", sparkline::CSS);
    }
    fn register_routes(&self, rt: &mut Runtime) {
        mjs::router_set_mode("path");
        rt.route("/runtime", "aigw", |_| {
            let mut d = Def::new().named("route /runtime");
            d.tree(m("div").attr("id", "runtime").kids(vec![
                m("header").class("rt-page-head").kids({
                    let mut kids = vec![m("h1").class("rt-page-title").kids(vec![
                        m("i")
                            .bind("class", "'ph ph-fill ph-circle rt-live-dot ' + ($store.runtime.metrics.available ? 'is-live' : 'is-down')")
                            .bind("title", "($store.runtime.metrics.available ? 'live' : 'down')"),
                        m("span").child(lit("AIGW")),
                    ])];
                    kids.extend(runtime_panel::summary_spans("$store.runtime"));
                    kids
                }),
                m("main").class("rt-page-body").kids(vec![
                    m("section").class("rt-page-col")
                    .bind("data-nolog", "$store.runtime.logAlias ? null : '1'")
                    .kids({
                        let mut kids = metrics_panel::parts("$store.runtime");
                        kids.push(runtime_panel::middle("$store.runtime"));
                        kids.extend(runtime_panel::bottom("$store.runtime"));
                        kids
                    }),
                ]),
            ]));
            d.finish()
        });
    }
    fn started(&self, rt: &mut Runtime) { refresh(); let initial = read_log_param(); if !initial.is_empty() { let s = mjs::store_ref("runtime"); js::set_str(&s, "logAlias", &initial); fetch_log(&initial); } rt.every(2000.0, refresh); }
    fn boot_toast(&self) -> Option<(String, String)> { None }
    fn kit_dev_telemetry(&self) -> bool { false }
}
#[wasm_bindgen]
pub fn boot(m: JsValue, router: JsValue, hooks: JsValue, opts: JsValue) -> Result<(), JsValue> {
    kit::boot(m, router, hooks, opts, &Ui)
}
