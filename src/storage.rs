use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::HashSet,
    fs::{self, File},
    io::{self, Read, Write},
    path::{Path, PathBuf},
};
use tempfile::NamedTempFile;
use zip::{ZipArchive, ZipWriter, write::SimpleFileOptions};

pub const EXTS: [&str; 3] = ["pak", "zip", "dll"];
pub const JSON_LIMIT: u64 = 32 << 20;
pub fn safe(s: &str) -> Result<()> {
    let stem = s.split('.').next().unwrap().trim_end().to_ascii_uppercase();
    ensure!(
        !s.is_empty()
            && s.len() <= 220
            && s.trim() == s
            && !s.ends_with('.')
            && !s.contains(['\\', '/', ':', '*', '?', '"', '<', '>', '|'])
            && !s.chars().any(char::is_control)
            && !matches!(
                stem.as_str(),
                "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
            )
            && !(stem.len() == 4
                && (stem.starts_with("COM") || stem.starts_with("LPT"))
                && stem.ends_with(|x: char| x.is_ascii_digit())),
        "Недопустимое имя файла: {s}"
    );
    Ok(())
}
pub fn ext(p: &Path) -> String {
    p.extension()
        .unwrap_or_default()
        .to_string_lossy()
        .to_ascii_lowercase()
}
pub fn read_json(mut r: impl Read) -> Result<Value> {
    let mut b = vec![];
    (&mut r).take(JSON_LIMIT + 1).read_to_end(&mut b)?;
    ensure!(b.len() as u64 <= JSON_LIMIT, "Слишком большой документ");
    Ok(serde_json::from_slice(
        b.strip_prefix(&[239, 187, 191]).unwrap_or(&b),
    )?)
}
pub fn load(p: &Path, default: Value) -> Result<Value> {
    if !p.try_exists()? {
        return Ok(default);
    }
    read_json(File::open(p)?).with_context(|| format!("Не удалось прочитать {}", p.display()))
}
pub fn write(p: &Path, v: &impl Serialize) -> Result<()> {
    let mut temp = NamedTempFile::new_in(p.parent().unwrap())?;
    serde_json::to_writer_pretty(&mut temp, v)?;
    ensure!(
        temp.as_file().metadata()?.len() <= JSON_LIMIT,
        "Слишком большой документ"
    );
    temp.as_file().sync_all()?;
    temp.persist(p)?;
    Ok(())
}
pub fn checked_copy(mut input: impl Read, mut output: impl Write, max: u64) -> Result<u64> {
    let len = io::copy(&mut (&mut input).take(max + 1), &mut output)?;
    ensure!(len <= max, "Превышен лимит размера файла");
    Ok(len)
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Entry {
    #[serde(rename = "Modid", alias = "modid", alias = "ModId")]
    pub id: String,
    #[serde(default, alias = "Version")]
    pub version: u32,
    #[serde(default, rename = "ModVersion", alias = "modversion")]
    pub revision: u32,
    #[serde(default, rename = "Enable", alias = "enable")]
    pub enabled: bool,
    #[serde(flatten)]
    extra: serde_json::Map<String, Value>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Pack {
    #[serde(rename = "Name", alias = "name")]
    pub name: String,
    #[serde(rename = "ModList", alias = "modlist", alias = "modList", default)]
    pub mods: Vec<Entry>,
    #[serde(flatten)]
    pub meta: serde_json::Map<String, Value>,
}
impl Pack {
    pub fn parse(mut v: Value) -> Result<Self> {
        ensure!(v.is_object(), "Неверный формат модпака");
        for key in [
            "Name",
            "Description",
            "Version",
            "Author",
            "Banner",
            "Imge",
            "ModLoader",
            "LastPlayed",
            "ModList",
        ] {
            if let Some(old) = v
                .as_object()
                .unwrap()
                .keys()
                .find(|k| k.eq_ignore_ascii_case(key) && *k != key)
                .cloned()
            {
                let val = v.as_object_mut().unwrap().remove(&old).unwrap();
                v[key] = val;
            }
        }
        if v["ModList"].is_null() {
            v["ModList"] = json!([])
        }
        let p: Self = serde_json::from_value(v)?;
        safe(&p.name)?;
        let mut ids = HashSet::new();
        for m in &p.mods {
            safe(&m.id)?;
            ensure!(
                ids.insert(m.id.to_lowercase()),
                "Повторяющийся мод: {}",
                m.id
            );
        }
        Ok(p)
    }
    pub fn add(&mut self, id: &str, version: u32, revision: u32) -> Result<()> {
        safe(id)?;
        if !self.mods.iter().any(|m| m.id.eq_ignore_ascii_case(id)) {
            self.mods.push(Entry {
                id: id.into(),
                version,
                revision,
                enabled: true,
                extra: Default::default(),
            });
        }
        Ok(())
    }
}
#[derive(Clone)]
pub struct Store(pub PathBuf);
impl Store {
    pub fn open(root: PathBuf) -> Result<Self> {
        for sub in ["Modpacks", "Mods"] {
            fs::create_dir_all(root.join(sub))?
        }
        Ok(Self(root))
    }
    pub fn path(&self, name: &str) -> Result<PathBuf> {
        safe(name)?;
        Ok(self.0.join("Modpacks").join(format!("{name}.brm")))
    }
    pub fn pack(&self, name: &str) -> Result<Pack> {
        let p = Pack::parse(read_json(File::open(self.path(name)?)?)?)?;
        ensure!(
            p.name.eq_ignore_ascii_case(name),
            "Имя сборки не совпадает с именем файла"
        );
        Ok(p)
    }
    pub fn library(&self) -> Result<Value> {
        let mut packs = vec![];
        let mut errors = vec![];
        for file in fs::read_dir(self.0.join("Modpacks"))? {
            let path = file?.path();
            if ext(&path) != "brm" {
                continue;
            }
            let name = path.file_stem().unwrap().to_string_lossy();
            match self.pack(&name) {
                Ok(p) => packs.push(p),
                Err(e) => errors.push(format!("{name}: {e}")),
            }
        }
        Ok(json!({"packs":packs,"errors":errors}))
    }
    pub fn save(&self, p: &Pack, old: Option<&str>) -> Result<()> {
        let target = self.path(&p.name)?;
        let prev = old.map(|s| self.path(s)).transpose()?;
        if let Some(path) = &prev {
            ensure!(path.is_file(), "Сборка больше не существует")
        }
        let same = old.is_some_and(|s| s.eq_ignore_ascii_case(&p.name));
        ensure!(
            same || !target.try_exists()?,
            "Модпак с таким именем уже есть"
        );
        write(&target, p)?;
        if !same && let Some(path) = prev {
            fs::remove_file(path)?
        }
        Ok(())
    }
    pub fn archive(&self, id: &str) -> Option<PathBuf> {
        EXTS.iter()
            .map(|e| self.0.join("Mods").join(format!("{id}.{e}")))
            .find(|p| p.is_file())
    }
    pub fn local(&self, p: &mut Pack, file: &Path) -> Result<()> {
        let e = ext(file);
        ensure!(EXTS.contains(&e.as_str()), "Выберите PAK, ZIP или DLL");
        let id = format!(
            "LOCAL&{}",
            file.file_stem().context("Нет имени")?.to_string_lossy()
        );
        p.add(&id, 0, 0)?;
        let mods = self.0.join("Mods");
        if let Some(saved) = self.archive(&id) {
            ensure!(
                ext(&saved) == e && identical(file, &saved)?,
                "Другой локальный файл уже использует имя {id}. Переименуйте его."
            );
        } else {
            let mut tmp = NamedTempFile::new_in(&mods)?;
            checked_copy(File::open(file)?, &mut tmp, 4 << 30)?;
            tmp.persist_noclobber(mods.join(format!("{id}.{e}")))?;
        }
        Ok(())
    }
    pub fn import(&self, path: &Path) -> Result<Pack> {
        let mut input = File::open(path)?;
        let mut head = [0; 2];
        input.read_exact(&mut head)?;
        use std::io::Seek;
        input.rewind()?;
        let p = match head {
            [31, 139] => Pack::parse(read_json(flate2::read::GzDecoder::new(input))?)?,
            [80, 75] => {
                let mut zip = ZipArchive::new(input)?;
                ensure!(zip.len() < 4096, "Слишком много записей в архиве");
                let mut pack = None;
                let tmp = tempfile::tempdir_in(&self.0)?;
                let mut budget = 8u64 << 30;
                for i in 0..zip.len() {
                    let mut f = zip.by_index(i)?;
                    let name = f.enclosed_name().context("Недопустимый путь в архиве")?;
                    if f.is_dir() {
                        continue;
                    }
                    let base = name
                        .file_name()
                        .context("Нет имени файла")?
                        .to_string_lossy();
                    safe(&base)?;
                    if ext(&name) == "brm" {
                        ensure!(pack.is_none(), "В архиве несколько сборок");
                        pack = Some(Pack::parse(read_json(f)?)?);
                    } else if base.starts_with("LOCAL&") && EXTS.contains(&ext(&name).as_str()) {
                        budget -= checked_copy(
                            &mut f,
                            File::create_new(tmp.path().join(&*base))?,
                            budget.min(4 << 30),
                        )?;
                    }
                }
                let pack = pack.context("В архиве нет .brm")?;
                ensure!(
                    !self.path(&pack.name)?.try_exists()?,
                    "Такой модпак уже есть"
                );
                let mut files = vec![];
                for m in &pack.mods {
                    if !m.id.starts_with("LOCAL&") {
                        continue;
                    }
                    let mut sources = EXTS
                        .map(|e| tmp.path().join(format!("{}.{e}", m.id)))
                        .into_iter()
                        .filter(|s| s.exists());
                    if let Some(src) = sources.next() {
                        ensure!(sources.next().is_none(), "Неоднозначный файл {}", m.id);
                        if let Some(old) = self.archive(&m.id) {
                            ensure!(
                                ext(&src) == ext(&old) && identical(&src, &old)?,
                                "Конфликт локальных модов: {}",
                                m.id
                            );
                        } else {
                            files.push(src)
                        }
                    }
                }
                for src in files {
                    fs::rename(&src, self.0.join("Mods").join(src.file_name().unwrap()))?
                }
                pack
            }
            _ => Pack::parse(read_json(input)?)?,
        };
        self.save(&p, None)?;
        Ok(p)
    }
    pub fn export(&self, p: &Pack, path: &Path) -> Result<()> {
        let mut temp = NamedTempFile::new_in(path.parent().unwrap())?;
        match ext(path).as_str() {
            "brm" => serde_json::to_writer_pretty(&mut temp, p)?,
            "brmp" => {
                let mut zip = ZipWriter::new(&mut temp);
                let opts = SimpleFileOptions::default()
                    .compression_method(zip::CompressionMethod::Stored)
                    .large_file(true);
                zip.start_file(format!("{}.brm", p.name), opts)?;
                serde_json::to_writer_pretty(&mut zip, p)?;
                for m in &p.mods {
                    if !m.id.starts_with("LOCAL&") {
                        continue;
                    }
                    let file = self
                        .archive(&m.id)
                        .with_context(|| format!("Нет файла {}", m.id))?;
                    zip.start_file(file.file_name().unwrap().to_string_lossy(), opts)?;
                    io::copy(&mut File::open(file)?, &mut zip)?;
                }
                zip.finish()?;
            }
            _ => anyhow::bail!("Выберите .brm или .brmp"),
        }
        temp.flush()?;
        temp.persist(path)?;
        Ok(())
    }
}

fn identical(a: &Path, b: &Path) -> Result<bool> {
    let (mut x, mut y) = (File::open(a)?, File::open(b)?);
    if x.metadata()?.len() != y.metadata()?.len() {
        return Ok(false);
    }
    let mut l = [0; 65536];
    let mut r = [0; 65536];
    loop {
        let n = x.read(&mut l)?;
        if n == 0 {
            return Ok(true);
        }
        y.read_exact(&mut r[..n])?;
        if l[..n] != r[..n] {
            return Ok(false);
        }
    }
}
