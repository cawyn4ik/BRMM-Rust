use crate::storage::*;
use anyhow::{Context, Result, bail, ensure};
use reqwest::{
    Url,
    blocking::{Client, Response},
    header::CONTENT_DISPOSITION,
};
use serde_json::{Value, json};
use std::{
    collections::HashSet,
    fs,
    path::{Path, PathBuf},
    time::Duration,
};
const BASE: &str = "https://exp.brmm.ovh/api/";
pub struct Api(Client);
fn checked(r: reqwest::Result<Response>) -> Result<Response> {
    let response = r.and_then(Response::error_for_status).map_err(|e| {
        match e.status().map(|s| s.as_u16()) {
            Some(401 | 403) => {
                anyhow::anyhow!("Нет доступа. Проверьте вход в аккаунт и права на мод.")
            }
            Some(code) => anyhow::anyhow!("Сервер вернул ошибку HTTP {code}"),
            None => anyhow::anyhow!("Не удалось подключиться к серверу"),
        }
    })?;
    ensure!(
        response.url().scheme() == "https",
        "Сервер перенаправил запрос на незащищённый адрес"
    );
    Ok(response)
}
pub fn id(v: &Value) -> Option<&str> {
    ["permamenturl", "modid"]
        .iter()
        .find_map(|k| v[*k].as_str().filter(|s| !s.is_empty()))
}
pub fn lookup<'a>(catalog: &'a Value, key: &str) -> Option<&'a Value> {
    catalog.as_array()?.iter().find(|m| {
        id(m).is_some_and(|s| s.eq_ignore_ascii_case(key)) || m["modid"].as_str() == Some(key)
    })
}
pub fn add(p: &mut Pack, catalog: &Value, key: &str, version: u32) -> Result<()> {
    fn visit(
        p: &mut Pack,
        cat: &Value,
        m: &Value,
        ver: u32,
        seen: &mut HashSet<String>,
    ) -> Result<()> {
        let key = id(m)
            .or_else(|| m.as_str())
            .context("Нет идентификатора мода")?;
        if !seen.insert(key.to_lowercase()) {
            return Ok(());
        }
        ensure!(seen.len() <= 512, "Слишком много зависимостей");
        let card = lookup(cat, key).unwrap_or(m);
        p.add(key, ver, card["modversion"].as_u64().unwrap_or(0) as u32)?;
        let variant = card["versions"]
            .as_array()
            .and_then(|a| a.get(ver as usize));
        for source in [card, variant.unwrap_or(&Value::Null)] {
            if let Some(deps) = source["additional_mods"].as_array() {
                for dep in deps {
                    visit(p, cat, dep, 0, seen)?
                }
            }
        }
        Ok(())
    }
    visit(
        p,
        catalog,
        lookup(catalog, key).context("Нет мода в каталоге")?,
        version,
        &mut HashSet::new(),
    )
}
impl Api {
    pub fn new() -> Result<Self> {
        Ok(Self(
            Client::builder()
                .connect_timeout(Duration::from_secs(10))
                .timeout(Duration::from_secs(420))
                .https_only(true)
                .referer(false)
                .user_agent("BRMM-Launcher/1.0")
                .build()?,
        ))
    }
    pub fn post(&self, method: &str, body: Value) -> Result<Value> {
        read_json(checked(
            self.0
                .post(format!("{BASE}{method}"))
                .timeout(Duration::from_secs(25))
                .json(&body)
                .send(),
        )?)
    }
    pub fn refresh(&self, s: &Store) -> Result<Value> {
        let mut list = self.post("mods", json!({}))?;
        let mut ids = HashSet::new();
        list.as_array_mut()
            .context("Неизвестный формат каталога")?
            .retain(|card| id(card).is_some_and(|key| ids.insert(key.to_lowercase())));
        write(&s.0.join("rust-catalog.json"), &list)?;
        Ok(list)
    }
    fn download(&self, key: &str, version: u32, token: &str, pack: bool) -> Result<Response> {
        safe(key)?;
        let mut url = Url::parse(BASE)?;
        {
            let mut seg = url.path_segments_mut().unwrap();
            seg.pop_if_empty().push("download").push(key);
            if !pack {
                seg.push("");
            }
        }
        checked(
            self.0
                .get(url)
                .query(&[("version", version.to_string()), ("token", token.into())])
                .send(),
        )
    }
    pub fn pack(&self, s: &Store, key: &str, token: &str) -> Result<Pack> {
        let p = Pack::parse(read_json(self.download(key, 0, token, true)?)?)?;
        s.save(&p, None)?;
        Ok(p)
    }
    pub fn fetch(&self, s: &Store, m: &mut Entry, cat: &Value, token: &str) -> Result<PathBuf> {
        let key = &m.id;
        safe(key)?;
        let local = key.to_ascii_uppercase().starts_with("LOCAL&");
        if local {
            return s
                .archive(key)
                .with_context(|| format!("Не найден локальный файл: {key}"));
        }
        let rev = lookup(cat, key)
            .and_then(|v| v["modversion"].as_u64())
            .map(|n| n as u32);
        let cache = s.0.join("rust-revisions.json");
        let mut versions = load(&cache, json!({}))?;
        ensure!(versions.is_object(), "Повреждён кэш версий");
        let previous = &versions[key];
        let cached_rev = previous["revision"]
            .as_u64()
            .map(|n| n as u32)
            .unwrap_or(m.revision);
        let cached_ver = previous["version"].as_u64().unwrap_or(0);
        let current = previous["ext"]
            .as_str()
            .filter(|e| EXTS.contains(e))
            .map(|e| s.0.join(format!("Mods/{key}.{e}")))
            .filter(|p| p.is_file())
            .or_else(|| s.archive(key));
        if let Some(path) = current
            && rev.is_none_or(|r| r == cached_rev)
            && cached_ver == m.version as u64
        {
            m.revision = cached_rev;
            return Ok(path);
        }
        let r = self.download(key, m.version, token, false)?;
        let e = extension(
            r.headers()
                .get(CONTENT_DISPOSITION)
                .and_then(|s| s.to_str().ok()),
        )?;
        let dir = s.0.join("Mods");
        let mut tmp = tempfile::NamedTempFile::new_in(&dir)?;
        ensure!(
            checked_copy(r, &mut tmp, 4 << 30)? > 0,
            "Сервер вернул пустой файл"
        );
        let path = dir.join(format!("{key}.{e}"));
        tmp.persist(&path)?;
        m.revision = rev.unwrap_or(m.revision);
        versions[key] = json!({"revision":m.revision,"version":m.version,"ext":e});
        write(&cache, &versions)?;
        Ok(path)
    }
    pub fn loader(&self, dir: &Path) -> Result<()> {
        let release = read_json(checked(
            self.0
                .get("https://api.github.com/repos/KoT3isGood/brickrust/releases/latest")
                .send(),
        )?)?;
        let assets = release["assets"]
            .as_array()
            .context("Нет файлов Brickworks")?;
        let asset = |name: &str| {
            assets.iter().find(|a| {
                a["name"]
                    .as_str()
                    .is_some_and(|s| s.eq_ignore_ascii_case(name))
            })
        };
        let get = |a: &Value| -> Result<Response> {
            let url = a["browser_download_url"]
                .as_str()
                .context("Нет адреса Brickworks")?;
            ensure!(
                url.starts_with("https://github.com/KoT3isGood/brickrust/releases/download/"),
                "Неизвестный источник Brickworks"
            );
            checked(self.0.get(url).send())
        };
        fs::create_dir_all(dir)?;
        if asset("brickworks.dll").is_some() && asset("xinput1_3.dll").is_some() {
            for name in RUNTIME {
                if let Some(a) = asset(name) {
                    checked_copy(get(a)?, fs::File::create_new(dir.join(name))?, 128 << 20)?;
                }
            }
        } else {
            let archive = assets
                .iter()
                .filter(|a| {
                    a["name"]
                        .as_str()
                        .is_some_and(|s| s.to_lowercase().ends_with(".zip"))
                })
                .max_by_key(|a| a["name"].to_string().to_lowercase().contains("win"))
                .context("Архив Brickworks не найден")?;
            let mut tmp = tempfile::tempfile()?;
            checked_copy(get(archive)?, &mut tmp, 256 << 20)?;
            let mut zip = zip::ZipArchive::new(tmp)?;
            for i in 0..zip.len() {
                let f = zip.by_index(i)?;
                let path = f.enclosed_name().context("Недопустимый путь в архиве")?;
                let name = path
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .to_lowercase();
                if RUNTIME.contains(&name.as_str()) {
                    checked_copy(f, fs::File::create_new(dir.join(name))?, 128 << 20)?;
                }
            }
        }
        ensure!(has_loader(dir), "В релизе нет обязательных DLL Brickworks");
        Ok(())
    }
}
pub const RUNTIME: [&str; 5] = [
    "brickworks.dll",
    "xinput1_3.dll",
    "libgcc_s_seh-1.dll",
    "libwinpthread-1.dll",
    "libstdc++-6.dll",
];
pub fn has_loader(dir: &Path) -> bool {
    RUNTIME[..2].iter().all(|s| dir.join(s).is_file())
}
fn extension(value: Option<&str>) -> Result<String> {
    let Some(text) = value else {
        return Ok("pak".into());
    };
    let params: Vec<_> = text
        .split(';')
        .filter_map(|s| s.trim().split_once('='))
        .collect();
    for field in ["filename*", "filename"] {
        if let Some((_, v)) = params.iter().find(|(k, _)| k.eq_ignore_ascii_case(field)) {
            let e = ext(Path::new(v.trim_matches('"')));
            ensure!(EXTS.contains(&e.as_str()), "Неизвестный формат мода");
            return Ok(e);
        }
    }
    if text.to_ascii_lowercase().contains("filename") {
        bail!("Неверное имя файла")
    }
    Ok("pak".into())
}
