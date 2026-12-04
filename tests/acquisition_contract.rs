//! The shared contract `acquisition/1` (`inovacc-shared/specs`, folder `acquisition/`), vendored under
//! `contract/acquisition/` at the commit `contract/acquisition/SOURCE` names.
//!
//! Every case of the three schemas is checked with format checking on, the schemas registered by their `$id`
//! and no network: each `valid-*` must pass and each `invalid-*` must fail. A text record must carry the
//! SHA-256 of its text as the contract defines it. The vendored files must match `SHA256SUMS`, so an edit
//! here that did not come from the specification fails.

use std::path::{Path, PathBuf};

use jsonschema::{Draft, Registry, Validator};
use serde_json::Value;

const SCHEMAS: [(&str, &str); 3] = [
    ("request", "request.v1.schema.json"),
    ("evidence-record", "evidence-record.v1.schema.json"),
    ("response", "response.v1.schema.json"),
];

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("contract")
        .join("acquisition")
}

fn read_json(path: &Path) -> Value {
    let text = std::fs::read_to_string(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    serde_json::from_str(&text).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

fn schema(file: &str) -> Value {
    read_json(&root().join("schema").join(file))
}

fn validator(file: &str) -> Validator {
    let mut builder = Registry::new();
    for (_, other) in SCHEMAS {
        let other = schema(other);
        let id = other["$id"]
            .as_str()
            .expect("every schema has an $id")
            .to_owned();
        builder = builder
            .add(id, other)
            .expect("a schema registers under its $id");
    }
    let registry = builder
        .prepare()
        .expect("the schemas resolve among themselves");
    jsonschema::options()
        .with_draft(Draft::Draft202012)
        .should_validate_formats(true)
        .with_registry(&registry)
        .offline()
        .build(&schema(file))
        .unwrap_or_else(|e| panic!("{file} does not compile: {e}"))
}

/// The cases of one schema, `(file name, value)`, in name order.
fn cases(dir: &str) -> Vec<(String, Value)> {
    let dir = root().join("cases").join(dir);
    let mut out: Vec<(String, Value)> = std::fs::read_dir(&dir)
        .unwrap_or_else(|e| panic!("{}: {e}", dir.display()))
        .map(|entry| entry.expect("a readable entry").path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "json"))
        .map(|path| {
            (
                path.file_name().unwrap().to_string_lossy().into_owned(),
                read_json(&path),
            )
        })
        .collect();
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}

#[test]
fn every_valid_case_passes_and_every_invalid_case_fails() {
    let mut wrong = Vec::new();
    for (dir, file) in SCHEMAS {
        let validator = validator(file);
        let cases = cases(dir);
        let valid = cases
            .iter()
            .filter(|(name, _)| name.starts_with("valid-"))
            .count();
        let invalid = cases
            .iter()
            .filter(|(name, _)| name.starts_with("invalid-"))
            .count();
        assert!(
            valid > 0 && invalid > 0,
            "{dir}: {valid} valid and {invalid} invalid cases"
        );
        assert_eq!(
            valid + invalid,
            cases.len(),
            "{dir}: a case named neither valid- nor invalid-"
        );
        for (name, case) in &cases {
            let passes = validator.is_valid(case);
            if passes != name.starts_with("valid-") {
                let why: Vec<String> = validator.iter_errors(case).map(|e| e.to_string()).collect();
                wrong.push(format!("{dir}/{name}: passes={passes} {why:?}"));
            }
        }
    }
    assert!(
        wrong.is_empty(),
        "cases that disagree with their names:\n{}",
        wrong.join("\n")
    );
}

/// Every text record among the valid cases, the ones inside a response's page included.
fn text_records() -> Vec<(String, Value)> {
    let mut out = Vec::new();
    for (name, case) in cases("evidence-record") {
        if name.starts_with("valid-") {
            out.push((name, case));
        }
    }
    for (name, case) in cases("response") {
        if name.starts_with("valid-") {
            for record in case["evidence_records"].as_array().into_iter().flatten() {
                out.push((name.clone(), record.clone()));
            }
        }
    }
    out.retain(|(_, record)| record["content"]["kind"] == "text");
    out
}

#[test]
fn a_text_record_carries_the_sha256_of_its_text_bytes() {
    let records = text_records();
    assert!(!records.is_empty(), "no text record among the valid cases");
    for (name, record) in records {
        let text = record["content"]["text"]
            .as_str()
            .expect("a text record has text");
        assert_eq!(
            record["content_sha256"].as_str(),
            Some(win32::sha256_hex(text.as_bytes()).as_str()),
            "{name}: content_sha256 is not the SHA-256 of the UTF-8 bytes of content.text"
        );
    }
}

#[test]
fn the_vendored_files_are_the_ones_the_source_commit_holds() {
    let sums = std::fs::read_to_string(root().join("SHA256SUMS"))
        .expect("contract/acquisition/SHA256SUMS");
    let mut listed = Vec::new();
    for line in sums.lines().filter(|line| !line.trim().is_empty()) {
        let (sum, file) = line.split_once("  ").expect("`<sha256>  <path>` per line");
        let bytes = std::fs::read(root().join(file)).unwrap_or_else(|e| panic!("{file}: {e}"));
        assert_eq!(
            win32::sha256_hex(&bytes),
            sum,
            "{file} differs from the source commit"
        );
        listed.push(file.to_owned());
    }
    for (dir, file) in SCHEMAS {
        assert!(
            listed.contains(&format!("schema/{file}")),
            "schema/{file} is not in SHA256SUMS"
        );
        for (name, _) in cases(dir) {
            assert!(
                listed.contains(&format!("cases/{dir}/{name}")),
                "cases/{dir}/{name} is not in SHA256SUMS"
            );
        }
    }
}
