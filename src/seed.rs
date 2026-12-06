//! `aigw seed` — one-shot merge of the two legacy configs into
//! `~/.config/aigw/config.yaml`.
//!
//! Sources:
//!   ~/.config/inference/config.yaml  (models: profiles → `local:` presets)
//!   ~/.config/agl/config.yaml        (providers → `remote:` providers)
//!
//! Rules (PLAN v8):
//! - args pass through verbatim — no category remapping, no port rewriting;
//!   collisions with aigw's bind are flagged in the output header + stderr.
//! - agl's `local-server`/`llama-server` providers are skipped: aigw replaces
//!   them (the `local:` namespace + its own bind).
//! - remote aliases are derived from model ids (first path segment when the id
//!   contains '/', else the full id) and flagged for hand review — they are
//!   not mechanically derivable in general.
//! - `default_model` comes from inference's `last_profile` (→ `local:<name>`)
//!   and is flagged for review.
//! - output is chmod 600 (it carries provider keys).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use anyhow::Result;
use serde_yaml::{Mapping, Number, Value};

use crate::config::expand_tilde;

pub struct SeedOpts {
    pub inference: PathBuf,
    pub agl: PathBuf,
    pub env: PathBuf,
    pub out: PathBuf,
    pub dry_run: bool,
    pub force: bool,
}

impl Default for SeedOpts {
    fn default() -> Self {
        Self {
            inference: expand_tilde("~/.config/inference/config.yaml").into(),
            agl: expand_tilde("~/.config/agl/config.yaml").into(),
            env: PathBuf::from(".env"),
            out: {
                let home = std::env::var("HOME").unwrap_or_default();
                PathBuf::from(home).join(".config/aigw/config.yaml")
            },
            dry_run: false,
            force: false,
        }
    }
}

fn vstr(s: &str) -> Value {
    Value::String(s.to_string())
}

fn vint(n: i64) -> Value {
    Value::Number(Number::from(n))
}

fn mapping(pairs: Vec<(Value, Value)>) -> Value {
    let mut m = Mapping::new();
    for (k, v) in pairs {
        m.insert(k, v);
    }
    Value::Mapping(m)
}

