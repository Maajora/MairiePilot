//! Reads the machine's specs and turns them into an "AI capability" profile:
//! which accelerator local models will run on, and how many GB a model may use.
use serde::{Deserialize, Serialize};
use std::process::Command;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Accelerator {
    Apple,
    Nvidia,
    Amd,
    Cpu,
}

impl Accelerator {
    pub fn label(self) -> &'static str {
        match self {
            Accelerator::Apple => "Apple GPU (Metal)",
            Accelerator::Nvidia => "NVIDIA GPU",
            Accelerator::Amd => "AMD GPU",
            Accelerator::Cpu => "Processor only",
        }
    }
}

#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub enum GpuKind {
    Nvidia,
    #[cfg_attr(target_os = "macos", allow(dead_code))] // only detected on Windows and Linux
    Amd,
    Other,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Gpu {
    pub name: String,
    pub kind: GpuKind,
    /// Dedicated video memory in GB (0 for integrated graphics).
    pub vram_gb: f64,
}

/// What was measured on the machine.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Specs {
    pub apple_silicon: bool,
    pub os_name: String,
    pub cpu_brand: String,
    pub cpu_threads: usize,
    pub ram_gb: f64,
    pub gpus: Vec<Gpu>,
    pub disk_free_gb: Option<f64>,
}

/// Specs plus the conclusions drawn from them.
#[derive(Clone, Debug)]
pub struct Profile {
    pub specs: Specs,
    pub accelerator: Accelerator,
    /// Memory a model may use, in GB.
    pub budget_gb: f64,
    /// Rough memory bandwidth in GB/s; drives the speed estimate.
    pub bandwidth: f64,
    pub vram_gb: f64,
    pub tier: &'static str,
    pub tier_summary: &'static str,
    /// 0–100.
    pub score: u32,
    pub notes: Vec<String>,
}

fn round1(n: f64) -> f64 {
    (n * 10.0).round() / 10.0
}

// Token speed of a local model is bounded by how fast its weights can be
// streamed through memory, so bandwidth is what the estimate is built on.
fn apple_bandwidth(brand: &str) -> f64 {
    let b = brand.to_lowercase();
    if b.contains("ultra") {
        800.0
    } else if b.contains("max") {
        400.0
    } else if b.contains("pro") {
        200.0
    } else if b.contains("m1") {
        68.0
    } else {
        110.0
    }
}

fn gpu_bandwidth(vram_gb: f64) -> f64 {
    match vram_gb {
        v if v >= 24.0 => 900.0,
        v if v >= 16.0 => 600.0,
        v if v >= 12.0 => 450.0,
        v if v >= 8.0 => 280.0,
        _ => 180.0,
    }
}

