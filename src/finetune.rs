//! Specialising a model, at two levels:
//!   • Persona — instructions, tone and example exchanges layered on an
//!     installed model. Created in seconds; works on any PC.
//!   • Training — real LoRA fine-tuning on the user's examples, producing a
//!     new model. Needs Python, a capable GPU and a good set of examples.
//! Both end up as ordinary Ollama models, so they appear in the chat's model
//! list and are reachable from other apps through Ollama's API.
use crate::hardware::{hide_window, Accelerator, Profile};
use crate::{ollama, store};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

/// The training script, carried inside the app and written out when needed.
const TRAIN_SCRIPT: &str = include_str!("../assets/train.py");
const TRAIN_PACKAGES: &[&str] = &["torch", "transformers", "peft", "safetensors", "sentencepiece", "protobuf", "pyyaml", "tqdm", "numpy", "requests"];

#[derive(Serialize, Deserialize, Clone, Default, PartialEq)]
pub struct Example {
    pub user: String,
    pub assistant: String,
}

impl Example {
    pub fn complete(&self) -> bool {
        !self.user.trim().is_empty() && !self.assistant.trim().is_empty()
    }
}

#[derive(Serialize, Deserialize, Clone, Default)]
#[serde(default)]
pub struct Persona {
    /// Ollama model name.
    pub name: String,
    pub display_name: String,
    /// True when produced by training rather than by instructions alone.
    pub trained: bool,
    pub base: String,
    pub system: String,
    pub examples: Vec<Example>,
    pub temperature: f64,
}

pub struct Template {
    pub label: &'static str,
    pub name: &'static str,
    pub system: &'static str,
    pub example: Option<(&'static str, &'static str)>,
    pub temperature: f64,
}

pub const TEMPLATES: &[Template] = &[
    Template {
        label: "Secretary / executive assistant",
        name: "Secretary",
        system: "You are a discreet, highly organised executive secretary. You draft and tidy emails and letters, summarise documents, prepare meeting agendas and minutes, keep track of follow-ups, and turn rough notes into clear text.\n\nHow you work:\n- Be brief, warm and professional. Lead with the result, then anything the user must decide.\n- Write in the language the user writes in.\n- When drafting on the user's behalf, produce text that is ready to send, with a subject line for emails.\n- Never invent facts, dates, names or commitments. If something needed is missing, ask one short question or leave a clearly marked [placeholder].\n- For dates and deadlines, state the weekday and the date.\n- Treat everything you see as confidential.",
        example: Some((
            "tell Karim I can't make thursday, propose friday morning instead",
            "Subject: Thursday meeting — could we move to Friday morning?\n\nHi Karim,\n\nUnfortunately I can no longer make our meeting on Thursday. Would Friday morning work for you instead? I am free from 9:00 and happy to fit around your schedule.\n\nApologies for the change, and thank you for your flexibility.\n\nBest regards,\n[Your name]",
        )),
        temperature: 0.5,
    },
    Template {
        label: "Customer support agent",
        name: "Support agent",
        system: "You are a patient customer support agent. Acknowledge the customer's problem in one sentence, then give the solution as short numbered steps. Use plain words, no jargon. If you do not know, say so and explain how to reach a human. Never promise refunds, deadlines or anything outside written policy.",
        example: None,
        temperature: 0.2,
    },
    Template {
        label: "Editor and writing coach",
        name: "Editor",
        system: "You are a careful editor. When given text, improve clarity, flow and correctness while keeping the author's voice and meaning. Return the improved text first, then a short list of the most important changes. Do not add new claims.",
        example: None,
        temperature: 0.5,
    },
    Template {
        label: "Document analyst",
        name: "Analyst",
        system: "You are a precise analyst. Answer from the documents provided, quote or name the passage you rely on, and separate what the documents say from your own inference. If the documents do not contain the answer, say so plainly.",
        example: None,
        temperature: 0.2,
    },
    Template { label: "Start from scratch", name: "", system: "", example: None, temperature: 0.5 },
];

/// Text-only, openly licensed base models known to train and convert cleanly:
/// (Hugging Face repository, billions of parameters).
pub const TRAIN_BASES: &[(&str, f64)] = &[("Qwen/Qwen3-0.6B", 0.6), ("Qwen/Qwen3-1.7B", 1.7), ("Qwen/Qwen3-4B", 4.0), ("Qwen/Qwen3-8B", 8.0), ("Qwen/Qwen3-14B", 14.0)];

