//! Only the inference boundary is substituted. All file, config and route checks use disk.
use super::*;
use std::{
    fs,
    os::unix::fs::{symlink, PermissionsExt},
    process::Command,
};

fn isolated(name: &str, body: impl FnOnce(&Path)) {
    if std::env::var("ISOLATED_PAIR_TEST").as_deref() == Ok(name) {
        body(&home().unwrap());
        return;
    }
    let d = tempfile::tempdir().unwrap();
    let child = Command::new(std::env::current_exe().unwrap())
        .env_clear()
        .env("HOME", d.path())
        .env("TMPDIR", d.path())
        .env("ISOLATED_PAIR_TEST", name)
        .args(["--exact", &format!("library::tests::{name}"), "--nocapture"])
        .output()
        .unwrap();
    assert!(
        child.status.success() && String::from_utf8_lossy(&child.stdout).contains("1 passed"),
        "{child:?}"
    );
}

fn model(h: &Path, id: &str, engine: &str, variant: &str) -> Value {
    let dir = h.join(id);
    fs::create_dir_all(&dir).unwrap();
    let model = dir.join("local.onnx");
    fs::write(&model, b"synthetic-weights").unwrap();
    if engine == "piper" {
        let meta = json!({"num_speakers":1,"phoneme_type":"espeak","espeak":{"voice":variant},
            "phoneme_id_map":{"_":[0],"^":[1],"$":[2]},"audio":{"sample_rate":22050}});
        fs::write(model.with_extension("onnx.json"), meta.to_string()).unwrap();
        json!({"engine":engine,"model":model})
    } else {
        let bank = dir.join("voices.bin");
        let mut file = zip::ZipWriter::new(File::create(&bank).unwrap());
        let opts =
            zip::write::SimpleFileOptions::default().last_modified_time(zip::DateTime::default());
        file.start_file(format!("{variant}.npy"), opts).unwrap();
        use ndarray_npy::WriteNpyExt;
        ndarray::Array3::<f32>::zeros((510, 1, 256))
            .write_npy(&mut file)
            .unwrap();
        file.finish().unwrap();
        json!({"engine":engine,"model":model,"bank":bank})
    }
}
#[test]
fn preview_checks_the_reviewed_device_before_lookup_or_synthesis() {
    isolated(
        "preview_checks_the_reviewed_device_before_lookup_or_synthesis",
        |_| {
            for op in ["preview", "preview_voice", "preview_saved"] {
                let err =
                    run(json!({"op":op,"reviewed_output":"fixture-speaker","sample_text":""}))
                        .unwrap_err();
                assert!(err.contains("Output changed"), "{err}");
            }
        },
    );
}
#[test]
fn inherited_preview_resolves_the_displayed_pairs_and_default_volume() {
    isolated(
        "inherited_preview_resolves_the_displayed_pairs_and_default_volume",
        |h| {
            let preview = |cfg: Value, displayed: Value| {
                let reviewed = crate::speech_profiles::reviewed_assistant(
                    &displayed,
                    "English",
                    Some(70),
                    "off",
                );
                let req = json!({"assistant":"codex","reviewed_assistant":reviewed,"sample_text":"Reviewed sample."});
                let mut calls = 0;
                preview_saved(cfg, req, |current, text| {
                    calls += 1;
                    assert_eq!(current["tts"], displayed["tts"]);
                    assert_eq!(text, "Reviewed sample.");
                    Ok(())
                })
                .unwrap();
                assert_eq!(calls, 1);
            };
            for v in &VOICES {
                let root = jarvis_line_native::voices::managed_voices_root(h)
                    .unwrap()
                    .join(v.label)
                    .join("models");
                let model = root.join(v.assets[0].name);
                let displayed = if v.id == "piper" {
                    json!({"tts":"piper","piper_model_path":model,"piper_length_scale":1.25,"piper_managed":true})
                } else {
                    json!({"tts":"kokoro","model_path":model,"voices_path":root.join(v.assets[1].name),
                     "lang":"en-gb","voice":"bm_george:70,bm_lewis:30","speed":1.08})
                };
                preview(
                    json!({"tts":v.id,"volume":0.7,"integration_claude_volume_percent":85}),
                    displayed,
                );
            }
            preview(
                json!({"tts":"system"}),
                json!({"tts":"system","system_voice":null}),
            );
        },
    );
}