pub fn run(opts: &SeedOpts) -> Result<()> {
    if opts.out.exists() && !opts.force && !opts.dry_run {
        anyhow::bail!(
            "{} already exists — pass --force to overwrite",
            opts.out.display()
        );
    }

    let inference: Value = read_yaml(&opts.inference)?;
    let agl: Value = read_yaml_opt(&opts.agl)?;
    let dotenv = parse_dotenv(&opts.env);

    let listen_port = dotenv
        .get("PORT")
        .and_then(|p| p.parse::<u16>().ok())
        .unwrap_or(1234);
    let listen = format!("0.0.0.0:{listen_port}");

    // ---- local presets from inference profiles -----------------------------
    let mut local: Vec<(Value, Value)> = Vec::new();
    let mut collisions: Vec<(String, u16)> = Vec::new();
    let mut last_profile: Option<String> = None;

    if let Some(models) = inference.get("models").and_then(|m| m.as_mapping()) {
        for (k, v) in models {
            let Some(name) = k.as_str() else { continue };
            let Some(profile) = v.as_mapping() else { continue };
            let mut p: Vec<(Value, Value)> = Vec::new();
            p.push((vstr("id"), vstr(name)));
            for field in ["server_bin", "server_process", "artifact", "model", "mmproj", "draft"]
            {
                if let Some(fv) = profile
                    .iter()
                    .find(|(fk, _)| fk.as_str() == Some(field))
                    .and_then(|(_, fv)| fv.as_str())
                {
                    p.push((vstr(field), vstr(fv)));
                }
            }
            if let Some(cw) = profile
                .iter()
                .find(|(fk, _)| fk.as_str() == Some("context_window"))
                .map(|(_, cw)| cw.clone())
            {
                p.push((vstr("context_window"), cw));
            }
            p.push((vstr("concurrency"), vint(1)));
            let slot = profile
                .iter()
                .find(|(fk, _)| fk.as_str() == Some("slot"))
                .and_then(|(_, sv)| sv.as_str())
                .unwrap_or("llm");
            if slot.eq_ignore_ascii_case("llm") {
                p.push((vstr("llm"), Value::Bool(true)));
            }
            let args = profile
                .iter()
                .find(|(fk, _)| fk.as_str() == Some("args"))
                .map(|(_, a)| a.clone());
            if let Some(args) = &args {
                if let Some(port) = arg_port(args) {
                    if port == listen_port {
                        collisions.push((name.to_string(), port));
                    }
                }
                p.push((vstr("args"), args.clone()));
            }
            local.push((vstr(name), mapping(p)));
        }
    }
    if let Some(lp) = inference.get("last_profile").and_then(|x| x.as_str()) {
        last_profile = Some(lp.to_string());
    }

    // ---- remote providers from agl -----------------------------------------
    let mut remote: Vec<(Value, Value)> = Vec::new();
    let mut skipped: Vec<String> = Vec::new();
    let mut derived_aliases: Vec<(String, String, String)> = Vec::new();

    if let Some(providers) = agl.get("providers").and_then(|p| p.as_mapping()) {
        for (k, v) in providers {
            let Some(pname) = k.as_str() else { continue };
            if pname == "local-server" || pname == "llama-server" {
                skipped.push(pname.to_string());
                continue;
            }
            let Some(pm) = v.as_mapping() else { continue };
            let get = |field: &str| {
                pm.iter()
                    .find(|(fk, _)| fk.as_str() == Some(field))
                    .map(|(_, fv)| fv.clone())
            };
            let mut p: Vec<(Value, Value)> = Vec::new();
            for field in ["baseUrl", "api", "apiKey"] {
                if let Some(fv) = get(field) {
                    if let Some(s) = fv.as_str() {
                        p.push((vstr(field), vstr(s)));
                    }
                }
            }
            if let Some(c) = get("compat") {
                p.push((vstr("compat"), c));
            }
            if let Some(n) = get("concurrency") {
                p.push((vstr("concurrency"), n));
            }
            let mut models: Vec<(Value, Value)> = Vec::new();
            if let Some(list) = get("models").and_then(|m| m.as_sequence().cloned()) {
                for item in &list {
                    let Some(id) = item.get("id").and_then(|x| x.as_str()) else {
                        continue;
                    };
                    let alias = derive_alias(id);
                    if models.iter().any(|(ak, _)| ak.as_str() == Some(alias.as_str())) {
                        anyhow::bail!(
                            "alias collision deriving `{alias}` for provider {pname} (id {id})"
                        );
                    }
                    derived_aliases.push((pname.to_string(), id.to_string(), alias.clone()));
                    let mut mo: Vec<(Value, Value)> = Vec::new();
                    mo.push((vstr("id"), vstr(id)));
                    if let Some(cw) = item
                        .get("contextWindow")
                        .or_else(|| item.get("context_window"))
                    {
                        mo.push((vstr("contextWindow"), cw.clone()));
                    }
                    models.push((vstr(&alias), mapping(mo)));
                }
            }
            p.push((vstr("models"), mapping(models)));
            remote.push((vstr(pname), mapping(p)));
        }
    }

    // ---- default_model -------------------------------------------------------
    let default_model = last_profile
        .as_ref()
        .filter(|p| local.iter().any(|(k, _)| k.as_str() == Some(p.as_str())))
        .map(|p| format!("local:{p}"))
        .or_else(|| {
            local.iter().find_map(|(k, preset)| {
                let port = preset
                    .as_mapping()?
                    .iter()
                    .find(|(fk, _)| fk.as_str() == Some("args"))
                    .and_then(|(_, a)| arg_port(a))?;
                if matches!(port, 1237 | 1239 | 1246) {
                    return None;
                }
                Some(format!("local:{}", k.as_str()?))
            })
        });

    // ---- auth / tls from .env -------------------------------------------------
    let mut no_key_peers = vec!["127.0.0.1".to_string()]; // IPv4-only: no ::1
    if let Some(host) = dotenv.get("HOST") {
        if host != "127.0.0.1" && host != "0.0.0.0" && !no_key_peers.contains(host) {
            no_key_peers.push(host.clone());
        }
    }
    let allowed_cidrs: Vec<String> = dotenv
        .get("ALLOWED_CIDRS")
        .map(|s| {
            s.split(',')
                .map(|x| x.trim().to_string())
                .filter(|x| !x.is_empty())
                .collect()
        })
        .unwrap_or_else(|| vec!["127.0.0.1".to_string()]);
    let tls_cert = dotenv.get("TLS_CERT").filter(|s| !s.is_empty());
    let tls_key = dotenv.get("TLS_KEY").filter(|s| !s.is_empty());

    // ---- emit ------------------------------------------------------------------
    let mut y = String::new();
    y.push_str(&format!(
        "# aigw config — generated by `aigw seed` on {} from:\n\
         #   {}  ({} profiles → local presets)\n\
         #   {}  (remote providers)\n\
         # Schema contract: /workspace/psicom/chat/tmp/RUNTIME_PLAN.md (v8).\n",
        chrono::Local::now().format("%Y-%m-%d %H:%M"),
        opts.inference.display(),
        local.len(),
        opts.agl.display(),
    ));
    y.push_str("#\n# REVIEW BEFORE USE:\n");
    if !collisions.is_empty() {
        let names: Vec<String> = collisions
            .iter()
            .map(|(n, p)| format!("{n} (:{p} → aigw bind)"))
            .collect();
        y.push_str(&format!(
            "#   - {} preset(s) listen on a port that collides with aigw's own bind ({}):\n\
             #     {}\n\
             #     Move each preset to its own port (edit its args --port) or change\n\
             #     listen. Presets sharing a port are mutually exclusive by OS — that is\n\
             #     the VRAM-exclusivity convention (qwen vs inkling), not a bug.\n",
            collisions.len(),
            listen,
            names.join(", ")
        ));
    }
    if !derived_aliases.is_empty() {
        y.push_str("#   - remote aliases derived from ids (first path segment) — verify:\n");
        for (p, id, a) in &derived_aliases {
            y.push_str(&format!("#       {p}: {id} → `{a}`\n"));
        }
    }
    match &default_model {
        Some(dm) => y.push_str(&format!(
            "#   - default_model `{dm}` came from inference's last_profile — verify.\n"
        )),
        None => y.push_str("#   - WARNING: no default_model could be derived — set one.\n"),
    }
    if !skipped.is_empty() {
        y.push_str(&format!(
            "#   - agl provider(s) skipped: {} — aigw replaces them with the `local:`\n\
             #     namespace (presets) + its own bind.\n",
            skipped.join(", ")
        ));
    }
    if let Some(ad) = agl.get("default_model").and_then(|x| x.as_str()) {
        if default_model.as_deref().map(|d| d != ad).unwrap_or(true) {
            y.push_str(&format!(
                "#   - agl default_model was `{ad}` (old llama-server:default contract); this\n\
                 #     file carries the derived value instead.\n"
            ));
        }
    }
    y.push('\n');

    y.push_str(&format!("listen: {listen}\n"));
    y.push_str("auth:\n");
    y.push_str("  lan_key_env: AIGW_LAN_KEY   # falls back to LLM_PROXY_API_KEY (from .env)\n");
    y.push_str(&format!(
        "  no_key_peers: [{}]\n",
        no_key_peers
            .iter()
            .map(|p| quote_scalar(p))
            .collect::<Vec<_>>()
            .join(", ")
    ));
    y.push_str(&format!(
        "  allowed_cidrs: [{}]\n",
        allowed_cidrs
            .iter()
            .map(|c| quote_scalar(c))
            .collect::<Vec<_>>()
            .join(", ")
    ));
    if let (Some(c), Some(k)) = (tls_cert, tls_key) {
        y.push_str("tls:\n");
        y.push_str(&format!(
            "  cert: {}\n",
            quote_scalar(&abs_from(&opts.env, c))
        ));
        y.push_str(&format!(
            "  key: {}\n",
            quote_scalar(&abs_from(&opts.env, k))
        ));
    }
    if let Some(dm) = &default_model {
        y.push_str(&format!("default_model: {dm}\n"));
    }
    y.push_str("queue:\n");
    y.push_str("  quiet_timeout_secs: 60\n");
    y.push_str("  untagged_priority: low   # low | same-resource (policy toggle)\n");
    y.push_str(
        "  keep_warm_secs: 60       # chat-side release grace (published, not acted on)\n",
    );
    y.push_str("  max_wait_secs: 900       # queue backstop: fail 504 after this long waiting\n");
    y.push_str("  gate_timeout_secs: 600   # gate-timed swap gives up after this long\n");
    if !remote.is_empty() {
        y.push_str("remote:\n");
        y.push_str(&emit_value(&mapping(remote), 2));
    }
    y.push_str("local:\n");
    for (alias, preset) in &local {
        y.push_str(&format!("  {}:\n", alias.as_str().unwrap_or("?")));
        if let Some((_, port)) = collisions
            .iter()
            .find(|(n, _)| Some(n.as_str()) == alias.as_str())
        {
            y.push_str(&format!(
                "    # NOTE: --port {port} collides with aigw's bind — move before starting\n"
            ));
        }
        y.push_str(&emit_value(preset, 4));
    }

    if opts.dry_run {
        print!("{y}");
        return Ok(());
    }

    if let Some(parent) = opts.out.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(&opts.out, &y)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&opts.out, std::fs::Permissions::from_mode(0o600))
            .map_err(|e| anyhow::anyhow!("chmod 600 {}: {e}", opts.out.display()))?;
    }
    eprintln!("wrote {} (mode 600)", opts.out.display());
    if !collisions.is_empty() {
        eprintln!(
            "WARNING: {} preset(s) collide with aigw's bind port {listen_port} — see the file header",
            collisions.len()
        );
    }
    // Copy the TLS CA (when present) next to the config so local clients
    // (chat-server) can trust aigw's self-signed cert with no extra setup.
    if let Some(c) = tls_cert {
        let cert_abs = abs_from(&opts.env, c);
        if let Some(dir) = Path::new(&cert_abs).parent() {
            let ca = dir.join("ca.pem");
            if ca.is_file() {
                if let Some(out_dir) = opts.out.parent() {
                    let dst = out_dir.join("ca.pem");
                    match std::fs::copy(&ca, &dst) {
                        Ok(_) => eprintln!("copied CA -> {}", dst.display()),
                        Err(e) => eprintln!("WARNING: could not copy {}: {e}", ca.display()),
                    }
                }
            }
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// helpers
// ---------------------------------------------------------------------------

fn read_yaml(p: &Path) -> Result<Value> {
    let text = std::fs::read_to_string(p)?;
    Ok(serde_yaml::from_str(&text)?)
}

fn read_yaml_opt(p: &Path) -> Result<Value> {
    if !p.exists() {
        eprintln!("WARNING: {} not found — skipping", p.display());
        return Ok(Value::Null);
    }
    read_yaml(p)
}

fn parse_dotenv(p: &Path) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    let Ok(text) = std::fs::read_to_string(p) else {
        return out;
    };
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((k, v)) = line.split_once('=') else {
            continue;
        };
        let mut v = v.trim().to_string();
        if (v.starts_with('"') && v.ends_with('"') && v.len() >= 2)
            || (v.starts_with('\'') && v.ends_with('\'') && v.len() >= 2)
        {
            v = v[1..v.len() - 1].to_string();
        }
        out.insert(k.trim().to_string(), v);
    }
    out
}