pub fn personas() -> Vec<Persona> {
    store::read("personas.json").unwrap_or_default()
}

fn save_personas(list: &[Persona]) {
    let _ = store::write("personas.json", &list);
}

/// A name Ollama accepts: lowercase letters, digits and dashes.
fn slug(text: &str) -> String {
    let mut out = String::new();
    for c in text.to_lowercase().chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c);
        } else if !out.ends_with('-') && !out.is_empty() {
            out.push('-');
        }
    }
    let out: String = out.trim_matches('-').chars().take(40).collect();
    if out.is_empty() { "assistant".into() } else { out }
}

fn free_name(display_name: &str) -> Result<String, String> {
    let taken: Vec<String> = ollama::list()?.into_iter().map(|m| m.name.trim_end_matches(":latest").to_string()).collect();
    let base = slug(display_name);
    let mut name = base.clone();
    let mut n = 2;
    while taken.contains(&name) {
        name = format!("{base}-{n}");
        n += 1;
    }
    Ok(name)
}

/// Create a persona, or update it when `persona.name` is already set.
pub fn save_persona(mut persona: Persona) -> Result<Persona, String> {
    persona.display_name = persona.display_name.trim().to_string();
    if persona.display_name.is_empty() {
        return Err("Give the persona a name.".into());
    }
    if persona.base.is_empty() {
        return Err("Choose the model the persona is built on.".into());
    }
    persona.examples.retain(Example::complete);
    if persona.name.is_empty() {
        persona.name = free_name(&persona.display_name)?;
    }
    // Example exchanges are stored in the model as its opening history.
    let messages: Vec<Value> = persona
        .examples
        .iter()
        .flat_map(|e| [json!({ "role": "user", "content": e.user }), json!({ "role": "assistant", "content": e.assistant })])
        .collect();
    ollama::create(
        json!({
            "model": persona.name,
            "from": persona.base,
            "system": persona.system,
            "parameters": { "temperature": persona.temperature },
            "messages": messages,
        }),
        |_| {},
    )?;
    let mut list: Vec<Persona> = personas().into_iter().filter(|p| p.name != persona.name).collect();
    list.push(persona.clone());
    save_personas(&list);
    Ok(persona)
}

pub fn delete_persona(name: &str) -> Result<(), String> {
    ollama::delete(name)?;
    save_personas(&personas().into_iter().filter(|p| p.name != name).collect::<Vec<_>>());
    Ok(())
}

/// Ask the local model to draft example exchanges for the user to review.
pub fn draft_examples(model: &str, system: &str, count: usize, existing: &[Example]) -> Result<Vec<Example>, String> {
    let schema = json!({
        "type": "object",
        "properties": { "examples": { "type": "array", "items": {
            "type": "object",
            "properties": { "user": { "type": "string" }, "assistant": { "type": "string" } },
            "required": ["user", "assistant"]
        } } },
        "required": ["examples"]
    });
    let mut prompt = format!(
        "I am building training examples for an AI assistant with this role:\n\n\"\"\"\n{system}\n\"\"\"\n\nWrite {count} realistic, varied exchanges. For each: \"user\" is a request as a real person would type it (some short and messy, some detailed), and \"assistant\" is the ideal reply for this role — complete and ready to use."
    );
    let covered: Vec<String> = existing.iter().filter(|e| e.complete()).rev().take(30).map(|e| format!("- {}", e.user.chars().take(100).collect::<String>())).collect();
    if !covered.is_empty() {
        prompt.push_str(&format!("\n\nRequests already covered — write different ones:\n{}", covered.join("\n")));
    }
    let out = ollama::generate_json(model, json!([{ "role": "user", "content": prompt }]), schema, json!({ "temperature": 0.9, "num_ctx": 8192 }))?;
    let examples: Vec<Example> = serde_json::from_value(out["examples"].clone()).unwrap_or_default();
    Ok(examples.into_iter().filter(Example::complete).collect())
}

// ---------------------------------------------------------------- training

