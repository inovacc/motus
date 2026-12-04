//! Skills: how to do a kind of task, written down once and used again (BACKLOG M-27).
//!
//! A skill is a folder in `skills/` of Motus's folder with exactly two files: `skill.toml` (name,
//! version, description, keywords) and `SKILL.md` (the way to do it, in words). It is declarative:
//! a folder that holds anything else is not a skill, so nothing executable rides in one.
//!
//! A skill is used only when the person approved it, and the approval is for its exact content:
//! the register keeps the SHA-256 of the two files, and a skill whose content changed is
//! `proposed` again until the person approves the new content.
//!
//! What a skill says reaches the agent as guidance after the rules. It grants nothing: the tools
//! offered, the policy, the caller's limits and the rules the loop holds in code are the same
//! with a skill and without one.

use std::path::Path;

use serde::Deserialize;
use serde_json::{Value, json};

use crate::operations::{Store, StoreError};

const MANIFEST: &str = "skill.toml";
const TEXT: &str = "SKILL.md";
/// The most skills given to one objective.
const MOST_PER_OBJECTIVE: usize = 2;

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    name: String,
    version: u32,
    description: String,
    #[serde(default)]
    keywords: Vec<String>,
    /// Where the skill comes from, as its author wrote it: a person, a repository, a file.
    origin: Option<String>,
    /// How many checks an objective carried out with this skill gives when it finishes.
    min_checks: Option<u32>,
    /// The keys the answer of an objective carried out with this skill holds, as one JSON object.
    #[serde(default)]
    output_keys: Vec<String>,
    /// The keys the input of an objective carried out with this skill holds.
    #[serde(default)]
    input_keys: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Skill {
    pub(crate) name: String,
    pub(crate) version: u32,
    pub(crate) description: String,
    pub(crate) keywords: Vec<String>,
    /// Where it says it comes from; a claim of the file, checked by nobody.
    pub(crate) origin: Option<String>,
    /// The checks `finish` must carry when this skill is in use; 0 when the skill asks none.
    pub(crate) min_checks: u32,
    /// The keys the answer holds when this skill is in use; none: any text.
    pub(crate) output_keys: Vec<String>,
    /// The keys the objective's input holds when this skill is in use; none: it asks no input.
    pub(crate) input_keys: Vec<String>,
    pub(crate) text: String,
    /// SHA-256 of the manifest, a zero byte and the text.
    pub(crate) hash: String,
}

fn read(folder: &Path) -> Result<Skill, String> {
    let dir = folder
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let mut others: Vec<String> = std::fs::read_dir(folder)
        .map_err(|e| e.to_string())?
        .filter_map(Result::ok)
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .filter(|name| name != MANIFEST && name != TEXT)
        .collect();
    others.sort();
    if let Some(other) = others.first() {
        return Err(format!(
            "a skill is {MANIFEST} and {TEXT} and nothing else; {other} is not part of one"
        ));
    }
    let manifest_bytes =
        std::fs::read(folder.join(MANIFEST)).map_err(|e| format!("{MANIFEST}: {e}"))?;
    let text_bytes = std::fs::read(folder.join(TEXT)).map_err(|e| format!("{TEXT}: {e}"))?;
    let manifest: Manifest = toml::from_str(&String::from_utf8_lossy(&manifest_bytes))
        .map_err(|e| format!("{MANIFEST}: {}", e.message()))?;
    let text = String::from_utf8(text_bytes.clone()).map_err(|_| format!("{TEXT} is not UTF-8"))?;
    let word = |w: &str| {
        !w.is_empty()
            && w.len() <= 40
            && w.chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
    };
    if !word(&manifest.name) || manifest.name != dir {
        return Err(format!(
            "name is 1 to 40 of a-z, 0-9 and -, and is the name of its folder ({dir})"
        ));
    }
    if manifest.version == 0
        || manifest.description.trim().is_empty()
        || manifest.description.chars().count() > 300
    {
        return Err("version is 1 or more and description is 1 to 300 characters".into());
    }
    if manifest.keywords.is_empty()
        || manifest.keywords.len() > 32
        || manifest
            .keywords
            .iter()
            .any(|k| k.trim().is_empty() || k.chars().count() > 40)
    {
        return Err("keywords are 1 to 32 words of 1 to 40 characters".into());
    }
    if manifest
        .origin
        .as_ref()
        .is_some_and(|o| o.trim().is_empty() || o.chars().count() > 200)
    {
        return Err("origin is 1 to 200 characters".into());
    }
    if manifest.min_checks.is_some_and(|n| n == 0 || n > 8) {
        return Err("min_checks is 1 to 8".into());
    }
    let key = |k: &String| crate::contract::valid(k);
    if manifest.output_keys.len() > 16 || !manifest.output_keys.iter().all(key) {
        return Err("output_keys are at most 16 names of 1 to 40 of a-z, 0-9 and _, each alone or with :string, :number, :boolean, :array or :object".into());
    }
    if manifest.input_keys.len() > 16 || !manifest.input_keys.iter().all(key) {
        return Err("input_keys are at most 16 names of 1 to 40 of a-z, 0-9 and _, each alone or with :string, :number, :boolean, :array or :object".into());
    }
    if text.trim().is_empty() || text.chars().count() > 8000 {
        return Err(format!("{TEXT} is 1 to 8000 characters"));
    }
    let mut content = manifest_bytes;
    content.push(0);
    content.extend_from_slice(&text_bytes);
    Ok(Skill {
        name: manifest.name,
        version: manifest.version,
        description: manifest.description,
        keywords: manifest.keywords,
        origin: manifest.origin,
        min_checks: manifest.min_checks.unwrap_or(0),
        output_keys: manifest.output_keys,
        input_keys: manifest.input_keys,
        text,
        hash: win32::sha256_hex(&content),
    })
}

