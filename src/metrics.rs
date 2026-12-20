
use std::ffi::CString;
use std::fmt::Write as _;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

const TTL: Duration = Duration::from_millis(800);

const DISK_FS: &[&str] = &[
    "ext2", "ext3", "ext4", "xfs", "btrfs", "zfs", "f2fs", "vfat", "ntfs", "ntfs3", "exfat",
];

#[derive(Clone)]
struct CpuTimes {
    total: u64,
    idle: u64,
}

#[derive(Clone)]
struct CpuSample {
    all: CpuTimes,
    cores: Vec<CpuTimes>,
}

struct Cache {
    at: Option<Instant>,
    text: String,
    prev_cpu: Option<CpuSample>,
}

fn cache() -> &'static Mutex<Cache> {
    static CACHE: OnceLock<Mutex<Cache>> = OnceLock::new();
    CACHE.get_or_init(|| {
        Mutex::new(Cache {
            at: None,
            text: String::new(),
            prev_cpu: None,
        })
    })
}

fn parse_cpu_line(line: &str) -> Option<CpuTimes> {
    let values: Vec<u64> = line
        .split_whitespace()
        .skip(1)
        .filter_map(|v| v.parse::<u64>().ok())
        .collect();
    if values.len() < 5 {
        return None;
    }
    let total: u64 = values.iter().sum();
    let idle = values[3] + values[4];
    Some(CpuTimes { total, idle })
}

fn read_cpu() -> Option<CpuSample> {
    let raw = std::fs::read_to_string("/proc/stat").ok()?;
    let mut all = None;
    let mut indexed: Vec<(usize, CpuTimes)> = Vec::new();
    for line in raw.lines() {
        if line.starts_with("cpu ") || line == "cpu" {
            all = parse_cpu_line(line);
        } else if let Some(rest) = line.strip_prefix("cpu") {
            let Some((idx, _)) = rest.split_once(' ') else { continue };
            let Ok(idx) = idx.parse::<usize>() else { continue };
            if let Some(times) = parse_cpu_line(line) {
                indexed.push((idx, times));
            }
        } else {
            break;
        }
    }
    indexed.sort_by_key(|(idx, _)| *idx);
    Some(CpuSample {
        all: all?,
        cores: indexed.into_iter().map(|(_, times)| times).collect(),
    })
}

fn cpu_ratio(prev: Option<&CpuTimes>, now: &CpuTimes) -> f64 {
    match prev {
        Some(p) if now.total > p.total => {
            let dt = (now.total - p.total) as f64;
            let di = now.idle.saturating_sub(p.idle) as f64;
            (1.0 - di / dt).clamp(0.0, 1.0)
        }
        _ => 0.0,
    }
}

fn read_cpu_name() -> Option<String> {
    let raw = std::fs::read_to_string("/proc/cpuinfo").ok()?;
    raw.lines().find_map(|line| {
        let (key, value) = line.split_once(':')?;
        (key.trim() == "model name")
            .then(|| value.trim().to_string())
            .filter(|v| !v.is_empty())
    })
}

fn read_cpu_temp() -> Option<f64> {
    const CPU_SENSORS: &[&str] = &[
        "k10temp", "coretemp", "zenpower", "cpu_thermal", "cpu-thermal", "soc_thermal",
    ];
    let read_milli = |path: &std::path::Path| -> Option<f64> {
        let raw = std::fs::read_to_string(path).ok()?;
        let v = raw.trim().parse::<f64>().ok()?;
        Some(v / 1000.0)
    };
    if let Ok(entries) = std::fs::read_dir("/sys/class/hwmon") {
        let mut dirs: Vec<_> = entries.flatten().map(|e| e.path()).collect();
        dirs.sort();
        for dir in dirs {
            let Ok(name) = std::fs::read_to_string(dir.join("name")) else { continue };
            if !CPU_SENSORS.contains(&name.trim()) {
                continue;
            }
            if let Some(v) = read_milli(&dir.join("temp1_input")) {
                return Some(v);
            }
            let mut temps: Vec<_> = std::fs::read_dir(&dir)
                .into_iter()
                .flatten()
                .flatten()
                .map(|e| e.path())
                .filter(|p| {
                    let f = p.file_name().and_then(|n| n.to_str()).unwrap_or_default();
                    f.starts_with("temp") && f.ends_with("_input")
                })
                .collect();
            temps.sort();
            for p in temps {
                if let Some(v) = read_milli(&p) {
                    return Some(v);
                }
            }
        }
    }
    if let Ok(entries) = std::fs::read_dir("/sys/class/thermal") {
        let mut dirs: Vec<_> = entries.flatten().map(|e| e.path()).collect();
        dirs.sort();
        for dir in dirs {
            let Ok(kind) = std::fs::read_to_string(dir.join("type")) else { continue };
            if !CPU_SENSORS.contains(&kind.trim()) {
                continue;
            }
            if let Some(v) = read_milli(&dir.join("temp")) {
                return Some(v);
            }
        }
    }
    None
}

