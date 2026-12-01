//! Local inference auto-tuning: pick the largest context window that keeps
//! the model fully on the GPU, then calibrate from what the server actually
//! loaded and remember it per (model, GPU).
//!
//! Memory model (llama.cpp-style runners, e.g. Ollama):
//!   loaded_bytes ≈ fixed_bytes + num_ctx × kv_bytes_per_token × graph_factor
//!   kv_bytes_per_token = layers × kv_heads × (key_len + value_len) × bytes/elem
//! `fixed_bytes` (weights + buffers) is estimated from the file size until a
//! real load is observed, then calibrated from `/api/ps`.

use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::PathBuf;

const MB: u64 = 1_000_000;
const MIB: u64 = 1 << 20;
/// Compute-graph growth with context, on top of the KV cache itself.
const GRAPH_FACTOR: f64 = 1.08;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Gpu {
    pub name: String,
    pub total_mib: u64,
    pub used_mib: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Hardware {
    pub gpus: Vec<Gpu>,
    pub ram_total_mib: u64,
    pub ram_avail_mib: u64,
}

impl Hardware {
    /// NVIDIA via nvidia-smi; RAM via /proc/meminfo. Missing tools → empty.
    pub fn probe() -> Self {
        let mut hw = Hardware::default();
        if let Ok(o) = std::process::Command::new("nvidia-smi")
            .args([
                "--query-gpu=name,memory.total,memory.used",
                "--format=csv,noheader,nounits",
            ])
            .output()
            && o.status.success()
        {
            for line in String::from_utf8_lossy(&o.stdout).lines() {
                let f: Vec<&str> = line.split(',').map(str::trim).collect();
                if let [name, total, used] = f[..]
                    && let (Ok(t), Ok(u)) = (total.parse(), used.parse())
                {
                    hw.gpus.push(Gpu {
                        name: name.into(),
                        total_mib: t,
                        used_mib: u,
                    });
                }
            }
        }
        if let Ok(mi) = std::fs::read_to_string("/proc/meminfo") {
            let get = |k: &str| {
                mi.lines()
                    .find(|l| l.starts_with(k))
                    .and_then(|l| l.split_whitespace().nth(1))
                    .and_then(|v| v.parse::<u64>().ok())
                    .map(|kb| kb / 1024)
                    .unwrap_or(0)
            };
            hw.ram_total_mib = get("MemTotal:");
            hw.ram_avail_mib = get("MemAvailable:");
        }
        hw
    }

    pub fn main_gpu(&self) -> Option<&Gpu> {
        self.gpus.iter().max_by_key(|g| g.total_mib)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ModelProfile {
    pub name: String,
    pub arch: String,
    pub max_ctx: Option<u64>,
    pub layers: u64,
    pub kv_heads: u64,
    pub key_len: u64,
    pub value_len: u64,
    pub file_bytes: u64,
    pub quant: String,
    pub tools: bool,
    pub thinking: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum KvType {
    F16,
    Q8_0,
    Q4_0,
}

impl KvType {
    pub fn parse(s: &str) -> Option<Self> {
        match s.to_ascii_lowercase().as_str() {
            "f16" | "fp16" => Some(Self::F16),
            "q8" | "q8_0" => Some(Self::Q8_0),
            "q4" | "q4_0" => Some(Self::Q4_0),
            _ => None,
        }
    }
    /// Bytes per element including block scales (q8_0: 34 B / 32, q4_0: 18 B / 32).
    fn bytes_per_elem(self) -> f64 {
        match self {
            Self::F16 => 2.0,
            Self::Q8_0 => 34.0 / 32.0,
            Self::Q4_0 => 18.0 / 32.0,
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::F16 => "f16",
            Self::Q8_0 => "q8_0",
            Self::Q4_0 => "q4_0",
        }
    }
}

impl ModelProfile {
    pub fn kv_bytes_per_token(&self, kv: KvType) -> u64 {
        let elems = self.layers * self.kv_heads * (self.key_len + self.value_len);
        (elems as f64 * kv.bytes_per_elem()).round() as u64
    }
    /// Architecture fields known well enough to size the KV cache.
    pub fn sizable(&self) -> bool {
        self.layers > 0 && self.kv_heads > 0 && self.key_len + self.value_len > 0
    }
}

/// What the server currently has loaded for this model.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Loaded {
    pub size: u64,
    pub size_vram: u64,
    pub ctx: u64,
}

impl Loaded {
    pub fn fully_on_gpu(&self) -> bool {
        self.size_vram as f64 >= self.size as f64 * 0.98
    }
}

/// Learned facts per model+GPU, persisted across sessions.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Calibration {
    /// Measured weights + buffers (bytes), from a real load.
    pub fixed_bytes: Option<u64>,
    /// Largest context seen fully on GPU.
    pub ok_ctx: Option<u64>,
    /// Smallest context seen spilling to CPU (or failing).
    pub spilled_ctx: Option<u64>,
}

#[derive(Debug, Clone)]
pub struct TuneOpts {
    /// Fixed context; skips planning (still validated).
    pub override_ctx: Option<u64>,
    /// Below this, agentic work degrades badly; warn.
    pub min_useful_ctx: u64,
    /// Upper bound even when more fits: prefill time grows with context.
    pub max_ctx: u64,
    pub kv_type: KvType,
    /// VRAM kept free for the desktop and allocator slack.
    pub headroom_mib: u64,
}

impl Default for TuneOpts {
    fn default() -> Self {
        Self {
            override_ctx: None,
            min_useful_ctx: 8_192,
            max_ctx: 32_768,
            kv_type: KvType::F16,
            headroom_mib: 384,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Plan {
    pub num_ctx: u64,
    pub on_gpu: bool,
    pub kv_type: KvType,
    pub kv_bytes_per_token: u64,
    pub fixed_bytes: u64,
    /// The context that would fit before caps (for reporting).
    pub fit_ctx: u64,
    pub reason: String,
    pub warnings: Vec<String>,
}

impl Plan {
    pub fn summary(&self) -> String {
        format!(
            "ctx {} ({}, {} KV) · {}",
            self.num_ctx,
            if self.on_gpu { "on GPU" } else { "CPU/partial" },
            self.kv_type.label(),
            self.reason
        )
    }
}

fn round_down(x: u64, step: u64) -> u64 {
    x / step * step
}

pub fn plan(
    profile: &ModelProfile,
    hw: &Hardware,
    loaded: Option<&Loaded>,
    calib: &Calibration,
    opts: &TuneOpts,
) -> Plan {
    let kvpt = profile.kv_bytes_per_token(opts.kv_type).max(1);
    let per_token = (kvpt as f64 * GRAPH_FACTOR) as u64;
    let mut warnings = Vec::new();

    // Fixed cost: observed load > remembered calibration > file-size estimate.
    let from_loaded = loaded.and_then(|l| {
        let f = l.size as i64 - (l.ctx * kvpt) as i64;
        (l.ctx > 0 && f > (profile.file_bytes / 2) as i64).then_some(f as u64)
    });
    let fixed = from_loaded
        .or(calib.fixed_bytes)
        .unwrap_or(profile.file_bytes + 300 * MB + profile.file_bytes / 50);

    let model_cap = profile.max_ctx.unwrap_or(opts.max_ctx);
    let mut cap = model_cap.min(opts.max_ctx);
    if let Some(s) = calib.spilled_ctx {
        cap = cap.min(round_down(s * 9 / 10, 1024).max(2048));
    }

    let (avail, on_gpu_possible, where_) = match hw.main_gpu() {
        Some(g) => {
            // Memory other processes use; our own loaded model doesn't count.
            let ours_mib = loaded.map_or(0, |l| l.size_vram / MIB);
            let others = g.used_mib.saturating_sub(ours_mib);
            let free = g.total_mib.saturating_sub(others + opts.headroom_mib) * MIB;
            (free, true, format!("{} {} GiB", g.name, g.total_mib / 1024))
        }
        None => {
            // CPU inference: KV lives in RAM; keep most RAM for the system.
            let ours = loaded.map_or(0, |l| l.size);
            (
                (hw.ram_avail_mib * MIB + ours) * 7 / 10,
                false,
                format!("CPU, {} GiB RAM free", hw.ram_avail_mib / 1024),
            )
        }
    };

    let fit_ctx = if avail > fixed {
        (avail - fixed) / per_token
    } else {
        0
    };
    let (num_ctx, on_gpu, reason) = if let Some(o) = opts.override_ctx {
        let fits = o <= fit_ctx;
        if !fits {
            warnings.push(format!("configured context {o} likely won't fit fully on the GPU (~{fit_ctx} fits); expect CPU offload"));
        }
        (
            o.min(model_cap),
            fits && on_gpu_possible,
            "configured".to_string(),
        )
    } else if avail <= fixed {
        warnings.push(format!(
            "the model's weights (~{:.1} GB) don't fit in free memory on {where_}; it will run partly on CPU and slowly. Use a smaller model or quantization",
            fixed as f64 / 1e9
        ));
        (
            opts.min_useful_ctx.min(cap),
            false,
            format!("weights exceed {where_}"),
        )
    } else if let (Some(ok), Some(spill)) = (calib.ok_ctx, calib.spilled_ctx) {
        // Measured on this exact model + GPU: use the largest proven context.
        let n = ok
            .min(spill.saturating_sub(1024).max(2048))
            .min(model_cap.min(opts.max_ctx));
        (
            n,
            on_gpu_possible,
            format!("measured on {where_} (spills at {spill})"),
        )
    } else {
        let n = round_down(fit_ctx, 1024).clamp(2048, cap.max(2048));
        let limited_by = if fit_ctx >= cap {
            if cap == model_cap { "model max" } else { "cap" }
        } else {
            "memory"
        };
        (
            n,
            on_gpu_possible,
            format!("fits {where_}, limited by {limited_by}"),
        )
    };

    if num_ctx < opts.min_useful_ctx {
        warnings.push(format!(
            "only {num_ctx} tokens of context fit; multi-step agent work needs ≥{}. HAL will trim old tool output aggressively; prefer Claude for long tasks",
            opts.min_useful_ctx
        ));
    }
    if opts.kv_type == KvType::F16 && fit_ctx < cap && on_gpu_possible {
        let q8_fit = (avail.saturating_sub(fixed))
            / ((profile.kv_bytes_per_token(KvType::Q8_0) as f64 * GRAPH_FACTOR) as u64).max(1);
        if q8_fit >= fit_ctx * 3 / 2 {
            warnings.push(format!(
                "a q8_0 KV cache would fit ~{} tokens (server: OLLAMA_FLASH_ATTENTION=1 OLLAMA_KV_CACHE_TYPE=q8_0; then set local.kv_cache_type = \"q8_0\")",
                round_down(q8_fit.min(cap), 1024)
            ));
        }
    }
    Plan {
        num_ctx,
        on_gpu,
        kv_type: opts.kv_type,
        kv_bytes_per_token: kvpt,
        fixed_bytes: fixed,
        fit_ctx,
        reason,
        warnings,
    }
}

// ------------------------------------------------------------ calibration store

pub fn calib_key(model: &str, hw: &Hardware) -> String {
    let gpu = hw
        .main_gpu()
        .map(|g| format!("{}-{}", g.name, g.total_mib))
        .unwrap_or_else(|| "cpu".into());
    format!("{model}@{gpu}")
}

fn store_path() -> Option<PathBuf> {
    dirs::cache_dir().map(|d| d.join("hal").join("local-calibration.json"))
}

pub fn load_calibration(key: &str) -> Calibration {
    store_path()
        .and_then(|p| std::fs::read_to_string(p).ok())
        .and_then(|s| serde_json::from_str::<HashMap<String, Calibration>>(&s).ok())
        .and_then(|m| m.get(key).cloned())
        .unwrap_or_default()
}

pub fn save_calibration(key: &str, c: &Calibration) {
    let Some(p) = store_path() else { return };
    let mut all: HashMap<String, Calibration> = std::fs::read_to_string(&p)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default();
    all.insert(key.to_owned(), c.clone());
    if let Some(dir) = p.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let tmp = p.with_extension("json.tmp");
    if std::fs::write(&tmp, serde_json::to_string_pretty(&all).unwrap_or_default()).is_ok() {
        let _ = std::fs::rename(tmp, p);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// qwen3:8b Q4_K_M on an 8 GB RTX 4070 Laptop, as probed on the dev box.
    fn qwen3_8b() -> ModelProfile {
        ModelProfile {
            name: "qwen3:8b".into(),
            arch: "qwen3".into(),
            max_ctx: Some(40_960),
            layers: 36,
            kv_heads: 8,
            key_len: 128,
            value_len: 128,
            file_bytes: 5_225_388_164,
            quant: "Q4_K_M".into(),
            tools: true,
            thinking: true,
        }
    }
    fn rtx4070(used: u64) -> Hardware {
        Hardware {
            gpus: vec![Gpu {
                name: "RTX 4070 Laptop".into(),
                total_mib: 8188,
                used_mib: used,
            }],
            ram_total_mib: 15_000,
            ram_avail_mib: 6_000,
        }
    }

    #[test]
    fn kv_math_matches_architecture() {
        assert_eq!(qwen3_8b().kv_bytes_per_token(KvType::F16), 147_456);
        assert_eq!(qwen3_8b().kv_bytes_per_token(KvType::Q8_0), 78_336);
    }

    #[test]
    fn plans_the_dev_box_from_an_observed_load() {
        // Ollama had it loaded at ctx 4096 using 5,586,592,726 bytes, all in VRAM.
        let loaded = Loaded {
            size: 5_586_592_726,
            size_vram: 5_586_592_726,
            ctx: 4096,
        };
        let p = plan(
            &qwen3_8b(),
            &rtx4070(5514),
            Some(&loaded),
            &Calibration::default(),
            &TuneOpts::default(),
        );
        assert!(p.on_gpu);
        assert!((16_384..=24_576).contains(&p.num_ctx), "{p:?}");
        assert_eq!(p.num_ctx % 1024, 0);
        // q8 KV would roughly double it: suggested.
        assert!(
            p.warnings.iter().any(|w| w.contains("q8_0")),
            "{:?}",
            p.warnings
        );
    }

    #[test]
    fn cold_estimate_is_more_conservative_than_calibrated() {
        let cold = plan(
            &qwen3_8b(),
            &rtx4070(10),
            None,
            &Calibration::default(),
            &TuneOpts::default(),
        );
        let loaded = Loaded {
            size: 5_586_592_726,
            size_vram: 5_586_592_726,
            ctx: 4096,
        };
        let warm = plan(
            &qwen3_8b(),
            &rtx4070(5514),
            Some(&loaded),
            &Calibration::default(),
            &TuneOpts::default(),
        );
        assert!(
            cold.num_ctx <= warm.num_ctx,
            "cold {} warm {}",
            cold.num_ctx,
            warm.num_ctx
        );
        assert!(cold.num_ctx >= 8_192);
    }

    #[test]
    fn respects_spill_history_and_caps() {
        let calib = Calibration {
            spilled_ctx: Some(12_288),
            ..Default::default()
        };
        let p = plan(
            &qwen3_8b(),
            &rtx4070(10),
            None,
            &calib,
            &TuneOpts::default(),
        );
        assert!(p.num_ctx < 12_288, "{p:?}");
        let mut big = rtx4070(0);
        big.gpus[0].total_mib = 81_920;
        let p = plan(
            &qwen3_8b(),
            &big,
            None,
            &Calibration::default(),
            &TuneOpts::default(),
        );
        assert_eq!(p.num_ctx, 32_768, "capped for prefill latency");
        let p = plan(
            &qwen3_8b(),
            &big,
            None,
            &Calibration::default(),
            &TuneOpts {
                max_ctx: 1_000_000,
                ..Default::default()
            },
        );
        assert_eq!(p.num_ctx, 40_960, "model max");
    }

    #[test]
    fn measured_context_wins_over_the_model() {
        let calib = Calibration {
            fixed_bytes: Some(4_991_001_558),
            ok_ctx: Some(13_312),
            spilled_ctx: Some(14_336),
        };
        let p = plan(
            &qwen3_8b(),
            &rtx4070(10),
            None,
            &calib,
            &TuneOpts::default(),
        );
        assert_eq!(p.num_ctx, 13_312, "{p:?}");
    }

    #[test]
    fn too_small_gpu_warns() {
        let tiny = Hardware {
            gpus: vec![Gpu {
                name: "tiny".into(),
                total_mib: 4096,
                used_mib: 0,
            }],
            ..Default::default()
        };
        let p = plan(
            &qwen3_8b(),
            &tiny,
            None,
            &Calibration::default(),
            &TuneOpts::default(),
        );
        assert!(!p.on_gpu);
        assert!(p.warnings.iter().any(|w| w.contains("don't fit")));
    }

    #[test]
    fn cpu_only_plans_from_ram() {
        let hw = Hardware {
            gpus: vec![],
            ram_total_mib: 32_000,
            ram_avail_mib: 20_000,
        };
        let p = plan(
            &qwen3_8b(),
            &hw,
            None,
            &Calibration::default(),
            &TuneOpts::default(),
        );
        assert!(!p.on_gpu);
        assert!(p.num_ctx >= 8_192);
    }
}
