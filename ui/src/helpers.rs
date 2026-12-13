use wasm_bindgen::prelude::*;
use rustex1_kit::js;
pub fn spark_points(_this: JsValue, args: js_sys::Array) -> JsValue {
    let raw = js::arg(&args, 0);
    let max = js::arg_num(&args, 1, 0.0);
    if !js_sys::Array::is_array(&raw) {
        return JsValue::from_str("");
    }
    let rows = js_sys::Array::from(&raw);
    let n = rows.length() as usize;
    if n < 2 {
        return JsValue::from_str("");
    }
    let values: Vec<f64> = rows.iter().map(|r| r.as_f64().unwrap_or(0.0)).collect();
    let peak = if max > 0.0 {
        max
    } else {
        values.iter().cloned().fold(0.0f64, f64::max).max(1e-9)
    };
    let step = 100.0 / (n as f64 - 1.0);
    let mut out = String::with_capacity(n * 14);
    for (i, v) in values.iter().enumerate() {
        if i > 0 {
            out.push(' ');
        }
        let y = (100.0 - 100.0 * (v / peak)).clamp(0.0, 100.0);
        out.push_str(&format!("{:.2},{:.2}", i as f64 * step, y));
    }
    JsValue::from_str(&out)
}

pub fn fmt_pct(_this: JsValue, args: js_sys::Array) -> JsValue {
    let ratio = js::arg_num(&args, 0, 0.0);
    JsValue::from_str(&format!("{}%", (ratio.clamp(0.0, 1.0) * 100.0).round() as i64))
}

pub fn fmt_gib(_this: JsValue, args: js_sys::Array) -> JsValue {
    let bytes = js::arg_num(&args, 0, 0.0);
    JsValue::from_str(&format!("{:.1}", bytes / 1_073_741_824.0))
}

pub fn fmt_dur(_this: JsValue, args: js_sys::Array) -> JsValue {
    let secs = js::arg_num(&args, 0, 0.0).max(0.0) as u64;
    let text = if secs >= 3600 {
        format!("{}h {:02}m", secs / 3600, (secs % 3600) / 60)
    } else if secs >= 60 {
        format!("{}m {:02}s", secs / 60, secs % 60)
    } else {
        format!("{secs}s")
    };
    JsValue::from_str(&text)
}

pub fn count_phase(_this: JsValue, args: js_sys::Array) -> JsValue {
    let list = js::arg(&args, 0);
    let want = js::arg_str(&args, 1);
    if !js_sys::Array::is_array(&list) {
        return JsValue::from(0.0);
    }
    let n = js_sys::Array::from(&list)
        .iter()
        .filter(|row| js::get_str(row, "phase") == want)
        .count();
    JsValue::from(n as f64)
}

pub fn fmt_gb_pair(_this: JsValue, args: js_sys::Array) -> JsValue {
    let used = js::arg_num(&args, 0, 0.0);
    let total = js::arg_num(&args, 1, 0.0);
    let gb = |v: f64| (v / 1_073_741_824.0).round() as i64;
    JsValue::from_str(&format!("{}/{}GB", gb(used), gb(total)))
}
