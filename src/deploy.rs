//! Brick Rigs activation. Stage on the game volume, then commit by reversible
//! renames. The C# cache still sees Modid and Mod_filename; extra fields let us
//! distinguish individual managed files from additions to a shared folder.
use crate::{
    api::{Api, RUNTIME, has_loader},
    storage::{Pack, Store, checked_copy, ext, load, safe, write},
};
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, File},
    io::{self, Read},
    os::windows::fs::MetadataExt,
    path::{Component, Path, PathBuf},
};
use zip::ZipArchive;

const PAK: &str = r"BrickRigs\Content\Paks\~mods";
const MODS: &str = r"BrickRigs\Mods";
const BW: &str = "brickworks";
const WIN64: &str = r"BrickRigs\Binaries\Win64";
const LEGACY: &str = r"BrickRigs\Binaries\Win64\brickworks";
const OFF: &str = "brmm-off";
const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq)]
struct Stamp {
    size: u64,
    modified: u64,
}
impl Stamp {
    fn get(path: &Path) -> Result<Self> {
        let m = fs::symlink_metadata(path)?;
        ensure!(
            m.is_file() && m.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT == 0,
            "Нужен обычный файл {}",
            path.display()
        );
        Ok(Self {
            size: m.file_size(),
            modified: m.last_write_time(),
        })
    }
}

#[derive(Serialize, Deserialize, Clone)]
struct Row {
    #[serde(rename = "Modid", alias = "modid", alias = "ModId")]
    id: String,
    #[serde(rename = "Mod_filename", alias = "mod_filename")]
    target: PathBuf,
    #[serde(default, rename = "BrmmFiles")]
    files: BTreeMap<PathBuf, Stamp>,
    #[serde(default, rename = "BrmmArchive")]
    source: Option<Stamp>,
}

fn regular(path: &Path) -> Result<()> {
    match fs::symlink_metadata(path) {
        Ok(m) => ensure!(
            m.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT == 0,
            "Обнаружена ссылка или точка подключения, операция отменена: {}",
            path.display()
        ),
        Err(e) if e.kind() == io::ErrorKind::NotFound => (),
        Err(e) => return Err(e.into()),
    }
    Ok(())
}

fn check(path: &Path) -> Result<()> {
    ensure!(
        path.is_absolute() && !path.components().any(|c| matches!(c, Component::ParentDir)),
        "Недопустимый путь {}",
        path.display()
    );
    for part in path.ancestors().collect::<Vec<_>>().into_iter().rev() {
        regular(part)?;
    }
    Ok(())
}

fn scan(dir: &Path, files: &mut Vec<PathBuf>, depth: u32) -> Result<()> {
    ensure!(depth < 64, "Слишком много уровней каталогов");
    if !dir.try_exists()? {
        return Ok(());
    }
    for f in fs::read_dir(dir)? {
        let path = f?.path();
        regular(&path)?;
        if path.is_dir() {
            scan(&path, files, depth + 1)?
        } else {
            files.push(path)
        }
    }
    Ok(())
}