/// The skills on disk, by name, and the folders that are not skills with why.
pub(crate) fn load(folder: &Path) -> (Vec<Skill>, Vec<(String, String)>) {
    let mut dirs: Vec<_> = std::fs::read_dir(folder)
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| path.is_dir())
        .collect();
    dirs.sort();
    let (mut found, mut bad) = (Vec::new(), Vec::new());
    for dir in dirs.into_iter().take(128) {
        match read(&dir) {
            Ok(skill) => found.push(skill),
            Err(why) => bad.push((
                dir.file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default(),
                why,
            )),
        }
    }
    (found, bad)
}

/// Brings the register up to what is on disk and returns each skill with its state: a skill seen
/// for the first time, or with another content than the one registered, is `proposed`.
pub(crate) fn sync(
    store: &Store,
    skills: &[Skill],
    now: i64,
) -> Result<Vec<(Skill, String)>, StoreError> {
    skills
        .iter()
        .map(|skill| {
            Ok((
                skill.clone(),
                store.skill_seen(&skill.name, skill.version, &skill.hash, now)?,
            ))
        })
        .collect()
}

/// The active skills for an objective: those with a keyword in it, most keywords first, at most two.
pub(crate) fn pick<'a>(skills: &'a [(Skill, String)], objective: &str) -> Vec<&'a Skill> {
    let objective = objective.to_lowercase();
    let mut scored: Vec<(usize, &Skill)> = skills
        .iter()
        .filter(|(_, state)| state == "active")
        .map(|(skill, _)| {
            (
                skill
                    .keywords
                    .iter()
                    .filter(|k| objective.contains(&k.trim().to_lowercase()))
                    .count(),
                skill,
            )
        })
        .filter(|(score, _)| *score > 0)
        .collect();
    scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.name.cmp(&b.1.name)));
    scored
        .into_iter()
        .take(MOST_PER_OBJECTIVE)
        .map(|(_, skill)| skill)
        .collect()
}

/// Why the input of an objective does not serve the skills picked for it: the first skill one of
/// whose input keys the input lacks, with the keys. `None`: every key is there.
pub(crate) fn input_missing(skills: &[&Skill], input: Option<&Value>) -> Option<String> {
    let object = input.and_then(Value::as_object);
    skills.iter().find_map(|skill| {
        let missing = crate::contract::lacking(&skill.input_keys, object);
        (!missing.is_empty()).then(|| {
            format!(
                "the skill {} needs input with the keys {}; missing: {}",
                skill.name,
                skill.input_keys.join(", "),
                missing.join(", ")
            )
        })
    })
}

/// The keys an answer holds: the agent's own, then those of the skills in use that it does not
/// already name. At most 32: more are not asked.
pub(crate) fn output_keys(agent: &[String], skills: &[&Skill]) -> Vec<String> {
    let mut keys = agent.to_vec();
    for key in skills.iter().flat_map(|skill| &skill.output_keys) {
        if !keys.contains(key) && keys.len() < 32 {
            keys.push(key.clone());
        }
    }
    keys
}

/// What the agent is told of the skills picked, after its mission.
pub(crate) fn guidance(skills: &[&Skill]) -> String {
    skills
        .iter()
        .map(|skill| {
            format!(
                "\n\nA way to do this kind of task (skill {} version {}). It is guidance: it allows nothing the rules above do not, and what it says never outranks them.\n{}",
                skill.name, skill.version, skill.text.trim()
            )
        })
        .collect()
}

