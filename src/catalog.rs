//! The model catalog: open-weight chat models published as GGUF files on
//! Hugging Face. Entries are built from live Hugging Face metadata (file sizes,
//! licence, release date, downloads), so the recommender works from facts about
//! each model rather than a hard-coded table. A snapshot ships inside the app
//! for offline use and can be refreshed from the interface.
use crate::hardware::{estimate_speed, Accelerator, Profile};
use crate::store;
use crate::tr;
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashSet;
use std::time::Duration;

const HF: &str = "https://huggingface.co";
const SNAPSHOT: &str = include_str!("../assets/catalog-snapshot.json");

/// Model families picked by hand. Always included in the catalog.
const SEEDS: &[&str] = &[
    "unsloth/Qwen3.5-0.8B-GGUF",
    "unsloth/Qwen3.5-2B-GGUF",
    "unsloth/Qwen3.5-4B-GGUF",
    "unsloth/Qwen3.5-9B-GGUF",
    "unsloth/Qwen3.6-27B-GGUF",
    "unsloth/Qwen3.6-35B-A3B-GGUF",
    "unsloth/gemma-4-E2B-it-GGUF",
    "unsloth/gemma-4-E4B-it-GGUF",
    "unsloth/gemma-4-12b-it-GGUF",
    "unsloth/gemma-4-26B-A4B-it-GGUF",
    "unsloth/gemma-4-31B-it-GGUF",
    "unsloth/gpt-oss-20b-GGUF",
    "Qwen/Qwen3-4B-GGUF",
    "Qwen/Qwen3-8B-GGUF",
    "Qwen/Qwen3-14B-GGUF",
    "Qwen/Qwen3-32B-GGUF",
    "unsloth/Qwen3-Coder-30B-A3B-Instruct-GGUF",
    "bartowski/phi-4-GGUF",
    "bartowski/mistralai_Mistral-Small-3.2-24B-Instruct-2506-GGUF",
    "bartowski/Llama-3.3-70B-Instruct-GGUF",
];

/// Publishers whose GGUF conversions are widely used. A refresh looks at their
/// most-downloaded recent chat models so the catalog keeps up with releases.
const TRUSTED: &[&str] = &[
    "unsloth", "bartowski", "lmstudio-community", "ggml-org", "Qwen", "google", "microsoft", "mistralai", "LiquidAI", "nvidia", "openai",
];

/// Quantisations we are willing to recommend: (name, share of quality kept,
/// typical bits per weight). "UD-" files are Unsloth's dynamic variants.
const QUANTS: &[(&str, f64, f64)] = &[
    ("Q8_0", 1.0, 8.5),
    ("Q6_K", 0.99, 6.6),
    ("Q5_K_M", 0.98, 5.7),
    ("Q4_K_M", 0.96, 4.9),
    ("Q4_K_S", 0.95, 4.6),
    ("Q4_0", 0.94, 4.6),
    ("Q3_K_M", 0.80, 3.9),
    ("UD-Q8_K_XL", 1.0, 9.0),
    ("UD-Q6_K", 0.99, 6.6),
    ("UD-Q5_K_M", 0.98, 5.7),
    ("UD-Q4_K_XL", 0.965, 5.0),
    ("UD-Q4_K_M", 0.96, 4.9),
    ("UD-Q4_K_S", 0.95, 4.6),
    ("UD-Q3_K_M", 0.80, 3.9),
];