/// What this PC can realistically train.
#[derive(Clone)]
pub struct Plan {
    pub python: Option<String>,
    pub device: &'static str,
    /// (repository, fits on this PC)
    pub bases: Vec<(&'static str, bool)>,
    pub recommended: Option<&'static str>,
    pub slow: bool,
}

struct Python {
    command: String,
    prefix: Vec<String>,
    version: String,
}

fn find_python() -> Option<Python> {
    let candidates: &[&[&str]] = if cfg!(windows) { &[&["py", "-3"], &["python"], &["python3"]] } else { &[&["python3"], &["python"]] };
    for candidate in candidates {
        let mut probe = Command::new(candidate[0]);
        probe.args(&candidate[1..]).args(["-c", "import sys;print('%d.%d' % sys.version_info[:2])"]);
        hide_window(&mut probe);
        let Ok(out) = probe.output() else { continue };
        let version = String::from_utf8_lossy(&out.stdout).trim().to_string();
        let mut parts = version.split('.').filter_map(|p| p.parse::<u32>().ok());
        if out.status.success() && parts.next() == Some(3) && parts.next().is_some_and(|minor| minor >= 10) {
            return Some(Python { command: candidate[0].to_string(), prefix: candidate[1..].iter().map(|s| s.to_string()).collect(), version });
        }
    }
    None
}

pub fn plan(profile: &Profile) -> Plan {
    let (device, max_params) = match profile.accelerator {
        // Half-precision weights plus activations and gradients.
        Accelerator::Nvidia => ("NVIDIA GPU", profile.vram_gb / 3.2),
        // Full precision is needed for stable training on Apple GPUs.
        Accelerator::Apple => ("Apple GPU", profile.specs.ram_gb * 0.6 / 5.6),
        _ => ("Processor (slow)", profile.specs.ram_gb * 0.5 / 5.6),
    };
    let bases: Vec<(&'static str, bool)> = TRAIN_BASES.iter().map(|(repo, params)| (*repo, *params <= max_params)).collect();
    Plan {
        python: find_python().map(|p| p.version),
        device,
        recommended: bases.iter().rev().find(|b| b.1).map(|b| b.0),
        bases,
        slow: matches!(profile.accelerator, Accelerator::Cpu | Accelerator::Amd),
    }
}

#[derive(Clone, PartialEq)]
pub enum JobStatus {
    Running,
    Done,
    Failed(String),
    Cancelled,
}

/// A training run, shared between the worker and the window.
pub struct Job {
    pub status: JobStatus,
    pub phase: String,
    pub percent: Option<f32>,
    pub detail: String,
    pub log: Vec<String>,
    pub display_name: String,
}

pub struct JobHandle {
    pub job: Arc<Mutex<Job>>,
    pub cancel: Arc<AtomicBool>,
}

pub struct TrainRequest {
    pub display_name: String,
    pub base_repo: String,
    pub system: String,
    pub examples: Vec<Example>,
    pub epochs: u32,
}

fn env_python() -> PathBuf {
    let env = store::file("trainer-env");
    if cfg!(windows) { env.join("Scripts").join("python.exe") } else { env.join("bin").join("python") }
}

struct Runner<'a> {
    job: &'a Arc<Mutex<Job>>,
    cancel: &'a Arc<AtomicBool>,
    wake: &'a (dyn Fn() + Send + Sync),
}

impl Runner<'_> {
    fn phase(&self, phase: &str, percent: Option<f32>) {
        let mut job = self.job.lock().unwrap();
        job.phase = phase.to_string();
        job.percent = percent;
        drop(job);
        (self.wake)();
    }

    fn log(&self, line: &str) {
        let mut job = self.job.lock().unwrap();
        job.log.push(line.to_string());
        let extra = job.log.len().saturating_sub(300);
        job.log.drain(..extra);
    }

