use crate::storage::{Store, load};
use anyhow::{Result, bail, ensure};
use base64::{
    Engine,
    engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD},
};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    fs, mem,
    path::{Path, PathBuf},
    process::Command,
    ptr,
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::*, Security::Cryptography::*, System::Diagnostics::ToolHelp::*,
    UI::Shell::ShellExecuteW,
};
use winreg::{RegKey, enums::*};

fn crypt(data: &[u8], encrypt: bool) -> Result<Vec<u8>> {
    let blob = |s: &[u8]| CRYPT_INTEGER_BLOB {
        cbData: s.len() as _,
        pbData: s.as_ptr().cast_mut(),
    };
    let input = blob(data);
    let entropy = blob(b"BRMM_EXPER_TOKEN_V1");
    let mut out = blob(&[]);
    // DPAPI allocates the output. Both input buffers stay alive for the synchronous call.
    unsafe {
        let ok = if encrypt {
            CryptProtectData(
                &input,
                ptr::null(),
                &entropy,
                ptr::null(),
                ptr::null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut out,
            )
        } else {
            CryptUnprotectData(
                &input,
                ptr::null_mut(),
                &entropy,
                ptr::null(),
                ptr::null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut out,
            )
        };
        ensure!(
            ok != 0,
            "Windows не удалось прочитать или сохранить токен. Войдите заново."
        );
        let result = std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_vec();
        LocalFree(out.pbData.cast());
        Ok(result)
    }
}
pub fn protect(s: &str) -> Result<String> {
    Ok(STANDARD.encode(crypt(s.as_bytes(), true)?))
}
pub fn token(cfg: &Value) -> Result<String> {
    match cfg["EncryptedToken"].as_str() {
        Some(s) if !s.is_empty() => Ok(String::from_utf8(crypt(&STANDARD.decode(s)?, false)?)?),
        _ => Ok(String::new()),
    }
}
pub fn open_url(url: &str) -> Result<()> {
    ensure!(
        url.starts_with("https://exp.brmm.ovh/") || url == "steam://rungameid/552100",
        "Недопустимая ссылка"
    );
    let wide: Vec<_> = url.encode_utf16().chain([0]).collect();
    let status = unsafe {
        ShellExecuteW(
            ptr::null_mut(),
            ptr::null(),
            wide.as_ptr(),
            ptr::null(),
            ptr::null(),
            1,
        )
    };
    ensure!(
        status as usize > 32,
        "Не удалось открыть ссылку. Проверьте установку Steam или браузера."
    );
    Ok(())
}
fn steam() -> Option<PathBuf> {
    [
        (HKEY_CURRENT_USER, r"Software\Valve\Steam", "SteamPath"),
        (
            HKEY_LOCAL_MACHINE,
            r"SOFTWARE\WOW6432Node\Valve\Steam",
            "InstallPath",
        ),
    ]
    .into_iter()
    .find_map(|(key, path, field)| {
        RegKey::predef(key)
            .open_subkey(path)
            .ok()?
            .get_value::<String, _>(field)
            .ok()
            .map(PathBuf::from)
    })
}
fn vdf(s: &str, key: &str) -> Vec<String> {
    s.lines()
        .filter_map(|line| {
            let mut parts = line.split('"');
            if !parts.nth(1)?.eq_ignore_ascii_case(key) {
                return None;
            }
            Some(parts.nth(1)?.replace("\\\\", "\\"))
        })
        .collect()
}
pub fn valid(path: &Path) -> bool {
    path.is_absolute()
        && path.join("BrickRigs/Content/Paks").is_dir()
        && path.join("BrickRigs/Binaries/Win64").is_dir()
}
pub fn detect() -> Option<PathBuf> {
    let root = steam()?;
    let libs = fs::read_to_string(root.join("steamapps/libraryfolders.vdf")).unwrap_or_default();
    std::iter::once(root)
        .chain(vdf(&libs, "path").into_iter().map(PathBuf::from))
        .find_map(|p| {
            let apps = p.join("steamapps");
            let manifest =
                fs::read_to_string(apps.join("appmanifest_552100.acf")).unwrap_or_default();
            let name = vdf(&manifest, "installdir")
                .pop()
                .unwrap_or("Brick Rigs".into());
            let dir = apps.join("common").join(name);
            valid(&dir).then_some(dir)
        })
}
pub fn launch() -> Result<()> {
    if let Some(exe) = steam().map(|p| p.join("steam.exe")).filter(|p| p.is_file()) {
        Command::new(exe).args(["-applaunch", "552100"]).spawn()?;
        return Ok(());
    }
    open_url("steam://rungameid/552100")
}
pub fn idle() -> Result<()> {
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        ensure!(
            snap != INVALID_HANDLE_VALUE,
            "Не удалось проверить запущенные игры"
        );
        let mut entry: PROCESSENTRY32W = mem::zeroed();
        entry.dwSize = mem::size_of_val(&entry) as u32;
        let mut next = Process32FirstW(snap, &mut entry);
        let mut found = false;
        while next != 0 {
            let name = String::from_utf16_lossy(&entry.szExeFile).to_ascii_lowercase();
            if name.starts_with("brickrigs.exe\0") || name.starts_with("brickrigs-win64-") {
                found = true;
                break;
            }
            next = Process32NextW(snap, &mut entry);
        }
        CloseHandle(snap);
        ensure!(!found, "Сначала закройте Brick Rigs");
    }
    Ok(())
}