// Validate each member before creating anything. In particular do not allow
// drive prefixes, NTFS streams, ambiguous components or symbolic links.
fn unzip(
    archive: &Path,
    id: &str,
    temp: &Path,
    budget: &mut u64,
) -> Result<(PathBuf, PathBuf, Vec<PathBuf>)> {
    let mut zip = ZipArchive::new(File::open(archive)?)?;
    ensure!(zip.len() <= 16384, "Слишком много файлов в архиве {id}");
    let mut roots = BTreeSet::new();
    let mut files = Vec::new();
    for i in 0..zip.len() {
        let mut f = zip.by_index(i)?;
        let rel = f.enclosed_name().context("Небезопасный путь в ZIP")?;
        let mode = f.unix_mode().unwrap_or(0) & 0o170000;
        ensure!(
            matches!(mode, 0 | 0o040000 | 0o100000),
            "Ссылки в ZIP запрещены"
        );
        ensure!(
            rel.components().count() <= 48 && ext(&rel) != OFF,
            "Недопустимый путь в ZIP"
        );
        for part in rel.components() {
            let Component::Normal(name) = part else {
                bail!("Недопустимый путь в ZIP")
            };
            let name = name.to_str().context("Неверная кодировка имени файла")?;
            safe(name)?;
            // Windows also treats superscript digits as device numbers.
            let stem = name
                .split('.')
                .next()
                .unwrap()
                .trim_end()
                .to_ascii_uppercase();
            ensure!(
                !matches!(
                    stem.as_str(),
                    "COM¹" | "COM²" | "COM³" | "LPT¹" | "LPT²" | "LPT³"
                ),
                "Системное имя файла в ZIP"
            );
        }
        let root = rel.iter().next().context("Пустое имя в ZIP")?;
        roots.insert(PathBuf::from(root));
        if f.is_dir() {
            continue;
        }
        let dest = temp.join(&rel);
        fs::create_dir_all(dest.parent().unwrap())?;
        ensure!(f.size() <= *budget, "Слишком большой архив");
        *budget -= checked_copy(&mut f, File::create_new(&dest)?, (*budget).min(4 << 30))?;
        files.push(rel);
    }
    ensure!(!files.is_empty(), "Архив {id} пуст");
    // Brick Rigs expects a single root directory directly under Mods. If
    // the archive is flat or mixes top-level folders, use the mod id.
    let prefix = if roots.len() == 1 && temp.join(roots.first().unwrap()).is_dir() {
        roots.pop_first().unwrap()
    } else {
        PathBuf::new()
    };
    let target = if prefix.as_os_str().is_empty() {
        PathBuf::from(id)
    } else {
        prefix.clone()
    };
    let relative = files
        .into_iter()
        .map(|p| p.strip_prefix(&prefix).unwrap().to_path_buf())
        .collect();
    Ok((target, temp.join(prefix), relative))
}

#[derive(Default)]
struct Inventory {
    owned: BTreeMap<PathBuf, Stamp>,
    manual: Vec<PathBuf>,
    disabled: Vec<PathBuf>,
    rows: Vec<Row>,
}

fn same_bytes(mut src: impl Read, dest: &Path) -> Result<bool> {
    let mut file = File::open(dest)?;
    let (mut a, mut b) = ([0; 32768], [0; 32768]);
    loop {
        let n = src.read(&mut a)?;
        if n == 0 {
            return Ok(file.read(&mut b)? == 0);
        }
        if file.read_exact(&mut b[..n]).is_err() || a[..n] != b[..n] {
            return Ok(false);
        }
    }
}

// The legacy cache records a whole folder for ZIP mods. Never infer ownership
// of unrelated user files from that alone. Compare against the saved archive.
fn legacy(
    store: &Store,
    row: &Row,
    game: &Path,
    all: &BTreeSet<PathBuf>,
    owned: &mut BTreeMap<PathBuf, Stamp>,
) -> Result<()> {
    let Some(src) = store.archive(&row.id) else {
        return Ok(());
    };
    check(&src)?;
    match ext(&src).as_str() {
        "pak" | "dll" => {
            if all.contains(&row.target) && same_bytes(File::open(src)?, &row.target)? {
                owned.insert(row.target.clone(), Stamp::get(&row.target)?);
            }
        }
        "zip" if row.target.parent() == Some(game.join(MODS).as_path()) => {
            let mut zip = ZipArchive::new(File::open(src)?)?;
            ensure!(zip.len() <= 16384, "Слишком много файлов в архиве");
            let folder = row
                .target
                .file_name()
                .context("Неверный путь ZIP в mods.config")?;
            let wrapped = zip.file_names().all(|s| Path::new(s).starts_with(folder));
            for i in 0..zip.len() {
                let mut f = zip.by_index(i)?;
                if f.is_dir() {
                    continue;
                }
                let rel = f.enclosed_name().context("Неверное имя в кэше ZIP")?;
                let target = if wrapped {
                    game.join(MODS).join(rel)
                } else {
                    row.target.join(rel)
                };
                if all.contains(&target)
                    && !target
                        .components()
                        .any(|p| matches!(p, Component::ParentDir))
                {
                    let stamp = Stamp::get(&target)?;
                    if f.size() == stamp.size && same_bytes(&mut f, &target)? {
                        owned.insert(target, stamp);
                    }
                }
            }
        }
        _ => (),
    }
    Ok(())
}

