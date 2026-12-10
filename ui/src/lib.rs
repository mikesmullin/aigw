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
fn select(this: JsValue, args: js_sys::Array) -> JsValue {
    let alias = js::arg_str(&args, 0);
    let current = js::get_str(&this, "rtSelected");
    js::set_str(&this, "rtSelected", if current == alias { "" } else { &alias });
    js::set_str(&this, "rtError", "");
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
fn sel_phase(_: JsValue, args: js_sys::Array) -> JsValue {
    JsValue::from_str(&phase(&js::arg(&args, 0), &js::arg_str(&args, 1)))
}
fn sel_running(_: JsValue, args: js_sys::Array) -> JsValue {
    JsValue::from_bool(matches!(phase(&js::arg(&args, 0), &js::arg_str(&args, 1)).as_str(), "running" | "starting"))
}
fn toggle(this: JsValue, _: js_sys::Array) -> JsValue {
    let alias = js::get_str(&this, "rtSelected");
    if alias.is_empty() || js::get_bool(&this, "rtBusy") { return JsValue::UNDEFINED; }
    let action = if matches!(phase(&js::get(&this, "runtime"), &alias).as_str(), "running" | "starting") { "stop" } else { "start" };
    js::set_bool(&this, "rtBusy", true);
    kit::api::post_json(&format!("/runtime/api/presets/{alias}/{action}"), &js::obj().into(), |v| {
        let s = mjs::store_ref("runtime");
        js::set_bool(&s, "rtBusy", false);
        let mut error = js::get_str(&v, "error");
        if error.is_empty() { error = js::get_str(&js::get(&v, "error"), "message"); }
        js::set_str(&s, "rtError", &error);
        refresh();
    });
    JsValue::UNDEFINED
}
fn load_log(this: JsValue, args: js_sys::Array) -> JsValue {
    let alias = js::arg_str(&args, 0);
    js::set_str(&this, "logAlias", &alias);
    fetch_log(&alias);
    JsValue::UNDEFINED
}
fn close_log(this: JsValue, _: js_sys::Array) -> JsValue {
    js::set_str(&this, "logAlias", "");
    JsValue::UNDEFINED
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
            .str("rtSelected", "").str("rtError", "").bool("rtBusy", false)
            .str("logAlias", "").str("logText", "")
            .method("selectPreset", select).method("selPhase", sel_phase).method("selRunning", sel_running)
            .method("togglePreset", toggle).method("loadLog", load_log).method("closeLog", close_log)
            .method("pct", helpers::fmt_pct).method("gib", helpers::fmt_gib).method("dur", helpers::fmt_dur)
            .method("gbPair", helpers::fmt_gb_pair).method("spark", helpers::spark_points)
            .method("phaseCount", helpers::count_phase);
        rt.store("runtime", &d.finish());
    }
    fn register_components(&self, _: &mut Runtime) {
        inject("runtime-panel", runtime_panel::CSS);
        inject("metrics-panel", metrics_panel::CSS);
        inject("sparkline", sparkline::CSS);
    }
    fn register_routes(&self, rt: &mut Runtime) {
        mjs::router_set_mode("path");
        rt.route("/runtime", "Runtime", |_| {
            let mut d = Def::new().named("route /runtime");
            d.tree(m("div").attr("id", "runtime").kids(vec![
                m("header").class("rt-page-head").kids(vec![m("h1").class("rt-page-title").child(lit("runtime")), m("span").class("rt-page-note").child(lit("presets · models · gate · host + gpu"))]),
                m("main").class("rt-page-body").kids(vec![
                    m("section").class("rt-page-col").kids(runtime_panel::parts("$store.runtime")),
                    m("section").class("rt-page-col").kids(metrics_panel::parts("$store.runtime")),
                ]),
            ]));
            d.finish()
        });
    }
    fn started(&self, rt: &mut Runtime) { refresh(); rt.every(2000.0, refresh); }
    fn boot_toast(&self) -> Option<(String, String)> { None }
    fn kit_dev_telemetry(&self) -> bool { false }
}
#[wasm_bindgen]
pub fn boot(m: JsValue, router: JsValue, hooks: JsValue, opts: JsValue) -> Result<(), JsValue> {
    kit::boot(m, router, hooks, opts, &Ui)
}