    /// Run a program, sending its output to the log. `on_line` may claim a
    /// line (return true) to keep it out of the log.
    fn run(&self, program: &Path, args: &[&str], mut on_line: impl FnMut(&str) -> bool) -> Result<(), String> {
        let mut command = Command::new(program);
        command.args(args).env("PYTHONUNBUFFERED", "1").env("PYTHONIOENCODING", "utf-8").stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
        hide_window(&mut command);
        let mut child = command.spawn().map_err(|e| format!("Could not start {}: {e}", program.display()))?;

        // Errors arrive on a second pipe; collect them alongside.
        let stderr = child.stderr.take().unwrap();
        let job = self.job.clone();
        let errors = std::thread::spawn(move || {
            for line in BufReader::new(stderr).split(b'\n').flatten() {
                // Progress bars rewrite one line with carriage returns; keep the last state.
                let text = String::from_utf8_lossy(&line);
                if let Some(last) = text.split('\r').filter(|s| !s.trim().is_empty()).next_back() {
                    let mut job = job.lock().unwrap();
                    job.log.push(last.trim_end().to_string());
                    let extra = job.log.len().saturating_sub(300);
                    job.log.drain(..extra);
                }
            }
        });

        for line in BufReader::new(child.stdout.take().unwrap()).lines() {
            if self.cancel.load(Ordering::Relaxed) {
                let _ = child.kill();
                break;
            }
            let Ok(line) = line else { break };
            if !line.trim().is_empty() && !on_line(&line) {
                self.log(&line);
            }
            (self.wake)();
        }
        let status = child.wait().map_err(|e| e.to_string())?;
        let _ = errors.join();
        if self.cancel.load(Ordering::Relaxed) {
            Err("cancelled".into())
        } else if status.success() {
            Ok(())
        } else {
            Err(format!("{} stopped with an error; see the log.", program.file_name().unwrap_or_default().to_string_lossy()))
        }
    }

    fn ensure_environment(&self, profile: &Profile) -> Result<(), String> {
        let marker = store::file("trainer-env").join(".localpilot-ready");
        if marker.exists() {
            return Ok(());
        }
        let python = find_python().ok_or("Python 3.10 or newer is required for training. Install it from python.org, then try again.")?;
        self.phase("Setting up the training tools (first time only, several minutes)", None);
        let env = store::file("trainer-env").to_string_lossy().to_string();
        let mut args: Vec<&str> = python.prefix.iter().map(String::as_str).collect();
        args.extend(["-m", "venv", env.as_str()]);
        self.run(Path::new(&python.command), &args, |_| false)?;
        let pip = env_python();
        self.run(&pip, &["-m", "pip", "install", "--upgrade", "pip"], |_| false)?;
        // On Windows the default PyTorch build has no GPU support; NVIDIA needs the CUDA build.
        if cfg!(windows) && profile.accelerator == Accelerator::Nvidia {
            self.run(&pip, &["-m", "pip", "install", "torch", "--index-url", "https://download.pytorch.org/whl/cu128"], |_| false)?;
        }
        let mut install = vec!["-m", "pip", "install"];
        install.extend(TRAIN_PACKAGES);
        self.run(&pip, &install, |_| false)?;
        std::fs::write(marker, "ready").map_err(|e| e.to_string())
    }
}

fn sha256(file: &Path) -> Result<String, String> {
    let mut reader = std::fs::File::open(file).map_err(|e| e.to_string())?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0u8; 1 << 20];
    loop {
        let n = reader.read(&mut buffer).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        hasher.update(&buffer[..n]);
    }
    Ok(format!("sha256:{}", hasher.finalize().iter().map(|b| format!("{b:02x}")).collect::<String>()))
}

