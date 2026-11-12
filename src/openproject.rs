//! OpenProject connector (REST API v3). Gives the assistant tools to read
//! projects and work packages and — only after the user approves each one in
//! the chat — to create work packages and add comments.
use crate::store;
use base64::Engine;
use serde_json::{json, Value};
use std::time::Duration;

struct Config {
    url: String,
    token: String,
}

fn saved() -> Config {
    let s = store::settings();
    Config { url: s.openproject_url.trim_end_matches('/').to_string(), token: s.openproject_token }
}

pub fn ready() -> bool {
    let s = store::settings();
    s.openproject_enabled && !s.openproject_url.is_empty() && !s.openproject_token.is_empty()
}

fn api(conf: &Config, method: &str, path: &str, body: Option<Value>) -> Result<Value, String> {
    if conf.url.is_empty() || conf.token.is_empty() {
        return Err("OpenProject is not connected yet.".into());
    }
    let auth = base64::engine::general_purpose::STANDARD.encode(format!("apikey:{}", conf.token));
    let request = ureq::request(method, &format!("{}/api/v3{path}", conf.url))
        .set("authorization", &format!("Basic {auth}"))
        .timeout(Duration::from_secs(20));
    let result = match body {
        Some(body) => request.send_json(body),
        None => request.call(),
    };
    match result {
        Ok(response) => response.into_json().map_err(|e| e.to_string()),
        Err(ureq::Error::Status(401, _)) => Err("OpenProject rejected the API token.".into()),
        Err(ureq::Error::Status(code, response)) => {
            let message = response.into_json::<Value>().ok().and_then(|v| v["message"].as_str().map(String::from));
            Err(message.unwrap_or_else(|| format!("OpenProject answered {code}.")))
        }
        Err(ureq::Error::Transport(t)) => Err(format!("Could not reach OpenProject at {} ({}).", conf.url, t.kind())),
    }
}

/// Check an address and token; returns the name of the account they belong to.
pub fn test(url: &str, token: &str) -> Result<String, String> {
    let conf = Config { url: url.trim().trim_end_matches('/').to_string(), token: token.trim().to_string() };
    let me = api(&conf, "GET", "/users/me", None)?;
    Ok(me["name"].as_str().unwrap_or("your account").to_string())
}

fn elements(data: &Value) -> Vec<Value> {
    data["_embedded"]["elements"].as_array().cloned().unwrap_or_default()
}

fn list_projects(conf: &Config) -> Result<Vec<Value>, String> {
    let data = api(conf, "GET", "/projects?pageSize=200", None)?;
    Ok(elements(&data).iter().map(|p| json!({ "id": p["id"], "identifier": p["identifier"], "name": p["name"] })).collect())
}

/// Find a project by number, identifier or (part of its) name.
fn resolve_project(conf: &Config, reference: &str) -> Result<Value, String> {
    let projects = list_projects(conf)?;
    let wanted = reference.trim().to_lowercase();
    let text = |p: &Value, key: &str| p[key].as_str().unwrap_or("").to_lowercase();
    let exact = projects.iter().find(|p| p["id"].to_string() == wanted || text(p, "identifier") == wanted || text(p, "name") == wanted);
    let found = exact.or_else(|| projects.iter().find(|p| text(p, "name").contains(&wanted)));
    found.cloned().ok_or_else(|| {
        let names: Vec<&str> = projects.iter().filter_map(|p| p["name"].as_str()).collect();
        format!("No project matches \"{reference}\". Available projects: {}.", if names.is_empty() { "none".to_string() } else { names.join(", ") })
    })
}

fn summarise(wp: &Value, with_description: bool) -> Value {
    let link = |rel: &str| wp["_links"][rel]["title"].clone();
    let mut out = json!({
        "id": wp["id"],
        "subject": wp["subject"],
        "type": link("type"),
        "status": link("status"),
        "priority": link("priority"),
        "assignee": link("assignee"),
        "project": link("project"),
        "dueDate": wp["dueDate"],
        "updatedAt": wp["updatedAt"],
    });
    if with_description {
        let description: String = wp["description"]["raw"].as_str().unwrap_or("").chars().take(4000).collect();
        out["description"] = json!(description);
    }
    out
}

/// Tools that change something in OpenProject; each call needs the user's approval.
pub fn needs_approval(tool: &str) -> bool {
    matches!(tool, "create_work_package" | "add_comment")
}