fn derive_alias(id: &str) -> String {
    match id.split_once('/') {
        Some((head, _)) if !head.is_empty() => head.to_string(),
        _ => id.to_string(),
    }
}

fn arg_port(args: &Value) -> Option<u16> {
    let seq = args.as_sequence()?;
    let mut flat: Vec<String> = Vec::new();
    for item in seq {
        if let Some(pair) = item.as_sequence() {
            for x in pair {
                flat.push(scalar_str(x));
            }
        } else {
            flat.push(scalar_str(item));
        }
    }
    let mut i = 0;
    while i < flat.len() {
        if flat[i] == "--port" {
            if let Ok(n) = flat.get(i + 1)?.parse() {
                return Some(n);
            }
            return None;
        }
        if let Some(rest) = flat[i].strip_prefix("--port=") {
            if let Ok(n) = rest.parse() {
                return Some(n);
            }
        }
        i += 1;
    }
    None
}

fn scalar_str(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        Value::Bool(b) => b.to_string(),
        other => format!("{other:?}"),
    }
}

/// Type-aware scalar emission: numbers and booleans stay bare (so serde
/// re-parses them as numbers/bools); strings are quoted only when required.
fn emit_scalar(v: &Value) -> String {
    match v {
        Value::String(s) => quote_scalar(s),
        Value::Number(n) => n.to_string(),
        Value::Bool(b) => b.to_string(),
        Value::Null => "null".to_string(),
        other => format!("{other:?}"),
    }
}