/// Pure function, so it can be tested with made-up machines.
pub fn evaluate(specs: Specs) -> Profile {
    let ram = specs.ram_gb;
    let discrete: Vec<&Gpu> = specs.gpus.iter().filter(|g| g.kind != GpuKind::Other).collect();
    let vram: f64 = discrete.iter().map(|g| g.vram_gb).sum();
    let mut notes = Vec::new();

    let (accelerator, budget, bandwidth) = if specs.apple_silicon {
        notes.push("Apple Silicon shares memory between CPU and GPU, so models can use most of your RAM.".to_string());
        // macOS needs its share of the unified memory.
        let budget = if ram <= 8.0 { ram * 0.5 } else { (ram * 0.72).min(ram - 5.0) };
        (Accelerator::Apple, budget, apple_bandwidth(&specs.cpu_brand))
    } else if vram >= 4.0 {
        let accelerator = if discrete.iter().any(|g| g.kind == GpuKind::Nvidia) {
            Accelerator::Nvidia
        } else {
            notes.push("AMD GPU acceleration depends on your card and driver; if answers are slow, pick the \"Fastest\" option.".to_string());
            Accelerator::Amd
        };
        if discrete.len() > 1 {
            notes.push(crate::tr!("{} GPUs detected; their memory is combined.", discrete.len()));
        }
        (accelerator, vram * 0.92, gpu_bandwidth(vram))
    } else {
        notes.push("No supported GPU found, so models will run on the processor. Smaller models are recommended for usable speed.".to_string());
        let budget = (ram * 0.4).max((ram * 0.5).min(ram - 4.0));
        (Accelerator::Cpu, budget, if specs.cpu_threads >= 16 { 60.0 } else { 40.0 })
    };
    let budget = round1(budget.max(0.0));

    if let Some(free) = specs.disk_free_gb {
        if free < 15.0 {
            notes.push(crate::tr!("Only {} GB of disk space is free; models need between 1 and 40 GB.", format!("{free:.0}")));
        }
    }

    let (tier, tier_summary) = match budget {
        b if b >= 48.0 => ("Powerhouse", "Runs the most capable open models. Excellent for demanding work and for serving a whole team."),
        b if b >= 24.0 => ("Workstation", "Runs large, very capable models. Great for long documents and complex requests."),
        b if b >= 12.0 => ("Strong", "Runs strong models: close to online assistants for everyday work."),
        b if b >= 6.0 => ("Capable", "Runs good mid-size models: solid for writing, summarising and office tasks."),
        b if b >= 3.0 => ("Basic", "Runs compact models: fine for short tasks and drafts."),
        _ => ("Entry", "Runs only very small models; expect simple answers."),
    };

    // Log scale: 2 GB ≈ 15, 8 GB ≈ 45, 24 GB ≈ 70, 96 GB ≈ 100.
    let penalty = if accelerator == Accelerator::Cpu { 0.6 } else { 1.0 };
    let score = ((15.0 + 15.2 * (budget.max(1.0) / 2.0).log2()) * penalty).round().clamp(1.0, 100.0) as u32;

    Profile { specs, accelerator, budget_gb: budget, bandwidth, vram_gb: round1(vram), tier, tier_summary, score, notes }
}

/// Answer speed in everyday words. A person reads at roughly 5 to 8 tokens
/// (word pieces) per second.
pub fn speed_in_words(tokens_per_second: f64) -> &'static str {
    match tokens_per_second {
        s if s >= 35.0 => "Very fast",
        s if s >= 15.0 => "Fast: it writes quicker than you can read",
        s if s >= 7.0 => "Comfortable: it writes about as fast as you read",
        _ => "Slow: best for short questions",
    }
}

/// How many conversations a model of `size_gb` can hold at the same moment
/// on this computer. The weights are loaded once; each conversation in
/// progress then needs working memory that grows with the model and with the
/// context window. Zero means the model does not fit at all.
pub fn simultaneous(profile: &Profile, size_gb: f64, context_length: u32) -> u32 {
    if size_gb * 1.06 + 0.9 > profile.budget_gb {
        return 0;
    }
    let per_conversation = (context_length as f64 / 8192.0) * (0.25 + 0.11 * size_gb);
    let free = profile.budget_gb - size_gb * 1.06 - 0.4;
    ((free / per_conversation).floor() as u32).max(1)
}

/// Rough tokens/second for a model file of `size_gb`, of which
/// `active_fraction` is read per token (below 1 for mixture-of-experts models).
pub fn estimate_speed(profile: &Profile, size_gb: f64, active_fraction: f64) -> u32 {
    let active = (size_gb * (active_fraction * 1.5).min(1.0)).max(0.3);
    ((profile.bandwidth / active) * 0.9).round().max(1.0) as u32
}

fn run(cmd: &str, args: &[&str]) -> Option<String> {
    let mut command = Command::new(cmd);
    command.args(args);
    hide_window(&mut command);
    let out = command.output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).to_string())
}

/// On Windows, stop helper programs from flashing a console window.
pub fn hide_window(command: &mut Command) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    #[cfg(not(windows))]
    let _ = command;
}