/// Tool descriptions in the format models expect.
pub fn tool_definitions() -> Value {
    let tool = |name: &str, description: &str, parameters: Value| json!({ "type": "function", "function": { "name": name, "description": description, "parameters": parameters } });
    json!([
        tool("list_projects", "List the OpenProject projects the user can access.", json!({ "type": "object", "properties": {} })),
        tool(
            "list_work_packages",
            "List work packages (tasks, bugs, milestones…) in OpenProject, most recently updated first.",
            json!({ "type": "object", "properties": {
                "project": { "type": "string", "description": "Project name or identifier. Leave out for all projects." },
                "status": { "type": "string", "enum": ["open", "all"], "description": "Only open work packages (default) or all." },
                "assigned_to_me": { "type": "boolean", "description": "Only work packages assigned to the user." },
                "limit": { "type": "integer", "description": "How many to return (default 20, maximum 50)." }
            } }),
        ),
        tool(
            "get_work_package",
            "Get one OpenProject work package with its description.",
            json!({ "type": "object", "properties": { "id": { "type": "integer", "description": "Work package number." } }, "required": ["id"] }),
        ),
        tool(
            "create_work_package",
            "Create a work package in an OpenProject project. The user is asked to approve it first.",
            json!({ "type": "object", "properties": {
                "project": { "type": "string", "description": "Project name or identifier." },
                "subject": { "type": "string", "description": "Short title." },
                "description": { "type": "string", "description": "Details, in Markdown." },
                "type": { "type": "string", "description": "Type name such as Task, Bug or Milestone (default: Task)." }
            }, "required": ["project", "subject"] }),
        ),
        tool(
            "add_comment",
            "Add a comment to an OpenProject work package. The user is asked to approve it first.",
            json!({ "type": "object", "properties": {
                "id": { "type": "integer", "description": "Work package number." },
                "comment": { "type": "string", "description": "Comment text, in Markdown." }
            }, "required": ["id", "comment"] }),
        ),
    ])
}

/// Models sometimes send numbers as strings; accept both.
fn number(value: &Value) -> Option<i64> {
    value.as_i64().or_else(|| value.as_str()?.trim().trim_start_matches('#').parse().ok())
}

pub fn run_tool(name: &str, args: &Value) -> Result<Value, String> {
    let conf = saved();
    match name {
        "list_projects" => Ok(json!(list_projects(&conf)?)),
        "list_work_packages" => {
            let mut filters = Vec::new();
            if args["status"].as_str() != Some("all") {
                filters.push(json!({ "status": { "operator": "o", "values": [] } }));
            }
            if args["assigned_to_me"].as_bool() == Some(true) {
                filters.push(json!({ "assignee": { "operator": "=", "values": ["me"] } }));
            }
            if let Some(project) = args["project"].as_str().filter(|p| !p.trim().is_empty()) {
                let project = resolve_project(&conf, project)?;
                filters.push(json!({ "project": { "operator": "=", "values": [project["id"].to_string()] } }));
            }
            let size = number(&args["limit"]).unwrap_or(20).clamp(1, 50);
            let query = format!(
                "/work_packages?filters={}&pageSize={size}&sortBy={}",
                encode(&Value::Array(filters).to_string()),
                encode(r#"[["updatedAt","desc"]]"#)
            );
            let data = api(&conf, "GET", &query, None)?;
            let items: Vec<Value> = elements(&data).iter().map(|wp| summarise(wp, false)).collect();
            Ok(json!({ "total": data["total"], "shown": items.len(), "workPackages": items }))
        }
        "get_work_package" => {
            let id = number(&args["id"]).ok_or("A work package number is required.")?;
            Ok(summarise(&api(&conf, "GET", &format!("/work_packages/{id}"), None)?, true))
        }
        "create_work_package" => {
            let project = resolve_project(&conf, args["project"].as_str().unwrap_or(""))?;
            let subject = args["subject"].as_str().filter(|s| !s.trim().is_empty()).ok_or("A subject is required.")?;
            let project_id = &project["id"];
            let types = elements(&api(&conf, "GET", &format!("/projects/{project_id}/types"), None)?);
            let wanted = args["type"].as_str().unwrap_or("task").to_lowercase();
            let kind = types.iter().find(|t| t["name"].as_str().unwrap_or("").to_lowercase() == wanted).or(types.first());
            let mut body = json!({ "subject": subject });
            if let Some(description) = args["description"].as_str() {
                body["description"] = json!({ "format": "markdown", "raw": description });
            }
            if let Some(kind) = kind {
                body["_links"] = json!({ "type": { "href": format!("/api/v3/types/{}", kind["id"]) } });
            }
            let wp = api(&conf, "POST", &format!("/projects/{project_id}/work_packages"), Some(body))?;
            Ok(json!({ "created": true, "id": wp["id"], "subject": wp["subject"], "project": project["name"], "url": format!("{}/work_packages/{}", conf.url, wp["id"]) }))
        }
        "add_comment" => {
            let id = number(&args["id"]).ok_or("A work package number is required.")?;
            let comment = args["comment"].as_str().filter(|s| !s.trim().is_empty()).ok_or("The comment is empty.")?;
            api(&conf, "POST", &format!("/work_packages/{id}/activities"), Some(json!({ "comment": { "raw": comment } })))?;
            Ok(json!({ "commented": true, "id": id }))
        }
        other => Err(format!("Unknown tool {other}")),
    }
}

/// Percent-encode a query-string value.
fn encode(text: &str) -> String {
    text.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => (b as char).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn query_values_are_percent_encoded() {
        assert_eq!(encode(r#"[{"a":"é"}]"#), "%5B%7B%22a%22%3A%22%C3%A9%22%7D%5D");
    }

    #[test]
    fn only_writing_tools_need_approval() {
        assert!(needs_approval("create_work_package"));
        assert!(needs_approval("add_comment"));
        assert!(!needs_approval("list_work_packages"));
    }

    #[test]
    fn numbers_are_accepted_as_text_too() {
        assert_eq!(number(&json!(42)), Some(42));
        assert_eq!(number(&json!("#42")), Some(42));
        assert_eq!(number(&json!("soon")), None);
    }
}