fn read_mem() -> Option<(u64, u64)> {
    let raw = std::fs::read_to_string("/proc/meminfo").ok()?;
    let field = |name: &str| -> Option<u64> {
        raw.lines()
            .find(|l| l.starts_with(name))
            .and_then(|l| l.split_whitespace().nth(1))
            .and_then(|v| v.parse::<u64>().ok())
            .map(|kb| kb * 1024)
    };
    let total = field("MemTotal:")?;
    let available = field("MemAvailable:").or_else(|| field("MemFree:"))?;
    Some((total, total.saturating_sub(available)))
}

fn unescape_mount(p: &str) -> String {
    let bytes = p.as_bytes();
    let mut out = String::with_capacity(p.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'\\' && i + 3 < bytes.len() {
            if let Ok(v) = u8::from_str_radix(&p[i + 1..i + 4], 8) {
                out.push(v as char);
                i += 4;
                continue;
            }
        }
        out.push(bytes[i] as char);
        i += 1;
    }
    out
}

fn disk_usage(path: &str) -> Option<(u64, u64)> {
    let c = CString::new(path.as_bytes()).ok()?;
    let mut st: libc::statvfs = unsafe { std::mem::zeroed() };
    if unsafe { libc::statvfs(c.as_ptr(), &mut st) } != 0 {
        return None;
    }
    let frsize = st.f_frsize as u64;
    let total = st.f_blocks as u64 * frsize;
    let free = st.f_bfree as u64 * frsize;
    Some((total, total.saturating_sub(free)))
}

fn read_disks() -> Vec<(String, u64, u64)> {
    let Ok(raw) = std::fs::read_to_string("/proc/mounts") else {
        return Vec::new();
    };
    let mut out: Vec<(String, u64, u64)> = Vec::new();
    for line in raw.lines() {
        let parts: Vec<&str> = line.split_whitespace().collect();
        if parts.len() < 3 {
            continue;
        }
        let mp = unescape_mount(parts[1]);
        let fs = parts[2];
        if !DISK_FS.contains(&fs) || out.iter().any(|(m, _, _)| *m == mp) {
            continue;
        }
        if let Some((total, used)) = disk_usage(&mp) {
            out.push((mp, total, used));
        }
    }
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}

struct Gpu {
    index: String,
    name: String,
    util: f64,
    mem_total: f64,
    mem_used: f64,
    temp: Option<f64>,
    power: Option<f64>,
}

fn read_gpus() -> Vec<Gpu> {
    let out = std::process::Command::new("nvidia-smi")
        .args([
            "--query-gpu=index,utilization.gpu,memory.total,memory.used,temperature.gpu,power.draw,name",
            "--format=csv,noheader,nounits",
        ])
        .output();
    let Ok(out) = out else {
        return Vec::new();
    };
    if !out.status.success() {
        return Vec::new();
    }
    let num = |v: &str| -> Option<f64> {
        let v = v.trim();
        if v.is_empty() || v.contains('[') || v.eq_ignore_ascii_case("N/A") {
            None
        } else {
            v.parse::<f64>().ok()
        }
    };
    let text = String::from_utf8_lossy(&out.stdout);
    text.lines()
        .filter_map(|line| {
            let cols: Vec<&str> = line.split(',').collect();
            if cols.len() < 6 {
                return None;
            }
            Some(Gpu {
                index: cols[0].trim().to_string(),
                name: cols.get(6).map(|v| v.trim().to_string()).unwrap_or_default(),
                util: num(cols[1])?,
                mem_total: num(cols[2]).unwrap_or(0.0) * 1024.0 * 1024.0,
                mem_used: num(cols[3]).unwrap_or(0.0) * 1024.0 * 1024.0,
                temp: num(cols[4]),
                power: num(cols[5]),
            })
        })
        .collect()
}