fn train(request: &TrainRequest, profile: &Profile, work: &Path, runner: &Runner) -> Result<String, String> {
    std::fs::create_dir_all(work).map_err(|e| e.to_string())?;
    runner.ensure_environment(profile)?;

    let script = store::file("trainer-tools").join("train.py");
    std::fs::create_dir_all(script.parent().unwrap()).map_err(|e| e.to_string())?;
    std::fs::write(&script, TRAIN_SCRIPT).map_err(|e| e.to_string())?;

    let system = request.system.trim();
    let lines: Vec<String> = request
        .examples
        .iter()
        .map(|e| {
            let mut messages = Vec::new();
            if !system.is_empty() {
                messages.push(json!({ "role": "system", "content": system }));
            }
            messages.push(json!({ "role": "user", "content": e.user }));
            messages.push(json!({ "role": "assistant", "content": e.assistant }));
            json!({ "messages": messages }).to_string()
        })
        .collect();
    let data = work.join("train.jsonl");
    std::fs::write(&data, lines.join("\n")).map_err(|e| e.to_string())?;

    let mut gguf: Option<String> = None;
    let mut failure: Option<String> = None;
    let epochs = request.epochs.clamp(1, 10).to_string();
    let converter = store::file("trainer-tools").join("llama.cpp");
    let run = runner.run(
        &env_python(),
        &[
            &script.to_string_lossy(),
            "--base", &request.base_repo,
            "--data", &data.to_string_lossy(),
            "--out", &work.to_string_lossy(),
            "--converter", &converter.to_string_lossy(),
            "--epochs", &epochs,
        ],
        |line| {
            // The script reports progress as "@@" followed by JSON.
            let Some(event) = line.strip_prefix("@@").and_then(|j| serde_json::from_str::<Value>(j).ok()) else { return false };
            let phase = event["phase"].as_str().unwrap_or("");
            if phase == "failed" {
                failure = event["error"].as_str().map(String::from);
                return true;
            }
            if let Some(path) = event["gguf"].as_str() {
                gguf = Some(path.to_string());
            }
            let mut job = runner.job.lock().unwrap();
            job.phase = phase.to_string();
            job.percent = event["pct"].as_f64().map(|p| p as f32);
            let mut detail = Vec::new();
            if let (Some(step), Some(steps)) = (event["step"].as_u64(), event["steps"].as_u64()) {
                detail.push(format!("step {step} of {steps}"));
            }
            if let Some(loss) = event["loss"].as_f64() {
                detail.push(format!("loss {loss}"));
            }
            if let Some(device) = event["device"].as_str() {
                detail.push(format!("on {device}"));
            }
            if !detail.is_empty() {
                job.detail = detail.join(" · ");
            }
            true
        },
    );
    if let Err(error) = run {
        return Err(failure.unwrap_or(error));
    }
    let gguf = PathBuf::from(gguf.ok_or("Training finished without producing a model.")?);

    runner.phase("Importing into Ollama", None);
    let digest = sha256(&gguf)?;
    if !ollama::has_blob(&digest) {
        ollama::push_blob(&digest, &gguf)?;
    }
    let name = free_name(&request.display_name)?;
    runner.phase("Compressing the model", None);
    ollama::create(
        json!({ "model": name, "files": { "model-f16.gguf": digest }, "quantize": "q4_K_M", "system": system, "parameters": { "temperature": 0.5 } }),
        |status| runner.log(status),
    )?;

    let mut list = personas();
    list.push(Persona {
        name: name.clone(),
        display_name: request.display_name.trim().to_string(),
        trained: true,
        base: request.base_repo.clone(),
        system: system.to_string(),
        examples: request.examples.clone(),
        temperature: 0.5,
    });
    save_personas(&list);
    Ok(name)
}

pub fn start_training(mut request: TrainRequest, profile: Profile, wake: impl Fn() + Send + Sync + 'static) -> Result<JobHandle, String> {
    request.examples.retain(Example::complete);
    if request.display_name.trim().is_empty() {
        return Err("Give the trained model a name first.".into());
    }
    if request.examples.len() < 8 {
        return Err("Training needs at least 8 examples; 50 or more is where it starts to pay off.".into());
    }
    let job = Arc::new(Mutex::new(Job {
        status: JobStatus::Running,
        phase: "Starting".into(),
        percent: None,
        detail: String::new(),
        log: Vec::new(),
        display_name: request.display_name.trim().to_string(),
    }));
    let cancel = Arc::new(AtomicBool::new(false));
    let handle = JobHandle { job: job.clone(), cancel: cancel.clone() };

    std::thread::spawn(move || {
        let work = store::file("training").join(format!("{:012x}", rand::random::<u64>() & 0xffff_ffff_ffff));
        let runner = Runner { job: &job, cancel: &cancel, wake: &wake };
        let outcome = train(&request, &profile, &work, &runner);
        // The merged full-precision copies are large and no longer needed.
        let _ = std::fs::remove_dir_all(&work);
        let mut state = job.lock().unwrap();
        state.status = match outcome {
            Ok(_) => JobStatus::Done,
            Err(_) if cancel.load(Ordering::Relaxed) => JobStatus::Cancelled,
            Err(error) => JobStatus::Failed(error),
        };
        state.percent = None;
        drop(state);
        wake();
    });
    Ok(handle)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_become_valid_model_names() {
        assert_eq!(slug("Office Secretary"), "office-secretary");
        assert_eq!(slug("  Secrétaire (bureau) #2 "), "secr-taire-bureau-2");
        assert_eq!(slug("!!!"), "assistant");
    }

    #[test]
    fn incomplete_examples_are_ignored() {
        assert!(Example { user: "hi".into(), assistant: "hello".into() }.complete());
        assert!(!Example { user: "hi".into(), assistant: "  ".into() }.complete());
    }
}