fn fake_inference(row: &Value, patch: &Value, _: &Value, sample: Option<&str>) -> R<()> {
    assert!(sample.is_none());
    assert_eq!(row["engine"], patch["tts"]);
    assert_eq!(fs::read(&pair(row)?[0]).unwrap(), b"synthetic-weights");
    choices(row).map(drop)
}
fn run(input: Value) -> R<Value> {
    request_with(input, fake_inference)
}
fn op(row: &Value, action: &str) -> Value {
    let mut req = row.clone();
    req["op"] = action.into();
    req
}
fn reviewed(row: &Value, action: &str) -> Value {
    let review = run(op(row, "review")).unwrap();
    let mut req = op(row, action);
    req["proof"] = review["proof"].clone();
    req
}
fn get(id: &Value) -> Value {
    run(json!({"op":"list"})).unwrap()["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["id"] == *id)
        .unwrap()
        .clone()
}
fn init() {
    crate::management::patch_config(&json!({"tts":"system","speech_enabled":false,"volume":0.34}))
        .unwrap();
}

use crate::voice_setup::assets::{Asset, Voice};
const WEIGHTS: Asset = Asset {
    name: "local.onnx",
    bytes: 3,
    hash: "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad",
    url: "",
};
const META: Asset = Asset {
    name: "local.onnx.json",
    bytes: 3,
    hash: "cb8379ac2098aa165029e3938a51da0bcecfc008fd6795f401178647f96c5b34",
    url: "",
};
const OLD: &[Voice] = &[
    Voice {
        id: "piper",
        label: "Piper",
        assets: &[WEIGHTS, META],
    },
    Voice {
        id: "kokoro",
        label: "Kokoro",
        assets: &[
            WEIGHTS,
            Asset {
                name: "voices.bin",
                ..META
            },
        ],
    },
];
fn old_files(home: &Path, v: &Voice, meta: &[u8]) -> Vec<PathBuf> {
    let dir = home
        .join(".jarvis-line/tts")
        .join(format!("{}-models", v.id));
    fs::create_dir_all(&dir).unwrap();
    let paths = v.files(&dir);
    fs::write(&paths[0], b"abc").unwrap();
    fs::write(&paths[1], meta).unwrap();
    paths
}
fn migration(op: &str, notice: Value) -> R<Value> {
    previous::run(&json!({"op":op, "notice":notice}), &load_config()?, OLD)
}
fn migrate() -> Value {
    migration("migrate_previous", Value::Null).unwrap()
}

#[test]
fn migration_commits_verified_pairs_once_and_respects_later_removal() {
    isolated(
        "migration_commits_verified_pairs_once_and_respects_later_removal",
        |h| {
            use std::os::unix::fs::MetadataExt;
            init();
            let cfg = raw_config().unwrap();
            let inputs = old_files(h, &OLD[0], b"def");
            let output = OLD[0].path().unwrap();
            let root = output.parent().unwrap();
            let target = output.join("models/local.onnx");
            let preview = migration("list", Value::Null).unwrap();
            assert_eq!(preview["previous"][0]["status"], "pending");
            assert!(!root.exists());
            let first = migrate();
            assert_eq!(first["migration_version"], 1);
            assert_eq!(first["previous"][0]["status"], "copied");
            assert!(first["migration_notice"].is_string());
            let id = target.metadata().unwrap().ino();
            assert_ne!(id, inputs[0].metadata().unwrap().ino());
            assert_eq!(target.metadata().unwrap().mode() & 0o777, 0o600);
            assert_eq!(root.metadata().unwrap().mode() & 0o777, 0o700);
            assert_eq!(fs::read(&target).unwrap(), b"abc");
            assert_eq!(
                fs::read(target.with_extension("onnx.json")).unwrap(),
                b"def"
            );
            assert_eq!(migrate(), first);
            assert_eq!(target.metadata().unwrap().ino(), id);
            assert!(migration("ack_previous", json!("stale")).is_err());
            let ack = migration("ack_previous", first["migration_notice"].clone()).unwrap();
            assert!(ack["migration_notice"].is_null());
            assert_eq!(migrate(), ack);
            fs::remove_dir_all(&output).unwrap();
            let next = migrate();
            assert_eq!(next["previous"][0]["status"], "removed");
            assert!(!output.exists());
            assert_eq!(fs::read(&inputs[0]).unwrap(), b"abc");
            assert_eq!(fs::read(&inputs[1]).unwrap(), b"def");
            assert_eq!(cfg, raw_config().unwrap());
        },
    );
}

#[test]
fn migration_never_repairs_mixed_pairs_links_or_unrecognized_previews() {
    isolated(
        "migration_never_repairs_mixed_pairs_links_or_unrecognized_previews",
        |h| {
            init();
            let p = old_files(h, &OLD[0], b"xyz");
            let k = old_files(h, &OLD[1], b"xyz");
            let at = |view: &Value, dir: &str| {
                view["previous"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .find(|row| row["directory"] == dir)
                    .unwrap()["status"]
                    .clone()
            };
            let check = migrate();
            assert_eq!(at(&check, "piper-models"), "mismatch");
            assert_eq!(at(&check, "kokoro-models"), "bank_mismatch");
            let mut old = load_config().unwrap();
            old["model_path"] = json!(k[0]);
            old["voices_path"] = json!(k[1]);
            let inspected = previous::run(&json!({"op":"list"}), &old, OLD).unwrap();
            assert_eq!(at(&inspected, "kokoro-models"), "bank_mismatch");
            assert_eq!(inspected["previous"][1]["referenced"], true);
            fs::remove_file(&k[1]).unwrap();
            assert_eq!(at(&migrate(), "kokoro-models"), "incomplete");
            let external = h.join("external.bin");
            fs::write(&external, b"def").unwrap();
            symlink(&external, &k[1]).unwrap();
            assert_eq!(at(&migrate(), "kokoro-models"), "incomplete");
            fs::write(&p[1], b"def").unwrap();
            let preview = h.join(".jarvis-line/tts/piper-vishal");
            fs::create_dir(&preview).unwrap();
            for file in &p {
                fs::copy(file, preview.join(file.file_name().unwrap())).unwrap();
            }
            let row = descriptor("piper", &[p[0].clone(), p[1].clone()]);
            let id = key(&pair(&row).unwrap());
            let mut cfg = load_config().unwrap();
            cfg["voice_library"] = json!({id:row});
            let view = previous::run(&json!({"op":"migrate_previous"}), &cfg, OLD).unwrap();
            assert_eq!(at(&view, "piper-models"), "linked");
            assert_eq!(at(&view, "piper-vishal"), "verified");
            assert!(OLD.iter().all(|v| !v.path().unwrap().exists()));
            assert_eq!(fs::read(&external).unwrap(), b"def");
        },
    );
}

#[test]
fn migration_recognizes_a_verified_replacement_without_adopting_the_old_bank() {
    isolated(
        "migration_recognizes_a_verified_replacement_without_adopting_the_old_bank",
        |h| {
            use crate::voice_setup::{assets, disk};
            init();
            let cfg = raw_config().unwrap();
            let v = &OLD[1];
            let old = old_files(h, v, b"older");
            fs::write(&old[0], b"bad").unwrap();
            assert_eq!(migrate()["previous"][0]["status"], "mismatch");
            fs::write(&old[0], b"abc").unwrap();
            let before = migrate();
            assert_eq!(before["previous"][0]["status"], "bank_mismatch");
            let bank = h.join("official.bin");
            fs::write(&bank, b"def").unwrap();
            let voices = assets::voices(&disk::support(true).unwrap(), true).unwrap();
            let lock = disk::exclusive(&voices).unwrap();
            assets::copy_previous(&voices, v, &[old[0].clone(), bank], || Ok(())).unwrap();
            drop(lock);
            let view = migration("list", Value::Null).unwrap();
            assert_eq!(view["previous"][0]["status"], "replacement");
            assert!(view["previous"][0]["pair"].is_null());
            assert_ne!(before["migration_notice"], view["migration_notice"]);
            assert_eq!(view, migrate());
            let dest = v.files(&v.path().unwrap().join("models"));
            for (i, valid) in [b"abc", b"def"].iter().enumerate() {
                fs::write(&dest[i], b"bad").unwrap();
                assert_eq!(migrate()["previous"][0]["status"], "bank_mismatch");
                fs::write(&dest[i], valid).unwrap();
            }
            fs::remove_file(&dest[1]).unwrap();
            symlink(&old[1], &dest[1]).unwrap();
            assert_eq!(migrate()["previous"][0]["status"], "bank_mismatch");
            assert_eq!(fs::read(&old[1]).unwrap(), b"older");
            assert_eq!(cfg, raw_config().unwrap());
        },
    );
}

#[test]
fn migration_resumes_after_cutover_and_never_replaces_an_occupied_slot() {
    isolated(
        "migration_resumes_after_cutover_and_never_replaces_an_occupied_slot",
        |h| {
            use crate::voice_setup::{assets, disk};
            use std::os::unix::fs::MetadataExt;
            init();
            let v = &OLD[0];
            let src: [PathBuf; 2] = old_files(h, v, b"def").try_into().unwrap();
            let support = disk::support(true).unwrap();
            let root = assets::voices(&support, true).unwrap();
            let slot = v.path().unwrap();
            let receipt = slot.parent().unwrap().join(".previous-voices-v1.json");
            let lock = disk::exclusive(&root).unwrap();
            assert!(migration("migrate_previous", Value::Null).is_err());
            assert!(!slot.exists() && !receipt.exists());
            let abort = || Err(disk::bad("interrupted after both files"));
            assert!(assets::copy_previous(&root, v, &src, abort).is_err());
            assert_eq!(disk::names(&root).unwrap().len(), 1);
            let huge = Voice {
                assets: &[
                    Asset {
                        bytes: 1 << 62,
                        ..WEIGHTS
                    },
                    META,
                ],
                id: "piper",
                label: "Piper",
            };
            let space = assets::copy_previous(&root, &huge, &src, || Ok(())).unwrap_err();
            assert!(space.to_string().contains("Not enough free space"));
            assert!(!slot.exists());
            assets::copy_previous(&root, v, &src, || Ok(())).unwrap();
            drop(lock);
            let out = slot.join("models/local.onnx.json");
            let id = out.metadata().unwrap().ino();
            assert!(!receipt.exists());
            let view = migrate();
            assert_eq!(view["previous"][0]["status"], "present");
            assert_eq!(out.metadata().unwrap().ino(), id);
            assert!(receipt.exists());
            assert_eq!(migrate(), view);
            fs::write(&out, b"xyz").unwrap();
            assert_eq!(migrate()["previous"][0]["status"], "conflict");
            assert_eq!(fs::read(&out).unwrap(), b"xyz");
            fs::remove_file(&out).unwrap();
            assert_eq!(migrate()["previous"][0]["status"], "conflict");
            assert!(!out.exists());
            fs::remove_dir_all(&slot).unwrap();
            symlink(src[0].parent().unwrap(), &slot).unwrap();
            assert_eq!(migrate()["previous"][0]["status"], "conflict");
            assert!(slot.is_symlink());
            assert_eq!(fs::read(&src[1]).unwrap(), b"def");
            fs::remove_file(&receipt).unwrap();
            symlink(&src[0], &receipt).unwrap();
            assert!(migration("migrate_previous", Value::Null).is_err());
            assert!(receipt.is_symlink());
            assert_eq!(fs::read(&src[0]).unwrap(), b"abc");
        },
    );
}

#[test]
fn migration_reuses_verified_private_copies_without_coalescing_other_sidecars() {
    isolated(
        "migration_reuses_verified_private_copies_without_coalescing_other_sidecars",
        |h| {
            init();
            let v = Voice {
                id: "piper",
                label: "Piper",
                assets: &[
                    Asset {
                        name: "local.onnx",
                        bytes: 17,
                        hash: "fd52ec918228da2902f69b311d2f59f865befce889f786ea1e9481091fbcb1c7",
                        url: "",
                    },
                    Asset {
                        name: "local.onnx.json",
                        bytes: 142,
                        hash: "2bb1e8907b70ef806e322589255e613f4c5d47c68d5a18d06926962554db98c1",
                        url: "",
                    },
                ],
            };
            let old = model(h, ".jarvis-line/tts/piper-models", "piper", "en-us");
            let dissimilar = model(h, "personal", "piper", "tr");
            let other = run(reviewed(&dissimilar, "copy")).unwrap();
            let inspect = |op: &str| {
                previous::run(
                    &json!({"op":op}),
                    &load_config().unwrap(),
                    std::slice::from_ref(&v),
                )
                .unwrap()
            };
            let earlier = inspect("list");
            assert_eq!(earlier["previous"][0]["status"], "pending");
            assert_ne!(
                earlier["previous"][0]["pair_id"],
                get(&other["id"])["pair_id"]
            );
            let custom = run(reviewed(&old, "copy")).unwrap();
            let cfg = raw_config().unwrap();
            let first = inspect("migrate_previous");
            assert_eq!(first["previous"][0]["status"], "custom");
            assert_eq!(
                first["previous"][0]["pair_id"],
                get(&custom["id"])["pair_id"]
            );
            assert!(!v.path().unwrap().exists());
            assert_eq!(inspect("migrate_previous"), first);
            assert_eq!(cfg, raw_config().unwrap());
            assert_eq!(get(&other["id"])["ready"], true);
        },
    );
}

#[test]
fn migration_is_offline_and_does_not_take_over_unknown_folders_or_receipts() {
    isolated(
        "migration_is_offline_and_does_not_take_over_unknown_folders_or_receipts",
        |h| {
            use crate::voice_setup::{assets, disk};
            init();
            let v = &OLD[0];
            let src = old_files(h, v, b"def");
            let slot = v.path().unwrap();
            let root = slot.parent().unwrap();
            // On Linux, creating a config does not create the XDG data directory.
            let support = disk::support(true).unwrap();
            fs::create_dir(root).unwrap();
            assert!(migration("migrate_previous", Value::Null).is_err());
            assert_eq!(fs::read_dir(root).unwrap().count(), 0);
            old_files(h, assets::voice("piper").unwrap(), b"def");
            let list = run(json!({"op":"list","include_previous":true})).unwrap();
            assert!(list["items"].is_array());
            assert_eq!(list["migration_problem"], true);
            fs::remove_dir(root).unwrap();
            assets::voices(&support, true).unwrap();
            let receipt = root.join(".previous-voices-v1.json");
            fs::write(&receipt, b"{\"version\":2}").unwrap();
            assert!(migration("migrate_previous", Value::Null).is_err());
            assert_eq!(fs::read(&receipt).unwrap(), b"{\"version\":2}");
            assert!(!slot.exists());
            assert_eq!(fs::read(&src[1]).unwrap(), b"def");
        },
    );
}

#[test]
fn previous_pairs_are_only_review_candidates_and_require_the_same_proof() {
    isolated(
        "previous_pairs_are_only_review_candidates_and_require_the_same_proof",
        |h| {
            init();
            let root = h.join(".jarvis-line/tts");
            let dir = root.join("piper-vishal");
            fs::create_dir_all(&dir).unwrap();
            let voice = crate::voice_setup::assets::voice("piper").unwrap();
            let inputs = voice.files(&dir);
            let row = model(h, "data", "piper", "en-us");
            for (from, to) in pair(&row).unwrap().iter().zip(&inputs) {
                fs::copy(from, to).unwrap();
            }
            let before = raw_config().unwrap();
            let list = run(json!({"op":"list"})).unwrap();
            assert!(list.get("previous").is_none());
            let discover = || run(json!({"op":"list","include_previous":true})).unwrap();
            let found = discover();
            assert_eq!(found["previous"][0]["status"], "mismatch");
            assert!(found["previous"][0].get("model").is_none());
            assert!(found["items"]
                .as_array()
                .unwrap()
                .iter()
                .all(|r| r["installed"] != true));
            assert_eq!(before, raw_config().unwrap());
            let mut req = op(&row, "review");
            req["previous_proof"] = "stale".into();
            assert!(run(req).is_err());
            let linked = run(reviewed(&row, "import")).unwrap();
            let chosen = get(&linked["id"]);
            let mut req = op(&row, "review");
            req["previous_proof"] = content::inspect(&chosen)
                .unwrap()
                .proof(&chosen)
                .unwrap()
                .into();
            assert!(run(req).is_ok());
            let cfg = raw_config().unwrap();
            fs::remove_file(&inputs[1]).unwrap();
            assert_eq!(discover()["previous"][0]["status"], "incomplete");
            symlink(&pair(&row).unwrap()[1], &inputs[1]).unwrap();
            assert_eq!(discover()["previous"][0]["status"], "incomplete");
            assert_eq!(cfg, raw_config().unwrap());
        },
    );
}

#[test]
fn preview_keeps_the_reviewed_text_and_never_writes_it() {
    isolated("preview_keeps_the_reviewed_text_and_never_writes_it", |h| {
        init();
        let row = model(h, "sample", "piper", "tr");
        let id = run(reviewed(&row, "import")).unwrap()["id"].clone();
        let before = raw_config().unwrap();
        let mut request = json!({"op":"preview","id":id,"sample_text":"Günaydın, dünya!"});
        request_with(request.clone(), |_, patch, _, sample| {
            assert_eq!(patch["tts"], "piper");
            assert_eq!(sample, Some("Günaydın, dünya!"));
            Ok(())
        })
        .unwrap();
        for text in [
            json!("   "),
            json!("\n"),
            json!("a\0b"),
            json!("字".repeat(161)),
            json!(false),
            Value::Null,
        ] {
            request["sample_text"] = text;
            assert!(request_with(request.clone(), |_, _, _, _| panic!(
                "invalid sample played"
            ))
            .is_err());
        }
        assert_eq!(before, raw_config().unwrap());
    });
}

#[test]
fn external_links_reject_equivalent_pair_paths_without_merging_copies() {
    isolated(
        "external_links_reject_equivalent_pair_paths_without_merging_copies",
        |h| {
            init();
            for (engine, variant) in [("piper", "tr"), ("kokoro", "af_heart")] {
                let a = model(h, engine, engine, variant);
                let mut alias = a.clone();
                if engine == "piper" {
                    alias["model"] = json!(h.join("piper/./local.onnx"));
                } else {
                    alias["bank"] = json!(h.join("kokoro//voices.bin"));
                }
                let link = run(reviewed(&a, "import")).unwrap();
                let copy = run(reviewed(&alias, "copy")).unwrap();
                assert_ne!(link["id"], copy["id"]);
                let other = model(h, &format!("{engine}-other"), engine, variant);
                let second = run(reviewed(&other, "import")).unwrap();
                let before = raw_config().unwrap();
                let mut relink = reviewed(&alias, "relink");
                relink["id"] = second["id"].clone();
                for request in [reviewed(&alias, "import"), relink] {
                    assert_eq!(run(request).unwrap_err(), "This model is already linked.");
                    assert_eq!(raw_config().unwrap(), before);
                }
            }
        },
    )
}

#[test]
fn ordered_pair_content_and_storage_origin_are_independent() {
    isolated(
        "ordered_pair_content_and_storage_origin_are_independent",
        |h| {
            init();
            for (engine, first, second) in [
                ("piper", "tr", "en-us"),
                ("kokoro", "af_heart", "bm_george"),
            ] {
                let a = model(h, &format!("{engine}-a"), engine, first);
                let b = model(h, &format!("{engine}-b"), engine, second);
                let again = model(h, &format!("{engine}-again"), engine, first);
                let original = pair(&a).unwrap().map(|p| fs::read(p).unwrap());
                let linked = run(reviewed(&a, "import")).unwrap();
                let copy = run(reviewed(&a, "copy")).unwrap();
                let other = run(reviewed(&b, "copy")).unwrap();
                let duplicate = run(reviewed(&again, "copy")).unwrap();
                assert_eq!(copy["id"], duplicate["id"]);
                assert_ne!(copy["id"], other["id"]);
                assert_ne!(linked["id"], copy["id"]);
                let local = get(&copy["id"]);
                assert_eq!(local["origin"], "copy");
                assert_eq!(get(&linked["id"])["pair_id"], local["pair_id"]);
                assert_ne!(get(&other["id"])["pair_id"], local["pair_id"]);
                assert_eq!(
                    pair(&local).unwrap().map(|p| fs::read(p).unwrap()),
                    original
                );
                assert_eq!(load_config().unwrap()["tts"], "system");
                for p in pair(&local).unwrap() {
                    assert_eq!(p.metadata().unwrap().permissions().mode() & 0o777, 0o600);
                    assert_eq!(
                        p.parent().unwrap().metadata().unwrap().permissions().mode() & 0o777,
                        0o700
                    );
                }
                assert!(run(json!({"op":"forget","id":copy["id"]})).is_err());
                assert!(run(json!({"op":"delete_copy","id":copy["id"]})).is_err());
                run(json!({"op":"delete_copy","id":copy["id"],"pair_id":local["pair_id"]}))
                    .unwrap();
                assert!(!pair(&local).unwrap()[0].exists());
                assert_eq!(get(&other["id"])["ready"], true);
                assert_eq!(get(&linked["id"])["ready"], true);
                run(json!({"op":"forget","id":linked["id"]})).unwrap();
                assert_eq!(pair(&a).unwrap().map(|p| fs::read(p).unwrap()), original);
            }
        },
    )
}
#[test]
fn unavailable_link_stays_silent_and_relink_preserves_both_assistants() {
    isolated(
        "unavailable_link_stays_silent_and_relink_preserves_both_assistants",
        |h| {
            init();
            let a = model(h, "from", "piper", "tr");
            let src = run(reviewed(&a, "import")).unwrap();
            let copy = run(reviewed(&a, "copy")).unwrap();
            let local = get(&copy["id"]);
            let linked = get(&src["id"]);
            let voice = |row: &Value| json!({"tts":"piper","piper_model_path":row["model"],"piper_length_scale":1.25,"piper_managed":false});
            let prefs = json!({"line_language":"Turkish","fallback_tts":"system","speech_profiles":[
            {"agent":"codex","language":"Turkish","voice":voice(&linked)},
            {"agent":"claude","language":"Turkish","voice":voice(&local)}]});
            crate::management::patch_config(&prefs).unwrap();
            let route = |idx: usize| {
                let mut cfg = load_config().unwrap();
                let key = if idx == 0 { "codex:one" } else { "claude:two" };
                jarvis_line_native::integrations::rules::apply_output(
                    &mut cfg,
                    &json!({"session_key":key}),
                );
                assert_eq!(
                    cfg["piper_model_path"],
                    cfg["speech_profiles"][idx]["voice"]["piper_model_path"]
                );
                playback_check(&cfg, "piper")
            };
            assert!(route(0).is_ok() && route(1).is_ok());
            fs::rename(h.join("from"), h.join("moved")).unwrap();
            assert!(route(0).is_err() && route(1).is_ok());
            assert_eq!(get(&src["id"])["status"], "unavailable");
            assert_eq!(get(&copy["id"])["ready"], true);
            assert!(run(json!({"op":"forget","id":src["id"]})).is_err());
            assert!(
                run(json!({"op":"delete_copy","id":copy["id"],"pair_id":local["pair_id"]}))
                    .is_err()
            );
            let mut bad = reviewed(&model(h, "wrong", "piper", "en"), "relink");
            bad["id"] = src["id"].clone();
            assert!(run(bad).is_err());
            let mut update = reviewed(
                &json!({"engine":"piper","model":h.join("moved/local.onnx")}),
                "relink",
            );
            update["id"] = src["id"].clone();
            run(update).unwrap();
            assert!(route(0).is_ok() && route(1).is_ok());
            let new = load_config().unwrap();
            assert_eq!(
                new["speech_profiles"][0]["voice"]["piper_model_path"],
                json!(h.join("moved/local.onnx"))
            );
            assert_eq!(new["speech_profiles"][1], prefs["speech_profiles"][1]);
            assert_eq!(new["speech_enabled"], false);
            assert_eq!(new["tts"], "system");
            assert_eq!(new["volume"], 0.34);
        },
    )
}

#[test]
fn same_kokoro_weights_do_not_merge_two_links_or_the_managed_copy() {
    isolated(
        "same_kokoro_weights_do_not_merge_two_links_or_the_managed_copy",
        |h| {
            init();
            let a = model(h, "model-a", "kokoro", "af_heart");
            let mut b = model(h, "bank-b", "kokoro", "bm_george");
            b["model"] = a["model"].clone();
            let left = run(reviewed(&a, "import")).unwrap();
            let right = run(reviewed(&b, "import")).unwrap();
            let copy = run(reviewed(&a, "copy")).unwrap();
            let custom = get(&copy["id"]);
            let origin = get(&left["id"]);
            let other = get(&right["id"]);
            assert_ne!(origin["pair_id"], other["pair_id"]);
            let profile = |row: &Value, agent: &str| {
                json!({"agent":agent,"language":"English","style":"Warm",
            "voice":{"tts":"kokoro","model_path":row["model"],"voices_path":row["bank"],
                     "lang":"en-us","voice":"af_heart","speed":1.0}})
            };
            let prefs = json!({"line_language":"English","speech_profiles":[profile(&origin,"codex"),profile(&custom,"claude")]});
            crate::management::patch_config(&prefs).unwrap();
            assert_eq!(get(&left["id"])["assigned"], true);
            assert_eq!(get(&right["id"])["assigned"], false);
            run(json!({"op":"forget","id":right["id"]})).unwrap();
            assert!(pair(&b).unwrap().iter().all(|p| p.exists()));
            let config = load_config().unwrap();
            assert_eq!(config["speech_profiles"], prefs["speech_profiles"]);
            fs::rename(h.join("model-a"), h.join("elsewhere")).unwrap();
            for (agent, allowed) in [("codex:1", false), ("claude:2", true)] {
                let mut cfg = load_config().unwrap();
                jarvis_line_native::integrations::rules::apply_output(
                    &mut cfg,
                    &json!({"session_key":agent}),
                );
                assert_eq!(cfg["tts"], "kokoro");
                assert_eq!(playback_check(&cfg, "kokoro").is_ok(), allowed);
            }
            run(json!({"op":"verify","id":copy["id"]})).unwrap();
            assert!(run(json!({"op":"verify","id":left["id"]})).is_err());
        },
    )
}

#[test]
fn stale_pair_proof_redirects_and_foreign_destinations_never_publish() {
    isolated(
        "stale_pair_proof_redirects_and_foreign_destinations_never_publish",
        |h| {
            init();
            let a = model(h, "input", "piper", "tr");
            let before = raw_config().unwrap();
            let req = reviewed(&a, "copy");
            let [first, second] = pair(&a).unwrap();
            let real = h.join("sidecar");
            fs::rename(&second, &real).unwrap();
            symlink(&real, &second).unwrap();
            assert!(run(req.clone()).is_err());
            fs::remove_file(&second).unwrap();
            fs::hard_link(&real, &second).unwrap();
            assert!(run(op(&a, "review")).is_err());
            fs::remove_file(&second).unwrap();
            fs::copy(&real, &second).unwrap();
            assert!(
                run(req).is_err(),
                "Review may not be reused after inode replacement"
            );
            let req = reviewed(&a, "copy");
            fs::write(
                &second,
                fs::read_to_string(&second)
                    .unwrap()
                    .replace("\"tr\"", "\"fr\""),
            )
            .unwrap();
            assert!(run(req).is_err());
            fs::write(&second, b"{}").unwrap();
            assert!(run(op(&a, "review")).is_err());
            fs::copy(&real, &second).unwrap();
            fs::write(&first, []).unwrap();
            assert!(run(op(&a, "review")).is_err());
            fs::write(&first, b"synthetic-weights").unwrap();
            assert!(crate::location::space(h, u64::MAX).is_err());
            let req = reviewed(&a, "copy");
            let root = copies::parent(true).unwrap();
            let dest = root.path.join(content::inspect(&a).unwrap().key());
            let lease = root.lock(".catalog.lock").unwrap();
            assert!(run(req.clone()).is_err());
            assert!(!dest.exists());
            drop(lease);
            fs::create_dir(&dest).unwrap();
            fs::write(dest.join("personal"), b"preserve").unwrap();
            assert!(run(req).is_err());
            assert_eq!(fs::read(dest.join("personal")).unwrap(), b"preserve");
            assert_eq!(raw_config().unwrap(), before);
        },
    )
}
#[test]
fn cancelled_probe_full_catalog_and_concurrent_changes_roll_back() {
    isolated(
        "cancelled_probe_full_catalog_and_concurrent_changes_roll_back",
        |h| {
            init();
            let a = model(h, "source", "piper", "tr");
            let req = reviewed(&a, "copy");
            let root = copies::parent(true).unwrap();
            let names = || {
                let mut v = fs::read_dir(&root.path)
                    .unwrap()
                    .map(|f| f.unwrap().file_name())
                    .collect::<Vec<_>>();
                v.sort();
                v
            };
            let cancel = request_with(req.clone(), |_, _, _, _| Err("cancelled".into()));
            assert_eq!(cancel.unwrap_err(), "cancelled");
            assert_eq!(names(), [".catalog.lock", ".owner"]);
            assert!(request_with(req.clone(), |_, _, _, _| {
                crate::management::patch_config(&json!({"volume":0.27})).map(drop)
            })
            .is_err());
            assert_eq!(raw_config().unwrap()["volume"], 0.27);
            assert_eq!(names(), [".catalog.lock", ".owner"]);
            crate::management::patch_config(
                &json!({"voice_library":{"legacy":{"note":"x".repeat(32500)}}}),
            )
            .unwrap();
            let before = raw_config().unwrap();
            assert!(run(req).unwrap_err().contains("full"));
            assert_eq!(raw_config().unwrap(), before);
            assert_eq!(names(), [".catalog.lock", ".owner"]);
        },
    )
}
#[test]
fn deletion_never_adopts_an_edited_or_replaced_copy() {
    isolated("deletion_never_adopts_an_edited_or_replaced_copy", |h| {
        init();
        let source = model(h, "input", "piper", "tr");
        let req = reviewed(&source, "copy");
        let id = run(req.clone()).unwrap()["id"].clone();
        let copy = get(&id);
        let [file, other] = pair(&copy).unwrap();
        let del = json!({"op":"delete_copy","id":id,"pair_id":copy["pair_id"]});
        let extra = file.parent().unwrap().join("keep-me");
        fs::write(&extra, b"private").unwrap();
        assert!(run(del.clone()).is_err());
        assert_eq!(fs::read(&extra).unwrap(), b"private");
        fs::remove_file(&extra).unwrap();
        let original = fs::read(&file).unwrap();
        fs::write(&file, b"synthetic-changed").unwrap();
        assert_eq!(get(&id)["status"], "changed");
        assert!(run(del.clone()).is_err());
        assert!(run(req.clone()).is_err());
        fs::rename(&file, h.join("keep")).unwrap();
        fs::write(&file, &original).unwrap();
        assert!(run(del).is_err());
        assert!(run(req).is_err());
        assert_eq!(fs::read(file).unwrap(), original);
        assert!(other.exists());
        assert_eq!(fs::read(&pair(&source).unwrap()[0]).unwrap(), original);
    })
}

#[test]
fn managed_deletion_protects_each_file_and_saved_profiles() {
    isolated(
        "managed_deletion_protects_each_file_and_saved_profiles",
        |h| {
            init();
            let a = model(h, "a", "kokoro", "af_heart");
            let b = model(h, "b", "kokoro", "bm_george");
            let copy = run(reviewed(&a, "copy")).unwrap();
            let row = get(&copy["id"]);
            let remove =
                || run(json!({"op":"delete_copy","id":copy["id"],"pair_id":row["pair_id"]}));
            for (model, bank) in [(&row["model"], &b["bank"]), (&b["model"], &row["bank"])] {
                let voice = json!({"tts":"kokoro","model_path":model,"voices_path":bank,"lang":"en-us","voice":"af_heart","speed":1.0});
                crate::management::patch_config(&json!({"speech_profiles":[{"agent":"claude","language":"English","voice":voice}]})).unwrap();
                assert_eq!(get(&copy["id"])["removable"], false);
                assert!(remove().is_err());
                assert!(pair(&row).unwrap().iter().all(|p| p.is_file()));
            }
            crate::management::patch_config(&json!({"speech_profiles":[],"tts":"command","command":["run",row["model"],"{text}"]})).unwrap();
            assert!(remove().is_err());
            crate::management::patch_config(&json!({"tts":"system"})).unwrap();
            let saved = jarvis_line_native::paths::Layout::for_home(h)
                .config
                .join("profiles.json");
            fs::write(
                &saved,
                json!({"mine":{"model_path":b["model"],"voices_path":row["bank"]}}).to_string(),
            )
            .unwrap();
            assert!(remove().is_err());
            fs::write(&saved, b"{}").unwrap();
            remove().unwrap();
            assert!(pair(&a).unwrap().iter().all(|p| p.is_file()));
        },
    )
}

#[test]
fn incomplete_catalog_cannot_substitute_a_different_bank() {
    isolated(
        "incomplete_catalog_cannot_substitute_a_different_bank",
        |h| {
            init();
            let a = model(h, "a", "kokoro", "af_heart");
            let b = model(h, "b", "kokoro", "bm_george");
            let link = run(reviewed(&a, "import")).unwrap();
            let copy = run(reviewed(&a, "copy")).unwrap();
            for item in [link, copy] {
                let row = get(&item["id"]);
                let mut cfg = load_config().unwrap();
                cfg["tts"] = "kokoro".into();
                cfg["model_path"] = row["model"].clone();
                cfg["voices_path"] = row["bank"].clone();
                assert_eq!(playback_check(&cfg, "kokoro"), Ok(true));
                cfg["voices_path"] = Value::Null;
                assert!(playback_check(&cfg, "kokoro").is_err());
                cfg["voices_path"] = b["bank"].clone();
                assert!(playback_check(&cfg, "kokoro").is_err());
                cfg["voices_path"] = row["bank"].clone();
                cfg["voice_library"][item["id"].as_str().unwrap()]
                    .as_object_mut()
                    .unwrap()
                    .remove("content");
                assert!(playback_check(&cfg, "kokoro").is_err());
            }
        },
    )
}