fn label_value(v: &str) -> String {
    v.replace('\\', "\\\\").replace('"', "\\\"").replace('\n', " ")
}

fn build_host_text(prev_cpu: Option<CpuSample>) -> (String, Option<CpuSample>) {
    let cpu_now = read_cpu();
    let ratio = match (&prev_cpu, &cpu_now) {
        (Some(prev), Some(now)) => cpu_ratio(Some(&prev.all), &now.all),
        _ => 0.0,
    };

    let mut text = String::new();
    let _ = writeln!(
        text,
        "# HELP host_cpu_usage_ratio Host CPU utilisation aggregated across all cores over the last scraped interval."
    );
    let _ = writeln!(text, "# TYPE host_cpu_usage_ratio gauge");
    let _ = writeln!(text, "host_cpu_usage_ratio {:.4}", ratio);
    if let Some(name) = read_cpu_name() {
        let _ = writeln!(text, "# HELP host_cpu_name CPU model name.");
        let _ = writeln!(text, "# TYPE host_cpu_name gauge");
        let _ = writeln!(text, "host_cpu_name{{name=\"{}\"}} 1", label_value(&name));
    }
    if let Some(now) = &cpu_now {
        if !now.cores.is_empty() {
            let _ = writeln!(
                text,
                "# HELP host_cpu_core_ratio Per-core CPU utilisation over the last scraped interval."
            );
            let _ = writeln!(text, "# TYPE host_cpu_core_ratio gauge");
            for (i, core) in now.cores.iter().enumerate() {
                let prev = prev_cpu.as_ref().and_then(|p| p.cores.get(i));
                let _ = writeln!(text, "host_cpu_core_ratio{{core=\"{i}\"}} {:.4}", cpu_ratio(prev, core));
            }
        }
    }
    if let Some(temp) = read_cpu_temp() {
        let _ = writeln!(text, "# HELP host_cpu_temp_celsius CPU temperature.");
        let _ = writeln!(text, "# TYPE host_cpu_temp_celsius gauge");
        let _ = writeln!(text, "host_cpu_temp_celsius {:.1}", temp);
    }

    if let Some((total, used)) = read_mem() {
        let _ = writeln!(text, "# HELP host_mem_bytes Host memory in bytes.");
        let _ = writeln!(text, "# TYPE host_mem_bytes gauge");
        let _ = writeln!(text, "host_mem_bytes{{which=\"total\"}} {total}");
        let _ = writeln!(text, "host_mem_bytes{{which=\"used\"}} {used}");
    }

    let disks = read_disks();
    if !disks.is_empty() {
        let _ = writeln!(text, "# HELP host_disk_bytes Filesystem capacity in bytes.");
        let _ = writeln!(text, "# TYPE host_disk_bytes gauge");
        for (mp, total, used) in &disks {
            let mp = label_value(mp);
            let _ = writeln!(text, "host_disk_bytes{{mountpoint=\"{mp}\",which=\"total\"}} {total}");
            let _ = writeln!(text, "host_disk_bytes{{mountpoint=\"{mp}\",which=\"used\"}} {used}");
        }
    }

    let gpus = read_gpus();
    if !gpus.is_empty() {
        let _ = writeln!(text, "# HELP gpu_utilization_ratio GPU utilisation.");
        let _ = writeln!(text, "# TYPE gpu_utilization_ratio gauge");
        for g in &gpus {
            let _ = writeln!(
                text,
                "gpu_utilization_ratio{{gpu=\"{}\"}} {:.4}",
                g.index,
                (g.util / 100.0).clamp(0.0, 1.0)
            );
        }
        if gpus.iter().any(|g| !g.name.is_empty()) {
            let _ = writeln!(text, "# HELP gpu_name GPU model name.");
            let _ = writeln!(text, "# TYPE gpu_name gauge");
            for g in &gpus {
                if !g.name.is_empty() {
                    let _ = writeln!(
                        text,
                        "gpu_name{{gpu=\"{}\",name=\"{}\"}} 1",
                        g.index,
                        label_value(&g.name)
                    );
                }
            }
        }
        let _ = writeln!(text, "# HELP gpu_mem_bytes GPU memory in bytes.");
        let _ = writeln!(text, "# TYPE gpu_mem_bytes gauge");
        for g in &gpus {
            let _ = writeln!(text, "gpu_mem_bytes{{gpu=\"{}\",which=\"total\"}} {:.0}", g.index, g.mem_total);
            let _ = writeln!(text, "gpu_mem_bytes{{gpu=\"{}\",which=\"used\"}} {:.0}", g.index, g.mem_used);
        }
        let temps: Vec<&Gpu> = gpus.iter().filter(|g| g.temp.is_some()).collect();
        if !temps.is_empty() {
            let _ = writeln!(text, "# HELP gpu_temp_celsius GPU temperature.");
            let _ = writeln!(text, "# TYPE gpu_temp_celsius gauge");
            for g in temps {
                let _ = writeln!(text, "gpu_temp_celsius{{gpu=\"{}\"}} {:.0}", g.index, g.temp.unwrap_or(0.0));
            }
        }
        let powers: Vec<&Gpu> = gpus.iter().filter(|g| g.power.is_some()).collect();
        if !powers.is_empty() {
            let _ = writeln!(text, "# HELP gpu_power_watts GPU power draw.");
            let _ = writeln!(text, "# TYPE gpu_power_watts gauge");
            for g in powers {
                let _ = writeln!(text, "gpu_power_watts{{gpu=\"{}\"}} {:.2}", g.index, g.power.unwrap_or(0.0));
            }
        }
    }
    (text, cpu_now)
}