fn inventory(store: &Store, game: &Path) -> Result<Inventory> {
    let cache = store.0.join("mods.config");
    check(&cache)?;
    check(&game.join(WIN64))?;
    for name in RUNTIME {
        regular(&game.join(WIN64).join(name))?;
    }
    let mut files = Vec::new();
    for root in [PAK, MODS, BW, LEGACY] {
        let dir = game.join(root);
        check(&dir)?;
        scan(&dir, &mut files, 0)?;
    }
    let all: BTreeSet<_> = files.into_iter().collect();
    let mut inv = Inventory {
        rows: serde_json::from_value(load(&cache, json!([]))?).context("Повреждён mods.config")?,
        ..Inventory::default()
    };
    for row in &inv.rows {
        safe(&row.id)?;
        let bundle = row.target.parent() == Some(game.join(MODS).as_path());
        if bundle {
            safe(
                row.target
                    .file_name()
                    .and_then(|s| s.to_str())
                    .context("Неверное имя папки в mods.config")?,
            )?;
        }
        if !bundle
            && row.target != game.join(PAK).join(format!("{}.pak", row.id))
            && row.target != game.join(BW).join(format!("{}.dll", row.id))
        {
            continue;
        }
        if row.files.is_empty() {
            legacy(store, row, game, &all, &mut inv.owned)?;
        } else {
            for (key, stamp) in &row.files {
                let path = game.join(key);
                if (if bundle {
                    path.starts_with(&row.target)
                } else {
                    path == row.target
                }) && all.contains(&path)
                    && Stamp::get(&path)? == *stamp
                {
                    inv.owned.insert(path, *stamp);
                }
            }
        }
    }
    for path in all {
        if inv.owned.contains_key(&path) {
            continue;
        }
        let disabled = ext(&path) == OFF;
        let base = if disabled {
            path.with_extension("")
        } else {
            path.clone()
        };
        let name = base
            .file_name()
            .unwrap()
            .to_string_lossy()
            .to_ascii_lowercase();
        let relevant = match ext(&base).as_str() {
            "pak" => base.starts_with(game.join(PAK)) || base.starts_with(game.join(MODS)),
            "dll" => !base.starts_with(game.join(PAK)) && !RUNTIME.contains(&name.as_str()),
            _ => false,
        };
        if relevant {
            if disabled {
                inv.disabled.push(path)
            } else {
                inv.manual.push(path)
            }
        }
    }
    Ok(inv)
}

pub fn inspect(store: &Store, game: &Path) -> Result<Value> {
    let inv = inventory(store, game)?;
    let relative = |files: Vec<PathBuf>| {
        files
            .into_iter()
            .map(|p| p.strip_prefix(game).unwrap().to_string_lossy().into_owned())
            .collect::<Vec<_>>()
    };
    Ok(
        json!({"manual":relative(inv.manual),"disabled":relative(inv.disabled),"loader":has_loader(&game.join(WIN64))}),
    )
}

struct Plan {
    rows: Vec<Row>,
    moves: Vec<(PathBuf, PathBuf)>,
    targets: BTreeSet<String>,
    loader: bool,
}
impl Plan {
    fn add(&mut self, game: &Path, mut row: Row, src: PathBuf, dest: PathBuf) -> Result<Row> {
        let rel = dest.strip_prefix(game)?.to_path_buf();
        ensure!(
            self.targets.insert(rel.to_string_lossy().to_lowercase()),
            "Два мода устанавливают один файл {}",
            rel.display()
        );
        if ext(&dest) == "dll" {
            self.loader = true
        }
        row.files.insert(rel, Stamp::get(&src)?);
        self.moves.push((src, dest));
        Ok(row)
    }