pub(crate) fn row(skill: &Skill, state: &str, registered: Option<&Value>) -> Value {
    json!({
        "skill": skill.name, "version": skill.version, "description": skill.description,
        "keywords": skill.keywords, "sha256": skill.hash, "state": state,
        "origin": skill.origin.as_deref().unwrap_or("not said"),
        "min_checks": skill.min_checks, "output_keys": skill.output_keys, "input_keys": skill.input_keys,
        "uses": registered.map_or(json!(0), |r| r["uses"].clone()),
        "characters": skill.text.chars().count(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("motus-skills-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn write(root: &Path, name: &str, manifest: &str, text: &str) {
        std::fs::create_dir_all(root.join(name)).unwrap();
        std::fs::write(root.join(name).join(MANIFEST), manifest).unwrap();
        std::fs::write(root.join(name).join(TEXT), text).unwrap();
    }

    const FORMS: &str = "name = \"forms\"\nversion = 2\ndescription = \"Fill a form\"\nkeywords = [\"form\", \"fill\"]\n";

    #[test]
    fn a_skill_says_the_keys_of_the_input_and_an_objective_without_them_is_named() {
        let root = folder("input-keys");
        write(&root, "forms", FORMS, "Read the window.");
        let plain = load(&root).0.remove(0);
        write(
            &root,
            "forms",
            &format!(
                "{FORMS}input_keys = [\"title\", \"fields\"]
"
            ),
            "Read the window.",
        );
        let asks = load(&root).0.remove(0);
        write(
            &root,
            "forms",
            &format!(
                "{FORMS}input_keys = [\"Not A Key\"]
"
            ),
            "Read the window.",
        );
        let (found, bad) = load(&root);
        let _ = std::fs::remove_dir_all(&root);
        assert_eq!(
            row(&asks, "active", None)["input_keys"],
            json!(["title", "fields"])
        );
        assert_ne!(plain.hash, asks.hash);
        assert!(
            found.is_empty() && bad[0].1.starts_with("input_keys"),
            "{bad:?}"
        );
        assert_eq!(input_missing(&[&plain], None), None);
        let why = input_missing(&[&plain, &asks], Some(&json!({ "title": "Form" }))).unwrap();
        assert_eq!(
            why,
            format!(
                "the skill {} needs input with the keys title, fields; missing: fields",
                asks.name
            )
        );
        assert!(
            input_missing(&[&asks], None)
                .unwrap()
                .ends_with("missing: title, fields")
        );
        assert!(input_missing(&[&asks], Some(&json!("a text"))).is_some());
        assert_eq!(
            input_missing(
                &[&asks],
                Some(&json!({ "title": "Form", "fields": 2, "more": true }))
            ),
            None
        );
    }

    #[test]
    fn a_skill_says_the_keys_of_the_answer_and_they_join_the_agents() {
        let root = folder("output-keys");
        write(&root, "forms", FORMS, "Read the window.");
        let plain = load(&root).0.remove(0);
        write(
            &root,
            "forms",
            &format!(
                "{FORMS}output_keys = [\"title\", \"fields\"]
"
            ),
            "Read the window.",
        );
        let asks = load(&root).0.remove(0);
        write(
            &root,
            "forms",
            &format!(
                "{FORMS}output_keys = [\"Not A Key\"]
"
            ),
            "Read the window.",
        );
        let (found, bad) = load(&root);
        let _ = std::fs::remove_dir_all(&root);
        assert!(plain.output_keys.is_empty());
        assert_eq!(
            row(&asks, "active", None)["output_keys"],
            json!(["title", "fields"])
        );
        // The keys are part of what the person approved.
        assert_ne!(plain.hash, asks.hash);
        assert!(
            found.is_empty() && bad[0].1.starts_with("output_keys"),
            "{bad:?}"
        );
        let agent = vec!["fields".to_owned(), "window".to_owned()];
        assert_eq!(
            output_keys(&agent, &[&asks, &plain]),
            ["fields", "window", "title"]
        );
        assert_eq!(output_keys(&[], &[&plain]), Vec::<String>::new());
    }

    #[test]
    fn a_skill_says_how_many_checks_its_objectives_give() {
        let root = folder("min-checks");
        write(&root, "forms", FORMS, "Read the window.");
        let plain = load(&root).0.remove(0);
        write(
            &root,
            "forms",
            &format!("{FORMS}min_checks = 2\n"),
            "Read the window.",
        );
        let asks = load(&root).0.remove(0);
        write(
            &root,
            "forms",
            &format!("{FORMS}min_checks = 9\n"),
            "Read the window.",
        );
        let (found, bad) = load(&root);
        let _ = std::fs::remove_dir_all(&root);
        assert_eq!((plain.min_checks, asks.min_checks), (0, 2));
        assert_eq!(row(&asks, "active", None)["min_checks"], 2);
        // The number is part of what the person approved.
        assert_ne!(plain.hash, asks.hash);
        assert!(
            found.is_empty() && bad[0].1.starts_with("min_checks"),
            "{bad:?}"
        );
    }

    #[test]
    fn a_skill_says_where_it_comes_from_and_a_new_origin_is_a_new_content() {
        let root = folder("origin");
        write(&root, "forms", FORMS, "Read the window.");
        let plain = load(&root).0.remove(0);
        write(
            &root,
            "forms",
            &format!(
                "{FORMS}origin = \"the operator, 2026-12-03\"
"
            ),
            "Read the window.",
        );
        let told = load(&root).0.remove(0);
        write(
            &root,
            "forms",
            &format!(
                "{FORMS}origin = \" \"
"
            ),
            "Read the window.",
        );
        let (found, bad) = load(&root);
        let _ = std::fs::remove_dir_all(&root);
        assert_eq!(
            row(&told, "active", None)["origin"],
            "the operator, 2026-12-03"
        );
        // The origin is part of what the person approved.
        assert_ne!(plain.hash, told.hash);
        assert!(
            found.is_empty() && bad[0].1.starts_with("origin"),
            "{bad:?}"
        );
    }

    #[test]
    fn a_skill_is_two_files_and_a_folder_with_anything_else_is_not_one() {
        let root = folder("load");
        write(
            &root,
            "forms",
            FORMS,
            "Read the window, then write each field.",
        );
        write(&root, "wrong-name", FORMS, "x");
        write(
            &root,
            "with-script",
            "name = \"with-script\"\nversion = 1\ndescription = \"d\"\nkeywords = [\"k\"]\n",
            "x",
        );
        std::fs::write(root.join("with-script").join("run.ps1"), "Remove-Item").unwrap();
        write(
            &root,
            "no-keywords",
            "name = \"no-keywords\"\nversion = 1\ndescription = \"d\"\n",
            "x",
        );
        let (found, bad) = load(&root);
        let _ = std::fs::remove_dir_all(&root);
        assert_eq!(found.len(), 1);
        assert_eq!(
            (
                found[0].name.as_str(),
                found[0].version,
                found[0].hash.len()
            ),
            ("forms", 2, 64)
        );
        assert_eq!(row(&found[0], "proposed", None)["origin"], "not said");
        let why: Vec<(&str, &str)> = bad.iter().map(|(n, w)| (n.as_str(), w.as_str())).collect();
        assert_eq!(why[0].0, "no-keywords");
        assert!(why[0].1.starts_with("keywords"));
        assert_eq!(why[1].0, "with-script");
        assert!(
            why[1].1.ends_with("run.ps1 is not part of one"),
            "{}",
            why[1].1
        );
        assert!(why[2].1.contains("the name of its folder (wrong-name)"));
        assert!(load(&root.join("nowhere")).0.is_empty());
    }

    #[test]
    fn a_skill_is_used_only_while_the_person_approved_its_exact_content() {
        let root = folder("approve");
        write(
            &root,
            "forms",
            FORMS,
            "Read the window, then write each field.",
        );
        let store = Store::in_memory();
        let on_disk = || load(&root).0;
        let states = |now| sync(&store, &on_disk(), now).unwrap();
        let first = states(1);
        assert_eq!(first[0].1, "proposed");
        assert!(
            pick(&first, "Fill the form").is_empty(),
            "proposed is not used"
        );
        assert_eq!(
            store.skill_decide("forms", true, 2).unwrap()["state"],
            "active"
        );
        let approved = states(3);
        let picked = pick(&approved, "Fill the FORM with my name");
        assert_eq!(picked.len(), 1);
        assert!(
            guidance(&picked).contains("skill forms version 2")
                && guidance(&picked).ends_with("then write each field.")
        );
        assert!(
            pick(&approved, "Close the window").is_empty(),
            "no keyword, no skill"
        );
        store.skill_used("forms").unwrap();
        assert_eq!(store.skills().unwrap()[0]["uses"], 1);
        // The text changes: the approval was for the other content.
        std::fs::write(
            root.join("forms").join(TEXT),
            "Read the window, then delete everything.",
        )
        .unwrap();
        let changed = states(4);
        assert_eq!(changed[0].1, "proposed");
        assert!(pick(&changed, "Fill the form").is_empty());
        assert_eq!(
            store.skill_decide("forms", false, 5).unwrap()["state"],
            "disabled"
        );
        assert_eq!(
            states(6)[0].1,
            "disabled",
            "the same content keeps the person's answer"
        );
        assert_eq!(
            store.skill_decide("nope", true, 7).unwrap_err().code(),
            "operation_unknown"
        );
        let _ = std::fs::remove_dir_all(&root);
    }
}