fn nvidia_gpus() -> Vec<Gpu> {
    let Some(out) = run("nvidia-smi", &["--query-gpu=name,memory.total", "--format=csv,noheader,nounits"]) else {
        return Vec::new();
    };
    out.lines()
        .filter_map(|line| {
            let (name, mb) = line.rsplit_once(',')?;
            let mb: f64 = mb.trim().parse().ok()?;
            Some(Gpu { name: name.trim().to_string(), kind: GpuKind::Nvidia, vram_gb: round1(mb / 1024.0) })
        })
        .collect()
}

#[cfg(target_os = "linux")]
fn other_gpus() -> Vec<Gpu> {
    // AMD cards expose their dedicated memory through sysfs.
    let mut gpus = Vec::new();
    let Ok(cards) = std::fs::read_dir("/sys/class/drm") else { return gpus };
    for card in cards.flatten() {
        let name = card.file_name().to_string_lossy().to_string();
        if !name.starts_with("card") || name.contains('-') {
            continue;
        }
        let device = card.path().join("device");
        let vendor = std::fs::read_to_string(device.join("vendor")).unwrap_or_default();
        let vram = std::fs::read_to_string(device.join("mem_info_vram_total"))
            .ok()
            .and_then(|s| s.trim().parse::<f64>().ok())
            .map(|bytes| bytes / 1024f64.powi(3));
        match (vendor.trim(), vram) {
            // Integrated Radeon graphics report a small shared pool, not real VRAM.
            ("0x1002", Some(gb)) if gb >= 3.5 => gpus.push(Gpu { name: "AMD Radeon".into(), kind: GpuKind::Amd, vram_gb: round1(gb) }),
            ("0x1002", _) => gpus.push(Gpu { name: "AMD integrated graphics".into(), kind: GpuKind::Other, vram_gb: 0.0 }),
            ("0x8086", _) => gpus.push(Gpu { name: "Intel graphics".into(), kind: GpuKind::Other, vram_gb: 0.0 }),
            _ => {}
        }
    }
    gpus
}

#[cfg(target_os = "windows")]
fn other_gpus() -> Vec<Gpu> {
    // The registry holds the true 64-bit memory size (the usual WMI field
    // stops at 4 GB). One line per adapter: "name|bytes".
    let script = r#"Get-ItemProperty 'HKLM:\SYSTEM\CurrentControlSet\Control\Class\{4d36e968-e325-11ce-bfc1-08002be10318}\0*' -ErrorAction SilentlyContinue | ForEach-Object { if ($_.DriverDesc) { "$($_.DriverDesc)|$($_.'HardwareInformation.qwMemorySize')" } }"#;
    let Some(out) = run("powershell", &["-NoProfile", "-Command", script]) else {
        return Vec::new();
    };
    out.lines()
        .filter_map(|line| {
            let (name, bytes) = line.trim().split_once('|')?;
            let lower = name.to_lowercase();
            if lower.contains("nvidia") {
                return None; // already reported by nvidia-smi
            }
            let gb = bytes.trim().parse::<f64>().unwrap_or(0.0) / 1024f64.powi(3);
            let amd = lower.contains("amd") || lower.contains("radeon");
            Some(if amd && gb >= 3.5 {
                Gpu { name: name.to_string(), kind: GpuKind::Amd, vram_gb: round1(gb) }
            } else {
                Gpu { name: name.to_string(), kind: GpuKind::Other, vram_gb: 0.0 }
            })
        })
        .collect()
}

#[cfg(target_os = "macos")]
fn other_gpus() -> Vec<Gpu> {
    Vec::new() // Apple Silicon is handled as unified memory; Intel Macs run on the CPU
}

