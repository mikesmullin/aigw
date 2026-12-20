use serde_json::{json, Value};

fn labels_of(raw: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for part in raw.split(',') {
        let Some((k, v)) = part.split_once('=') else { continue };
        let v = v.trim().trim_matches('"').replace("\\\"", "\"");
        out.push((k.trim().to_string(), v));
    }
    out
}

fn label<'a>(labels: &'a [(String, String)], name: &str) -> &'a str {
    labels
        .iter()
        .find(|(k, _)| k == name)
        .map(|(_, v)| v.as_str())
        .unwrap_or_default()
}

fn parse_prometheus(text: &str) -> Value {
    let mut cpu = 0.0f64;
    let mut cpu_name = String::new();
    let mut cpu_temp: Option<f64> = None;
    let mut cpu_cores: std::collections::BTreeMap<usize, f64> = std::collections::BTreeMap::new();
    let mut mem_total = 0f64;
    let mut mem_used = 0f64;
    let mut uptime = 0f64;
    let mut disks: Vec<Value> = Vec::new();
    let mut gpus: Vec<Value> = Vec::new();
    let mut models: Vec<Value> = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((head, value)) = line.rsplit_once(' ') else {
            continue;
        };
        let Ok(value) = value.trim().parse::<f64>() else {
            continue;
        };
        let (name, labels) = match head.split_once('{') {
            Some((name, rest)) => (name, labels_of(rest.trim_end_matches('}'))),
            None => (head, Vec::new()),
        };
        match name {
            "host_cpu_usage_ratio" => cpu = value,
            "host_cpu_name" => cpu_name = label(&labels, "name").to_string(),
            "host_cpu_temp_celsius" => cpu_temp = Some(value),
            "host_cpu_core_ratio" => {
                if let Ok(core) = label(&labels, "core").parse::<usize>() {
                    cpu_cores.insert(core, value);
                }
            }
            "host_mem_bytes" => match label(&labels, "which") {
                "total" => mem_total = value,
                "used" => mem_used = value,
                _ => {}
            },
            "host_disk_bytes" => {
                let mp = label(&labels, "mountpoint").to_string();
                let idx = disks
                    .iter()
                    .position(|d| d.get("mount").and_then(Value::as_str) == Some(mp.as_str()));
                let idx = match idx {
                    Some(i) => i,
                    None => {
                        disks.push(json!({"mount": mp, "total": 0.0, "used": 0.0}));
                        disks.len() - 1
                    }
                };
                let key = label(&labels, "which");
                if disks[idx].get(key).is_some() {
                    disks[idx][key] = json!(value);
                }
            }
            "gpu_utilization_ratio" | "gpu_mem_bytes" | "gpu_temp_celsius" | "gpu_power_watts" | "gpu_name" => {
                let gpu = label(&labels, "gpu").to_string();
                let idx = match gpus
                    .iter()
                    .position(|g| g.get("gpu").and_then(Value::as_str) == Some(gpu.as_str()))
                {
                    Some(i) => i,
                    None => {
                        gpus.push(json!({"gpu": gpu}));
                        gpus.len() - 1
                    }
                };
                match name {
                    "gpu_name" => gpus[idx]["name"] = json!(label(&labels, "name")),
                    "gpu_utilization_ratio" => gpus[idx]["util"] = json!(value),
                    "gpu_temp_celsius" => gpus[idx]["temp"] = json!(value),
                    "gpu_power_watts" => gpus[idx]["power"] = json!(value),
                    _ => match label(&labels, "which") {
                        "total" => gpus[idx]["memTotal"] = json!(value),
                        "used" => gpus[idx]["memUsed"] = json!(value),
                        _ => {}
                    },
                }
            }
            "aigw_uptime_seconds" => uptime = value,
            "aigw_model_in_flight" | "aigw_model_waiting" => {
                let r = label(&labels, "ref").to_string();
                let idx = match models
                    .iter()
                    .position(|m| m.get("ref").and_then(Value::as_str) == Some(r.as_str()))
                {
                    Some(i) => i,
                    None => {
                        models.push(json!({"ref": r, "inFlight": 0.0, "waiting": 0.0}));
                        models.len() - 1
                    }
                };
                let key = if name == "aigw_model_in_flight" { "inFlight" } else { "waiting" };
                models[idx][key] = json!(value);
            }
            _ => {}
        }
    }
    json!({
        "cpu": cpu,
        "cpuName": cpu_name,
        "cpuTemp": cpu_temp,
        "cpuCores": cpu_cores.into_values().collect::<Vec<f64>>(),
        "mem": {"total": mem_total, "used": mem_used},
        "disks": disks,
        "gpus": gpus,
        "models": models,
        "uptime": uptime,
    })
}

const HISTORY: usize = 120;

fn history() -> &'static std::sync::Mutex<std::collections::VecDeque<Value>> {
    static H: std::sync::OnceLock<std::sync::Mutex<std::collections::VecDeque<Value>>> =
        std::sync::OnceLock::new();
    H.get_or_init(|| std::sync::Mutex::new(std::collections::VecDeque::new()))
}

fn history_of(samples: &std::collections::VecDeque<Value>) -> Value {
    let mut cpu: Vec<Value> = Vec::new();
    let mut cpu_cores: Vec<Vec<Value>> = Vec::new();
    let mut seen = 0usize;
    let mut mem_used: Vec<Value> = Vec::new();
    let mut gpus: Vec<Value> = Vec::new();
    for s in samples {
        cpu.push(s.get("cpu").cloned().unwrap_or(json!(0.0)));
        let cores = s.get("cpuCores").and_then(Value::as_array);
        let n = cores.map(|a| a.len()).unwrap_or(0);
        while cpu_cores.len() < n {
            cpu_cores.push(vec![json!(0.0); seen]);
        }
        for (i, row) in cpu_cores.iter_mut().enumerate() {
            row.push(
                cores
                    .and_then(|a| a.get(i))
                    .cloned()
                    .unwrap_or(json!(0.0)),
            );
        }
        seen += 1;
        mem_used.push(s.pointer("/mem/used").cloned().unwrap_or(json!(0.0)));
        if let Some(rows) = s.get("gpus").and_then(Value::as_array) {
            for g in rows {
                let id = g.get("gpu").and_then(Value::as_str).unwrap_or_default().to_string();
                let idx = match gpus
                    .iter()
                    .position(|x| x.get("gpu").and_then(Value::as_str) == Some(id.as_str()))
                {
                    Some(i) => i,
                    None => {
                        gpus.push(json!({"gpu": id, "util": [], "memUsed": []}));
                        gpus.len() - 1
                    }
                };
                let util = g.get("util").cloned().unwrap_or(json!(0.0));
                let used = g.get("memUsed").cloned().unwrap_or(json!(0.0));
                if let Some(arr) = gpus[idx].get_mut("util").and_then(Value::as_array_mut) {
                    arr.push(util);
                }
                if let Some(arr) = gpus[idx].get_mut("memUsed").and_then(Value::as_array_mut) {
                    arr.push(used);
                }
            }
        }
    }
    json!({"cpu": cpu, "cpuCores": cpu_cores, "memUsed": mem_used, "gpus": gpus})
}

pub fn snapshot(text: &str) -> Value {
    let sample = parse_prometheus(text);
    let mut guard = history().lock().unwrap();
    if guard.len() >= HISTORY { guard.pop_front(); }
    guard.push_back(sample.clone());
    let hist = history_of(&guard);
    drop(guard);
    let mut out = sample;
    if let Some(map) = out.as_object_mut() {
        map.insert("available".into(), json!(true));
        map.insert("history".into(), hist);
    }
    out
}