    fn prepare(
        &mut self,
        game: &Path,
        inv: &mut Inventory,
        id: &str,
        archive: &Path,
        temp: &Path,
        budget: &mut u64,
    ) -> Result<()> {
        safe(id)?;
        check(archive)?;
        let source = Some(Stamp::get(archive)?);
        let kind = ext(archive);
        let target = match kind.as_str() {
            "pak" => game.join(PAK).join(format!("{id}.pak")),
            "dll" => {
                let filename = format!("{id}.dll");
                ensure!(
                    !RUNTIME.contains(&filename.to_ascii_lowercase().as_str()),
                    "Имя зарезервировано Brickworks"
                );
                game.join(BW).join(filename)
            }
            "zip" => game.join(MODS),
            _ => bail!("Неизвестный формат мода {id}"),
        };
        // A second launch with an unchanged archive needs no copies or decompression.
        if let Some(old) = inv.rows.iter().find(|r| {
            r.id == id
                && r.source == source
                && !r.files.is_empty()
                && (if kind == "zip" {
                    r.target.parent() == Some(target.as_path())
                } else {
                    r.target == target
                })
                && r.files
                    .iter()
                    .all(|(file, stamp)| inv.owned.get(&game.join(file)) == Some(stamp))
        }) {
            for file in old.files.keys() {
                ensure!(
                    self.targets.insert(file.to_string_lossy().to_lowercase()),
                    "Повторяющийся путь {}",
                    file.display()
                );
                inv.owned.remove(&game.join(file));
                if ext(file) == "dll" {
                    self.loader = true
                }
            }
            self.rows.push(old.clone());
            return Ok(());
        }
        let mut row = Row {
            id: id.to_owned(),
            target,
            source,
            files: BTreeMap::new(),
        };
        if kind == "zip" {
            let (folder, root, entries) = unzip(archive, id, temp, budget)?;
            row.target.push(folder);
            for entry in entries {
                let dest = row.target.join(&entry);
                row = self.add(game, row, root.join(entry), dest)?;
            }
        } else {
            fs::copy(archive, temp)?;
            let dest = row.target.clone();
            row = self.add(game, row, temp.to_owned(), dest)?;
        }
        self.rows.push(row);
        Ok(())
    }
}

fn move_new(from: &Path, to: &Path) -> Result<()> {
    // MoveFileW fails atomically if the destination already exists. std::fs::rename
    // uses replacement semantics on Windows, which can clobber a concurrent change.
    use std::os::windows::ffi::OsStrExt;
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn MoveFileW(src: *const u16, dest: *const u16) -> i32;
    }
    let wide = |p: &Path| p.as_os_str().encode_wide().chain([0]).collect::<Vec<_>>();
    let (src, dest) = (wide(from), wide(to));
    if unsafe { MoveFileW(src.as_ptr(), dest.as_ptr()) } == 0 {
        return Err(io::Error::last_os_error()).with_context(|| {
            format!(
                "Не удалось переместить {} в {}",
                from.display(),
                to.display()
            )
        });
    }
    Ok(())
}

