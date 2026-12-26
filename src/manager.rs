use crate::{
    api::{self, Api},
    deploy,
    storage::*,
    windows,
};
use anyhow::{Context, Result, bail, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde_json::{Value, json};
use std::{
    fs,
    path::PathBuf,
    sync::{
        Mutex,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::Duration,
};

#[derive(Default)]
pub struct Input {
    pub dropped: Mutex<Vec<PathBuf>>,
    pub cancelled: AtomicBool,
}
pub struct Manager {
    pub store: Store,
    pub api: Api,
    // An installation must refer to the scan the user just saw.
    pub scan: Mutex<Option<(PathBuf, Value)>>,
}
fn field<'a>(v: &'a Value, key: &str) -> Result<&'a str> {
    v[key].as_str().context("Не хватает данных для операции")
}
fn config(s: &Store) -> Result<Value> {
    let cfg = load(&s.0.join("config.json"), json!({}))?;
    ensure!(cfg.is_object(), "Неверный формат config.json");
    Ok(cfg)
}
fn game_path(s: &Store, cfg: &Value) -> PathBuf {
    if let Some(s) = cfg["Game_Directory"]
        .as_str()
        .filter(|v| !v.trim().is_empty())
    {
        return PathBuf::from(s.trim());
    }
    if let Ok(s) = fs::read_to_string(s.0.join("game-directory.txt"))
        && !s.trim().is_empty()
    {
        return PathBuf::from(s.trim());
    }
    windows::detect().unwrap_or_default()
}
fn catalog(store: &Store) -> Value {
    load(&store.0.join("rust-catalog.json"), json!([]))
        .ok()
        .filter(Value::is_array)
        .unwrap_or(json!([]))
}
impl Manager {
    pub fn handle(&self, q: &Value, input: &Input, progress: &dyn Fn(&str)) -> Result<Value> {
        let s = &self.store;
        let name = || field(q, "name");
        let config_path = s.0.join("config.json");
        let game = || -> Result<PathBuf> {
            let dir = game_path(s, &config(s)?);
            ensure!(
                windows::valid(&dir),
                "Укажите папку Brick Rigs в настройках"
            );
            windows::idle()?;
            Ok(dir)
        };
        match field(q, "cmd")? {
            "state" => {
                let mut data = s.library()?;
                let c = config(s).unwrap_or_else(|e| {
                    data["errors"]
                        .as_array_mut()
                        .unwrap()
                        .push(json!(e.to_string()));
                    json!({})
                });
                let dir = game_path(s, &c);
                let logged = c["EncryptedToken"].as_str().is_some_and(|t| !t.is_empty());
                data["logged"] = json!(logged);
                data["username"] = json!(
                    c["User"]["username"]
                        .as_str()
                        .or(c["User"]["Username"].as_str())
                        .unwrap_or_default()
                );
                data["game"] = json!(dir);
                data["valid"] = json!(windows::valid(&dir));
                data["loader"] = json!(
                    windows::valid(&dir) && api::has_loader(&dir.join("BrickRigs/Binaries/Win64"))
                );
                data["catalog"] = catalog(s);
                Ok(data)
            }
            "refresh" => self.api.refresh(s),
            "game" => {
                let Some(dir) = rfd::FileDialog::new()
                    .set_title("Корневая папка Brick Rigs")
                    .pick_folder()
                else {
                    return Ok(Value::Null);
                };
                ensure!(
                    windows::valid(&dir),
                    "Не найдены BrickRigs/Content/Paks и BrickRigs/Binaries/Win64. Выберите корневую папку игры."
                );
                let mut cfg = config(s)?;
                cfg["Game_Directory"] = json!(dir);
                write(&config_path, &cfg)?;
                fs::write(
                    s.0.join("game-directory.txt"),
                    dir.to_string_lossy().as_bytes(),
                )?;
                Ok(json!(dir))
            }
            "browser" | "login" => {
                let t = if q["cmd"] == "browser" {
                    let cb = s.0.join("rust-login.tmp");
                    if cb.exists() {
                        fs::remove_file(cb)?
                    }
                    let session = windows::Login::begin()?;
                    loop {
                        ensure!(!input.cancelled.load(Ordering::SeqCst), "Вход отменён");
                        if let Some(t) = session.poll(s)? {
                            break t;
                        }
                        thread::sleep(Duration::from_millis(250));
                    }
                } else {
                    field(q, "token")?.trim().to_string()
                };
                ensure!(!t.is_empty(), "Введите токен");
                let user = self.api.post("account", json!({"token":t,"id":""}))?;
                ensure!(user["username"].is_string(), "Сервер не подтвердил вход");
                let mut cfg = config(s)?;
                cfg["User"] = user;
                cfg["EncryptedToken"] = json!(windows::protect(&t)?);
                write(&config_path, &cfg)?;
                Ok(json!(true))
            }
            "logout" => {
                let mut cfg = config(s)?;
                cfg["EncryptedToken"] = Value::Null;
                cfg["User"] = Value::Null;
                write(&config_path, &cfg)?;
                Ok(json!(true))
            }
            "image" => {
                let Some(path) = rfd::FileDialog::new()
                    .add_filter("Изображения", &["png", "jpg", "jpeg", "webp"])
                    .pick_file()
                else {
                    return Ok(Value::Null);
                };
                ensure!(
                    fs::metadata(&path)?.len() <= 8 << 20,
                    "Размер изображения не должен превышать 8 МБ"
                );
                let bytes = fs::read(path)?;
                ensure!(
                    bytes.starts_with(b"\x89PNG")
                        || bytes.starts_with(b"\xff\xd8")
                        || bytes.get(8..12) == Some(b"WEBP"),
                    "Выберите PNG, JPEG или WebP"
                );
                Ok(json!(STANDARD.encode(bytes)))
            }
            "save" => {
                let p = Pack::parse(q["pack"].clone())?;
                s.save(&p, q["old"].as_str())?;
                Ok(json!(p))
            }
            "delete" => {
                let file = s.path(name()?)?;
                s.pack(name()?)?;
                let trash = s.0.join("RustBackups");
                fs::create_dir_all(&trash)?;
                let target = trash.join(format!(
                    "{}-{}.brm",
                    chrono::Utc::now().timestamp_micros(),
                    name()?
                ));
                fs::rename(file, target)?;
                Ok(json!(true))
            }
            "import" => {
                let Some(file) = rfd::FileDialog::new()
                    .add_filter("Модпак BRMM", &["brm", "brmp"])
                    .pick_file()
                else {
                    return Ok(Value::Null);
                };
                Ok(json!(s.import(&file)?))
            }
            "export" => {
                let p = s.pack(name()?)?;
                let e = if q["portable"] == true { "brmp" } else { "brm" };
                let Some(file) = rfd::FileDialog::new()
                    .add_filter("Модпак BRMM", &[e])
                    .set_file_name(format!("{}.{e}", p.name))
                    .save_file()
                else {
                    return Ok(Value::Null);
                };
                s.export(&p, &file)?;
                Ok(json!(true))
            }
            "local" => {
                let mut p = s.pack(name()?)?;
                let files = if q["dropped"] == true {
                    std::mem::take(&mut *input.dropped.lock().unwrap())
                } else {
                    let Some(paths) = rfd::FileDialog::new()
                        .set_title("Добавить свои моды")
                        .add_filter("Моды Brick Rigs", &EXTS)
                        .pick_files()
                    else {
                        return Ok(Value::Null);
                    };
                    paths
                };
                ensure!(
                    !files.is_empty()
                        && files
                            .iter()
                            .all(|f| f.is_file() && EXTS.contains(&ext(f).as_str())),
                    "Выберите файлы .pak, .zip или .dll"
                );
                for (i, file) in files.iter().enumerate() {
                    progress(&format!("Копирование модов · {} / {}", i + 1, files.len()));
                    s.local(&mut p, file)?;
                }
                s.save(&p, Some(&p.name))?;
                Ok(json!(p))
            }
            "add" => {
                let mut p = s.pack(name()?)?;
                api::add(
                    &mut p,
                    &catalog(s),
                    field(q, "key")?,
                    q["version"].as_u64().unwrap_or(0).try_into()?,
                )?;
                s.save(&p, Some(&p.name))?;
                Ok(json!(p))
            }
            "download" => {
                let p = self
                    .api
                    .pack(s, field(q, "key")?, &windows::token(&config(s)?)?)?;
                Ok(json!(p))
            }
            "inspect" => {
                let dir = game()?;
                let info = deploy::inspect(s, &dir)?;
                *self.scan.lock().unwrap() = Some((dir, info.clone()));
                Ok(info)
            }
            "run" => {
                let dir = game()?;
                let choice = field(q, "choice")?;
                ensure!(
                    matches!(choice, "keep" | "disable" | "restore"),
                    "Выберите действие для ручных модов"
                );
                let (prev, info) = self
                    .scan
                    .lock()
                    .unwrap()
                    .take()
                    .context("Повторите проверку модов")?;
                let vanilla = q["name"].is_null();
                let mut p = if vanilla {
                    Pack::parse(json!({"Name":"Brick Rigs","ModList":[]}))?
                } else {
                    s.pack(name()?)?
                };
                let online = p
                    .mods
                    .iter()
                    .any(|m| m.enabled && !m.id.starts_with("LOCAL&"));
                let (list, token) = if online {
                    (catalog(s), windows::token(&config(s)?)?)
                } else {
                    (json!([]), String::new())
                };
                let mut files = vec![];
                let count = p.mods.iter().filter(|m| m.enabled).count();
                for m in p.mods.iter_mut().filter(|m| m.enabled) {
                    progress(&format!("Подготовка модов · {} / {count}", files.len() + 1));
                    let file = self
                        .api
                        .fetch(s, m, &list, &token)
                        .with_context(|| format!("Не удалось подготовить {}", m.id))?;
                    files.push((m.id.clone(), file));
                }
                windows::idle()?;
                ensure!(
                    prev == dir && info == deploy::inspect(s, &dir)?,
                    "Содержимое игры изменилось. Повторите выбор сборки."
                );
                deploy::apply(s, &dir, &p, &files, &self.api, choice, progress)?;
                if q["launch"] == true {
                    progress("Запуск через Steam");
                    windows::launch()?;
                    p.meta.insert(
                        "LastPlayed".into(),
                        json!(
                            chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
                        ),
                    );
                }
                if !vanilla {
                    s.save(&p, Some(&p.name))?
                }
                Ok(json!(true))
            }
            _ => bail!("Неизвестное действие"),
        }
    }
}
