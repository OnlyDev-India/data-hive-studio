//! The slash menu's commands (spec 0027 AC-7): the agent's built ins from
//! its profile, plus your own commands and skills found on disk at session
//! start. Only names and the frontmatter `description` are read, never a
//! file's body.

use super::super::settings::AgentKind;
use super::profiles::Profile;
use super::session_log::claude;
use serde::Serialize;
use std::collections::HashSet;
use std::io::Read;
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CommandSource {
    Builtin,
    User,
    Workspace,
}

#[derive(Debug, Clone, Serialize)]
pub struct AgentCommand {
    pub name: String,
    pub description: String,
    pub source: CommandSource,
    pub opens_screen: bool,
}

/// How far into a file the frontmatter is looked for.
const HEAD_BYTES: u64 = 4096;

/// The `description:` line of a file's frontmatter, if it has one.
fn description(path: &Path) -> String {
    let mut head = String::new();
    let read = std::fs::File::open(path).and_then(|f| f.take(HEAD_BYTES).read_to_string(&mut head));
    if read.is_err() {
        return String::new();
    }
    let mut lines = head.lines();
    if lines.next().map(str::trim) != Some("---") {
        return String::new();
    }
    lines
        .take_while(|l| l.trim() != "---")
        .find_map(|l| l.strip_prefix("description:"))
        .map(|d| d.trim().trim_matches(['"', '\'']).to_string())
        .unwrap_or_default()
}

/// `<dir>/**/*.md` as `/a:b` names (a subfolder becomes a `:` prefix).
fn command_files(dir: &Path, prefix: &str, source: CommandSource, out: &mut Vec<AgentCommand>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut entries: Vec<_> = entries.flatten().map(|e| e.path()).collect();
    entries.sort();
    for p in entries {
        let Some(stem) = p.file_stem().map(|s| s.to_string_lossy().into_owned()) else {
            continue;
        };
        if p.is_dir() {
            command_files(&p, &format!("{prefix}{stem}:"), source, out);
        } else if p.extension().is_some_and(|e| e == "md") {
            out.push(AgentCommand {
                name: format!("/{prefix}{stem}"),
                description: description(&p),
                source,
                opens_screen: false,
            });
        }
    }
}

/// `<dir>/<name>/SKILL.md` as `/name`.
fn skills(dir: &Path, source: CommandSource, out: &mut Vec<AgentCommand>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut entries: Vec<_> = entries.flatten().map(|e| e.path()).collect();
    entries.sort();
    for p in entries {
        let file = p.join("SKILL.md");
        if file.is_file() {
            out.push(AgentCommand {
                name: format!("/{}", p.file_name().unwrap_or_default().to_string_lossy()),
                description: description(&file),
                source,
                opens_screen: false,
            });
        }
    }
}

/// Everything the menu offers for `profile`, built ins first; a name found
/// twice keeps its first entry.
pub fn discover(profile: &Profile, workspace: &Path) -> Vec<AgentCommand> {
    let mut out: Vec<AgentCommand> = profile
        .builtins
        .iter()
        .map(|b| AgentCommand {
            name: b.name.into(),
            description: b.description.into(),
            source: CommandSource::Builtin,
            opens_screen: b.opens_screen,
        })
        .collect();
    // Codex prompts come with its profile (build step 6).
    if profile.kind == AgentKind::Claude {
        if let Some(home) = claude::config_dir() {
            command_files(&home.join("commands"), "", CommandSource::User, &mut out);
            skills(&home.join("skills"), CommandSource::User, &mut out);
        }
        let local = workspace.join(".claude");
        command_files(
            &local.join("commands"),
            "",
            CommandSource::Workspace,
            &mut out,
        );
        skills(&local.join("skills"), CommandSource::Workspace, &mut out);
    }
    let mut seen = HashSet::new();
    out.retain(|c| seen.insert(c.name.clone()));
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ai::agent::profiles::profile;

    #[test]
    fn workspace_commands_and_skills_are_found_by_name_and_description() {
        let ws = std::env::temp_dir().join(format!("ai-cmds-{}", uuid::Uuid::new_v4()));
        let cmds = ws.join(".claude").join("commands");
        std::fs::create_dir_all(cmds.join("db")).unwrap();
        std::fs::write(
            cmds.join("slow.md"),
            "---\ndescription: \"Find slow queries\"\n---\nSECRET BODY",
        )
        .unwrap();
        std::fs::write(cmds.join("db").join("size.md"), "no frontmatter").unwrap();
        std::fs::write(cmds.join("clear.md"), "---\ndescription: mine\n---\n").unwrap();
        let skill = ws.join(".claude").join("skills").join("tidy");
        std::fs::create_dir_all(&skill).unwrap();
        std::fs::write(
            skill.join("SKILL.md"),
            "---\nname: tidy\ndescription: Tidy SQL\n---\n",
        )
        .unwrap();

        let list = discover(profile(AgentKind::Claude), &ws);
        let find = |n: &str| list.iter().find(|c| c.name == n);
        let slow = find("/slow").unwrap();
        assert_eq!(slow.description, "Find slow queries");
        assert_eq!(slow.source, CommandSource::Workspace);
        assert_eq!(find("/db:size").unwrap().description, "");
        assert_eq!(find("/tidy").unwrap().description, "Tidy SQL");
        let clear = find("/clear").unwrap();
        assert_eq!(
            clear.source,
            CommandSource::Builtin,
            "a built in keeps its name"
        );
        assert!(find("/config").unwrap().opens_screen);
        assert!(!list.iter().any(|c| c.description.contains("SECRET")));
        assert!(discover(profile(AgentKind::Custom), &ws).is_empty());
        let _ = std::fs::remove_dir_all(&ws);
    }
}
