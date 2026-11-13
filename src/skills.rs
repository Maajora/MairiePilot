//! What a model can do, in words anyone understands: read documents, see
//! pictures, use tools such as the calendar, reason step by step, write code.
//! For installed models this comes from the runtime; for models in the
//! catalog, from their Hugging Face description.

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Skill {
    Documents,
    Pictures,
    Tools,
    Reasoning,
    Code,
}

impl Skill {
    /// A few words for a label.
    pub fn label(self) -> &'static str {
        match self {
            Skill::Documents => "Reads documents",
            Skill::Pictures => "Sees pictures and screenshots",
            Skill::Tools => "Uses your calendar and tools",
            Skill::Reasoning => "Thinks step by step",
            Skill::Code => "Writes code",
        }
    }

    /// One sentence saying what that means in practice.
    pub fn explanation(self) -> &'static str {
        match self {
            Skill::Documents => "Attach a PDF, Word, Excel, PowerPoint or text file, or connect a folder, and it answers from what is written there.",
            Skill::Pictures => "Attach a photo or a screenshot and it can describe it, read the text in it, or copy a timetable into your calendar.",
            Skill::Tools => "It can act for you once you have connected them: look at and change your calendar, work with OpenProject. It always asks before changing anything.",
            Skill::Reasoning => "With “Think longer” switched on, it works through hard questions step by step before answering.",
            Skill::Code => "Specialised in programming: writing, explaining and fixing code.",
        }
    }
}

/// Skills of a model in the catalog.
pub fn of_catalog(vision: bool, tools: bool, coder: bool) -> Vec<Skill> {
    let mut skills = vec![Skill::Documents];
    if vision {
        skills.push(Skill::Pictures);
    }
    if tools {
        skills.push(Skill::Tools);
    }
    if coder {
        skills.push(Skill::Code);
    }
    skills
}

/// Skills of an installed model, from what the runtime reports about it.
pub fn of_installed(name: &str, capabilities: &[String]) -> Vec<Skill> {
    let has = |capability: &str| capabilities.iter().any(|c| c == capability);
    let mut skills = of_catalog(has("vision"), has("tools"), name.to_lowercase().contains("coder"));
    if has("thinking") {
        skills.insert(skills.len().min(3), Skill::Reasoning);
    }
    skills
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_chat_model_reads_documents_and_the_rest_depends_on_the_model() {
        assert_eq!(of_catalog(false, false, false), [Skill::Documents]);
        assert_eq!(of_catalog(true, true, false), [Skill::Documents, Skill::Pictures, Skill::Tools]);
        let caps: Vec<String> = ["completion", "tools", "thinking"].iter().map(|s| s.to_string()).collect();
        assert_eq!(of_installed("qwen3:8b", &caps), [Skill::Documents, Skill::Tools, Skill::Reasoning]);
        let caps: Vec<String> = ["completion", "vision"].iter().map(|s| s.to_string()).collect();
        assert_eq!(of_installed("qwen3-coder:30b", &caps), [Skill::Documents, Skill::Pictures, Skill::Code]);
    }
}