pub fn detect() -> Profile {
    let mut sys = sysinfo::System::new();
    sys.refresh_memory();
    sys.refresh_cpu_all();

    let cpu_brand = sys.cpus().first().map(|c| c.brand().trim().to_string()).unwrap_or_default();
    let apple_silicon = cfg!(all(target_os = "macos", target_arch = "aarch64"));

    let mut gpus = nvidia_gpus();
    gpus.extend(other_gpus());
    if apple_silicon {
        gpus.push(Gpu { name: format!("{cpu_brand} GPU"), kind: GpuKind::Other, vram_gb: 0.0 });
    }

    // Free space on the disk that holds the home directory (where models go).
    let home = dirs::home_dir().unwrap_or_default();
    let disks = sysinfo::Disks::new_with_refreshed_list();
    let disk_free_gb = disks
        .iter()
        .filter(|d| home.starts_with(d.mount_point()))
        .max_by_key(|d| d.mount_point().as_os_str().len())
        .map(|d| (d.available_space() as f64 / 1e9).round());

    evaluate(Specs {
        apple_silicon,
        os_name: sysinfo::System::long_os_version().unwrap_or_else(|| std::env::consts::OS.to_string()),
        cpu_brand,
        cpu_threads: sys.cpus().len(),
        // Machines report slightly less than their nominal memory; round to whole GB.
        ram_gb: (sys.total_memory() as f64 / 1024f64.powi(3)).round(),
        gpus,
        disk_free_gb,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn machine(apple: bool, ram: f64, gpus: Vec<Gpu>) -> Profile {
        evaluate(Specs {
            apple_silicon: apple,
            os_name: "test".into(),
            cpu_brand: if apple { "Apple M4".into() } else { "Generic CPU".into() },
            cpu_threads: 8,
            ram_gb: ram,
            gpus,
            disk_free_gb: Some(200.0),
        })
    }

    #[test]
    fn apple_silicon_uses_most_of_ram() {
        let p = machine(true, 16.0, vec![]);
        assert_eq!(p.accelerator, Accelerator::Apple);
        assert_eq!(p.budget_gb, 11.0);
        assert_eq!(p.tier, "Capable");
    }

    #[test]
    fn nvidia_budget_follows_vram_not_ram() {
        let p = machine(false, 64.0, vec![Gpu { name: "RTX".into(), kind: GpuKind::Nvidia, vram_gb: 8.0 }]);
        assert_eq!(p.accelerator, Accelerator::Nvidia);
        assert_eq!(p.budget_gb, 7.4);
    }

    #[test]
    fn integrated_graphics_fall_back_to_cpu() {
        let p = machine(false, 16.0, vec![Gpu { name: "Intel".into(), kind: GpuKind::Other, vram_gb: 0.0 }]);
        assert_eq!(p.accelerator, Accelerator::Cpu);
        assert_eq!(p.budget_gb, 8.0);
        assert!(p.score < machine(true, 16.0, vec![]).score);
    }

    #[test]
    fn capacity_grows_with_memory_and_shrinks_with_model_size_and_context() {
        let laptop = machine(true, 16.0, vec![]);
        let server = machine(false, 128.0, vec![Gpu { name: "GPU".into(), kind: GpuKind::Nvidia, vram_gb: 48.0 }]);
        assert_eq!(simultaneous(&laptop, 5.2, 8192), 6);
        assert_eq!(simultaneous(&laptop, 9.5, 8192), 1); // fits, with room for one conversation
        assert_eq!(simultaneous(&laptop, 20.0, 8192), 0); // does not fit
        assert!(simultaneous(&server, 5.2, 8192) > 30);
        assert!(simultaneous(&laptop, 5.2, 32768) < simultaneous(&laptop, 5.2, 8192));
    }

    #[test]
    fn speed_is_described_in_words() {
        assert_eq!(speed_in_words(60.0), "Very fast");
        assert!(speed_in_words(17.0).starts_with("Fast"));
        assert!(speed_in_words(9.0).starts_with("Comfortable"));
        assert!(speed_in_words(3.0).starts_with("Slow"));
    }

    #[test]
    fn tiny_machine_still_gets_a_budget() {
        assert!(machine(false, 4.0, vec![]).budget_gb > 1.0);
    }
}