pub fn host_text() -> String {
    let (prev_cpu, cached) = {
        let cache = cache().lock().unwrap();
        let fresh = cache
            .at
            .map(|at| at.elapsed() < TTL && !cache.text.is_empty())
            .unwrap_or(false);
        (cache.prev_cpu.clone(), fresh.then(|| cache.text.clone()))
    };
    if let Some(text) = cached {
        return text;
    }
    let (text, prev_cpu) = build_host_text(prev_cpu);
    let mut cache = cache().lock().unwrap();
    cache.at = Some(Instant::now());
    cache.text = text.clone();
    cache.prev_cpu = prev_cpu;
    text
}

pub fn service_text(uptime_secs: u64, models: &[(String, usize, usize)]) -> String {
    let mut text = String::new();
    let _ = writeln!(text, "# HELP aigw_uptime_seconds Seconds since the gateway started.");
    let _ = writeln!(text, "# TYPE aigw_uptime_seconds gauge");
    let _ = writeln!(text, "aigw_uptime_seconds {uptime_secs}");
    let _ = writeln!(text, "# HELP aigw_model_in_flight Completions currently served per model.");
    let _ = writeln!(text, "# TYPE aigw_model_in_flight gauge");
    for (ref_, in_flight, _) in models {
        let _ = writeln!(
            text,
            "aigw_model_in_flight{{ref=\"{}\"}} {in_flight}",
            label_value(ref_)
        );
    }
    let _ = writeln!(text, "# HELP aigw_model_waiting Requests queued per model.");
    let _ = writeln!(text, "# TYPE aigw_model_waiting gauge");
    for (ref_, _, waiting) in models {
        let _ = writeln!(
            text,
            "aigw_model_waiting{{ref=\"{}\"}} {waiting}",
            label_value(ref_)
        );
    }
    text
}