// Switch the per-user protocol only for an explicit browser sign-in. Restore its previous handler.
const KEY: &str = r"Software\Classes\brmm";
const CMD: &str = r"shell\open\command";
pub struct Login {
    previous: Option<String>,
    command: String,
    created: bool,
    state: String,
    start: Instant,
}
impl Login {
    pub fn begin() -> Result<Self> {
        let mut bytes = [0u8; 64];
        getrandom::fill(&mut bytes)
            .map_err(|_| anyhow::anyhow!("Нет источника случайных чисел"))?;
        let state = URL_SAFE_NO_PAD.encode(&bytes[..32]);
        let challenge =
            URL_SAFE_NO_PAD.encode(Sha256::digest(URL_SAFE_NO_PAD.encode(&bytes[32..])));
        let (key, disp) = RegKey::predef(HKEY_CURRENT_USER).create_subkey(KEY)?;
        let created = disp == REG_CREATED_NEW_KEY;
        if created {
            key.set_value("", &"URL:BRMM")?;
            key.set_value("URL Protocol", &"")?;
        }
        let (sub, _) = key.create_subkey(CMD)?;
        let previous = sub.get_value::<String, _>("").ok();
        let command = format!("\"{}\" \"%1\"", std::env::current_exe()?.display());
        let session = Self {
            previous,
            command,
            created,
            state,
            start: Instant::now(),
        };
        sub.set_value("", &session.command)?;
        open_url(&format!(
            "https://exp.brmm.ovh/quicklogin?state={}&code_challenge={challenge}&code_challenge_method=S256",
            session.state
        ))?;
        Ok(session)
    }
    pub fn poll(&self, store: &Store) -> Result<Option<String>> {
        ensure!(
            self.start.elapsed() < Duration::from_secs(300),
            "Время входа истекло"
        );
        let file = store.0.join("rust-login.tmp");
        if !file.exists() {
            return Ok(None);
        }
        let data = load(&file, Value::Null);
        fs::remove_file(file)?;
        let raw = token(&data?)?;
        let uri = reqwest::Url::parse(&raw)?;
        ensure!(
            uri.scheme() == "brmm" && uri.host_str() == Some("auth"),
            "Неверная ссылка входа"
        );
        let query: std::collections::HashMap<_, _> = uri.query_pairs().collect();
        ensure!(
            query.get("state").is_some_and(|x| x == &self.state),
            "Ссылка относится к другой сессии"
        );
        if let Some(t) = query.get("token").filter(|t| !t.is_empty()) {
            return Ok(Some(t.to_string()));
        }
        bail!("Сервер не вернул токен. Используйте ручной вход.")
    }
}
impl Drop for Login {
    fn drop(&mut self) {
        let hk = RegKey::predef(HKEY_CURRENT_USER);
        if let Ok(sub) = hk.open_subkey_with_flags(format!("{KEY}\\{CMD}"), KEY_READ | KEY_WRITE)
            && sub.get_value::<String, _>("").ok() == Some(self.command.clone())
        {
            if let Some(prev) = &self.previous {
                let _ = sub.set_value("", prev);
            } else {
                let _ = sub.delete_value("");
                if self.created {
                    for suffix in [r"\shell\open\command", r"\shell\open", r"\shell", ""] {
                        let _ = hk.delete_subkey(format!("{KEY}{suffix}"));
                    }
                }
            }
        }
    }
}
#[cfg(not(test))]
pub fn forward(store: &Store, url: &str) -> Result<()> {
    ensure!(
        url.starts_with("brmm://auth") && url.len() < 16384,
        "Неверный адрес"
    );
    crate::storage::write(
        &store.0.join("rust-login.tmp"),
        &serde_json::json!({"EncryptedToken":protect(url)?}),
    )
}