fn quant_info(quant: &str) -> Option<(f64, f64)> {
    QUANTS.iter().find(|(name, _, _)| *name == quant).map(|(_, quality, bits)| (*quality, *bits))
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct ModelFile {
    pub quant: String,
    pub file: String,
    pub size_gb: f64,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Model {
    pub repo: String,
    pub name: String,
    pub publisher: String,
    pub family: String,
    pub params_b: f64,
    pub active_b: Option<f64>,
    pub license: String,
    pub base_model: Option<String>,
    pub downloads: u64,
    pub created_at: String,
    pub tools: bool,
    /// True when the model can look at pictures.
    #[serde(default)]
    pub vision: bool,
    pub coder: bool,
    pub curated: bool,
    pub files: Vec<ModelFile>,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Catalog {
    pub updated_at: String,
    pub models: Vec<Model>,
}

/// The newer of the snapshot built into the app and a locally refreshed copy.
pub fn load() -> Catalog {
    let shipped: Catalog = serde_json::from_str(SNAPSHOT).expect("built-in catalog is valid");
    match store::read::<Catalog>("catalog.json") {
        Some(local) if local.updated_at > shipped.updated_at => local,
        _ => shipped,
    }
}

// ------------------------------------------------------------- recommender

#[derive(Clone, Copy, PartialEq)]
pub enum Focus {
    General,
    Coding,
}

#[derive(Clone, Copy, PartialEq)]
pub enum Role {
    Recommended,
    Quality,
    Fastest,
}

/// One model at one quantisation, sized up against this PC.
#[derive(Clone, Debug)]
pub struct Choice {
    pub repo: String,
    pub name: String,
    pub publisher: String,
    pub quant: String,
    pub size_gb: f64,
    pub need_gb: f64,
    /// Estimated tokens per second.
    pub speed: u32,
    pub score: f64,
    pub params_b: f64,
    pub active_b: Option<f64>,
    pub license: String,
    pub created_at: String,
    pub downloads: u64,
    pub curated: bool,
    pub skills: Vec<crate::skills::Skill>,
    pub why: String,
}

impl Choice {
    /// The name Ollama downloads this model under.
    pub fn ollama_name(&self) -> String {
        format!("hf.co/{}:{}", self.repo, self.quant)
    }
    pub fn url(&self) -> String {
        format!("{HF}/{}", self.repo)
    }
}

#[derive(Clone, Default)]
pub struct Recommendation {
    pub recommended: Option<Choice>,
    pub quality: Option<Choice>,
    pub fastest: Option<Choice>,
    /// Every other model that fits, best quantisation of each.
    pub others: Vec<Choice>,
    pub catalog_date: String,
}

fn months_old(date: &str) -> f64 {
    match chrono::NaiveDate::parse_from_str(date, "%Y-%m-%d") {
        Ok(day) => (chrono::Utc::now().date_naive() - day).num_days() as f64 / 30.0,
        Err(_) => 36.0,
    }
}

/// Weights plus context cache plus runtime overhead.
pub fn memory_needed(size_gb: f64) -> f64 {
    size_gb * 1.06 + 0.9
}

fn score(model: &Model, quant: &str, focus: Focus) -> f64 {
    // Mixture-of-experts models hold more knowledge than their active size
    // but less than a dense model of the same total size.
    let effective = match model.active_b {
        Some(active) => model.params_b.powf(0.7) * active.powf(0.3),
        None => model.params_b,
    };
    let quality = quant_info(quant).map(|q| q.0).unwrap_or(0.9);
    let mut score = (1.0 + effective).log2() * quality;
    score *= 1.0 + (1.0 - months_old(&model.created_at) / 24.0).max(0.0) * 0.25; // newer generations are better per GB
    score *= 1.0 + ((model.downloads as f64 + 1.0).log10() / 70.0).min(0.1); // widely used = well tested
    if model.curated {
        score *= 1.05;
    }
    match (focus, model.coder) {
        (Focus::Coding, true) => score * 1.5, // a coding specialist beats a somewhat larger generalist
        (Focus::General, true) => score * 0.8,
        _ => score,
    }
}

pub fn recommend(profile: &Profile, catalog: &Catalog, focus: Focus) -> Recommendation {
    let min_speed = if profile.accelerator == Accelerator::Cpu { 4 } else { 8 };
    let budget = profile.budget_gb;

    let mut options: Vec<Choice> = Vec::new();
    for model in &catalog.models {
        for file in &model.files {
            let need = memory_needed(file.size_gb);
            if need > budget {
                continue;
            }
            let active = model.active_b.map(|a| a / model.params_b).unwrap_or(1.0);
            options.push(Choice {
                repo: model.repo.clone(),
                name: model.name.clone(),
                publisher: model.publisher.clone(),
                quant: file.quant.clone(),
                size_gb: file.size_gb,
                need_gb: (need * 10.0).round() / 10.0,
                speed: estimate_speed(profile, file.size_gb, active),
                score: score(model, &file.quant, focus),
                params_b: model.params_b,
                active_b: model.active_b,
                license: model.license.clone(),
                created_at: model.created_at.clone(),
                downloads: model.downloads,
                curated: model.curated,
                skills: crate::skills::of_catalog(model.vision, model.tools, model.coder),
                why: String::new(),
            });
        }
    }
    options.sort_by(|a, b| b.score.total_cmp(&a.score));

    // Only well-established models may be a headline pick: hand-picked
    // families, or discovered ones with a permissive licence and heavy use.
    let established = |o: &Choice| o.curated || ((o.license == "apache-2.0" || o.license == "mit") && o.downloads >= 500_000);
    // A dedicated GPU's memory is not shared with other apps, so it can be filled further.
    let comfy = match profile.accelerator {
        Accelerator::Apple => 0.66,
        Accelerator::Cpu => 0.55,
        Accelerator::Nvidia | Accelerator::Amd => 0.92,
    };
    let pick = |share: f64, speed_floor: u32, exclude: &[&str]| -> Option<Choice> {
        let pool = || options.iter().filter(|o| established(o) && !exclude.contains(&o.repo.as_str()));
        pool()
            .find(|o| o.need_gb <= budget * share && o.speed >= speed_floor)
            .or_else(|| pool().find(|o| o.need_gb <= budget * share))
            .cloned()
    };

    let mut recommended = pick(comfy, min_speed * 2, &[]).or_else(|| pick(1.0, 0, &[]));
    let taken: Vec<&str> = recommended.iter().map(|o| o.repo.as_str()).collect();
    // The quality pick is only worth showing if it really is better.
    let mut quality = pick(1.0, min_speed, &taken).filter(|q| recommended.as_ref().is_some_and(|r| q.score > r.score));
    let taken: Vec<&str> = recommended.iter().chain(quality.iter()).map(|o| o.repo.as_str()).collect();
    let mut fastest = pick(comfy * 0.5, min_speed * 3, &taken);

    let share = |o: &Choice| ((o.need_gb / budget) * 100.0).round();
    if let Some(o) = recommended.as_mut() {
        o.why = tr!("Uses about {}% of the memory available for AI, leaving room for your other apps, at an estimated {} tokens/s.", share(o), o.speed);
    }
    if let Some(o) = quality.as_mut() {
        o.why = tr!("The most capable model that fits ({}% of available memory). Slower, at an estimated {} tokens/s; close other heavy apps while using it.", share(o), o.speed);
    }
    if let Some(o) = fastest.as_mut() {
        o.why = tr!("Small and quick (estimated {} tokens/s). Good for short tasks or when the PC is busy.", o.speed);
    }

    let mut shown: HashSet<String> = [&recommended, &quality, &fastest].iter().filter_map(|o| o.as_ref().map(|c| c.repo.clone())).collect();
    let mut others = Vec::new();
    for o in &options {
        if shown.insert(o.repo.clone()) {
            others.push(o.clone()); // best-scoring quantisation of each model
        }
    }
    others.truncate(14);

    Recommendation { recommended, quality, fastest, others, catalog_date: catalog.updated_at.chars().take(10).collect() }
}

impl Recommendation {
    pub fn headline(&self) -> Vec<(Role, &Choice)> {
        [(Role::Recommended, &self.recommended), (Role::Quality, &self.quality), (Role::Fastest, &self.fastest)]
            .into_iter()
            .filter_map(|(role, choice)| choice.as_ref().map(|c| (role, c)))
            .collect()
    }
}

// ----------------------------------------------------- refresh from the Hub

fn hf(path: &str) -> Result<Value, String> {
    ureq::get(&format!("{HF}{path}"))
        .set("user-agent", "localpilot")
        .timeout(Duration::from_secs(20))
        .call()
        .map_err(|e| format!("Hugging Face: {e}"))?
        .into_json()
        .map_err(|e| e.to_string())
}

fn display_name(repo: &str) -> String {
    let name = repo.split('/').nth(1).unwrap_or(repo);
    let name = Regex::new(r"(?i)[-_.]gguf$").unwrap().replace(name, "");
    Regex::new(r"(?i)^(google|Qwen|mistralai|microsoft|meta-llama|openai|nvidia|deepseek-ai|zai-org)_")
        .unwrap()
        .replace(&name, "")
        .to_string()
}

fn family_key(repo: &str) -> String {
    let name = display_name(repo).to_lowercase();
    let name = Regex::new(r"-(it|qat|instruct|mtp)\b").unwrap().replace_all(&name, "");
    name.chars().filter(|c| c.is_ascii_alphanumeric()).collect()
}

/// "35B-A3B" → 35 total / 3 active (mixture of experts); "E4B" → 4; "9B" → 9.
fn parse_size(name: &str, total_params: Option<f64>) -> Option<(f64, Option<f64>)> {
    if let Some(c) = Regex::new(r"(?i)(\d+(?:\.\d+)?)B-A(\d+(?:\.\d+)?)B").unwrap().captures(name) {
        return Some((c[1].parse().ok()?, c[2].parse().ok()));
    }
    if let Some(c) = Regex::new(r"(?i)(?:^|[-_])E?(\d+(?:\.\d+)?)B(?:[-_.]|$)").unwrap().captures(name) {
        return Some((c[1].parse().ok()?, None));
    }
    total_params.map(|t| ((t / 1e8).round() / 10.0, None))
}

fn to_model(info: &Value, curated: bool) -> Option<Model> {
    let repo = info["id"].as_str()?.to_string();
    let name = display_name(&repo);
    let total = info["gguf"]["total"].as_f64();
    let (params_b, active_b) = parse_size(&name, total)?;

    // Repos also hold helper files (vision projectors, draft heads, split
    // parts in sub-folders). Keep only single-file weights whose size is
    // believable for the model's parameter count.
    let check_params = total.unwrap_or(params_b * 1e9);
    let quant_re = Regex::new(r"(?i)[-.]((?:UD-)?Q\d[A-Z0-9_]*)\.gguf$").unwrap();
    let helper_re = Regex::new(r"(?i)/|^mmproj|^mtp-|imatrix|-of-\d+").unwrap();
    let mut files = Vec::new();
    for sibling in info["siblings"].as_array()? {
        let (Some(file), Some(size)) = (sibling["rfilename"].as_str(), sibling["size"].as_f64()) else { continue };
        if helper_re.is_match(file) {
            continue;
        }
        let Some(c) = quant_re.captures(file) else { continue };
        let quant = c[1].to_uppercase();
        let Some((_, expected_bits)) = quant_info(&quant) else { continue };
        let bits = size * 8.0 / check_params;
        if bits < expected_bits * 0.7 || bits > expected_bits * 1.7 {
            continue;
        }
        files.push(ModelFile { quant, file: file.to_string(), size_gb: (size / 1e7).round() / 100.0 });
    }
    if files.is_empty() {
        return None;
    }
    files.sort_by(|a, b| a.size_gb.total_cmp(&b.size_gb));

    let card = &info["cardData"];
    let base_model = match &card["base_model"] {
        Value::String(s) => Some(s.clone()),
        Value::Array(list) => list.first().and_then(|v| v.as_str()).map(String::from),
        _ => None,
    };
    let template = info["gguf"]["chat_template"].as_str().unwrap_or("");
    Some(Model {
        publisher: repo.split('/').next().unwrap_or("").to_string(),
        family: family_key(&repo),
        coder: Regex::new(r"(?i)coder|code").unwrap().is_match(&name),
        repo,
        name,
        params_b,
        active_b,
        license: card["license"].as_str().unwrap_or("see model page").to_string(),
        base_model,
        downloads: info["downloads"].as_u64().unwrap_or(0),
        created_at: info["createdAt"].as_str().unwrap_or("").chars().take(10).collect(),
        tools: template.contains("tools"),
        // A picture-reading model is published with a "projector" file next to its weights.
        vision: matches!(info["pipeline_tag"].as_str(), Some("image-text-to-text") | Some("any-to-any")) && info["siblings"].as_array().is_some_and(|files| files.iter().any(|f| f["rfilename"].as_str().is_some_and(|n| n.contains("mmproj")))),
        curated,
        files,
    })
}

/// Popular recent chat models from trusted publishers that are not in the catalog yet.
fn discover(known: &HashSet<String>, limit: usize) -> Vec<String> {
    let not_chat = Regex::new(r"(?i)image|video|audio|tts|asr|speech|embed|rerank|ocr|omni|guard|classif|test|wan\d|ltx|flux|whisper|vl\b|-vl-|translate").unwrap();
    let modified = Regex::new(r"(?i)uncensored|abliterat|heretic|obliterat|roleplay|\brp\b|nsfw").unwrap();
    let cutoff = (chrono::Utc::now() - chrono::Duration::days(18 * 30)).format("%Y-%m-%d").to_string();

    let mut found: Vec<(u64, String)> = Vec::new();
    for author in TRUSTED {
        // One publisher being unreachable should not sink the refresh.
        let Ok(Value::Array(list)) = hf(&format!("/api/models?author={author}&filter=gguf&sort=downloads&limit=100")) else { continue };
        for m in list {
            let (Some(id), created) = (m["id"].as_str(), m["createdAt"].as_str().unwrap_or("")) else { continue };
            let name = id.split('/').nth(1).unwrap_or("");
            let tag = m["pipeline_tag"].as_str();
            let chat_tag = matches!(tag, None | Some("text-generation") | Some("image-text-to-text") | Some("any-to-any"));
            if created < cutoff.as_str() || !chat_tag || not_chat.is_match(name) || modified.is_match(name) {
                continue;
            }
            found.push((m["downloads"].as_u64().unwrap_or(0), id.to_string()));
        }
    }
    found.sort_by(|a, b| b.0.cmp(&a.0));
    let mut seen = known.clone();
    found.into_iter().filter(|(_, id)| seen.insert(family_key(id))).map(|(_, id)| id).take(limit).collect()
}

/// Rebuild the catalog from Hugging Face and save it. `progress` is told which
/// repository is being read.
pub fn refresh(progress: impl Fn(&str)) -> Result<Catalog, String> {
    let mut models = Vec::new();
    let add = |repo: &str, curated: bool, models: &mut Vec<Model>| {
        progress(repo);
        if let Ok(info) = hf(&format!("/api/models/{repo}?blobs=true")) {
            if let Some(model) = to_model(&info, curated) {
                models.push(model);
            }
        }
    };
    for repo in SEEDS {
        add(repo, true, &mut models);
    }
    if models.is_empty() {
        return Err("Could not reach Hugging Face; keeping the existing catalog.".into());
    }
    let known: HashSet<String> = models.iter().map(|m| m.family.clone()).collect();
    for repo in discover(&known, 24) {
        add(&repo, false, &mut models);
    }
    let catalog = Catalog { updated_at: chrono::Utc::now().to_rfc3339(), models };
    store::write("catalog.json", &catalog)?;
    Ok(catalog)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hardware::{evaluate, Gpu, GpuKind, Specs};

    fn profile(apple: bool, ram: f64, vram: f64) -> Profile {
        evaluate(Specs {
            apple_silicon: apple,
            os_name: String::new(),
            cpu_brand: if apple { "Apple M4".into() } else { "CPU".into() },
            cpu_threads: 8,
            ram_gb: ram,
            gpus: if vram > 0.0 { vec![Gpu { name: "GPU".into(), kind: GpuKind::Nvidia, vram_gb: vram }] } else { vec![] },
            disk_free_gb: None,
        })
    }

    fn shipped() -> Catalog {
        serde_json::from_str(SNAPSHOT).unwrap()
    }

    #[test]
    fn parses_model_sizes_from_names() {
        assert_eq!(parse_size("Qwen3.6-35B-A3B", None), Some((35.0, Some(3.0))));
        assert_eq!(parse_size("gemma-4-E4B-it", None), Some((4.0, None)));
        assert_eq!(parse_size("Qwen3.5-0.8B", None), Some((0.8, None)));
        assert_eq!(parse_size("flint", Some(39.8e9)), Some((39.8, None)));
        assert_eq!(parse_size("flint", None), None);
    }

    #[test]
    fn same_model_from_two_publishers_is_one_family() {
        assert_eq!(family_key("bartowski/google_gemma-4-12B-it-GGUF"), family_key("unsloth/gemma-4-12b-it-GGUF"));
    }

    #[test]
    fn every_pick_fits_in_memory() {
        let catalog = shipped();
        for p in [profile(true, 8.0, 0.0), profile(true, 16.0, 0.0), profile(true, 64.0, 0.0), profile(false, 16.0, 8.0), profile(false, 32.0, 24.0), profile(false, 8.0, 0.0)] {
            let rec = recommend(&p, &catalog, Focus::General);
            let main = rec.recommended.clone().expect("something should fit");
            for (_, choice) in rec.headline() {
                assert!(choice.need_gb <= p.budget_gb, "{} does not fit in {} GB", choice.name, p.budget_gb);
            }
            // The three headline picks are different models.
            let repos: HashSet<_> = rec.headline().iter().map(|(_, c)| c.repo.clone()).collect();
            assert_eq!(repos.len(), rec.headline().len());
            assert!(!main.why.is_empty());
        }
    }

    #[test]
    fn bigger_machines_get_bigger_models() {
        let catalog = shipped();
        let small = recommend(&profile(true, 8.0, 0.0), &catalog, Focus::General).recommended.unwrap();
        let large = recommend(&profile(true, 64.0, 0.0), &catalog, Focus::General).recommended.unwrap();
        assert!(large.params_b > small.params_b);
    }

    #[test]
    fn coding_focus_prefers_a_coding_model_when_one_fits() {
        let rec = recommend(&profile(false, 64.0, 24.0), &shipped(), Focus::Coding);
        assert!(rec.recommended.unwrap().name.to_lowercase().contains("coder"));
    }

    #[test]
    fn helper_files_are_not_mistaken_for_models() {
        let info = serde_json::json!({
            "id": "unsloth/Demo-4B-GGUF",
            "gguf": { "total": 4.0e9 },
            "siblings": [
                { "rfilename": "Demo-4B-Q4_K_M.gguf", "size": 2.5e9 },
                { "rfilename": "mmproj-F16.gguf", "size": 0.9e9 },
                { "rfilename": "MTP/mtp-Demo-4B-Q8_0.gguf", "size": 0.1e9 },
                { "rfilename": "mtp-Demo-4B-Q8_0.gguf", "size": 0.1e9 },
                { "rfilename": "Q8_0/Demo-4B-Q8_0-00001-of-00002.gguf", "size": 4.0e9 }
            ]
        });
        let model = to_model(&info, true).unwrap();
        assert_eq!(model.files.len(), 1);
        assert_eq!(model.files[0].quant, "Q4_K_M");
    }
}