fn abs_from(env_path: &Path, p: &str) -> String {
    let pb = PathBuf::from(p);
    if pb.is_absolute() {
        return p.to_string();
    }
    let base = env_path
        .parent()
        .map(|d| d.to_path_buf())
        .unwrap_or_default();
    let joined = base.join(pb);
    if joined.is_relative() {
        // env_path itself was relative (e.g. ".env") — anchor at the cwd
        if let Ok(cwd) = std::env::current_dir() {
            return cwd.join(joined).to_string_lossy().to_string();
        }
    }
    joined.to_string_lossy().to_string()
}

/// Recursive block-style emitter for mappings/sequences of scalars; small
/// sequences render as flow lists (the `[flag, value]` arg-pair shape).
fn emit_value(v: &Value, indent: usize) -> String {
    let pad = " ".repeat(indent);
    let mut s = String::new();
    match v {
        Value::Mapping(m) => {
            for (k, val) in m {
                let key = k.as_str().unwrap_or("?");
                match val {
                    Value::Mapping(_) => {
                        s.push_str(&format!("{pad}{}:\n", quote_key(key)));
                        s.push_str(&emit_value(val, indent + 2));
                    }
                    Value::Sequence(_) => {
                        s.push_str(&format!("{pad}{}:\n", quote_key(key)));
                        for item in val.as_sequence().into_iter().flatten() {
                            if let Some(pair) = item.as_sequence() {
                                let items: Vec<String> = pair.iter().map(emit_scalar).collect();
                                s.push_str(&format!("{pad}  - [{}]\n", items.join(", ")));
                            } else {
                                s.push_str(&format!("{pad}  - {}\n", emit_scalar(item)));
                            }
                        }
                    }
                    _ => {
                        s.push_str(&format!("{pad}{}: {}\n", quote_key(key), emit_scalar(val)));
                    }
                }
            }
        }
        _ => {}
    }
    s
}