pub fn apply(
    store: &Store,
    game: &Path,
    pack: &Pack,
    files: &[(String, PathBuf)],
    api: &Api,
    choice: &str,
    progress: &dyn Fn(&str),
) -> Result<()> {
    ensure!(
        matches!(choice, "keep" | "disable" | "restore"),
        "Выберите действие для ручных модов"
    );
    let cache = store.0.join("mods.config");
    let previous_cache = cache
        .try_exists()?
        .then(|| Stamp::get(&cache))
        .transpose()?;
    let mut inv = inventory(store, game)?;
    let temp = tempfile::Builder::new().prefix(".brmm-").tempdir_in(game)?;
    let mut plan = Plan {
        rows: Vec::new(),
        moves: Vec::new(),
        targets: BTreeSet::new(),
        loader: pack
            .meta
            .get("ModLoader")
            .and_then(Value::as_str)
            .is_some_and(|s| s.eq_ignore_ascii_case("Brickworks")),
    };
    let mut budget = 16u64 << 30;
    for (i, (id, archive)) in files.iter().enumerate() {
        progress(&format!("Подготовка модов · {} из {}", i + 1, files.len()));
        plan.prepare(
            game,
            &mut inv,
            id,
            archive,
            &temp.path().join(format!("new{i}")),
            &mut budget,
        )
        .with_context(|| format!("Не удалось подготовить мод {id}"))?;
    }

    let win = game.join(WIN64);
    if plan.loader && !has_loader(&win) {
        progress("Загрузка Brickworks");
        let staged = temp.path().join("loader");
        api.loader(&staged)?;
        for name in RUNTIME {
            let to = win.join(name);
            let src = staged.join(name);
            if src.is_file() && !to.try_exists()? {
                plan.moves.push((src, to))
            }
        }
    }
    let mut moves = Vec::new();
    for (n, (src, stamp)) in inv.owned.iter().enumerate() {
        ensure!(
            *stamp == Stamp::get(src)?,
            "Во время подготовки изменился файл {}",
            src.display()
        );
        moves.push((src.clone(), temp.path().join(format!("old{n}"))));
    }
    if choice == "disable" {
        for src in inv.manual {
            let mut to = src.as_os_str().to_owned();
            to.push(format!(".{OFF}"));
            moves.push((src, PathBuf::from(to)));
        }
    } else if choice == "restore" {
        for src in inv.disabled {
            let to = src.with_extension("");
            moves.push((src, to));
        }
    }
    moves.extend(plan.moves);
    // Only literal destinations vacated by earlier moves can be reused. A file
    // collision with an unmanaged mod aborts before the first rename.
    let mut vacated = BTreeSet::new();
    let mut destinations = BTreeSet::new();
    for (src, to) in &moves {
        check(src)?;
        check(to)?;
        ensure!(
            destinations.insert(to.to_string_lossy().to_lowercase())
                && (vacated.contains(to) || !to.try_exists()?),
            "Конфликт с файлом {}. Переименуйте его или выберите другую сборку.",
            to.display()
        );
        vacated.insert(src.clone());
    }
    // Extraction and downloading the loader may take some time. Do not start
    // the commit if another launcher changed mods.config in the meantime.
    ensure!(
        previous_cache
            == cache
                .try_exists()?
                .then(|| Stamp::get(&cache))
                .transpose()?,
        "Другой процесс изменил сборку. Повторите запуск."
    );
    #[cfg(not(test))]
    crate::windows::idle()?;
    progress("Переключение сборки");
    let mut completed = 0;
    let mut created = Vec::new();
    let commit = (|| -> Result<()> {
        for (src, to) in &moves {
            let dir = to.parent().unwrap();
            if !dir.is_dir() {
                let missing: Vec<_> = dir.ancestors().take_while(|p| !p.exists()).collect();
                for part in missing.into_iter().rev() {
                    fs::create_dir(part)?;
                    created.push(part)
                }
            }
            move_new(src, to)?;
            completed += 1;
        }
        write(&cache, &plan.rows)?;
        Ok(())
    })();
    if let Err(error) = commit {
        let mut failed = false;
        for (src, to) in moves[..completed].iter().rev() {
            if move_new(to, src).is_err() {
                failed = true;
            }
        }
        for dir in created.into_iter().rev() {
            let _ = fs::remove_dir(dir);
        }
        if failed {
            let path = temp.keep();
            bail!(
                "Неполный откат. Резервные файлы в {}. {error:#}",
                path.display()
            )
        }
        return Err(error).context("Переключение отменено, прежние файлы восстановлены");
    }
    // Remove only now-empty mod directories. Never recursively remove a
    // directory shared with another mod or containing user configuration.
    let mods = game.join(MODS);
    for src in inv.owned.keys().filter(|p| p.starts_with(&mods)) {
        for dir in src.ancestors().skip(1).take_while(|p| *p != mods) {
            if fs::remove_dir(dir).is_err() {
                break;
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{io::Write, os::windows::fs::OpenOptionsExt};
    use zip::{ZipWriter, write::SimpleFileOptions};

    struct Demo {
        _temp: tempfile::TempDir,
        store: Store,
        game: PathBuf,
        pack: Pack,
        api: Api,
    }
    impl Demo {
        fn new() -> Result<Self> {
            let temp = tempfile::tempdir()?;
            let store = Store::open(temp.path().join("data"))?;
            let game = temp.path().join("game");
            fs::create_dir_all(game.join(PAK))?;
            fs::create_dir_all(game.join(WIN64))?;
            Ok(Self {
                _temp: temp,
                store,
                game,
                pack: Pack::parse(json!({"Name":"Играть"}))?,
                api: Api::new()?,
            })
        }
        fn launch(&self, files: &[(&str, &str)], choice: &str) -> Result<()> {
            let enabled: Vec<_> = files
                .iter()
                .map(|(id, src)| (id.to_string(), self.store.0.join("Mods").join(src)))
                .collect();
            apply(
                &self.store,
                &self.game,
                &self.pack,
                &enabled,
                &self.api,
                choice,
                &|_| {},
            )
        }
        fn file(&self, name: &str) -> PathBuf {
            self.store.0.join("Mods").join(name)
        }
        fn zip(&self, files: &[&str]) -> Result<()> {
            let mut w = ZipWriter::new(File::create(self.file("a.zip"))?);
            for name in files {
                w.start_file(*name, SimpleFileOptions::default())?;
                w.write_all(b"archive")?;
            }
            w.finish()?;
            Ok(())
        }
    }

    #[test]
    fn switch_keep_disable_restore() -> Result<()> {
        let d = Demo::new()?;
        let manual = d.game.join(PAK).join("manual.pak");
        let managed = d.game.join(PAK).join("a.pak");
        fs::write(&manual, b"mine")?;
        fs::write(d.file("a.pak"), b"managed")?;
        d.launch(&[("a", "a.pak")], "keep")?;
        let state = inspect(&d.store, &d.game)?;
        assert_eq!(state["manual"], json!([format!(r"{PAK}\manual.pak")]));
        assert_eq!(fs::read(&managed)?, b"managed");
        d.launch(&[("a", "a.pak")], "disable")?;
        assert!(!manual.exists());
        assert_eq!(
            inspect(&d.store, &d.game)?["disabled"]
                .as_array()
                .unwrap()
                .len(),
            1
        );
        d.launch(&[], "restore")?;
        assert_eq!(fs::read(&manual)?, b"mine");
        assert!(!managed.exists());
        Ok(())
    }
    #[test]
    fn never_overwrite_manual_or_modified_file() -> Result<()> {
        let d = Demo::new()?;
        let target = d.game.join(PAK).join("a.pak");
        fs::write(d.file("a.pak"), b"managed")?;
        d.launch(&[("a", "a.pak")], "keep")?;
        fs::write(&target, b"my own version")?;
        assert!(d.launch(&[("a", "a.pak")], "keep").is_err());
        assert_eq!(fs::read(&target)?, b"my own version");
        d.launch(&[("a", "a.pak")], "disable")?;
        assert_eq!(fs::read(&target)?, b"managed");
        d.launch(&[], "restore")?;
        assert_eq!(fs::read(&target)?, b"my own version");
        Ok(())
    }
    #[test]
    fn zip_folder_preserves_user_config_and_rejects_traversal() -> Result<()> {
        let d = Demo::new()?;
        d.zip(&["Fleet/parts/red.pak", "Fleet/parts/driver.ini"])?;
        d.launch(&[("a", "a.zip")], "keep")?;
        let root = d.game.join(MODS).join("Fleet");
        assert!(root.join("parts/red.pak").exists());
        fs::write(root.join("user.ini"), b"custom")?;
        d.zip(&["../escape.pak"])?;
        assert!(d.launch(&[("a", "a.zip")], "keep").is_err());
        assert!(root.join("parts/red.pak").exists());
        d.launch(&[], "keep")?;
        assert!(!root.join("parts/red.pak").exists());
        assert_eq!(fs::read(root.join("user.ini"))?, b"custom");
        Ok(())
    }
    #[test]
    fn rollback_even_if_last_step_fails() -> Result<()> {
        let d = Demo::new()?;
        let manual = d.game.join(PAK).join("manual.pak");
        let old = d.game.join(PAK).join("a.pak");
        fs::write(&manual, b"mine")?;
        fs::write(d.file("a.pak"), b"original")?;
        fs::write(d.file("b.pak"), b"new")?;
        d.launch(&[("a", "a.pak")], "keep")?;
        // Prevent the last atomic manifest replacement while allowing reads.
        let cache = d.store.0.join("mods.config");
        let _guard = File::options().read(true).share_mode(1).open(&cache)?;
        assert!(d.launch(&[("b", "b.pak")], "disable").is_err());
        assert_eq!(fs::read(&old)?, b"original");
        assert_eq!(fs::read(&manual)?, b"mine");
        assert!(!d.game.join(PAK).join("b.pak").exists());
        assert_eq!(load(&cache, json!(null))?[0]["Modid"], "a");
        Ok(())
    }
    #[test]
    fn dll_without_network_with_loader() -> Result<()> {
        let d = Demo::new()?;
        for name in ["brickworks.dll", "xinput1_3.dll"] {
            fs::write(d.game.join(WIN64).join(name), b"fixture")?;
        }
        fs::write(d.file("b.dll"), b"test")?;
        d.launch(&[("b", "b.dll")], "keep")?;
        assert!(d.game.join(BW).join("b.dll").exists());
        d.launch(&[], "disable")?;
        assert!(!d.game.join(BW).join("b.dll").exists());
        assert!(has_loader(&d.game.join(WIN64)));
        Ok(())
    }
    #[test]
    fn flat_archive_uses_mod_id_and_rejects_conflicts() -> Result<()> {
        let d = Demo::new()?;
        d.zip(&["flat.pak", "assets/data.ini"])?;
        d.launch(&[("a", "a.zip")], "keep")?;
        let root = d.game.join(MODS).join("a");
        assert_eq!(fs::read(root.join("flat.pak"))?, b"archive");
        assert!(root.join("assets/data.ini").is_file());
        d.zip(&["a.brm:stream"])?;
        assert!(d.launch(&[("a", "a.zip")], "keep").is_err());
        assert_eq!(fs::read(root.join("flat.pak"))?, b"archive");
        Ok(())
    }

    #[test]
    fn concurrent_cache_write_cancels_commit() -> Result<()> {
        let d = Demo::new()?;
        let manual = d.game.join(PAK).join("manual.pak");
        fs::write(&manual, b"mine")?;
        fs::write(d.file("b.pak"), b"new")?;
        let cache = d.store.0.join("mods.config");
        let result = apply(
            &d.store,
            &d.game,
            &d.pack,
            &[("b".into(), d.file("b.pak"))],
            &d.api,
            "disable",
            &|_| {
                fs::write(&cache, b"[]").unwrap();
            },
        );
        assert!(result.is_err());
        assert_eq!(fs::read(&manual)?, b"mine");
        assert!(!d.game.join(PAK).join("b.pak").exists());
        assert_eq!(fs::read(cache)?, b"[]");
        Ok(())
    }
    #[test]
    fn previous_launcher_cache_owns_only_matching_contents() -> Result<()> {
        let d = Demo::new()?;
        let old = d.game.join(PAK).join("a.pak");
        fs::write(&old, b"managed")?;
        fs::write(d.file("a.pak"), b"managed")?;
        write(
            &d.store.0.join("mods.config"),
            &json!([{"Modid":"a","Mod_filename":old}]),
        )?;
        assert_eq!(inspect(&d.store, &d.game)?["manual"], json!([]));
        d.launch(&[], "keep")?;
        assert!(!old.exists());
        Ok(())
    }
}
