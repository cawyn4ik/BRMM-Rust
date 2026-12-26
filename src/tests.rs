use super::{
    api::{self, Api},
    manager::{Input, Manager},
    storage::*,
    windows,
};
use anyhow::Result;
use serde_json::{Value, json};
use std::{fs, io::Write, path::Path};
use zip::{ZipWriter, write::SimpleFileOptions};

fn make_zip(path: &Path, entries: &[(&str, &str)]) -> Result<()> {
    let mut zip = ZipWriter::new(fs::File::create(path)?);
    for (name, bytes) in entries {
        zip.start_file(*name, SimpleFileOptions::default())?;
        zip.write_all(bytes.as_bytes())?;
    }
    zip.finish()?;
    Ok(())
}
fn manager(path: &Path) -> Result<Manager> {
    Ok(Manager {
        store: Store::open(path.to_owned())?,
        api: Api::new()?,
        scan: Default::default(),
    })
}

#[test]
fn local_drop_portable_export_import_switch_and_restore() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let root = temp.path();
    let a = manager(&root.join("Профиль"))?;
    let b = manager(&root.join("Другой профиль"))?;
    let input = Input::default();
    let request = |m: &Manager, q: Value| m.handle(&q, &input, &|_| {});
    let pack =
        json!({"Name":"Гонки","Description":"Пример","Extra":{"preserve":true},"ModList":[]});
    request(&a, json!({"cmd":"save","pack":pack}))?;
    let source = root.join("Мой мод.PAK");
    fs::write(&source, b"original")?;
    let zip = root.join("Трасса.zip");
    make_zip(
        &zip,
        &[
            ("Track/Content/Track.pak", "packed"),
            ("Track/info.txt", "hello"),
        ],
    )?;
    *input.dropped.lock().unwrap() = vec![source.clone(), zip.clone()];
    let result = request(&a, json!({"cmd":"local","name":"Гонки","dropped":true}))?;
    assert_eq!(result["ModList"].as_array().unwrap().len(), 2);
    assert_eq!(result["Extra"]["preserve"], true);
    assert_eq!(fs::read(&source)?, b"original");
    assert!(zip.is_file());
    let out = root.join("Перенос.brmp");
    a.store.export(&a.store.pack("Гонки")?, &out)?;
    let p = b.store.import(&out)?;
    assert_eq!(p.mods[0].id, "LOCAL&Мой мод");
    assert!(b.store.import(&out).is_err());
    let game = root.join("Brick Rigs");
    let paks = game.join("BrickRigs/Content/Paks/~mods");
    fs::create_dir_all(&paks)?;
    fs::create_dir_all(game.join("BrickRigs/Binaries/Win64"))?;
    fs::write(paks.join("manual.pak"), b"handmade")?;
    write(
        &b.store.0.join("config.json"),
        &json!({"Game_Directory":game}),
    )?;
    let scan = || request(&b, json!({"cmd":"inspect"}));
    let run = |name: Value, choice: &str| {
        request(
            &b,
            json!({"cmd":"run","name":name,"choice":choice,"launch":false}),
        )
    };
    assert!(run(json!("Гонки"), "disable").is_err());
    assert_eq!(scan()?["manual"].as_array().unwrap().len(), 1);
    run(json!("Гонки"), "disable")?;
    assert!(!paks.join("manual.pak").exists());
    assert_eq!(fs::read(paks.join("LOCAL&Мой мод.pak"))?, b"original");
    let track = game.join("BrickRigs/Mods/Track/Content/Track.pak");
    assert_eq!(fs::read(&track)?, b"packed");
    assert_eq!(scan()?["disabled"].as_array().unwrap().len(), 1);
    run(Value::Null, "restore")?;
    assert_eq!(fs::read(paks.join("manual.pak"))?, b"handmade");
    assert!(!track.exists());
    assert!(!paks.join("LOCAL&Мой мод.pak").exists());
    assert!(b.store.archive("LOCAL&Трасса").is_some());
    Ok(())
}
#[test]
fn mixed_formats_and_bom() -> Result<()> {
    use flate2::{Compression, write::GzEncoder};
    let tmp = tempfile::tempdir()?;
    let store = Store::open(tmp.path().join("data"))?;
    let raw = "\u{feff}{\"name\":\"Test\",\"modlist\":null,\"banner\":\"AA==\"}";
    let file = tmp.path().join("a.brmp");
    let mut gz = GzEncoder::new(fs::File::create(&file)?, Compression::default());
    gz.write_all(raw.as_bytes())?;
    gz.finish()?;
    let pack = store.import(&file)?;
    assert_eq!(pack.meta["Banner"], "AA==");
    assert!(pack.mods.is_empty());
    let plain = tmp.path().join("a.brm");
    store.export(&pack, &plain)?;
    assert_eq!(read_json(fs::File::open(plain)?)?["Name"], "Test");
    Ok(())
}
#[test]
fn invalid_names_and_archive_escape_rejected() -> Result<()> {
    for s in [
        "CON", "../game", "b*", "C:game", r"x\y", "", ".", "NUL.PAK", "foo.",
    ] {
        assert!(safe(s).is_err())
    }
    let tmp = tempfile::tempdir()?;
    let s = Store::open(tmp.path().join("data"))?;
    let path = tmp.path().join("bad.brmp");
    make_zip(&path, &[("../bad.brm", "{}")])?;
    assert!(s.import(&path).is_err());
    assert!(!tmp.path().join("bad.brm").exists());
    Ok(())
}
#[test]
fn cycles_dependencies_versions_and_metadata() -> Result<()> {
    let catalog = json!([{"permamenturl":"A","modversion":12,"versions":[{"additional_mods":[{"modid":"B"}]}]},
        {"modid":"B","additional_mods":["C","A"]},{"modid":"C","additional_mods":["B"]}]);
    let mut p = Pack::parse(json!({"Name":"Test"}))?;
    api::add(&mut p, &catalog, "A", 0)?;
    api::add(&mut p, &catalog, "A", 0)?;
    assert_eq!(p.mods.len(), 3);
    assert_eq!(p.mods[0].revision, 12);
    Ok(())
}
#[test]
fn windows_token_roundtrip_preserves_other_settings() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let m = manager(tmp.path())?;
    let path = tmp.path().join("config.json");
    let key = windows::protect("test-value")?;
    let v = json!({"EncryptedToken":key,"Main_Style":{"MainColor":"#AABBCC"},"User":{"username":"test"}});
    assert_eq!(windows::token(&v)?, "test-value");
    write(&path, &v)?;
    let input = Input::default();
    let state = m.handle(&json!({"cmd":"state"}), &input, &|_| {})?;
    assert_eq!(state["username"], "test");
    assert!(state.get("EncryptedToken").is_none());
    m.handle(&json!({"cmd":"logout"}), &input, &|_| {})?;
    assert_eq!(load(&path, Value::Null)?["Main_Style"], v["Main_Style"]);
    Ok(())
}
#[test]
#[ignore = "Запрос к общедоступному API, без авторизации"]
fn online_catalog_smoke() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let m = manager(tmp.path())?;
    let list = m.api.refresh(&m.store)?;
    let cards = list.as_array().unwrap();
    assert!(!cards.is_empty());
    let mut p = Pack::parse(json!({"Name":"Test"}))?;
    for card in cards.iter().filter(|c| c["modpack"] == false) {
        api::add(&mut p, &list, api::id(card).unwrap(), 0)?;
    }
    assert!(!p.mods.is_empty());
    println!("Позиций: {}, модов: {}", cards.len(), p.mods.len());
    Ok(())
}