fn quote_key(k: &str) -> String {
    if needs_quote(k) {
        quote_scalar(k)
    } else {
        k.to_string()
    }
}

fn quote_scalar(s: &str) -> String {
    if needs_quote(s) {
        let esc = s.replace('\\', "\\\\").replace('"', "\\\"");
        format!("\"{esc}\"")
    } else {
        s.to_string()
    }
}

fn needs_quote(s: &str) -> bool {
    if s.is_empty() {
        return true;
    }
    const BOOLISH: &[&str] = &[
        "y", "n", "yes", "no", "true", "false", "on", "off", "null", "~",
    ];
    if BOOLISH.contains(&s.to_lowercase().as_str()) {
        return true;
    }
    if s.parse::<f64>().is_ok() {
        return true; // keep numeric-looking values as strings
    }
    let first = s.chars().next().unwrap();
    if matches!(first, '#' | '&' | '*' | '!' | '|' | '>' | '\'' | '"' | '%' | '@' | '`' | '{' | '}' | '[' | ']' | ',' | '?' | ':' | '-' | ' ')
        && first != '-'
    {
        return true;
    }
    if s.contains(": ") || s.contains(" #") || s.ends_with(':') || s.contains(',') {
        return true;
    }
    if s.starts_with('~') || s.starts_with(' ') || s.ends_with(' ') {
        return true;
    }
    s.chars().any(|c| c.is_control())
}